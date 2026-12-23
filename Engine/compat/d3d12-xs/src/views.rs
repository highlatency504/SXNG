use super::{
    device::Device,
    object::{DEVICE, unsupported_slot},
    resource::{self, Backing},
    upload::AddressRead,
};
use std::{
    collections::{BTreeMap, HashMap},
    ffi::c_void,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
};
use windows::Win32::Graphics::Direct3D12::*;

const TAG: u32 = u32::from_le_bytes(*b"vVIE");
const CONSTANT: u32 = u32::from_le_bytes(*b"sCBV");
type Words = [u32; 10];
type Record = [u32; 8];

#[derive(Clone, Copy, Hash, Eq, PartialEq)]
enum Shape {
    Shader(Option<Words>),
    Unordered(Option<Words>, u32),
}

#[derive(Default)]
struct Shapes {
    indices: HashMap<Shape, u32>,
    entries: Vec<Shape>,
}

impl Shapes {
    fn index(&mut self, shape: Shape) -> Option<u32> {
        if let Some(index) = self.indices.get(&shape) {
            return Some(*index);
        }
        let index = u32::try_from(self.entries.len()).ok()?;
        self.indices.try_reserve(1).ok()?;
        self.entries.try_reserve(1).ok()?;
        self.entries.push(shape);
        self.indices.insert(shape, index);
        Some(index)
    }
}

#[derive(Clone)]
struct Source {
    backing: Backing,
    width: u64,
    flags: D3D12_RESOURCE_FLAGS,
    heap: D3D12_HEAP_TYPE,
}

#[derive(Default)]
struct Registry {
    buffers: HashMap<u32, (Source, Shapes)>,
    native: BTreeMap<u64, u32>,
    null: Shapes,
}

#[derive(Default)]
pub(super) struct ViewBook(Mutex<Registry>);

impl ViewBook {
    pub(super) fn register(
        &self,
        backing: &Backing,
        desc: &D3D12_RESOURCE_DESC,
        heap: D3D12_HEAP_TYPE,
    ) -> Option<u32> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let id = NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .ok()?;
        let mut book = self.0.lock().ok()?;
        let source = Source {
            backing: backing.clone(),
            width: desc.Width,
            flags: desc.Flags,
            heap,
        };
        if let Backing::Committed(host) = backing {
            book.native
                .insert(unsafe { host.GetGPUVirtualAddress() }, id);
        }
        book.buffers.insert(id, (source, Shapes::default()));
        Some(id)
    }

    pub(super) fn remove(&self, id: u32) {
        let mut book = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((source, _)) = book.buffers.remove(&id)
            && let Backing::Committed(host) = source.backing
        {
            book.native.remove(&unsafe { host.GetGPUVirtualAddress() });
        }
    }

    fn record(&self, id: u32, shape: Shape) -> Option<Record> {
        let mut book = self.0.lock().ok()?;
        let shapes = if id == 0 {
            &mut book.null
        } else {
            &mut book.buffers.get_mut(&id)?.1
        };
        Some([TAG, shapes.index(shape)?, id, 0, 0, 0, 0, 0])
    }

    fn resolve(&self, record: Record) -> Option<(Option<Source>, Shape)> {
        let [TAG, index, id, ..] = record else {
            return None;
        };
        let book = self.0.lock().ok()?;
        let (source, shapes) = if id == 0 {
            (None, &book.null)
        } else {
            let (source, shapes) = book.buffers.get(&id)?;
            (Some(source.clone()), shapes)
        };
        Some((source, *shapes.entries.get(index as usize)?))
    }

    fn constant(&self, address: u64, size: u32) -> Option<ID3D12Resource> {
        let book = self.0.lock().ok()?;
        let (&start, id) = book.native.range(..=address).next_back()?;
        let source = &book.buffers.get(id)?.0;
        if source.heap == D3D12_HEAP_TYPE_READBACK
            || (address - start).checked_add(u64::from(size))? > source.width
        {
            return None;
        }
        match &source.backing {
            Backing::Committed(host) => Some(host.clone()),
            _ => None,
        }
    }
}

