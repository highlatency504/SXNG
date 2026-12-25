use std::ffi::{CStr, CString};

use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL},
        Graphics::{
            Direct3D12::*,
            Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC},
        },
    },
    core::PCSTR,
};

use super::diagnostic::{Failure, Phase};

pub const MAX_STREAM: usize = 1 << 20;
pub const MAX_ELEMENTS: usize = 32;
const MAX_SEMANTIC: usize = 255;
const ALIGNMENT: usize = 8;

const ROOT_SIGNATURE: u32 = 0;
const STREAM_OUTPUT: u32 = 7;
const BLEND: u32 = 8;
const SAMPLE_MASK: u32 = 9;
const RASTERIZER: u32 = 10;
const DEPTH_STENCIL: u32 = 11;
const INPUT_LAYOUT: u32 = 12;
const STRIP_CUT: u32 = 13;
const TOPOLOGY: u32 = 14;
const TARGET_FORMATS: u32 = 15;
const DEPTH_FORMAT: u32 = 16;
const SAMPLE_DESC: u32 = 17;
const NODE_MASK: u32 = 18;
const CACHED: u32 = 19;
const FLAGS: u32 = 20;
const DEPTH_STENCIL1: u32 = 21;
const VIEW_INSTANCING: u32 = 22;
const AMPLIFICATION: u32 = 24;
const MESH: u32 = 25;
const CONSOLE_AMPLIFICATION: u32 = 23;
const CONSOLE_MESH: u32 = 24;
const CONSOLE_FIRST_EXTENSION: u32 = 25;
pub const RECTANGLE_TOPOLOGY: D3D12_PRIMITIVE_TOPOLOGY_TYPE = D3D12_PRIMITIVE_TOPOLOGY_TYPE(19);

pub struct Element {
    name: CString,
    index: u32,
    format: DXGI_FORMAT,
    slot: u32,
    offset: u32,
    class: D3D12_INPUT_CLASSIFICATION,
    step: u32,
}

pub struct GraphicsState {
    pub blend: D3D12_BLEND_DESC,
    pub sample_mask: u32,
    pub rasterizer: D3D12_RASTERIZER_DESC,
    pub depth: D3D12_DEPTH_STENCIL_DESC1,
    pub elements: Vec<Element>,
    pub strip_cut: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE,
    pub topology: D3D12_PRIMITIVE_TOPOLOGY_TYPE,
    pub targets: D3D12_RT_FORMAT_ARRAY,
    pub depth_format: DXGI_FORMAT,
    pub samples: DXGI_SAMPLE_DESC,
}

impl Default for GraphicsState {
    fn default() -> Self {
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
        let keep = D3D12_DEPTH_STENCILOP_DESC {
            StencilFailOp: D3D12_STENCIL_OP_KEEP,
            StencilDepthFailOp: D3D12_STENCIL_OP_KEEP,
            StencilPassOp: D3D12_STENCIL_OP_KEEP,
            StencilFunc: D3D12_COMPARISON_FUNC_ALWAYS,
        };
        Self {
            blend: D3D12_BLEND_DESC {
                RenderTarget: [target; 8],
                ..Default::default()
            },
            sample_mask: u32::MAX,
            rasterizer: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_BACK,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            depth: D3D12_DEPTH_STENCIL_DESC1 {
                DepthEnable: true.into(),
                DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D12_COMPARISON_FUNC_LESS,
                StencilReadMask: 0xff,
                StencilWriteMask: 0xff,
                FrontFace: keep,
                BackFace: keep,
                ..Default::default()
            },
            elements: Vec::new(),
            strip_cut: D3D12_INDEX_BUFFER_STRIP_CUT_VALUE_DISABLED,
            topology: D3D12_PRIMITIVE_TOPOLOGY_TYPE_UNDEFINED,
            targets: D3D12_RT_FORMAT_ARRAY::default(),
            depth_format: DXGI_FORMAT_UNKNOWN,
            samples: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
        }
    }
}

fn layout(kind: u32) -> Option<(usize, usize)> {
    Some(match kind {
        ROOT_SIGNATURE => (8, 8),
        1..=6 | AMPLIFICATION | MESH | CACHED => (8, size_of::<D3D12_SHADER_BYTECODE>()),
        STREAM_OUTPUT => (8, size_of::<D3D12_STREAM_OUTPUT_DESC>()),
        BLEND => (4, size_of::<D3D12_BLEND_DESC>()),
        RASTERIZER => (4, size_of::<D3D12_RASTERIZER_DESC>()),
        DEPTH_STENCIL => (4, size_of::<D3D12_DEPTH_STENCIL_DESC>()),
        INPUT_LAYOUT => (8, size_of::<D3D12_INPUT_LAYOUT_DESC>()),
        TARGET_FORMATS => (4, size_of::<D3D12_RT_FORMAT_ARRAY>()),
        SAMPLE_DESC => (4, size_of::<DXGI_SAMPLE_DESC>()),
        DEPTH_STENCIL1 => (4, size_of::<D3D12_DEPTH_STENCIL_DESC1>()),
        VIEW_INSTANCING => (8, size_of::<D3D12_VIEW_INSTANCING_DESC>()),
        SAMPLE_MASK | STRIP_CUT | TOPOLOGY | DEPTH_FORMAT | NODE_MASK | FLAGS => (4, 4),
        _ => return None,
    })
}

