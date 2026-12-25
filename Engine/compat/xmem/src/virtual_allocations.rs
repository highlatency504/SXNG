use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use windows_sys::Win32::{
    Foundation::{E_INVALIDARG, ERROR_INVALID_ADDRESS, ERROR_NOT_ENOUGH_MEMORY, GetLastError},
    System::Memory::{MEM_RELEASE, VirtualFree},
};

use super::host::{self, Region, RegionSignature};

struct Allocation {
    generation: u64,
    end: usize,
    signature: RegionSignature,
    graphics_end: Option<usize>,
    default_allocator: bool,
}

static ALLOCATIONS: LazyLock<Mutex<HashMap<usize, Allocation>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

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
    let generation = NEXT_GENERATION
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .map_err(|_| ERROR_NOT_ENOUGH_MEMORY)?;
    allocations.retain(|&base, allocation| allocation.end <= address || base >= region.end);
    allocations.insert(
        address,
        Allocation {
            generation,
            end: region.end,
            signature,
            graphics_end: graphics.then_some(end),
            default_allocator,
        },
    );
    Ok(())
}

pub(super) struct PrivateCapture {
    address: usize,
    bytes: usize,
    base: usize,
    generation: u64,
}

impl PrivateCapture {
    pub(super) fn new(address: usize, bytes: usize) -> Result<Self, i32> {
        if bytes == 0 {
            return Err(E_INVALIDARG);
        }
        let region = Region::query(address).map_err(|_| E_INVALIDARG)?;
        let allocations = ALLOCATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let allocation = allocations.get(&region.base).ok_or(E_INVALIDARG)?;
        let capture = Self {
            address,
            bytes,
            base: region.base,
            generation: allocation.generation,
        };
        if capture.matches(allocation, &region) {
            Ok(capture)
        } else {
            Err(E_INVALIDARG)
        }
    }

    fn matches(&self, allocation: &Allocation, region: &Region) -> bool {
        allocation.generation == self.generation
            && region.base == self.base
            && region.end == allocation.end
            && region.private_signature() == Some(allocation.signature)
            && self
                .address
                .checked_add(self.bytes)
                .is_some_and(|end| allocation.graphics_end.is_some_and(|limit| end <= limit))
    }

    pub(super) fn publish(self, value: u64) -> Result<(), i32> {
        if self.bytes == 4 && value > u32::MAX.into() {
            return Err(E_INVALIDARG);
        }
        self.with_live(|| host::write_private_value(self.address, self.bytes, self.base, value))
    }

    pub(super) fn read(&self) -> Result<u64, i32> {
        self.with_live(|| host::read_process_value(self.address, self.bytes))
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(super) fn validate(&self) -> Result<(), i32> {
        self.with_live(|| host::validate_private_range(self.address, self.bytes, self.base))
    }

    pub(super) fn publish_spans<'a>(
        &self,
        spans: impl Iterator<Item = (usize, &'a [u8])>,
    ) -> Result<(), i32> {
        self.with_live(|| {
            host::validate_private_range(self.address, self.bytes, self.base)?;
            for (offset, data) in spans {
                host::write_private_range(self.address + offset, self.base, data)?;
            }
            Ok(())
        })
    }

    fn with_live<T>(&self, action: impl FnOnce() -> Result<T, i32>) -> Result<T, i32> {
        let allocations = ALLOCATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let allocation = allocations.get(&self.base).ok_or(E_INVALIDARG)?;
        let region = Region::query(self.address).map_err(|_| E_INVALIDARG)?;
        if !self.matches(allocation, &region) {
            return Err(E_INVALIDARG);
        }
        action()
    }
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
