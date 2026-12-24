use std::{
    ffi::c_void,
    sync::atomic::{AtomicU32, Ordering},
};

use windows_sys::{
    Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_POINTER},
    core::GUID,
};

pub(super) const IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);

pub(super) type Out = *mut *mut c_void;
pub(super) type Reserved = extern "system" fn() -> i32;

pub(super) fn same_interface(actual: &GUID, expected: &GUID) -> bool {
    actual.data1 == expected.data1
        && actual.data2 == expected.data2
        && actual.data3 == expected.data3
        && actual.data4 == expected.data4
}

pub(super) unsafe fn prepare_output(iid: *const GUID, out: Out) -> Result<GUID, i32> {
    if out.is_null() || !out.is_aligned() {
        return Err(E_POINTER);
    }
    unsafe { out.write(std::ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() {
        return Err(E_INVALIDARG);
    }
    Ok(unsafe { iid.read() })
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

pub(super) extern "system" fn unsupported() -> i32 {
    E_NOTIMPL
}

pub(super) const fn from_win32(code: u32) -> i32 {
    (0x8007_0000 | code & 0xffff) as i32
}
