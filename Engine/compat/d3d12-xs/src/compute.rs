use super::{
    descriptor::BoundHeap,
    device::{Device, DeviceRef},
    object::{
        DEVICE_CHILD, Header, IUNKNOWN, OBJECT, Vtable, pageable_interface, same_interface,
        unsupported_slots,
    },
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
type Output = *mut *mut c_void;
const MAX_VIEWS: usize = 1_000_000;

struct Layout {
    host: ID3D12RootSignature,
    ranges: Vec<D3D12_DESCRIPTOR_RANGE_TYPE>,
    offsets: Vec<usize>,
}

struct Program {
    host: ID3D12PipelineState,
    layout: Arc<Layout>,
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

unsafe fn validate(iid: *const GUID, out: Output, root: bool) -> Result<(), i32> {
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
    if desc.NumParameters == 0 || desc.NumParameters > 64 || desc.Flags.0 & 0xc00 != 0 {
        return Err(E_NOTIMPL);
    }
    let params =
        unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) };
    let mut ranges = Vec::new();
    let mut offsets = Vec::new();
    for param in params {
        if param.ParameterType != D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE
            || param.ShaderVisibility != D3D12_SHADER_VISIBILITY_ALL
        {
            return Err(E_NOTIMPL);
        }
        let table = unsafe { param.Anonymous.DescriptorTable };
        if table.NumDescriptorRanges == 0 {
            return Err(E_INVALIDARG);
        }
        let start = ranges.len();
        offsets.push(start);
        for range in unsafe {
            std::slice::from_raw_parts(table.pDescriptorRanges, table.NumDescriptorRanges as usize)
        } {
            if !matches!(
                range.RangeType,
                D3D12_DESCRIPTOR_RANGE_TYPE_SRV
                    | D3D12_DESCRIPTOR_RANGE_TYPE_UAV
                    | D3D12_DESCRIPTOR_RANGE_TYPE_CBV
            ) || range.NumDescriptors == 0
                || ranges.len() + range.NumDescriptors as usize > MAX_VIEWS
                || !(range.OffsetInDescriptorsFromTableStart == u32::MAX
                    || range.OffsetInDescriptorsFromTableStart as usize == ranges.len() - start)
            {
                return Err(E_NOTIMPL);
            }
            ranges.resize(
                ranges.len() + range.NumDescriptors as usize,
                range.RangeType,
            );
        }
    }
    let host = unsafe { device.host.CreateRootSignature(nodes, blob) }.map_err(|e| e.code().0)?;
    Ok(Layout {
        host,
        ranges,
        offsets,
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
    let Some(State::Root(root)) = (unsafe { state(parent, desc.root) }) else {
        return E_INVALIDARG;
    };
    let code = desc.bytecode;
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
        Ok(host) => unsafe {
            publish(
                parent,
                State::Pipeline(Arc::new(Program {
                    host,
                    layout: root.clone(),
                })),
                out,
            )
        },
        Err(e) => e.code().0,
    }
}

#[derive(Default)]
pub(super) struct Bindings {
    layout: Option<Arc<Layout>>,
    program: Option<Arc<Program>>,
    heap: Option<BoundHeap>,
    handles: Vec<usize>,
}

pub(super) struct Dispatch {
    program: Arc<Program>,
    table: Table,
    step: u64,
}

impl Bindings {
    pub(super) unsafe fn pipeline(
        &mut self,
        parent: *mut Device,
        object: *const c_void,
    ) -> Option<()> {
        let State::Pipeline(program) = (unsafe { state(parent, object) })? else {
            return None;
        };
        self.program = Some(program.clone());
        Some(())
    }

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
            self.handles = vec![0; layout.offsets.len()];
            self.layout = Some(layout.clone());
        }
        Some(())
    }

    pub(super) unsafe fn heaps(
        &mut self,
        parent: *mut Device,
        count: u32,
        objects: *const *mut c_void,
    ) -> Option<()> {
        let heap = match count {
            0 => None,
            1 if !objects.is_null() && objects.is_aligned() => {
                Some(unsafe { BoundHeap::acquire(parent, objects.read()) }?)
            }
            _ => return None,
        };
        if self.heap != heap {
            self.handles.fill(0)
        }
        self.heap = heap;
        Some(())
    }

    pub(super) fn table(&mut self, slot: u32, start: usize) -> Option<()> {
        self.heap.as_ref()?;
        *self.handles.get_mut(slot as usize)? = start;
        Some(())
    }

    pub(super) fn prepare(&self, device: &Device) -> Option<Dispatch> {
        let layout = self.layout.as_ref()?;
        let program = self.program.as_ref()?;
        if !Arc::ptr_eq(layout, &program.layout) {
            return None;
        }
        let heap = self.heap.as_ref()?;
        let mut records = Vec::with_capacity(layout.ranges.len());
        for (i, &handle) in self.handles.iter().enumerate() {
            let end = layout
                .offsets
                .get(i + 1)
                .copied()
                .unwrap_or(layout.ranges.len());
            records.extend(heap.records(handle, end - layout.offsets[i])?);
        }
        let table = Table::build(device, &records, &layout.ranges)?;
        let step = unsafe {
            device
                .host
                .GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        };
        Some(Dispatch {
            program: program.clone(),
            table,
            step: u64::from(step),
        })
    }
}

impl Dispatch {
    pub(super) fn refresh(&self) -> bool {
        self.table.reads.iter().all(|read| read.refresh().is_ok())
    }

    pub(super) fn record(&self, list: &ID3D12GraphicsCommandList, x: u32, y: u32, z: u32) {
        let layout = &self.program.layout;
        unsafe {
            list.SetPipelineState(&self.program.host);
            list.SetComputeRootSignature(&layout.host);
            list.SetDescriptorHeaps(&[Some(self.table.heap.clone())]);
            let base = self.table.heap.GetGPUDescriptorHandleForHeapStart().ptr;
            for (slot, &offset) in layout.offsets.iter().enumerate() {
                list.SetComputeRootDescriptorTable(
                    slot as u32,
                    D3D12_GPU_DESCRIPTOR_HANDLE {
                        ptr: base + offset as u64 * self.step,
                    },
                );
            }
            list.Dispatch(x, y, z);
        }
    }
}
