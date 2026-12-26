use super::{
    descriptor::{DEPTH_STENCILS, RENDER_TARGETS},
    device::Device,
    object::{DEVICE, unsupported_slot},
    placed_texture,
    resource::{self, Backing},
    texture,
    upload::AddressRead,
    writeback::ShadowUse,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ffi::c_void,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
};
use windows::Win32::Graphics::{
    Direct3D12::*,
    Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_R8_UINT, DXGI_FORMAT_R16_UINT},
};

const TAG: u32 = u32::from_le_bytes(*b"vVIE");
const CONSTANT: u32 = u32::from_le_bytes(*b"sCBV");
const PLACED_BUFFER_SRV: u32 = u32::from_le_bytes(*b"pSRV");
const BUFFER_VIEW: u32 = 1;
const ACCELERATION_STRUCTURE_VIEW: u32 = 11;
const TEXTURE2D_VIEW: u32 = 4;
const TEXTURE3D_VIEW: u32 = D3D12_SRV_DIMENSION_TEXTURE3D.0 as u32;
const TEXTURE2D_MS_VIEW: u32 = D3D12_SRV_DIMENSION_TEXTURE2DMS.0 as u32;
const TEXTURE2D_MS_ARRAY_VIEW: u32 = D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY.0 as u32;
type Words = [u32; 10];
type TargetWords = [u32; 6];
type Record = [u32; 8];
const RENDER_TEXTURE2D: u32 = 4;
const RENDER_TEXTURE2D_ARRAY: u32 = 5;
const DEPTH_TEXTURE2D: u32 = 3;
const DEPTH_TEXTURE2D_ARRAY: u32 = 4;
const READ_ONLY_DEPTH: u32 = 1;
const READ_ONLY_STENCIL: u32 = 2;

#[derive(Clone, Copy, Hash, Eq, PartialEq)]
enum Shape {
    Shader(Option<Words>),
    Unordered(Option<Words>, u32),
    Target(Option<TargetWords>),
    Depth(Option<TargetWords>),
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
    desc: D3D12_RESOURCE_DESC,
    heap: D3D12_HEAP_TYPE,
}

