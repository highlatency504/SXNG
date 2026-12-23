#![cfg(all(windows, target_arch = "x86_64"))]

mod factory;
mod storage_file;

use std::ffi::c_void;

use windows_sys::core::GUID;

#[unsafe(export_name = "DStorageGetFactory")]
unsafe extern "system" fn storage_factory(iid: *const GUID, out: *mut *mut c_void) -> i32 {
    unsafe { factory::open(iid, out) }
}
