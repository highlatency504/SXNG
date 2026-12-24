use std::{
    io,
    os::windows::io::{AsRawHandle, BorrowedHandle, FromRawHandle, IntoRawHandle, OwnedHandle},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{ERROR_INVALID_HANDLE, GetLastError, HANDLE, S_OK},
    System::Threading::{CreateEventW, ResetEvent, SetEvent},
};

use super::object::from_win32;

pub(super) struct Event(OwnedHandle);

impl Event {
    pub(super) fn manual_reset() -> io::Result<Self> {
        let handle = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    pub(super) unsafe fn duplicate_from(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() {
            return Err(io::Error::from_raw_os_error(ERROR_INVALID_HANDLE as i32));
        }
        unsafe { BorrowedHandle::borrow_raw(handle) }
            .try_clone_to_owned()
            .map(Self)
    }

    pub(super) fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }

    pub(super) fn set(&self) -> i32 {
        if unsafe { SetEvent(self.raw()) } == 0 {
            return from_win32(unsafe { GetLastError() });
        }
        S_OK
    }

    pub(super) fn reset(&self) {
        unsafe { ResetEvent(self.raw()) };
    }

    pub(super) fn duplicate(&self) -> io::Result<HANDLE> {
        self.0.try_clone().map(IntoRawHandle::into_raw_handle)
    }
}
