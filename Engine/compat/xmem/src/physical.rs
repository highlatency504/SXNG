use std::{
    collections::{BTreeMap, HashMap},
    ffi::c_void,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr, slice,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
};

use windows_sys::Win32::{
    Foundation::{
        E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, ERROR_INVALID_ADDRESS, ERROR_INVALID_PARAMETER,
        ERROR_NOT_ENOUGH_MEMORY, ERROR_NOT_SUPPORTED, GetLastError, INVALID_HANDLE_VALUE, S_OK,
    },
    System::{
        Diagnostics::Debug::ReadProcessMemory,
        Memory::{CreateFileMappingW, PAGE_READWRITE, SEC_RESERVE},
    },
};

use super::{
    XBOX_PHYSICAL_PAGE_BYTES, host,
    mapping::{
        AliasRange, CapturedRange, Mappings, PageSource, PageUpdate, Section, SectionPage,
        SectionUsage, Usage as MappingUsage,
    },
    virtual_allocations,
};

const FRAMES_PER_PAGE: usize = XBOX_PHYSICAL_PAGE_BYTES >> 12;
const FIRST_FRAME: usize = 0x10_0000;
const FRAME_LIMIT: usize = 1 << 25;
const MAX_PAGES: usize = (FRAME_LIMIT - FIRST_FRAME) / FRAMES_PER_PAGE;
const WRITE_COMBINED_HEAP: u64 = 0x280;
const GRAPHICS_POOL_FLAGS: u64 = 0x380;
const WORD_BITS: usize = u64::BITS as usize;

struct Batch {
    first_frame: usize,
    released: Vec<u64>,
    remaining: usize,
    section: Arc<Section>,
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
            released,
            remaining: count,
            section: Arc::new(Section {
                handle: unsafe { OwnedHandle::from_raw_handle(section) },
                pages: count,
            }),
        })
    }

    fn release(&mut self, frame: usize) {
        let index = (frame - self.first_frame) / FRAMES_PER_PAGE;
        if index >= self.section.pages {
            return;
        }
        let word = &mut self.released[index / WORD_BITS];
        let mask = 1 << (index % WORD_BITS);
        if *word & mask == 0 {
            *word |= mask;
            self.remaining -= 1;
        }
    }

    fn page_offset(&self, frame: usize) -> Option<usize> {
        let index = (frame - self.first_frame) / FRAMES_PER_PAGE;
        if index >= self.section.pages
            || self.released[index / WORD_BITS] & (1 << (index % WORD_BITS)) != 0
        {
            return None;
        }
        Some(index)
    }

    fn retired_pages(&self, start: usize, end: usize) -> usize {
        (start..end)
            .filter(|&index| self.released[index / WORD_BITS] & (1 << (index % WORD_BITS)) != 0)
            .count()
    }
}

