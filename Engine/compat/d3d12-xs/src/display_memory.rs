use std::{ffi::c_void, ptr::NonNull};

use windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_ALLOCATION_INFO;
use windows_sys::Win32::Foundation::{E_FAIL, S_FALSE, S_OK};

#[derive(Default)]
#[repr(C)]
struct Backing {
    address: usize,
    lease: *mut c_void,
}

#[link(name = "xmem", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngAllocateDisplayBacking(bytes: usize, alignment: usize, out: *mut Backing) -> i32;
    fn SxngReleaseDisplayBacking(lease: *mut c_void);
}

pub(super) struct GuestDisplayMemory {
    address: usize,
    lease: NonNull<c_void>,
}

impl GuestDisplayMemory {
    pub(super) fn allocate(
        footprint: Option<D3D12_RESOURCE_ALLOCATION_INFO>,
    ) -> Result<Option<Self>, i32> {
        let (bytes, alignment) = footprint.map_or((0, 0), |layout| {
            (layout.SizeInBytes as usize, layout.Alignment as usize)
        });
        let mut backing = Backing::default();
        let status = unsafe { SxngAllocateDisplayBacking(bytes, alignment, &mut backing) };
        match status {
            S_OK => Ok(Some(Self {
                address: backing.address,
                lease: NonNull::new(backing.lease).ok_or(E_FAIL)?,
            })),
            S_FALSE => Ok(None),
            error => Err(error),
        }
    }

    pub(super) fn address(&self) -> u64 {
        self.address as u64
    }
}

impl Drop for GuestDisplayMemory {
    fn drop(&mut self) {
        unsafe { SxngReleaseDisplayBacking(self.lease.as_ptr()) };
    }
}
