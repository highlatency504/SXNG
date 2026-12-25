#![cfg(all(windows, target_arch = "x86_64"))]

mod allocation_hooks;
mod budget;
mod graphics;
mod host;
mod mapping;
mod physical;
mod statistics;
mod virtual_allocations;

use std::{
    alloc::{Layout, alloc, dealloc},
    collections::HashMap,
    ffi::c_void,
    ptr,
    sync::{LazyLock, Mutex},
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY,
        ERROR_NOT_SUPPORTED, HANDLE, INVALID_HANDLE_VALUE, SetLastError,
    },
    System::Memory::{
        MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, MEMORY_BASIC_INFORMATION, PAGE_NOACCESS,
        PAGE_READONLY, PAGE_READWRITE, VirtualAlloc, VirtualFree, VirtualQuery,
    },
};

const ALIGNMENT_SHIFT: u32 = 24;
const ALIGNMENT_MASK: u64 = 31 << ALIGNMENT_SHIFT;
const MAX_ALIGNMENT_EXPONENT: u64 = 16;
const DSP_WORK_MEMORY_ATTRIBUTES: u64 = 0xf081_4000;
const XBOX_PHYSICAL_PAGE_BYTES: usize = 1 << 16;

#[repr(C)]
struct MemoryQuery {
    host: MEMORY_BASIC_INFORMATION,
    flags: u64,
    tag: u32,
    reserved: u32,
}

const _: () = assert!(size_of::<MemoryQuery>() == 64);

static CPU_ALLOCATIONS: LazyLock<Mutex<HashMap<usize, Layout>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn error<T: Default>(code: u32) -> T {
    unsafe { SetLastError(code) };
    T::default()
}

#[unsafe(export_name = "XMemAllocDefault")]
pub extern "system" fn alloc_default(size: usize, attributes: u64) -> *mut c_void {
    if size == 0 {
        return error(ERROR_INVALID_PARAMETER);
    }
    if let Some(large) = allocation_hooks::default_graphics_pages(attributes) {
        return graphics::allocate_default_graphics(size, large);
    }
    let exponent = (attributes & ALIGNMENT_MASK) >> ALIGNMENT_SHIFT;
    let cpu_attributes =
        attributes & !ALIGNMENT_MASK == 0 || attributes == DSP_WORK_MEMORY_ATTRIBUTES;
    if !cpu_attributes || exponent == 1 || exponent > MAX_ALIGNMENT_EXPONENT {
        return error(ERROR_NOT_SUPPORTED);
    }
    let Ok(layout) = Layout::from_size_align(size, 1 << exponent.max(4)) else {
        return error(ERROR_INVALID_PARAMETER);
    };
    let mut allocations = CPU_ALLOCATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if allocations.try_reserve(1).is_err() {
        return error(ERROR_NOT_ENOUGH_MEMORY);
    }
    let address = unsafe { alloc(layout) };
    if address.is_null() {
        return error(ERROR_NOT_ENOUGH_MEMORY);
    }
    allocations.insert(address as usize, layout);
    address.cast()
}

#[unsafe(export_name = "XMemFreeDefault")]
pub extern "system" fn free_default(address: *mut c_void, _: u64) {
    if address.is_null() {
        return;
    }
    let layout = CPU_ALLOCATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&(address as usize));
    if let Some(layout) = layout {
        unsafe { dealloc(address.cast(), layout) };
    } else if let Err(code) = virtual_allocations::release_default_graphics(address.addr()) {
        error::<()>(code);
    }
}

#[unsafe(export_name = "XMemAlloc")]
pub extern "system" fn alloc_for_title(size: usize, attributes: u64) -> *mut c_void {
    match allocation_hooks::hooks() {
        Ok(Some(hooks)) => unsafe { (hooks.allocate)(size, attributes) },
        Ok(None) => alloc_default(size, attributes),
        Err(_) => error(ERROR_INVALID_PARAMETER),
    }
}

