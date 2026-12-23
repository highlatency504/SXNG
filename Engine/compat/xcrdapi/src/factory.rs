use std::{
    ffi::{c_char, c_void},
    ptr,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
};

use windows_sys::{
    Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, E_UNEXPECTED, S_OK},
    core::GUID,
};

const XBOX_FACTORY: GUID = GUID::from_u128(0x62959d11_d45f_4884_a0a3_f7862ea243ae);
pub(super) const IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const DEFAULT_STAGING_BYTES: u32 = 32 << 20;

pub(super) type Out = *mut *mut c_void;
pub(super) type Reserved = extern "system" fn() -> i32;

#[repr(C)]
struct Factory {
    vtable: &'static Vtable,
    references: AtomicU32,
    config: Mutex<Config>,
}

struct Config {
    staging_bytes: u32,
    live_files: usize,
}

pub(super) struct FileRegistration;

impl FileRegistration {
    pub(super) fn acquire() -> Self {
        let mut config = FACTORY
            .config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        config.live_files += 1;
        Self
    }
}

impl Drop for FileRegistration {
    fn drop(&mut self) {
        let mut config = FACTORY
            .config
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        config.live_files -= 1;
    }
}

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(*const Factory, *const GUID, Out) -> i32,
    retain: unsafe extern "system" fn(*const Factory) -> u32,
    release: unsafe extern "system" fn(*const Factory) -> u32,
    legacy_queue: Reserved,
    open_file: unsafe extern "system" fn(*const Factory, *const u16, *const GUID, Out) -> i32,
    status_array:
        unsafe extern "system" fn(*const Factory, u32, *const c_char, *const GUID, Out) -> i32,
    reserved: [Reserved; 2],
    set_staging: unsafe extern "system" fn(*const Factory, u32) -> i32,
    reserved_after_staging: Reserved,
    queue: unsafe extern "system" fn(*const Factory, *const c_void, *const GUID, Out) -> i32,
    trailing: [Reserved; 5],
}

const _: () = {
    assert!(std::mem::offset_of!(Factory, vtable) == 0);
    assert!(std::mem::offset_of!(Vtable, set_staging) == 0x40);
    assert!(std::mem::offset_of!(Vtable, queue) == 0x50);
    assert!(size_of::<Vtable>() == 0x80);
};

static FACTORY: Factory = Factory {
    vtable: &Vtable {
        query,
        retain,
        release,
        legacy_queue: unsupported,
        open_file,
        status_array,
        reserved: [unsupported; 2],
        set_staging,
        reserved_after_staging: unsupported,
        queue,
        trailing: [unsupported; 5],
    },
    references: AtomicU32::new(0),
    config: Mutex::new(Config {
        staging_bytes: DEFAULT_STAGING_BYTES,
        live_files: 0,
    }),
};

pub(super) fn same_interface(actual: &GUID, expected: &GUID) -> bool {
    actual.data1 == expected.data1
        && actual.data2 == expected.data2
        && actual.data3 == expected.data3
        && actual.data4 == expected.data4
}

pub(super) unsafe fn open(iid: *const GUID, out: Out) -> i32 {
    unsafe { get_interface(&FACTORY, iid, out, false) }
}

unsafe fn get_interface(this: *const Factory, iid: *const GUID, out: Out, identity: bool) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if !(same_interface(iid, &XBOX_FACTORY) || identity && same_interface(iid, &IUNKNOWN)) {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast_mut().cast());
    }
    S_OK
}

unsafe extern "system" fn query(this: *const Factory, iid: *const GUID, out: Out) -> i32 {
    unsafe { get_interface(this, iid, out, true) }
}

pub(super) fn add_reference(references: &AtomicU32) -> u32 {
    references
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
            count.checked_add(1)
        })
        .map_or(u32::MAX, |previous| previous + 1)
}

pub(super) fn remove_reference(references: &AtomicU32) -> u32 {
    references
        .try_update(Ordering::AcqRel, Ordering::Relaxed, |count| {
            count.checked_sub(1)
        })
        .map_or(0, |previous| previous - 1)
}

unsafe extern "system" fn retain(this: *const Factory) -> u32 {
    add_reference(&unsafe { &*this }.references)
}

unsafe extern "system" fn release(this: *const Factory) -> u32 {
    remove_reference(&unsafe { &*this }.references)
}

unsafe extern "system" fn set_staging(this: *const Factory, size: u32) -> i32 {
    if size != DEFAULT_STAGING_BYTES && size != 0 {
        return E_INVALIDARG;
    }
    let mut config = unsafe { &*this }
        .config
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if config.live_files != 0 {
        return E_UNEXPECTED;
    }
    config.staging_bytes = size;
    S_OK
}

pub(super) extern "system" fn unsupported() -> i32 {
    E_NOTIMPL
}

unsafe fn unsupported_output(out: Out) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    E_NOTIMPL
}

unsafe extern "system" fn open_file(
    _: *const Factory,
    path: *const u16,
    iid: *const GUID,
    out: Out,
) -> i32 {
    unsafe { super::storage_file::open(path, iid, out) }
}

unsafe extern "system" fn status_array(
    _: *const Factory,
    _: u32,
    _: *const c_char,
    _: *const GUID,
    out: Out,
) -> i32 {
    unsafe { unsupported_output(out) }
}

unsafe extern "system" fn queue(
    _: *const Factory,
    _: *const c_void,
    _: *const GUID,
    out: Out,
) -> i32 {
    unsafe { unsupported_output(out) }
}
