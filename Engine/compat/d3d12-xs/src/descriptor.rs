use std::{
    collections::BTreeMap,
    ffi::c_void,
    ptr,
    sync::{Mutex, MutexGuard},
};

use windows_sys::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOINTERFACE, E_OUTOFMEMORY, E_POINTER, S_OK},
        System::{
            Diagnostics::Debug::ReadProcessMemory,
            Memory::{
                MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_NOCACHE,
                PAGE_READWRITE, PAGE_WRITECOMBINE, PAGE_WRITECOPY, VirtualAlloc, VirtualFree,
                VirtualQuery,
            },
            Threading::GetCurrentProcess,
        },
    },
    core::GUID,
};

use super::{
    device::{Device, DeviceRef},
    object::{
        DESCRIPTOR_HEAP, DEVICE, Header, Vtable, pageable_interface, unsupported_slot,
        unsupported_slots,
    },
};

const HEAP_IID: GUID = GUID::from_u128(0x8efb471d_616c_4f49_90f7_127bb763fa51);
const STRIDES: [usize; 4] = [32, 16, 128, 128];
pub(super) const SAMPLER: u32 = 1;
pub(super) const RENDER_TARGETS: u32 = 2;
pub(super) const DEPTH_STENCILS: u32 = 3;
const SHADER_VISIBLE: u32 = 1;
static HEAP_RANGES: Mutex<BTreeMap<usize, usize>> = Mutex::new(BTreeMap::new());

#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct HeapDesc {
    kind: u32,
    count: u32,
    flags: u32,
    nodes: u32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Placement {
    base: usize,
    bytes: usize,
}

struct Backing {
    base: usize,
    bytes: usize,
    count: u32,
    kind: u32,
    owned: bool,
}

impl Drop for Backing {
    fn drop(&mut self) {
        if self.owned {
            unsafe { VirtualFree(ptr::with_exposed_provenance_mut(self.base), 0, MEM_RELEASE) };
        }
    }
}

#[derive(Default)]
pub(super) struct DescriptorHeaps(Mutex<BTreeMap<usize, Backing>>);

impl DescriptorHeaps {
    pub(super) fn write_view(&self, start: usize, record: [u32; 8]) -> Option<()> {
        let heaps = self.entries();
        let all = HEAP_RANGES.lock().ok()?;
        if !(Range { start, count: 1 }).valid_view(&heaps, &all) {
            return None;
        }
        unsafe { ptr::with_exposed_provenance_mut::<[u32; 8]>(start).write(record) };
        Some(())
    }

    pub(super) fn write_sampler(&self, start: usize, record: [u32; 4]) -> Option<()> {
        let heaps = self.entries();
        if !(Range { start, count: 1 }).valid(&heaps, SAMPLER, STRIDES[SAMPLER as usize]) {
            return None;
        }
        unsafe { ptr::with_exposed_provenance_mut::<[u32; 4]>(start).write(record) };
        Some(())
    }

    pub(super) fn write_target(&self, start: usize, kind: u32, record: [u32; 8]) -> Option<()> {
        let heaps = self.entries();
        if !(Range { start, count: 1 }).valid(&heaps, kind, stride(kind)?) {
            return None;
        }
        unsafe { ptr::with_exposed_provenance_mut::<[u32; 8]>(start).write_unaligned(record) };
        Some(())
    }

    pub(super) fn read_target(&self, start: usize, kind: u32) -> Option<[u32; 8]> {
        let heaps = self.entries();
        if !(Range { start, count: 1 }).valid(&heaps, kind, stride(kind)?) {
            return None;
        }
        Some(unsafe { ptr::with_exposed_provenance::<[u32; 8]>(start).read_unaligned() })
    }

