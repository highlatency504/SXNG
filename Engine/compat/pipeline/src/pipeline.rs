use std::{collections::HashSet, path::PathBuf, ptr};

use windows::{
    Win32::{
        Foundation::{E_BOUNDS, E_INVALIDARG, E_NOINTERFACE},
        Graphics::Direct3D12::*,
    },
    core::{HRESULT, Interface},
};

use super::{
    cache::{Cache, Lookup, Outcome},
    diagnostic::{Failure, Phase},
    identity::{AdapterIdentity, Content, Digest},
    stream::{GraphicsState, RECTANGLE_TOPOLOGY},
};

pub const GRAPHICS: u32 = 1;
pub const COMPUTE: u32 = 2;

pub const BIND_TABLE: u32 = 1;
pub const BIND_CONSTANTS: u32 = 2;
pub const BIND_VIEW: u32 = 3;

const VS: u32 = 1;
const DS: u32 = 3;
const HS: u32 = 4;
const GS: u32 = 5;
const CS: u32 = 6;
const AS: u32 = 24;
const MS: u32 = 25;
const STATE_TAG: u32 = 100;
const ROOT_TAG: u32 = 0;
const INPUT_LAYOUT: u32 = 12;
const TOPOLOGY: u32 = 14;
const ADAPTER_NOT_FOUND: HRESULT = HRESULT(0x887E_0001_u32 as i32);
const DRIVER_VERSION_MISMATCH: HRESULT = HRESULT(0x887E_0002_u32 as i32);
const CBV_ALIGNMENT: u64 = 256;
const VIEW_ALIGNMENT: u64 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Binding {
    pub parameter: u32,
    pub kind: u32,
    pub first: u32,
    pub reserved: u32,
    pub address: u64,
}

const _: () = assert!(size_of::<Binding>() == 24);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CreateResult {
    pub identity: Digest,
    pub content: Digest,
    pub cache: u32,
    pub kind: u32,
}

const _: () = assert!(size_of::<CreateResult>() == 72);

enum Parameter {
    Table {
        sampler: bool,
        ranges: Vec<(u64, Option<u64>)>,
    },
    Constants(u32),
    View(D3D12_ROOT_PARAMETER_TYPE),
}

pub struct Stage<'a> {
    pub kind: u32,
    pub code: &'a [u8],
}

pub struct Pipeline {
    pub state: ID3D12PipelineState,
    pub root: ID3D12RootSignature,
    parameters: Vec<Parameter>,
    pub result: CreateResult,
}

pub struct Factory {
    device: ID3D12Device2,
    pub adapter: AdapterIdentity,
    cache: Option<Cache>,
}

struct Writer {
    words: Vec<u64>,
    length: usize,
}

impl Writer {
    fn new() -> Self {
        Self {
            words: Vec::new(),
            length: 0,
        }
    }

    fn push<T: Copy>(&mut self, kind: u32, value: &T) {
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
    }

    fn desc(&mut self) -> D3D12_PIPELINE_STATE_STREAM_DESC {
        D3D12_PIPELINE_STATE_STREAM_DESC {
            SizeInBytes: self.length,
            pPipelineStateSubobjectStream: self.words.as_mut_ptr().cast(),
        }
    }
}

fn bytecode(code: &[u8]) -> D3D12_SHADER_BYTECODE {
    D3D12_SHADER_BYTECODE {
        pShaderBytecode: code.as_ptr().cast(),
        BytecodeLength: code.len(),
    }
}

fn container(stage: &Stage) -> Result<(), Failure> {
    if stage.code.len() < 32 || &stage.code[..4] != b"DXBC" {
        return Err(Failure::invalid(Phase::Shader).at_subobject(stage.kind, usize::MAX));
    }
    Ok(())
}

