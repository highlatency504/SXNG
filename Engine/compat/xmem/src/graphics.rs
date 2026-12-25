use std::{ffi::c_void, ptr, sync::OnceLock};

use windows_sys::Win32::{
    Foundation::{
        E_POINTER, ERROR_INVALID_ADDRESS, ERROR_NOT_READY, ERROR_NOT_SUPPORTED,
        INVALID_HANDLE_VALUE, S_OK,
    },
    System::{
        Memory::{
            MEM_ADDRESS_REQUIREMENTS, MEM_COMMIT, MEM_EXTENDED_PARAMETER, MEM_EXTENDED_PARAMETER_0,
            MEM_EXTENDED_PARAMETER_1, MEM_RELEASE, MEM_REPLACE_PLACEHOLDER, MEM_RESERVE,
            MEM_RESERVE_PLACEHOLDER, MemExtendedParameterAddressRequirements, PAGE_NOACCESS,
            PAGE_READONLY, PAGE_READWRITE, VirtualAlloc2, VirtualFree,
        },
        SystemInformation::{GetSystemInfo, SYSTEM_INFO},
    },
};

use super::XBOX_PHYSICAL_PAGE_BYTES;

const SHARED_GRAPHICS: u64 = 3;
const ADDRESS_32_BIT: u64 = 4;
const GRAPHICS_RESERVATION: u64 = 0x20;
const COHERENT_HEAP: u64 = 0x180;
const WRITE_COMBINED_HEAP: u64 = 0x280;
const HEAP_CLASS: u64 = GRAPHICS_RESERVATION | COHERENT_HEAP | WRITE_COMBINED_HEAP;
const ADDRESS_BITS: u64 = 7 << 12;
const LOW_LIMIT: usize = 1 << 32;
pub(super) const XBOX_PAGE_OPTIONS: u32 = 0x2040_0000;
pub(super) const PLACEHOLDER_RESERVATION: u32 = MEM_RESERVE | MEM_RESERVE_PLACEHOLDER;
const PLACEHOLDER_SUBRANGE: u32 = XBOX_PAGE_OPTIONS | MEM_RESERVE | MEM_REPLACE_PLACEHOLDER;
const XBOX_LARGE_PAGES: u32 = 0x2000_0000;
const CONSOLE_PROTECTION: u32 = 0x7fe00;
const PAGE_2M: usize = 1 << 21;

struct AddressSpace {
    lowest: usize,
    highest: usize,
    granularity: usize,
}

static SPACE: OnceLock<AddressSpace> = OnceLock::new();

#[unsafe(export_name = "SxngConfigureGraphicsAddressSpace")]
unsafe extern "system" fn configure(lowest: *mut u64, highest: *mut u64) -> i32 {
    if lowest.is_null() || highest.is_null() || lowest == highest {
        return E_POINTER;
    }

    let space = SPACE.get_or_init(|| {
        let mut info = SYSTEM_INFO::default();
        unsafe { GetSystemInfo(&mut info) };
        AddressSpace {
            lowest: info.lpMinimumApplicationAddress as usize,
            highest: info.lpMaximumApplicationAddress as usize,
            granularity: info.dwAllocationGranularity as usize,
        }
    });
    unsafe {
        lowest.write(space.lowest as u64);
        highest.write(space.highest as u64);
    }
    S_OK
}

pub(super) fn allocate(
    base: *mut c_void,
    size: usize,
    kind: u32,
    flags: u64,
    protection: u32,
) -> *mut c_void {
    allocate_with_owner(base, size, kind, flags, protection, false)
}

pub(super) fn allocate_default_graphics(size: usize, large: bool) -> *mut c_void {
    let kind = MEM_RESERVE | MEM_COMMIT | if large { XBOX_LARGE_PAGES } else { 0 };
    allocate_with_owner(
        ptr::null_mut(),
        size,
        kind,
        SHARED_GRAPHICS | WRITE_COMBINED_HEAP,
        PAGE_READWRITE,
        true,
    )
}

