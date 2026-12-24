use super::{
    descriptor::BoundHeap,
    device::{Device, DeviceRef},
    object::{
        DEVICE_CHILD, Header, IUNKNOWN, OBJECT, Vtable, pageable_interface, same_interface,
        unsupported_slots,
    },
    samplers::{self, SamplerRecord},
    views::Table,
};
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
    ranges: Vec<D3D12_DESCRIPTOR_RANGE_TYPE>,
    tables: Vec<Span>,
}

struct Span {
    samplers: bool,
    start: usize,
    len: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PipelineKind {
    Compute,
    Graphics,
    Mesh,
}

pub(super) struct Program {
    host: ID3D12PipelineState,
    layout: Arc<Layout>,
    pub(super) kind: PipelineKind,
}

enum State {
    Root(Arc<Layout>),
    Pipeline(Arc<Program>),
}

#[repr(C)]
struct Child {
    header: Header<16>,
    parent: DeviceRef,
    state: State,
}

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
    kind: PipelineKind,
    out: Output,
) -> i32 {
    unsafe {
        publish(
            parent,
            State::Pipeline(Arc::new(Program { host, layout, kind })),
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
    if desc.NumParameters > 64 || desc.Flags.0 & 0xc00 != 0 {
        return Err(E_NOTIMPL);
    }
    let params = if desc.NumParameters == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) }
    };
    let mut ranges = Vec::new();
    let mut sampler_count = 0;
    let mut tables = Vec::new();
    for param in params {
        if param.ParameterType != D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE {
            return Err(E_NOTIMPL);
        }
        let table = unsafe { param.Anonymous.DescriptorTable };
        if table.NumDescriptorRanges == 0 {
            return Err(E_INVALIDARG);
        }
        let entries = unsafe {
            std::slice::from_raw_parts(table.pDescriptorRanges, table.NumDescriptorRanges as usize)
        };
        let samplers = entries[0].RangeType == D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER;
        let (start, limit) = if samplers {
            (sampler_count, MAX_SAMPLERS)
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
            sampler_count += len;
        }
        tables.push(Span {
            samplers,
            start,
            len,
        });
    }
    let host = unsafe { device.host.CreateRootSignature(nodes, blob) }.map_err(|e| e.code().0)?;
    Ok(Layout {
        host,
        serialized: blob.into(),
        ranges,
        tables,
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

pub(super) unsafe fn create_compute(
    parent: *mut Device,
    root: Arc<Layout>,
    code: D3D12_SHADER_BYTECODE,
    out: Output,
) -> i32 {
    if code.BytecodeLength < 4
        || code.BytecodeLength > u32::MAX as usize
        || code.pShaderBytecode.is_null()
    {
        return E_INVALIDARG;
    }
    if unsafe { code.pShaderBytecode.cast::<[u8; 4]>().read_unaligned() } != *b"DXBC" {
        return E_NOTIMPL;
    }
    let mut request = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: ManuallyDrop::new(Some(root.host.clone())),
        CS: code,
        ..Default::default()
    };
    let result = unsafe { (*parent).host.CreateComputePipelineState(&request) };
    unsafe { ManuallyDrop::drop(&mut request.pRootSignature) };
    match result {
        Ok(host) => unsafe { publish_pipeline(parent, host, root, PipelineKind::Compute, out) },
        Err(e) => e.code().0,
    }
}

#[derive(Default)]
pub(super) struct Bindings {
    layout: Option<Arc<Layout>>,
    handles: Vec<usize>,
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
    view_step: u64,
    sampler_step: u64,
    active: bool,
}

impl Bindings {
    pub(super) unsafe fn root(&mut self, parent: *mut Device, object: *const c_void) -> Option<()> {
        if object.is_null() {
            self.layout = None;
            self.handles.clear();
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
            self.handles = vec![0; layout.tables.len()];
            self.layout = Some(layout.clone());
        }
        Some(())
    }

    pub(super) fn invalidate_tables(&mut self) {
        self.handles.fill(0);
    }

    pub(super) fn table(&mut self, heaps: &ShaderHeaps, slot: u32, start: usize) -> Option<()> {
        let span = self.layout.as_ref()?.tables.get(slot as usize)?;
        heaps.heap(span.samplers)?;
        *self.handles.get_mut(slot as usize)? = start;
        Some(())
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
        } else if !layout.tables.is_empty() || program.kind == PipelineKind::Compute {
            return None;
        }
        let mut views = Vec::with_capacity(layout.ranges.len());
        let mut sampled: Vec<SamplerRecord> = Vec::new();
        for (&handle, span) in self.handles.iter().zip(&layout.tables) {
            let heap = heaps.heap(span.samplers)?;
            if span.samplers {
                sampled.extend(heap.records::<4>(handle, span.len)?);
            } else {
                views.extend(heap.records::<8>(handle, span.len)?);
            }
        }
        let table = Table::build(device, &views, &layout.ranges)?;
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

impl ShaderWork {
    pub(super) fn refresh(&self) -> bool {
        self.address_reads().all(|read| read.refresh().is_ok())
    }

    pub(super) fn shadow_uses(&self) -> impl Iterator<Item = &super::writeback::ShadowUse> {
        self.table
            .shadow_uses
            .iter()
            .chain(self.operands.shadow_uses())
            .filter(|_| self.active)
    }

    pub(super) fn address_reads(&self) -> impl Iterator<Item = &super::upload::AddressRead> {
        self.table.reads.iter().chain(self.operands.address_reads())
    }

    pub(super) fn bind(&self, list: &ID3D12GraphicsCommandList) {
        let layout = &self.program.layout;
        unsafe {
            list.SetPipelineState(&self.program.host);
            match self.program.kind {
                PipelineKind::Compute => list.SetComputeRootSignature(&layout.host),
                PipelineKind::Graphics | PipelineKind::Mesh => {
                    list.SetGraphicsRootSignature(&layout.host)
                }
            }
            match (&self.table.heap, &self.samplers) {
                (Some(views), Some(samplers)) => {
                    list.SetDescriptorHeaps(&[Some(views.clone()), Some(samplers.clone())])
                }
                (Some(views), None) => list.SetDescriptorHeaps(&[Some(views.clone())]),
                (None, Some(samplers)) => list.SetDescriptorHeaps(&[Some(samplers.clone())]),
                (None, None) => list.SetDescriptorHeaps(&[]),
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
            for (slot, span) in layout.tables.iter().enumerate() {
                let (base, step) = if span.samplers {
                    (sampler_base, self.sampler_step)
                } else {
                    (view_base, self.view_step)
                };
                let handle = D3D12_GPU_DESCRIPTOR_HANDLE {
                    ptr: base + span.start as u64 * step,
                };
                match self.program.kind {
                    PipelineKind::Compute => {
                        list.SetComputeRootDescriptorTable(slot as u32, handle)
                    }
                    PipelineKind::Graphics | PipelineKind::Mesh => {
                        list.SetGraphicsRootDescriptorTable(slot as u32, handle)
                    }
                }
            }
        }
    }
}
