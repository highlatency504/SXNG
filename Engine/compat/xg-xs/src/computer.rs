use std::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicU32, Ordering, fence},
};

use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_POINTER, S_OK};

use crate::{
    layout::{TextureLayout, TexturePlan},
    native::TiledPlane,
    tiling::{self, PackedMips, SubresourceTiling},
};

#[repr(C)]
struct TextureComputer {
    vtable: &'static ComputerVtable,
    references: AtomicU32,
    plan: TexturePlan,
}

#[repr(C)]
struct ComputerVtable {
    add_ref: unsafe extern "system" fn(*mut TextureComputer) -> u32,
    release: unsafe extern "system" fn(*mut TextureComputer) -> u32,
    get_layout: unsafe extern "system" fn(*const TextureComputer, *mut TextureLayout) -> i32,
    reserved_3: unsafe extern "system" fn(*const TextureComputer) -> i32,
    reserved_4: unsafe extern "system" fn(*const TextureComputer) -> i32,
    reserved_5: unsafe extern "system" fn(*const TextureComputer) -> i32,
    element_offset: unsafe extern "system" fn(
        *const TextureComputer,
        u32,
        u32,
        u64,
        u32,
        u32,
        u32,
        *mut u32,
    ) -> u64,
    reserved_7: unsafe extern "system" fn(*const TextureComputer) -> i32,
    copy_into: unsafe extern "system" fn(
        *const TextureComputer,
        *mut u8,
        u32,
        u32,
        *const u8,
        u32,
        u32,
    ) -> i32,
    copy_from: unsafe extern "system" fn(
        *const TextureComputer,
        *mut u8,
        u32,
        u32,
        u32,
        *const u8,
        u32,
        u32,
    ) -> i32,
    tiling: unsafe extern "system" fn(
        *const TextureComputer,
        *mut u32,
        *mut PackedMips,
        *mut [u32; 3],
        *mut u32,
        u32,
        *mut SubresourceTiling,
    ) -> i32,
    reserved_11: unsafe extern "system" fn(*const TextureComputer) -> i32,
    reserved_12: unsafe extern "system" fn(*const TextureComputer) -> i32,
}

const _: () = assert!(size_of::<ComputerVtable>() == 13 * size_of::<usize>());

static COMPUTER_VTABLE: ComputerVtable = ComputerVtable {
    add_ref,
    release,
    get_layout,
    reserved_3: unsupported,
    reserved_4: unsupported,
    reserved_5: unsupported,
    element_offset,
    reserved_7: unsupported,
    copy_into,
    copy_from,
    tiling,
    reserved_11: unsupported,
    reserved_12: unsupported,
};

pub(crate) fn create(plan: TexturePlan) -> *mut c_void {
    Box::into_raw(Box::new(TextureComputer {
        vtable: &COMPUTER_VTABLE,
        references: AtomicU32::new(1),
        plan,
    }))
    .cast()
}

unsafe extern "system" fn add_ref(this: *mut TextureComputer) -> u32 {
    let Some(this) = (unsafe { this.as_ref() }) else {
        return 0;
    };
    this.references.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn release(this: *mut TextureComputer) -> u32 {
    let Some(computer) = (unsafe { this.as_ref() }) else {
        return 0;
    };
    let remaining = computer.references.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        fence(Ordering::Acquire);
        unsafe { drop(Box::from_raw(this)) };
    }
    remaining
}

unsafe extern "system" fn get_layout(this: *const TextureComputer, out: *mut TextureLayout) -> i32 {
    let Some(computer) = (unsafe { this.as_ref() }) else {
        return E_POINTER;
    };
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(computer.plan.layout) };
    S_OK
}

unsafe extern "system" fn unsupported(_: *const TextureComputer) -> i32 {
    E_NOTIMPL
}

unsafe extern "system" fn element_offset(
    this: *const TextureComputer,
    plane: u32,
    mip: u32,
    x: u64,
    y: u32,
    z: u32,
    sample: u32,
    bit: *mut u32,
) -> u64 {
    if !bit.is_null() {
        unsafe { bit.write(0) };
    }
    if sample != 0 {
        return 0;
    }
    let Some(computer) = (unsafe { this.as_ref() }) else {
        return 0;
    };
    let layout = &computer.plan.layout;
    let Some((plane_layout, mip_layout)) = layout.mip(plane, mip) else {
        return 0;
    };
    if x >= u64::from(mip_layout.elements[0])
        || y >= mip_layout.elements[1]
        || z >= mip_layout.depth_or_array
    {
        return 0;
    }
    if let Some(tiled) = computer.plan.tiled[plane as usize] {
        return tiled
            .offset(mip, x as u32, y, z)
            .ok()
            .filter(|offset| *offset < plane_layout.size)
            .map(|offset| plane_layout.offset + offset)
            .unwrap_or(0);
    }
    layout.element_offset(plane, mip, x, y, z).unwrap_or(0)
}

unsafe extern "system" fn copy_into(
    this: *const TextureComputer,
    texture: *mut u8,
    plane: u32,
    subresource: u32,
    linear: *const u8,
    row_pitch: u32,
    depth_pitch: u32,
) -> i32 {
    let Some(computer) = (unsafe { this.as_ref() }) else {
        return E_POINTER;
    };
    let region = match CopyRegion::new(
        &computer.plan.layout,
        plane,
        subresource,
        row_pitch,
        depth_pitch,
    ) {
        Ok(region) => region,
        Err(error) => return error,
    };
    if let Some(tiled) = computer.plan.tiled[plane as usize] {
        return unsafe { region.copy_tiled(&tiled, texture, linear.cast_mut(), false) };
    }
    unsafe { region.copy(texture, region.texture, linear, region.linear) }
}