unsafe fn read<T>(bytes: &[u8], at: usize) -> T {
    debug_assert!(at + size_of::<T>() <= bytes.len());
    unsafe { bytes.as_ptr().add(at).cast::<T>().read_unaligned() }
}

fn depth1(depth: D3D12_DEPTH_STENCIL_DESC) -> D3D12_DEPTH_STENCIL_DESC1 {
    D3D12_DEPTH_STENCIL_DESC1 {
        DepthEnable: depth.DepthEnable,
        DepthWriteMask: depth.DepthWriteMask,
        DepthFunc: depth.DepthFunc,
        StencilEnable: depth.StencilEnable,
        StencilReadMask: depth.StencilReadMask,
        StencilWriteMask: depth.StencilWriteMask,
        FrontFace: depth.FrontFace,
        BackFace: depth.BackFace,
        DepthBoundsTestEnable: false.into(),
    }
}

unsafe fn elements(layout: D3D12_INPUT_LAYOUT_DESC) -> Result<Vec<Element>, Failure> {
    let count = layout.NumElements as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    if count > MAX_ELEMENTS
        || layout.pInputElementDescs.is_null()
        || !layout.pInputElementDescs.is_aligned()
    {
        return Err(Failure::invalid(Phase::State));
    }
    let descs = unsafe { std::slice::from_raw_parts(layout.pInputElementDescs, count) };
    descs
        .iter()
        .map(|desc| {
            let name = desc.SemanticName;
            if name.is_null() {
                return Err(Failure::invalid(Phase::State));
            }
            let mut length = 0;
            while length <= MAX_SEMANTIC && unsafe { *name.0.add(length) } != 0 {
                length += 1;
            }
            if length == 0 || length > MAX_SEMANTIC || desc.InputSlot >= 32 {
                return Err(Failure::invalid(Phase::State));
            }
            let text = unsafe { CStr::from_ptr(name.0.cast()) };
            Ok(Element {
                name: text.to_owned(),
                index: desc.SemanticIndex,
                format: desc.Format,
                slot: desc.InputSlot,
                offset: desc.AlignedByteOffset,
                class: desc.InputSlotClass,
                step: desc.InstanceDataStepRate,
            })
        })
        .collect()
}

pub struct PipelineStream {
    pub state: GraphicsState,
    pub root: *const std::ffi::c_void,
    pub shaders: Vec<(u32, D3D12_SHADER_BYTECODE)>,
    pub graphics_only_state: bool,
}

