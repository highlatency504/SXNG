use std::{ffi::CStr, io, os::windows::ffi::OsStrExt, path::Path, ptr};

use windows_sys::Win32::{
    Foundation::{FreeLibrary, HMODULE},
    System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
};

use super::services::{ObservationV1, ServicesV1};

pub(super) const REQUIREMENTS_EXPORT: &CStr = c"sxng_guest_required_services_v1";
pub(super) const ENTRY_EXPORT: &CStr = c"sxng_guest_entry_v1";
type Requirements = unsafe extern "system" fn() -> u64;
type Entry = unsafe extern "system" fn(*const ServicesV1, *mut ObservationV1) -> u32;

pub(super) struct Module(HMODULE);

impl Module {
    pub(super) unsafe fn load(path: &Path) -> io::Result<Self> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let handle =
            unsafe { LoadLibraryExW(path.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    pub(super) unsafe fn required_services(&self) -> Result<u64, &'static CStr> {
        let function = unsafe { GetProcAddress(self.0, REQUIREMENTS_EXPORT.as_ptr().cast()) }
            .ok_or(REQUIREMENTS_EXPORT)?;
        let requirements: Requirements = unsafe { std::mem::transmute(function) };
        Ok(unsafe { requirements() })
    }

    pub(super) unsafe fn invoke(
        &self,
        services: &ServicesV1,
        observation: &mut ObservationV1,
    ) -> Result<u32, &'static CStr> {
        let function =
            unsafe { GetProcAddress(self.0, ENTRY_EXPORT.as_ptr().cast()) }.ok_or(ENTRY_EXPORT)?;
        let entry: Entry = unsafe { std::mem::transmute(function) };
        Ok(unsafe { entry(services, observation) })
    }

    pub(super) fn close(mut self) -> io::Result<()> {
        let handle = std::mem::replace(&mut self.0, ptr::null_mut());
        if unsafe { FreeLibrary(handle) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { FreeLibrary(self.0) };
        }
    }
}
