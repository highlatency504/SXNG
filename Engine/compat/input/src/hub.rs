use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle, ThreadId},
    time::Duration,
};

use sxng_engine::session::InputCode;
use windows_sys::Win32::Foundation::{E_OUTOFMEMORY, S_OK};

use crate::{
    abi::{
        DEVICE_DISCONNECTED, DEVICE_NOT_FOUND, DeviceId, GamepadState, ILLEGAL_METHOD_CALL,
        KIND_GAMEPAD, READING_NOT_FOUND, REFERENCE_READING_TOO_OLD, RumbleParams,
        TIMESTAMP_OUT_OF_RANGE,
    },
    clock,
    desk::Desk,
    device::{DeviceCore, DeviceRef},
    hid,
    host::{self, Poller},
    mapping::Mapping,
    raw::{self, RawMouse},
    reading::ReadingRef,
};

pub(crate) const REPLAY_SLOTS: usize = 8;
const HISTORY: usize = 512;
const PENDING: usize = 1024;
const REGISTRATIONS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Host = 0,
    Replay = 1,
}

impl Source {
    pub(crate) fn slots(self) -> usize {
        match self {
            Self::Host => host::SLOTS,
            Self::Replay => REPLAY_SLOTS,
        }
    }
}

mod callbacks;
mod state;

pub(crate) enum ReplayEvent {
    Connect(GamepadState),
    Submit(GamepadState),
    Disconnect,
}

struct Slot {
    device: DeviceRef,
    seen: bool,
    connected: bool,
    port: Option<usize>,
    pad: Option<GamepadState>,
    host: GamepadState,
    recorded: GamepadState,
    history: VecDeque<ReadingRef>,
    evicted: u64,
    requested: RumbleParams,
    applied: RumbleParams,
}

use callbacks::{DISPATCHING, Delivery, Registration};

struct State {
    slots: Vec<Slot>,
    mapping: Option<Mapping>,
    desk: Option<Desk>,
    sequence: u64,
    last_timestamp: u64,
    focused: bool,
    foreground: bool,
    policy: u32,
    registrations: Vec<Registration>,
    next_token: u64,
    pending: VecDeque<Delivery>,
    overrun: Vec<u64>,
    running: Vec<(u64, ThreadId)>,
    in_flight: usize,
    shutdown: bool,
}

#[derive(Default)]
struct Workers {
    delivery: Option<JoinHandle<()>>,
    poll: Option<JoinHandle<()>>,
    listener: Option<raw::Listener>,
    hid: Option<JoinHandle<()>>,
}

pub(crate) struct Hub {
    source: Source,
    state: Mutex<State>,
    dispatch: Mutex<()>,
    wake: Condvar,
    idle: Condvar,
    settled: Condvar,
    workers: Mutex<Workers>,
    hid: Arc<hid::Link>,
}

impl Hub {
    pub(crate) fn start(
        source: Source,
        focused: bool,
        mapping: Option<Mapping>,
    ) -> std::io::Result<Arc<Self>> {
        let desk = mapping
            .as_ref()
            .is_some_and(|mapping| !mapping.keys().is_empty());
        let link = Arc::new(hid::Link::new()?);
        let hub = Arc::new_cyclic(|weak| {
            let slots = (0..source.slots())
                .map(|slot| Slot {
                    device: DeviceRef::new(DeviceCore::new(source, slot, weak.clone())),
                    seen: false,
                    connected: false,
                    port: None,
                    pad: None,
                    host: GamepadState::NEUTRAL,
                    recorded: GamepadState::NEUTRAL,
                    history: VecDeque::new(),
                    evicted: 0,
                    requested: RumbleParams::OFF,
                    applied: RumbleParams::OFF,
                })
                .collect();
            Self {
                source,
                state: Mutex::new(State {
                    slots,
                    mapping,
                    desk: desk.then(Desk::default),
                    sequence: 0,
                    last_timestamp: 0,
                    focused,
                    foreground: source == Source::Replay,
                    policy: 0,
                    registrations: Vec::new(),
                    next_token: 0,
                    pending: VecDeque::new(),
                    overrun: Vec::new(),
                    running: Vec::new(),
                    in_flight: 0,
                    shutdown: false,
                }),
                dispatch: Mutex::new(()),
                wake: Condvar::new(),
                idle: Condvar::new(),
                settled: Condvar::new(),
                workers: Mutex::new(Workers::default()),
                hid: link,
            }
        });
        hub.lock().sync(0);
        if let Err(error) = hub.start_workers(desk) {
            hub.shutdown();
            return Err(error);
        }
        Ok(hub)
    }