struct Registry {
    next_frame: usize,
    batches: Vec<Batch>,
    mappings: Mappings,
    next_write: u64,
    writes: HashMap<u64, GraphicsWriteCapture>,
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(|| {
    Mutex::new(Registry {
        next_frame: FIRST_FRAME,
        batches: Vec::new(),
        mappings: Mappings::new(),
        next_write: 1,
        writes: HashMap::new(),
    })
});

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[unsafe(export_name = "SxngAliasGraphicsPages")]
unsafe extern "system" fn alias_graphics_pages(ranges: *const AliasRange, count: usize) -> i32 {
    if count == 0 {
        return S_OK;
    }
    if ranges.is_null() || !ranges.is_aligned() || count > MAX_PAGES {
        return E_INVALIDARG;
    }
    let ranges = unsafe { slice::from_raw_parts(ranges, count) };
    if ranges
        .iter()
        .try_fold(0usize, |total, range| total.checked_add(range.pages))
        .is_none_or(|pages| pages > MAX_PAGES)
    {
        return E_INVALIDARG;
    }
    update_graphics_pages(ranges.iter().map(|range| {
        Ok(PageUpdate {
            destination: range.destination,
            pages: range.pages,
            source: PageSource::Consecutive(range.source),
        })
    }))
}

#[repr(C)]
struct GraphicsPageMapping {
    destination: usize,
    source: usize,
    pages: usize,
    kind: u32,
}

#[unsafe(export_name = "SxngUpdateGraphicsPageMappings")]
unsafe extern "system" fn update_graphics_page_mappings(
    ranges: *const GraphicsPageMapping,
    count: usize,
) -> i32 {
    if count == 0 {
        return S_OK;
    }
    if ranges.is_null() || !ranges.is_aligned() || count > MAX_PAGES {
        return E_INVALIDARG;
    }
    let ranges = unsafe { slice::from_raw_parts(ranges, count) };
    if ranges
        .iter()
        .try_fold(0usize, |total, range| total.checked_add(range.pages))
        .is_none_or(|pages| pages > MAX_PAGES)
    {
        return E_INVALIDARG;
    }
    update_graphics_pages(ranges.iter().map(|range| {
        let source = match range.kind {
            0 => PageSource::Consecutive(range.source),
            1 => PageSource::Repeated(range.source),
            2 => PageSource::Unmapped,
            _ => return Err(ERROR_INVALID_ADDRESS),
        };
        Ok(PageUpdate {
            destination: range.destination,
            pages: range.pages,
            source,
        })
    }))
}

fn update_graphics_pages(ranges: impl Iterator<Item = Result<PageUpdate, u32>>) -> i32 {
    match registry().mappings.update_page_ranges(ranges) {
        Ok(()) => S_OK,
        Err(ERROR_INVALID_ADDRESS) => E_INVALIDARG,
        Err(ERROR_NOT_ENOUGH_MEMORY) => E_OUTOFMEMORY,
        Err(_) => E_FAIL,
    }
}

pub(super) struct Usage {
    pub live_pages: usize,
    pub held_pages: usize,
    pub backing_sections: usize,
    pub backing_bytes: usize,
    pub mappings: MappingUsage,
}

pub(super) fn usage(check_readiness: bool) -> Usage {
    let mut registry = registry();
    let mut sections = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut live_pages = 0;
    for (index, batch) in registry.batches.iter().enumerate() {
        live_pages += batch.remaining;
        let key = Arc::as_ptr(&batch.section).addr();
        sections.insert(key, SectionUsage::new(batch.section.pages));
        owners.insert(key, index);
    }
    let mappings = registry.mappings.usage(&mut sections, check_readiness);
    let mut held_pages = live_pages;
    for (key, section) in &mut sections {
        section.mapped.sort_unstable();
        let mut previous_end = 0;
        for &(start, end) in &section.mapped {
            let start = start.max(previous_end);
            if start >= end {
                continue;
            }
            held_pages += match owners.get(key) {
                Some(&index) => registry.batches[index].retired_pages(start, end),
                None => end - start,
            };
            previous_end = end;
        }
    }
    Usage {
        live_pages,
        held_pages,
        backing_sections: sections.len(),
        backing_bytes: sections
            .values()
            .map(|section| section.pages)
            .sum::<usize>()
            * XBOX_PHYSICAL_PAGE_BYTES,
        mappings,
    }
}

pub(super) fn register_reservation(base: usize, size: usize) -> Result<(), u32> {
    registry().mappings.reserve(base, size)
}

pub(super) fn contains_reservation(base: usize, size: usize) -> bool {
    registry().mappings.validate(base, size, false)
}

#[unsafe(export_name = "SxngValidateGraphicsRange")]
extern "system" fn validate_graphics_range(address: usize, bytes: usize, mapped_only: i32) -> i32 {
    if !registry()
        .mappings
        .validate(address, bytes, mapped_only != 0)
    {
        return E_INVALIDARG;
    }
    S_OK
}

#[unsafe(export_name = "SxngValidateGraphicsReadRange")]
extern "system" fn validate_graphics_read_range(address: usize, bytes: usize) -> i32 {
    if validate_graphics_range(address, bytes, 0) == S_OK
        || virtual_allocations::contains_graphics(address, bytes)
    {
        S_OK
    } else {
        E_INVALIDARG
    }
}

#[unsafe(export_name = "SxngValidateGraphicsMapRange")]
extern "system" fn validate_graphics_map_range(address: usize, bytes: usize) -> i32 {
    if validate_graphics_range(address, bytes, 1) == S_OK {
        return S_OK;
    }
    virtual_allocations::PrivateCapture::new(address, bytes)
        .and_then(|capture| capture.validate())
        .map_or_else(|error| error, |()| S_OK)
}

#[unsafe(export_name = "SxngReadGraphicsRange")]
unsafe extern "system" fn read_graphics_range(
    address: usize,
    bytes: usize,
    out: *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_INVALIDARG;
    }
    let mut registry = registry();
    if registry.mappings.validate(address, bytes, true) {
        return unsafe { host::read_process_range(address, bytes, out) };
    }
    drop(registry);
    if !virtual_allocations::contains_graphics(address, bytes) {
        return E_INVALIDARG;
    }
    unsafe { host::read_process_range(address, bytes, out) }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GraphicsWriteSpan {
    offset: usize,
    bytes: usize,
    data: *const c_void,
}

enum GraphicsWriteCapture {
    Mapped(CapturedRange),
    PrivateRange(virtual_allocations::PrivateCapture),
    PrivateValue(virtual_allocations::PrivateCapture),
}

impl Registry {
    fn capture_mapped_write(&mut self, address: usize, bytes: usize) -> Result<CapturedRange, i32> {
        let capture = self.mappings.capture(address, bytes).map_err(|error| {
            if error == ERROR_NOT_ENOUGH_MEMORY {
                E_OUTOFMEMORY
            } else {
                E_INVALIDARG
            }
        })?;
        if self.capture_live(&capture) {
            Ok(capture)
        } else {
            Err(E_INVALIDARG)
        }
    }