    fn entries(&self) -> MutexGuard<'_, BTreeMap<usize, Backing>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn insert(&self, backing: Backing) -> Result<(), i32> {
        let start = backing.base;
        let end = start.checked_add(backing.bytes).ok_or(E_INVALIDARG)?;
        let mut entries = self.entries();
        if entries
            .range(..end)
            .next_back()
            .is_some_and(|(_, prev)| prev.base + prev.bytes > start)
        {
            return Err(E_INVALIDARG);
        }
        let mut all = HEAP_RANGES
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if overlaps(&all, start, end) {
            return Err(E_INVALIDARG);
        }
        all.insert(start, end);
        entries.insert(start, backing);
        Ok(())
    }
}

#[repr(C)]
struct Heap {
    object: Header<24>,
    desc: HeapDesc,
    start: usize,
    parent: DeviceRef,
}

#[derive(PartialEq, Eq)]
pub(super) struct BoundHeap(*mut Heap);

impl BoundHeap {
    pub(super) unsafe fn acquire(parent: *mut Device, object: *mut c_void) -> Option<Self> {
        let table = object.cast::<*const Vtable<24>>();
        if table.is_null() || !table.is_aligned() || unsafe { table.read() } != &raw const VTABLE {
            return None;
        }
        let heap = unsafe { &*object.cast::<Heap>() };
        if heap.parent.as_ptr() != parent
            || heap.desc.kind > SAMPLER
            || heap.desc.flags != SHADER_VISIBLE
        {
            return None;
        }
        heap.object.retain();
        Some(Self(object.cast()))
    }

    pub(super) fn is_sampler(&self) -> bool {
        unsafe { (*self.0).desc.kind == SAMPLER }
    }

    pub(super) fn records<const N: usize>(
        &self,
        start: usize,
        count: usize,
    ) -> Option<Vec<[u32; N]>> {
        let heap = unsafe { &*self.0 };
        let step = size_of::<[u32; N]>();
        if stride(heap.desc.kind) != Some(step) {
            return None;
        }
        let _guard = unsafe { &*heap.parent.as_ptr() }.descriptors.entries();
        let offset = start.checked_sub(heap.start)?;
        if !offset.is_multiple_of(step)
            || (offset / step).checked_add(count)? > heap.desc.count as usize
        {
            return None;
        }
        let records =
            unsafe { std::slice::from_raw_parts(ptr::with_exposed_provenance(start), count) };
        Some(records.to_vec())
    }
}

impl Drop for BoundHeap {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

impl Drop for Heap {
    fn drop(&mut self) {
        let mut entries = unsafe { &*self.parent.as_ptr() }.descriptors.entries();
        let mut all = HEAP_RANGES
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        all.remove(&self.start);
        entries.remove(&self.start);
    }
}

const _: () = {
    assert!(size_of::<HeapDesc>() == 16);
    assert!(size_of::<Placement>() == 16);
    assert!(std::mem::offset_of!(Heap, object) == 0);
};

static VTABLE: Vtable<24> = {
    let mut slots = unsupported_slots![DESCRIPTOR_HEAP;
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
    ];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[7] = get_device as *const ();
    slots[8] = get_desc as *const ();
    slots[9] = get_start as *const ();
    slots[10] = get_start as *const ();
    Vtable(slots)
};

fn stride(kind: u32) -> Option<usize> {
    STRIDES.get(kind as usize).copied()
}

pub(super) extern "system" fn increment_size(_this: *const Device, kind: u32) -> u32 {
    stride(kind).map_or(0, |size| size as u32)
}

fn writable_range(start: usize, bytes: usize) -> bool {
    let Some(end) = start.checked_add(bytes) else {
        return false;
    };
    let mut at = start;
    while at < end {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        let result = unsafe {
            VirtualQuery(
                ptr::with_exposed_provenance(at),
                &mut info,
                size_of_val(&info),
            )
        };
        if result == 0
            || info.State != MEM_COMMIT
            || !matches!(
                info.Protect & !(PAGE_NOCACHE | PAGE_WRITECOMBINE),
                PAGE_READWRITE | PAGE_WRITECOPY
            )
        {
            return false;
        }
        at = info.BaseAddress.addr() + info.RegionSize;
    }
    true
}

fn placement(desc: *const HeapDesc, bytes: usize) -> Result<Option<usize>, i32> {
    let mut extension = Placement::default();
    let mut read = 0;
    let result = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            desc.wrapping_add(1).cast(),
            (&raw mut extension).cast(),
            size_of_val(&extension),
            &mut read,
        )
    };
    if result == 0
        || read != size_of_val(&extension)
        || extension.bytes != bytes
        || extension.base == 0
    {
        return Ok(None);
    }
    if !extension.base.is_multiple_of(8) || !writable_range(extension.base, bytes) {
        return Err(E_INVALIDARG);
    }
    Ok(Some(extension.base))
}