impl PipelineStream {
    #[doc = include_str!("../../../../docs/PIPELINE-SAFETY.md")]
    pub unsafe fn decode(stream: &[u8], console: bool) -> Result<Self, Failure> {
        if stream.len() > MAX_STREAM {
            return Err(Failure::invalid(Phase::Stream));
        }
        let mut state = GraphicsState::default();
        let mut root = std::ptr::null();
        let mut shaders = Vec::new();
        let mut graphics_only_state = false;
        let mut seen = 0u64;
        let mut at = 0;
        while at < stream.len() {
            let fail = |failure: Failure, kind: u32| failure.at_subobject(kind, at);
            if stream.len() - at < 4 {
                return Err(fail(Failure::invalid(Phase::Stream), u32::MAX));
            }
            let raw = unsafe { read::<u32>(stream, at) };
            let kind = match (console, raw) {
                (true, CONSOLE_AMPLIFICATION) => AMPLIFICATION,
                (true, CONSOLE_MESH) => MESH,
                (true, CONSOLE_FIRST_EXTENSION..) => {
                    return Err(fail(Failure::new(Phase::Stream, E_NOTIMPL), raw));
                }
                _ => raw,
            };
            let Some((data, size)) = layout(kind) else {
                let code = if (26..=28).contains(&kind) {
                    E_NOTIMPL
                } else {
                    E_INVALIDARG
                };
                return Err(fail(Failure::new(Phase::Stream, code), raw));
            };
            let end = at + data + size;
            if end > stream.len() {
                return Err(fail(Failure::invalid(Phase::Stream), raw));
            }
            let group = if kind == DEPTH_STENCIL1 {
                DEPTH_STENCIL
            } else {
                kind
            };
            if seen & (1 << group) != 0 {
                return Err(fail(Failure::invalid(Phase::Stream), raw));
            }
            seen |= 1 << group;
            let data = at + data;
            let unsupported = Failure::new(Phase::Stream, E_NOTIMPL);
            graphics_only_state |= !matches!(kind, ROOT_SIGNATURE | 6 | CACHED | NODE_MASK | FLAGS);
            match kind {
                ROOT_SIGNATURE => root = unsafe { read(stream, data) },
                1..=6 | AMPLIFICATION | MESH => shaders.push((kind, unsafe { read(stream, data) })),
                BLEND => state.blend = unsafe { read(stream, data) },
                SAMPLE_MASK => state.sample_mask = unsafe { read(stream, data) },
                RASTERIZER => state.rasterizer = unsafe { read(stream, data) },
                DEPTH_STENCIL => state.depth = depth1(unsafe { read(stream, data) }),
                DEPTH_STENCIL1 => state.depth = unsafe { read(stream, data) },
                INPUT_LAYOUT => {
                    state.elements = unsafe { elements(read(stream, data)) }
                        .map_err(|failure| fail(failure, kind))?;
                }
                STRIP_CUT => {
                    state.strip_cut =
                        D3D12_INDEX_BUFFER_STRIP_CUT_VALUE(unsafe { read(stream, data) })
                }
                TOPOLOGY => {
                    state.topology = D3D12_PRIMITIVE_TOPOLOGY_TYPE(unsafe { read(stream, data) })
                }
                TARGET_FORMATS => state.targets = unsafe { read(stream, data) },
                DEPTH_FORMAT => state.depth_format = DXGI_FORMAT(unsafe { read(stream, data) }),
                SAMPLE_DESC => state.samples = unsafe { read(stream, data) },
                NODE_MASK => {
                    if unsafe { read::<u32>(stream, data) } > 1 {
                        return Err(fail(unsupported, kind));
                    }
                }
                FLAGS => {
                    if unsafe { read::<u32>(stream, data) } != 0 {
                        return Err(fail(unsupported, kind));
                    }
                }
                STREAM_OUTPUT => {
                    let output: D3D12_STREAM_OUTPUT_DESC = unsafe { read(stream, data) };
                    if output.NumEntries != 0 || output.NumStrides != 0 {
                        return Err(fail(unsupported, kind));
                    }
                }
                VIEW_INSTANCING => {
                    let views: D3D12_VIEW_INSTANCING_DESC = unsafe { read(stream, data) };
                    if views.ViewInstanceCount != 0 {
                        return Err(fail(unsupported, kind));
                    }
                }
                _ => {}
            }
            at = end.next_multiple_of(ALIGNMENT).min(stream.len());
        }
        state.validate(console)?;
        Ok(Self {
            state,
            root,
            shaders,
            graphics_only_state,
        })
    }
}

impl GraphicsState {
    pub(super) unsafe fn parse(stream: &[u8], console: bool) -> Result<Self, Failure> {
        unsafe { PipelineStream::decode(stream, console) }.map(|request| request.state)
    }

    #[doc = include_str!("../../../../docs/PIPELINE-SAFETY.md")]
    pub unsafe fn from_legacy(desc: &D3D12_GRAPHICS_PIPELINE_STATE_DESC) -> Result<Self, Failure> {
        if desc.StreamOutput.NumEntries != 0
            || desc.StreamOutput.NumStrides != 0
            || desc.NodeMask > 1
            || desc.Flags.0 != 0
        {
            return Err(Failure::new(Phase::State, E_NOTIMPL));
        }
        let mut formats = desc.RTVFormats;
        if desc.NumRenderTargets > formats.len() as u32 {
            return Err(Failure::invalid(Phase::State).at_subobject(TARGET_FORMATS, usize::MAX));
        }
        formats[desc.NumRenderTargets as usize..].fill(DXGI_FORMAT_UNKNOWN);
        let state = Self {
            blend: desc.BlendState,
            sample_mask: desc.SampleMask,
            rasterizer: desc.RasterizerState,
            depth: depth1(desc.DepthStencilState),
            elements: unsafe { elements(desc.InputLayout) }?,
            strip_cut: desc.IBStripCutValue,
            topology: desc.PrimitiveTopologyType,
            targets: D3D12_RT_FORMAT_ARRAY {
                RTFormats: formats,
                NumRenderTargets: desc.NumRenderTargets,
            },
            depth_format: desc.DSVFormat,
            samples: desc.SampleDesc,
        };
        state.validate(true)?;
        Ok(state)
    }

