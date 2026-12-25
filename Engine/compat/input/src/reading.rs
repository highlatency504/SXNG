use std::{
    ffi::c_void,
    ops::Deref,
    ptr::{self, NonNull},
    sync::atomic::{AtomicU32, Ordering},
};

use windows_sys::{
    Win32::Foundation::{E_NOINTERFACE, E_POINTER, S_OK},
    core::GUID,
};

use crate::{
    abi::{
        self, ARCADE_STICK_STATE_BYTES, FLIGHT_STICK_STATE_BYTES, GamepadState, KIND_GAMEPAD,
        MOTION_STATE_BYTES, MOUSE_STATE_BYTES, Out, RACING_WHEEL_STATE_BYTES,
        UI_NAVIGATION_STATE_BYTES,
    },
    device::DeviceRef,
};

pub(crate) struct ReadingData {
    pub(crate) sequence: u64,
    pub(crate) timestamp: u64,
    pub(crate) device: DeviceRef,
    pub(crate) gamepad: GamepadState,
}

impl ReadingData {
    pub(crate) fn kind(&self) -> u32 {
        KIND_GAMEPAD
    }
}

#[repr(C)]
struct ReadingObject {
    vtable: &'static Vtable,
    references: AtomicU32,
    data: ReadingData,
}

pub(crate) struct ReadingRef(NonNull<ReadingObject>);

unsafe impl Send for ReadingRef {}
unsafe impl Sync for ReadingRef {}

impl ReadingRef {
    pub(crate) fn new(data: ReadingData) -> Self {
        let object = Box::new(ReadingObject {
            vtable: &VTABLE,
            references: AtomicU32::new(1),
            data,
        });
        Self(NonNull::from(Box::leak(object)))
    }

    pub(crate) unsafe fn from_guest(pointer: *mut c_void) -> Option<Self> {
        let object = NonNull::new(pointer.cast::<ReadingObject>())?;
        if !ptr::eq(unsafe { object.as_ref() }.vtable, &VTABLE) {
            return None;
        }
        unsafe { retain(object.as_ptr()) };
        Some(Self(object))
    }

    pub(crate) fn into_raw(self) -> *mut c_void {
        let pointer = self.as_raw();
        std::mem::forget(self);
        pointer
    }

    pub(crate) fn as_raw(&self) -> *mut c_void {
        self.0.as_ptr().cast()
    }
}

impl Deref for ReadingRef {
    type Target = ReadingData;

    fn deref(&self) -> &ReadingData {
        &unsafe { self.0.as_ref() }.data
    }
}

impl Clone for ReadingRef {
    fn clone(&self) -> Self {
        unsafe { retain(self.0.as_ptr()) };
        Self(self.0)
    }
}

impl Drop for ReadingRef {
    fn drop(&mut self) {
        unsafe { release(self.0.as_ptr()) };
    }
}

type This = *mut ReadingObject;

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(This, *const GUID, Out) -> i32,
    retain: unsafe extern "system" fn(This) -> u32,
    release: unsafe extern "system" fn(This) -> u32,
    kind: unsafe extern "system" fn(This) -> u32,
    sequence: unsafe extern "system" fn(This, u32) -> u64,
    timestamp: unsafe extern "system" fn(This) -> u64,
    device: unsafe extern "system" fn(This, Out),
    raw_report: unsafe extern "system" fn(This, Out) -> bool,
    axis_count: extern "system" fn(This) -> u32,
    axis_state: extern "system" fn(This, u32, *mut f32) -> u32,
    button_count: extern "system" fn(This) -> u32,
    button_state: extern "system" fn(This, u32, *mut bool) -> u32,
    switch_count: extern "system" fn(This) -> u32,
    switch_state: extern "system" fn(This, u32, *mut c_void) -> u32,
    key_count: extern "system" fn(This) -> u32,
    key_state: extern "system" fn(This, u32, *mut c_void) -> u32,
    mouse: unsafe extern "system" fn(This, *mut c_void) -> bool,
    touch_count: extern "system" fn(This) -> u32,
    touch_state: extern "system" fn(This, u32, *mut c_void) -> u32,
    motion: unsafe extern "system" fn(This, *mut c_void) -> bool,
    arcade_stick: unsafe extern "system" fn(This, *mut c_void) -> bool,
    flight_stick: unsafe extern "system" fn(This, *mut c_void) -> bool,
    gamepad: unsafe extern "system" fn(This, *mut GamepadState) -> bool,
    racing_wheel: unsafe extern "system" fn(This, *mut c_void) -> bool,
    ui_navigation: unsafe extern "system" fn(This, *mut c_void) -> bool,
}