unsafe fn validate_request(iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() {
        return E_INVALIDARG;
    }
    if !pageable_interface(unsafe { &*iid }, HEAP_IID) {
        return E_NOINTERFACE;
    }
    S_OK
}

pub(super) unsafe extern "system" fn create_heap(
    parent: *mut Device,
    desc: *const HeapDesc,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_request(iid, out) };
    if result != S_OK {
        return result;
    }
    if desc.is_null() || !desc.is_aligned() {
        return E_INVALIDARG;
    }
    let request = unsafe { desc.read() };
    let Some(step) = stride(request.kind) else {
        return E_INVALIDARG;
    };
    if request.nodes > 1
        || request.flags & !SHADER_VISIBLE != 0
        || (request.flags != 0 && request.kind > 1)
    {
        return E_INVALIDARG;
    }
    let bytes = step * request.count.max(1) as usize;
    let placed = match placement(desc, bytes) {
        Ok(placed) => placed,
        Err(error) => return error,
    };
    let base = match placed {
        Some(base) => base,
        None => {
            let memory = unsafe {
                VirtualAlloc(ptr::null(), bytes, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE)
            };
            if memory.is_null() {
                return E_OUTOFMEMORY;
            }
            memory.expose_provenance()
        }
    };
    let backing = Backing {
        base,
        bytes,
        count: request.count,
        kind: request.kind,
        owned: placed.is_none(),
    };
    if let Err(error) = unsafe { &*parent }.descriptors.insert(backing) {
        return error;
    }
    let heap = Box::new(Heap {
        object: Header::new(&VTABLE),
        desc: request,
        start: base,
        parent: unsafe { DeviceRef::retain(parent) },
    });
    unsafe { out.write(Box::into_raw(heap).cast()) };
    S_OK
}

unsafe extern "system" fn query(this: *mut Heap, iid: *const GUID, out: *mut *mut c_void) -> i32 {
    let result = unsafe { validate_request(iid, out) };
    if result == S_OK {
        unsafe { retain(this) };
        unsafe { out.write(this.cast()) };
    }
    result
}

unsafe extern "system" fn retain(this: *const Heap) -> u32 {
    unsafe { (*this).object.retain() }
}

