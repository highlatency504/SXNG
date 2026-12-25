use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    ffi::c_void,
    ptr,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering},
    },
};

use windows_sys::Win32::Foundation::{
    E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, E_POINTER, ERROR_INVALID_ADDRESS, S_OK, SetLastError,
};

use crate::{runtime, xma::ApuMemory};

const DEVICE_BASE: u32 = 0x1_0000;
const ALREADY_CREATED: i32 = 0x8aca_0001_u32 as i32;
const NOT_CREATED: i32 = 0x8aca_0002_u32 as i32;
const SHAPE_ALIGNMENT: u32 = 256;
const CONTEXT_STRIDES: [u32; 6] = [32, 256, 256, 16, 64, 256];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pool {
    Cached = 0,
    NonCached = 1,
}

impl Pool {
    fn from_allocation_flags(flags: u32) -> Option<Self> {
        match flags {
            0 | 1 => Some(Self::Cached),
            2 => Some(Self::NonCached),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Owner {
    Guest,
    Shape,
}

#[derive(Clone, Copy)]
struct Bounds {
    first: u32,
    end: u32,
}

struct Allocation {
    host: usize,
    layout: Layout,
}

impl Drop for Allocation {
    fn drop(&mut self) {
        unsafe { dealloc(self.host as *mut u8, self.layout) };
    }
}

struct Block {
    device: u32,
    allocation: Arc<Allocation>,
    owner: Owner,
}

impl Block {
    fn size(&self) -> u32 {
        self.allocation.layout.size() as u32
    }

    fn end(&self) -> u32 {
        self.device + self.size()
    }
}

#[derive(Clone, Copy)]
struct HostIndex {
    host: usize,
    device: u32,
}

#[repr(C)]
struct HeapState {
    bytes_free: u32,
    bytes_allocated: u32,
    bytes_lost: u32,
    largest_free_block: u32,
    allocations: u32,
}

#[repr(C, packed)]
struct ShapeContexts {
    counts: [u32; 6],
    arrays: [usize; 6],
    device_addresses: [u32; 6],
}

struct Heap {
    bounds: [Bounds; 2],
    blocks: Vec<Block>,
    by_host: Vec<HostIndex>,
    shape: Option<[u32; 6]>,
}

static MEMORY: Mutex<Option<Heap>> = Mutex::new(None);
static SHAPE_TRANSITION: Mutex<()> = Mutex::new(());

fn memory() -> MutexGuard<'static, Option<Heap>> {
    MEMORY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Heap {
    fn new(cached: u32, non_cached: u32) -> Option<Self> {
        if cached == 0 {
            return None;
        }
        let split = DEVICE_BASE.checked_add(cached)?;
        let end = split.checked_add(non_cached)?;
        Some(Self {
            bounds: [
                Bounds {
                    first: DEVICE_BASE,
                    end: split,
                },
                Bounds { first: split, end },
            ],
            blocks: Vec::new(),
            by_host: Vec::new(),
            shape: None,
        })
    }

    fn pool_blocks(&self, pool: Pool) -> impl Iterator<Item = &Block> {
        let bounds = self.bounds[pool as usize];
        let start = self
            .blocks
            .partition_point(|block| block.device < bounds.first);
        self.blocks[start..]
            .iter()
            .take_while(move |block| block.device < bounds.end)
    }

    fn find_device_range(&self, pool: Pool, size: u32, alignment: u32) -> Option<u32> {
        let bounds = self.bounds[pool as usize];
        let mut next = bounds.first;
        for block in self.pool_blocks(pool) {
            let aligned = next.checked_next_multiple_of(alignment)?;
            if aligned.checked_add(size)? <= block.device {
                return Some(aligned);
            }
            next = block.end();
        }
        let aligned = next.checked_next_multiple_of(alignment)?;
        (aligned.checked_add(size)? <= bounds.end).then_some(aligned)
    }

    fn request(
        &mut self,
        pool: Pool,
        size: u32,
        alignment: u32,
        owner: Owner,
    ) -> Result<(usize, u32), i32> {
        if size == 0 || alignment < 4 || !alignment.is_power_of_two() {
            return Err(E_INVALIDARG);
        }
        let layout =
            Layout::from_size_align(size as usize, alignment as usize).map_err(|_| E_INVALIDARG)?;
        let device = self
            .find_device_range(pool, size, alignment)
            .ok_or(E_OUTOFMEMORY)?;
        self.blocks.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
        self.by_host.try_reserve(1).map_err(|_| E_OUTOFMEMORY)?;
        let host = unsafe { alloc_zeroed(layout) } as usize;
        if host == 0 {
            return Err(E_OUTOFMEMORY);
        }
        let device_index = self.blocks.partition_point(|block| block.device < device);
        let host_index = self.by_host.partition_point(|entry| entry.host < host);
        self.blocks.insert(
            device_index,
            Block {
                device,
                allocation: Arc::new(Allocation { host, layout }),
                owner,
            },
        );
        self.by_host.insert(host_index, HostIndex { host, device });
        Ok((host, device))
    }

    fn block_at(&self, device: u32, length: u32) -> Option<&Block> {
        let index = self
            .blocks
            .partition_point(|block| block.device <= device)
            .checked_sub(1)?;
        let block = &self.blocks[index];
        let offset = device.checked_sub(block.device)?;
        (offset < block.size() && length <= block.size() - offset).then_some(block)
    }

    fn host_for(&self, device: u32, length: u32) -> Option<usize> {
        let block = self.block_at(device, length)?;
        block
            .allocation
            .host
            .checked_add((device - block.device) as usize)
    }

    fn device_for(&self, host: usize) -> Option<u32> {
        let index = self
            .by_host
            .partition_point(|entry| entry.host <= host)
            .checked_sub(1)?;
        let entry = self.by_host[index];
        let block = self.block_at(entry.device, 1)?;
        let offset = host.checked_sub(entry.host)?;
        (offset < block.allocation.layout.size()).then(|| entry.device + offset as u32)
    }

    fn release_device(&mut self, device: u32, owner: Owner) -> bool {
        let Ok(index) = self
            .blocks
            .binary_search_by_key(&device, |block| block.device)
        else {
            return false;
        };
        if self.blocks[index].owner != owner {
            return false;
        }
        let host = self.blocks[index].allocation.host;
        let Ok(host_index) = self.by_host.binary_search_by_key(&host, |entry| entry.host) else {
            return false;
        };
        self.by_host.remove(host_index);
        self.blocks.remove(index);
        true
    }

    fn release_host(&mut self, host: usize) -> bool {
        let Ok(index) = self.by_host.binary_search_by_key(&host, |entry| entry.host) else {
            return false;
        };
        self.release_device(self.by_host[index].device, Owner::Guest)
    }

    fn state(&self, pool: Pool) -> HeapState {
        let bounds = self.bounds[pool as usize];
        let mut cursor = bounds.first;
        let mut allocated = 0;
        let mut allocations = 0;
        let mut largest = 0;
        for block in self.pool_blocks(pool) {
            largest = largest.max(block.device - cursor);
            allocated += block.size();
            allocations += 1;
            cursor = block.end();
        }
        HeapState {
            bytes_free: bounds.end - bounds.first - allocated,
            bytes_allocated: allocated,
            bytes_lost: 0,
            largest_free_block: largest.max(bounds.end - cursor),
            allocations,
        }
    }

    fn allocate_shape(&mut self, counts: [u32; 6]) -> Result<([usize; 6], [u32; 6]), i32> {
        if self.shape.is_some() {
            return Err(E_FAIL);
        }
        let mut sizes = [0; 6];
        for (index, count) in counts.into_iter().enumerate() {
            sizes[index] = count
                .checked_mul(CONTEXT_STRIDES[index])
                .ok_or(E_OUTOFMEMORY)?;
        }
        let mut hosts = [0; 6];
        let mut devices = [0; 6];
        for (index, size) in sizes.into_iter().enumerate() {
            if size == 0 {
                continue;
            }
            match self.request(Pool::Cached, size, SHAPE_ALIGNMENT, Owner::Shape) {
                Ok((host, device)) => {
                    hosts[index] = host;
                    devices[index] = device;
                }
                Err(error) => {
                    for device in devices.into_iter().filter(|device| *device != 0) {
                        self.release_device(device, Owner::Shape);
                    }
                    return Err(error);
                }
            }
        }
        self.shape = Some(devices);
        Ok((hosts, devices))
    }

    fn release_shape(&mut self) -> bool {
        let Some(devices) = self.shape.take() else {
            return false;
        };
        for device in devices.into_iter().filter(|device| *device != 0) {
            self.release_device(device, Owner::Shape);
        }
        true
    }
}

fn pin_region(device: u32, length: usize) -> Option<(Arc<Allocation>, usize)> {
    let length = u32::try_from(length).ok()?;
    let guard = memory();
    let block = guard.as_ref()?.block_at(device, length)?;
    let host = block
        .allocation
        .host
        .checked_add((device - block.device) as usize)?;
    Some((Arc::clone(&block.allocation), host))
}

fn pin_word(device: u32) -> Option<(Arc<Allocation>, *mut u32)> {
    if !device.is_multiple_of(4) {
        return None;
    }
    let (allocation, host) = pin_region(device, size_of::<u32>())?;
    host.is_multiple_of(align_of::<AtomicU32>())
        .then_some((allocation, host as *mut u32))
}

pub(crate) struct MemoryView;

impl ApuMemory for MemoryView {
    fn read(&mut self, device: u32, destination: &mut [u8]) -> bool {
        if destination.is_empty() {
            return true;
        }
        let Some((_allocation, host)) = pin_region(device, destination.len()) else {
            return false;
        };
        unsafe {
            ptr::copy_nonoverlapping(
                host as *const u8,
                destination.as_mut_ptr(),
                destination.len(),
            )
        };
        true
    }

    fn write(&mut self, device: u32, source: &[u8]) -> bool {
        if source.is_empty() {
            return true;
        }
        let Some((_allocation, host)) = pin_region(device, source.len()) else {
            return false;
        };
        unsafe { ptr::copy_nonoverlapping(source.as_ptr(), host as *mut u8, source.len()) };
        true
    }

    fn load_word(&mut self, device: u32) -> Option<u32> {
        let (_allocation, word) = pin_word(device)?;
        Some(unsafe { AtomicU32::from_ptr(word) }.load(Ordering::Acquire))
    }

    fn update_word(&mut self, device: u32, mask: u32, value: u32) -> bool {
        let Some((_allocation, word)) = pin_word(device) else {
            return false;
        };
        let atomic = unsafe { AtomicU32::from_ptr(word) };
        atomic
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                Some((current & !mask) | (value & mask))
            })
            .is_ok()
    }
}

pub(crate) fn with_notification(device: u32, operation: impl FnOnce() -> i32) -> i32 {
    if device == 0 {
        return operation();
    }
    let Some((_allocation, word)) = pin_word(device) else {
        return E_INVALIDARG;
    };
    let result = operation();
    if result == S_OK {
        unsafe { AtomicU32::from_ptr(word) }.store(1, Ordering::Release);
    }
    result
}

#[unsafe(export_name = "ApuCreateHeap")]
extern "system" fn create_heap(cached: u32, non_cached: u32) -> i32 {
    let Some(heap) = Heap::new(cached, non_cached) else {
        return E_INVALIDARG;
    };
    let mut guard = memory();
    if guard.is_some() {
        return ALREADY_CREATED;
    }
    *guard = Some(heap);
    S_OK
}

#[unsafe(export_name = "ApuAlloc")]
unsafe extern "system" fn allocate(
    out: *mut *mut c_void,
    device: *mut u32,
    size: u32,
    alignment: u32,
    flags: u32,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if !device.is_null() {
        unsafe { device.write(0) };
    }
    let Some(pool) = Pool::from_allocation_flags(flags) else {
        return E_INVALIDARG;
    };
    let mut guard = memory();
    let Some(heap) = guard.as_mut() else {
        return E_OUTOFMEMORY;
    };
    let (host, address) = match heap.request(pool, size, alignment, Owner::Guest) {
        Ok(block) => block,
        Err(error) => return error,
    };
    unsafe { out.write(host as *mut c_void) };
    if !device.is_null() {
        unsafe { device.write(address) };
    }
    S_OK
}

#[unsafe(export_name = "ApuHeapGetState")]
unsafe extern "system" fn get_state(out: *mut HeapState, flags: u32) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    let pool = match flags {
        1 => Pool::Cached,
        2 => Pool::NonCached,
        _ => return E_INVALIDARG,
    };
    let guard = memory();
    let Some(heap) = guard.as_ref() else {
        return NOT_CREATED;
    };
    unsafe { out.write(heap.state(pool)) };
    S_OK
}

