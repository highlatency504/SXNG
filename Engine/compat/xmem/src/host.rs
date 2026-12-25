use std::{ffi::c_void, ptr, sync::OnceLock};

use windows_sys::Win32::{
    Foundation::{
        E_FAIL, E_INVALIDARG, ERROR_INVALID_ADDRESS, ERROR_NOT_SUPPORTED, GetLastError,
        INVALID_HANDLE_VALUE, S_OK,
    },
    System::{
        Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory},
        Memory::{
            MEM_COMMIT, MEM_FREE, MEM_MAPPED, MEM_PRIVATE, MEM_RELEASE, MEM_RESERVE,
            MEMORY_BASIC_INFORMATION, MemoryRegionInfo, PAGE_NOACCESS, PAGE_READWRITE,
            QueryVirtualMemoryInformation, VirtualAlloc, VirtualFree, VirtualQuery,
            WIN32_MEMORY_REGION_INFORMATION,
        },
    },
};

use super::XBOX_PHYSICAL_PAGE_BYTES as PAGE;

const PRIVATE: u32 = 1;
const MAPPED_PAGE_FILE: u32 = 1 << 3;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct RegionSignature {
    flags: u32,
    allocation_protect: u32,
}

pub(super) struct Region {
    pub base: usize,
    pub end: usize,
    signature: RegionSignature,
    committed: usize,
}

impl Region {
    pub fn query(address: usize) -> Result<Self, u32> {
        let mut info = WIN32_MEMORY_REGION_INFORMATION::default();
        let mut returned = 0;
        let success = unsafe {
            QueryVirtualMemoryInformation(
                INVALID_HANDLE_VALUE,
                ptr::with_exposed_provenance(address),
                MemoryRegionInfo,
                (&raw mut info).cast(),
                size_of_val(&info),
                &mut returned,
            )
        };
        if success == 0 {
            return Err(unsafe { GetLastError() });
        }
        if returned < size_of_val(&info) {
            return Err(ERROR_INVALID_ADDRESS);
        }
        let base = info.AllocationBase.addr();
        let end = base
            .checked_add(info.RegionSize)
            .filter(|&end| (base..end).contains(&address))
            .ok_or(ERROR_INVALID_ADDRESS)?;
        Ok(Self {
            base,
            end,
            signature: RegionSignature {
                flags: unsafe { info.Anonymous.Flags },
                allocation_protect: info.AllocationProtect,
            },
            committed: info.CommitSize,
        })
    }

    pub fn placeholder_signature(base: usize, bytes: usize) -> Result<RegionSignature, u32> {
        let region = Self::query(base)?;
        if region.base != base
            || base.checked_add(bytes) != Some(region.end)
            || region.committed != 0
            || region.signature.flags & PRIVATE == 0
            || region.signature.allocation_protect != PAGE_NOACCESS
        {
            return Err(ERROR_INVALID_ADDRESS);
        }
        if region.signature == ordinary_reservation_signature()? {
            return Err(ERROR_NOT_SUPPORTED);
        }
        Ok(region.signature)
    }

    pub fn private_signature(&self) -> Option<RegionSignature> {
        (self.signature.flags & PRIVATE != 0).then_some(self.signature)
    }

    pub fn committed_bytes(&self) -> usize {
        self.committed
    }

    pub fn is_placeholder(&self, signature: RegionSignature) -> bool {
        self.signature == signature && self.committed == 0
    }

    pub fn is_pagefile_view(&self, base: usize, end: usize) -> bool {
        self.base == base
            && self.end == end
            && self.signature.flags & MAPPED_PAGE_FILE != 0
            && self.signature.allocation_protect == PAGE_READWRITE
    }
}

