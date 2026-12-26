use super::{
    descriptor::BoundHeap,
    device::{Device, DeviceRef},
    guest_program,
    object::{
        DEVICE_CHILD, Header, IUNKNOWN, OBJECT, Vtable, pageable_interface, same_interface,
        unsupported_slots,
    },
    resource::Backing,
    samplers::{self, SamplerRecord},
    upload::AddressRead,
    views::Table,
    writeback::{BufferRead, ShadowUse},
};
use guest_shader::Source;
use shader_translator::environment::RootKind;
use std::{ffi::c_void, mem::ManuallyDrop, ptr, sync::Arc};
use windows::{Win32::Graphics::Direct3D12::*, core::Interface};
use windows_sys::{
    Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, S_OK},
    core::GUID,
};

const ROOT: GUID = GUID::from_u128(0xc54a6b66_72df_4ee8_8be5_a946a1429214);
const PIPELINE: GUID = GUID::from_u128(0x765a30f3_f624_4c6f_a828_ace948622445);
const COMPUTE: usize = 7;
pub(super) type Output = *mut *mut c_void;
const MAX_VIEWS: usize = 1_000_000;
const MAX_SAMPLERS: usize = D3D12_MAX_SHADER_VISIBLE_SAMPLER_HEAP_SIZE as usize;

pub(super) struct Layout {
    pub(super) host: ID3D12RootSignature,
    pub(super) serialized: Box<[u8]>,
    flags: D3D12_ROOT_SIGNATURE_FLAGS,
    ranges: Vec<D3D12_DESCRIPTOR_RANGE_TYPE>,
    parameters: Vec<Parameter>,
}

impl Layout {
    pub(super) fn declares_direct_heaps(&self) -> bool {
        let direct = D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED
            | D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED;
        self.flags.0 & direct.0 != 0
    }
}

#[derive(Clone, Copy)]
enum Parameter {
    Table(Span),
    Constants(u32),
    View(RootKind),
}

