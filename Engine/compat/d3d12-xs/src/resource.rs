use std::{ffi::c_void, num::NonZeroU64, ptr, sync::Arc};

use windows::{
    Win32::Graphics::Direct3D12::{
        D3D12_BARRIER_LAYOUT, D3D12_BARRIER_LAYOUT_COMMON, D3D12_BARRIER_LAYOUT_SHADER_RESOURCE,
        D3D12_BARRIER_LAYOUT_UNDEFINED, D3D12_CLEAR_VALUE, D3D12_FORMAT_SUPPORT1_TEXTURE2D,
        D3D12_HEAP_FLAG_ALLOW_DISPLAY, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_FLAGS,
        D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_READBACK,
        D3D12_HEAP_TYPE_UPLOAD, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RANGE,
        D3D12_RESOURCE_DESC, D3D12_RESOURCE_DESC1, D3D12_RESOURCE_DIMENSION_BUFFER,
        D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_RESOURCE_DIMENSION_TEXTURE3D,
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_FLAGS,
        D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_STATE_INDEX_BUFFER,
        D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER,
        D3D12_RESOURCE_STATES, D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ID3D12Device, ID3D12Resource,
    },
    Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_SAMPLER_FEEDBACK_MIN_MIP_OPAQUE,
        DXGI_FORMAT_SAMPLER_FEEDBACK_MIP_REGION_USED_OPAQUE,
    },
    core::PCWSTR,
};
use windows_sys::{
    Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, S_OK},
    core::GUID,
};

use super::{
    allocation,
    device::{Device, DeviceRef},
    display_budget::Reservation,
    display_memory::GuestDisplayMemory,
    object::{
        DEVICE, Header, RESOURCE, Vtable, pageable_interface, unsupported_slot, unsupported_slots,
    },
    texture,
    writeback::AddressBuffer,
};

const RESOURCE_IID: GUID = GUID::from_u128(0x696442be_a72e_4059_bc79_5b5c98040fad);
const XBOX_BUFFER_FLAGS: i32 = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 | 0x0002_0000;

#[link(name = "xmem", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngValidateGraphicsRange(address: usize, bytes: usize, mapped_only: i32) -> i32;
    fn SxngValidateGraphicsReadRange(address: usize, bytes: usize) -> i32;
    fn SxngValidateGraphicsMapRange(address: usize, bytes: usize) -> i32;
}

#[derive(Clone)]
pub(super) enum Backing {
    Committed(ID3D12Resource),
    Address(Arc<AddressBuffer>),
    SampledTexture(NonZeroU64),
}

#[repr(C)]
struct Resource {
    object: Header<32>,
    generation: u32,
    backing: Backing,
    desc: D3D12_RESOURCE_DESC,
    heap: D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    address_binding: AddressBinding,
    parent: DeviceRef,
}

enum AddressBinding {
    None,
    HostDisplay(u64),
    GuestDisplay(GuestDisplayMemory),
    Texture(NonZeroU64),
}

enum PendingBinding<'a> {
    None,
    HostDisplay(Reservation<'a>),
    GuestDisplay(GuestDisplayMemory),
    Texture(NonZeroU64),
}

impl PendingBinding<'_> {
    fn publish(self) -> AddressBinding {
        match self {
            Self::None => AddressBinding::None,
            Self::HostDisplay(reservation) => AddressBinding::HostDisplay(reservation.commit()),
            Self::GuestDisplay(backing) => AddressBinding::GuestDisplay(backing),
            Self::Texture(address) => AddressBinding::Texture(address),
        }
    }
}

impl Drop for Resource {
    fn drop(&mut self) {
        let device = unsafe { &*self.parent.as_ptr() };
        if self.desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER
            && let Backing::Committed(buffer) = &self.backing
        {
            super::bvh::release_buffer(
                device,
                unsafe { buffer.GetGPUVirtualAddress() },
                self.desc.Width,
            );
        }
        device.views.remove(self.generation);
        if let AddressBinding::HostDisplay(bytes) = self.address_binding {
            device.display_budget.release(bytes);
        }
    }
}

pub(super) unsafe fn generation(object: *const c_void, parent: *mut Device) -> Option<u32> {
    if object.is_null() {
        return Some(0);
    }
    unsafe { acquire(object, parent) }.map(|resource| resource.generation)
}