#[unsafe(export_name = "XMemFree")]
unsafe extern "system" fn free_for_title(address: *mut c_void, attributes: u64) {
    if address.is_null() {
        return;
    }
    match allocation_hooks::hooks() {
        Ok(Some(hooks)) => unsafe { (hooks.free)(address, attributes) },
        Ok(None) => free_default(address, attributes),
        Err(_) => error(ERROR_INVALID_PARAMETER),
    }
}

#[unsafe(export_name = "XMemVirtualAlloc")]
pub extern "system" fn virtual_alloc(
    base: *mut c_void,
    size: usize,
    kind: u32,
    flags: u64,
    protection: u32,
) -> *mut c_void {
    if size == 0 {
        return error(ERROR_INVALID_PARAMETER);
    }
    if (base.is_null() && (flags != 0 || kind == graphics::PLACEHOLDER_RESERVATION))
        || kind & graphics::XBOX_PAGE_OPTIONS != 0
    {
        return graphics::allocate(base, size, kind, flags, protection);
    }
    let reserve_and_commit = MEM_RESERVE | MEM_COMMIT;
    if !base.is_null()
        || (kind != MEM_RESERVE && kind != reserve_and_commit)
        || !matches!(protection, PAGE_NOACCESS | PAGE_READONLY | PAGE_READWRITE)
    {
        return error(ERROR_NOT_SUPPORTED);
    }
    let address = unsafe { VirtualAlloc(ptr::null(), size, kind, protection) };
    if !address.is_null()
        && let Err(code) = virtual_allocations::register(address.addr(), size, false, false)
    {
        unsafe { VirtualFree(address, 0, MEM_RELEASE) };
        return error(code);
    }
    address
}

#[unsafe(export_name = "XMemIsToolsMemAvailable")]
pub extern "system" fn tools_memory_available() -> i32 {
    0
}

#[unsafe(export_name = "XMemVirtualQuery")]
unsafe extern "system" fn virtual_query(
    process: HANDLE,
    address: *const c_void,
    out: *mut MemoryQuery,
) -> i32 {
    if process != INVALID_HANDLE_VALUE {
        return error(ERROR_INVALID_HANDLE);
    }
    if out.is_null() {
        return error(ERROR_INVALID_PARAMETER);
    }
    let mut host = MEMORY_BASIC_INFORMATION::default();
    if unsafe { VirtualQuery(address, &mut host, size_of::<MEMORY_BASIC_INFORMATION>()) } == 0 {
        return 0;
    }
    unsafe {
        out.write(MemoryQuery {
            host,
            flags: 0,
            tag: 0,
            reserved: 0,
        });
    }
    1
}

#[unsafe(export_name = "XMemAllocatePhysicalPages")]
unsafe extern "system" fn allocate_physical_pages(
    flags: u64,
    count: *mut usize,
    pages: *mut usize,
) -> i32 {
    unsafe { physical::allocate(flags, count, pages) }
}

#[unsafe(export_name = "XMemFreePhysicalPages")]
unsafe extern "system" fn free_physical_pages(count: usize, pages: *const usize) -> i32 {
    unsafe { physical::free(count, pages) }
}

#[unsafe(export_name = "XMemMapPhysicalPages")]
unsafe extern "system" fn map_physical_pages(
    address: *mut c_void,
    count: usize,
    pages: *const usize,
) -> *mut c_void {
    match unsafe { physical::map(address, count, pages) } {
        Ok(()) => address,
        Err(code) => error(code),
    }
}

#[unsafe(export_name = "XMemMapPhysicalPagesScatter")]
unsafe extern "system" fn map_scattered_physical_pages(
    addresses: *const *mut c_void,
    count: usize,
    pages: *const usize,
) -> i32 {
    match unsafe { physical::map_scatter(addresses, count, pages) } {
        Ok(()) => 1,
        Err(code) => error(code),
    }
}
