use std::{
    ffi::c_void,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

use windows_sys::{
    Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_POINTER, S_OK},
    core::GUID,
};

use crate::{
    abi::{self, DEVICE_NOT_FOUND, DeviceCallback, DeviceId, FOCUS_POLICIES, Out, ReadingCallback},
    clock,
    device::{DeviceCore, DeviceRef, unsupported},
    hub::Hub,
    reading::ReadingRef,
};

#[repr(C)]
struct GameInput {
    vtable: &'static Vtable,
    references: AtomicU32,
    hub: Arc<Hub>,
}

pub(crate) fn create(hub: Arc<Hub>) -> *mut c_void {
    let object = Box::new(GameInput {
        vtable: &VTABLE,
        references: AtomicU32::new(1),
        hub,
    });
    Box::into_raw(object).cast()
}

type This = *mut GameInput;

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(This, *const GUID, Out) -> i32,
    retain: unsafe extern "system" fn(This) -> u32,
    release: unsafe extern "system" fn(This) -> u32,
    timestamp: extern "system" fn(This) -> u64,
    current: unsafe extern "system" fn(This, u32, *mut c_void, Out) -> i32,
    next: unsafe extern "system" fn(This, *mut c_void, u32, *mut c_void, Out) -> i32,
    previous: unsafe extern "system" fn(This, *mut c_void, u32, *mut c_void, Out) -> i32,
    temporal: unsafe extern "system" fn(This, u64, *mut c_void, Out) -> i32,
    register_reading: unsafe extern "system" fn(
        This,
        *mut c_void,
        u32,
        f32,
        *mut c_void,
        Option<ReadingCallback>,
        *mut u64,
    ) -> i32,
    register_device: unsafe extern "system" fn(
        This,
        *mut c_void,
        u32,
        u32,
        u32,
        *mut c_void,
        Option<DeviceCallback>,
        *mut u64,
    ) -> i32,
    register_system_button: unsafe extern "system" fn(
        This,
        *mut c_void,
        u32,
        *mut c_void,
        *const c_void,
        *mut u64,
    ) -> i32,
    register_keyboard_layout:
        unsafe extern "system" fn(This, *mut c_void, *mut c_void, *const c_void, *mut u64) -> i32,
    stop: unsafe extern "system" fn(This, u64),
    unregister: unsafe extern "system" fn(This, u64, u64) -> bool,
    dispatcher: unsafe extern "system" fn(This, Out) -> i32,
    aggregate: unsafe extern "system" fn(This, u32, Out) -> i32,
    from_id: unsafe extern "system" fn(This, *const DeviceId, Out) -> i32,
    from_object: unsafe extern "system" fn(This, *mut c_void, Out) -> i32,
    from_handle: unsafe extern "system" fn(This, *mut c_void, Out) -> i32,
    from_string: unsafe extern "system" fn(This, *const u16, Out) -> i32,
    oem: extern "system" fn(This, u16, u16, u8, u8) -> i32,
    focus_policy: unsafe extern "system" fn(This, u32),
}

const _: () = {
    assert!(std::mem::offset_of!(GameInput, vtable) == 0);
    assert!(std::mem::offset_of!(Vtable, register_reading) == 0x40);
    assert!(std::mem::offset_of!(Vtable, from_id) == 0x80);
    assert!(size_of::<Vtable>() == 0xb0);
};

static VTABLE: Vtable = Vtable {
    query,
    retain,
    release,
    timestamp,
    current,
    next,
    previous,
    temporal,
    register_reading,
    register_device,
    register_system_button,
    register_keyboard_layout,
    stop,
    unregister,
    dispatcher,
    aggregate,
    from_id,
    from_object,
    from_handle,
    from_string,
    oem,
    focus_policy,
};

fn hub(this: This) -> Arc<Hub> {
    Arc::clone(unsafe { &(*this).hub })
}

enum Filter {
    Any,
    Device(Arc<DeviceCore>),
}