fn ordinary_reservation_signature() -> Result<RegionSignature, u32> {
    static SIGNATURE: OnceLock<RegionSignature> = OnceLock::new();
    if let Some(signature) = SIGNATURE.get() {
        return Ok(*signature);
    }
    let address = unsafe { VirtualAlloc(ptr::null(), PAGE, MEM_RESERVE, PAGE_NOACCESS) };
    if address.is_null() {
        return Err(unsafe { GetLastError() });
    }
    let region = Region::query(address.addr());
    if unsafe { VirtualFree(address, 0, MEM_RELEASE) } == 0 {
        return Err(unsafe { GetLastError() });
    }
    let signature = region?.signature;
    Ok(*SIGNATURE.get_or_init(|| signature))
}

fn memory_information(address: usize) -> Option<MEMORY_BASIC_INFORMATION> {
    let mut info = MEMORY_BASIC_INFORMATION::default();
    if unsafe {
        VirtualQuery(
            ptr::with_exposed_provenance(address),
            &mut info,
            size_of_val(&info),
        )
    } == 0
    {
        return None;
    }
    Some(info)
}

pub(super) fn free_span(address: usize) -> Option<(usize, usize)> {
    let info = memory_information(address)?;
    if info.State != MEM_FREE {
        return None;
    }
    let base = info.BaseAddress.addr();
    let end = base.checked_add(info.RegionSize)?;
    (base..end).contains(&address).then_some((base, end))
}

pub(super) unsafe fn read_process_range(address: usize, bytes: usize, out: *mut c_void) -> i32 {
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

pub(super) fn read_process_value(address: usize, bytes: usize) -> Result<u64, i32> {
    let mut value = [0; size_of::<u64>()];
    if !matches!(bytes, 4 | 8) || !address.is_multiple_of(bytes) {
        return Err(E_INVALIDARG);
    }
    let status = unsafe { read_process_range(address, bytes, value.as_mut_ptr().cast()) };
    if status == S_OK {
        Ok(u64::from_le_bytes(value))
    } else {
        Err(status)
    }
}

pub(super) fn write_private_value(
    address: usize,
    bytes: usize,
    allocation_base: usize,
    value: u64,
) -> Result<(), i32> {
    let value = value.to_le_bytes();
    write_private_range(address, allocation_base, &value[..bytes])
}

pub(super) fn write_private_range(
    address: usize,
    allocation_base: usize,
    data: &[u8],
) -> Result<(), i32> {
    validate_private_range(address, data.len(), allocation_base)?;
    let mut written = 0;
    let status = unsafe {
        WriteProcessMemory(
            INVALID_HANDLE_VALUE,
            ptr::with_exposed_provenance_mut(address),
            data.as_ptr().cast(),
            data.len(),
            &mut written,
        )
    };
    if status != 0 && written == data.len() {
        Ok(())
    } else {
        Err(E_FAIL)
    }
}

pub(super) fn validate_private_range(
    address: usize,
    bytes: usize,
    allocation_base: usize,
) -> Result<(), i32> {
    let info = memory_information(address).ok_or(E_INVALIDARG)?;
    let end = info
        .BaseAddress
        .addr()
        .checked_add(info.RegionSize)
        .ok_or(E_INVALIDARG)?;
    if info.State != MEM_COMMIT
        || info.Type != MEM_PRIVATE
        || info.AllocationBase.addr() != allocation_base
        || info.Protect != PAGE_READWRITE
        || address.checked_add(bytes).is_none_or(|stop| stop > end)
    {
        return Err(E_INVALIDARG);
    }
    Ok(())
}

pub(super) fn is_committed_view(mut address: usize, end: usize, base: usize) -> bool {
    while address < end {
        let Some(info) = memory_information(address) else {
            return false;
        };
        if info.State != MEM_COMMIT
            || info.Type != MEM_MAPPED
            || info.AllocationBase.addr() != base
            || info.Protect != PAGE_READWRITE
        {
            return false;
        }
        let Some(next) = info.BaseAddress.addr().checked_add(info.RegionSize) else {
            return false;
        };
        if next <= address {
            return false;
        }
        address = next;
    }
    true
}