#[derive(Clone, Copy)]
struct Span {
    samplers: bool,
    start: usize,
    len: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PipelineKind {
    Compute,
    Graphics,
    Rectangles,
    Mesh,
}

pub(super) struct Program {
    host: ID3D12PipelineState,
    layout: Arc<Layout>,
    guest: Option<guest_program::Plan>,
    pub(super) kind: PipelineKind,
    pub(super) quad_coverage: Option<super::graphics::QuadCoverage>,
}

enum State {
    Root(Arc<Layout>),
    Pipeline(Arc<Program>),
}

#[repr(C, align(16))]
struct Child {
    header: Header<16>,
    pipeline_packet: [u32; 8],
    parent: DeviceRef,
    state: State,
}

const _: () = {
    assert!(std::mem::align_of::<Child>() == 16);
    assert!(std::mem::offset_of!(Child, pipeline_packet) == 0x10);
    assert!(std::mem::offset_of!(Child, parent) == 0x30);
};

static VTABLE: Vtable<16> = {
    let mut slots = unsupported_slots![COMPUTE;0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[7] = get_device as *const ();
    Vtable(slots)
};

pub(super) unsafe fn validate(iid: *const GUID, out: Output, root: bool) -> Result<(), i32> {
    if out.is_null() || !out.is_aligned() {
        return Err(E_POINTER);
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() {
        return Err(E_INVALIDARG);
    }
    let iid = unsafe { &*iid };
    let supported = if root {
        [ROOT, DEVICE_CHILD, OBJECT, IUNKNOWN]
            .iter()
            .any(|key| same_interface(iid, key))
    } else {
        pageable_interface(iid, PIPELINE)
    };
    supported.then_some(()).ok_or(E_NOINTERFACE)
}

unsafe extern "system" fn query(this: *mut Child, iid: *const GUID, out: Output) -> i32 {
    if let Err(hr) = unsafe { validate(iid, out, matches!((*this).state, State::Root(_))) } {
        return hr;
    }
    unsafe {
        retain(this);
        out.write(this.cast())
    }
    S_OK
}

unsafe extern "system" fn retain(this: *const Child) -> u32 {
    unsafe { (*this).header.retain() }
}
unsafe extern "system" fn release(this: *mut Child) -> u32 {
    let count = unsafe { (*this).header.release() };
    if count == 0 {
        drop(unsafe { Box::from_raw(this) })
    }
    count
}
unsafe extern "system" fn get_device(this: *const Child, iid: *const GUID, out: Output) -> i32 {
    unsafe { (*this).parent.query(iid, out) }
}

unsafe fn publish(parent: *mut Device, state: State, out: Output) -> i32 {
    let child = Box::new(Child {
        header: Header::new(&VTABLE),
        pipeline_packet: [0; 8],
        parent: unsafe { DeviceRef::retain(parent) },
        state,
    });
    unsafe { out.write(Box::into_raw(child).cast()) }
    S_OK
}

unsafe fn state<'a>(parent: *mut Device, object: *const c_void) -> Option<&'a State> {
    let table = object.cast::<*const Vtable<16>>();
    if table.is_null() || !table.is_aligned() || unsafe { table.read() } != &raw const VTABLE {
        return None;
    }
    let child = unsafe { &*object.cast::<Child>() };
    (child.parent.as_ptr() == parent).then_some(&child.state)
}

pub(super) unsafe fn root_layout(
    parent: *mut Device,
    object: *const c_void,
) -> Option<Arc<Layout>> {
    match unsafe { state(parent, object) }? {
        State::Root(layout) => Some(layout.clone()),
        State::Pipeline(_) => None,
    }
}

pub(super) unsafe fn program(parent: *mut Device, object: *const c_void) -> Option<Arc<Program>> {
    match unsafe { state(parent, object) }? {
        State::Pipeline(program) => Some(program.clone()),
        State::Root(_) => None,
    }
}

pub(super) unsafe fn publish_pipeline(
    parent: *mut Device,
    host: ID3D12PipelineState,
    layout: Arc<Layout>,
    guest: Option<guest_program::Plan>,
    kind: PipelineKind,
    quad_coverage: Option<super::graphics::QuadCoverage>,
    out: Output,
) -> i32 {
    unsafe {
        publish(
            parent,
            State::Pipeline(Arc::new(Program {
                host,
                layout,
                guest,
                kind,
                quad_coverage,
            })),
            out,
        )
    }
}

fn layout(device: &Device, nodes: u32, blob: &[u8]) -> Result<Layout, i32> {
    let mut raw = ptr::null_mut();
    let decoder_iid = ID3D12RootSignatureDeserializer::IID;
    let hr = unsafe {
        super::deserialize(
            blob.as_ptr().cast(),
            blob.len(),
            (&raw const decoder_iid).cast(),
            &mut raw,
        )
    };
    if hr < 0 {
        return Err(hr);
    }
    if raw.is_null() {
        return Err(E_INVALIDARG);
    }
    let decoder = unsafe { ID3D12RootSignatureDeserializer::from_raw(raw) };
    let desc = unsafe { &*decoder.GetRootSignatureDesc() };
    if desc.NumParameters > 64 {
        return Err(E_NOTIMPL);
    }
    let params = if desc.NumParameters == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
    };
    let mut ranges = Vec::new();
    let mut sampler_count = 0;
    let mut parameters = Vec::with_capacity(params.len());
    for param in params {
        let parameter = match param.ParameterType {
            D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => {
                Parameter::Constants(unsafe { param.Anonymous.Constants.Num32BitValues })
            }
            D3D12_ROOT_PARAMETER_TYPE_CBV => Parameter::View(RootKind::Constant),
            D3D12_ROOT_PARAMETER_TYPE_SRV => Parameter::View(RootKind::Read),
            D3D12_ROOT_PARAMETER_TYPE_UAV => Parameter::View(RootKind::Write),
            D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => {
                parameters.push(Parameter::Table(table_span(
                    unsafe { param.Anonymous.DescriptorTable },
                    &mut ranges,
                    &mut sampler_count,
                )?));
                continue;
            }
            _ => return Err(E_NOTIMPL),
        };
        parameters.push(parameter);
    }
    let host = unsafe { device.host.CreateRootSignature(nodes, blob) }.map_err(|e| e.code().0)?;
    Ok(Layout {
        host,
        serialized: blob.into(),
        flags: desc.Flags,
        ranges,
        parameters,
    })
}

fn table_span(
    table: D3D12_ROOT_DESCRIPTOR_TABLE,
    ranges: &mut Vec<D3D12_DESCRIPTOR_RANGE_TYPE>,
    sampler_count: &mut usize,
) -> Result<Span, i32> {
    if table.NumDescriptorRanges == 0 {
        return Err(E_INVALIDARG);
    }
    let entries = unsafe {
        std::slice::from_raw_parts(table.pDescriptorRanges, table.NumDescriptorRanges as usize)
    };
    let samplers = entries[0].RangeType == D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER;
    let (start, limit) = if samplers {
        (*sampler_count, MAX_SAMPLERS)
    } else {
        (ranges.len(), MAX_VIEWS)
    };
    let mut len = 0;
    for range in entries {
        let count = range.NumDescriptors as usize;
        let supported = if samplers {
            range.RangeType == D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER
        } else {
            matches!(
                range.RangeType,
                D3D12_DESCRIPTOR_RANGE_TYPE_SRV
                    | D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                    | D3D12_DESCRIPTOR_RANGE_TYPE_CBV
            )
        };
        if !supported
            || count == 0
            || start + len + count > limit
            || !(range.OffsetInDescriptorsFromTableStart == u32::MAX
                || range.OffsetInDescriptorsFromTableStart as usize == len)
        {
            return Err(E_NOTIMPL);
        }
        len += count;
        if !samplers {
            ranges.resize(start + len, range.RangeType);
        }
    }
    if samplers {
        *sampler_count += len;
    }
    Ok(Span {
        samplers,
        start,
        len,
    })
}

pub(super) unsafe extern "system" fn create_root(
    parent: *mut Device,
    nodes: u32,
    blob: *const u8,
    len: usize,
    iid: *const GUID,
    out: Output,
) -> i32 {
    if let Err(hr) = unsafe { validate(iid, out, true) } {
        return hr;
    }
    if nodes > 1 || blob.is_null() || len == 0 || len > u32::MAX as usize {
        return E_INVALIDARG;
    }
    let result = layout(unsafe { &*parent }, nodes, unsafe {
        std::slice::from_raw_parts(blob, len)
    });
    match result {
        Ok(root) => unsafe { publish(parent, State::Root(Arc::new(root)), out) },
        Err(hr) => hr,
    }
}

#[repr(C)]
pub(super) struct ComputeHead {
    root: *const c_void,
    bytecode: D3D12_SHADER_BYTECODE,
}

pub(super) unsafe extern "system" fn precompiled_unavailable(
    _: *const Device,
    _: *const c_void,
    _: *const GUID,
    out: Output,
) -> i32 {
    if !out.is_aligned() {
        return E_POINTER;
    }
    if !out.is_null() {
        unsafe { out.write(ptr::null_mut()) };
    }
    E_NOTIMPL
}

pub(super) unsafe extern "system" fn create_pipeline(
    parent: *mut Device,
    desc: *const ComputeHead,
    iid: *const GUID,
    out: Output,
) -> i32 {
    if let Err(hr) = unsafe { validate(iid, out, false) } {
        return hr;
    }
    if desc.is_null() || !desc.is_aligned() {
        return E_INVALIDARG;
    }
    let desc = unsafe { &*desc };
    let Some(root) = (unsafe { root_layout(parent, desc.root) }) else {
        return E_INVALIDARG;
    };
    unsafe { create_compute(parent, root, desc.bytecode, out) }
}

pub(super) unsafe extern "system" fn create_pipeline_x(
    parent: *mut Device,
    desc: *const ComputeHead,
    _: u32,
    _: *const c_void,
    iid: *const GUID,
    out: Output,
) -> i32 {
    unsafe { create_pipeline(parent, desc, iid, out) }
}

pub(super) unsafe fn create_compute(
    parent: *mut Device,
    root: Arc<Layout>,
    code: D3D12_SHADER_BYTECODE,
    out: Output,
) -> i32 {
    if code.BytecodeLength < 4
        || code.BytecodeLength > guest_program::MAX_SHADER_BYTES
        || code.pShaderBytecode.is_null()
    {
        return E_INVALIDARG;
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(code.pShaderBytecode.cast(), code.BytecodeLength) };
    let mut translated = match guest_program::translate(bytes, 6) {
        Ok(stage) => stage,
        Err(error) => return error,
    };
    let device = unsafe { &*parent };
    let (signature, code, guest) = if let Some(stage) = &mut translated {
        let plan = match guest_program::Plan::build(device, std::slice::from_mut(stage), false) {
            Ok(plan) => plan,
            Err(error) => return error,
        };
        let code = D3D12_SHADER_BYTECODE {
            pShaderBytecode: stage.code.as_ptr().cast(),
            BytecodeLength: stage.code.len(),
        };
        (plan.root.clone(), code, Some(plan))
    } else {
        if root.declares_direct_heaps() {
            return E_NOTIMPL;
        }
        (root.host.clone(), code, None)
    };
    let mut request = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(signature)),
        CS: code,
        ..Default::default()
    };
    let result = unsafe { device.host.CreateComputePipelineState(&request) };
    unsafe { ManuallyDrop::drop(&mut request.pRootSignature) };
    match result {
        Ok(host) => unsafe {
            publish_pipeline(parent, host, root, guest, PipelineKind::Compute, None, out)
        },
        Err(e) => e.code().0,
    }
}

