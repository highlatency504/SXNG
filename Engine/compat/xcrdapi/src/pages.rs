use std::{ffi::c_void, ptr};

use windows_sys::Win32::Foundation::{E_INVALIDARG, E_OUTOFMEMORY};

use super::memory;

const PAGE_BYTES: usize = 64 << 10;

#[link(name = "xmem", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngRetainPhysicalPages(pages: *const usize, count: usize, token: *mut u64) -> i32;
    fn SxngMapRetainedPhysicalPages(token: u64, address: *mut *mut c_void) -> i32;
    fn SxngReleasePhysicalPages(token: u64) -> i32;
}

pub(super) struct Range {
    pub address: usize,
    pages: Option<RetainedPages>,
}

struct RetainedPages {
    token: u64,
    offset: usize,
}

impl Range {
    pub(super) const fn new(address: usize) -> Self {
        Self {
            address,
            pages: None,
        }
    }

    pub(super) fn retain_pages(&mut self, offset: u16, bytes: u32) -> Result<(), i32> {
        let list = ptr::with_exposed_provenance::<usize>(self.address);
        if list.is_null() || !list.is_aligned() {
            return Err(E_INVALIDARG);
        }
        let offset = usize::from(offset);
        let count = (offset + bytes as usize).div_ceil(PAGE_BYTES);
        let mut pages = Vec::<usize>::new();
        pages.try_reserve_exact(count).map_err(|_| E_OUTOFMEMORY)?;
        unsafe {
            memory::copy(
                list.cast(),
                pages.as_mut_ptr().cast(),
                count * size_of::<usize>(),
            )
            .map_err(|_| E_INVALIDARG)?;
            pages.set_len(count);
        }
        let mut token = 0;
        match unsafe { SxngRetainPhysicalPages(pages.as_ptr(), count, &raw mut token) } {
            0 => {
                self.pages = Some(RetainedPages { token, offset });
                Ok(())
            }
            error => Err(error),
        }
    }

    pub(super) fn resolve(&self) -> Result<usize, i32> {
        let Some(pages) = &self.pages else {
            return Ok(self.address);
        };
        let mut view = ptr::null_mut();
        match unsafe { SxngMapRetainedPhysicalPages(pages.token, &raw mut view) } {
            0 => Ok(view.expose_provenance() + pages.offset),
            error => Err(error),
        }
    }
}

impl Drop for RetainedPages {
    fn drop(&mut self) {
        unsafe { SxngReleasePhysicalPages(self.token) };
    }
}
