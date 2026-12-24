use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_ADDRESS, ERROR_NOT_ENOUGH_MEMORY, GetLastError},
    System::Memory::{MEM_RELEASE, VirtualFree},
};

use super::host::{self, Region, RegionSignature};

struct Allocation {
    end: usize,
    signature: RegionSignature,
    graphics_end: Option<usize>,
    default_allocator: bool,
}

static ALLOCATIONS: LazyLock<Mutex<HashMap<usize, Allocation>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) struct Usage {
    pub allocations: usize,
    pub reserved_bytes: usize,
    pub committed_bytes: usize,
}

pub(super) fn register(
    address: usize,
    bytes: usize,
    graphics: bool,
    default_allocator: bool,
) -> Result<(), u32> {
    let end = address.checked_add(bytes).ok_or(ERROR_INVALID_ADDRESS)?;
    let region = Region::query(address)?;
    if region.base != address || end > region.end {
        return Err(ERROR_INVALID_ADDRESS);
    }
    let signature = region.private_signature().ok_or(ERROR_INVALID_ADDRESS)?;
    let mut allocations = ALLOCATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    allocations
        .try_reserve(1)
        .map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
    allocations.retain(|&base, allocation| allocation.end <= address || base >= region.end);
    allocations.insert(
        address,
        Allocation {
            end: region.end,
            signature,
            graphics_end: graphics.then_some(end),
            default_allocator,
        },
    );
    Ok(())
}

pub(super) fn release_default_graphics(address: usize) -> Result<(), u32> {
    let mut allocations = ALLOCATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let allocation = allocations
        .get(&address)
        .filter(|allocation| allocation.default_allocator)
        .ok_or(ERROR_INVALID_ADDRESS)?;
    let region = Region::query(address)?;
    if region.base != address
        || region.end != allocation.end
        || region.private_signature() != Some(allocation.signature)
    {
        allocations.remove(&address);
        return Err(ERROR_INVALID_ADDRESS);
    }
    if unsafe {
        VirtualFree(
            std::ptr::with_exposed_provenance_mut(address),
            0,
            MEM_RELEASE,
        )
    } == 0
    {
        return Err(unsafe { GetLastError() });
    }
    allocations.remove(&address);
    Ok(())
}

pub(super) fn contains_graphics(address: usize, bytes: usize) -> bool {
    let Some(end) = address.checked_add(bytes).filter(|&end| end > address) else {
        return false;
    };
    let Ok(region) = Region::query(address) else {
        return false;
    };
    let allocations = ALLOCATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    allocations.get(&region.base).is_some_and(|allocation| {
        region.end == allocation.end
            && region.private_signature() == Some(allocation.signature)
            && allocation.graphics_end.is_some_and(|limit| end <= limit)
    })
}

pub(super) fn usage() -> Result<Usage, u32> {
    let mut allocations = ALLOCATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut reserved_bytes = 0;
    let mut committed_bytes = 0;
    let mut failure = None;
    allocations.retain(|&base, allocation| match Region::query(base) {
        Ok(region)
            if region.base == base
                && region.end == allocation.end
                && region.private_signature() == Some(allocation.signature) =>
        {
            reserved_bytes += region.end - region.base;
            committed_bytes += region.committed_bytes();
            true
        }
        Ok(_) => false,
        Err(_) if host::free_span(base).is_some() => false,
        Err(error) => {
            failure.get_or_insert(error);
            true
        }
    });
    if let Some(error) = failure {
        return Err(error);
    }
    Ok(Usage {
        allocations: allocations.len(),
        reserved_bytes,
        committed_bytes,
    })
}