#[derive(Default)]
pub(super) struct Bindings {
    layout: Option<Arc<Layout>>,
    values: Vec<Value>,
}

enum Value {
    Table(Option<usize>),
    Constants(Vec<u32>),
    View(Option<u64>),
}

#[derive(Default, PartialEq, Eq)]
pub(super) struct ShaderHeaps {
    views: Option<BoundHeap>,
    samplers: Option<BoundHeap>,
}

pub(super) struct ShaderWork {
    program: Arc<Program>,
    pub(super) operands: super::command_list::indirect::Operands,
    table: Table,
    samplers: Option<ID3D12DescriptorHeap>,
    arguments: Vec<Argument>,
    view_step: u64,
    sampler_step: u64,
    active: bool,
}

impl Bindings {
    pub(super) unsafe fn root(&mut self, parent: *mut Device, object: *const c_void) -> Option<()> {
        if object.is_null() {
            self.layout = None;
            self.values.clear();
            return Some(());
        }
        let State::Root(layout) = (unsafe { state(parent, object) })? else {
            return None;
        };
        if !self
            .layout
            .as_ref()
            .is_some_and(|previous| Arc::ptr_eq(previous, layout))
        {
            self.values = layout
                .parameters
                .iter()
                .map(|parameter| match parameter {
                    Parameter::Table(_) => Value::Table(None),
                    Parameter::Constants(words) => Value::Constants(vec![0; *words as usize]),
                    Parameter::View(_) => Value::View(None),
                })
                .collect();
            self.layout = Some(layout.clone());
        }
        Some(())
    }

