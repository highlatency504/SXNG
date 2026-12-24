use std::{
    ffi::c_char,
    sync::{Mutex, atomic::AtomicU32},
};

use windows_sys::{
    Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_UNEXPECTED, S_OK},
    core::GUID,
};

use super::{
    abi::{QueueDesc, QueueDesc1, Stats},
    lock,
    metrics::METRICS,
    object::{
        IUNKNOWN, Out, Reserved, add_reference, prepare_output, remove_reference, same_interface,
        unsupported,
    },
    queue_object,
    staging::{self, STAGING},
    status_array, storage_file,
};

const XBOX_FACTORY: GUID = GUID::from_u128(0x62959d11_d45f_4884_a0a3_f7862ea243ae);

#[repr(C)]
struct Factory {
    vtable: &'static Vtable,
    references: AtomicU32,
    live_objects: Mutex<usize>,
}

pub(super) struct Registration(());

impl Registration {
    pub(super) fn acquire() -> Self {
        *lock(&FACTORY.live_objects) += 1;
        Self(())
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut live_objects = lock(&FACTORY.live_objects);
        *live_objects -= 1;
        if *live_objects == 0 {
            STAGING.release_idle();
        }
    }
}

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(*const Factory, *const GUID, Out) -> i32,
    retain: unsafe extern "system" fn(*const Factory) -> u32,
    release: unsafe extern "system" fn(*const Factory) -> u32,
    create_queue:
        unsafe extern "system" fn(*const Factory, *const QueueDesc, *const GUID, Out) -> i32,
    open_file: unsafe extern "system" fn(*const Factory, *const u16, *const GUID, Out) -> i32,
    create_status_array:
        unsafe extern "system" fn(*const Factory, u32, *const c_char, *const GUID, Out) -> i32,
    accept_hint: [extern "system" fn(*const Factory, u64) -> i32; 2],
    set_staging: unsafe extern "system" fn(*const Factory, u32) -> i32,
    get_stats: unsafe extern "system" fn(*const Factory, *mut Stats),
    create_queue1:
        unsafe extern "system" fn(*const Factory, *const QueueDesc1, *const GUID, Out) -> i32,
    trailing: [Reserved; 5],
}

const _: () = {
    assert!(std::mem::offset_of!(Factory, vtable) == 0);
    assert!(std::mem::offset_of!(Vtable, set_staging) == 0x40);
    assert!(std::mem::offset_of!(Vtable, create_queue1) == 0x50);
    assert!(size_of::<Vtable>() == 0x80);
};

static FACTORY: Factory = Factory {
    vtable: &Vtable {
        query,
        retain,
        release,
        create_queue,
        open_file,
        create_status_array,
        accept_hint: [accept_hint; 2],
        set_staging,
        get_stats,
        create_queue1,
        trailing: [unsupported; 5],
    },
    references: AtomicU32::new(0),
    live_objects: Mutex::new(0),
};

pub(super) unsafe fn open(iid: *const GUID, out: Out) -> i32 {
    unsafe { get_interface(&FACTORY, iid, out, false) }
}

unsafe fn get_interface(this: *const Factory, iid: *const GUID, out: Out, identity: bool) -> i32 {
    let requested = match unsafe { prepare_output(iid, out) } {
        Ok(requested) => requested,
        Err(error) => return error,
    };
    if !same_interface(&requested, &XBOX_FACTORY)
        && !(identity && same_interface(&requested, &IUNKNOWN))
    {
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

unsafe extern "system" fn retain(this: *const Factory) -> u32 {
    add_reference(unsafe { &(*this).references })
}

unsafe extern "system" fn release(this: *const Factory) -> u32 {
    remove_reference(unsafe { &(*this).references })
}

extern "system" fn accept_hint(_: *const Factory, _: u64) -> i32 {
    S_OK
}

unsafe extern "system" fn set_staging(this: *const Factory, size: u32) -> i32 {
    if !staging::supported(size as usize) {
        return E_INVALIDARG;
    }
    let live_objects = lock(unsafe { &(*this).live_objects });
    if *live_objects != 0 {
        return E_UNEXPECTED;
    }
    STAGING.configure(size as usize);
    S_OK
}

unsafe extern "system" fn get_stats(_: *const Factory, stats: *mut Stats) {
    if !stats.is_null() && stats.is_aligned() {
        unsafe { stats.write(METRICS.snapshot()) };
    }
}

unsafe extern "system" fn create_queue(
    _: *const Factory,
    desc: *const QueueDesc,
    iid: *const GUID,
    out: Out,
) -> i32 {
    unsafe { queue_object::create(desc, iid, out) }
}

unsafe extern "system" fn create_queue1(
    _: *const Factory,
    desc: *const QueueDesc1,
    iid: *const GUID,
    out: Out,
) -> i32 {
    unsafe { queue_object::create1(desc, iid, out) }
}

unsafe extern "system" fn open_file(
    _: *const Factory,
    path: *const u16,
    iid: *const GUID,
    out: Out,
) -> i32 {
    unsafe { storage_file::open(path, iid, out) }
}

unsafe extern "system" fn create_status_array(
    _: *const Factory,
    capacity: u32,
    name: *const c_char,
    iid: *const GUID,
    out: Out,
) -> i32 {
    unsafe { status_array::create(capacity, name, iid, out) }
}
