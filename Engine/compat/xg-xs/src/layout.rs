use windows_sys::Win32::Foundation::E_FAIL;

use crate::{
    descriptor::{Format, TEXTURE_3D, TextureShape},
    native::{NativeSurface, NativeSurfaceDesc, TiledPlane},
};

pub(crate) const MAX_MIPS: usize = 15;
const MAX_PLANES: usize = 4;
pub(crate) const PITCH_ALIGNMENT: u32 = 256;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct MipLayout {
    pub size: u64,
    pub offset: u64,
    pub slice_size: u64,
    pub pitch_texels: u32,
    pub pitch_bytes: u32,
    pub alignment: u32,
    pub padded: [u32; 3],
    pub elements: [u32; 2],
    pub texels: [u32; 2],
    pub depth_or_array: u32,
    pub samples: u32,
    pub swizzle: u32,
    reserved_before_banks: u32,
    pub bank_rotation: [u64; 2],
    pub slice_depth: u32,
    pub in_tail: u32,
    pub tail_position: u32,
    reserved_tail: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct PlaneLayout {
    pub usage: u32,
    reserved_before_size: u32,
    pub size: u64,
    pub slice_size: u64,
    pub offset: u64,
    pub alignment: u64,
    pub element_bytes: u32,
    pub standard_mips: u32,
    pub tail_mips: u32,
    reserved_before_mips: u32,
    pub mips: [MipLayout; MAX_MIPS],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct TextureLayout {
    pub size: u64,
    pub alignment: u64,
    pub mip_count: u32,
    pub plane_count: u32,
    pub planes: [PlaneLayout; MAX_PLANES],
    pub dimension: u32,
    reserved_tail: u32,
}

const _: () = assert!(size_of::<MipLayout>() == 0x70);
const _: () = assert!(size_of::<PlaneLayout>() == 0x6c8);
const _: () = assert!(size_of::<TextureLayout>() == 0x1b40);

impl TextureLayout {
    pub fn linear(shape: &TextureShape) -> Self {
        let usage = if shape.depth_stencil && (shape.format.stencil || shape.mips == 1) {
            7
        } else {
            1
        };
        let mut layout = Self {
            alignment: u64::from(PITCH_ALIGNMENT),
            mip_count: shape.mips,
            plane_count: if shape.format.stencil { 2 } else { 1 },
            dimension: shape.dimension,
            ..Default::default()
        };
        layout.planes[0] = PlaneLayout::linear(shape, shape.format, usage, 0);
        layout.size = layout.planes[0].size;
        if shape.format.stencil {
            let stencil = Format {
                bytes: 1,
                block: 1,
                stencil: false,
            };
            layout.planes[1] = PlaneLayout::linear(shape, stencil, 8, layout.size);
            layout.size += layout.planes[1].size;
        }
        layout
    }

    pub fn mip(&self, plane: u32, mip: u32) -> Option<(&PlaneLayout, &MipLayout)> {
        if plane >= self.plane_count || mip >= self.mip_count {
            return None;
        }
        let plane = &self.planes[plane as usize];
        Some((plane, &plane.mips[mip as usize]))
    }

    pub fn element_offset(&self, plane: u32, mip: u32, x: u64, y: u32, z: u32) -> Option<u64> {
        let (plane, mip) = self.mip(plane, mip)?;
        if x >= u64::from(mip.elements[0]) || y >= mip.elements[1] || z >= mip.depth_or_array {
            return None;
        }
        Some(
            plane.offset
                + u64::from(z) * plane.slice_size
                + mip.offset
                + u64::from(y) * u64::from(mip.pitch_bytes)
                + x * u64::from(plane.element_bytes),
        )
    }

    pub fn subresource(&self, plane: u32, subresource: u32) -> Option<Subresource<'_>> {
        let level = subresource % self.mip_count;
        let slice = subresource / self.mip_count;
        let (plane, mip) = self.mip(plane, level)?;
        let volume = self.dimension == TEXTURE_3D;
        if (volume && slice != 0) || slice >= mip.depth_or_array {
            return None;
        }
        Some(Subresource {
            plane,
            mip,
            slice,
            depths: if volume { mip.depth_or_array } else { 1 },
        })
    }
}

impl PlaneLayout {
    fn linear(shape: &TextureShape, format: Format, usage: u32, offset: u64) -> Self {
        let mut plane = Self {
            usage,
            offset,
            alignment: u64::from(PITCH_ALIGNMENT),
            element_bytes: format.bytes,
            standard_mips: shape.mips,
            ..Default::default()
        };
        let first_width = shape.width.div_ceil(format.block);
        let first_height = shape.height.div_ceil(format.block);
        let row_alignment = PITCH_ALIGNMENT / format.bytes;
        let mut chain = 0;
        for level in (0..shape.mips).rev() {
            let factor = 1u32 << level;
            let width = (shape.width >> level).max(1);
            let height = (shape.height >> level).max(1);
            let pitch = first_width.div_ceil(factor).div_ceil(row_alignment) * row_alignment;
            let padded_height = first_height.div_ceil(factor);
            let pitch_bytes = pitch * format.bytes;
            let slice_size = u64::from(pitch_bytes) * u64::from(padded_height);
            let depth_or_array = if shape.is_volume() {
                (shape.layers >> level).max(1)
            } else {
                shape.layers
            };
            plane.mips[level as usize] = MipLayout {
                size: if shape.is_volume() {
                    slice_size * u64::from(shape.layers)
                } else {
                    slice_size
                },
                offset: chain,
                slice_size,
                pitch_texels: pitch * format.block,
                pitch_bytes,
                alignment: PITCH_ALIGNMENT,
                padded: [pitch, padded_height, shape.layers],
                elements: [width.div_ceil(format.block), height.div_ceil(format.block)],
                texels: [width, height],
                depth_or_array,
                samples: 1,
                slice_depth: 1,
                ..Default::default()
            };
            chain += slice_size;
        }
        plane.slice_size = chain;
        plane.size = chain * u64::from(shape.layers);
        plane
    }
}

pub(crate) struct Subresource<'a> {
    pub plane: &'a PlaneLayout,
    pub mip: &'a MipLayout,
    pub slice: u32,
    pub depths: u32,
}

