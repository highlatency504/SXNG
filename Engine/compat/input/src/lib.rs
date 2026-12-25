#![cfg(all(windows, target_arch = "x86_64"))]

mod abi;
mod clock;
mod desk;
mod device;
mod game_input;
mod hid;
mod host;
mod hub;
mod mapping;
mod raw;
mod reading;
mod sony;

use std::{
    ptr,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

use windows_sys::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY, E_POINTER, S_OK};

use abi::{GamepadState, ILLEGAL_METHOD_CALL, Out, RumbleParams, WAIT_TIMEOUT};
use hub::{Hub, ReplayEvent, Source};
use mapping::Mapping;
use raw::RawMouse;
use sony::Model;

const DEVICE_PATH_LIMIT: usize = 512;

struct Active {
    hub: Option<Arc<Hub>>,
    instances: usize,
}

static ACTIVE: Mutex<Active> = Mutex::new(Active {
    hub: None,
    instances: 0,
});
static SOURCE: AtomicU32 = AtomicU32::new(Source::Host as u32);
static FOCUSED: AtomicBool = AtomicBool::new(true);

fn active() -> MutexGuard<'static, Active> {
    ACTIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn live_hub() -> Option<Arc<Hub>> {
    active().hub.clone()
}

pub(crate) fn release_instance(hub: Arc<Hub>) {
    let retired = {
        let mut active = active();
        active.instances -= 1;
        if active.instances == 0 {
            active.hub.take()
        } else {
            None
        }
    };
    if let Some(retired) = retired {
        retired.shutdown();
    }
    drop(hub);
}

#[unsafe(export_name = "GameInputCreate")]
unsafe extern "system" fn game_input_create(out: Out) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    let mut active = active();
    let hub = match &active.hub {
        Some(hub) => Arc::clone(hub),
        None => {
            let source = if SOURCE.load(Ordering::Acquire) == Source::Replay as u32 {
                Source::Replay
            } else {
                Source::Host
            };
            let Ok(mapping) = Mapping::from_environment() else {
                return E_INVALIDARG;
            };
            let Ok(hub) = Hub::start(source, FOCUSED.load(Ordering::Acquire), mapping) else {
                return E_OUTOFMEMORY;
            };
            active.hub = Some(Arc::clone(&hub));
            hub
        }
    };
    active.instances += 1;
    unsafe { out.write(game_input::create(hub)) };
    S_OK
}

#[unsafe(export_name = "SxngInputSelectSource")]
extern "system" fn select_source(source: u32) -> i32 {
    if source > Source::Replay as u32 {
        return E_INVALIDARG;
    }
    let active = active();
    if active.hub.is_some() {
        return ILLEGAL_METHOD_CALL;
    }
    SOURCE.store(source, Ordering::Release);
    S_OK
}

#[unsafe(export_name = "SxngInputSetFocus")]
extern "system" fn set_focus(focused: u32) -> i32 {
    let focused = focused != 0;
    let active = active();
    FOCUSED.store(focused, Ordering::Release);
    let hub = active.hub.clone();
    drop(active);
    if let Some(hub) = hub {
        hub.set_focus(focused);
    }
    S_OK
}

fn replay_slot(slot: u32) -> Result<(Arc<Hub>, usize), i32> {
    let hub = live_hub().ok_or(ILLEGAL_METHOD_CALL)?;
    if hub.source() != Source::Replay {
        return Err(ILLEGAL_METHOD_CALL);
    }
    let slot = usize::try_from(slot).map_err(|_| E_INVALIDARG)?;
    if slot >= hub.source().slots() {
        return Err(E_INVALIDARG);
    }
    Ok((hub, slot))
}

unsafe fn replay_state(state: *const GamepadState, required: bool) -> Result<GamepadState, i32> {
    if state.is_null() {
        return if required {
            Err(E_POINTER)
        } else {
            Ok(GamepadState::NEUTRAL)
        };
    }
    let state = unsafe { state.read_unaligned() };
    if state.is_valid() {
        Ok(state)
    } else {
        Err(E_INVALIDARG)
    }
}