    fn start_workers(self: &Arc<Self>, desk: bool) -> std::io::Result<()> {
        let mut workers = self.workers();
        if self.source == Source::Host {
            let mut poller = Poller::default();
            self.poll_host(&mut poller);
            let hub = Arc::clone(self);
            workers.poll = Some(
                thread::Builder::new()
                    .name("sxng-input-host".into())
                    .spawn(move || hub.run_host(poller))?,
            );
            if desk {
                workers.listener = Some(raw::Listener::start(Arc::downgrade(self))?);
            }
            workers.hid = Some(hid::start(&self.hid, Arc::downgrade(self), true)?);
        }
        let hub = Arc::clone(self);
        workers.delivery = Some(
            thread::Builder::new()
                .name("sxng-input".into())
                .spawn(move || hub.run())?,
        );
        Ok(())
    }

    pub(crate) fn source(&self) -> Source {
        self.source
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn workers(&self) -> MutexGuard<'_, Workers> {
        self.workers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn owns(&self, device: &DeviceCore) -> bool {
        device.hub_ptr() == std::ptr::from_ref(self)
    }

    fn run(&self) {
        let mut state = self.lock();
        while !state.shutdown {
            if let Some(delivery) = state.pending.pop_front() {
                state = self.deliver(state, delivery);
                continue;
            }
            self.settled.notify_all();
            state = self
                .wake
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        self.settled.notify_all();
    }

    fn run_host(&self, mut poller: Poller) {
        loop {
            let pause = self.poll_host(&mut poller);
            if pause <= host::POLL {
                thread::sleep(pause);
                if self.lock().shutdown {
                    return;
                }
                continue;
            }
            let state = self.lock();
            if state.shutdown {
                return;
            }
            let (state, _) = self
                .idle
                .wait_timeout(state, pause)
                .unwrap_or_else(PoisonError::into_inner);
            if state.shutdown {
                return;
            }
        }
    }

    fn poll_host(&self, poller: &mut Poller) -> Duration {
        let samples = poller.sample();
        let elapsed = poller.elapsed();
        let window = host::foreground_window();
        let mut state = self.lock();
        if state.shutdown {
            return Duration::ZERO;
        }
        state.set_foreground(window.is_some());
        for (port, sample) in samples {
            state.attach(port, sample);
        }
        state.advance(elapsed);
        let engaged = state.has_focus() && state.desk.as_ref().is_some_and(Desk::engaged);
        let pause = if state.desk.is_none() && !state.slots.iter().any(|slot| slot.connected) {
            poller.pause()
        } else if state.desk.is_some() && state.has_focus() {
            host::POLL
        } else {
            poller.pause().min(host::FOCUS_POLL)
        };
        self.changed(state);
        poller.capture(window.filter(|_| engaged));
        pause
    }

    fn apply_outputs(&self, state: &mut State) {
        let suppressed = state.suppressed();
        let mut external = [RumbleParams::OFF; hid::PADS];
        for slot in &mut state.slots {
            let target = if slot.pad.is_some() && !suppressed {
                match &state.mapping {
                    Some(mapping) => mapping.rumble(slot.requested),
                    None => slot.requested,
                }
            } else {
                RumbleParams::OFF
            };
            if let Some(port) = slot.port
                && port >= host::SLOTS
            {
                external[port - host::SLOTS] = target;
            }
            if target != slot.applied {
                slot.applied = target;
                if self.source == Source::Host
                    && let Some(port) = slot.port
                    && port < host::SLOTS
                {
                    host::vibrate(port, target);
                }
            }
        }
        self.hid.publish(external);
    }

    fn changed(&self, mut state: MutexGuard<'_, State>) {
        self.apply_outputs(&mut state);
        let wake = !state.pending.is_empty();
        drop(state);
        if wake {
            self.wake.notify_one();
        }
    }

    pub(crate) fn attach_external(&self, pad: usize, sample: Option<GamepadState>) {
        let mut state = self.lock();
        if !state.shutdown {
            state.attach(hid::port(pad), sample);
            self.changed(state);
        }
    }

    pub(crate) fn replay_device(self: &Arc<Self>, connection: hid::Connection) -> i32 {
        let mut workers = self.workers();
        if self.source != Source::Replay || self.lock().shutdown {
            return ILLEGAL_METHOD_CALL;
        }
        if workers.hid.is_none() {
            let Ok(worker) = hid::start(&self.hid, Arc::downgrade(self), false) else {
                return E_OUTOFMEMORY;
            };
            workers.hid = Some(worker);
        }
        self.hid.connect(connection);
        S_OK
    }

    pub(crate) fn set_focus(&self, focused: bool) {
        let mut state = self.lock();
        if state.focused != focused {
            state.focused = focused;
            state.focus_changed();
        }
        self.changed(state);
    }

    pub(crate) fn set_policy(&self, policy: u32) {
        let mut state = self.lock();
        if state.policy != policy {
            state.policy = policy;
            state.refresh();
        }
        self.changed(state);
    }

    pub(crate) fn set_rumble(&self, slot: usize, rumble: RumbleParams) {
        let mut state = self.lock();
        if state.shutdown || !state.slots[slot].connected {
            return;
        }
        let motors = state.slots[slot].device.core().rumble_motors();
        state.slots[slot].requested = rumble.masked(motors);
        self.changed(state);
    }

    pub(crate) fn key(&self, code: InputCode, down: bool) {
        let mut state = self.lock();
        state.press(&[(code, down)], true);
        self.changed(state);
    }

    pub(crate) fn mouse(&self, event: &RawMouse, inside: bool) {
        let mut state = self.lock();
        state.press(&event.buttons(), inside);
        if state.has_focus()
            && let Some(desk) = &mut state.desk
        {
            desk.travel(event.dx, event.dy);
            desk.turn_wheel(event.wheel());
        }
        self.changed(state);
    }

    pub(crate) fn has_desk(&self) -> bool {
        self.lock().desk.is_some()
    }

    pub(crate) fn advance(&self, elapsed: u64) {
        let mut state = self.lock();
        state.advance(elapsed);
        self.changed(state);
    }

    pub(crate) fn replay(&self, slot: usize, event: ReplayEvent) -> i32 {
        let mut state = self.lock();
        if self.source != Source::Replay || state.shutdown {
            return ILLEGAL_METHOD_CALL;
        }
        let attached = state.slots[slot].pad.is_some();
        match event {
            ReplayEvent::Submit(_) | ReplayEvent::Disconnect if !attached => {
                return DEVICE_DISCONNECTED;
            }
            ReplayEvent::Connect(gamepad) | ReplayEvent::Submit(gamepad) => {
                state.slots[slot].pad = Some(gamepad);
            }
            ReplayEvent::Disconnect => state.slots[slot].pad = None,
        }
        state.sync(slot);
        self.changed(state);
        0
    }

    pub(crate) fn applied_rumble(&self, slot: usize) -> Result<RumbleParams, i32> {
        let state = self.lock();
        if self.source != Source::Replay {
            return Err(ILLEGAL_METHOD_CALL);
        }
        Ok(state.slots[slot].applied)
    }

    fn filter<'a>(
        &self,
        state: &'a State,
        kind: u32,
        device: Option<&Arc<DeviceCore>>,
    ) -> Result<Vec<&'a Slot>, i32> {
        if device.is_some_and(|device| !self.owns(device)) {
            return Err(DEVICE_NOT_FOUND);
        }
        if kind & KIND_GAMEPAD == 0 {
            return Ok(Vec::new());
        }
        Ok(match device {
            Some(device) => vec![&state.slots[device.slot]],
            None => state.slots.iter().collect(),
        })
    }