const _: () = {
    assert!(std::mem::offset_of!(ReadingObject, vtable) == 0);
    assert!(std::mem::offset_of!(Vtable, gamepad) == 0xb0);
    assert!(size_of::<Vtable>() == 0xc8);
};

static VTABLE: Vtable = Vtable {
    query,
    retain,
    release,
    kind,
    sequence,
    timestamp,
    device,
    raw_report,
    axis_count: zero_count,
    axis_state: zero_axes,
    button_count: zero_count,
    button_state: zero_buttons,
    switch_count: zero_count,
    switch_state: zero_items,
    key_count: zero_count,
    key_state: zero_items,
    mouse,
    touch_count: zero_count,
    touch_state: zero_items,
    motion,
    arcade_stick,
    flight_stick,
    gamepad,
    racing_wheel,
    ui_navigation,
};

fn data<'a>(this: This) -> &'a ReadingData {
    unsafe { &(*this).data }
}

unsafe extern "system" fn query(this: This, iid: *const GUID, out: Out) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() {
        return E_POINTER;
    }
    let iid = unsafe { &*iid };
    if !abi::is_interface(iid, &abi::IUNKNOWN) && !abi::is_interface(iid, &abi::READING) {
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
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn kind(this: This) -> u32 {
    data(this).kind()
}

unsafe extern "system" fn sequence(this: This, kind: u32) -> u64 {
    let data = data(this);
    if kind & data.kind() == 0 {
        0
    } else {
        data.sequence
    }
}

unsafe extern "system" fn timestamp(this: This) -> u64 {
    data(this).timestamp
}

unsafe extern "system" fn device(this: This, out: Out) {
    if !out.is_null() {
        unsafe { out.write(data(this).device.clone().into_raw()) };
    }
}

unsafe extern "system" fn raw_report(_: This, out: Out) -> bool {
    if !out.is_null() {
        unsafe { out.write(ptr::null_mut()) };
    }
    false
}

extern "system" fn zero_count(_: This) -> u32 {
    0
}

extern "system" fn zero_axes(_: This, _: u32, _: *mut f32) -> u32 {
    0
}

extern "system" fn zero_buttons(_: This, _: u32, _: *mut bool) -> u32 {
    0
}

extern "system" fn zero_items(_: This, _: u32, _: *mut c_void) -> u32 {
    0
}

unsafe fn absent(state: *mut c_void, bytes: usize) -> bool {
    if !state.is_null() {
        unsafe { state.cast::<u8>().write_bytes(0, bytes) };
    }
    false
}

unsafe extern "system" fn mouse(_: This, state: *mut c_void) -> bool {
    unsafe { absent(state, MOUSE_STATE_BYTES) }
}

unsafe extern "system" fn motion(_: This, state: *mut c_void) -> bool {
    unsafe { absent(state, MOTION_STATE_BYTES) }
}

unsafe extern "system" fn arcade_stick(_: This, state: *mut c_void) -> bool {
    unsafe { absent(state, ARCADE_STICK_STATE_BYTES) }
}

unsafe extern "system" fn flight_stick(_: This, state: *mut c_void) -> bool {
    unsafe { absent(state, FLIGHT_STICK_STATE_BYTES) }
}

unsafe extern "system" fn racing_wheel(_: This, state: *mut c_void) -> bool {
    unsafe { absent(state, RACING_WHEEL_STATE_BYTES) }
}

unsafe extern "system" fn ui_navigation(_: This, state: *mut c_void) -> bool {
    unsafe { absent(state, UI_NAVIGATION_STATE_BYTES) }
}

unsafe extern "system" fn gamepad(this: This, state: *mut GamepadState) -> bool {
    if state.is_null() {
        return false;
    }
    unsafe { state.write_unaligned(data(this).gamepad) };
    true
}
