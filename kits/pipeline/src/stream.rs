use windows::Win32::Graphics::{
    Direct3D12::*,
    Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC},
};

pub const BLEND: u32 = 8;
pub const SAMPLE_MASK: u32 = 9;
pub const RASTERIZER: u32 = 10;
pub const DEPTH_STENCIL: u32 = 11;
pub const INPUT_LAYOUT: u32 = 12;
pub const TOPOLOGY: u32 = 14;
pub const TARGETS: u32 = 15;
pub const DEPTH_FORMAT: u32 = 16;
pub const SAMPLE_DESC: u32 = 17;
pub const DEPTH_STENCIL1: u32 = 21;
pub const STREAM_OUTPUT: u32 = 7;

#[derive(Default)]
pub struct Stream {
    pub words: Vec<u64>,
    length: usize,
}

impl Stream {
    pub fn push<T: Copy>(&mut self, kind: u32, value: &T) -> usize {
        let data = if align_of::<T>() >= 8 { 8 } else { 4 };
        let start = self.length;
        let end = (start + data + size_of::<T>()).next_multiple_of(8);
        self.words.resize(end / 8, 0);
        let base = self.words.as_mut_ptr().cast::<u8>();
        unsafe {
            base.add(start).cast::<u32>().write_unaligned(kind);
            base.add(start + data).cast::<T>().write_unaligned(*value);
        }
        self.length = end;
        start
    }

    pub fn with<T: Copy>(mut self, kind: u32, value: T) -> Self {
        self.push(kind, &value);
        self
    }
}

pub fn targets(format: DXGI_FORMAT) -> D3D12_RT_FORMAT_ARRAY {
    let mut formats = D3D12_RT_FORMAT_ARRAY {
        NumRenderTargets: 1,
        ..Default::default()
    };
    formats.RTFormats[0] = format;
    formats
}

pub fn no_depth() -> D3D12_DEPTH_STENCIL_DESC1 {
    D3D12_DEPTH_STENCIL_DESC1::default()
}

pub fn default_blend() -> D3D12_BLEND_DESC {
    let target = D3D12_RENDER_TARGET_BLEND_DESC {
        SrcBlend: D3D12_BLEND_ONE,
        DestBlend: D3D12_BLEND_ZERO,
        BlendOp: D3D12_BLEND_OP_ADD,
        SrcBlendAlpha: D3D12_BLEND_ONE,
        DestBlendAlpha: D3D12_BLEND_ZERO,
        BlendOpAlpha: D3D12_BLEND_OP_ADD,
        LogicOp: D3D12_LOGIC_OP_NOOP,
        RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
        ..Default::default()
    };
    D3D12_BLEND_DESC {
        RenderTarget: [target; 8],
        ..Default::default()
    }
}

pub fn additive_blend() -> D3D12_BLEND_DESC {
    let mut blend = default_blend();
    let target = &mut blend.RenderTarget[0];
    target.BlendEnable = true.into();
    target.DestBlend = D3D12_BLEND_ONE;
    target.DestBlendAlpha = D3D12_BLEND_ONE;
    blend
}

pub fn default_rasterizer() -> D3D12_RASTERIZER_DESC {
    D3D12_RASTERIZER_DESC {
        FillMode: D3D12_FILL_MODE_SOLID,
        CullMode: D3D12_CULL_MODE_BACK,
        DepthClipEnable: true.into(),
        ..Default::default()
    }
}

pub fn default_depth() -> D3D12_DEPTH_STENCIL_DESC {
    let keep = D3D12_DEPTH_STENCILOP_DESC {
        StencilFailOp: D3D12_STENCIL_OP_KEEP,
        StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
        StencilPassOp: D3D12_STENCIL_OP_KEEP,
        StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
    };
    D3D12_DEPTH_STENCIL_DESC {
        DepthEnable: true.into(),
        DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
        DepthFunc: D3D12_COMPARISON_FUNC_LESS,
        StencilReadMask: 0xff,
        StencilWriteMask: 0xff,
        FrontFace: keep,
        BackFace: keep,
        ..Default::default()
    }
}

pub fn draw_state(layout: &D3D12_INPUT_LAYOUT_DESC, blend: D3D12_BLEND_DESC) -> Stream {
    Stream::default()
        .with(BLEND, blend)
        .with(DEPTH_STENCIL1, no_depth())
        .with(INPUT_LAYOUT, *layout)
        .with(TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
        .with(TARGETS, targets(DXGI_FORMAT_R8G8B8A8_UNORM))
}

pub fn explicit_defaults(layout: &D3D12_INPUT_LAYOUT_DESC) -> Stream {
    Stream::default()
        .with(
            SAMPLE_DESC,
            DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
        )
        .with(TARGETS, targets(DXGI_FORMAT_R8G8B8A8_UNORM))
        .with(TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
        .with(INPUT_LAYOUT, *layout)
        .with(DEPTH_STENCIL, default_depth())
        .with(RASTERIZER, default_rasterizer())
        .with(SAMPLE_MASK, u32::MAX)
        .with(BLEND, default_blend())
        .with(DEPTH_FORMAT, 0u32)
}

pub fn implicit_defaults(layout: &D3D12_INPUT_LAYOUT_DESC) -> Stream {
    Stream::default()
        .with(INPUT_LAYOUT, *layout)
        .with(TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
        .with(TARGETS, targets(DXGI_FORMAT_R8G8B8A8_UNORM))
}
