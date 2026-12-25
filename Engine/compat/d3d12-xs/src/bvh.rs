use std::{
    cell::RefCell,
    ffi::c_void,
    mem::ManuallyDrop,
    ptr,
    sync::{Arc, Mutex, OnceLock},
};

use sxng_raytracing::{
    Error,
    build::{AddressSpace, Build, INSTANCE_SIZE, Level},
    capability::{Feature, Support, Tier},
    host::{self, Copy as CopyOperation, Target},
    registry::{Allocation, Holds, Registry},
    rewrite::{self, Rewrite, Rewriter},
};
use windows::{
    Win32::Graphics::{Direct3D12::*, Dxgi::Common::DXGI_SAMPLE_DESC},
    core::Interface,
};
use windows_sys::Win32::Foundation::{E_FAIL, E_INVALIDARG, S_OK};

use super::{
    command_list::{self, DxrRecording},
    device::{Device, DeviceRef},
    object::{BVH, unsupported_slot},
    resource,
};

const MAX_BATCH: u32 = 4096;
const MAX_POSTBUILD: u32 = 32;

struct Builder {
    parent: DeviceRef,
}

pub(super) struct Raytracing {
    native: Option<ID3D12Device5>,
    support: Support,
    registry: Mutex<Registry<ID3D12Resource>>,
    rewriter: OnceLock<Result<Rewriter, Error>>,
}

impl Raytracing {
    fn new(device: &Device) -> Self {
        let native = device.host.cast().ok();
        let support = native
            .as_ref()
            .map_or(Support { tier: Tier::None }, host::support);
        Self {
            native,
            support,
            registry: Mutex::new(Registry::default()),
            rewriter: OnceLock::new(),
        }
    }

    fn device(&self) -> Result<&ID3D12Device5, Error> {
        self.support.require(Feature::Structures)?;
        self.native
            .as_ref()
            .ok_or(Error::Unsupported("ray tracing device"))
    }
}

impl Builder {
    fn context(&self) -> (&Device, &Raytracing) {
        let device = unsafe { &*self.parent.as_ptr() };
        (device, device.bvh.get_or_init(|| Raytracing::new(device)))
    }
}

unsafe fn builder<'a>(this: *mut *mut Builder) -> Option<&'a Builder> {
    if this.is_null() || !this.is_aligned() {
        return None;
    }
    unsafe { this.read().as_ref() }
}

#[unsafe(export_name = "SxngBvhConstruct")]
unsafe extern "system" fn construct(this: *mut *mut Builder, device: *mut Device) -> *mut c_void {
    if this.is_null() || !this.is_aligned() {
        unsupported_slot::<BVH, 0>();
    }
    let Some(parent) = (unsafe { DeviceRef::acquire(device) }) else {
        unsupported_slot::<BVH, 0>();
    };
    unsafe { this.write(Box::into_raw(Box::new(Builder { parent }))) };
    this.cast()
}

#[unsafe(export_name = "SxngBvhDestroy")]
unsafe extern "system" fn destroy(this: *mut *mut Builder) {
    if this.is_null() || !this.is_aligned() {
        unsupported_slot::<BVH, 1>();
    }
    let builder = unsafe { this.replace(ptr::null_mut()) };
    if !builder.is_null() {
        drop(unsafe { Box::from_raw(builder) });
    }
}

#[unsafe(export_name = "SxngBvhSetMortonCodes")]
unsafe extern "system" fn set_morton_codes(this: *mut *mut Builder, enabled: u8) {
    if enabled > 1 || unsafe { builder(this) }.is_none() {
        unsupported_slot::<BVH, 10>();
    }
}

