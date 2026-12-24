use std::{
    ffi::{c_char, c_void},
    sync::{
        Arc,
        atomic::{AtomicI32, AtomicU32, Ordering},
    },
};

use windows_sys::{
    Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_OUTOFMEMORY, S_OK},
    core::GUID,
};

use super::object::{
    IUNKNOWN, Out, add_reference, prepare_output, remove_reference, same_interface,
};

const E_PENDING: i32 = 0x8000_000a_u32 as i32;

pub(super) struct Statuses(Box<[AtomicI32]>);

impl Statuses {
    pub(super) fn begin(&self, index: u32) -> bool {
        self.store(index, E_PENDING)
    }

    pub(super) fn complete(&self, index: u32, result: i32) -> bool {
        self.store(index, result)
    }

    fn store(&self, index: u32, value: i32) -> bool {
        self.0.get(index as usize).is_some_and(|entry| {
            entry.store(value, Ordering::Release);
            true
        })
    }

    fn result(&self, index: u32) -> i32 {
        self.0
            .get(index as usize)
            .map_or(E_INVALIDARG, |entry| entry.load(Ordering::Acquire))
    }
}

#[repr(C)]
struct StatusArray {
    vtable: &'static Vtable,
    references: AtomicU32,
    interface: GUID,
    statuses: Arc<Statuses>,
}

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(*const StatusArray, *const GUID, Out) -> i32,
    retain: unsafe extern "system" fn(*const StatusArray) -> u32,
    release: unsafe extern "system" fn(*mut StatusArray) -> u32,
    is_complete: unsafe extern "system" fn(*const StatusArray, u32) -> bool,
    get_result: unsafe extern "system" fn(*const StatusArray, u32) -> i32,
}

const _: () = {
    assert!(std::mem::offset_of!(StatusArray, vtable) == 0);
    assert!(size_of::<Vtable>() == 0x28);
};

static VTABLE: Vtable = Vtable {
    query,
    retain,
    release,
    is_complete,
    get_result,
};

pub(super) unsafe fn create(
    capacity: u32,
    _name: *const c_char,
    iid: *const GUID,
    out: Out,
) -> i32 {
    let interface = match unsafe { prepare_output(iid, out) } {
        Ok(interface) => interface,
        Err(error) => return error,
    };
    if capacity == 0 {
        return E_INVALIDARG;
    }
    let mut entries = Vec::new();
    if entries.try_reserve_exact(capacity as usize).is_err() {
        return E_OUTOFMEMORY;
    }
    entries.resize_with(capacity as usize, || AtomicI32::new(E_PENDING));
    let object = Box::new(StatusArray {
        vtable: &VTABLE,
        references: AtomicU32::new(1),
        interface,
        statuses: Arc::new(Statuses(entries.into_boxed_slice())),
    });
    unsafe { out.write(Box::into_raw(object).cast()) };
    S_OK
}

pub(super) unsafe fn statuses(object: *mut c_void) -> Option<Arc<Statuses>> {
    let array = object.cast::<StatusArray>();
    if array.is_null() || !array.is_aligned() {
        return None;
    }
    let vtable = unsafe { array.cast::<*const Vtable>().read() };
    std::ptr::eq(vtable, &VTABLE).then(|| Arc::clone(unsafe { &(*array).statuses }))
}

unsafe extern "system" fn query(this: *const StatusArray, iid: *const GUID, out: Out) -> i32 {
    let requested = match unsafe { prepare_output(iid, out) } {
        Ok(requested) => requested,
        Err(error) => return error,
    };
    if !same_interface(&requested, &IUNKNOWN)
        && !same_interface(&requested, unsafe { &(*this).interface })
    {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast_mut().cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: *const StatusArray) -> u32 {
    add_reference(unsafe { &(*this).references })
}

unsafe extern "system" fn release(this: *mut StatusArray) -> u32 {
    let remaining = remove_reference(unsafe { &(*this).references });
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn is_complete(this: *const StatusArray, index: u32) -> bool {
    unsafe { get_result(this, index) != E_PENDING }
}

unsafe extern "system" fn get_result(this: *const StatusArray, index: u32) -> i32 {
    unsafe { &(*this).statuses }.result(index)
}
