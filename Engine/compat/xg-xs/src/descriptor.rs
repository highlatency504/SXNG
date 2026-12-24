use windows::Win32::Graphics::Dxgi::Common::*;
use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL};

pub(crate) const LINEAR_LAYOUT: u32 = 0x100;
pub(crate) const ROW_MAJOR: u32 = 1;
pub(crate) const TEXTURE_1D: u32 = 2;
pub(crate) const TEXTURE_2D: u32 = 3;
pub(crate) const TEXTURE_3D: u32 = 4;
const RENDER_TARGET: u32 = 1;
pub(crate) const DEPTH_STENCIL: u32 = 2;
pub(crate) const STORAGE_FLAGS: u32 = RENDER_TARGET | DEPTH_STENCIL;
const SUPPORTED_RESOURCE_FLAGS: u32 = 0x1ff;
const GUEST_TEXTURE_PLACEMENT_HINTS: u32 = 0x0030_0000;
const GUEST_R10G10B10_7E3_A2_FLOAT: DXGI_FORMAT = DXGI_FORMAT(116);
const GUEST_R10G10B10_6E4_A2_FLOAT: DXGI_FORMAT = DXGI_FORMAT(117);
const GUEST_D16_UNORM_S8_UINT: DXGI_FORMAT = DXGI_FORMAT(118);
const GUEST_R16_UNORM_X8_TYPELESS: DXGI_FORMAT = DXGI_FORMAT(119);
const GUEST_X16_TYPELESS_G8_UINT: DXGI_FORMAT = DXGI_FORMAT(120);

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct TextureDesc {
    pub dimension: u32,
    pub alignment: u64,
    pub width: u64,
    pub height: u32,
    pub depth_or_array: u16,
    pub mip_count: u16,
    pub format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub layout: u32,
    pub flags: u32,
}

const _: () = assert!(size_of::<TextureDesc>() == 56);

#[derive(Clone, Copy)]
pub(crate) struct Format {
    pub bytes: u32,
    pub block: u32,
    pub stencil: bool,
}