impl Filter {
    unsafe fn parse(hub: &Hub, device: *mut c_void) -> Result<Self, i32> {
        if device.is_null() {
            return Ok(Self::Any);
        }
        let device = unsafe { DeviceRef::from_guest(device) }.ok_or(E_INVALIDARG)?;
        if !hub.owns_device(device.core()) {
            return Err(DEVICE_NOT_FOUND);
        }
        Ok(Self::Device(Arc::clone(device.core())))
    }

    fn as_option(&self) -> Option<&Arc<DeviceCore>> {
        match self {
            Self::Any => None,
            Self::Device(device) => Some(device),
        }
    }

    fn into_option(self) -> Option<Arc<DeviceCore>> {
        match self {
            Self::Any => None,
            Self::Device(device) => Some(device),
        }
    }
}

unsafe fn deliver(out: Out, result: Result<ReadingRef, i32>) -> i32 {
    match result {
        Ok(reading) => {
            unsafe { out.write(reading.into_raw()) };
            S_OK
        }
        Err(error) => error,
    }
}

unsafe fn prepare(out: Out) -> Result<(), i32> {
    if out.is_null() {
        return Err(E_POINTER);
    }
    unsafe { out.write(ptr::null_mut()) };
    Ok(())
}

unsafe fn clear_token(token: *mut u64) {
    if !token.is_null() {
        unsafe { token.write(0) };
    }
}

unsafe fn issue(token: *mut u64, issued: Result<u64, i32>) -> i32 {
    match issued {
        Ok(issued) => {
            if !token.is_null() {
                unsafe { token.write(issued) };
            }
            S_OK
        }
        Err(error) => error,
    }
}

