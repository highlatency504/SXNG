use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use windows_sys::Win32::Foundation::{ERROR_INVALID_ADDRESS, ERROR_NOT_ENOUGH_MEMORY};

use super::host::{self, Region, RegionSignature};

struct Allocation {
    end: usize,
    signature: RegionSignature,
}

static ALLOCATIONS: LazyLock<Mutex<HashMap<usize, Allocation>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(super) struct Usage {
    pub allocations: usize,
    pub reserved_bytes: usize,
    pub committed_bytes: usize,
}

pub(super) fn register(address: usize, bytes: usize) -> Result<(), u32> {
    let region = Region::query(address)?;
    if region.base != address
        || address
            .checked_add(bytes)
            .is_none_or(|end| end > region.end)
    {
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
        },
    );
    Ok(())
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
