use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::{
        Arc, Weak,
        atomic::{AtomicU32, Ordering},
    },
};

use windows_sys::{
    Win32::Foundation::{E_NOINTERFACE, E_NOTIMPL, E_POINTER, S_OK},
    core::GUID,
};

use crate::{
    abi::{
        self, BATTERY_UNKNOWN, BatteryState, DeviceId, DeviceInfo, FAMILY_VIRTUAL, FAMILY_XBOX360,
        InputString, KIND_GAMEPAD, Out, RUMBLE_HOST_MOTORS, RUMBLE_MOTORS, RumbleParams, Usage,
        Version, XBOX_GAMEPAD_LABELS,
    },
    hub::{Hub, Source},
};

pub(crate) struct DeviceCore {
    pub(crate) slot: usize,
    info: DeviceInfo,
    _name: Box<[u8]>,
    _display_name: Box<InputString>,
    status: AtomicU32,
    hub: Weak<Hub>,
}

unsafe impl Send for DeviceCore {}
unsafe impl Sync for DeviceCore {}

impl DeviceCore {
    pub(crate) fn new(source: Source, slot: usize, hub: Weak<Hub>) -> Self {
        let name: Box<[u8]> = format!("Gamepad {}\0", slot + 1).into_bytes().into();
        let length = u32::try_from(name.len() - 1).unwrap_or(0);
        let display_name = Box::new(InputString {
            size_in_bytes: length,
            code_point_count: length,
            data: name.as_ptr(),
        });
        let (family, motors) = match source {
            Source::Host => (FAMILY_XBOX360, RUMBLE_HOST_MOTORS),
            Source::Replay => (FAMILY_VIRTUAL, RUMBLE_MOTORS),
        };
        let id = device_id(source, slot);
        let info = DeviceInfo {
            info_size: size_of::<DeviceInfo>() as u32,
            vendor_id: 0,
            product_id: 0,
            revision_number: 0,
            interface_number: 0,
            collection_number: 0,
            usage: Usage { page: 1, id: 5 },
            hardware_version: Version::default(),
            firmware_version: Version::default(),
            device_id: id,
            device_root_id: id,
            device_family: family,
            capabilities: 0,
            supported_input: KIND_GAMEPAD,
            supported_rumble_motors: motors,
            report_and_control_counts: [0; 12],
            report_and_control_info: [ptr::null(); 12],
            gamepad_info: &XBOX_GAMEPAD_LABELS,
            racing_wheel_info: ptr::null(),
            ui_navigation_info: ptr::null(),
            force_feedback_motor_info: ptr::null(),
            haptic_feedback_motor_info: ptr::null(),
            display_name: &*display_name,
            device_strings: ptr::null(),
            device_descriptor_data: ptr::null(),
            supported_system_buttons: 0,
        };
        Self {
            slot,
            info,
            _name: name,
            _display_name: display_name,
            status: AtomicU32::new(0),
            hub,
        }
    }

    pub(crate) fn id(&self) -> &DeviceId {
        &self.info.device_id
    }

    pub(crate) fn rumble_motors(&self) -> u32 {
        self.info.supported_rumble_motors
    }

    pub(crate) fn hub_ptr(&self) -> *const Hub {
        self.hub.as_ptr()
    }

    pub(crate) fn status(&self) -> u32 {
        self.status.load(Ordering::Acquire)
    }

    pub(crate) fn replace_status(&self, status: u32) -> u32 {
        self.status.swap(status, Ordering::AcqRel)
    }
}

fn device_id(source: Source, slot: usize) -> DeviceId {
    let mut id = [0; 32];
    id[..4].copy_from_slice(b"SXNG");
    id[4] = source as u8;
    id[5] = slot as u8;
    id
}

#[repr(C)]
struct DeviceObject {
    vtable: &'static Vtable,
    references: AtomicU32,
    core: Arc<DeviceCore>,
}

pub(crate) struct DeviceRef(NonNull<DeviceObject>);

unsafe impl Send for DeviceRef {}
unsafe impl Sync for DeviceRef {}

