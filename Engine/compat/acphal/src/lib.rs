#![cfg(all(windows, target_arch = "x86_64"))]

use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    ffi::c_void,
    ptr,
    sync::{Mutex, MutexGuard},
};

use windows_sys::Win32::Foundation::{
    E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, ERROR_INVALID_ADDRESS, S_OK, SetLastError,
};

const APU_BASE: u32 = 0x1_0000;
const HEAP_ALREADY_CREATED: i32 = 0x8aca_0001_u32 as i32;

struct Block {
    address: u32,
    host: usize,
    layout: Layout,
}

struct Heap {
    end: u32,
    blocks: Vec<Block>,
}

static HEAP: Mutex<Heap> = Mutex::new(Heap {
    end: 0,
    blocks: Vec::new(),
});

fn heap() -> MutexGuard<'static, Heap> {
    HEAP.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn aligned(base: u32, align: u32) -> Option<u32> {
    base.checked_add(align - 1)
        .map(|rounded| rounded & !(align - 1))
}

impl Heap {
    fn find_range(&self, size: u32, align: u32) -> Option<(usize, u32)> {
        let mut start = APU_BASE;
        for (index, block) in self.blocks.iter().enumerate() {
            let address = aligned(start, align)?;
            if address.checked_add(size)? <= block.address {
                return Some((index, address));
            }
            start = block.address + block.layout.size() as u32;
        }
        let address = aligned(start, align)?;
        (address.checked_add(size)? <= self.end).then_some((self.blocks.len(), address))
    }

    fn to_apu(&self, host: usize) -> Option<u32> {
        self.blocks.iter().find_map(|block| {
            let offset = host.checked_sub(block.host)?;
            (offset < block.layout.size()).then(|| block.address + offset as u32)
        })
    }

    fn to_virtual(&self, address: u32) -> Option<usize> {
        let index = self
            .blocks
            .partition_point(|block| block.address <= address)
            .checked_sub(1)?;
        let block = &self.blocks[index];
        let offset = (address - block.address) as usize;
        (offset < block.layout.size()).then(|| block.host + offset)
    }
}

#[unsafe(export_name = "ApuCreateHeap")]
extern "system" fn create_heap(cached: u32, non_cached: u32) -> i32 {
    let Some(end) = APU_BASE.checked_add(cached).filter(|&end| end > APU_BASE) else {
        return E_INVALIDARG;
    };
    if non_cached != 0 {
        return E_NOTIMPL;
    }
    let mut heap = heap();
    if heap.end != 0 {
        return HEAP_ALREADY_CREATED;
    }
    heap.end = end;
    S_OK
}

#[unsafe(export_name = "ApuAlloc")]
unsafe extern "system" fn allocate(
    out: *mut *mut c_void,
    apu: *mut u32,
    size: u32,
    align: u32,
    flags: u32,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if !apu.is_null() {
        unsafe { apu.write(0) };
    }
    if size == 0 || align < 4 || !align.is_power_of_two() {
        return E_INVALIDARG;
    }
    if flags != 0 {
        return E_NOTIMPL;
    }
    let Ok(layout) = Layout::from_size_align(size as usize, align as usize) else {
        return E_INVALIDARG;
    };
    let mut heap = heap();
    let Some((index, address)) = heap.find_range(size, align) else {
        return E_OUTOFMEMORY;
    };
    if heap.blocks.try_reserve(1).is_err() {
        return E_OUTOFMEMORY;
    }
    let host = unsafe { alloc_zeroed(layout) };
    if host.is_null() {
        return E_OUTOFMEMORY;
    }
    heap.blocks.insert(
        index,
        Block {
            address,
            host: host as usize,
            layout,
        },
    );
    unsafe { out.write(host.cast()) };
    if !apu.is_null() {
        unsafe { apu.write(address) };
    }
    S_OK
}

#[unsafe(export_name = "ApuFree")]
extern "system" fn release(host: *mut c_void) {
    if host.is_null() {
        return;
    }
    let layout = {
        let mut heap = heap();
        heap.blocks
            .iter()
            .position(|block| block.host == host as usize)
            .map(|index| heap.blocks.remove(index).layout)
    };
    match layout {
        Some(layout) => unsafe { dealloc(host.cast(), layout) },
        None => unsafe { SetLastError(ERROR_INVALID_ADDRESS) },
    }
}

#[unsafe(export_name = "ApuMapVirtualAddress")]
extern "system" fn map_virtual(host: *const c_void) -> u32 {
    heap().to_apu(host as usize).unwrap_or_default()
}

#[unsafe(export_name = "ApuMapApuAddress")]
extern "system" fn map_apu(address: u32) -> *mut c_void {
    heap()
        .to_virtual(address)
        .map_or(ptr::null_mut(), |host| host as *mut c_void)
}

#[unsafe(export_name = "ApuIsVirtualAddressValid")]
extern "system" fn valid_virtual(host: *const c_void, align: u32) -> bool {
    heap()
        .to_apu(host as usize)
        .is_some_and(|address| align == 0 || address.is_multiple_of(align))
}

#[unsafe(export_name = "AcpHalAllocateShapeContexts")]
extern "system" fn allocate_shape(contexts: *mut c_void) -> i32 {
    if contexts.is_null() {
        E_INVALIDARG
    } else {
        E_NOTIMPL
    }
}

#[unsafe(export_name = "AcpHalReleaseShapeContexts")]
extern "system" fn release_shape() -> i32 {
    E_NOTIMPL
}

#[unsafe(export_name = "AcpHalCreate")]
unsafe extern "system" fn create_hal(out: *mut *mut c_void) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    E_NOTIMPL
}