fn parameters(blob: &[u8]) -> Result<Vec<Parameter>, Failure> {
    let failure = |code: HRESULT| Failure::new(Phase::RootSignature, code);
    let mut raw = ptr::null_mut();
    unsafe {
        D3D12CreateVersionedRootSignatureDeserializer(
            blob.as_ptr().cast(),
            blob.len(),
            &ID3D12VersionedRootSignatureDeserializer::IID,
            &mut raw,
        )
    }
    .map_err(|error| failure(error.code()))?;
    let deserializer = unsafe { ID3D12VersionedRootSignatureDeserializer::from_raw(raw) };
    let desc =
        unsafe { deserializer.GetRootSignatureDescAtVersion(D3D_ROOT_SIGNATURE_VERSION_1_1) }
            .map_err(|error| failure(error.code()))?;
    let desc = unsafe { (*desc).Anonymous.Desc_1_1 };
    if desc.NumParameters == 0 {
        return Ok(Vec::new());
    }
    let list = unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) };
    list.iter()
        .enumerate()
        .map(|(index, parameter)| {
            Ok(match parameter.ParameterType {
                D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => {
                    let table = unsafe { parameter.Anonymous.DescriptorTable };
                    let ranges = if table.NumDescriptorRanges == 0 {
                        &[][..]
                    } else {
                        unsafe {
                            std::slice::from_raw_parts(
                                table.pDescriptorRanges,
                                table.NumDescriptorRanges as usize,
                            )
                        }
                    };
                    let sampler = ranges.first().is_some_and(|range| {
                        range.RangeType == D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER
                    });
                    let mut next = Some(0u64);
                    let mut extents = Vec::with_capacity(ranges.len());
                    for (position, range) in ranges.iter().enumerate() {
                        let start = if range.OffsetInDescriptorsFromTableStart
                            == D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND
                        {
                            next.ok_or_else(|| {
                                Failure::invalid(Phase::RootSignature)
                                    .at_parameter(index, Some(position))
                            })?
                        } else {
                            u64::from(range.OffsetInDescriptorsFromTableStart)
                        };
                        let count = (range.NumDescriptors != u32::MAX)
                            .then_some(u64::from(range.NumDescriptors));
                        next = count.map(|count| start + count);
                        extents.push((start, count));
                    }
                    Parameter::Table {
                        sampler,
                        ranges: extents,
                    }
                }
                D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => {
                    Parameter::Constants(unsafe { parameter.Anonymous.Constants.Num32BitValues })
                }
                kind => Parameter::View(kind),
            })
        })
        .collect()
}

impl Factory {
    pub fn new(device: &ID3D12Device, cache: Option<PathBuf>) -> Result<Self, Failure> {
        let device: ID3D12Device2 = device
            .cast()
            .map_err(|_| Failure::new(Phase::Config, E_NOINTERFACE))?;
        let adapter =
            AdapterIdentity::query(&device).map_err(|code| Failure::new(Phase::Device, code))?;
        let cache = cache.map(Cache::open).transpose().map_err(|error| {
            let code = error
                .raw_os_error()
                .map_or(E_INVALIDARG, |code| HRESULT::from_win32(code as u32));
            Failure::new(Phase::Cache, code)
        })?;
        Ok(Self {
            device,
            adapter,
            cache,
        })
    }

    fn check_device(&self) -> Result<(), Failure> {
        unsafe { self.device.GetDeviceRemovedReason() }
            .map_err(|error| Failure::new(Phase::Device, error.code()))
    }

    pub fn identify(
        &self,
        root: &[u8],
        stages: &[Stage],
        state: Option<&GraphicsState>,
    ) -> Result<(Digest, Digest), Failure> {
        let kind = if state.is_some() { GRAPHICS } else { COMPUTE };
        let mut content = Content::new(kind);
        content.part(ROOT_TAG, root);
        for stage in stages {
            content.part(stage.kind, stage.code);
        }
        if let Some(state) = state {
            let mut canonical = Vec::new();
            state.canonical(&mut canonical);
            content.part(STATE_TAG, &canonical);
        }
        let digest = content
            .digest()
            .map_err(|code| Failure::new(Phase::Config, code))?;
        let identity = self
            .adapter
            .identity(&digest)
            .map_err(|code| Failure::new(Phase::Config, code))?;
        Ok((identity, digest))
    }

