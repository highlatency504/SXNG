use std::{
    collections::BTreeMap,
    ffi::c_void,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr, slice,
    sync::{Arc, Mutex, MutexGuard},
};

use windows_sys::Win32::{
    Foundation::{
        E_FAIL, E_INVALIDARG, ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY,
        ERROR_NOT_SUPPORTED, GetLastError, INVALID_HANDLE_VALUE, S_OK,
    },
    System::{
        Diagnostics::Debug::ReadProcessMemory,
        Memory::{CreateFileMappingW, PAGE_READWRITE, SEC_RESERVE},
    },
};

use super::{
    XBOX_PHYSICAL_PAGE_BYTES,
    mapping::{Mappings, SectionPage},
};

const FRAMES_PER_PAGE: usize = XBOX_PHYSICAL_PAGE_BYTES >> 12;
const FIRST_FRAME: usize = 0x10_0000;
const FRAME_LIMIT: usize = 1 << 25;
const MAX_PAGES: usize = (FRAME_LIMIT - FIRST_FRAME) / FRAMES_PER_PAGE;
const WRITE_COMBINED_HEAP: u64 = 0x280;
const WORD_BITS: usize = u64::BITS as usize;

struct Batch {
    first_frame: usize,
    page_count: usize,
    released: Vec<u64>,
    remaining: usize,
    section: Arc<OwnedHandle>,
}

impl Batch {
    fn reserve(count: usize) -> Result<Self, u32> {
        let words = count.div_ceil(WORD_BITS);
        let mut released = Vec::new();
        released
            .try_reserve_exact(words)
            .map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
        released.resize(words, 0);

        let bytes = (count * XBOX_PHYSICAL_PAGE_BYTES) as u64;
        let section = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                ptr::null(),
                PAGE_READWRITE | SEC_RESERVE,
                (bytes >> 32) as u32,
                bytes as u32,
                ptr::null(),
            )
        };
        if section.is_null() {
            return Err(unsafe { GetLastError() });
        }
        Ok(Self {
            first_frame: 0,
            page_count: count,
            released,
            remaining: count,
            section: Arc::new(unsafe { OwnedHandle::from_raw_handle(section) }),
        })
    }

    fn release(&mut self, frame: usize) {
        let index = (frame - self.first_frame) / FRAMES_PER_PAGE;
        if index >= self.page_count {
            return;
        }
        let word = &mut self.released[index / WORD_BITS];
        let mask = 1 << (index % WORD_BITS);
        if *word & mask == 0 {
            *word |= mask;
            self.remaining -= 1;
        }
    }

    fn page(&self, frame: usize) -> Option<SectionPage> {
        let index = (frame - self.first_frame) / FRAMES_PER_PAGE;
        if index >= self.page_count
            || self.released[index / WORD_BITS] & (1 << (index % WORD_BITS)) != 0
        {
            return None;
        }
        Some(SectionPage {
            section: Arc::clone(&self.section),
            index,
        })
    }
}

struct Registry {
    next_frame: usize,
    batches: Vec<Batch>,
    mappings: Mappings,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    next_frame: FIRST_FRAME,
    batches: Vec::new(),
    mappings: Mappings::new(),
});

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(super) fn register_reservation(base: usize, size: usize) {
    registry().mappings.reserve(base, size);
}

pub(super) fn contains_reservation(base: usize, size: usize) -> bool {
    registry().mappings.contains(base, size)
}

#[unsafe(export_name = "SxngValidateGraphicsRange")]
extern "system" fn validate_graphics_range(address: usize, bytes: usize, mapped_only: i32) -> i32 {
    let registry = registry();
    if bytes == 0
        || !registry.mappings.contains(address, bytes)
        || (mapped_only != 0 && !registry.mappings.mapped(address, bytes))
    {
        return E_INVALIDARG;
    }
    S_OK
}

#[unsafe(export_name = "SxngReadGraphicsRange")]
unsafe extern "system" fn read_graphics_range(
    address: usize,
    bytes: usize,
    out: *mut c_void,
) -> i32 {
    let registry = registry();
    if out.is_null() || bytes == 0 || !registry.mappings.mapped(address, bytes) {
        return E_INVALIDARG;
    }
    let mut read = 0;
    let status = unsafe {
        ReadProcessMemory(
            INVALID_HANDLE_VALUE,
            ptr::with_exposed_provenance(address),
            out,
            bytes,
            &mut read,
        )
    };
    if status != 0 && read == bytes {
        S_OK
    } else {
        E_FAIL
    }
}