pub(super) fn graphics_readable_range(address: usize, bytes: usize) -> bool {
    unsafe { SxngValidateGraphicsReadRange(address, bytes) == S_OK }
}

pub(super) fn graphics_range(address: usize, bytes: usize) -> bool {
    unsafe { SxngValidateGraphicsRange(address, bytes, 0) == S_OK }
}

pub(super) unsafe fn transition_target<'a>(
    object: *const c_void,
    parent: *mut Device,
    subresource: u32,
    states: [i32; 2],
) -> Option<&'a ID3D12Resource> {
    let resource = unsafe { acquire(object, parent) }?;
    let count = if resource.is_buffer() {
        1
    } else {
        texture::subresource_count(&resource.desc)
    };
    if resource.heap.Type != D3D12_HEAP_TYPE_DEFAULT
        || !(subresource == u32::MAX || subresource < count)
        || !states.iter().all(|&state| {
            texture::state_allowed(resource.desc.Flags, state)
                || resource.is_buffer()
                    && matches!(
                        D3D12_RESOURCE_STATES(state),
                        D3D12_RESOURCE_STATE_INDEX_BUFFER
                            | D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT
                            | D3D12_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER
                    )
        })
    {
        return None;
    }
    match &resource.backing {
        Backing::Committed(host) => Some(host),
        Backing::Address(_) | Backing::SampledTexture(_) => None,
    }
}

pub(super) unsafe fn uav_target<'a>(
    object: *const c_void,
    parent: *mut Device,
) -> Option<&'a ID3D12Resource> {
    let resource = unsafe { acquire(object, parent) }?;
    if resource.heap.Type != D3D12_HEAP_TYPE_DEFAULT
        || !resource
            .desc
            .Flags
            .contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
    {
        return None;
    }
    match &resource.backing {
        Backing::Committed(host) => Some(host),
        Backing::Address(_) | Backing::SampledTexture(_) => None,
    }
}

pub(super) unsafe fn copy_texture<'a>(
    object: *const c_void,
    parent: *mut Device,
) -> Option<(&'a ID3D12Resource, &'a D3D12_RESOURCE_DESC)> {
    let resource = unsafe { acquire(object, parent) }?;
    match &resource.backing {
        Backing::Committed(host) if !resource.is_buffer() => Some((host, &resource.desc)),
        _ => None,
    }
}

impl Resource {
    fn is_buffer(&self) -> bool {
        self.desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER
    }
}

const _: () = {
    assert!(std::mem::offset_of!(Resource, object) == 0);
    assert!(size_of::<D3D12_RESOURCE_DESC>() == 56);
    assert!(std::mem::offset_of!(D3D12_RESOURCE_DESC, Width) == 0x10);
    assert!(size_of::<D3D12_HEAP_PROPERTIES>() == 20);
    assert!(size_of::<D3D12_RESOURCE_DESC1>() == 64);
    assert!(std::mem::offset_of!(D3D12_RESOURCE_DESC1, SamplerFeedbackMipRegion) == 52);
};

static VTABLE: Vtable<32> = {
    let mut slots = unsupported_slots![RESOURCE;
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
        24, 25, 26, 27, 28, 29, 30, 31,
    ];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[6] = rename as *const ();
    slots[7] = get_device as *const ();
    slots[8] = map as *const ();
    slots[9] = unmap as *const ();
    slots[10] = get_desc as *const ();
    slots[11] = gpu_address as *const ();
    slots[14] = get_heap_properties as *const ();
    Vtable(slots)
};

pub(super) unsafe extern "system" fn copyable_footprints(
    this: *const Device,
    desc: *const D3D12_RESOURCE_DESC,
    first: u32,
    count: u32,
    base: u64,
    layouts: *mut D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    rows: *mut u32,
    row_sizes: *mut u64,
    total: *mut u64,
) {
    if !(desc.is_aligned()
        && layouts.is_aligned()
        && rows.is_aligned()
        && row_sizes.is_aligned()
        && total.is_aligned())
    {
        unsupported_slot::<DEVICE, 38>();
    }
    match unsafe { desc.as_ref() } {
        Some(desc) => unsafe {
            (*this).host.GetCopyableFootprints(
                &texture::copy_desc(*desc),
                first,
                count,
                base,
                (!layouts.is_null()).then_some(layouts),
                (!rows.is_null()).then_some(rows),
                (!row_sizes.is_null()).then_some(row_sizes),
                (!total.is_null()).then_some(total),
            )
        },
        None => {
            if let Some(total) = unsafe { total.as_mut() } {
                *total = u64::MAX;
            }
        }
    }
}