#[derive(Default)]
struct Registry {
    buffers: HashMap<u32, (Source, Shapes)>,
    native: BTreeMap<u64, u32>,
    addresses: BTreeSet<(u64, u32)>,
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
            desc: *desc,
            heap,
        };
        if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
            match backing {
                Backing::Committed(host) => {
                    book.native
                        .insert(unsafe { host.GetGPUVirtualAddress() }, id);
                }
                Backing::Address(address) => {
                    book.addresses.insert((address.base() as u64, id));
                }
                Backing::SampledTexture(_) => return None,
            }
        }
        book.buffers.insert(id, (source, Shapes::default()));
        Some(id)
    }

    pub(super) fn remove(&self, id: u32) {
        let mut book = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((source, _)) = book.buffers.remove(&id)
            && source.desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER
        {
            match source.backing {
                Backing::Committed(host) => {
                    book.native.remove(&unsafe { host.GetGPUVirtualAddress() });
                }
                Backing::Address(address) => {
                    book.addresses.remove(&(address.base() as u64, id));
                }
                Backing::SampledTexture(_) => {}
            }
        }
    }

    fn address_source(&self, address: u64, bytes: u64) -> Option<(Source, u64)> {
        let book = self.0.lock().ok()?;
        book.addresses
            .range(..=(address, u32::MAX))
            .rev()
            .find_map(|&(base, id)| {
                let (source, _) = book.buffers.get(&id)?;
                let offset = address - base;
                (offset.checked_add(bytes)? <= source.desc.Width).then(|| (source.clone(), offset))
            })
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

    fn source(&self, id: u32) -> Option<Source> {
        Some(self.0.lock().ok()?.buffers.get(&id)?.0.clone())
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

    pub(super) fn input_at(
        &self,
        address: u64,
        size: u64,
    ) -> Option<(Backing, D3D12_RESOURCE_FLAGS, u64)> {
        let (source, offset) = self.input_source(address, size)?;
        Some((source.backing, source.desc.Flags, offset))
    }

    pub(super) fn root_input(
        &self,
        address: u64,
    ) -> Option<(Backing, D3D12_RESOURCE_FLAGS, u64, u64)> {
        let (source, offset) = self.input_source(address, 1)?;
        Some((
            source.backing,
            source.desc.Flags,
            offset,
            source.desc.Width - offset,
        ))
    }

    fn input_source(&self, address: u64, size: u64) -> Option<(Source, u64)> {
        if let Some(source) = self.address_source(address, size) {
            return Some(source);
        }
        let book = self.0.lock().ok()?;
        let (&start, id) = book.native.range(..=address).next_back()?;
        let source = &book.buffers.get(id)?.0;
        let offset = address - start;
        if source.heap == D3D12_HEAP_TYPE_READBACK || offset.checked_add(size)? > source.desc.Width
        {
            return None;
        }
        Some((source.clone(), offset))
    }

    pub(super) fn buffer_at(&self, address: u64, size: u64) -> Option<ID3D12Resource> {
        let book = self.0.lock().ok()?;
        let (&start, id) = book.native.range(..=address).next_back()?;
        let source = &book.buffers.get(id)?.0;
        if source.heap == D3D12_HEAP_TYPE_READBACK
            || (address - start).checked_add(size)? > source.desc.Width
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
    let words = desc.cast::<u32>();
    let [lo, hi, size] = std::array::from_fn(|index| unsafe { words.add(index).read_unaligned() });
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
    let words = if desc.is_null() {
        None
    } else {
        Some(unsafe { read_view_words(desc, counter.is_some(), id == 0) }?)
    };
    let shape = match counter {
        None => Shape::Shader(words),
        Some(ptr) => Shape::Unordered(words, unsafe { resource::generation(ptr, parent) }?),
    };
    let record = device.views.record(id, shape)?;
    device.descriptors.write_view(handle, record)
}

unsafe fn read_view_words(
    desc: *const Words,
    unordered: bool,
    null_resource: bool,
) -> Option<Words> {
    let input = desc.cast::<u32>();
    let mut words = [0; 10];
    words[0] = unsafe { input.read_unaligned() };
    words[1] = unsafe { input.add(1).read_unaligned() };
    let (begin, end) = match (words[1], unordered) {
        (BUFFER_VIEW, false) => (4, 9),
        (BUFFER_VIEW, true) => (2, 9),
        (TEXTURE2D_VIEW, false) => (4, 8),
        (TEXTURE2D_MS_VIEW, false) => (4, 4),
        (TEXTURE2D_MS_ARRAY_VIEW, false) => (4, 6),
        (TEXTURE2D_VIEW, true) => (2, 4),
        (TEXTURE3D_VIEW, false) if !null_resource => (4, 7),
        (TEXTURE3D_VIEW, true) if !null_resource => (2, 5),
        (ACCELERATION_STRUCTURE_VIEW, false) if null_resource => (4, 6),
        (dimension, false)
            if null_resource
                && null_texture_fields(D3D12_SRV_DIMENSION(dimension as i32)).is_some() =>
        {
            (4, 4)
        }
        (dimension, true)
            if null_resource
                && null_unordered_texture_fields(D3D12_UAV_DIMENSION(dimension as i32))
                    .is_some() =>
        {
            (2, 2)
        }
        _ => return None,
    };
    if !unordered {
        words[2] = unsafe { input.add(2).read_unaligned() };
    }
    for (index, word) in words.iter_mut().enumerate().take(end).skip(begin) {
        *word = unsafe { input.add(index).read_unaligned() };
    }
    Some(words)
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

pub(super) unsafe extern "system" fn create_placed_srv(
    parent: *mut Device,
    resource: *const u32,
    view: *const u32,
    handle: usize,
) {
    let device = unsafe { &*parent };
    if resource.is_null() || view.is_null() || !resource.is_aligned() || !view.is_aligned() {
        unsupported_slot::<DEVICE, 70>()
    }
    let data = if unsafe { resource.read() } == BUFFER_VIEW {
        unsafe { placed_buffer_srv(resource, view) }
    } else {
        unsafe { placed_texture::View::from_guest(resource, view) }
            .filter(|view| view.source(device).is_some())
            .map(|view| view.record())
    };
    if data
        .and_then(|record| device.descriptors.write_view(handle, record))
        .is_none()
    {
        unsupported_slot::<DEVICE, 70>()
    }
}

unsafe fn placed_buffer_srv(resource: *const u32, view: *const u32) -> Option<Record> {
    if unsafe { resource.read() } != BUFFER_VIEW
        || unsafe { view.add(1).read() } != BUFFER_VIEW
        || unsafe { view.add(2).read() } != D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING
    {
        return None;
    }
    let pair = |words: *const u32, index| {
        u64::from(unsafe { words.add(index).read() })
            | (u64::from(unsafe { words.add(index + 1).read() }) << 32)
    };
    let width = pair(resource, 4);
    let format = unsafe { view.read() };
    let first = pair(view, 4);
    let [count, stride, flags] = std::array::from_fn(|index| unsafe { view.add(6 + index).read() });
    let base = pair(view, 10);
    let (offset, bytes, alignment) = srv_span(
        DXGI_FORMAT(format as i32),
        first,
        count,
        stride,
        flags as i32,
    )?;
    let address = base.checked_add(offset)?;
    if base == 0
        || !address.is_multiple_of(alignment)
        || offset.checked_add(bytes)? > width
        || !resource::graphics_readable_range(address.try_into().ok()?, bytes.try_into().ok()?)
    {
        return None;
    }
    Some([
        PLACED_BUFFER_SRV,
        address as u32,
        (address >> 32) as u32,
        format,
        count,
        stride,
        flags,
        0,
    ])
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
    assert!(D3D12_SRV_DIMENSION_TEXTURE2D.0 as u32 == TEXTURE2D_VIEW);
    assert!(D3D12_UAV_DIMENSION_TEXTURE2D.0 as u32 == TEXTURE2D_VIEW);
    assert!(D3D12_UAV_DIMENSION_TEXTURE3D.0 as u32 == TEXTURE3D_VIEW);
    assert!(size_of::<D3D12_UNORDERED_ACCESS_VIEW_DESC>() == size_of::<Words>());
};

fn srv_span(
    format: DXGI_FORMAT,
    first: u64,
    count: u32,
    stride: u32,
    flags: i32,
) -> Option<(u64, u64, u64)> {
    let element_size = match format {
        DXGI_FORMAT_R8_UINT => 1,
        DXGI_FORMAT_R16_UINT => 2,
        _ => {
            let (offset, bytes) = buffer_span(format.0, first, count, stride, flags)?;
            return Some((offset, bytes, 4));
        }
    };
    if count == 0 || stride != 0 || flags != 0 {
        return None;
    }
    Some((
        first.checked_mul(element_size)?,
        u64::from(count) * element_size,
        element_size,
    ))
}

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
    pub heap: Option<ID3D12DescriptorHeap>,
    pub reads: Vec<AddressRead>,
    pub texture_reads: Vec<placed_texture::Read>,
    pub shadow_uses: Vec<ShadowUse>,
    resources: Vec<ID3D12Resource>,
}

impl Table {
    pub(super) fn build(
        device: &Device,
        records: &[Record],
        kinds: &[D3D12_DESCRIPTOR_RANGE_TYPE],
        texture_state: D3D12_RESOURCE_STATES,
    ) -> Option<Self> {
        if records.len() != kinds.len() {
            return None;
        }
        if records.is_empty() {
            return Some(Self {
                heap: None,
                reads: Vec::new(),
                texture_reads: Vec::new(),
                shadow_uses: Vec::new(),
                resources: Vec::new(),
            });
        }
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            NumDescriptors: records.len().try_into().ok()?,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            NodeMask: 1,
        };
        let heap: ID3D12DescriptorHeap = unsafe { device.host.CreateDescriptorHeap(&desc) }.ok()?;
        let mut at = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
        let mut table = Self {
            heap: Some(heap),
            reads: Vec::new(),
            texture_reads: Vec::new(),
            shadow_uses: Vec::new(),
            resources: Vec::new(),
        };
        let step = unsafe { device.host.GetDescriptorHandleIncrementSize(desc.Type) } as usize;
        for (&record, &kind) in records.iter().zip(kinds) {
            table.write(device, at, record, kind, texture_state)?;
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
        texture_state: D3D12_RESOURCE_STATES,
    ) -> Option<()> {
        if record[0] == PLACED_BUFFER_SRV {
            if kind != D3D12_DESCRIPTOR_RANGE_TYPE_SRV {
                return None;
            }
            return self.write_placed_buffer_srv(device, at, record);
        }
        if record[0] == placed_texture::TAG {
            if kind != D3D12_DESCRIPTOR_RANGE_TYPE_SRV {
                return None;
            }
            self.texture_reads.try_reserve(1).ok()?;
            let read = placed_texture::View::from_record(record)?
                .prepare(device, at, texture_state)
                .ok()?;
            self.texture_reads.push(read);
            return Some(());
        }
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
            let resource = device.views.buffer_at(address, u64::from(size))?;
            let desc = D3D12_CONSTANT_BUFFER_VIEW_DESC {
                BufferLocation: address,
                SizeInBytes: size,
            };
            unsafe { device.host.CreateConstantBufferView(Some(&desc), at) };
            self.resources.push(resource);
            return Some(());
        }
        let (source, shape) = device.views.resolve(record)?;
        if source.is_none()
            && kind == D3D12_DESCRIPTOR_RANGE_TYPE_SRV
            && let Shape::Shader(Some(words)) = shape
            && words[1] == ACCELERATION_STRUCTURE_VIEW
        {
            if words[0] != 0 || !valid_mapping(words[2]) {
                return None;
            }
            let guest = u64::from(words[4]) | (u64::from(words[5]) << 32);
            let host = if guest == 0 {
                0
            } else {
                let (host, holds) = super::bvh::structure_view(device, guest)?;
                self.resources
                    .extend(holds.iter().map(|block| block.buffer.clone()));
                host
            };
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT(0),
                ViewDimension: D3D12_SRV_DIMENSION_RAYTRACING_ACCELERATION_STRUCTURE,
                Shader4ComponentMapping: words[2],
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    RaytracingAccelerationStructure: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_SRV {
                        Location: host,
                    },
                },
            };
            unsafe { device.host.CreateShaderResourceView(None, Some(&desc), at) };
            return Some(());
        }
        if source.is_none()
            && kind == D3D12_DESCRIPTOR_RANGE_TYPE_SRV
            && let Shape::Shader(Some(words)) = shape
            && let Some(fields) = null_texture_fields(D3D12_SRV_DIMENSION(words[1] as i32))
        {
            let format = DXGI_FORMAT(words[0] as i32);
            if !valid_mapping(words[2])
                || !texture::supports(device, format, D3D12_FORMAT_SUPPORT1_SHADER_LOAD)
            {
                return None;
            }
            let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION(words[1] as i32),
                Shader4ComponentMapping: words[2],
                Anonymous: fields,
            };
            unsafe { device.host.CreateShaderResourceView(None, Some(&desc), at) };
            return Some(());
        }
        if source.is_none()
            && kind == D3D12_DESCRIPTOR_RANGE_TYPE_UAV
            && let Shape::Unordered(Some(words), 0) = shape
            && let Some(fields) =
                null_unordered_texture_fields(D3D12_UAV_DIMENSION(words[1] as i32))
        {
            let format = DXGI_FORMAT(words[0] as i32);
            if !texture::supports(
                device,
                format,
                D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW,
            ) {
                return None;
            }
            let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_UAV_DIMENSION(words[1] as i32),
                Anonymous: fields,
            };
            unsafe {
                device
                    .host
                    .CreateUnorderedAccessView(None, None, Some(&desc), at)
            };
            return Some(());
        }
        let is_texture = match (&source, shape) {
            (Some(source), _) => matches!(
                source.desc.Dimension,
                D3D12_RESOURCE_DIMENSION_TEXTURE2D | D3D12_RESOURCE_DIMENSION_TEXTURE3D
            ),
            (None, Shape::Shader(Some(words)) | Shape::Unordered(Some(words), _)) => {
                words[1] == TEXTURE2D_VIEW
            }
            _ => false,
        };
        if is_texture {
            if let Some(Source {
                backing: Backing::SampledTexture(address),
                desc,
                ..
            }) = &source
            {
                let (D3D12_DESCRIPTOR_RANGE_TYPE_SRV, Shape::Shader(words)) = (kind, shape) else {
                    return None;
                };
                let view = texture_shader_view(device, Some(*desc), words)?;
                self.texture_reads.try_reserve(1).ok()?;
                self.texture_reads.push(
                    placed_texture::prepare_sampled(
                        device,
                        address.get() as usize,
                        *desc,
                        at,
                        view.as_ref(),
                        texture_state,
                    )
                    .ok()?,
                );
                return Some(());
            }
            self.resources
                .extend(write_texture(device, at, source, shape, kind)?);
            return Some(());
        }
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
                let (offset, len, _) = srv_span(
                    desc.Format,
                    buffer.FirstElement,
                    buffer.NumElements,
                    buffer.StructureByteStride,
                    buffer.Flags.0,
                )?;
                let host = match source {
                    None => None,
                    Some(source) => {
                        if offset.checked_add(len)? > source.desc.Width
                            || source.heap == D3D12_HEAP_TYPE_READBACK
                        {
                            return None;
                        }
                        Some(match &source.backing {
                            Backing::Committed(host) => host.clone(),
                            Backing::Address(_) => {
                                self.address_buffer_srv(device, &source, offset, len, buffer)?
                            }
                            Backing::SampledTexture(_) => return None,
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
                        if offset.checked_add(len)? > source.desc.Width
                            || !source
                                .desc
                                .Flags
                                .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
                        {
                            return None;
                        }
                        Some(match source.backing {
                            Backing::Committed(host) => host,
                            Backing::Address(address) => {
                                let shadow = address.shadow(device).ok()?;
                                let usage = ShadowUse::new(shadow, offset, len, true)?;
                                self.shadow_uses.push_mut(usage).shadow.native.clone()
                            }
                            Backing::SampledTexture(_) => return None,
                        })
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

    fn write_placed_buffer_srv(
        &mut self,
        device: &Device,
        at: D3D12_CPU_DESCRIPTOR_HANDLE,
        record: Record,
    ) -> Option<()> {
        let [_, lo, hi, format, count, stride, flags, 0] = record else {
            return None;
        };
        let address = u64::from(lo) | (u64::from(hi) << 32);
        let (_, bytes, alignment) =
            srv_span(DXGI_FORMAT(format as i32), 0, count, stride, flags as i32)?;
        if address == 0
            || !address.is_multiple_of(alignment)
            || !resource::graphics_readable_range(address.try_into().ok()?, bytes.try_into().ok()?)
        {
            return None;
        }
        let mut buffer = D3D12_BUFFER_SRV {
            FirstElement: 0,
            NumElements: count,
            StructureByteStride: stride,
            Flags: D3D12_BUFFER_SRV_FLAGS(flags as i32),
        };
        let step = bytes / u64::from(count);
        let source = device.views.address_source(address, bytes);
        let backing = match source {
            Some((source, offset)) if offset.is_multiple_of(step) => {
                self.address_buffer_srv(device, &source, offset, bytes, &mut buffer)?
            }
            _ => self.stage_buffer_srv(device, address, bytes)?,
        };
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT(format as i32),
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: buffer },
        };
        unsafe {
            device
                .host
                .CreateShaderResourceView(&backing, Some(&desc), at)
        };
        self.resources.push(backing);
        Some(())
    }

    fn address_buffer_srv(
        &mut self,
        device: &Device,
        source: &Source,
        offset: u64,
        bytes: u64,
        desc: &mut D3D12_BUFFER_SRV,
    ) -> Option<ID3D12Resource> {
        let Backing::Address(address) = &source.backing else {
            return None;
        };
        if source
            .desc
            .Flags
            .contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
        {
            return None;
        }
        let shadow = match address.existing_shadow().ok()? {
            Some(shadow) => Some(shadow),
            None if source
                .desc
                .Flags
                .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
                && device.supports_enhanced_barriers() =>
            {
                Some(address.shadow(device).ok()?)
            }
            None => None,
        };
        if let Some(shadow) = shadow {
            desc.FirstElement = offset / (bytes / u64::from(desc.NumElements));
            let usage = ShadowUse::new(shadow, offset, bytes, false)?;
            return Some(self.shadow_uses.push_mut(usage).shadow.native.clone());
        }
        desc.FirstElement = 0;
        let start = (address.base() as u64).checked_add(offset)?;
        self.stage_buffer_srv(device, start, bytes)
    }

    fn stage_buffer_srv(
        &mut self,
        device: &Device,
        address: u64,
        bytes: u64,
    ) -> Option<ID3D12Resource> {
        let read =
            AddressRead::new(device, address.try_into().ok()?, bytes.try_into().ok()?).ok()?;
        Some(self.reads.push_mut(read).resource.clone())
    }
}

fn null_texture_fields(
    dimension: D3D12_SRV_DIMENSION,
) -> Option<D3D12_SHADER_RESOURCE_VIEW_DESC_0> {
    let fields = match dimension {
        D3D12_SRV_DIMENSION_TEXTURE1D => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture1D: D3D12_TEX1D_SRV {
                MipLevels: 1,
                ..Default::default()
            },
        },
        D3D12_SRV_DIMENSION_TEXTURE1DARRAY => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture1DArray: D3D12_TEX1D_ARRAY_SRV {
                MipLevels: 1,
                ArraySize: 1,
                ..Default::default()
            },
        },
        D3D12_SRV_DIMENSION_TEXTURE2DARRAY => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                MipLevels: 1,
                ArraySize: 1,
                ..Default::default()
            },
        },
        D3D12_SRV_DIMENSION_TEXTURE2DMS => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2DMS: D3D12_TEX2DMS_SRV::default(),
        },
        D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2DMSArray: D3D12_TEX2DMS_ARRAY_SRV {
                ArraySize: 1,
                ..Default::default()
            },
        },
        D3D12_SRV_DIMENSION_TEXTURE3D => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture3D: D3D12_TEX3D_SRV {
                MipLevels: 1,
                ..Default::default()
            },
        },
        D3D12_SRV_DIMENSION_TEXTURECUBE => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            TextureCube: D3D12_TEXCUBE_SRV {
                MipLevels: 1,
                ..Default::default()
            },
        },
        D3D12_SRV_DIMENSION_TEXTURECUBEARRAY => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            TextureCubeArray: D3D12_TEXCUBE_ARRAY_SRV {
                MipLevels: 1,
                NumCubes: 1,
                ..Default::default()
            },
        },
        _ => return None,
    };
    Some(fields)
}