    fn track_write(&mut self, capture: GraphicsWriteCapture) -> Result<u64, i32> {
        let token = self.next_write;
        let next = token.checked_add(1).ok_or(E_OUTOFMEMORY)?;
        self.writes.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
        self.writes.insert(token, capture);
        self.next_write = next;
        Ok(token)
    }
}

#[unsafe(export_name = "SxngCaptureGraphicsWriteRange")]
unsafe extern "system" fn capture_graphics_write(
    address: usize,
    bytes: usize,
    out: *mut u64,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_INVALIDARG;
    }
    let mut registry = registry();
    let capture = match registry.capture_mapped_write(address, bytes) {
        Ok(capture) => GraphicsWriteCapture::Mapped(capture),
        Err(E_INVALIDARG) => match virtual_allocations::PrivateCapture::new(address, bytes)
            .and_then(|capture| capture.validate().map(|()| capture))
        {
            Ok(capture) => GraphicsWriteCapture::PrivateRange(capture),
            Err(error) => return error,
        },
        Err(error) => return error,
    };
    let token = registry.track_write(capture);
    match token {
        Ok(token) => unsafe { out.write(token) },
        Err(error) => return error,
    }
    S_OK
}

#[unsafe(export_name = "SxngCaptureGraphicsValue")]
unsafe extern "system" fn capture_graphics_value(
    address: usize,
    bytes: usize,
    out: *mut u64,
) -> i32 {
    if out.is_null()
        || !out.is_aligned()
        || !matches!(bytes, 4 | 8)
        || !address.is_multiple_of(bytes)
    {
        return E_INVALIDARG;
    }
    let mut registry = registry();
    let capture = match registry.capture_mapped_write(address, bytes) {
        Ok(capture) => GraphicsWriteCapture::Mapped(capture),
        Err(E_INVALIDARG) => match virtual_allocations::PrivateCapture::new(address, bytes) {
            Ok(capture) => GraphicsWriteCapture::PrivateValue(capture),
            Err(error) => return error,
        },
        Err(error) => return error,
    };
    match registry.track_write(capture) {
        Ok(token) => unsafe { out.write(token) },
        Err(error) => return error,
    }
    S_OK
}

#[unsafe(export_name = "SxngCancelGraphicsWriteRange")]
extern "system" fn cancel_graphics_write(token: u64) -> i32 {
    if registry().writes.remove(&token).is_some() {
        S_OK
    } else {
        E_INVALIDARG
    }
}

#[unsafe(export_name = "SxngValidateGraphicsWriteCapture")]
extern "system" fn validate_graphics_write_capture(token: u64) -> i32 {
    let registry = &mut *registry();
    match registry.writes.get(&token) {
        Some(GraphicsWriteCapture::Mapped(capture))
            if registry.capture_live(capture) && registry.mappings.matches_capture(capture) =>
        {
            S_OK
        }
        Some(GraphicsWriteCapture::PrivateRange(capture)) => {
            capture.validate().map_or_else(|error| error, |()| S_OK)
        }
        _ => E_INVALIDARG,
    }
}