unsafe fn validate_request(iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() {
        return E_INVALIDARG;
    }
    if !pageable_interface(unsafe { &*iid }, RESOURCE_IID) {
        return E_NOINTERFACE;
    }
    S_OK
}

pub(super) unsafe extern "system" fn create_committed(
    parent: *mut Device,
    heap: *const D3D12_HEAP_PROPERTIES,
    heap_flags: i32,
    desc: *const D3D12_RESOURCE_DESC,
    state: i32,
    clear: *const c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_request(iid, out) };
    if result != S_OK {
        return result;
    }
    let clear = clear.cast::<D3D12_CLEAR_VALUE>();
    if heap.is_null()
        || !heap.is_aligned()
        || desc.is_null()
        || !desc.is_aligned()
        || !clear.is_aligned()
    {
        return E_INVALIDARG;
    }
    if heap_flags != D3D12_HEAP_FLAG_NONE.0
        || unsafe { (*desc).Flags.0 } & texture::GUEST_TEXTURE_PLACEMENT_HINTS != 0
    {
        return E_NOTIMPL;
    }
    unsafe {
        create_committed_resource(
            parent,
            &*heap,
            *desc,
            D3D12_RESOURCE_STATES(state),
            clear.as_ref(),
            D3D12_HEAP_FLAG_NONE,
            out,
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) unsafe extern "system" fn create_committed3(
    parent: *mut Device,
    heap: *const D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    desc: *const D3D12_RESOURCE_DESC1,
    layout: D3D12_BARRIER_LAYOUT,
    clear: *const D3D12_CLEAR_VALUE,
    protected_session: *const c_void,
    castable_count: u32,
    castable_formats: *const u32,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_request(iid, out) };
    if result != S_OK {
        return result;
    }
    if heap.is_null()
        || !heap.is_aligned()
        || desc.is_null()
        || !clear.is_aligned()
        || (castable_count != 0 && castable_formats.is_null())
    {
        return E_INVALIDARG;
    }
    if !protected_session.is_null() || castable_count != 0 {
        return E_NOTIMPL;
    }
    let heap = unsafe { &*heap };
    let desc = unsafe { desc.read_unaligned() };
    if desc.SamplerFeedbackMipRegion.Width != 0
        || desc.SamplerFeedbackMipRegion.Height != 0
        || desc.SamplerFeedbackMipRegion.Depth != 0
        || matches!(
            desc.Format,
            DXGI_FORMAT_SAMPLER_FEEDBACK_MIN_MIP_OPAQUE
                | DXGI_FORMAT_SAMPLER_FEEDBACK_MIP_REGION_USED_OPAQUE
        )
    {
        return E_NOTIMPL;
    }
    if heap_flags != D3D12_HEAP_FLAG_NONE && heap_flags != D3D12_HEAP_FLAG_ALLOW_DISPLAY {
        return E_NOTIMPL;
    }
    if heap_flags == D3D12_HEAP_FLAG_ALLOW_DISPLAY
        && (heap.Type != D3D12_HEAP_TYPE_DEFAULT
            || desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
            || desc.Alignment != 0
            || !matches!(desc.DepthOrArraySize, 1 | 2)
            || desc.MipLevels != 1)
    {
        return E_INVALIDARG;
    }
    let state = if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        if layout != D3D12_BARRIER_LAYOUT_UNDEFINED && layout != D3D12_BARRIER_LAYOUT_COMMON {
            return E_INVALIDARG;
        }
        let Some(state) = committed_buffer_state(heap.Type) else {
            return E_NOTIMPL;
        };
        state
    } else {
        let Some(state) = texture::state_for_layout(layout) else {
            return E_NOTIMPL;
        };
        state
    };
    unsafe {
        create_committed_resource(
            parent,
            heap,
            base_descriptor(&desc),
            state,
            clear.as_ref(),
            heap_flags,
            out,
        )
    }
}

