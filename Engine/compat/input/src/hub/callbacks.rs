use std::{
    cell::Cell,
    collections::VecDeque,
    ffi::c_void,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use windows_sys::Win32::Foundation::E_OUTOFMEMORY;

use super::{Hub, PENDING, REGISTRATIONS, State};
use crate::{
    abi::{
        DeviceCallback, ENUMERATE_ASYNC, ENUMERATE_BLOCKING, GamepadState, KIND_GAMEPAD,
        ReadingCallback,
    },
    device::{DeviceCore, DeviceRef},
    reading::ReadingRef,
};

pub(super) enum Target {
    Reading {
        function: ReadingCallback,
        threshold: f32,
        delivered: Vec<Option<GamepadState>>,
    },
    Device {
        function: DeviceCallback,
        filter: u32,
    },
}

pub(super) struct Registration {
    pub(super) token: u64,
    pub(super) device: Option<Arc<DeviceCore>>,
    pub(super) kind: u32,
    pub(super) context: usize,
    pub(super) stopped: bool,
    pub(super) target: Target,
}

impl Registration {
    pub(super) fn accepts(&self, device: &DeviceRef) -> bool {
        !self.stopped
            && self.kind & KIND_GAMEPAD != 0
            && self
                .device
                .as_ref()
                .is_none_or(|filter| Arc::ptr_eq(filter, device.core()))
    }
}

pub(super) enum Delivery {
    Reading {
        token: u64,
        function: ReadingCallback,
        context: usize,
        reading: ReadingRef,
    },
    Device {
        token: u64,
        function: DeviceCallback,
        context: usize,
        device: DeviceRef,
        timestamp: u64,
        current: u32,
        previous: u32,
    },
}

impl Delivery {
    pub(super) fn token(&self) -> u64 {
        match self {
            Self::Reading { token, .. } | Self::Device { token, .. } => *token,
        }
    }

    pub(super) fn invoke(self, overrun: bool) {
        match self {
            Self::Reading {
                token,
                function,
                context,
                reading,
            } => unsafe {
                function(token, context as *mut c_void, reading.as_raw(), overrun);
            },
            Self::Device {
                token,
                function,
                context,
                device,
                timestamp,
                current,
                previous,
            } => unsafe {
                function(
                    token,
                    context as *mut c_void,
                    device.as_raw(),
                    timestamp,
                    current,
                    previous,
                );
            },
        }
    }
}

thread_local! {
    pub(super) static DISPATCHING: Cell<bool> = const { Cell::new(false) };
}

pub(super) struct DispatchGuard<'a>(Option<MutexGuard<'a, ()>>);

impl<'a> DispatchGuard<'a> {
    pub(super) fn enter(dispatch: &'a Mutex<()>) -> Self {
        if DISPATCHING.get() {
            return Self(None);
        }
        let guard = dispatch.lock().unwrap_or_else(PoisonError::into_inner);
        DISPATCHING.set(true);
        Self(Some(guard))
    }
}

impl Drop for DispatchGuard<'_> {
    fn drop(&mut self) {
        if self.0.is_some() {
            DISPATCHING.set(false);
        }
    }
}

pub(super) fn enqueue(
    pending: &mut VecDeque<Delivery>,
    overrun: &mut Vec<u64>,
    mut delivery: Delivery,
) {
    if pending.len() >= PENDING {
        let oldest = pending
            .iter()
            .position(|queued| matches!(queued, Delivery::Reading { .. }));
        if let Some(dropped) = oldest.and_then(|index| pending.remove(index)) {
            if !overrun.contains(&dropped.token()) {
                overrun.push(dropped.token());
            }
        } else if !coalesce(pending, &mut delivery) {
            return;
        }
    }
    pending.push_back(delivery);
}

fn coalesce(pending: &mut VecDeque<Delivery>, delivery: &mut Delivery) -> bool {
    let Delivery::Device {
        token,
        device,
        current,
        previous,
        ..
    } = delivery
    else {
        return false;
    };
    let mut changed = true;
    pending.retain(|queued| match queued {
        Delivery::Device {
            token: queued_token,
            device: queued_device,
            previous: earliest,
            ..
        } if queued_token == token && queued_device.as_raw() == device.as_raw() => {
            if changed {
                *previous = *earliest;
                changed = false;
            }
            false
        }
        _ => true,
    });
    current != previous
}

fn deadline(timeout: Duration) -> Option<Instant> {
    Instant::now().checked_add(timeout)
}