#[unsafe(export_name = "SxngBvhPrebuild")]
unsafe extern "system" fn prebuild(
    this: *mut *mut Builder,
    inputs: *const D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
    stream: *const c_void,
    out: *mut D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO,
) {
    if out.is_null() || !out.is_aligned() {
        unsupported_slot::<BVH, 6>();
    }
    unsafe { out.write(D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default()) };
    let Some(builder) = (unsafe { builder(this) }) else {
        unsupported_slot::<BVH, 6>();
    };
    let (_, context) = builder.context();
    let Ok(native) = context.device() else {
        return;
    };
    if !stream.is_null() {
        unsupported_slot::<BVH, 6>();
    }
    let Ok(build) = (unsafe { host::read_inputs(inputs) }) else {
        unsupported_slot::<BVH, 6>();
    };
    let Ok(sizes) = host::prebuild(native, &context.support, &build) else {
        unsupported_slot::<BVH, 6>();
    };
    unsafe {
        out.write(D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO {
            ResultDataMaxSizeInBytes: sizes.result,
            ScratchDataSizeInBytes: sizes.scratch,
            UpdateScratchDataSizeInBytes: sizes.update_scratch,
        })
    };
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BatchDesc {
    destination: u64,
    inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
    source: u64,
    scratch: u64,
    post_count: u32,
    reserved: u32,
    post: *const D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC,
    tail: [u64; 2],
}

const _: () = {
    assert!(size_of::<BatchDesc>() == 80);
    assert!(std::mem::offset_of!(BatchDesc, inputs) == 8);
    assert!(std::mem::offset_of!(BatchDesc, post) == 56);
    assert!(size_of::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC>() == 48);
};

struct Request {
    destination: u64,
    source: u64,
    build: Build,
    post: Vec<D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC>,
}

unsafe fn requests<T: Copy>(
    data: *const T,
    count: u32,
    parse: impl Fn(T) -> Result<Request, Error>,
) -> Result<Vec<Request>, Error> {
    if count > MAX_BATCH || (count != 0 && data.is_null()) {
        return Err(Error::Invalid("builder batch"));
    }
    (0..count)
        .map(|index| parse(unsafe { data.add(index as usize).read_unaligned() }))
        .collect()
}

unsafe fn read_batch(desc: BatchDesc) -> Result<Request, Error> {
    if desc.post_count > MAX_POSTBUILD || (desc.post_count != 0 && desc.post.is_null()) {
        return Err(Error::Invalid("postbuild requests"));
    }
    let post = (0..desc.post_count)
        .map(|index| unsafe { desc.post.add(index as usize).read_unaligned() })
        .collect();
    Ok(Request {
        destination: desc.destination,
        source: desc.source,
        build: unsafe { host::read_inputs(&desc.inputs) }?,
        post,
    })
}

#[unsafe(export_name = "SxngBvhBuild")]
unsafe extern "system" fn build(
    this: *mut *mut Builder,
    list: *const c_void,
    count: u32,
    descriptions: *const BatchDesc,
) {
    let Some(builder) = (unsafe { builder(this) }) else {
        unsupported_slot::<BVH, 3>();
    };
    let result = unsafe { requests(descriptions, count, |desc| read_batch(desc)) }
        .and_then(|requests| record(builder, list, requests));
    if result.is_err() {
        unsupported_slot::<BVH, 3>();
    }
}

#[unsafe(export_name = "SxngBvhRehydrate")]
unsafe extern "system" fn rehydrate(
    this: *mut *mut Builder,
    list: *const c_void,
    count: u32,
    descriptions: *const D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC,
    _sources: *const u64,
) -> i32 {
    let Some(builder) = (unsafe { builder(this) }) else {
        return E_INVALIDARG;
    };
    let parsed = unsafe {
        requests(descriptions, count, |desc| {
            Ok(Request {
                destination: desc.DestAccelerationStructureData,
                source: desc.SourceAccelerationStructureData,
                build: host::read_inputs(&desc.Inputs)?,
                post: Vec::new(),
            })
        })
    };
    parsed
        .and_then(|requests| record(builder, list, requests))
        .map_or_else(|error| error.hresult(), |()| S_OK)
}

fn record(builder: &Builder, list: *const c_void, requests: Vec<Request>) -> Result<(), Error> {
    let (device, context) = builder.context();
    let native = context.device()?;
    for request in &requests {
        request.build.validate(&context.support)?;
        if request.destination == 0
            || !request
                .destination
                .is_multiple_of(sxng_raytracing::build::STRUCTURE_ALIGNMENT)
            || request.build.is_update() == (request.source == 0)
        {
            return Err(Error::Invalid("builder destination or update source"));
        }
    }
    unsafe {
        command_list::record_dxr(list, builder.parent.as_ptr(), |work| {
            let mut registry = context.registry.lock().map_err(|_| E_FAIL)?;
            let mut inactive = None;
            for request in requests {
                record_one(
                    device,
                    context,
                    native,
                    work,
                    &mut registry,
                    &mut inactive,
                    request,
                )
                .map_err(|error| error.hresult())?;
            }
            Ok(())
        })
    }
    .map_err(Error::Host)
}

type Structures = Registry<ID3D12Resource>;

pub(super) fn release_buffer(device: &Device, guest: u64, bytes: u64) {
    if let Some(context) = device.bvh.get()
        && let Ok(mut registry) = context.registry.lock()
    {
        registry.release_range(guest, bytes);
    }
}

pub(super) fn structure_view(
    device: &Device,
    address: u64,
) -> Option<(u64, Holds<ID3D12Resource>)> {
    let registry = device.bvh.get()?.registry.lock().ok()?;
    let structure = registry.structure(address)?;
    if structure.kind != sxng_raytracing::build::Kind::Top {
        return None;
    }
    Some((structure.host, registry.holds_of(address).ok()?))
}

struct GeometrySpace<'a, 'list> {
    device: &'a Device,
    work: RefCell<&'a mut DxrRecording<'list>>,
}

impl AddressSpace for GeometrySpace<'_, '_> {
    fn translate(&self, address: u64, length: u64) -> Option<u64> {
        translate(self.device, &mut self.work.borrow_mut(), address, length).ok()
    }
}

fn translate(
    device: &Device,
    work: &mut DxrRecording<'_>,
    address: u64,
    length: u64,
) -> Result<u64, Error> {
    if let Some(buffer) = device.views.buffer_at(address, length) {
        work.hold(&buffer).map_err(Error::Host)?;
        return Ok(address);
    }
    let (guest, length) = address
        .try_into()
        .ok()
        .zip(length.try_into().ok())
        .filter(|&(guest, bytes)| bytes != 0 && resource::graphics_range(guest, bytes))
        .ok_or(Error::Unmapped {
            field: "builder input",
            address,
        })?;
    work.stage(device, guest, length).map_err(Error::Host)
}

fn valid_destination(device: &Device, guest: u64, size: u64) -> bool {
    device.views.buffer_at(guest, size).is_some()
        || guest
            .try_into()
            .ok()
            .zip(size.try_into().ok())
            .is_some_and(|(address, bytes)| resource::graphics_range(address, bytes))
}

fn place(
    device: &Device,
    native: &ID3D12Device5,
    registry: &mut Structures,
    guest: u64,
    size: u64,
) -> Result<(), Error> {
    if !valid_destination(device, guest, size) {
        return Err(Error::Unmapped {
            field: "builder destination",
            address: guest,
        });
    }
    match registry.place(guest, size) {
        Ok(_) => Ok(()),
        Err(Error::Unmapped { .. }) => {
            let (buffer, host) = host::structure_buffer(native, size)?;
            registry.add_block(guest, size, host, buffer)?;
            Ok(())
        }
        Err(other) => Err(other),
    }
}

fn temporary(
    device: &Device,
    size: u64,
    heap: D3D12_HEAP_TYPE,
    flags: D3D12_RESOURCE_FLAGS,
    state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource, Error> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    resource::committed_native(device, &resource::heap_properties(heap), &desc, state, None)
        .map_err(Error::Host)
}

fn scratch(device: &Device, size: u64) -> Result<ID3D12Resource, Error> {
    temporary(
        device,
        size.max(256),
        D3D12_HEAP_TYPE_DEFAULT,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    )
}

fn upload(device: &Device, bytes: &[u8]) -> Result<ID3D12Resource, Error> {
    let resource = temporary(
        device,
        bytes.len() as u64,
        D3D12_HEAP_TYPE_UPLOAD,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let mut mapped = ptr::null_mut();
    unsafe { resource.Map(0, Some(&D3D12_RANGE::default()), Some(&mut mapped)) }
        .map_err(|error| Error::Host(error.code().0))?;
    if mapped.is_null() {
        unsafe { resource.Unmap(0, Some(&D3D12_RANGE::default())) };
        return Err(Error::Host(E_FAIL));
    }
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.cast(), bytes.len());
        resource.Unmap(
            0,
            Some(&D3D12_RANGE {
                Begin: 0,
                End: bytes.len(),
            }),
        );
    }
    Ok(resource)
}