    pub fn graphics_stages<'a>(stages: &'a [Stage<'a>]) -> Result<(), Failure> {
        let has = |kind: u32| stages.iter().any(|stage| stage.kind == kind);
        let shader = |kind: u32| Failure::invalid(Phase::Shader).at_subobject(kind, usize::MAX);
        for stage in stages {
            container(stage)?;
        }
        if has(VS) == has(MS) {
            return Err(shader(if has(VS) { MS } else { VS }));
        }
        if has(HS) != has(DS) {
            return Err(shader(if has(HS) { DS } else { HS }));
        }
        if has(MS) && (has(HS) || has(GS)) {
            return Err(shader(if has(HS) { HS } else { GS }));
        }
        if has(AS) && !has(MS) {
            return Err(shader(AS));
        }
        if has(CS) {
            return Err(shader(CS));
        }
        Ok(())
    }

    pub fn create_graphics(
        &self,
        root: &[u8],
        stages: &[Stage],
        state: &GraphicsState,
    ) -> Result<Pipeline, Failure> {
        self.graphics(root, stages, state, None)
    }

    pub fn create_graphics_with_root(
        &self,
        root: &[u8],
        signature: &ID3D12RootSignature,
        stages: &[Stage],
        state: &GraphicsState,
    ) -> Result<Pipeline, Failure> {
        self.graphics(root, stages, state, Some(signature))
    }

    fn graphics(
        &self,
        root: &[u8],
        stages: &[Stage],
        state: &GraphicsState,
        signature: Option<&ID3D12RootSignature>,
    ) -> Result<Pipeline, Failure> {
        Self::graphics_stages(stages)?;
        let mesh = stages.iter().any(|stage| stage.kind == MS);
        let topology = if state.topology == RECTANGLE_TOPOLOGY {
            if !stages.iter().any(|stage| stage.kind == GS) {
                return Err(Failure::invalid(Phase::State).at_subobject(TOPOLOGY, usize::MAX));
            }
            D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE
        } else {
            state.topology
        };
        if !mesh && state.topology == D3D12_PRIMITIVE_TOPOLOGY_TYPE_UNDEFINED {
            return Err(Failure::invalid(Phase::State).at_subobject(TOPOLOGY, usize::MAX));
        }
        if mesh && !state.elements.is_empty() {
            return Err(Failure::invalid(Phase::State).at_subobject(INPUT_LAYOUT, usize::MAX));
        }
        let elements = state.host_elements();
        self.create(root, signature, stages, Some(state), |writer| {
            writer.push(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_BLEND.0 as u32,
                &state.blend,
            );
            writer.push(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_MASK.0 as u32,
                &state.sample_mask,
            );
            writer.push(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RASTERIZER.0 as u32,
                &state.rasterizer,
            );
            writer.push(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL1.0 as u32,
                &state.depth,
            );
            if !mesh {
                let layout = D3D12_INPUT_LAYOUT_DESC {
                    pInputElementDescs: if elements.is_empty() {
                        ptr::null()
                    } else {
                        elements.as_ptr()
                    },
                    NumElements: elements.len() as u32,
                };
                writer.push(
                    D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_INPUT_LAYOUT.0 as u32,
                    &layout,
                );
                writer.push(
                    D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_IB_STRIP_CUT_VALUE.0 as u32,
                    &state.strip_cut,
                );
            }
            writer.push(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_PRIMITIVE_TOPOLOGY.0 as u32,
                &topology,
            );
            writer.push(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_RENDER_TARGET_FORMATS.0 as u32,
                &state.targets,
            );
            writer.push(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_DEPTH_STENCIL_FORMAT.0 as u32,
                &state.depth_format,
            );
            writer.push(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_SAMPLE_DESC.0 as u32,
                &state.samples,
            );
        })
    }

    pub fn create_compute(&self, root: &[u8], compute: &Stage) -> Result<Pipeline, Failure> {
        container(compute)?;
        self.create(root, None, std::slice::from_ref(compute), None, |_| {})
    }