    pub(crate) fn current(
        &self,
        kind: u32,
        device: Option<&Arc<DeviceCore>>,
    ) -> Result<ReadingRef, i32> {
        let state = self.lock();
        let slots = self.filter(&state, kind, device)?;
        if let Some(device) = device
            && !state.slots[device.slot].connected
        {
            return Err(DEVICE_DISCONNECTED);
        }
        slots
            .into_iter()
            .filter(|slot| slot.connected)
            .filter_map(|slot| slot.history.back())
            .max_by_key(|reading| reading.sequence)
            .cloned()
            .ok_or(READING_NOT_FOUND)
    }

    pub(crate) fn adjacent(
        &self,
        reference: &ReadingRef,
        kind: u32,
        device: Option<&Arc<DeviceCore>>,
        forward: bool,
    ) -> Result<ReadingRef, i32> {
        if !self.owns(reference.device.core()) {
            return Err(DEVICE_NOT_FOUND);
        }
        let state = self.lock();
        let slots = self.filter(&state, kind, device)?;
        let origin = reference.sequence;
        let missed = |slot: &&Slot| slot.evicted > origin || !forward && slot.evicted == origin;
        if slots.iter().any(missed) {
            return Err(REFERENCE_READING_TOO_OLD);
        }
        let found = if forward {
            slots
                .into_iter()
                .filter_map(|slot| slot.history.iter().find(|item| item.sequence > origin))
                .min_by_key(|reading| reading.sequence)
        } else {
            slots
                .into_iter()
                .filter_map(|slot| slot.history.iter().rfind(|item| item.sequence < origin))
                .max_by_key(|reading| reading.sequence)
        };
        found.cloned().ok_or(READING_NOT_FOUND)
    }

