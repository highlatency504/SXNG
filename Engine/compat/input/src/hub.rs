use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, JoinHandle, ThreadId},
    time::Duration,
};

use crate::{
    abi::{
        DEVICE_DISCONNECTED, DEVICE_NOT_FOUND, DeviceId, GamepadState, ILLEGAL_METHOD_CALL,
        KIND_GAMEPAD, READING_NOT_FOUND, REFERENCE_READING_TOO_OLD, RumbleParams,
        TIMESTAMP_OUT_OF_RANGE,
    },
    clock,
    device::{DeviceCore, DeviceRef},
    host,
    reading::ReadingData,
};

pub(crate) const REPLAY_SLOTS: usize = 8;
const HISTORY: usize = 512;
const PENDING: usize = 1024;
const HOST_POLL: Duration = Duration::from_millis(2);
const HOST_RESCAN_MICROSECONDS: u64 = 1_000_000;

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
    host: GamepadState,
    recorded: GamepadState,
    requested: RumbleParams,
    applied: RumbleParams,
    rescan_at: u64,
}

use callbacks::{DISPATCHING, Delivery, Registration};

struct State {
    slots: Vec<Slot>,
    history: VecDeque<Arc<ReadingData>>,
    sequence: u64,
    last_timestamp: u64,
    focused: bool,
    policy: u32,
    registrations: Vec<Registration>,
    next_token: u64,
    pending: VecDeque<Delivery>,
    overrun: Vec<u64>,
    running: Vec<(u64, ThreadId)>,
    in_flight: usize,
    shutdown: bool,
}