fn null_unordered_texture_fields(
    dimension: D3D12_UAV_DIMENSION,
) -> Option<D3D12_UNORDERED_ACCESS_VIEW_DESC_0> {
    let fields = match dimension {
        D3D12_UAV_DIMENSION_TEXTURE1D => D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture1D: D3D12_TEX1D_UAV::default(),
        },
        D3D12_UAV_DIMENSION_TEXTURE1DARRAY => D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture1DArray: D3D12_TEX1D_ARRAY_UAV {
                ArraySize: 1,
                ..Default::default()
            },
        },
        D3D12_UAV_DIMENSION_TEXTURE2DARRAY => D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture2DArray: D3D12_TEX2D_ARRAY_UAV {
                ArraySize: 1,
                ..Default::default()
            },
        },
        D3D12_UAV_DIMENSION_TEXTURE3D => D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture3D: D3D12_TEX3D_UAV {
                WSize: 1,
                ..Default::default()
            },
        },
        _ => return None,
    };
    Some(fields)
}

fn texture_shader_view(
    device: &Device,
    desc: Option<D3D12_RESOURCE_DESC>,
    words: Option<Words>,
) -> Option<Option<D3D12_SHADER_RESOURCE_VIEW_DESC>> {
    let format = |view| match &desc {
        Some(desc) => texture::view_format(desc.Format, view),
        None => Some(view),
    };
    let mips = desc.map_or(1, |desc| u32::from(desc.MipLevels));
    if desc.is_some_and(|desc| {
        desc.Flags
            .contains(D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE)
    }) {
        return None;
    }
    let view = match words {
        Some(words) => {
            let mut view = unsafe {
                (&raw const words)
                    .cast::<D3D12_SHADER_RESOURCE_VIEW_DESC>()
                    .read_unaligned()
            };
            if !valid_mapping(view.Shader4ComponentMapping) {
                return None;
            }
            let samples = desc.map_or(1, |desc| desc.SampleDesc.Count);
            let layers = desc.map_or(1, |desc| u32::from(desc.DepthOrArraySize));
            match view.ViewDimension {
                D3D12_SRV_DIMENSION_TEXTURE3D
                    if desc.is_some_and(|desc| {
                        desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D
                    }) =>
                {
                    let range = unsafe { view.Anonymous.Texture3D };
                    let available = mips.checked_sub(range.MostDetailedMip)?;
                    if available == 0
                        || range.MipLevels == 0
                        || (range.MipLevels != u32::MAX && range.MipLevels > available)
                        || range.ResourceMinLODClamp.is_nan()
                    {
                        return None;
                    }
                }
                D3D12_SRV_DIMENSION_TEXTURE2D
                    if samples == 1
                        && layers == 1
                        && desc.is_none_or(|desc| {
                            desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
                        }) =>
                {
                    let range = unsafe { view.Anonymous.Texture2D };
                    let available = mips.checked_sub(range.MostDetailedMip)?;
                    if available == 0
                        || range.MipLevels == 0
                        || (range.MipLevels != u32::MAX && range.MipLevels > available)
                        || range.PlaneSlice != 0
                        || range.ResourceMinLODClamp.is_nan()
                    {
                        return None;
                    }
                }
                D3D12_SRV_DIMENSION_TEXTURE2DMS if samples > 1 && layers == 1 => {}
                D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY if samples > 1 => {
                    let range = unsafe { view.Anonymous.Texture2DMSArray };
                    if range.ArraySize == 0
                        || range.FirstArraySlice.checked_add(range.ArraySize)? > layers
                    {
                        return None;
                    }
                }
                _ => return None,
            }
            view.Format = format(view.Format)?;
            Some(view)
        }
        None => None,
    };
    let format = match view {
        Some(view) => view.Format,
        None => desc?.Format,
    };
    let support = if desc.is_some_and(|desc| desc.SampleDesc.Count > 1) {
        D3D12_FORMAT_SUPPORT1_MULTISAMPLE_LOAD
    } else {
        D3D12_FORMAT_SUPPORT1_SHADER_LOAD
    };
    if !texture::supports(device, format, support) {
        return None;
    }
    Some(view)
}

