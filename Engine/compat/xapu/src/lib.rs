#![cfg(all(windows, target_arch = "x86_64"))]

use std::{ffi::c_void, ptr};

use windows_sys::Win32::Foundation::{
    E_INVALIDARG, E_NOTIMPL, E_POINTER, ERROR_INVALID_HANDLE, SetLastError,
};

#[unsafe(export_name = "XApuConnect")]
unsafe extern "system" fn connect(
    input: *const c_void,
    output: *mut c_void,
    handle: *mut *mut c_void,
) -> i32 {
    if handle.is_null() {
        return E_POINTER;
    }
    unsafe { handle.write(ptr::null_mut()) };
    if input.is_null() || output.is_null() {
        E_INVALIDARG
    } else {
        E_NOTIMPL
    }
}

#[unsafe(export_name = "XApuDisconnect")]
extern "system" fn disconnect(handle: *mut c_void) -> i32 {
    if handle.is_null() {
        E_INVALIDARG
    } else {
        E_NOTIMPL
    }
}

#[unsafe(export_name = "XApuEnqueueCommand")]
extern "system" fn enqueue(handle: *mut c_void, command: *const c_void, _: *mut u32) -> i32 {
    if handle.is_null() || command.is_null() {
        E_INVALIDARG
    } else {
        E_NOTIMPL
    }
}

#[unsafe(export_name = "XApuDequeueResult")]
extern "system" fn dequeue(handle: *mut c_void, result: *mut c_void) -> i32 {
    if handle.is_null() || result.is_null() {
        E_INVALIDARG
    } else {
        E_NOTIMPL
    }
}

#[unsafe(export_name = "XApuGetResultCount")]
extern "system" fn count(_: *mut c_void, _: *mut u32) -> u32 {
    unsafe { SetLastError(ERROR_INVALID_HANDLE) };
    0
}