fn rewrite_top(
    device: &Device,
    context: &Raytracing,
    work: &mut DxrRecording<'_>,
    registry: &Structures,
    inactive: &mut Option<Arc<Allocation<ID3D12Resource>>>,
    count: u32,
    source: u64,
) -> Result<(u64, Holds<ID3D12Resource>), Error> {
    if count == 0 {
        return Ok((0, Vec::new()));
    }
    let source = translate(device, work, source, u64::from(count) * INSTANCE_SIZE)?;
    let rewriter = context
        .rewriter
        .get_or_init(|| Rewriter::new(context.device()?, &context.support));
    let rewriter = rewriter.as_ref().map_err(|error| *error)?;
    let inactive = match inactive {
        Some(block) => block.clone(),
        entry @ None => {
            let created =
                host::inactive_structure(context.device()?, &work.native, &context.support)?;
            let block = Arc::new(Allocation {
                guest: 0,
                size: 0,
                host: created.address,
                buffer: created.resource().clone(),
            });
            work.hold_inactive(created).map_err(Error::Host)?;
            *entry = Some(block.clone());
            block
        }
    };
    let (table, mut holds) = registry.bottom_table();
    let fallback = inactive.host;
    holds.push(inactive);
    let uploaded = if table.is_empty() {
        None
    } else {
        Some(upload(device, &rewrite::table_bytes(&table))?)
    };
    let table_address = if let Some(resource) = &uploaded {
        work.hold(resource).map_err(Error::Host)?;
        unsafe { resource.GetGPUVirtualAddress() }
    } else {
        0
    };
    let destination = scratch(device, u64::from(count) * INSTANCE_SIZE)?;
    work.hold(&destination).map_err(Error::Host)?;
    let address = unsafe { destination.GetGPUVirtualAddress() };
    rewriter.record(
        &work.native,
        Rewrite {
            table: table_address,
            entries: table
                .len()
                .try_into()
                .map_err(|_| Error::Invalid("bottom level count"))?,
            source,
            destination: address,
            count,
            inactive: fallback,
        },
    )?;
    let mut transition = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(destination)),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                StateAfter: D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            }),
        },
    };
    unsafe {
        work.native
            .ResourceBarrier(std::slice::from_ref(&transition));
        let recorded = &mut *transition.Anonymous.Transition;
        ManuallyDrop::drop(&mut recorded.pResource);
    }
    Ok((address, holds))
}