    fn validate(&self, console: bool) -> Result<(), Failure> {
        let invalid = |kind: u32| Failure::invalid(Phase::State).at_subobject(kind, usize::MAX);
        let count = self.targets.NumRenderTargets as usize;
        if count > 8
            || self.targets.RTFormats[count.min(8)..]
                .iter()
                .any(|format| *format != DXGI_FORMAT_UNKNOWN)
        {
            return Err(invalid(TARGET_FORMATS));
        }
        if !self.samples.Count.is_power_of_two() || self.samples.Count > 32 {
            return Err(invalid(SAMPLE_DESC));
        }
        if !(0..=2).contains(&self.strip_cut.0) {
            return Err(invalid(STRIP_CUT));
        }
        if !(0..=4).contains(&self.topology.0) && !(console && self.topology == RECTANGLE_TOPOLOGY)
        {
            return Err(invalid(TOPOLOGY));
        }
        Ok(())
    }

    pub fn host_elements(&self) -> Vec<D3D12_INPUT_ELEMENT_DESC> {
        self.elements
            .iter()
            .map(|element| D3D12_INPUT_ELEMENT_DESC {
                SemanticName: PCSTR(element.name.as_ptr().cast()),
                SemanticIndex: element.index,
                Format: element.format,
                InputSlot: element.slot,
                AlignedByteOffset: element.offset,
                InputSlotClass: element.class,
                InstanceDataStepRate: element.step,
            })
            .collect()
    }

    pub fn canonical(&self, out: &mut Vec<u8>) {
        let mut put = |value: u32| out.extend_from_slice(&value.to_le_bytes());
        put(u32::from(self.blend.AlphaToCoverageEnable.as_bool()));
        put(u32::from(self.blend.IndependentBlendEnable.as_bool()));
        for target in &self.blend.RenderTarget {
            put(u32::from(target.BlendEnable.as_bool()));
            put(u32::from(target.LogicOpEnable.as_bool()));
            for value in [
                target.SrcBlend.0,
                target.DestBlend.0,
                target.BlendOp.0,
                target.SrcBlendAlpha.0,
                target.DestBlendAlpha.0,
                target.BlendOpAlpha.0,
                target.LogicOp.0,
            ] {
                put(value as u32);
            }
            put(u32::from(target.RenderTargetWriteMask));
        }
        put(self.sample_mask);
        let raster = &self.rasterizer;
        for value in [
            raster.FillMode.0 as u32,
            raster.CullMode.0 as u32,
            u32::from(raster.FrontCounterClockwise.as_bool()),
            raster.DepthBias as u32,
            raster.DepthBiasClamp.to_bits(),
            raster.SlopeScaledDepthBias.to_bits(),
            u32::from(raster.DepthClipEnable.as_bool()),
            u32::from(raster.MultisampleEnable.as_bool()),
            u32::from(raster.AntialiasedLineEnable.as_bool()),
            raster.ForcedSampleCount,
            raster.ConservativeRaster.0 as u32,
        ] {
            put(value);
        }
        let depth = &self.depth;
        for value in [
            u32::from(depth.DepthEnable.as_bool()),
            depth.DepthWriteMask.0 as u32,
            depth.DepthFunc.0 as u32,
            u32::from(depth.StencilEnable.as_bool()),
            u32::from(depth.StencilReadMask),
            u32::from(depth.StencilWriteMask),
        ] {
            put(value);
        }
        for face in [&depth.FrontFace, &depth.BackFace] {
            for value in [
                face.StencilFailOp.0,
                face.StencilDepthFailOp.0,
                face.StencilPassOp.0,
                face.StencilFunc.0,
            ] {
                put(value as u32);
            }
        }
        put(u32::from(depth.DepthBoundsTestEnable.as_bool()));
        put(self.elements.len() as u32);
        for element in &self.elements {
            let name = element.name.as_bytes();
            put(name.len() as u32);
            for chunk in name.chunks(4) {
                let mut word = [0u8; 4];
                word[..chunk.len()].copy_from_slice(chunk);
                put(u32::from_le_bytes(word));
            }
            for value in [
                element.index,
                element.format.0 as u32,
                element.slot,
                element.offset,
                element.class.0 as u32,
                element.step,
            ] {
                put(value);
            }
        }
        put(self.strip_cut.0 as u32);
        put(self.topology.0 as u32);
        put(self.targets.NumRenderTargets);
        for format in self.targets.RTFormats {
            put(format.0 as u32);
        }
        put(self.depth_format.0 as u32);
        put(self.samples.Count);
        put(self.samples.Quality);
    }
}
