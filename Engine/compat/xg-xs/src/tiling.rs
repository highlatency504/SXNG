use windows_sys::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, S_OK};

use crate::{descriptor::TEXTURE_3D, layout::TexturePlan};

const TILE_BYTES: u64 = 65536;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct PackedMips {
    standard: u8,
    packed: u8,
    padding: [u8; 2],
    tiles: u32,
    start: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct SubresourceTiling {
    width: u32,
    height: u16,
    depth: u16,
    start: u32,
}

const _: () = assert!(size_of::<PackedMips>() == 12);
const _: () = assert!(size_of::<SubresourceTiling>() == 12);

pub(crate) unsafe fn describe(
    plan: &TexturePlan,
    total_tiles: *mut u32,
    packed: *mut PackedMips,
    shape: *mut [u32; 3],
    count: *mut u32,
    first: u32,
    out: *mut SubresourceTiling,
) -> i32 {
    let Some(tiled) = plan.tiled[0] else {
        return E_FAIL;
    };
    let plane = &plan.layout.planes[0];
    if plane.alignment != TILE_BYTES {
        return E_FAIL;
    }
    if tiled.block[2] != 1 || plan.layout.plane_count != 1 || plan.layout.dimension == TEXTURE_3D {
        return E_NOTIMPL;
    }
    let Ok(total) = u32::try_from(plane.size / TILE_BYTES) else {
        return E_INVALIDARG;
    };
    let standard = plane.standard_mips;
    let tail = plane.tail_mips;
    let tail_bytes = if standard == 0 {
        plane.slice_size
    } else if tail != 0 {
        plane.mips[standard as usize - 1].offset
    } else {
        0
    };
    let Ok(tail_tiles) = u32::try_from(tail_bytes / TILE_BYTES) else {
        return E_INVALIDARG;
    };
    let layers = plane.mips[0].depth_or_array;
    if tail != 0 && layers > 2 {
        return E_NOTIMPL;
    }
    let available = standard * layers;
    let amount = unsafe { count.as_ref() }
        .map(|requested| (*requested).min(available.saturating_sub(first)))
        .unwrap_or(0);
    if amount != 0 && out.is_null() {
        return E_POINTER;
    }
    if !total_tiles.is_null() {
        unsafe { total_tiles.write(total) };
    }
    if !packed.is_null() {
        unsafe {
            packed.write(PackedMips {
                standard: standard as u8,
                packed: tail as u8,
                tiles: tail_tiles,
                ..Default::default()
            })
        };
    }
    if !shape.is_null() {
        unsafe {
            shape.write([
                tiled.block[0] * tiled.block_side,
                tiled.block[1] * tiled.block_side,
                tiled.block[2],
            ])
        };
    }
    for index in 0..amount {
        let subresource = first + index;
        let slice = subresource / standard;
        let level = subresource % standard;
        let mip = &plane.mips[level as usize];
        let value = if tail != 0 && slice != 0 {
            SubresourceTiling::default()
        } else {
            SubresourceTiling {
                width: mip.padded[0] / tiled.block[0],
                height: (mip.padded[1] / tiled.block[1]) as u16,
                depth: 1,
                start: ((u64::from(slice) * plane.slice_size + mip.offset) / TILE_BYTES) as u32,
            }
        };
        unsafe { out.add(index as usize).write(value) };
    }
    if !count.is_null() {
        unsafe { count.write(amount) };
    }
    S_OK
}