    pub(super) fn invalidate_tables(&mut self) {
        for value in &mut self.values {
            if let Value::Table(handle) = value {
                *handle = None;
            }
        }
    }

    pub(super) fn table(&mut self, heaps: &ShaderHeaps, slot: u32, start: usize) -> Option<()> {
        let Parameter::Table(span) = *self.layout.as_ref()?.parameters.get(slot as usize)? else {
            return None;
        };
        heaps.heap(span.samplers)?;
        let Value::Table(handle) = self.values.get_mut(slot as usize)? else {
            return None;
        };
        *handle = Some(start);
        Some(())
    }

    pub(super) fn constants(&mut self, slot: u32, offset: u32, data: &[u32]) -> Option<()> {
        let Value::Constants(words) = self.values.get_mut(slot as usize)? else {
            return None;
        };
        let start = offset as usize;
        let end = start.checked_add(data.len())?;
        words.get_mut(start..end)?.copy_from_slice(data);
        Some(())
    }

    pub(super) fn view(&mut self, slot: u32, kind: RootKind, address: u64) -> Option<()> {
        if !matches!(
            self.layout.as_ref()?.parameters.get(slot as usize)?,
            Parameter::View(expected) if *expected == kind
        ) {
            return None;
        }
        let Value::View(view) = self.values.get_mut(slot as usize)? else {
            return None;
        };
        *view = Some(address);
        Some(())
    }