fn write_texture(
    device: &Device,
    at: D3D12_CPU_DESCRIPTOR_HANDLE,
    source: Option<Source>,
    shape: Shape,
    kind: D3D12_DESCRIPTOR_RANGE_TYPE,
) -> Option<Option<ID3D12Resource>> {
    let desc = source.as_ref().map(|source| source.desc);
    let host = match source.map(|source| source.backing) {
        None => None,
        Some(Backing::Committed(host)) => Some(host),
        Some(Backing::Address(_) | Backing::SampledTexture(_)) => return None,
    };
    let format = |view| match &desc {
        Some(desc) => texture::view_format(desc.Format, view),
        None => Some(view),
    };
    let mips = desc.map_or(1, |desc| u32::from(desc.MipLevels));
    match (kind, shape) {
        (D3D12_DESCRIPTOR_RANGE_TYPE_SRV, Shape::Shader(words)) => {
            let view = texture_shader_view(device, desc, words)?;
            unsafe {
                device.host.CreateShaderResourceView(
                    host.as_ref(),
                    view.as_ref().map(std::ptr::from_ref),
                    at,
                )
            };
        }
        (D3D12_DESCRIPTOR_RANGE_TYPE_UAV, Shape::Unordered(words, 0)) => {
            if desc.is_some_and(|desc| {
                !desc
                    .Flags
                    .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
            }) {
                return None;
            }
            let view = match words {
                Some(words) => {
                    let mut view = unsafe {
                        (&raw const words)
                            .cast::<D3D12_UNORDERED_ACCESS_VIEW_DESC>()
                            .read_unaligned()
                    };
                    match view.ViewDimension {
                        D3D12_UAV_DIMENSION_TEXTURE2D
                            if desc.is_none_or(|desc| {
                                desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
                                    && desc.DepthOrArraySize == 1
                            }) =>
                        {
                            let slice = unsafe { view.Anonymous.Texture2D };
                            if slice.MipSlice >= mips || slice.PlaneSlice != 0 {
                                return None;
                            }
                        }
                        D3D12_UAV_DIMENSION_TEXTURE3D => {
                            let desc = desc.filter(|desc| {
                                desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D
                            })?;
                            let slice = unsafe { view.Anonymous.Texture3D };
                            if slice.MipSlice >= mips || slice.WSize == 0 {
                                return None;
                            }
                            let depth = u32::from(desc.DepthOrArraySize)
                                .checked_shr(slice.MipSlice)
                                .unwrap_or(0)
                                .max(1);
                            let available = depth.checked_sub(slice.FirstWSlice)?;
                            if available == 0
                                || (slice.WSize != u32::MAX && slice.WSize > available)
                            {
                                return None;
                            }
                        }
                        _ => return None,
                    }
                    view.Format = format(view.Format)?;
                    Some(view)
                }
                None => None,
            };
            let format = match view {
                Some(view) => view.Format,
                None => desc?.Format,
            };
            if !texture::supports(
                device,
                format,
                D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW,
            ) {
                return None;
            }
            unsafe {
                device.host.CreateUnorderedAccessView(
                    host.as_ref(),
                    None::<&ID3D12Resource>,
                    view.as_ref().map(std::ptr::from_ref),
                    at,
                )
            };
        }
        _ => return None,
    }
    Some(host)
}

