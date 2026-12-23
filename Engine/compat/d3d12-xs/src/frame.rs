use std::{
    ffi::c_void,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

use windows_sys::Win32::Foundation::{E_POINTER, S_FALSE, S_OK};

use super::device::Device;

const DEFAULT_INTERVAL_US: u32 = 16_667;
const ORIGIN: u32 = 0;
const TOKEN_ON_TIMEOUT: u32 = 2;
const EVENT_KINDS: usize = 3;

#[derive(Default)]
pub(super) struct FrameClock {
    state: Mutex<ClockState>,
    interval_changed: Condvar,
}

#[derive(Default)]
struct ClockState {
    timeline: Option<Timeline>,
    token: u64,
}

struct Timeline {
    start: Instant,
    interval_ns: u64,
    consumed: [Instant; EVENT_KINDS],
}

impl Timeline {
    fn new(interval_us: u32, now: Instant) -> Self {
        Self {
            start: now,
            interval_ns: u64::from(interval_us) * 1_000,
            consumed: [now; EVENT_KINDS],
        }
    }

    fn latest_tick(&self, now: Instant) -> Instant {
        let elapsed_ns = now.duration_since(self.start).as_nanos();
        let remainder = (elapsed_ns % u128::from(self.interval_ns)) as u64;
        now - Duration::from_nanos(remainder)
    }
}

impl FrameClock {
    fn set_interval(&self, interval_us: u32) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let interval_us = if interval_us == 0 {
            DEFAULT_INTERVAL_US
        } else {
            interval_us
        };
        state.timeline = Some(Timeline::new(interval_us, Instant::now()));
        drop(state);
        self.interval_changed.notify_all();
    }

    fn wait(&self, kind: u32, timeout_ms: u32, flags: u32) -> (i32, Option<u64>) {
        let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
        let event = (kind as usize).min(EVENT_KINDS - 1);
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let mut armed = None;
        let result = loop {
            let now = Instant::now();
            let timeline = state
                .timeline
                .get_or_insert_with(|| Timeline::new(DEFAULT_INTERVAL_US, now));
            let current = timeline.latest_tick(now);
            let next = current + Duration::from_nanos(timeline.interval_ns);
            let available = timeline.latest_tick(now.min(deadline));
            if available > timeline.consumed[event]
                && (armed == Some(timeline.start) || next <= deadline)
            {
                timeline.consumed[event] = available;
                break S_OK;
            }
            if now >= deadline {
                break S_FALSE;
            }

            armed = (next <= deadline).then_some(timeline.start);
            let duration = next.min(deadline).duration_since(now);
            (state, _) = self
                .interval_changed
                .wait_timeout(state, duration)
                .unwrap_or_else(|error| error.into_inner());
        };
        let token = if kind == ORIGIN && (result == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
            state.token += 1;
            Some(state.token)
        } else {
            None
        };
        (result, token)
    }
}

pub(super) unsafe extern "system" fn set_interval(
    this: *const Device,
    _output: *mut c_void,
    length_us: u32,
    _period: u32,
    _flags: u32,
) -> i32 {
    unsafe { &*this }.frame_clock.set_interval(length_us);
    S_OK
}

pub(super) extern "system" fn schedule(
    _this: *const Device,
    _kind: u32,
    _offset: u32,
    _list: *const c_void,
    _flags: u32,
) -> i32 {
    S_OK
}

pub(super) unsafe extern "system" fn wait(
    this: *const Device,
    kind: u32,
    timeout_ms: u32,
    _list: *const c_void,
    flags: u32,
    token: *mut u64,
) -> i32 {
    if !token.is_aligned() {
        return E_POINTER;
    }
    let (result, origin_token) = unsafe { &*this }.frame_clock.wait(kind, timeout_ms, flags);
    if let Some(value) = origin_token
        && !token.is_null()
    {
        unsafe { token.write(value) };
    }
    result
}

pub(super) unsafe extern "system" fn statistics(
    _this: *const Device,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut c_void,
) -> i32 {
    if !count.is_aligned() {
        return E_POINTER;
    }
    if !count.is_null() {
        unsafe { count.write(0) };
    }
    S_OK
}