    fn create(
        &self,
        root: &[u8],
        signature: Option<&ID3D12RootSignature>,
        stages: &[Stage],
        state: Option<&GraphicsState>,
        describe: impl Fn(&mut Writer),
    ) -> Result<Pipeline, Failure> {
        self.check_device()?;
        let parameters = parameters(root)?;
        let signature = match signature {
            Some(signature) => signature.clone(),
            None => unsafe { self.device.CreateRootSignature(0, root) }
                .map_err(|error| Failure::new(Phase::RootSignature, error.code()))?,
        };
        let (identity, content) = self.identify(root, stages, state)?;

        let (cached, mut outcome) = match &self.cache {
            None => (None, Outcome::Disabled),
            Some(cache) => match cache.load(&identity) {
                Lookup::Found(blob) => (Some(blob), Outcome::Hit),
                Lookup::Missing => (None, Outcome::Stored),
                Lookup::Damaged => (None, Outcome::Damaged),
            },
        };
        let build = |cached: Option<&[u8]>| {
            let mut writer = Writer::new();
            writer.push(
                D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_ROOT_SIGNATURE.0 as u32,
                &signature.as_raw(),
            );
            for stage in stages {
                writer.push(stage.kind, &bytecode(stage.code));
            }
            describe(&mut writer);
            if let Some(blob) = cached {
                let cached = D3D12_CACHED_PIPELINE_STATE {
                    pCachedBlob: blob.as_ptr().cast(),
                    CachedBlobSizeInBytes: blob.len(),
                };
                writer.push(
                    D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_CACHED_PSO.0 as u32,
                    &cached,
                );
            }
            let desc = writer.desc();
            unsafe {
                self.device
                    .CreatePipelineState::<ID3D12PipelineState>(&desc)
            }
        };
        let created = match build(cached.as_deref()) {
            Err(error)
                if cached.is_some()
                    && [ADAPTER_NOT_FOUND, DRIVER_VERSION_MISMATCH, E_INVALIDARG]
                        .contains(&error.code()) =>
            {
                outcome = Outcome::Rejected;
                build(None)
            }
            other => other,
        };
        let state_object = created.map_err(|error| {
            let removed = unsafe { self.device.GetDeviceRemovedReason() };
            let phase = if removed.is_err() {
                Phase::Device
            } else {
                Phase::Create
            };
            Failure::new(phase, error.code())
        })?;
        if let Some(cache) = &self.cache
            && outcome != Outcome::Hit
        {
            let stored = unsafe { state_object.GetCachedBlob() }.is_ok_and(|blob| {
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        blob.GetBufferPointer().cast::<u8>(),
                        blob.GetBufferSize(),
                    )
                };
                cache.store(&identity, bytes)
            });
            if !stored {
                outcome = Outcome::WriteFailed;
            }
        }
        Ok(Pipeline {
            state: state_object,
            root: signature,
            parameters,
            result: CreateResult {
                identity,
                content,
                cache: outcome as u32,
                kind: if state.is_some() { GRAPHICS } else { COMPUTE },
            },
        })
    }
}

impl Pipeline {
    pub fn check(
        &self,
        bindings: &[Binding],
        resources: u32,
        samplers: u32,
    ) -> Result<(), Failure> {
        let mut bound = HashSet::with_capacity(bindings.len());
        for binding in bindings {
            let index = binding.parameter as usize;
            let invalid =
                |range: Option<usize>| Failure::invalid(Phase::Binding).at_parameter(index, range);
            let Some(parameter) = self.parameters.get(index) else {
                return Err(invalid(None));
            };
            if binding.reserved != 0 || !bound.insert(index) {
                return Err(invalid(None));
            }
            match (parameter, binding.kind) {
                (Parameter::Table { sampler, ranges }, BIND_TABLE) => {
                    let heap = u64::from(if *sampler { samplers } else { resources });
                    for (position, (offset, count)) in ranges.iter().enumerate() {
                        let start = u64::from(binding.first) + offset;
                        let end = start + count.unwrap_or(1);
                        if end > heap {
                            return Err(Failure::new(Phase::Binding, E_BOUNDS)
                                .at_parameter(index, Some(position)));
                        }
                    }
                }
                (Parameter::Constants(count), BIND_CONSTANTS) if binding.first == *count => {}
                (Parameter::View(kind), BIND_VIEW) => {
                    let alignment = if *kind == D3D12_ROOT_PARAMETER_TYPE_CBV {
                        CBV_ALIGNMENT
                    } else {
                        VIEW_ALIGNMENT
                    };
                    if binding.address == 0 || binding.address % alignment != 0 {
                        return Err(invalid(None));
                    }
                }
                _ => return Err(invalid(None)),
            }
        }
        if let Some(missing) = (0..self.parameters.len()).find(|index| !bound.contains(index)) {
            return Err(Failure::invalid(Phase::Binding).at_parameter(missing, None));
        }
        Ok(())
    }
}