impl Format {
    fn from_dxgi(format: u32) -> Result<Self, i32> {
        let representation = match DXGI_FORMAT(format as i32) {
            DXGI_FORMAT_BC1_TYPELESS
            | DXGI_FORMAT_BC1_UNORM
            | DXGI_FORMAT_BC1_UNORM_SRGB
            | DXGI_FORMAT_BC4_TYPELESS
            | DXGI_FORMAT_BC4_UNORM
            | DXGI_FORMAT_BC4_SNORM => Self::compressed(8),
            DXGI_FORMAT_BC2_TYPELESS
            | DXGI_FORMAT_BC2_UNORM
            | DXGI_FORMAT_BC2_UNORM_SRGB
            | DXGI_FORMAT_BC3_TYPELESS
            | DXGI_FORMAT_BC3_UNORM
            | DXGI_FORMAT_BC3_UNORM_SRGB
            | DXGI_FORMAT_BC5_TYPELESS
            | DXGI_FORMAT_BC5_UNORM
            | DXGI_FORMAT_BC5_SNORM
            | DXGI_FORMAT_BC6H_TYPELESS
            | DXGI_FORMAT_BC6H_UF16
            | DXGI_FORMAT_BC6H_SF16
            | DXGI_FORMAT_BC7_TYPELESS
            | DXGI_FORMAT_BC7_UNORM
            | DXGI_FORMAT_BC7_UNORM_SRGB => Self::compressed(16),

            DXGI_FORMAT_D24_UNORM_S8_UINT
            | DXGI_FORMAT_R24G8_TYPELESS
            | DXGI_FORMAT_R24_UNORM_X8_TYPELESS
            | DXGI_FORMAT_X24_TYPELESS_G8_UINT => Self::with_stencil(4),
            DXGI_FORMAT_D32_FLOAT_S8X24_UINT
            | DXGI_FORMAT_R32G8X24_TYPELESS
            | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS
            | DXGI_FORMAT_X32_TYPELESS_G8X24_UINT => Self::with_stencil(4),
            GUEST_D16_UNORM_S8_UINT | GUEST_R16_UNORM_X8_TYPELESS | GUEST_X16_TYPELESS_G8_UINT => {
                Self::with_stencil(2)
            }

            DXGI_FORMAT_R8_TYPELESS
            | DXGI_FORMAT_R8_UNORM
            | DXGI_FORMAT_R8_UINT
            | DXGI_FORMAT_R8_SNORM
            | DXGI_FORMAT_R8_SINT
            | DXGI_FORMAT_A8_UNORM => Self::texel(1),

            DXGI_FORMAT_R8G8_TYPELESS
            | DXGI_FORMAT_R8G8_UNORM
            | DXGI_FORMAT_R8G8_UINT
            | DXGI_FORMAT_R8G8_SNORM
            | DXGI_FORMAT_R8G8_SINT => Self::texel(2),
            DXGI_FORMAT_R16_TYPELESS
            | DXGI_FORMAT_R16_FLOAT
            | DXGI_FORMAT_D16_UNORM
            | DXGI_FORMAT_R16_UNORM
            | DXGI_FORMAT_R16_UINT
            | DXGI_FORMAT_R16_SNORM
            | DXGI_FORMAT_R16_SINT => Self::texel(2),
            DXGI_FORMAT_B5G6R5_UNORM | DXGI_FORMAT_B5G5R5A1_UNORM | DXGI_FORMAT_B4G4R4A4_UNORM => {
                Self::texel(2)
            }

            DXGI_FORMAT_R8G8B8A8_TYPELESS
            | DXGI_FORMAT_R8G8B8A8_UNORM
            | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
            | DXGI_FORMAT_R8G8B8A8_UINT
            | DXGI_FORMAT_R8G8B8A8_SNORM
            | DXGI_FORMAT_R8G8B8A8_SINT => Self::texel(4),
            DXGI_FORMAT_B8G8R8A8_UNORM
            | DXGI_FORMAT_B8G8R8A8_TYPELESS
            | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
            | DXGI_FORMAT_B8G8R8X8_UNORM
            | DXGI_FORMAT_B8G8R8X8_TYPELESS
            | DXGI_FORMAT_B8G8R8X8_UNORM_SRGB => Self::texel(4),
            DXGI_FORMAT_R16G16_TYPELESS
            | DXGI_FORMAT_R16G16_FLOAT
            | DXGI_FORMAT_R16G16_UNORM
            | DXGI_FORMAT_R16G16_UINT
            | DXGI_FORMAT_R16G16_SNORM
            | DXGI_FORMAT_R16G16_SINT => Self::texel(4),
            DXGI_FORMAT_R32_TYPELESS
            | DXGI_FORMAT_D32_FLOAT
            | DXGI_FORMAT_R32_FLOAT
            | DXGI_FORMAT_R32_UINT
            | DXGI_FORMAT_R32_SINT => Self::texel(4),
            DXGI_FORMAT_R10G10B10A2_TYPELESS
            | DXGI_FORMAT_R10G10B10A2_UNORM
            | DXGI_FORMAT_R10G10B10A2_UINT
            | DXGI_FORMAT_R10G10B10_XR_BIAS_A2_UNORM
            | DXGI_FORMAT_R11G11B10_FLOAT
            | DXGI_FORMAT_R9G9B9E5_SHAREDEXP
            | GUEST_R10G10B10_7E3_A2_FLOAT
            | GUEST_R10G10B10_6E4_A2_FLOAT => Self::texel(4),

            DXGI_FORMAT_R16G16B16A16_TYPELESS
            | DXGI_FORMAT_R16G16B16A16_FLOAT
            | DXGI_FORMAT_R16G16B16A16_UNORM
            | DXGI_FORMAT_R16G16B16A16_UINT
            | DXGI_FORMAT_R16G16B16A16_SNORM
            | DXGI_FORMAT_R16G16B16A16_SINT => Self::texel(8),
            DXGI_FORMAT_R32G32_TYPELESS
            | DXGI_FORMAT_R32G32_FLOAT
            | DXGI_FORMAT_R32G32_UINT
            | DXGI_FORMAT_R32G32_SINT => Self::texel(8),

            DXGI_FORMAT_R32G32B32A32_TYPELESS
            | DXGI_FORMAT_R32G32B32A32_FLOAT
            | DXGI_FORMAT_R32G32B32A32_UINT
            | DXGI_FORMAT_R32G32B32A32_SINT => Self::texel(16),

            _ => return Err(E_NOTIMPL),
        };
        Ok(representation)
    }