pub(super) fn valid_mapping(mapping: u32) -> bool {
    mapping >> 12 == 1 && (0..4).all(|channel| (mapping >> (channel * 3)) & 7 <= 5)
}

const _: () = {
    assert!(size_of::<D3D12_RENDER_TARGET_VIEW_DESC>() == size_of::<TargetWords>());
    assert!(size_of::<D3D12_DEPTH_STENCIL_VIEW_DESC>() == size_of::<TargetWords>());
    assert!(D3D12_RTV_DIMENSION_TEXTURE2D.0 as u32 == RENDER_TEXTURE2D);
    assert!(D3D12_RTV_DIMENSION_TEXTURE2DARRAY.0 as u32 == RENDER_TEXTURE2D_ARRAY);
    assert!(D3D12_DSV_DIMENSION_TEXTURE2D.0 as u32 == DEPTH_TEXTURE2D);
    assert!(D3D12_DSV_DIMENSION_TEXTURE2DARRAY.0 as u32 == DEPTH_TEXTURE2D_ARRAY);
};

pub(super) struct HostTarget {
    pub heap: ID3D12DescriptorHeap,
    pub handle: D3D12_CPU_DESCRIPTOR_HANDLE,
    pub resource: ID3D12Resource,
    pub extent: [u32; 2],
    pub read_only: u32,
    pub stencil: bool,
}