pub(crate) struct Hub {
    source: Source,
    state: Mutex<State>,
    dispatch: Mutex<()>,
    wake: Condvar,
    settled: Condvar,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Hub {
    pub(crate) fn start(source: Source, focused: bool) -> std::io::Result<Arc<Self>> {
        let hub = Arc::new_cyclic(|weak| {
            let slots = (0..source.slots())
                .map(|slot| Slot {
                    device: DeviceRef::new(DeviceCore::new(source, slot, weak.clone())),
                    seen: false,
                    connected: false,
                    host: GamepadState::NEUTRAL,
                    recorded: GamepadState::NEUTRAL,
                    requested: RumbleParams::OFF,
                    applied: RumbleParams::OFF,
                    rescan_at: 0,
                })
                .collect();
            Self {
                source,
                state: Mutex::new(State {
                    slots,
                    history: VecDeque::with_capacity(HISTORY),
                    sequence: 0,
                    last_timestamp: 0,
                    focused,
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
                settled: Condvar::new(),
                worker: Mutex::new(None),
            }
        });
        if source == Source::Host {
            hub.poll_host(true);
        }
        let runner = Arc::clone(&hub);
        let worker = thread::Builder::new()
            .name("sxng-input".into())
            .spawn(move || runner.run())?;
        *hub.worker.lock().unwrap_or_else(PoisonError::into_inner) = Some(worker);
        Ok(hub)
    }

    pub(crate) fn source(&self) -> Source {
        self.source
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn owns(&self, device: &DeviceCore) -> bool {
        device.hub_ptr() == std::ptr::from_ref(self)
    }

    fn run(self: Arc<Self>) {
        let mut state = self.lock();
        loop {
            if state.shutdown {
                break;
            }
            if let Some(delivery) = state.pending.pop_front() {
                state = self.deliver(state, delivery);
                continue;
            }
            self.settled.notify_all();
            state = match self.source {
                Source::Replay => self
                    .wake
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Source::Host => {
                    drop(state);
                    self.poll_host(false);
                    let state = self.lock();
                    if state.shutdown || !state.pending.is_empty() {
                        state
                    } else {
                        let pause = state.host_pause();
                        self.wake
                            .wait_timeout(state, pause)
                            .unwrap_or_else(PoisonError::into_inner)
                            .0
                    }
                }
            };
        }
        self.settled.notify_all();
    }

    fn poll_host(&self, initial: bool) {
        let now = clock::microseconds();
        let due: Vec<usize> = {
            let state = self.lock();
            state
                .slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| initial || slot.connected || now >= slot.rescan_at)
                .map(|(index, _)| index)
                .collect()
        };
        if due.is_empty() {
            return;
        }
        let samples: Vec<_> = due
            .into_iter()
            .map(|slot| (slot, host::sample(slot)))
            .collect();
        let mut state = self.lock();
        if state.shutdown {
            return;
        }
        for (slot, sample) in samples {
            match sample {
                Some(gamepad) => state.observe(slot, gamepad),
                None => {
                    state.disconnect(slot);
                    state.slots[slot].rescan_at =
                        clock::microseconds().saturating_add(HOST_RESCAN_MICROSECONDS);
                }
            }
        }
        self.apply_outputs(&mut state);
    }

    fn apply_outputs(&self, state: &mut State) {
        let suppressed = state.suppressed();
        for (index, slot) in state.slots.iter_mut().enumerate() {
            let target = if slot.connected && !suppressed {
                slot.requested
            } else {
                RumbleParams::OFF
            };
            if target != slot.applied {
                slot.applied = target;
                if self.source == Source::Host && slot.connected {
                    host::vibrate(index, target);
                }
            }
        }
    }

    fn changed(&self, mut state: MutexGuard<'_, State>) {
        self.apply_outputs(&mut state);
        let wake = !state.pending.is_empty();
        drop(state);
        if wake {
            self.wake.notify_one();
        }
    }

    pub(crate) fn set_focus(&self, focused: bool) {
        let mut state = self.lock();
        if state.focused != focused {
            state.focused = focused;
            state.refresh();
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

    pub(crate) fn replay(&self, slot: usize, event: ReplayEvent) -> i32 {
        let mut state = self.lock();
        if self.source != Source::Replay || state.shutdown {
            return ILLEGAL_METHOD_CALL;
        }
        let connected = state.slots[slot].connected;
        match event {
            ReplayEvent::Connect(gamepad) => state.observe(slot, gamepad),
            ReplayEvent::Submit(_) | ReplayEvent::Disconnect if !connected => {
                return DEVICE_DISCONNECTED;
            }
            ReplayEvent::Submit(gamepad) => state.observe(slot, gamepad),
            ReplayEvent::Disconnect => state.disconnect(slot),
        }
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

    pub(crate) fn current(
        &self,
        kind: u32,
        device: Option<&Arc<DeviceCore>>,
    ) -> Result<Arc<ReadingData>, i32> {
        let state = self.lock();
        if let Some(device) = device {
            if !self.owns(device) {
                return Err(DEVICE_NOT_FOUND);
            }
            if !state.slots[device.slot].connected {
                return Err(DEVICE_DISCONNECTED);
            }
        }
        state
            .history
            .iter()
            .rev()
            .find(|reading| State::matches(reading, kind, device))
            .cloned()
            .ok_or(READING_NOT_FOUND)
    }

    pub(crate) fn adjacent(
        &self,
        reference: &ReadingData,
        kind: u32,
        device: Option<&Arc<DeviceCore>>,
        forward: bool,
    ) -> Result<Arc<ReadingData>, i32> {
        if device.is_some_and(|device| !self.owns(device)) || !self.owns(reference.device.core()) {
            return Err(DEVICE_NOT_FOUND);
        }
        let state = self.lock();
        if state
            .history
            .front()
            .is_some_and(|oldest| reference.sequence < oldest.sequence)
        {
            return Err(REFERENCE_READING_TOO_OLD);
        }
        let candidate = |reading: &&Arc<ReadingData>| {
            State::matches(reading, kind, device)
                && if forward {
                    reading.sequence > reference.sequence
                } else {
                    reading.sequence < reference.sequence
                }
        };
        let found = if forward {
            state.history.iter().find(candidate)
        } else {
            state.history.iter().rev().find(candidate)
        };
        found.cloned().ok_or(READING_NOT_FOUND)
    }

    pub(crate) fn temporal(
        &self,
        timestamp: u64,
        device: &Arc<DeviceCore>,
    ) -> Result<Arc<ReadingData>, i32> {
        if !self.owns(device) {
            return Err(DEVICE_NOT_FOUND);
        }
        if timestamp > clock::microseconds() {
            return Err(TIMESTAMP_OUT_OF_RANGE);
        }
        let state = self.lock();
        state
            .history
            .iter()
            .rev()
            .find(|reading| {
                State::matches(reading, KIND_GAMEPAD, Some(device))
                    && reading.timestamp <= timestamp
            })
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
        self.settled.notify_all();
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(worker) = worker
            && worker.thread().id() != thread::current().id()
            && !DISPATCHING.get()
        {
            let _ = worker.join();
        }
    }
}