impl Hub {
    pub(super) fn deliver<'a>(
        &'a self,
        mut state: MutexGuard<'a, State>,
        delivery: Delivery,
    ) -> MutexGuard<'a, State> {
        state.in_flight += 1;
        drop(state);
        let reading = matches!(delivery, Delivery::Reading { .. });
        self.invoke_tracked(delivery.token(), |overrun| {
            delivery.invoke(overrun && reading)
        });
        let mut state = self.lock();
        state.in_flight -= 1;
        self.settled.notify_all();
        state
    }

    fn invoke_tracked(&self, token: u64, invoke: impl FnOnce(bool)) {
        let _dispatch = DispatchGuard::enter(&self.dispatch);
        let thread = thread::current().id();
        let overrun = {
            let mut state = self.lock();
            if !state.active(token) {
                return;
            }
            state.running.push((token, thread));
            state.take_overrun(token)
        };
        invoke(overrun);
        let mut state = self.lock();
        if let Some(index) = state
            .running
            .iter()
            .position(|&entry| entry == (token, thread))
        {
            state.running.swap_remove(index);
        }
        self.settled.notify_all();
    }

    pub(crate) fn register_reading(
        &self,
        device: Option<Arc<DeviceCore>>,
        kind: u32,
        threshold: f32,
        context: usize,
        function: ReadingCallback,
    ) -> Result<u64, i32> {
        let mut state = self.lock();
        if state.registrations.len() >= REGISTRATIONS {
            return Err(E_OUTOFMEMORY);
        }
        let token = state.allocate_token();
        let slots = state.slots.len();
        state.registrations.push(Registration {
            token,
            device,
            kind,
            context,
            stopped: false,
            target: Target::Reading {
                function,
                threshold,
                delivered: vec![None; slots],
            },
        });
        Ok(token)
    }

    pub(crate) fn register_device(
        &self,
        device: Option<Arc<DeviceCore>>,
        kind: u32,
        filter: u32,
        enumeration: u32,
        context: usize,
        function: DeviceCallback,
    ) -> Result<u64, i32> {
        let _dispatch =
            (enumeration == ENUMERATE_BLOCKING).then(|| DispatchGuard::enter(&self.dispatch));
        let mut state = self.lock();
        if state.registrations.len() >= REGISTRATIONS {
            return Err(E_OUTOFMEMORY);
        }
        let token = state.allocate_token();
        let registration = Registration {
            token,
            device,
            kind,
            context,
            stopped: false,
            target: Target::Device { function, filter },
        };
        let existing: Vec<(DeviceRef, u32)> = if enumeration == 0 {
            Vec::new()
        } else {
            state
                .slots
                .iter()
                .filter(|slot| registration.accepts(&slot.device))
                .map(|slot| (slot.device.clone(), slot.device.core().status()))
                .filter(|(_, status)| status & filter != 0)
                .collect()
        };
        state.registrations.push(registration);
        let timestamp = state.stamp();
        if enumeration == ENUMERATE_ASYNC {
            for (device, current) in existing {
                let delivery = Delivery::Device {
                    token,
                    function,
                    context,
                    device,
                    timestamp,
                    current,
                    previous: 0,
                };
                let inner = &mut *state;
                enqueue(&mut inner.pending, &mut inner.overrun, delivery);
            }
            self.changed(state);
        } else {
            drop(state);
            for (device, current) in existing {
                let delivery = Delivery::Device {
                    token,
                    function,
                    context,
                    device,
                    timestamp,
                    current,
                    previous: 0,
                };
                self.invoke_tracked(token, |_| delivery.invoke(false));
            }
        }
        Ok(token)
    }

    pub(crate) fn stop(&self, token: u64) {
        let mut state = self.lock();
        if let Some(registration) = state
            .registrations
            .iter_mut()
            .find(|registration| registration.token == token)
        {
            registration.stopped = true;
            state.pending.retain(|delivery| delivery.token() != token);
        }
    }

    pub(crate) fn unregister(&self, token: u64, timeout: Duration) -> bool {
        let mut state = self.lock();
        let Some(registration) = state
            .registrations
            .iter_mut()
            .find(|registration| registration.token == token)
        else {
            return false;
        };
        registration.stopped = true;
        state.pending.retain(|delivery| delivery.token() != token);
        state.overrun.retain(|&flagged| flagged != token);
        let thread = thread::current().id();
        let limit = deadline(timeout);
        while state
            .running
            .iter()
            .any(|&(running, owner)| running == token && owner != thread)
        {
            state = match limit {
                None => self
                    .settled
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner),
                Some(limit) => {
                    let Some(remaining) = limit.checked_duration_since(Instant::now()) else {
                        return false;
                    };
                    self.settled
                        .wait_timeout(state, remaining)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
            };
        }
        state
            .registrations
            .retain(|registration| registration.token != token);
        true
    }

    pub(crate) fn drain(&self, timeout: Duration) -> bool {
        let thread = thread::current().id();
        let limit = deadline(timeout);
        let mut state = self.lock();
        while !state.pending.is_empty()
            || state.in_flight > 0
            || state.running.iter().any(|&(_, owner)| owner != thread)
        {
            if state.shutdown {
                return state.running.iter().all(|&(_, owner)| owner == thread);
            }
            self.wake.notify_one();
            let remaining = match limit {
                None => Duration::from_millis(50),
                Some(limit) => match limit.checked_duration_since(Instant::now()) {
                    Some(remaining) => remaining.min(Duration::from_millis(50)),
                    None => return false,
                },
            };
            state = self
                .settled
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }
}