impl DeviceRef {
    pub(crate) fn new(core: DeviceCore) -> Self {
        let object = Box::new(DeviceObject {
            vtable: &VTABLE,
            references: AtomicU32::new(1),
            core: Arc::new(core),
        });
        Self(NonNull::from(Box::leak(object)))
    }

    pub(crate) unsafe fn from_guest(pointer: *mut c_void) -> Option<Self> {
        let object = NonNull::new(pointer.cast::<DeviceObject>())?;
        if !ptr::eq(unsafe { object.as_ref() }.vtable, &VTABLE) {
            return None;
        }
        unsafe { object.as_ref() }
            .references
            .fetch_add(1, Ordering::Relaxed);
        Some(Self(object))
    }

    pub(crate) fn core(&self) -> &Arc<DeviceCore> {
        &self.object().core
    }

    pub(crate) fn into_raw(self) -> *mut c_void {
        let pointer = self.0.as_ptr().cast();
        std::mem::forget(self);
        pointer
    }

    pub(crate) fn as_raw(&self) -> *mut c_void {
        self.0.as_ptr().cast()
    }

    fn object(&self) -> &DeviceObject {
        unsafe { self.0.as_ref() }
    }
}

impl Clone for DeviceRef {
    fn clone(&self) -> Self {
        self.object().references.fetch_add(1, Ordering::Relaxed);
        Self(self.0)
    }
}

impl Drop for DeviceRef {
    fn drop(&mut self) {
        unsafe { release(self.0.as_ptr()) };
    }
}

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(*mut DeviceObject, *const GUID, Out) -> i32,
    retain: unsafe extern "system" fn(*mut DeviceObject) -> u32,
    release: unsafe extern "system" fn(*mut DeviceObject) -> u32,
    info: unsafe extern "system" fn(*mut DeviceObject) -> *const DeviceInfo,
    status: unsafe extern "system" fn(*mut DeviceObject) -> u32,
    battery: unsafe extern "system" fn(*mut DeviceObject, *mut BatteryState),
    create_force_feedback:
        unsafe extern "system" fn(*mut DeviceObject, u32, *const c_void, Out) -> i32,
    motor_powered: extern "system" fn(*mut DeviceObject, u32) -> bool,
    motor_gain: extern "system" fn(*mut DeviceObject, u32, f32),
    haptic: extern "system" fn(*mut DeviceObject, u32, *const c_void) -> i32,
    rumble: unsafe extern "system" fn(*mut DeviceObject, *const RumbleParams),
    synchronization: extern "system" fn(*mut DeviceObject, bool),
    synchronization_hint: extern "system" fn(*mut DeviceObject),
    power_off: extern "system" fn(*mut DeviceObject),
    create_raw_report: unsafe extern "system" fn(*mut DeviceObject, u32, u32, Out) -> i32,
    raw_feature: unsafe extern "system" fn(*mut DeviceObject, u32, Out) -> i32,
    set_raw_feature: extern "system" fn(*mut DeviceObject, *mut c_void) -> i32,
    raw_output: extern "system" fn(*mut DeviceObject, *mut c_void) -> i32,
    raw_output_response: unsafe extern "system" fn(*mut DeviceObject, *mut c_void, Out) -> i32,
    raw_control: unsafe extern "system" fn(
        *mut DeviceObject,
        u32,
        usize,
        *const c_void,
        usize,
        *mut c_void,
        *mut usize,
    ) -> i32,
    acquire_raw: extern "system" fn(*mut DeviceObject, u64) -> bool,
    release_raw: extern "system" fn(*mut DeviceObject),
}

const _: () = {
    assert!(std::mem::offset_of!(DeviceObject, vtable) == 0);
    assert!(std::mem::offset_of!(Vtable, rumble) == 0x50);
    assert!(std::mem::offset_of!(Vtable, create_raw_report) == 0x70);
    assert!(size_of::<Vtable>() == 0xb0);
};