unsafe fn create_committed_resource(
    parent: *mut Device,
    heap: &D3D12_HEAP_PROPERTIES,
    desc: D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
    heap_flags: D3D12_HEAP_FLAGS,
    out: *mut *mut c_void,
) -> i32 {
    let device = unsafe { &*parent };
    let mut guest_desc = desc;
    let mut host_desc = desc;
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D {
        host_desc.Flags.0 &= !texture::GUEST_TEXTURE_PLACEMENT_HINTS;
        if let Err(error) = texture::validate(device, heap.Type, &host_desc, state.0, clear) {
            return error;
        }
    } else {
        if desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER
            || (desc.Flags != D3D12_RESOURCE_FLAG_NONE
                && !(heap.Type == D3D12_HEAP_TYPE_DEFAULT
                    && desc.Flags == D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS))
            || clear.is_some()
        {
            return E_NOTIMPL;
        }
        let Some(required_state) = committed_buffer_state(heap.Type) else {
            return E_NOTIMPL;
        };
        if state != required_state || desc.Width == 0 {
            return E_INVALIDARG;
        }
    }
    let mut display = PendingBinding::None;
    if heap_flags == D3D12_HEAP_FLAG_ALLOW_DISPLAY {
        let footprint = allocation::footprint(&guest_desc);
        display = match GuestDisplayMemory::allocate(footprint) {
            Ok(Some(backing)) => PendingBinding::GuestDisplay(backing),
            Ok(None) => match device
                .display_budget
                .reserve(|| footprint.map(|layout| layout.SizeInBytes))
            {
                Ok(Some(reservation)) => PendingBinding::HostDisplay(reservation),
                Ok(None) => PendingBinding::None,
                Err(error) => return error,
            },
            Err(error) => return error,
        };
    }
    let host = match committed_native(device, heap, &host_desc, state, clear) {
        Ok(host) => host,
        Err(error) => return error,
    };
    guest_desc.MipLevels = unsafe { host.GetDesc() }.MipLevels;
    unsafe {
        publish(
            parent,
            guest_desc,
            *heap,
            heap_flags,
            Backing::Committed(host),
            display,
            out,
        )
    }
}

fn committed_buffer_state(heap: D3D12_HEAP_TYPE) -> Option<D3D12_RESOURCE_STATES> {
    match heap {
        D3D12_HEAP_TYPE_DEFAULT => Some(D3D12_RESOURCE_STATE_COMMON),
        D3D12_HEAP_TYPE_UPLOAD => Some(D3D12_RESOURCE_STATE_GENERIC_READ),
        D3D12_HEAP_TYPE_READBACK => Some(D3D12_RESOURCE_STATE_COPY_DEST),
        _ => None,
    }
}

pub(super) fn committed_native(
    device: &Device,
    heap: &D3D12_HEAP_PROPERTIES,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
) -> Result<ID3D12Resource, i32> {
    committed_on(&device.host, heap, desc, state, clear)
}

pub(super) fn committed_on(
    device: &ID3D12Device,
    heap: &D3D12_HEAP_PROPERTIES,
    desc: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
) -> Result<ID3D12Resource, i32> {
    let mut native: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(
            heap,
            D3D12_HEAP_FLAG_NONE,
            desc,
            state,
            clear.map(std::ptr::from_ref),
            &mut native,
        )
    }
    .map_err(|error| error.code().0)?;
    native.ok_or(E_FAIL)
}

pub(super) fn heap_properties(kind: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: kind,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    }
}