unsafe extern "system" fn query(this: This, iid: *const GUID, out: Out) -> i32 {
    if let Err(error) = unsafe { prepare(out) } {
        return error;
    }
    if iid.is_null() {
        return E_POINTER;
    }
    let iid = unsafe { &*iid };
    if !abi::is_interface(iid, &abi::IUNKNOWN) && !abi::is_interface(iid, &abi::GAME_INPUT) {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: This) -> u32 {
    unsafe { &*this }.references.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release(this: This) -> u32 {
    let remaining = unsafe { &*this }.references.fetch_sub(1, Ordering::AcqRel) - 1;
    if remaining == 0 {
        let object = unsafe { Box::from_raw(this) };
        crate::release_instance(object.hub);
    }
    remaining
}

extern "system" fn timestamp(_: This) -> u64 {
    clock::microseconds()
}

unsafe extern "system" fn current(this: This, kind: u32, device: *mut c_void, out: Out) -> i32 {
    if let Err(error) = unsafe { prepare(out) } {
        return error;
    }
    let hub = hub(this);
    let result = unsafe { Filter::parse(&hub, device) }
        .and_then(|filter| hub.current(kind, filter.as_option()));
    unsafe { deliver(out, result) }
}

unsafe fn adjacent(
    this: This,
    reference: *mut c_void,
    kind: u32,
    device: *mut c_void,
    out: Out,
    forward: bool,
) -> i32 {
    if let Err(error) = unsafe { prepare(out) } {
        return error;
    }
    let Some(reference) = (unsafe { ReadingRef::from_guest(reference) }) else {
        return E_INVALIDARG;
    };
    let hub = hub(this);
    let result = unsafe { Filter::parse(&hub, device) }
        .and_then(|filter| hub.adjacent(&reference, kind, filter.as_option(), forward));
    unsafe { deliver(out, result) }
}

unsafe extern "system" fn next(
    this: This,
    reference: *mut c_void,
    kind: u32,
    device: *mut c_void,
    out: Out,
) -> i32 {
    unsafe { adjacent(this, reference, kind, device, out, true) }
}

unsafe extern "system" fn previous(
    this: This,
    reference: *mut c_void,
    kind: u32,
    device: *mut c_void,
    out: Out,
) -> i32 {
    unsafe { adjacent(this, reference, kind, device, out, false) }
}

unsafe extern "system" fn temporal(
    this: This,
    timestamp: u64,
    device: *mut c_void,
    out: Out,
) -> i32 {
    if let Err(error) = unsafe { prepare(out) } {
        return error;
    }
    let hub = hub(this);
    let result = match unsafe { Filter::parse(&hub, device) } {
        Ok(Filter::Device(device)) => hub.temporal(timestamp, &device),
        Ok(Filter::Any) => Err(E_INVALIDARG),
        Err(error) => Err(error),
    };
    unsafe { deliver(out, result) }
}

unsafe extern "system" fn register_reading(
    this: This,
    device: *mut c_void,
    kind: u32,
    threshold: f32,
    context: *mut c_void,
    function: Option<ReadingCallback>,
    token: *mut u64,
) -> i32 {
    unsafe { clear_token(token) };
    let Some(function) = function else {
        return E_INVALIDARG;
    };
    if !threshold.is_finite() || threshold < 0.0 {
        return E_INVALIDARG;
    }
    let hub = hub(this);
    let filter = match unsafe { Filter::parse(&hub, device) } {
        Ok(filter) => filter,
        Err(error) => return error,
    };
    let issued = hub.register_reading(
        filter.into_option(),
        kind,
        threshold,
        context as usize,
        function,
    );
    unsafe { issue(token, issued) }
}

unsafe extern "system" fn register_device(
    this: This,
    device: *mut c_void,
    kind: u32,
    filter: u32,
    enumeration: u32,
    context: *mut c_void,
    function: Option<DeviceCallback>,
    token: *mut u64,
) -> i32 {
    unsafe { clear_token(token) };
    let Some(function) = function else {
        return E_INVALIDARG;
    };
    if enumeration > abi::ENUMERATE_BLOCKING {
        return E_INVALIDARG;
    }
    let hub = hub(this);
    let device = match unsafe { Filter::parse(&hub, device) } {
        Ok(device) => device,
        Err(error) => return error,
    };
    let issued = hub.register_device(
        device.into_option(),
        kind,
        filter,
        enumeration,
        context as usize,
        function,
    );
    unsafe { issue(token, issued) }
}

unsafe extern "system" fn register_system_button(
    _: This,
    _: *mut c_void,
    _: u32,
    _: *mut c_void,
    _: *const c_void,
    token: *mut u64,
) -> i32 {
    unsafe { clear_token(token) };
    windows_sys::Win32::Foundation::E_NOTIMPL
}

unsafe extern "system" fn register_keyboard_layout(
    _: This,
    _: *mut c_void,
    _: *mut c_void,
    _: *const c_void,
    token: *mut u64,
) -> i32 {
    unsafe { clear_token(token) };
    windows_sys::Win32::Foundation::E_NOTIMPL
}

unsafe extern "system" fn stop(this: This, token: u64) {
    hub(this).stop(token);
}

unsafe extern "system" fn unregister(this: This, token: u64, timeout: u64) -> bool {
    hub(this).unregister(token, Duration::from_micros(timeout))
}

unsafe extern "system" fn dispatcher(_: This, out: Out) -> i32 {
    unsafe { unsupported(out) }
}

unsafe extern "system" fn aggregate(_: This, _: u32, out: Out) -> i32 {
    unsafe { unsupported(out) }
}

unsafe extern "system" fn from_id(this: This, id: *const DeviceId, out: Out) -> i32 {
    if let Err(error) = unsafe { prepare(out) } {
        return error;
    }
    if id.is_null() {
        return E_POINTER;
    }
    let id = unsafe { id.read_unaligned() };
    match hub(this).find(&id) {
        Some(device) => {
            unsafe { out.write(device.into_raw()) };
            S_OK
        }
        None => DEVICE_NOT_FOUND,
    }
}

unsafe extern "system" fn from_object(_: This, _: *mut c_void, out: Out) -> i32 {
    unsafe { unsupported(out) }
}

unsafe extern "system" fn from_handle(_: This, _: *mut c_void, out: Out) -> i32 {
    unsafe { unsupported(out) }
}

unsafe extern "system" fn from_string(_: This, _: *const u16, out: Out) -> i32 {
    unsafe { unsupported(out) }
}

extern "system" fn oem(_: This, _: u16, _: u16, _: u8, _: u8) -> i32 {
    windows_sys::Win32::Foundation::E_NOTIMPL
}

unsafe extern "system" fn focus_policy(this: This, policy: u32) {
    hub(this).set_policy(policy & FOCUS_POLICIES);
}
