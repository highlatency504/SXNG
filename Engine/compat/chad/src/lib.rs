#![cfg(all(windows, target_arch = "x86_64"))]

use std::{ffi::c_void, ptr};

use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_POINTER};

#[unsafe(export_name = "XDspConnectWithMaximumStreamLimit")]
unsafe extern "system" fn connect(
    _: *mut c_void,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    E_NOTIMPL
}

#[unsafe(export_name = "XDspDisconnect")]
extern "system" fn disconnect(connection: *mut c_void) -> i32 {
    if connection.is_null() {
        E_INVALIDARG
    } else {
        E_NOTIMPL
    }
}

#[unsafe(export_name = "XDspActivate")]
unsafe extern "system" fn activate(
    _: *mut c_void,
    _: *const c_void,
    status: *mut *const c_void,
    stream: *mut *mut c_void,
) -> i32 {
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    unsafe {
        status.write(ptr::null());
        stream.write(ptr::null_mut());
    }
    E_NOTIMPL
}

#[unsafe(export_name = "XDspDeactivate")]
extern "system" fn deactivate(stream: *mut c_void) -> i32 {
    if stream.is_null() {
        E_INVALIDARG
    } else {
        E_NOTIMPL
    }
}

#[unsafe(export_name = "XDspSubmitCommand")]
extern "system" fn submit(stream: *mut c_void, command: *const c_void, _: *mut u32) -> i32 {
    if stream.is_null() || command.is_null() {
        E_INVALIDARG
    } else {
        E_NOTIMPL
    }
}