pub(super) unsafe extern "system" fn create_at_address(
    parent: *mut Device,
    address: usize,
    desc: *const D3D12_RESOURCE_DESC1,
    initial_layout: i32,
    clear: *const c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_request(iid, out) };
    if result != S_OK {
        return result;
    }
    if address == 0 || desc.is_null() || !desc.is_aligned() {
        return E_INVALIDARG;
    }
    let desc = unsafe { &*desc };
    if desc.SamplerFeedbackMipRegion.Width != 0
        || desc.SamplerFeedbackMipRegion.Height != 0
        || desc.SamplerFeedbackMipRegion.Depth != 0
    {
        return E_INVALIDARG;
    }
    if matches!(
        desc.Dimension,
        D3D12_RESOURCE_DIMENSION_TEXTURE2D | D3D12_RESOURCE_DIMENSION_TEXTURE3D
    ) {
        if !clear.cast::<D3D12_CLEAR_VALUE>().is_aligned() {
            return E_INVALIDARG;
        }
        return unsafe {
            create_texture_at_address(
                parent,
                address,
                base_descriptor(desc),
                initial_layout,
                clear.cast::<D3D12_CLEAR_VALUE>().as_ref(),
                out,
            )
        };
    }
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_BUFFER
        || desc.Flags.0 & !XBOX_BUFFER_FLAGS != 0
        || ![
            D3D12_BARRIER_LAYOUT_COMMON.0,
            D3D12_BARRIER_LAYOUT_UNDEFINED.0,
        ]
        .contains(&initial_layout)
        || !clear.is_null()
    {
        return E_NOTIMPL;
    }
    if !matches!(desc.Alignment, 0 | 65536)
        || desc.Width == 0
        || desc.Height != 1
        || desc.DepthOrArraySize != 1
        || desc.MipLevels != 1
        || desc.Format.0 != 0
        || desc.SampleDesc.Count != 1
        || desc.SampleDesc.Quality != 0
        || desc.Layout != D3D12_TEXTURE_LAYOUT_ROW_MAJOR
    {
        return E_INVALIDARG;
    }
    if !graphics_readable_range(address, desc.Width as usize) {
        return E_INVALIDARG;
    }
    let heap = heap_properties(D3D12_HEAP_TYPE_DEFAULT);
    let backing = Backing::Address(Arc::new(AddressBuffer::new(address, desc.Width)));
    unsafe {
        publish(
            parent,
            base_descriptor(desc),
            heap,
            D3D12_HEAP_FLAG_NONE,
            backing,
            PendingBinding::None,
            out,
        )
    }
}

unsafe fn create_texture_at_address(
    parent: *mut Device,
    address: usize,
    mut desc: D3D12_RESOURCE_DESC,
    initial_layout: i32,
    clear: Option<&D3D12_CLEAR_VALUE>,
    out: *mut *mut c_void,
) -> i32 {
    let device = unsafe { &*parent };
    let Some(address) = NonZeroU64::new(address as u64) else {
        return E_INVALIDARG;
    };
    let Some(state) = texture::state_for_layout(D3D12_BARRIER_LAYOUT(initial_layout)) else {
        return E_NOTIMPL;
    };
    let gpu_writable = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET
        | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL
        | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    let sampled = desc.Flags.0 & gpu_writable.0 == 0;
    if sampled
        && (initial_layout != D3D12_BARRIER_LAYOUT_SHADER_RESOURCE.0
            || desc.DepthOrArraySize != 1
            || desc.MipLevels == 0
            || desc.SampleDesc.Count != 1)
    {
        return E_NOTIMPL;
    }
    let Some(footprint) = allocation::footprint(&desc) else {
        return E_INVALIDARG;
    };
    if !address.get().is_multiple_of(footprint.Alignment)
        || !graphics_readable_range(address.get() as usize, footprint.SizeInBytes as usize)
    {
        return E_INVALIDARG;
    }
    let heap = heap_properties(D3D12_HEAP_TYPE_DEFAULT);
    let native = texture::addressed_native_desc(desc);
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D
        && native.Flags != D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS
    {
        return E_NOTIMPL;
    }
    if let Err(error) = texture::validate(device, heap.Type, &native, state.0, clear) {
        return error;
    }
    if sampled {
        let last_mip = u64::BITS - desc.Width.max(u64::from(desc.Height)).leading_zeros();
        if u32::from(desc.MipLevels) > last_mip {
            return E_INVALIDARG;
        }
        if !texture::supports(device, native.Format, D3D12_FORMAT_SUPPORT1_TEXTURE2D) {
            return E_NOTIMPL;
        }
        return unsafe {
            publish(
                parent,
                desc,
                heap,
                D3D12_HEAP_FLAG_NONE,
                Backing::SampledTexture(address),
                PendingBinding::None,
                out,
            )
        };
    }
    let host = match committed_native(device, &heap, &native, state, clear) {
        Ok(resource) => resource,
        Err(error) => return error,
    };
    desc.MipLevels = unsafe { host.GetDesc() }.MipLevels;
    unsafe {
        publish(
            parent,
            desc,
            heap,
            D3D12_HEAP_FLAG_NONE,
            Backing::Committed(host),
            PendingBinding::Texture(address),
            out,
        )
    }
}

