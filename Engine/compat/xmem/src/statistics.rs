use windows_sys::Win32::{
    Foundation::{E_FAIL, E_INVALIDARG, S_OK},
    System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
};

use super::{CPU_ALLOCATIONS, physical, virtual_allocations};

#[repr(C)]
struct Statistics {
    size: u32,
    version: u32,
    cpu_allocations: u64,
    cpu_bytes: u64,
    virtual_allocations: u64,
    virtual_reserved_bytes: u64,
    virtual_committed_bytes: u64,
    live_physical_pages: u64,
    held_physical_pages: u64,
    backing_sections: u64,
    backing_bytes: u64,
    reservations: u64,
    reserved_bytes: u64,
    mapped_views: u64,
    mapped_bytes: u64,
    ready_bytes: u64,
    host_total_physical_bytes: u64,
    host_available_physical_bytes: u64,
}

const _: () = assert!(size_of::<Statistics>() == 136);

pub(super) struct AllocationUsage {
    pub cpu_allocations: usize,
    pub cpu_bytes: usize,
    pub virtual_memory: virtual_allocations::Usage,
    pub physical: physical::Usage,
}

pub(super) fn allocation_usage(check_readiness: bool) -> Result<AllocationUsage, u32> {
    let (cpu_allocations, cpu_bytes) = {
        let allocations = CPU_ALLOCATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            allocations.len(),
            allocations
                .values()
                .map(|layout| layout.size())
                .sum::<usize>(),
        )
    };
    Ok(AllocationUsage {
        cpu_allocations,
        cpu_bytes,
        virtual_memory: virtual_allocations::usage()?,
        physical: physical::usage(check_readiness),
    })
}

#[unsafe(export_name = "SxngQueryXMemStatistics")]
unsafe extern "system" fn query(out: *mut Statistics, capacity: usize) -> i32 {
    if out.is_null() || !out.is_aligned() || capacity < size_of::<Statistics>() {
        return E_INVALIDARG;
    }

    let mut host = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    if unsafe { GlobalMemoryStatusEx(&mut host) } == 0 {
        return E_FAIL;
    }
    let Ok(allocations) = allocation_usage(true) else {
        return E_FAIL;
    };
    let usage = allocations.physical;
    unsafe {
        out.write(Statistics {
            size: size_of::<Statistics>() as u32,
            version: 1,
            cpu_allocations: allocations.cpu_allocations as u64,
            cpu_bytes: allocations.cpu_bytes as u64,
            virtual_allocations: allocations.virtual_memory.allocations as u64,
            virtual_reserved_bytes: allocations.virtual_memory.reserved_bytes as u64,
            virtual_committed_bytes: allocations.virtual_memory.committed_bytes as u64,
            live_physical_pages: usage.live_pages as u64,
            held_physical_pages: usage.held_pages as u64,
            backing_sections: usage.backing_sections as u64,
            backing_bytes: usage.backing_bytes as u64,
            reservations: usage.mappings.reservations as u64,
            reserved_bytes: usage.mappings.reserved_bytes as u64,
            mapped_views: usage.mappings.views as u64,
            mapped_bytes: usage.mappings.mapped_bytes as u64,
            ready_bytes: usage.mappings.ready_bytes as u64,
            host_total_physical_bytes: host.ullTotalPhys,
            host_available_physical_bytes: host.ullAvailPhys,
        });
    }
    S_OK
}