    fn root_view(&self, device: &Device, slot: usize, kind: RootKind) -> Option<RootBuffer> {
        if !matches!(self.layout.as_ref()?.parameters.get(slot)?, Parameter::View(expected) if *expected == kind)
        {
            return None;
        }
        let Value::View(Some(address)) = *self.values.get(slot)? else {
            return None;
        };
        RootBuffer::resolve(device, kind, address)
    }

    fn arguments(&self, device: &Device, program: &Program) -> Option<Vec<Argument>> {
        let layout = &program.layout;
        let Some(guest) = &program.guest else {
            return layout
                .parameters
                .iter()
                .zip(&self.values)
                .enumerate()
                .map(|(slot, (param, value))| {
                    Some(match (param, value) {
                        (Parameter::Table(span), Value::Table(_)) => Argument::Table(*span),
                        (Parameter::Constants(_), Value::Constants(words)) => {
                            Argument::Constants(words.clone())
                        }
                        (Parameter::View(kind), Value::View(_)) => {
                            Argument::View(self.root_view(device, slot, *kind)?)
                        }
                        _ => return None,
                    })
                })
                .collect();
        };
        let mut arguments = Vec::with_capacity(guest.stages.len() + guest.views.len());
        for stage in &guest.stages {
            let mut words = vec![0; stage.words];
            for binding in &stage.bindings {
                let slot = binding.parameter as usize;
                let start = binding.first_word as usize;
                match binding.source {
                    Source::Constants => {
                        let dst = words.get_mut(start..start + binding.words as usize)?;
                        let Value::Constants(source) = self.values.get(slot)? else {
                            return None;
                        };
                        dst.copy_from_slice(source.get(..dst.len())?);
                    }
                    Source::View(_) => (),
                    Source::Table { offset } => {
                        let Parameter::Table(span) = *layout.parameters.get(slot)? else {
                            return None;
                        };
                        let step = if span.samplers { 16 } else { 32 };
                        let offset = offset as usize;
                        if offset >= span.len * step || !offset.is_multiple_of(step) {
                            return None;
                        }
                        if binding.words != 1 {
                            return None;
                        }
                        *words.get_mut(start)? = u32::try_from(span.start * step + offset).ok()?;
                    }
                    Source::ResourceHeap | Source::SamplerHeap => return None,
                }
            }
            arguments.push(Argument::Constants(words));
        }
        for view in &guest.views {
            let buffer = if let Some(module) = &view.module {
                RootBuffer::new(view.kind, module.clone(), 0, None, None)?
            } else {
                self.root_view(device, view.register as usize, view.kind)?
            };
            arguments.push(Argument::View(buffer));
        }
        Some(arguments)
    }

    pub(super) fn prepare(
        &self,
        device: &Device,
        program: &Arc<Program>,
        heaps: &ShaderHeaps,
        active: bool,
    ) -> Option<ShaderWork> {
        let layout = &program.layout;
        if let Some(bound) = self.layout.as_ref() {
            if !Arc::ptr_eq(bound, layout) && bound.serialized != layout.serialized {
                return None;
            }
        } else if !layout.parameters.is_empty() || program.kind == PipelineKind::Compute {
            return None;
        }
        let mut views = Vec::with_capacity(layout.ranges.len());
        let mut sampled: Vec<SamplerRecord> = Vec::new();
        for (value, parameter) in self.values.iter().zip(&layout.parameters) {
            let Parameter::Table(span) = parameter else {
                continue;
            };
            let Value::Table(Some(handle)) = *value else {
                return None;
            };
            let heap = heaps.heap(span.samplers)?;
            if span.samplers {
                sampled.extend(heap.records::<4>(handle, span.len)?);
            } else {
                views.extend(heap.records::<8>(handle, span.len)?);
            }
        }
        let state = match program.kind {
            PipelineKind::Compute => D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            PipelineKind::Graphics | PipelineKind::Rectangles | PipelineKind::Mesh => {
                D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE
            }
        };
        let table = Table::build(device, &views, &layout.ranges, state)?;
        let samplers = if sampled.is_empty() {
            None
        } else {
            Some(samplers::native_heap(device, &sampled)?)
        };
        let step = |kind| u64::from(unsafe { device.host.GetDescriptorHandleIncrementSize(kind) });
        Some(ShaderWork {
            program: program.clone(),
            operands: Default::default(),
            table,
            samplers,
            arguments: self.arguments(device, program)?,
            view_step: step(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV),
            sampler_step: step(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER),
            active,
        })
    }
}