pub(super) unsafe extern "system" fn create_cbv(
    parent: *mut Device,
    desc: *const [u32; 4],
    handle: usize,
) {
    if desc.is_null() {
        return;
    }
    let [lo, hi, size, _] = unsafe { desc.read_unaligned() };
    if unsafe { &*parent }
        .descriptors
        .write_view(handle, [CONSTANT, lo, hi, size, 0, 0, 0, 0])
        .is_none()
    {
        unsupported_slot::<DEVICE, 17>()
    }
}

unsafe fn create_view(
    parent: *mut Device,
    object: *const c_void,
    desc: *const Words,
    handle: usize,
    counter: Option<*const c_void>,
) -> Option<()> {
    let device = unsafe { &*parent };
    let id = unsafe { resource::generation(object, parent) }?;
    let mut words = (!desc.is_null()).then(|| unsafe { desc.read_unaligned() });
    if let Some(w) = &mut words
        && w[1] == 1
    {
        w[9] = 0;
        if counter.is_none() {
            w[3] = 0
        }
    }
    let shape = match counter {
        None => Shape::Shader(words),
        Some(ptr) => Shape::Unordered(words, unsafe { resource::generation(ptr, parent) }?),
    };
    let record = device.views.record(id, shape)?;
    device.descriptors.write_view(handle, record)
}

pub(super) unsafe extern "system" fn create_srv(
    parent: *mut Device,
    object: *const c_void,
    desc: *const Words,
    handle: usize,
) {
    if unsafe { create_view(parent, object, desc, handle, None) }.is_none() {
        unsupported_slot::<DEVICE, 18>()
    }
}

pub(super) unsafe extern "system" fn create_uav(
    parent: *mut Device,
    object: *const c_void,
    counter: *const c_void,
    desc: *const Words,
    handle: usize,
) {
    if unsafe { create_view(parent, object, desc, handle, Some(counter)) }.is_none() {
        unsupported_slot::<DEVICE, 19>()
    }
}

const _: () = {
    assert!(size_of::<D3D12_SHADER_RESOURCE_VIEW_DESC>() == size_of::<Words>());
    assert!(size_of::<D3D12_UNORDERED_ACCESS_VIEW_DESC>() == size_of::<Words>());
};

fn buffer_span(format: i32, first: u64, count: u32, stride: u32, flags: i32) -> Option<(u64, u64)> {
    let size = match (format, stride, flags) {
        (39, 0, 1) | (41..=43, 0, 0) => 4,
        (0, n, 0) if n > 0 && n <= 2048 && n.is_multiple_of(4) => u64::from(n),
        _ => return None,
    };
    if count == 0 {
        return None;
    }
    Some((first.checked_mul(size)?, u64::from(count) * size))
}

pub(super) struct Table {
    pub heap: ID3D12DescriptorHeap,
    pub reads: Vec<AddressRead>,
    resources: Vec<ID3D12Resource>,
}