#[unsafe(export_name = "SxngReadCapturedGraphicsValue")]
unsafe extern "system" fn read_captured_graphics_value(token: u64, out: *mut u64) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_INVALIDARG;
    }
    let registry = &mut *registry();
    let value = match registry.writes.get(&token) {
        Some(GraphicsWriteCapture::Mapped(capture)) => {
            if !registry.capture_live(capture) || !registry.mappings.matches_capture(capture) {
                return E_INVALIDARG;
            }
            host::read_process_value(capture.address, capture.bytes)
        }
        Some(GraphicsWriteCapture::PrivateValue(capture)) => capture.read(),
        _ => return E_INVALIDARG,
    };
    match value {
        Ok(value) => unsafe { out.write(value) },
        Err(error) => return error,
    }
    S_OK
}

#[unsafe(export_name = "SxngPublishGraphicsValue")]
extern "system" fn publish_graphics_value(token: u64, value: u64) -> i32 {
    let mut registry = registry();
    let Some(capture) = registry.writes.remove(&token) else {
        return E_INVALIDARG;
    };
    let capture = match capture {
        GraphicsWriteCapture::Mapped(capture) => capture,
        GraphicsWriteCapture::PrivateValue(capture) => {
            drop(registry);
            return capture.publish(value).map_or_else(|error| error, |()| S_OK);
        }
        GraphicsWriteCapture::PrivateRange(_) => return E_INVALIDARG,
    };
    if !registry.mappings.matches_capture(&capture) || !registry.capture_live(&capture) {
        return E_INVALIDARG;
    }
    match capture.bytes {
        4 if capture.address.is_multiple_of(align_of::<AtomicU32>())
            && value <= u32::MAX.into() =>
        {
            let address = ptr::with_exposed_provenance_mut::<u32>(capture.address);
            unsafe { AtomicU32::from_ptr(address) }.store(value as u32, Ordering::Release);
        }
        8 if capture.address.is_multiple_of(align_of::<AtomicU64>()) => {
            let address = ptr::with_exposed_provenance_mut::<u64>(capture.address);
            unsafe { AtomicU64::from_ptr(address) }.store(value, Ordering::Release);
        }
        _ => return E_INVALIDARG,
    }
    S_OK
}

#[unsafe(export_name = "SxngPublishGraphicsWriteRange")]
unsafe extern "system" fn publish_graphics_write(
    token: u64,
    spans: *const GraphicsWriteSpan,
    count: usize,
) -> i32 {
    let Some(capture) = registry().writes.remove(&token) else {
        return E_INVALIDARG;
    };
    let capacity = match &capture {
        GraphicsWriteCapture::Mapped(mapped) => mapped.bytes,
        GraphicsWriteCapture::PrivateRange(private) => private.bytes(),
        GraphicsWriteCapture::PrivateValue(_) => return E_INVALIDARG,
    };
    if spans.is_null()
        || !spans.is_aligned()
        || count == 0
        || count > capacity
        || count > isize::MAX as usize / size_of::<GraphicsWriteSpan>()
    {
        return E_INVALIDARG;
    }
    let mut owned_spans = Vec::<GraphicsWriteSpan>::new();
    if owned_spans.try_reserve_exact(count).is_err() {
        return E_OUTOFMEMORY;
    }
    let descriptor_bytes = count * size_of::<GraphicsWriteSpan>();
    let mut read = 0;
    let status = unsafe {
        ReadProcessMemory(
            INVALID_HANDLE_VALUE,
            spans.cast(),
            owned_spans.as_mut_ptr().cast(),
            descriptor_bytes,
            &mut read,
        )
    };
    if status == 0 || read != descriptor_bytes {
        return E_FAIL;
    }
    unsafe { owned_spans.set_len(count) };
    let spans = &owned_spans;
    let mut previous_end = 0;
    let mut total = 0;
    for span in spans {
        let Some(end) = span.offset.checked_add(span.bytes) else {
            return E_INVALIDARG;
        };
        if span.bytes == 0
            || span.offset < previous_end
            || end > capacity
            || span.data.is_null()
            || span.data.addr().checked_add(span.bytes).is_none()
        {
            return E_INVALIDARG;
        }
        previous_end = end;
        total += span.bytes;
    }
    let mut staged = Vec::<u8>::new();
    if staged.try_reserve_exact(total).is_err() {
        return E_OUTOFMEMORY;
    }
    let mut cursor = 0;
    for group in
        spans.chunk_by(|previous, next| previous.data.addr() + previous.bytes == next.data.addr())
    {
        let bytes = group.iter().map(|span| span.bytes).sum::<usize>();
        let mut read = 0;
        let status = unsafe {
            ReadProcessMemory(
                INVALID_HANDLE_VALUE,
                group[0].data,
                staged.as_mut_ptr().add(cursor).cast(),
                bytes,
                &mut read,
            )
        };
        if status == 0 || read != bytes {
            return E_FAIL;
        }
        cursor += bytes;
    }
    unsafe { staged.set_len(total) };

    let capture = match capture {
        GraphicsWriteCapture::Mapped(mapped) => mapped,
        GraphicsWriteCapture::PrivateRange(private) => {
            let mut cursor = 0;
            let writes = spans.iter().map(|span| {
                let data = &staged[cursor..cursor + span.bytes];
                cursor += span.bytes;
                (span.offset, data)
            });
            return private
                .publish_spans(writes)
                .map_or_else(|error| error, |()| S_OK);
        }
        GraphicsWriteCapture::PrivateValue(_) => return E_INVALIDARG,
    };
    let mut registry = registry();
    if !registry.mappings.matches_capture(&capture) || !registry.capture_live(&capture) {
        return E_INVALIDARG;
    }
    let mut cursor = 0;
    for span in spans {
        unsafe {
            ptr::copy_nonoverlapping(
                staged.as_ptr().add(cursor),
                ptr::with_exposed_provenance_mut::<u8>(capture.address + span.offset),
                span.bytes,
            )
        };
        cursor += span.bytes;
    }
    S_OK
}