unsafe extern "system" fn copy_from(
    this: *const TextureComputer,
    linear: *mut u8,
    plane: u32,
    subresource: u32,
    sample: u32,
    texture: *const u8,
    row_pitch: u32,
    depth_pitch: u32,
) -> i32 {
    if sample != 0 {
        return E_INVALIDARG;
    }
    let Some(computer) = (unsafe { this.as_ref() }) else {
        return E_POINTER;
    };
    let region = match CopyRegion::new(
        &computer.plan.layout,
        plane,
        subresource,
        row_pitch,
        depth_pitch,
    ) {
        Ok(region) => region,
        Err(error) => return error,
    };
    if let Some(tiled) = computer.plan.tiled[plane as usize] {
        return unsafe { region.copy_tiled(&tiled, texture.cast_mut(), linear, true) };
    }
    unsafe { region.copy(linear, region.linear, texture, region.texture) }
}

unsafe extern "system" fn tiling(
    this: *const TextureComputer,
    total_tiles: *mut u32,
    packed: *mut PackedMips,
    shape: *mut [u32; 3],
    count: *mut u32,
    first: u32,
    out: *mut SubresourceTiling,
) -> i32 {
    let Some(computer) = (unsafe { this.as_ref() }) else {
        return E_POINTER;
    };
    unsafe {
        tiling::describe(
            &computer.plan,
            total_tiles,
            packed,
            shape,
            count,
            first,
            out,
        )
    }
}

#[derive(Clone, Copy)]
struct CopyPitch {
    start: usize,
    row: usize,
    depth: usize,
}

struct CopyRegion {
    texture: CopyPitch,
    linear: CopyPitch,
    row_bytes: usize,
    rows: usize,
    depths: usize,
    level: u32,
    slice: u32,
    plane_offset: usize,
    plane_size: usize,
}

impl CopyRegion {
    fn new(
        layout: &TextureLayout,
        plane: u32,
        subresource: u32,
        row_pitch: u32,
        depth_pitch: u32,
    ) -> Result<Self, i32> {
        let level = subresource % layout.mip_count;
        let subresource = layout.subresource(plane, subresource).ok_or(E_INVALIDARG)?;
        let mip = subresource.mip;
        let plane = subresource.plane;
        let row_bytes = (mip.elements[0] * plane.element_bytes) as usize;
        let rows = mip.elements[1] as usize;
        let depths = subresource.depths as usize;
        let row_pitch = row_pitch as usize;
        let depth_pitch = depth_pitch as usize;
        let row_extent = (rows - 1) * row_pitch + row_bytes;
        if row_pitch < row_bytes || (depths > 1 && depth_pitch < row_extent) {
            return Err(E_INVALIDARG);
        }
        let texture = CopyPitch {
            start: (plane.offset + mip.offset + u64::from(subresource.slice) * plane.slice_size)
                as usize,
            row: mip.pitch_bytes as usize,
            depth: plane.slice_size as usize,
        };
        let linear = CopyPitch {
            start: 0,
            row: row_pitch,
            depth: depth_pitch,
        };
        Ok(Self {
            texture,
            linear,
            row_bytes,
            rows,
            depths,
            level,
            slice: subresource.slice,
            plane_offset: plane.offset as usize,
            plane_size: plane.size as usize,
        })
    }

    fn span(&self, pitch: CopyPitch) -> usize {
        pitch.start + (self.depths - 1) * pitch.depth + (self.rows - 1) * pitch.row + self.row_bytes
    }

    unsafe fn copy_tiled(
        &self,
        tiled: &TiledPlane,
        texture: *mut u8,
        linear: *mut u8,
        detile: bool,
    ) -> i32 {
        if texture.is_null() || linear.is_null() {
            return E_POINTER;
        }
        let texture_address = texture as usize;
        let linear_start = linear as usize;
        let Some(texture_start) = texture_address.checked_add(self.plane_offset) else {
            return E_INVALIDARG;
        };
        let Some(texture_end) = texture_start.checked_add(self.plane_size) else {
            return E_INVALIDARG;
        };
        let Some(linear_end) = linear_start.checked_add(self.span(self.linear)) else {
            return E_INVALIDARG;
        };
        if texture_start < linear_end && linear_start < texture_end {
            return E_INVALIDARG;
        }
        match unsafe {
            tiled.copy(
                (self.level, self.slice),
                texture.add(self.plane_offset),
                linear,
                self.linear.row as u32,
                self.linear.depth as u32,
                detile,
            )
        } {
            Ok(()) => S_OK,
            Err(error) => error,
        }
    }
    unsafe fn copy(
        &self,
        destination: *mut u8,
        dst: CopyPitch,
        source: *const u8,
        src: CopyPitch,
    ) -> i32 {
        if destination.is_null() || source.is_null() {
            return E_POINTER;
        }
        let destination_start = destination as usize;
        let source_start = source as usize;
        let Some(destination_end) = destination_start.checked_add(self.span(dst)) else {
            return E_INVALIDARG;
        };
        let Some(source_end) = source_start.checked_add(self.span(src)) else {
            return E_INVALIDARG;
        };
        if destination_start + dst.start < source_end && source_start + src.start < destination_end
        {
            return E_INVALIDARG;
        }
        for z in 0..self.depths {
            let dst_slice = dst.start + z * dst.depth;
            let src_slice = src.start + z * src.depth;
            for y in 0..self.rows {
                unsafe {
                    ptr::copy_nonoverlapping(
                        source.add(src_slice + y * src.row),
                        destination.add(dst_slice + y * dst.row),
                        self.row_bytes,
                    );
                }
            }
        }
        S_OK
    }
}
