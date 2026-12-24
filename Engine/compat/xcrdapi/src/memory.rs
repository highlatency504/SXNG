use std::ptr;

use windows_sys::Win32::{
    Foundation::ERROR_NOACCESS,
    System::{Diagnostics::Debug::ReadProcessMemory, Threading::GetCurrentProcess},
};

pub(super) unsafe fn copy(source: *const u8, target: *mut u8, bytes: usize) -> Result<(), u32> {
    let copied = unsafe {
        ReadProcessMemory(
            GetCurrentProcess(),
            source.cast(),
            target.cast(),
            bytes,
            ptr::null_mut(),
        )
    };
    if copied == 0 {
        Err(ERROR_NOACCESS)
    } else {
        Ok(())
    }
}
