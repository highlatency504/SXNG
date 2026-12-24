use std::{ffi::c_void, mem::size_of, ptr, sync::OnceLock};

use windows_sys::Win32::{
    Foundation::{E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, E_POINTER, S_FALSE, S_OK},
    System::{
        LibraryLoader::{GetModuleHandleW, GetProcAddress},
        Memory::{
            MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE, PAGE_EXECUTE_READ,
            PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_READONLY,
            PAGE_READWRITE, PAGE_WRITECOPY, VirtualQuery,
        },
    },
};

use super::{ALIGNMENT_MASK, ALIGNMENT_SHIFT, MAX_ALIGNMENT_EXPONENT};

type Allocate = unsafe extern "system" fn(usize, u64) -> *mut c_void;
type Free = unsafe extern "system" fn(*mut c_void, u64);

#[derive(Clone, Copy)]
pub(super) struct Hooks {
    pub allocate: Allocate,
    pub free: Free,
}

const GRAPHICS_ALLOCATOR: u64 = 128 << 16;
const WRITE_COMBINED: u64 = 1 << 29;
const PAGE_64K: u64 = 1 << 14;
const PAGE_2M: u64 = 2 << 14;
const TWO_MIB: usize = 2 << 20;
const _: () = assert!(size_of::<[usize; 2]>() == 16);

pub(super) fn default_graphics_pages(attributes: u64) -> Option<bool> {
    let allowed = GRAPHICS_ALLOCATOR | WRITE_COMBINED | PAGE_64K | PAGE_2M | ALIGNMENT_MASK;
    let exponent = (attributes & ALIGNMENT_MASK) >> ALIGNMENT_SHIFT;
    if attributes & !allowed != 0
        || attributes & (GRAPHICS_ALLOCATOR | WRITE_COMBINED) != GRAPHICS_ALLOCATOR | WRITE_COMBINED
        || !(2..=MAX_ALIGNMENT_EXPONENT).contains(&exponent)
    {
        return None;
    }
    match attributes & (PAGE_64K | PAGE_2M) {
        PAGE_64K => Some(false),
        PAGE_2M => Some(true),
        _ => None,
    }
}

pub(super) fn hooks() -> Result<Option<Hooks>, i32> {
    static TABLE: OnceLock<usize> = OnceLock::new();
    let address = *TABLE.get_or_init(|| unsafe {
        let image = GetModuleHandleW(ptr::null());
        if image.is_null() {
            return 0;
        }
        GetProcAddress(image, c"__XMemAllocationHooks__".as_ptr().cast()).map_or(0, |f| f as usize)
    });
    if address == 0 {
        return Ok(None);
    }
    let table = ptr::with_exposed_provenance::<[usize; 2]>(address);
    if !table.is_aligned()
        || !permissions(address, size_of::<[usize; 2]>(), |access| {
            matches!(
                access,
                PAGE_READONLY
                    | PAGE_READWRITE
                    | PAGE_WRITECOPY
                    | PAGE_EXECUTE_READ
                    | PAGE_EXECUTE_READWRITE
                    | PAGE_EXECUTE_WRITECOPY
            )
        })
    {
        return Err(E_INVALIDARG);
    }
    let [allocate, free] = unsafe { table.read() };
    if allocate == 0 && free == 0 {
        return Ok(None);
    }
    let executable = |address| {
        permissions(address, 1, |access| {
            matches!(
                access,
                PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY
            )
        })
    };
    if !executable(allocate) || !executable(free) {
        return Err(E_INVALIDARG);
    }
    Ok(Some(Hooks {
        allocate: unsafe { std::mem::transmute::<usize, Allocate>(allocate) },
        free: unsafe { std::mem::transmute::<usize, Free>(free) },
    }))
}

fn permissions(start: usize, bytes: usize, permits: impl Fn(u32) -> bool) -> bool {
    let Some(end) = start.checked_add(bytes) else {
        return false;
    };
    let mut at = start;
    while at < end {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        if unsafe {
            VirtualQuery(
                ptr::with_exposed_provenance(at),
                &mut info,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        } == 0
            || info.State != MEM_COMMIT
            || info.Protect & PAGE_GUARD != 0
            || !permits(info.Protect & 0xff)
        {
            return false;
        }
        let Some(next) = (info.BaseAddress as usize).checked_add(info.RegionSize) else {
            return false;
        };
        if next <= at {
            return false;
        }
        at = next;
    }
    true
}

#[repr(C)]
#[derive(Default)]
struct Backing {
    address: usize,
    lease: *mut c_void,
}

struct Lease {
    address: *mut c_void,
    attributes: u64,
    free: Free,
}

impl Drop for Lease {
    fn drop(&mut self) {
        unsafe { (self.free)(self.address, self.attributes) };
    }
}

#[unsafe(export_name = "SxngAllocateDisplayBacking")]
unsafe extern "system" fn allocate_display(
    bytes: usize,
    alignment: usize,
    out: *mut Backing,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(Backing::default()) };
    let hooks = match hooks() {
        Ok(Some(pair)) => pair,
        Ok(None) => return S_FALSE,
        Err(error) => return error,
    };
    if bytes == 0
        || !alignment.is_power_of_two()
        || alignment > (1 << 31)
        || !bytes.is_multiple_of(alignment)
    {
        return E_INVALIDARG;
    }
    let pages = if bytes >= TWO_MIB { PAGE_2M } else { PAGE_64K };
    let exponent = u64::from(alignment.trailing_zeros());
    let attributes = GRAPHICS_ALLOCATOR | pages | exponent << ALIGNMENT_SHIFT | WRITE_COMBINED;
    let address = unsafe { (hooks.allocate)(bytes, attributes) };
    if address.is_null() {
        return E_OUTOFMEMORY;
    }
    let lease = Lease {
        address,
        attributes,
        free: hooks.free,
    };
    if !address.addr().is_multiple_of(alignment)
        || !permissions(address.addr(), bytes, |access| {
            matches!(access, PAGE_READWRITE | PAGE_WRITECOPY)
        })
    {
        return E_FAIL;
    }
    unsafe { address.cast::<u8>().write_bytes(0, bytes) };
    unsafe {
        out.write(Backing {
            address: address.addr(),
            lease: Box::into_raw(Box::new(lease)).cast(),
        });
    }
    S_OK
}

#[unsafe(export_name = "SxngReleaseDisplayBacking")]
unsafe extern "system" fn release_display(lease: *mut Lease) {
    if !lease.is_null() {
        drop(unsafe { Box::from_raw(lease) });
    }
}
