#![cfg(all(windows, target_arch = "x86_64"))]

mod computer;
mod descriptor;
mod layout;
mod native;
mod tiling;

use std::{ffi::c_void, ptr};

use descriptor::{LINEAR_LAYOUT, TextureDesc, TextureShape, requested_mode};
use layout::TexturePlan;
use native::NativeSurfaceDesc;
use windows_sys::Win32::Foundation::{E_INVALIDARG, E_POINTER, S_OK};

#[unsafe(export_name = "XGSuggestSwizzleMode")]
unsafe extern "system" fn suggest(desc: *const TextureDesc, _: u32, mode: *mut u32) -> i32 {
    if mode.is_null() {
        return E_POINTER;
    }
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let shape = match TextureShape::from_desc(desc) {
        Ok(shape) => shape,
        Err(error) => return error,
    };
    let selected = match requested_mode(desc) {
        Ok(selected) => selected,
        Err(error) => return error,
    };
    if selected != 0
        && let Err(error) = NativeSurfaceDesc::new(&shape, shape.format, selected).query()
    {
        return error;
    }
    unsafe { mode.write(LINEAR_LAYOUT | selected) };
    S_OK
}

#[unsafe(export_name = "XGCreateTextureComputer")]
unsafe extern "system" fn create_computer(desc: *const TextureDesc, out: *mut *mut c_void) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let shape = match TextureShape::from_desc(desc) {
        Ok(shape) => shape,
        Err(error) => return error,
    };
    let plan = match requested_mode(desc).and_then(|mode| TexturePlan::build(&shape, mode)) {
        Ok(plan) => plan,
        Err(error) => return error,
    };
    unsafe { out.write(computer::create(plan)) };
    S_OK
}