impl Registry {
    fn capture_live(&self, capture: &CapturedRange) -> bool {
        capture.views.iter().all(|view| {
            self.batches
                .iter()
                .find(|batch| Arc::as_ptr(&batch.section).addr() == view.section)
                .is_some_and(|batch| batch.retired_pages(view.first_page, view.end_page) == 0)
        })
    }

    fn insert(&mut self, mut batch: Batch) -> Result<usize, u32> {
        let first = self.next_frame;
        let end = first + batch.section.pages * FRAMES_PER_PAGE;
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
            let retired = self.batches.remove(index);
            self.mappings.retire_stale_section(&retired.section);
        }
    }

    fn page_reference(&self, frame: usize) -> Result<(&Arc<Section>, usize), u32> {
        if !frame.is_multiple_of(FRAMES_PER_PAGE) {
            return Err(ERROR_INVALID_PARAMETER);
        }
        let index = self
            .batches
            .partition_point(|batch| batch.first_frame <= frame)
            .checked_sub(1)
            .ok_or(ERROR_INVALID_PARAMETER)?;
        let batch = &self.batches[index];
        let offset = batch.page_offset(frame).ok_or(ERROR_INVALID_PARAMETER)?;
        Ok((&batch.section, offset))
    }

    fn page(&self, frame: usize) -> Result<SectionPage, u32> {
        let (section, index) = self.page_reference(frame)?;
        Ok(SectionPage {
            section: Arc::clone(section),
            index,
        })
    }

    fn equivalent_contiguous(
        &self,
        start: usize,
        count: usize,
        frames: Option<&[usize]>,
    ) -> Result<bool, u32> {
        for index in 0..count {
            let desired = frames
                .map(|frames| self.page_reference(frames[index]))
                .transpose()?;
            if !self
                .mappings
                .equivalent(start + index * XBOX_PHYSICAL_PAGE_BYTES, desired)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn contiguous_request(
        &mut self,
        start: usize,
        count: usize,
        frames: Option<&[usize]>,
    ) -> Result<(), u32> {
        if self.equivalent_contiguous(start, count, frames)? {
            let end = start + count * XBOX_PHYSICAL_PAGE_BYTES;
            if !self.mappings.validate_span(start, end) {
                return Err(ERROR_INVALID_ADDRESS);
            }
            if self.equivalent_contiguous(start, count, frames)? {
                return Ok(());
            }
        }
        self.mapped_request((0..count).map(|index| {
            let address = start + index * XBOX_PHYSICAL_PAGE_BYTES;
            (address, frames.map(|frames| frames[index]))
        }))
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
    if !matches!(flags, 0 | WRITE_COMBINED_HEAP | GRAPHICS_POOL_FLAGS) {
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
    registry().contiguous_request(address.addr(), count, frames)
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
