#![cfg(all(windows, target_arch = "x86_64"))]

mod computer;
mod descriptor;
mod layout;
mod native;
mod tiling;

use std::{ffi::c_void, ptr};

use descriptor::{LINEAR_LAYOUT, STORAGE_FLAGS, TextureDesc, TextureShape, requested_mode};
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
    let plan = match texture_plan(desc) {
        Ok(plan) => plan,
        Err(error) => return error,
    };
    unsafe { out.write(computer::create(plan)) };
    S_OK
}

#[unsafe(export_name = "SxngTextureStorage")]
unsafe extern "system" fn texture_storage(
    desc: *const TextureDesc,
    allocation: *mut [u64; 2],
) -> i32 {
    if allocation.is_null() || !allocation.is_aligned() {
        return E_POINTER;
    }
    unsafe { allocation.write([0, 0]) };
    if desc.is_null() {
        return E_INVALIDARG;
    }
    let mut desc = unsafe { desc.read_unaligned() };
    desc.flags &= STORAGE_FLAGS;
    let plan = match texture_plan(&desc) {
        Ok(plan) => plan,
        Err(error) => return error,
    };
    unsafe { allocation.write([plan.layout.size, plan.layout.alignment]) };
    S_OK
}

fn texture_plan(desc: &TextureDesc) -> Result<TexturePlan, i32> {
    let shape = TextureShape::from_desc(desc)?;
    TexturePlan::build(&shape, requested_mode(desc)?)
}