fn record_one(
    device: &Device,
    context: &Raytracing,
    native: &ID3D12Device5,
    work: &mut DxrRecording<'_>,
    registry: &mut Structures,
    inactive: &mut Option<Arc<Allocation<ID3D12Resource>>>,
    request: Request,
) -> Result<(), Error> {
    let sizes = host::prebuild(native, &context.support, &request.build)?;
    if sizes.result == 0 {
        return Err(Error::Invalid("host acceleration structure size"));
    }
    let source = if request.build.is_update() {
        let previous = registry
            .structure(request.source)
            .ok_or(Error::NoStructure {
                address: request.source,
            })?;
        for allocation in registry.holds_of(request.source)? {
            work.hold(&allocation.buffer).map_err(Error::Host)?;
        }
        Some((previous.host, previous.size))
    } else {
        None
    };
    let size = source.map_or(sizes.result, |(_, size)| size);
    let mut postbuild = Vec::new();
    for post in request.post {
        if post.InfoType != D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_COMPACTED_SIZE
            || !post.DestBuffer.is_multiple_of(host::POSTBUILD_ALIGNMENT)
            || request.build.flags & sxng_raytracing::build::flags::ALLOW_COMPACTION == 0
        {
            return Err(Error::Unsupported("builder postbuild request"));
        }
        let buffer = device
            .views
            .buffer_at(post.DestBuffer, host::POSTBUILD_ALIGNMENT)
            .ok_or(Error::Unmapped {
                field: "postbuild buffer",
                address: post.DestBuffer,
            })?;
        work.hold(&buffer).map_err(Error::Host)?;
        postbuild.push(post.DestBuffer);
    }
    let (resolved, holds) = match request.build.level {
        Level::Bottom(_) => {
            let resolved = request.build.resolve(&GeometrySpace {
                device,
                work: RefCell::new(work),
            })?;
            (resolved, Vec::new())
        }
        Level::Top { count, instances } => {
            let (address, holds) =
                rewrite_top(device, context, work, registry, inactive, count, instances)?;
            (request.build.with_instances(address), holds)
        }
    };
    let scratch = scratch(
        device,
        source.map_or(sizes.scratch, |_| sizes.update_scratch),
    )?;
    work.hold(&scratch).map_err(Error::Host)?;
    place(device, native, registry, request.destination, size)?;
    let (block, _) = registry.place(request.destination, size)?;
    work.hold(&block.buffer).map_err(Error::Host)?;
    for allocation in &holds {
        work.hold(&allocation.buffer).map_err(Error::Host)?;
    }
    let destination = registry.record(
        request.destination,
        request.build.kind(),
        request.build.flags,
        size,
        source.map(|_| request.source),
        holds,
    )?;
    host::record_build(
        &work.native,
        &context.support,
        &resolved,
        Target {
            destination,
            source: source.map_or(0, |(address, _)| address),
            scratch: unsafe { scratch.GetGPUVirtualAddress() },
        },
    )?;
    for address in postbuild {
        host::record_compacted_sizes(&work.native, &context.support, address, &[destination])?;
    }
    Ok(())
}