unsafe extern "system" fn release(this: *mut Heap) -> u32 {
    let remaining = unsafe { (*this).object.release() };
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn get_device(
    this: *const Heap,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { (*this).parent.query(iid, out) }
}

unsafe extern "system" fn get_desc(this: *const Heap, out: *mut HeapDesc) {
    if !out.is_null() && out.is_aligned() {
        unsafe { out.write((*this).desc) };
    }
}

unsafe extern "system" fn get_start(this: *const Heap) -> usize {
    unsafe { (*this).start }
}

#[derive(Clone, Copy)]
struct Range {
    start: usize,
    count: usize,
}

impl Range {
    fn valid_view(self, heaps: &BTreeMap<usize, Backing>, all: &BTreeMap<usize, usize>) -> bool {
        if self.valid(heaps, 0, STRIDES[0]) {
            return true;
        }
        let Some(end) = self.start.checked_add(self.count * STRIDES[0]) else {
            return false;
        };
        self.start != 0
            && self.start.is_multiple_of(8)
            && !overlaps(all, self.start, end)
            && writable_range(self.start, end - self.start)
    }

    fn valid(self, heaps: &BTreeMap<usize, Backing>, kind: u32, step: usize) -> bool {
        if self.count == 0 {
            return true;
        }
        heaps
            .range(..=self.start)
            .next_back()
            .is_some_and(|(_, heap)| {
                let offset = self.start - heap.base;
                heap.kind == kind
                    && offset.is_multiple_of(step)
                    && self.count * step <= (heap.count as usize * step).saturating_sub(offset)
            })
    }
}

fn overlaps(ranges: &BTreeMap<usize, usize>, start: usize, end: usize) -> bool {
    ranges
        .range(..end)
        .next_back()
        .is_some_and(|(_, previous)| *previous > start)
}

unsafe fn read_ranges(len: u32, starts: *const usize, sizes: *const u32) -> Option<Vec<Range>> {
    if len == 0 {
        return Some(Vec::new());
    }
    if starts.is_null() || !starts.is_aligned() || !sizes.is_aligned() {
        return None;
    }
    let len = len as usize;
    let starts = unsafe { std::slice::from_raw_parts(starts, len) };
    let sizes = (!sizes.is_null()).then(|| unsafe { std::slice::from_raw_parts(sizes, len) });
    let mut ranges = Vec::new();
    ranges.try_reserve_exact(len).ok()?;
    ranges.extend(starts.iter().enumerate().filter_map(|(index, start)| {
        let count = sizes.map_or(1, |sizes| sizes[index]) as usize;
        (count != 0).then_some(Range {
            start: *start,
            count,
        })
    }));
    Some(ranges)
}

fn transfer(device: &Device, kind: u32, destinations: &[Range], sources: &[Range]) -> bool {
    let Some(step) = stride(kind) else {
        return false;
    };
    let heaps = device.descriptors.entries();
    let all = HEAP_RANGES
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if !destinations.iter().chain(sources).all(|range| {
        if kind == 0 {
            range.valid_view(&heaps, &all)
        } else {
            range.valid(&heaps, kind, step)
        }
    }) || destinations.iter().map(|range| range.count).sum::<usize>()
        != sources.iter().map(|range| range.count).sum::<usize>()
    {
        return false;
    }
    let mut destinations = destinations.iter().copied();
    let mut sources = sources.iter().copied();
    let mut dst = destinations.next();
    let mut src = sources.next();
    while let (Some(to), Some(from)) = (&mut dst, &mut src) {
        let count = to.count.min(from.count);
        let bytes = count * step;
        unsafe {
            ptr::copy(
                ptr::with_exposed_provenance::<u8>(from.start),
                ptr::with_exposed_provenance_mut::<u8>(to.start),
                bytes,
            );
        }
        to.count -= count;
        from.count -= count;
        to.start += bytes;
        from.start += bytes;
        if to.count == 0 {
            dst = destinations.next();
        }
        if from.count == 0 {
            src = sources.next();
        }
    }
    true
}

pub(super) unsafe extern "system" fn copy_simple(
    this: *const Device,
    count: u32,
    dst: usize,
    src: usize,
    kind: u32,
) {
    let count = count as usize;
    if count != 0
        && !transfer(
            unsafe { &*this },
            kind,
            &[Range { start: dst, count }],
            &[Range { start: src, count }],
        )
    {
        unsupported_slot::<DEVICE, 24>();
    }
}

pub(super) unsafe extern "system" fn copy_ranges(
    this: *const Device,
    dst_count: u32,
    dst_starts: *const usize,
    dst_sizes: *const u32,
    src_count: u32,
    src_starts: *const usize,
    src_sizes: *const u32,
    kind: u32,
) {
    let inputs = unsafe {
        read_ranges(dst_count, dst_starts, dst_sizes)
            .zip(read_ranges(src_count, src_starts, src_sizes))
    };
    if !inputs.is_some_and(|(dst, src)| transfer(unsafe { &*this }, kind, &dst, &src)) {
        unsupported_slot::<DEVICE, 23>();
    }
}