    fn texel(bytes: u32) -> Self {
        Self {
            bytes,
            block: 1,
            stencil: false,
        }
    }

    fn compressed(bytes: u32) -> Self {
        Self {
            bytes,
            block: 4,
            stencil: false,
        }
    }

    fn with_stencil(depth_bytes: u32) -> Self {
        Self {
            bytes: depth_bytes,
            block: 1,
            stencil: true,
        }
    }
}

pub(crate) struct TextureShape {
    pub dimension: u32,
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub mips: u32,
    pub format: Format,
    pub depth_stencil: bool,
}

impl TextureShape {
    pub fn from_desc(desc: &TextureDesc) -> Result<Self, i32> {
        let layers = u32::from(desc.depth_or_array);
        if !matches!(desc.dimension, TEXTURE_1D | TEXTURE_2D | TEXTURE_3D)
            || desc.width == 0
            || desc.width > 16384
            || desc.height == 0
            || desc.height > 16384
            || layers == 0
            || (desc.dimension == TEXTURE_1D && desc.height != 1)
            || (desc.dimension == TEXTURE_3D && layers > 16384)
            || (desc.alignment != 0 && !desc.alignment.is_power_of_two())
        {
            return Err(E_INVALIDARG);
        }
        let allowed_flags = if desc.dimension == TEXTURE_2D {
            SUPPORTED_RESOURCE_FLAGS | GUEST_TEXTURE_PLACEMENT_HINTS
        } else {
            SUPPORTED_RESOURCE_FLAGS
        };
        if desc.sample_count > 1 || desc.sample_quality != 0 || desc.flags & !allowed_flags != 0 {
            return Err(E_NOTIMPL);
        }
        let width = desc.width as u32;
        let extent = if desc.dimension == TEXTURE_3D {
            width.max(desc.height).max(layers)
        } else {
            width.max(desc.height)
        };
        let max_mips = u32::BITS - extent.leading_zeros();
        let mips = match desc.mip_count {
            0 => max_mips,
            value if u32::from(value) <= max_mips => u32::from(value),
            _ => return Err(E_INVALIDARG),
        };
        Ok(Self {
            dimension: desc.dimension,
            width,
            height: desc.height,
            layers,
            mips,
            format: Format::from_dxgi(desc.format)?,
            depth_stencil: desc.flags & DEPTH_STENCIL != 0,
        })
    }

    pub fn is_volume(&self) -> bool {
        self.dimension == TEXTURE_3D
    }
}

pub(crate) fn requested_mode(desc: &TextureDesc) -> Result<u32, i32> {
    match desc.layout {
        ROW_MAJOR | LINEAR_LAYOUT => Ok(0),
        0 if desc.dimension == TEXTURE_1D => Ok(0),
        0 if desc.flags & DEPTH_STENCIL != 0 => Ok(24),
        0 if desc.flags & RENDER_TARGET != 0 => Ok(27),
        0 => Ok(5),
        layout if layout & !0xff == LINEAR_LAYOUT => Ok(layout & 0xff),
        _ => Err(E_NOTIMPL),
    }
}