struct TargetPlan {
    mip: u32,
    read_only: u32,
}

enum TargetDimension {
    Single,
    Array,
    Multisample,
    MultisampleArray,
}

fn target_dimension(value: u32, depth: bool) -> Option<TargetDimension> {
    use TargetDimension::*;
    if depth {
        match D3D12_DSV_DIMENSION(value as i32) {
            D3D12_DSV_DIMENSION_TEXTURE2D => Some(Single),
            D3D12_DSV_DIMENSION_TEXTURE2DARRAY => Some(Array),
            D3D12_DSV_DIMENSION_TEXTURE2DMS => Some(Multisample),
            D3D12_DSV_DIMENSION_TEXTURE2DMSARRAY => Some(MultisampleArray),
            _ => None,
        }
    } else {
        match D3D12_RTV_DIMENSION(value as i32) {
            D3D12_RTV_DIMENSION_TEXTURE2D => Some(Single),
            D3D12_RTV_DIMENSION_TEXTURE2DARRAY => Some(Array),
            D3D12_RTV_DIMENSION_TEXTURE2DMS => Some(Multisample),
            D3D12_RTV_DIMENSION_TEXTURE2DMSARRAY => Some(MultisampleArray),
            _ => None,
        }
    }
}

unsafe fn read_target_words(desc: *const TargetWords, depth: bool) -> Option<TargetWords> {
    let input = desc.cast::<u32>();
    let mut words = [0; 6];
    words[0] = unsafe { input.read_unaligned() };
    words[1] = unsafe { input.add(1).read_unaligned() };
    let count = match target_dimension(words[1], depth)? {
        TargetDimension::Single => 4,
        TargetDimension::Array => 6,
        TargetDimension::Multisample => 2 + usize::from(depth),
        TargetDimension::MultisampleArray => 4 + usize::from(depth),
    };
    for (index, word) in words.iter_mut().enumerate().take(count).skip(2) {
        *word = unsafe { input.add(index).read_unaligned() };
    }
    Some(words)
}

