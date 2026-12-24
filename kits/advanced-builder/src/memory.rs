use anyhow::{Context, Result, ensure};
use windows::Win32::System::Memory::*;

const PAGE: usize = 4096;

pub struct Guarded {
    base: *mut u8,
}

impl Guarded {
    pub fn new() -> Result<Self> {
        unsafe {
            let base = VirtualAlloc(None, 2 * PAGE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
            ensure!(!base.is_null(), "guarded allocation");
            let pages = Self { base: base.cast() };
            let mut previous = PAGE_PROTECTION_FLAGS::default();
            VirtualProtect(
                pages.base.add(PAGE).cast(),
                PAGE,
                PAGE_NOACCESS,
                &mut previous,
            )
            .context("guard page")?;
            Ok(pages)
        }
    }

    pub fn at_end(&self, bytes: &[u8]) -> Result<*const u8> {
        ensure!(bytes.len() <= PAGE, "guarded data exceeds a page");
        unsafe {
            let start = self.base.add(PAGE - bytes.len());
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), start, bytes.len());
            Ok(start)
        }
    }

    pub fn guard(&self) -> *const u8 {
        unsafe { self.base.add(PAGE) }
    }
}

impl Drop for Guarded {
    fn drop(&mut self) {
        let _ = unsafe { VirtualFree(self.base.cast(), 0, MEM_RELEASE) };
    }
}