impl ShaderHeaps {
    pub(super) unsafe fn acquire(
        parent: *mut Device,
        count: u32,
        objects: *const *mut c_void,
    ) -> Option<Self> {
        if count > 2 || (count != 0 && (objects.is_null() || !objects.is_aligned())) {
            return None;
        }
        let (mut views, mut samplers) = (None, None);
        for index in 0..count as usize {
            let heap = unsafe { BoundHeap::acquire(parent, objects.add(index).read()) }?;
            let slot = if heap.is_sampler() {
                &mut samplers
            } else {
                &mut views
            };
            if slot.replace(heap).is_some() {
                return None;
            }
        }
        Some(Self { views, samplers })
    }

    fn heap(&self, samplers: bool) -> Option<&BoundHeap> {
        if samplers {
            self.samplers.as_ref()
        } else {
            self.views.as_ref()
        }
    }
}

enum Argument {
    Table(Span),
    Constants(Vec<u32>),
    View(RootBuffer),
}

struct RootBuffer {
    kind: RootKind,
    address: u64,
    _resource: ID3D12Resource,
    staging: Option<AddressRead>,
    shadow: Option<ShadowUse>,
}

impl RootBuffer {
    fn new(
        kind: RootKind,
        resource: ID3D12Resource,
        offset: u64,
        staging: Option<AddressRead>,
        shadow: Option<ShadowUse>,
    ) -> Option<Self> {
        let address = unsafe { resource.GetGPUVirtualAddress() }.checked_add(offset)?;
        Some(Self {
            kind,
            address,
            _resource: resource,
            staging,
            shadow,
        })
    }

    fn resolve(device: &Device, kind: RootKind, address: u64) -> Option<Self> {
        let alignment = if kind == RootKind::Constant { 256 } else { 4 };
        if address == 0 || !address.is_multiple_of(alignment) {
            return None;
        }
        let (backing, flags, offset, remaining) = device.views.root_input(address)?;
        let writable = flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
        if remaining < alignment
            || kind == RootKind::Write && !writable
            || kind == RootKind::Read && flags.contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
        {
            return None;
        }
        match backing {
            Backing::Committed(resource) => Self::new(kind, resource, offset, None, None),
            Backing::SampledTexture(_) => None,
            Backing::Address(mapping) => {
                let bytes = if kind == RootKind::Constant {
                    remaining.min(64 << 10)
                } else {
                    remaining
                };
                if writable && device.supports_enhanced_barriers() {
                    let shadow = mapping.shadow(device).ok()?;
                    let usage = if kind == RootKind::Constant {
                        ShadowUse::buffer(shadow, offset, bytes, BufferRead::Constant)?
                    } else {
                        ShadowUse::new(shadow, offset, bytes, kind == RootKind::Write)?
                    };
                    return Self::new(kind, usage.shadow.native.clone(), offset, None, Some(usage));
                }
                if kind == RootKind::Write {
                    return None;
                }
                let staging = AddressRead::new(
                    device,
                    usize::try_from(address).ok()?,
                    usize::try_from(bytes).ok()?,
                )
                .ok()?;
                Self::new(kind, staging.resource.clone(), 0, Some(staging), None)
            }
        }
    }
}

impl ShaderWork {
    pub(super) fn refresh(&self) -> bool {
        self.address_reads().all(|read| read.refresh().is_ok())
            && self
                .table
                .texture_reads
                .iter()
                .all(|read| read.refresh().is_ok())
    }