static VTABLE: Vtable = Vtable {
    query,
    retain,
    release,
    info,
    status,
    battery,
    create_force_feedback,
    motor_powered,
    motor_gain,
    haptic,
    rumble,
    synchronization,
    synchronization_hint,
    power_off,
    create_raw_report,
    raw_feature,
    set_raw_feature,
    raw_output,
    raw_output_response,
    raw_control,
    acquire_raw,
    release_raw,
};

unsafe extern "system" fn query(this: *mut DeviceObject, iid: *const GUID, out: Out) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() {
        return E_POINTER;
    }
    let iid = unsafe { &*iid };
    if !abi::is_interface(iid, &abi::IUNKNOWN) && !abi::is_interface(iid, &abi::DEVICE) {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: *mut DeviceObject) -> u32 {
    unsafe { &*this }.references.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release(this: *mut DeviceObject) -> u32 {
    let remaining = unsafe { &*this }.references.fetch_sub(1, Ordering::AcqRel) - 1;
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn info(this: *mut DeviceObject) -> *const DeviceInfo {
    &unsafe { &*this }.core.info
}

unsafe extern "system" fn status(this: *mut DeviceObject) -> u32 {
    unsafe { &*this }.core.status()
}

unsafe extern "system" fn battery(_: *mut DeviceObject, state: *mut BatteryState) {
    if !state.is_null() {
        unsafe {
            state.write(BatteryState {
                charge_rate: 0.0,
                max_charge_rate: 0.0,
                remaining_capacity: 0.0,
                full_charge_capacity: 0.0,
                status: BATTERY_UNKNOWN,
            });
        }
    }
}

unsafe extern "system" fn create_force_feedback(
    _: *mut DeviceObject,
    _: u32,
    _: *const c_void,
    out: Out,
) -> i32 {
    unsafe { unsupported(out) }
}

extern "system" fn motor_powered(_: *mut DeviceObject, _: u32) -> bool {
    false
}

extern "system" fn motor_gain(_: *mut DeviceObject, _: u32, _: f32) {}

extern "system" fn haptic(_: *mut DeviceObject, _: u32, _: *const c_void) -> i32 {
    E_NOTIMPL
}

unsafe extern "system" fn rumble(this: *mut DeviceObject, params: *const RumbleParams) {
    let requested = if params.is_null() {
        RumbleParams::OFF
    } else {
        unsafe { params.read_unaligned() }
    };
    let core = &unsafe { &*this }.core;
    if let Some(hub) = core.hub.upgrade() {
        hub.set_rumble(core.slot, requested.clamped());
    }
}

extern "system" fn synchronization(_: *mut DeviceObject, _: bool) {}

extern "system" fn synchronization_hint(_: *mut DeviceObject) {}

extern "system" fn power_off(_: *mut DeviceObject) {}

unsafe extern "system" fn create_raw_report(_: *mut DeviceObject, _: u32, _: u32, out: Out) -> i32 {
    unsafe { unsupported(out) }
}

unsafe extern "system" fn raw_feature(_: *mut DeviceObject, _: u32, out: Out) -> i32 {
    unsafe { unsupported(out) }
}

extern "system" fn set_raw_feature(_: *mut DeviceObject, _: *mut c_void) -> i32 {
    E_NOTIMPL
}

extern "system" fn raw_output(_: *mut DeviceObject, _: *mut c_void) -> i32 {
    E_NOTIMPL
}

unsafe extern "system" fn raw_output_response(
    _: *mut DeviceObject,
    _: *mut c_void,
    out: Out,
) -> i32 {
    unsafe { unsupported(out) }
}

unsafe extern "system" fn raw_control(
    _: *mut DeviceObject,
    _: u32,
    _: usize,
    _: *const c_void,
    _: usize,
    _: *mut c_void,
    written: *mut usize,
) -> i32 {
    if !written.is_null() {
        unsafe { written.write(0) };
    }
    E_NOTIMPL
}

extern "system" fn acquire_raw(_: *mut DeviceObject, _: u64) -> bool {
    false
}

extern "system" fn release_raw(_: *mut DeviceObject) {}

pub(crate) unsafe fn unsupported(out: Out) -> i32 {
    if !out.is_null() {
        unsafe { out.write(ptr::null_mut()) };
    }
    E_NOTIMPL
}