impl Registry {
    fn insert(&mut self, mut batch: Batch) -> Result<usize, u32> {
        let first = self.next_frame;
        let end = first + batch.page_count * FRAMES_PER_PAGE;
        if end > FRAME_LIMIT {
            return Err(ERROR_NOT_ENOUGH_MEMORY);
        }
        self.batches
            .try_reserve(1)
            .map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
        batch.first_frame = first;
        self.batches.push(batch);
        self.next_frame = end;
        Ok(first)
    }

    fn release(&mut self, frame: usize) {
        if !frame.is_multiple_of(FRAMES_PER_PAGE) {
            return;
        }
        let Some(index) = self
            .batches
            .partition_point(|batch| batch.first_frame <= frame)
            .checked_sub(1)
        else {
            return;
        };
        let batch = &mut self.batches[index];
        batch.release(frame);
        if batch.remaining == 0 {
            self.batches.remove(index);
        }
    }

    fn page(&self, frame: usize) -> Result<SectionPage, u32> {
        if !frame.is_multiple_of(FRAMES_PER_PAGE) {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let index = self
            .batches
            .partition_point(|batch| batch.first_frame <= frame)
            .checked_sub(1)
            .ok_or(ERROR_INVALID_PARAMETER)?;
        self.batches[index]
            .page(frame)
            .ok_or(ERROR_INVALID_PARAMETER)
    }

    fn mapped_request(
        &mut self,
        request: impl Iterator<Item = (usize, Option<usize>)>,
    ) -> Result<(), u32> {
        let mut changes = BTreeMap::new();
        for (address, frame) in request {
            changes.insert(address, frame.map(|frame| self.page(frame)).transpose()?);
        }
        self.mappings.update(changes)
    }
}

pub(super) unsafe fn allocate(flags: u64, count: *mut usize, pages: *mut usize) -> i32 {
    if !matches!(flags, 0 | WRITE_COMBINED_HEAP) {
        return super::error(ERROR_NOT_SUPPORTED);
    }
    if count.is_null() || !count.is_aligned() || pages.is_null() || !pages.is_aligned() {
        return super::error(ERROR_INVALID_PARAMETER);
    }
    let requested = unsafe { count.read() };
    if !(1..=MAX_PAGES).contains(&requested) {
        return super::error(ERROR_INVALID_PARAMETER);
    }
    let start = pages.addr();
    let Some(end) = start.checked_add(requested * size_of::<usize>()) else {
        return super::error(ERROR_INVALID_PARAMETER);
    };
    if (start..end).contains(&count.addr()) {
        return super::error(ERROR_INVALID_PARAMETER);
    }

    let first = Batch::reserve(requested).and_then(|batch| registry().insert(batch));
    let first = match first {
        Ok(first) => first,
        Err(code) => return super::error(code),
    };
    for index in 0..requested {
        unsafe { pages.add(index).write(first + index * FRAMES_PER_PAGE) };
    }
    1
}

pub(super) unsafe fn free(count: usize, pages: *const usize) -> i32 {
    if pages.is_null() || !pages.is_aligned() || count > MAX_PAGES {
        return super::error(ERROR_INVALID_PARAMETER);
    }
    let frames = unsafe { slice::from_raw_parts(pages, count) };
    let mut registry = registry();
    for &frame in frames {
        registry.release(frame);
    }
    1
}

unsafe fn requested_frames<'a>(
    count: usize,
    pages: *const usize,
) -> Result<Option<&'a [usize]>, u32> {
    if count > MAX_PAGES || !pages.is_aligned() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    Ok((!pages.is_null()).then(|| unsafe { slice::from_raw_parts(pages, count) }))
}

pub(super) unsafe fn map(
    address: *mut c_void,
    count: usize,
    pages: *const usize,
) -> Result<(), u32> {
    if address.is_null()
        || !address.addr().is_multiple_of(XBOX_PHYSICAL_PAGE_BYTES)
        || address
            .addr()
            .checked_add(count.saturating_mul(XBOX_PHYSICAL_PAGE_BYTES))
            .is_none()
    {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let frames = unsafe { requested_frames(count, pages) }?;
    let request = (0..count).map(|index| {
        let base = address.addr() + index * XBOX_PHYSICAL_PAGE_BYTES;
        (base, frames.map(|frames| frames[index]))
    });
    registry().mapped_request(request)
}

pub(super) unsafe fn map_scatter(
    addresses: *const *mut c_void,
    count: usize,
    pages: *const usize,
) -> Result<(), u32> {
    if addresses.is_null() || !addresses.is_aligned() {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let frames = unsafe { requested_frames(count, pages) }?;
    let addresses = unsafe { slice::from_raw_parts(addresses, count) };
    let request = addresses.iter().enumerate().map(|(index, address)| {
        let frame = frames
            .map(|frames| frames[index])
            .filter(|&frame| frame != 0);
        (address.addr(), frame)
    });
    registry().mapped_request(request)
}