    pub(super) fn texture_ranges(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        self.table.texture_reads.iter().map(|read| read.range())
    }

    pub(super) fn shadow_uses(&self) -> impl Iterator<Item = &super::writeback::ShadowUse> {
        self.table
            .shadow_uses
            .iter()
            .chain(self.root_views().filter_map(|view| view.shadow.as_ref()))
            .chain(self.operands.shadow_uses())
            .filter(|_| self.active)
    }

    pub(super) fn address_reads(&self) -> impl Iterator<Item = &super::upload::AddressRead> {
        self.table
            .reads
            .iter()
            .chain(self.root_views().filter_map(|view| view.staging.as_ref()))
            .chain(self.operands.address_reads())
    }

    fn root_views(&self) -> impl Iterator<Item = &RootBuffer> {
        self.arguments.iter().filter_map(|argument| match argument {
            Argument::View(view) => Some(view),
            _ => None,
        })
    }

    pub(super) fn bind(&self, list: &ID3D12GraphicsCommandList) {
        for read in &self.table.texture_reads {
            read.record_copy(list);
        }
        let root = self
            .program
            .guest
            .as_ref()
            .map_or(&self.program.layout.host, |plan| &plan.root);
        unsafe {
            list.SetPipelineState(&self.program.host);
            match (&self.table.heap, &self.samplers) {
                (Some(views), Some(samplers)) => {
                    list.SetDescriptorHeaps(&[Some(views.clone()), Some(samplers.clone())])
                }
                (Some(views), None) => list.SetDescriptorHeaps(&[Some(views.clone())]),
                (None, Some(samplers)) => list.SetDescriptorHeaps(&[Some(samplers.clone())]),
                (None, None) => list.SetDescriptorHeaps(&[]),
            }
            match self.program.kind {
                PipelineKind::Compute => list.SetComputeRootSignature(root),
                PipelineKind::Graphics | PipelineKind::Rectangles | PipelineKind::Mesh => {
                    list.SetGraphicsRootSignature(root)
                }
            }
            let view_base = self
                .table
                .heap
                .as_ref()
                .map_or(0, |heap| heap.GetGPUDescriptorHandleForHeapStart().ptr);
            let sampler_base = self
                .samplers
                .as_ref()
                .map_or(0, |heap| heap.GetGPUDescriptorHandleForHeapStart().ptr);
            let compute = self.program.kind == PipelineKind::Compute;
            for (slot, argument) in self.arguments.iter().enumerate() {
                let slot = slot as u32;
                match argument {
                    Argument::Table(span) => {
                        let (base, step) = if span.samplers {
                            (sampler_base, self.sampler_step)
                        } else {
                            (view_base, self.view_step)
                        };
                        let handle = D3D12_GPU_DESCRIPTOR_HANDLE {
                            ptr: base + span.start as u64 * step,
                        };
                        if compute {
                            list.SetComputeRootDescriptorTable(slot, handle);
                        } else {
                            list.SetGraphicsRootDescriptorTable(slot, handle);
                        }
                    }
                    Argument::Constants(words) => {
                        let data = words.as_ptr().cast();
                        if compute {
                            list.SetComputeRoot32BitConstants(slot, words.len() as u32, data, 0);
                        } else {
                            list.SetGraphicsRoot32BitConstants(slot, words.len() as u32, data, 0);
                        }
                    }
                    Argument::View(view) => match (compute, view.kind) {
                        (true, RootKind::Constant) => {
                            list.SetComputeRootConstantBufferView(slot, view.address)
                        }
                        (true, RootKind::Read) => {
                            list.SetComputeRootShaderResourceView(slot, view.address)
                        }
                        (true, RootKind::Write) => {
                            list.SetComputeRootUnorderedAccessView(slot, view.address)
                        }
                        (false, RootKind::Constant) => {
                            list.SetGraphicsRootConstantBufferView(slot, view.address)
                        }
                        (false, RootKind::Read) => {
                            list.SetGraphicsRootShaderResourceView(slot, view.address)
                        }
                        (false, RootKind::Write) => {
                            list.SetGraphicsRootUnorderedAccessView(slot, view.address)
                        }
                    },
                }
            }
        }
    }
}