impl Table {
    pub(super) fn build(
        device: &Device,
        records: &[Record],
        kinds: &[D3D12_DESCRIPTOR_RANGE_TYPE],
    ) -> Option<Self> {
        if records.len() != kinds.len() || records.is_empty() {
            return None;
        }
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: records.len().try_into().ok()?,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 1,
        };
        let heap = unsafe { device.host.CreateDescriptorHeap(&desc) }.ok()?;
        let mut table = Self {
            heap,
            reads: Vec::new(),
            resources: Vec::new(),
        };
        let mut at = unsafe { table.heap.GetCPUDescriptorHandleForHeapStart() };
        let step = unsafe { device.host.GetDescriptorHandleIncrementSize(desc.Type) } as usize;
        for (&record, &kind) in records.iter().zip(kinds) {
            table.write(device, at, record, kind)?;
            at.ptr += step;
        }
        Some(table)
    }

    fn write(
        &mut self,
        device: &Device,
        at: D3D12_CPU_DESCRIPTOR_HANDLE,
        record: Record,
        kind: D3D12_DESCRIPTOR_RANGE_TYPE,
    ) -> Option<()> {
        if kind == D3D12_DESCRIPTOR_RANGE_TYPE_CBV {
            let [CONSTANT, lo, hi, size, ..] = record else {
                return None;
            };
            let address = u64::from(lo) | (u64::from(hi) << 32);
            if !address.is_multiple_of(256)
                || !size.is_multiple_of(256)
                || !(256..=65536).contains(&size)
            {
                return None;
            }
            let resource = device.views.constant(address, size)?;
            let desc = D3D12_CONSTANT_BUFFER_VIEW_DESC {
                BufferLocation: address,
                SizeInBytes: size,
            };
            unsafe { device.host.CreateConstantBufferView(Some(&desc), at) };
            self.resources.push(resource);
            return Some(());
        }
        let (source, shape) = device.views.resolve(record)?;
        let native = match (kind, shape) {
            (D3D12_DESCRIPTOR_RANGE_TYPE_SRV, Shape::Shader(Some(words))) => {
                let mut desc = unsafe {
                    (&raw const words)
                        .cast::<D3D12_SHADER_RESOURCE_VIEW_DESC>()
                        .read_unaligned()
                };
                if desc.ViewDimension != D3D12_SRV_DIMENSION_BUFFER
                    || desc.Shader4ComponentMapping != D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING
                {
                    return None;
                }
                let buffer = unsafe { &mut desc.Anonymous.Buffer };
                let (offset, len) = buffer_span(
                    desc.Format.0,
                    buffer.FirstElement,
                    buffer.NumElements,
                    buffer.StructureByteStride,
                    buffer.Flags.0,
                )?;
                let host = match source {
                    None => None,
                    Some(source) => {
                        if offset.checked_add(len)? > source.width
                            || source.heap == D3D12_HEAP_TYPE_READBACK
                        {
                            return None;
                        }
                        Some(match source.backing {
                            Backing::Committed(host) => host,
                            Backing::Address(base) => {
                                let read = AddressRead::new(
                                    device,
                                    base.checked_add(offset as usize)?,
                                    len as usize,
                                )
                                .ok()?;
                                buffer.FirstElement = 0;
                                self.reads.push_mut(read).resource.clone()
                            }
                        })
                    }
                };
                unsafe {
                    device
                        .host
                        .CreateShaderResourceView(host.as_ref(), Some(&desc), at)
                };
                host
            }
            (D3D12_DESCRIPTOR_RANGE_TYPE_UAV, Shape::Unordered(Some(words), 0)) => {
                let desc = unsafe {
                    (&raw const words)
                        .cast::<D3D12_UNORDERED_ACCESS_VIEW_DESC>()
                        .read_unaligned()
                };
                if desc.ViewDimension != D3D12_UAV_DIMENSION_BUFFER {
                    return None;
                }
                let buffer = unsafe { desc.Anonymous.Buffer };
                if buffer.CounterOffsetInBytes != 0 {
                    return None;
                }
                let (offset, len) = buffer_span(
                    desc.Format.0,
                    buffer.FirstElement,
                    buffer.NumElements,
                    buffer.StructureByteStride,
                    buffer.Flags.0,
                )?;
                let host = match source {
                    None => None,
                    Some(source) => {
                        if offset.checked_add(len)? > source.width
                            || !source
                                .flags
                                .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
                        {
                            return None;
                        }
                        let Backing::Committed(host) = source.backing else {
                            return None;
                        };
                        Some(host)
                    }
                };
                unsafe {
                    device.host.CreateUnorderedAccessView(
                        host.as_ref(),
                        None::<&ID3D12Resource>,
                        Some(&desc),
                        at,
                    )
                };
                host
            }
            _ => return None,
        };
        self.resources.extend(native);
        Some(())
    }
}