pub(super) fn base_descriptor(desc: &D3D12_RESOURCE_DESC1) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: desc.Dimension,
        Alignment: desc.Alignment,
        Width: desc.Width,
        Height: desc.Height,
        DepthOrArraySize: desc.DepthOrArraySize,
        MipLevels: desc.MipLevels,
        Format: desc.Format,
        SampleDesc: desc.SampleDesc,
        Layout: desc.Layout,
        Flags: desc.Flags,
    }
}

unsafe fn publish(
    parent: *mut Device,
    desc: D3D12_RESOURCE_DESC,
    heap: D3D12_HEAP_PROPERTIES,
    heap_flags: D3D12_HEAP_FLAGS,
    backing: Backing,
    binding: PendingBinding<'_>,
    out: *mut *mut c_void,
) -> i32 {
    let Some(generation) = unsafe { &*parent }
        .views
        .register(&backing, &desc, heap.Type)
    else {
        return E_FAIL;
    };
    let buffer = Box::new(Resource {
        object: Header::new(&VTABLE),
        generation,
        backing,
        desc,
        heap,
        heap_flags,
        address_binding: binding.publish(),
        parent: unsafe { DeviceRef::retain(parent) },
    });
    unsafe { out.write(Box::into_raw(buffer).cast()) };
    S_OK
}

unsafe fn acquire<'a>(object: *const c_void, parent: *mut Device) -> Option<&'a Resource> {
    let table = object.cast::<*const Vtable<32>>();
    if table.is_null() || !table.is_aligned() || unsafe { table.read() } != &raw const VTABLE {
        return None;
    }
    let resource = unsafe { &*object.cast::<Resource>() };
    (resource.parent.as_ptr() == parent).then_some(resource)
}

unsafe fn buffer_for_copy<'a>(
    object: *const c_void,
    parent: *mut Device,
    offset: u64,
    bytes: u64,
) -> Option<&'a Resource> {
    let buffer = unsafe { acquire(object, parent) }?;
    let end = offset.checked_add(bytes)?;
    (buffer.is_buffer() && end <= buffer.desc.Width).then_some(buffer)
}

pub(super) unsafe fn buffer_size(object: *const c_void, parent: *mut Device) -> Option<u64> {
    let resource = unsafe { acquire(object, parent) }?;
    resource.is_buffer().then_some(resource.desc.Width)
}

pub(super) unsafe fn buffer_input(
    object: *const c_void,
    parent: *mut Device,
    offset: u64,
    bytes: u64,
) -> Option<(Backing, D3D12_RESOURCE_FLAGS)> {
    let buffer = unsafe { buffer_for_copy(object, parent, offset, bytes) }?;
    (buffer.heap.Type != D3D12_HEAP_TYPE_READBACK)
        .then(|| (buffer.backing.clone(), buffer.desc.Flags))
}

pub(super) unsafe fn copy_destination<'a>(
    object: *const c_void,
    parent: *mut Device,
    offset: u64,
    bytes: u64,
) -> Option<&'a ID3D12Resource> {
    let buffer = unsafe { buffer_for_copy(object, parent, offset, bytes) }?;
    match &buffer.backing {
        Backing::Committed(host)
            if matches!(
                buffer.heap.Type,
                D3D12_HEAP_TYPE_READBACK | D3D12_HEAP_TYPE_DEFAULT
            ) =>
        {
            Some(host)
        }
        _ => None,
    }
}

pub(super) enum CopySource<'a> {
    Native(&'a ID3D12Resource),
    Address(usize),
}

pub(super) unsafe fn copy_source<'a>(
    object: *const c_void,
    parent: *mut Device,
    offset: u64,
    bytes: u64,
) -> Option<CopySource<'a>> {
    let buffer = unsafe { buffer_for_copy(object, parent, offset, bytes) }?;
    match &buffer.backing {
        Backing::Committed(host)
            if matches!(
                buffer.heap.Type,
                D3D12_HEAP_TYPE_UPLOAD | D3D12_HEAP_TYPE_DEFAULT
            ) =>
        {
            Some(CopySource::Native(host))
        }
        Backing::Address(buffer) => Some(CopySource::Address(buffer.base() + offset as usize)),
        _ => None,
    }
}