fn allocate_with_owner(
    base: *mut c_void,
    size: usize,
    kind: u32,
    flags: u64,
    protection: u32,
    default_allocator: bool,
) -> *mut c_void {
    let reserve_and_commit = MEM_RESERVE | MEM_COMMIT;
    let page_options = kind & XBOX_PAGE_OPTIONS;
    let subrange = kind == PLACEHOLDER_SUBRANGE;
    let placeholder = kind == PLACEHOLDER_RESERVATION
        || (page_options == XBOX_PAGE_OPTIONS && kind & !XBOX_PAGE_OPTIONS == MEM_RESERVE);
    let kind = match kind & !XBOX_PAGE_OPTIONS {
        MEM_COMMIT => reserve_and_commit,
        PLACEHOLDER_RESERVATION => MEM_RESERVE,
        _ if subrange => MEM_RESERVE,
        kind => kind,
    };
    let protection = protection & !CONSOLE_PROTECTION;
    if flags & !(SHARED_GRAPHICS | ADDRESS_32_BIT | HEAP_CLASS | ADDRESS_BITS) != 0
        || !matches!(
            flags & HEAP_CLASS,
            0 | GRAPHICS_RESERVATION | COHERENT_HEAP | WRITE_COMBINED_HEAP
        )
        || !matches!(page_options, 0 | XBOX_LARGE_PAGES | XBOX_PAGE_OPTIONS)
        || (kind != MEM_RESERVE && kind != reserve_and_commit)
        || !matches!(
            protection,
            0 | PAGE_NOACCESS | PAGE_READONLY | PAGE_READWRITE
        )
        || ((placeholder || subrange) && !size.is_multiple_of(XBOX_PHYSICAL_PAGE_BYTES))
        || (base.is_null() == subrange)
    {
        return super::error(ERROR_NOT_SUPPORTED);
    }
    let Some(space) = SPACE.get() else {
        return super::error(ERROR_NOT_READY);
    };
    let field = (flags & ADDRESS_BITS) >> 12;
    let (lowest, limit) = if flags & ADDRESS_32_BIT != 0 {
        (space.lowest, LOW_LIMIT)
    } else {
        let bits = if field == 0 { 40 } else { 47 - field };
        (space.lowest.max(LOW_LIMIT), 1 << bits)
    };
    let highest = space.highest.min(limit - 1);
    if highest
        .checked_sub(lowest)
        .is_none_or(|span| size - 1 > span)
    {
        return super::error(ERROR_INVALID_ADDRESS);
    }
    if subrange {
        let address = base.addr();
        return if address.is_multiple_of(XBOX_PHYSICAL_PAGE_BYTES)
            && address >= lowest
            && address
                .checked_add(size - 1)
                .is_some_and(|end| end <= highest)
            && super::physical::contains_reservation(address, size)
        {
            base
        } else {
            super::error(ERROR_INVALID_ADDRESS)
        };
    }
    let alignment = if page_options == XBOX_LARGE_PAGES {
        PAGE_2M
    } else {
        space.granularity
    };
    let (kind, protection) = match (placeholder, protection) {
        (true, _) => (kind | MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS),
        (_, 0) => (kind, PAGE_NOACCESS),
        (_, protection) => (kind, protection),
    };
    let mut requirements = MEM_ADDRESS_REQUIREMENTS {
        LowestStartingAddress: lowest as *mut c_void,
        HighestEndingAddress: highest as *mut c_void,
        Alignment: alignment,
    };
    let mut parameter = MEM_EXTENDED_PARAMETER {
        Anonymous1: MEM_EXTENDED_PARAMETER_0 {
            _bitfield: MemExtendedParameterAddressRequirements as u64,
        },
        Anonymous2: MEM_EXTENDED_PARAMETER_1 {
            Pointer: (&raw mut requirements).cast(),
        },
    };
    let address = unsafe {
        VirtualAlloc2(
            INVALID_HANDLE_VALUE,
            ptr::null(),
            size,
            kind,
            protection,
            &mut parameter,
            1,
        )
    };
    if !address.is_null() {
        let registered = if placeholder {
            super::physical::register_reservation(address.addr(), size)
        } else {
            let shared = flags & SHARED_GRAPHICS == SHARED_GRAPHICS;
            super::virtual_allocations::register(address.addr(), size, shared, default_allocator)
        };
        if let Err(code) = registered {
            unsafe { VirtualFree(address, 0, MEM_RELEASE) };
            return super::error(code);
        }
    }
    address
}