    pub(crate) fn temporal(
        &self,
        timestamp: u64,
        device: &Arc<DeviceCore>,
    ) -> Result<ReadingRef, i32> {
        if !self.owns(device) {
            return Err(DEVICE_NOT_FOUND);
        }
        if timestamp > clock::microseconds() {
            return Err(TIMESTAMP_OUT_OF_RANGE);
        }
        let state = self.lock();
        state.slots[device.slot]
            .history
            .iter()
            .rfind(|reading| reading.timestamp <= timestamp)
            .cloned()
            .ok_or(TIMESTAMP_OUT_OF_RANGE)
    }

    pub(crate) fn find(&self, id: &DeviceId) -> Option<DeviceRef> {
        let state = self.lock();
        state
            .slots
            .iter()
            .find(|slot| slot.seen && slot.device.core().id() == id)
            .map(|slot| slot.device.clone())
    }

    pub(crate) fn owns_device(&self, device: &DeviceCore) -> bool {
        self.owns(device)
    }

    pub(crate) fn shutdown(&self) {
        {
            let mut state = self.lock();
            state.shutdown = true;
            state.pending.clear();
            state.registrations.clear();
            state.overrun.clear();
            for slot in &mut state.slots {
                slot.requested = RumbleParams::OFF;
            }
            self.apply_outputs(&mut state);
        }
        self.wake.notify_all();
        self.idle.notify_all();
        self.settled.notify_all();
        let Workers {
            delivery,
            poll,
            listener,
            hid,
        } = std::mem::take(&mut *self.workers());
        if let Some(listener) = listener {
            listener.stop();
        }
        self.hid.stop();
        if let Some(hid) = hid {
            let _ = hid.join();
        }
        if let Some(poll) = poll {
            let _ = poll.join();
        }
        if let Some(delivery) = delivery
            && delivery.thread().id() != thread::current().id()
            && !DISPATCHING.get()
        {
            let _ = delivery.join();
        }
    }
}