pub(crate) struct TexturePlan {
    pub layout: TextureLayout,
    pub tiled: [Option<TiledPlane>; MAX_PLANES],
}

impl TexturePlan {
    pub fn build(shape: &TextureShape, swizzle: u32) -> Result<Self, i32> {
        if swizzle == 0 {
            return Ok(Self {
                layout: TextureLayout::linear(shape),
                tiled: [None; MAX_PLANES],
            });
        }
        let count = if shape.format.stencil { 2 } else { 1 };
        let mut plan = Self {
            layout: TextureLayout {
                mip_count: shape.mips,
                plane_count: count,
                dimension: shape.dimension,
                ..Default::default()
            },
            tiled: [None; MAX_PLANES],
        };
        for index in 0..count as usize {
            let (format, usage) = if index == 0 {
                let usage = if shape.depth_stencil && (shape.format.stencil || shape.mips == 1) {
                    7
                } else {
                    1
                };
                (shape.format, usage)
            } else {
                (
                    Format {
                        bytes: 1,
                        block: 1,
                        stencil: false,
                    },
                    8,
                )
            };
            let desc = NativeSurfaceDesc::new(shape, format, swizzle);
            let surface = desc.query()?;
            if surface.size == 0
                || surface.slice_size == 0
                || !surface.alignment.is_power_of_two()
                || surface.block_width == 0
                || surface.block_height == 0
                || surface.block_depth == 0
                || surface.first_tail > shape.mips
            {
                return Err(E_FAIL);
            }
            let alignment = u64::from(surface.alignment);
            let offset = plan.layout.size.next_multiple_of(alignment);
            let plane = PlaneLayout::tiled(shape, format, usage, offset, swizzle, &surface);
            plan.layout.alignment = plan.layout.alignment.max(alignment);
            plan.layout.size = offset + surface.size;
            plan.layout.planes[index] = plane;
            plan.tiled[index] = Some(TiledPlane::new(desc, &surface));
        }
        Ok(plan)
    }
}

impl PlaneLayout {
    fn tiled(
        shape: &TextureShape,
        format: Format,
        usage: u32,
        offset: u64,
        swizzle: u32,
        surface: &NativeSurface,
    ) -> Self {
        let mut plane = Self {
            usage,
            size: surface.size,
            slice_size: surface.slice_size,
            offset,
            alignment: u64::from(surface.alignment),
            element_bytes: format.bytes,
            standard_mips: surface.first_tail,
            tail_mips: shape.mips - surface.first_tail,
            ..Default::default()
        };
        let thick = surface.block_depth > 1;
        for level in 0..shape.mips {
            let native = surface.mips[level as usize];
            let width = (shape.width >> level).max(1);
            let height = (shape.height >> level).max(1);
            let depth_or_array = if shape.is_volume() {
                (shape.layers >> level).max(1)
            } else {
                shape.layers
            };
            let padded_depth = if shape.is_volume() {
                native.padded_depth
            } else {
                shape.layers
            };
            let pitch_bytes = native.pitch * format.bytes;
            let in_tail = level >= surface.first_tail;
            let slice_size = if in_tail && thick {
                u64::from(surface.alignment / surface.block_depth)
            } else {
                u64::from(pitch_bytes) * u64::from(native.rows)
            };
            let mip_offset = if in_tail {
                if thick {
                    0
                } else {
                    u64::from(native.tail_offset)
                }
            } else {
                native.macro_offset
            };
            let mip_swizzle = if in_tail {
                match swizzle {
                    2 | 6 | 10 | 18 | 22 | 26 => 2,
                    23 | 27 => 3,
                    24 => 24,
                    _ => 1,
                }
            } else {
                swizzle
            };
            plane.mips[level as usize] = MipLayout {
                size: slice_size
                    * if shape.is_volume() {
                        u64::from(padded_depth)
                    } else {
                        1
                    },
                offset: mip_offset,
                slice_size,
                pitch_texels: native.pitch * format.block,
                pitch_bytes,
                alignment: if in_tail {
                    PITCH_ALIGNMENT
                } else {
                    surface.alignment
                },
                padded: [native.pitch, native.rows, padded_depth],
                elements: [width.div_ceil(format.block), height.div_ceil(format.block)],
                texels: [width, height],
                depth_or_array,
                samples: 1,
                swizzle: mip_swizzle,
                slice_depth: surface.block_depth,
                in_tail: u32::from(in_tail),
                tail_position: if in_tail && thick {
                    native.tail_x | (native.tail_y << 11)
                } else {
                    0
                },
                ..Default::default()
            };
        }
        plane
    }
}