fn plan_target(
    device: &Device,
    source: &Source,
    words: Option<TargetWords>,
    depth: bool,
) -> Option<TargetPlan> {
    let desc = &source.desc;
    let required = if depth {
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL
    } else {
        D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
    };
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D || !desc.Flags.contains(required) {
        return None;
    }
    let (format, mip, read_only) = match words {
        None => {
            let format = if depth {
                texture::depth_format(desc.Format, DXGI_FORMAT(0))
            } else {
                texture::view_format(desc.Format, DXGI_FORMAT(0))
            }?;
            (format, 0, 0)
        }
        Some(words) => {
            let [format, dimension, ..] = words;
            let format = DXGI_FORMAT(format as i32);
            let format = if depth {
                texture::depth_format(desc.Format, format)
            } else {
                texture::view_format(desc.Format, format)
            }?;
            let (flags, slice) = if depth {
                (words[2], &words[3..])
            } else {
                (0, &words[2..])
            };
            let layers = u32::from(desc.DepthOrArraySize);
            let within = |first: u32, count: u32| {
                count != 0 && first.checked_add(count).is_some_and(|end| end <= layers)
            };
            let (mip, valid) = match (
                desc.SampleDesc.Count > 1,
                target_dimension(dimension, depth)?,
            ) {
                (false, TargetDimension::Single) => {
                    (slice[0], layers == 1 && (depth || slice[1] == 0))
                }
                (false, TargetDimension::Array) => (
                    slice[0],
                    within(slice[1], slice[2]) && (depth || slice[3] == 0),
                ),
                (true, TargetDimension::Multisample) => (0, layers == 1),
                (true, TargetDimension::MultisampleArray) => (0, within(slice[0], slice[1])),
                _ => return None,
            };
            if !valid
                || mip >= u32::from(desc.MipLevels)
                || flags & !(READ_ONLY_DEPTH | READ_ONLY_STENCIL) != 0
                || (flags & READ_ONLY_STENCIL != 0 && !texture::has_stencil(format))
            {
                return None;
            }
            (format, mip, flags)
        }
    };
    let support = if depth {
        D3D12_FORMAT_SUPPORT1_DEPTH_STENCIL
    } else {
        D3D12_FORMAT_SUPPORT1_RENDER_TARGET
    };
    texture::supports(device, format, support).then_some(TargetPlan { mip, read_only })
}