unsafe extern "system" fn query(
    this: *mut Resource,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_request(iid, out) };
    if result != S_OK {
        return result;
    }
    unsafe {
        retain(this);
        out.write(this.cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: *const Resource) -> u32 {
    unsafe { (*this).object.retain() }
}

unsafe extern "system" fn release(this: *mut Resource) -> u32 {
    let remaining = unsafe { (*this).object.release() };
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn rename(this: *const Resource, name: *const u16) -> i32 {
    if name.is_null() {
        return E_INVALIDARG;
    }
    match &unsafe { &*this }.backing {
        Backing::Committed(host) => {
            unsafe { host.SetName(PCWSTR(name)) }.map_or_else(|error| error.code().0, |()| S_OK)
        }
        Backing::Address(_) | Backing::SampledTexture(_) => S_OK,
    }
}

unsafe extern "system" fn get_device(
    this: *const Resource,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { (*this).parent.query(iid, out) }
}

unsafe fn valid_range(range: *const D3D12_RANGE, width: u64) -> bool {
    if range.is_null() {
        return true;
    }
    if !range.is_aligned() {
        return false;
    }
    let range = unsafe { &*range };
    range.Begin <= range.End && range.End as u64 <= width
}

unsafe extern "system" fn map(
    this: *const Resource,
    subresource: u32,
    range: *const D3D12_RANGE,
    out: *mut *mut c_void,
) -> i32 {
    if !out.is_aligned() {
        return E_POINTER;
    }
    if !out.is_null() {
        unsafe { out.write(ptr::null_mut()) };
    }
    let buffer = unsafe { &*this };
    if !buffer.is_buffer() || subresource != 0 || !unsafe { valid_range(range, buffer.desc.Width) }
    {
        return E_INVALIDARG;
    }
    match &buffer.backing {
        Backing::Committed(host) => unsafe {
            host.Map(
                0,
                (!range.is_null()).then_some(range),
                (!out.is_null()).then_some(out),
            )
        }
        .map_or_else(|error| error.code().0, |()| S_OK),
        Backing::Address(address) => {
            let (start, bytes) = unsafe { range.as_ref() }
                .map_or((0, buffer.desc.Width as usize), |range| {
                    (range.Begin, range.End - range.Begin)
                });
            if bytes != 0 {
                let result = unsafe { SxngValidateGraphicsMapRange(address.base() + start, bytes) };
                if result != S_OK {
                    return result;
                }
            }
            if !out.is_null() {
                unsafe { out.write(ptr::with_exposed_provenance_mut(address.base())) };
            }
            S_OK
        }
        Backing::SampledTexture(_) => E_INVALIDARG,
    }
}

unsafe extern "system" fn unmap(
    this: *const Resource,
    subresource: u32,
    range: *const D3D12_RANGE,
) {
    let buffer = unsafe { &*this };
    if !buffer.is_buffer() || subresource != 0 || !unsafe { valid_range(range, buffer.desc.Width) }
    {
        unsupported_slot::<RESOURCE, 9>();
    }
    if let Backing::Committed(host) = &buffer.backing {
        unsafe { host.Unmap(0, (!range.is_null()).then_some(range)) };
    }
}

unsafe extern "system" fn get_desc(this: *const Resource, out: *mut D3D12_RESOURCE_DESC) {
    if !out.is_null() && out.is_aligned() {
        unsafe { out.write((*this).desc) };
    }
}

unsafe extern "system" fn gpu_address(this: *const Resource) -> u64 {
    let resource = unsafe { &*this };
    match &resource.address_binding {
        AddressBinding::GuestDisplay(backing) => return backing.address(),
        AddressBinding::Texture(address) => return address.get(),
        _ => {}
    }
    match &resource.backing {
        Backing::Committed(host) => unsafe { host.GetGPUVirtualAddress() },
        Backing::Address(address) => address.base() as u64,
        Backing::SampledTexture(address) => address.get(),
    }
}

unsafe extern "system" fn get_heap_properties(
    this: *const Resource,
    heap: *mut D3D12_HEAP_PROPERTIES,
    flags: *mut i32,
) -> i32 {
    if !heap.is_aligned() || !flags.is_aligned() {
        return E_POINTER;
    }
    if !heap.is_null() {
        unsafe { heap.write((*this).heap) };
    }
    if !flags.is_null() {
        unsafe { flags.write((*this).heap_flags.0) };
    }
    S_OK
}
