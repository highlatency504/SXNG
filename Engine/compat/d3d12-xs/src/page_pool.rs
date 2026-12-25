use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use windows_sys::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY, E_POINTER, S_OK};

use super::device::Device;

const PAGE_BYTES: usize = 64 * 1024;
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

#[link(name = "xmem", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngValidateGraphicsRange(address: usize, bytes: usize, mapped_only: i32) -> i32;
}

#[derive(Default)]
pub(super) struct Pools(Mutex<HashMap<u64, Range<usize>>>);

impl Pools {
    fn register(&self, range: Range<usize>) -> Result<u64, i32> {
        let mut pools = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let status = unsafe { SxngValidateGraphicsRange(range.start, range.len(), 1) };
        if status != S_OK {
            return Err(status);
        }
        pools.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
        let handle = NEXT_HANDLE
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| E_OUTOFMEMORY)?;
        pools.insert(handle, range);
        Ok(handle)
    }

    fn unregister(&self, handle: u64) {
        let mut pools = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pools.remove(&handle);
    }
}

pub(super) unsafe extern "system" fn register(
    this: *const Device,
    address: usize,
    pages: u32,
    out: *mut u64,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    if address == 0 || !address.is_multiple_of(PAGE_BYTES) || pages == 0 {
        return E_INVALIDARG;
    }
    let bytes = pages as usize * PAGE_BYTES;
    let Some(end) = address.checked_add(bytes) else {
        return E_INVALIDARG;
    };
    let pools = unsafe { &(*this).page_pools };
    match pools.register(address..end) {
        Ok(handle) => {
            unsafe { out.write(handle) };
            S_OK
        }
        Err(status) => status,
    }
}

pub(super) unsafe extern "system" fn unregister(this: *const Device, handle: u64) {
    unsafe { &(*this).page_pools }.unregister(handle);
}