#[unsafe(export_name = "SxngBvhCopy")]
unsafe extern "system" fn copy(
    this: *mut *mut Builder,
    list: *const c_void,
    destination: u64,
    source: u64,
    mode: i32,
) {
    let Some(builder) = (unsafe { builder(this) }) else {
        unsupported_slot::<BVH, 4>();
    };
    if mode != D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_CLONE.0 {
        unsupported_slot::<BVH, 4>();
    }
    let (device, context) = builder.context();
    let Ok(native) = context.device() else {
        unsupported_slot::<BVH, 4>();
    };
    let result = unsafe {
        command_list::record_dxr(list, builder.parent.as_ptr(), |work| {
            let mut registry = context.registry.lock().map_err(|_| E_FAIL)?;
            let size = registry.structure(source).ok_or(E_INVALIDARG)?.size;
            place(device, native, &mut registry, destination, size)
                .map_err(|error| error.hresult())?;
            let (block, _) = registry
                .place(destination, size)
                .map_err(|error| error.hresult())?;
            work.hold(&block.buffer)?;
            for allocation in registry.holds_of(source).map_err(|error| error.hresult())? {
                work.hold(&allocation.buffer)?;
            }
            let (from, to) = registry
                .copy(source, destination, size)
                .map_err(|error| error.hresult())?;
            host::record_copy(
                &work.native,
                &context.support,
                to,
                from,
                CopyOperation::Clone,
            )
            .map_err(|error| error.hresult())
        })
    };
    if result.is_err() {
        unsupported_slot::<BVH, 4>();
    }
}