unsafe fn create_target(
    parent: *mut Device,
    object: *const c_void,
    desc: *const TargetWords,
    handle: usize,
    depth: bool,
) -> Option<()> {
    let device = unsafe { &*parent };
    let id = unsafe { resource::generation(object, parent) }?;
    let words = if desc.is_null() {
        None
    } else {
        Some(unsafe { read_target_words(desc, depth) }?)
    };
    if id == 0 {
        words?;
    } else {
        plan_target(device, &device.views.source(id)?, words, depth)?;
    }
    let shape = if depth {
        Shape::Depth(words)
    } else {
        Shape::Target(words)
    };
    let record = device.views.record(id, shape)?;
    let kind = if depth {
        DEPTH_STENCILS
    } else {
        RENDER_TARGETS
    };
    device.descriptors.write_target(handle, kind, record)
}

pub(super) unsafe extern "system" fn create_rtv(
    parent: *mut Device,
    object: *const c_void,
    desc: *const TargetWords,
    handle: usize,
) {
    if unsafe { create_target(parent, object, desc, handle, false) }.is_none() {
        unsupported_slot::<DEVICE, 20>()
    }
}

pub(super) unsafe extern "system" fn create_dsv(
    parent: *mut Device,
    object: *const c_void,
    desc: *const TargetWords,
    handle: usize,
) {
    if unsafe { create_target(parent, object, desc, handle, true) }.is_none() {
        unsupported_slot::<DEVICE, 21>()
    }
}

pub(super) fn host_target(device: &Device, handle: usize, depth: bool) -> Option<HostTarget> {
    let kind = if depth {
        DEPTH_STENCILS
    } else {
        RENDER_TARGETS
    };
    let record = device.descriptors.read_target(handle, kind)?;
    let (source, shape) = device.views.resolve(record)?;
    let words = match (shape, depth) {
        (Shape::Target(words), false) | (Shape::Depth(words), true) => words,
        _ => return None,
    };
    let source = source?;
    let plan = plan_target(device, &source, words, depth)?;
    let Backing::Committed(resource) = source.backing else {
        return None;
    };
    let heap_desc = D3D12_DESCRIPTOR_HEAP_DESC {
        Type: if depth {
            D3D12_DESCRIPTOR_HEAP_TYPE_DSV
        } else {
            D3D12_DESCRIPTOR_HEAP_TYPE_RTV
        },
        NumDescriptors: 1,
        Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
        NodeMask: 1,
    };
    let heap: ID3D12DescriptorHeap =
        unsafe { device.host.CreateDescriptorHeap(&heap_desc) }.ok()?;
    let at = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
    unsafe {
        match (words, depth) {
            (None, false) => device.host.CreateRenderTargetView(&resource, None, at),
            (None, true) => device.host.CreateDepthStencilView(&resource, None, at),
            (Some(words), false) => {
                let mut view = (&raw const words)
                    .cast::<D3D12_RENDER_TARGET_VIEW_DESC>()
                    .read_unaligned();
                view.Format = texture::view_format(source.desc.Format, view.Format)?;
                device
                    .host
                    .CreateRenderTargetView(&resource, Some(&view), at)
            }
            (Some(words), true) => {
                let mut view = (&raw const words)
                    .cast::<D3D12_DEPTH_STENCIL_VIEW_DESC>()
                    .read_unaligned();
                view.Format = texture::depth_format(source.desc.Format, view.Format)?;
                device
                    .host
                    .CreateDepthStencilView(&resource, Some(&view), at)
            }
        }
    }
    let extent = [
        (source.desc.Width as u32 >> plan.mip).max(1),
        (source.desc.Height >> plan.mip).max(1),
    ];
    Some(HostTarget {
        heap,
        handle: at,
        resource,
        extent,
        read_only: plan.read_only,
        stencil: depth && texture::has_stencil(source.desc.Format),
    })
}
