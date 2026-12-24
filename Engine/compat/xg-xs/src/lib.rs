#![cfg(all(windows, target_arch = "x86_64"))]

mod computer;
mod descriptor;
mod layout;
mod native;
mod tiling;

use std::{ffi::c_void, ptr};

use descriptor::{Format, LINEAR_LAYOUT, STORAGE_FLAGS, TextureDesc, TextureShape, requested_mode};
use layout::TexturePlan;
use native::NativeSurfaceDesc;
use windows_sys::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, S_OK};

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
    if desc.sample_count > 1 {
        return match multisample_storage(desc) {
            Ok(storage) => {
                unsafe { allocation.write(storage) };
                S_OK
            }
            Err(error) => error,
        };
    }
    let plan = match texture_plan(&desc) {
        Ok(plan) => plan,
        Err(error) => return error,
    };
    unsafe { allocation.write([plan.layout.size, plan.layout.alignment]) };
    S_OK
}

fn multisample_storage(mut desc: TextureDesc) -> Result<[u64; 2], i32> {
    let samples = desc.sample_count;
    desc.sample_count = 1;
    let shape = TextureShape::from_desc(&desc)?;
    let swizzle = requested_mode(&desc)?;
    if desc.mip_count != 1 || !matches!(swizzle, 24 | 27) {
        return Err(E_NOTIMPL);
    }
    let stencil = Format {
        bytes: 1,
        block: 1,
        stencil: false,
    };
    let formats = [shape.format, stencil];
    let mut size = 0u64;
    let mut alignment = 0u64;
    for &format in &formats[..1 + usize::from(shape.format.stencil)] {
        let surface = NativeSurfaceDesc::new(&shape, format, swizzle)
            .with_samples(samples)
            .query()?;
        let align = u64::from(surface.alignment);
        if !align.is_power_of_two() || surface.size == 0 {
            return Err(E_FAIL);
        }
        size = size
            .checked_next_multiple_of(align)
            .and_then(|offset| offset.checked_add(surface.size))
            .ok_or(E_INVALIDARG)?;
        alignment = alignment.max(align);
    }
    Ok([size, alignment])
}

fn texture_plan(desc: &TextureDesc) -> Result<TexturePlan, i32> {
    let shape = TextureShape::from_desc(desc)?;
    TexturePlan::build(&shape, requested_mode(desc)?)
}
