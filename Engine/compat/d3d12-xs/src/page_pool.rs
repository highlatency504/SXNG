use std::{
    collections::HashMap,
    ops::Range,
    slice,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_OK};

use super::device::Device;

const PAGE_BYTES: usize = 64 * 1024;
const MAX_PAGES: usize = 1 << 21;
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

#[link(name = "xmem", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngValidateGraphicsRange(address: usize, bytes: usize, mapped_only: i32) -> i32;
    fn SxngUpdateGraphicsPageMappings(ranges: *const GraphicsPageMapping, count: usize) -> i32;
}

#[repr(C)]
pub(super) struct MappingBatch {
    destination: usize,
    range_count: u32,
    ranges: *const MappingRange,
}

#[repr(C)]
struct MappingRange {
    kind: u32,
    first_page: u32,
    page_count: u32,
}

const _: () = {
    assert!(size_of::<MappingBatch>() == 24);
    assert!(std::mem::offset_of!(MappingBatch, ranges) == 16);
    assert!(size_of::<MappingRange>() == 12);
    assert!(std::mem::offset_of!(MappingRange, first_page) == 4);
    assert!(std::mem::offset_of!(MappingRange, page_count) == 8);
};

#[repr(C)]
struct GraphicsPageMapping {
    destination: usize,
    source: usize,
    pages: usize,
    kind: u32,
}

pub(super) struct PageMappings(Vec<GraphicsPageMapping>);

impl PageMappings {
    pub(super) unsafe fn read(
        batches: *const MappingBatch,
        count: u32,
        pool: usize,
        pool_pages: u32,
    ) -> Result<Self, i32> {
        let count = count as usize;
        if count == 0 {
            return Ok(Self(Vec::new()));
        }
        if batches.is_null() || !batches.is_aligned() || count > MAX_PAGES {
            return Err(E_INVALIDARG);
        }
        let pool_available = pool != 0
            && pool.is_multiple_of(PAGE_BYTES)
            && pool.checked_add(pool_pages as usize * PAGE_BYTES).is_some();
        let mut mappings = Vec::new();
        let mut total = 0usize;
        for batch in unsafe { slice::from_raw_parts(batches, count) } {
            let count = batch.range_count as usize;
            if count == 0
                || batch.ranges.is_null()
                || !batch.ranges.is_aligned()
                || count > MAX_PAGES
                || batch.destination == 0
                || !batch.destination.is_multiple_of(PAGE_BYTES)
            {
                return Err(E_INVALIDARG);
            }
            mappings.try_reserve(count).map_err(|_| E_OUTOFMEMORY)?;
            let mut destination = batch.destination;
            for range in unsafe { slice::from_raw_parts(batch.ranges, count) } {
                let pages = range.page_count as usize;
                total = total.checked_add(pages).ok_or(E_INVALIDARG)?;
                if pages == 0 || total > MAX_PAGES {
                    return Err(E_INVALIDARG);
                }
                let end = destination
                    .checked_add(pages * PAGE_BYTES)
                    .ok_or(E_INVALIDARG)?;
                let source = match range.kind {
                    0 | 1 => {
                        let needed = if range.kind == 0 { range.page_count } else { 1 };
                        if !pool_available
                            || range
                                .first_page
                                .checked_add(needed)
                                .is_none_or(|last| last > pool_pages)
                        {
                            return Err(E_INVALIDARG);
                        }
                        pool + range.first_page as usize * PAGE_BYTES
                    }
                    2 => 0,
                    3 => {
                        destination = end;
                        continue;
                    }
                    _ => return Err(E_NOTIMPL),
                };
                mappings.push(GraphicsPageMapping {
                    destination,
                    source,
                    pages,
                    kind: range.kind,
                });
                destination = end;
            }
        }
        Ok(Self(mappings))
    }

    pub(super) fn apply(self) -> Result<(), i32> {
        let status = unsafe { SxngUpdateGraphicsPageMappings(self.0.as_ptr(), self.0.len()) };
        if status == S_OK { Ok(()) } else { Err(status) }
    }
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