unsafe fn replay(slot: u32, state: *const GamepadState, connect: bool) -> i32 {
    let (hub, slot) = match replay_slot(slot) {
        Ok(target) => target,
        Err(error) => return error,
    };
    match unsafe { replay_state(state, !connect) } {
        Ok(state) if connect => hub.replay(slot, ReplayEvent::Connect(state)),
        Ok(state) => hub.replay(slot, ReplayEvent::Submit(state)),
        Err(error) => error,
    }
}

#[unsafe(export_name = "SxngInputReplayConnect")]
unsafe extern "system" fn replay_connect(slot: u32, state: *const GamepadState) -> i32 {
    unsafe { replay(slot, state, true) }
}

#[unsafe(export_name = "SxngInputReplaySubmit")]
unsafe extern "system" fn replay_submit(slot: u32, state: *const GamepadState) -> i32 {
    unsafe { replay(slot, state, false) }
}

#[unsafe(export_name = "SxngInputReplayDisconnect")]
extern "system" fn replay_disconnect(slot: u32) -> i32 {
    match replay_slot(slot) {
        Ok((hub, slot)) => hub.replay(slot, ReplayEvent::Disconnect),
        Err(error) => error,
    }
}

#[unsafe(export_name = "SxngInputReplayRumble")]
unsafe extern "system" fn replay_rumble(slot: u32, out: *mut RumbleParams) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(RumbleParams::OFF) };
    let result = replay_slot(slot).and_then(|(hub, slot)| hub.applied_rumble(slot));
    match result {
        Ok(rumble) => {
            unsafe { out.write(rumble) };
            S_OK
        }
        Err(error) => error,
    }
}

fn replay_desk() -> Result<Arc<Hub>, i32> {
    live_hub()
        .filter(|hub| hub.source() == Source::Replay && hub.has_desk())
        .ok_or(ILLEGAL_METHOD_CALL)
}

#[unsafe(export_name = "SxngInputReplayKey")]
extern "system" fn replay_key(make: u32, flags: u32, virtual_key: u32) -> i32 {
    match replay_desk() {
        Ok(hub) => {
            if let Some((code, down)) = raw::key(make, flags, virtual_key) {
                hub.key(code, down);
            }
            S_OK
        }
        Err(error) => error,
    }
}

#[unsafe(export_name = "SxngInputReplayMouse")]
unsafe extern "system" fn replay_mouse(event: *const RawMouse, elapsed: u64) -> i32 {
    match replay_desk() {
        Ok(hub) => {
            if !event.is_null() {
                hub.mouse(&unsafe { event.read_unaligned() }, true);
            }
            hub.advance(elapsed);
            S_OK
        }
        Err(error) => error,
    }
}

#[unsafe(export_name = "SxngInputReplayDevice")]
unsafe extern "system" fn replay_device(
    path: *const u16,
    vendor: u32,
    product: u32,
    input_bytes: u32,
    output_bytes: u32,
) -> i32 {
    let model = u16::try_from(vendor)
        .ok()
        .zip(u16::try_from(product).ok())
        .and_then(|(vendor, product)| Model::find(vendor, product));
    let Some(model) = model.filter(|_| !path.is_null()) else {
        return E_INVALIDARG;
    };
    let units = (0..DEVICE_PATH_LIMIT).map(|index| unsafe { path.add(index).read_unaligned() });
    let mut path: Vec<u16> = units.take_while(|unit| *unit != 0).collect();
    if path.is_empty() || path.len() == DEVICE_PATH_LIMIT {
        return E_INVALIDARG;
    }
    path.push(0);
    match live_hub() {
        Some(hub) => hub.replay_device(hid::Connection {
            path,
            model,
            input_bytes: input_bytes as usize,
            output_bytes: output_bytes as usize,
        }),
        None => ILLEGAL_METHOD_CALL,
    }
}

#[unsafe(export_name = "SxngInputDrain")]
extern "system" fn drain(timeout: u64) -> i32 {
    let Some(hub) = live_hub() else {
        return ILLEGAL_METHOD_CALL;
    };
    if hub.drain(Duration::from_micros(timeout)) {
        S_OK
    } else {
        WAIT_TIMEOUT
    }
}