#[unsafe(export_name = "ApuFree")]
extern "system" fn release(host: *mut c_void) {
    if host.is_null() {
        return;
    }
    if !memory()
        .as_mut()
        .is_some_and(|heap| heap.release_host(host as usize))
    {
        unsafe { SetLastError(ERROR_INVALID_ADDRESS) };
    }
}

#[unsafe(export_name = "ApuMapVirtualAddress")]
extern "system" fn map_virtual(host: *const c_void) -> u32 {
    memory()
        .as_ref()
        .and_then(|heap| heap.device_for(host as usize))
        .unwrap_or_default()
}

#[unsafe(export_name = "ApuMapApuAddress")]
extern "system" fn map_device(device: u32) -> *mut c_void {
    memory()
        .as_ref()
        .and_then(|heap| heap.host_for(device, 1))
        .map_or(ptr::null_mut(), |host| host as *mut c_void)
}

#[unsafe(export_name = "ApuIsVirtualAddressValid")]
extern "system" fn valid_virtual(host: *const c_void, alignment: u32) -> bool {
    memory()
        .as_ref()
        .and_then(|heap| heap.device_for(host as usize))
        .is_some_and(|device| alignment == 0 || device.is_multiple_of(alignment))
}

#[unsafe(export_name = "AcpHalAllocateShapeContexts")]
unsafe extern "system" fn allocate_shape(contexts: *mut ShapeContexts) -> i32 {
    if contexts.is_null() {
        return E_INVALIDARG;
    }
    let _transition = SHAPE_TRANSITION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut guard = memory();
    let Some(heap) = guard.as_mut() else {
        return NOT_CREATED;
    };
    if heap.shape.is_some() {
        return E_FAIL;
    }
    let counts = unsafe { ptr::addr_of!((*contexts).counts).read_unaligned() };
    unsafe {
        ptr::addr_of_mut!((*contexts).arrays).write_unaligned([0; 6]);
        ptr::addr_of_mut!((*contexts).device_addresses).write_unaligned([0; 6]);
    }
    let (hosts, devices) = match heap.allocate_shape(counts) {
        Ok(allocation) => allocation,
        Err(error) => return error,
    };
    drop(guard);
    let result = runtime::start(devices[4], counts[4]);
    if result != S_OK {
        if let Some(heap) = memory().as_mut() {
            heap.release_shape();
        }
        return result;
    }
    unsafe {
        ptr::addr_of_mut!((*contexts).arrays).write_unaligned(hosts);
        ptr::addr_of_mut!((*contexts).device_addresses).write_unaligned(devices);
    }
    S_OK
}

#[unsafe(export_name = "AcpHalReleaseShapeContexts")]
extern "system" fn release_shape() -> i32 {
    let _transition = SHAPE_TRANSITION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    runtime::stop();
    if memory().as_mut().is_some_and(Heap::release_shape) {
        S_OK
    } else {
        E_FAIL
    }
}
