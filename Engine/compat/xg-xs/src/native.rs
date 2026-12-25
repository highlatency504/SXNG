use windows_sys::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL};

use crate::descriptor::{Format, TextureShape};

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct NativeSurfaceDesc {
    dimension: u32,
    width: u32,
    height: u32,
    depth_or_array: u32,
    mip_count: u32,
    element_bytes: u32,
    block_side: u32,
    samples: u32,
    swizzle: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct NativeMip {
    pub macro_offset: u64,
    pub tail_offset: u32,
    pub pitch: u32,
    pub rows: u32,
    pub padded_depth: u32,
    pub tail_x: u32,
    pub tail_y: u32,
    pub tail_z: u32,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct NativeSurface {
    pub size: u64,
    pub slice_size: u64,
    pub alignment: u32,
    pub block_width: u32,
    pub block_height: u32,
    pub block_depth: u32,
    pub first_tail: u32,
    pub mips: [NativeMip; 15],
}

const _: () = assert!(size_of::<NativeSurfaceDesc>() == 36);
const _: () = assert!(size_of::<NativeMip>() == 40);
const _: () = assert!(size_of::<NativeSurface>() == 640);

unsafe extern "C" {
    fn sxng_addr_query(desc: *const NativeSurfaceDesc, out: *mut NativeSurface) -> i32;
    fn sxng_addr_offset(
        desc: *const NativeSurfaceDesc,
        mip: u32,
        x: u32,
        y: u32,
        z: u32,
        out: *mut u64,
    ) -> i32;
    fn sxng_addr_copy(
        desc: *const NativeSurfaceDesc,
        mip: u32,
        first_slice: u32,
        tiled: *mut u8,
        linear: *mut u8,
        row_pitch: u32,
        depth_pitch: u32,
        detile: u32,
    ) -> i32;
}

fn result(status: i32) -> Result<(), i32> {
    match status {
        0 => Ok(()),
        1 => Err(E_INVALIDARG),
        2 => Err(E_NOTIMPL),
        _ => Err(E_FAIL),
    }
}

impl NativeSurfaceDesc {
    pub fn new(shape: &TextureShape, format: Format, swizzle: u32) -> Self {
        Self {
            dimension: shape.dimension,
            width: shape.width,
            height: shape.height,
            depth_or_array: shape.layers,
            mip_count: shape.mips,
            element_bytes: format.bytes,
            block_side: format.block,
            samples: 1,
            swizzle,
        }
    }

    pub fn query(&self) -> Result<NativeSurface, i32> {
        let mut surface = NativeSurface::default();
        result(unsafe { sxng_addr_query(self, &mut surface) })?;
        Ok(surface)
    }

    pub fn with_samples(mut self, samples: u32) -> Self {
        self.samples = samples;
        self
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TiledPlane {
    pub desc: NativeSurfaceDesc,
    pub block: [u32; 3],
    pub block_side: u32,
}

impl TiledPlane {
    pub fn new(desc: NativeSurfaceDesc, surface: &NativeSurface) -> Self {
        Self {
            desc,
            block: [
                surface.block_width,
                surface.block_height,
                surface.block_depth,
            ],
            block_side: desc.block_side,
        }
    }

    pub fn offset(&self, mip: u32, x: u32, y: u32, z: u32) -> Result<u64, i32> {
        let mut offset = 0;
        result(unsafe { sxng_addr_offset(&self.desc, mip, x, y, z, &mut offset) })?;
        Ok(offset)
    }

    pub unsafe fn copy(
        &self,
        (mip, slice): (u32, u32),
        tiled: *mut u8,
        linear: *mut u8,
        row_pitch: u32,
        depth_pitch: u32,
        detile: bool,
    ) -> Result<(), i32> {
        result(unsafe {
            sxng_addr_copy(
                &self.desc,
                mip,
                slice,
                tiled,
                linear,
                row_pitch,
                depth_pitch,
                u32::from(detile),
            )
        })
    }
}
