mod barriers;
mod draw;
pub(super) mod indirect;
mod inputs;
mod queries;
pub(super) mod shading_rate;
mod values;

pub(super) use values::CapturedWait;

use std::{
    cell::UnsafeCell,
    ffi::c_void,
    mem::ManuallyDrop,
    ptr,
    sync::{Arc, Mutex},
};

use shader_translator::environment::RootKind;
use sxng_command_state::{AllocatorId, ListId};
use windows::{
    Win32::Foundation::RECT,
    Win32::Graphics::Direct3D12::{
        D3D12_BARRIER_ACCESS_COMMON, D3D12_BARRIER_GROUP, D3D12_BARRIER_GROUP_0,
        D3D12_BARRIER_SYNC_ALL, D3D12_BARRIER_TYPE_GLOBAL, D3D12_BOX, D3D12_COMMAND_LIST_TYPE,
        D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_COPY,
        D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_GLOBAL_BARRIER, D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
        D3D12_RESOURCE_BARRIER, D3D12_RESOURCE_BARRIER_0, D3D12_RESOURCE_BARRIER_FLAG_NONE,
        D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_BARRIER_TYPE_UAV,
        D3D12_RESOURCE_STATES, D3D12_RESOURCE_TRANSITION_BARRIER, D3D12_RESOURCE_UAV_BARRIER,
        D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
        D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, ID3D12CommandAllocator, ID3D12GraphicsCommandList,
        ID3D12GraphicsCommandList4, ID3D12GraphicsCommandList7, ID3D12PipelineState,
        ID3D12Resource,
    },
    Win32::Graphics::Direct3D12::{D3D12_CLEAR_FLAGS, ID3D12DescriptorHeap},
    Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    core::{Interface, PCWSTR},
};
use windows_sys::{
    Win32::Foundation::{
        E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_OK,
    },
    core::GUID,
};

use super::{
    allocator::{AllocatorRef, RetainedAllocator},
    compute::{self, Bindings, PipelineKind, Program, ShaderHeaps, ShaderWork},
    device::{Device, DeviceRef},
    object::{
        COMMAND_LIST, DEVICE_CHILD, Header, IUNKNOWN, OBJECT, Vtable, same_interface,
        unsupported_slot, unsupported_slots,
    },
    resource, submission, texture,
    upload::AddressRead,
    views, writeback,
};

const COMMAND_LIST_IID: GUID = GUID::from_u128(0x7116d91c_e7e4_47ce_b8c6_ec8168f437e5);
const GRAPHICS_LIST_IID: GUID = GUID::from_u128(0x5b160d0f_ac1b_4185_8ba8_b3ae42a5a455);
const XBOX_GRAPHICS_LIST6_IID: GUID = GUID::from_u128(0xc3827890_4024_474c_98cf_645b51dc4874);
const SUPPORTED_XBOX_FLAGS: u32 = 2;
const GLOBAL_WAIT_WITH_CACHE_FLAGS: u32 = 0x0070_0000;
const GLOBAL_COMPUTE_WAIT_FLAGS: u32 = 0x0010_0000;
const DIRECT_CACHE_SYNC_FLAGS: u32 = 0x0000_c3c0;
const DIRECT_CACHE_SYNC_CONTROL: u32 = 0x8002_0000;
const COMPUTE_CACHE_SYNC_FLAGS: u32 = 0x0000_c380;
const COMPUTE_CACHE_SYNC_CONTROL: u32 = 0x0002_0000;
const TEXTURE_CACHE_FLAGS: u32 = 0x0000_c280;
const TEXTURE_CACHE_CONTROL: u32 = 0x0002_0000;
const GLOBAL_PIPELINE_RANGE_SIZE: u64 = 0x0000_ffff_ffff_ff00;
const DEPTH_CLEAR: u32 = 1;
const STENCIL_CLEAR: u32 = 2;

#[repr(C)]
pub(super) struct ListDescX {
    kind: D3D12_COMMAND_LIST_TYPE,
    flags: u32,
    nodes: u32,
    barrier_batch: u32,
}

#[repr(C)]
struct GuestList {
    object: Header<160>,
    kind: D3D12_COMMAND_LIST_TYPE,
    _padding: u32,
    command_buffer: UnsafeCell<[u64; 5]>,
    inline_state: UnsafeCell<[u8; 0x920]>,
}

#[repr(C)]
struct List {
    guest: GuestList,
    recording: Mutex<Recording>,
    parent: DeviceRef,
    nodes: u32,
}

struct NativeRecording {
    list: ID3D12GraphicsCommandList,
    barriers: Option<ID3D12GraphicsCommandList7>,
    id: Option<ListId>,
    generation: u64,
    split_allocator: Option<ID3D12CommandAllocator>,
    wait_before: Option<values::WaitCondition>,
    address_reads: Vec<AddressRead>,
    value_writes: Vec<writeback::ValueWrite>,
    timestamp_queries: Option<values::TimestampQueries>,
    shader_work: Vec<Arc<ShaderWork>>,
    bound_vertices: Option<Arc<inputs::VertexStreams>>,
}

impl NativeRecording {
    fn new(list: ID3D12GraphicsCommandList, enhanced_barriers: bool, id: Option<ListId>) -> Self {
        let barriers = enhanced_barriers.then(|| list.cast().ok()).flatten();
        Self {
            list,
            barriers,
            id,
            generation: 1,
            split_allocator: None,
            wait_before: None,
            address_reads: Vec::new(),
            value_writes: Vec::new(),
            timestamp_queries: None,
            shader_work: Vec::new(),
            bound_vertices: None,
        }
    }

    fn clear(&mut self) {
        self.address_reads.clear();
        self.value_writes.clear();
        self.timestamp_queries = None;
        self.shader_work.clear();
        self.bound_vertices = None;
    }

    fn bind_vertices(&mut self, vertices: &Arc<inputs::VertexStreams>) {
        if self
            .bound_vertices
            .as_ref()
            .is_some_and(|bound| Arc::ptr_eq(bound, vertices))
        {
            return;
        }
        vertices.bind(&self.list);
        self.bound_vertices = Some(vertices.clone());
    }
}

struct Recording {
    native: NativeRecording,
    earlier: Vec<NativeRecording>,
    allocator: AllocatorRef,
    bindings: Bindings,
    graphics_bindings: Bindings,
    raster: draw::Raster,
    heaps: ShaderHeaps,
    program: Option<Arc<Program>>,
    targets: Vec<ID3D12DescriptorHeap>,
    queries: queries::Queries,
    pending_cache_sync: bool,
    closed: bool,
}

pub(super) struct SubmissionList {
    pub id: ListId,
    pub generation: u64,
    pub native: ID3D12GraphicsCommandList,
    pub allocator: AllocatorId,
    wait_before: Option<values::WaitCondition>,
    reads: Vec<AddressRead>,
    shader_work: Vec<Arc<ShaderWork>>,
    pub(super) value_writes: Vec<writeback::ValueWrite>,
    _allocator: RetainedAllocator,
    _split_allocator: Option<ID3D12CommandAllocator>,
    _targets: Vec<ID3D12DescriptorHeap>,
    _queries: queries::RetainedQueries,
}

impl SubmissionList {
    pub(super) fn has_wait(&self) -> bool {
        self.wait_before.is_some()
    }

    pub(super) fn capture_wait(&self) -> Result<Option<CapturedWait>, i32> {
        self.wait_before
            .map(values::WaitCondition::capture)
            .transpose()
    }

    pub(super) fn refresh(&self) -> bool {
        self.reads.iter().all(|read| read.refresh().is_ok())
            && self.shader_work.iter().all(|dispatch| dispatch.refresh())
    }

    pub(super) fn shadow_uses(&self) -> impl Iterator<Item = &writeback::ShadowUse> {
        self.shader_work
            .iter()
            .flat_map(|dispatch| dispatch.shadow_uses())
    }

    pub(super) fn staged_reads(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        self.reads
            .iter()
            .chain(
                self.shader_work
                    .iter()
                    .flat_map(|dispatch| dispatch.address_reads()),
            )
            .map(AddressRead::range)
            .chain(
                self.shader_work
                    .iter()
                    .flat_map(|work| work.texture_ranges()),
            )
    }
}

impl Drop for List {
    fn drop(&mut self) {
        let recording = self
            .recording
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if recording.native.id.is_some() {
            unsafe { &*self.parent.as_ptr() }
                .commands
                .retired_lists(recording.segments().filter_map(|recorded| recorded.id));
        }
    }
}

const _: () = {
    assert!(size_of::<ListDescX>() == 16);
    assert!(align_of::<ListDescX>() == 4);
    assert!(std::mem::offset_of!(GuestList, object) == 0);
    assert!(std::mem::offset_of!(GuestList, kind) == 0x10);
    assert!(std::mem::offset_of!(GuestList, command_buffer) == 0x18);
    assert!(std::mem::offset_of!(GuestList, inline_state) == 0x40);
    assert!(std::mem::offset_of!(List, recording) == 0x960);
};

static VTABLE: Vtable<160> = {
    let mut slots = unsupported_slots![COMMAND_LIST;
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47,
        48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70,
        71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93,
        94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115,
        116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135, 136,
        137, 138, 139, 140, 141, 142, 143, 144, 145, 146, 147, 148, 149, 150, 151, 152, 153, 154, 155, 156, 157,
        158, 159,
    ];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[6] = set_name as *const ();
    slots[7] = get_device as *const ();
    slots[8] = list_type as *const ();
    slots[9] = close as *const ();
    slots[10] = reset as *const ();
    slots[12] = draw::instanced as *const ();
    slots[13] = draw::indexed as *const ();
    slots[14] = dispatch as *const ();
    slots[15] = copy_buffer_region as *const ();
    slots[16] = copy_texture_region as *const ();
    slots[19] = resolve_subresource as *const ();
    slots[20] = draw::topology as *const ();
    slots[21] = draw::viewports as *const ();
    slots[22] = draw::scissors as *const ();
    slots[23] = draw::blend_factor as *const ();
    slots[24] = draw::stencil_ref as *const ();
    slots[25] = set_pipeline as *const ();
    slots[26] = resource_barrier as *const ();
    slots[28] = queries::begin as *const ();
    slots[29] = queries::end as *const ();
    slots[30] = queries::resolve as *const ();
    slots[32] = set_heaps as *const ();
    slots[33] = set_compute_root as *const ();
    slots[34] = draw::set_root as *const ();
    slots[35] = set_compute_table as *const ();
    slots[36] = draw::set_table as *const ();
    slots[37] = set_root_constant::<37, false> as *const ();
    slots[38] = set_root_constant::<38, true> as *const ();
    slots[39] = set_root_constants::<39, false> as *const ();
    slots[40] = set_root_constants::<40, true> as *const ();
    slots[41] = set_root_view::<41, false, 0> as *const ();
    slots[42] = set_root_view::<42, true, 0> as *const ();
    slots[43] = set_root_view::<43, false, 1> as *const ();
    slots[44] = set_root_view::<44, true, 1> as *const ();
    slots[45] = set_root_view::<45, false, 2> as *const ();
    slots[46] = set_root_view::<46, true, 2> as *const ();
    slots[47] = draw::index_buffer as *const ();
    slots[inputs::VERTEX_SLOT] = inputs::vertex_buffers as *const ();
    slots[50] = draw::targets as *const ();
    slots[51] = clear_depth as *const ();
    slots[52] = clear_render as *const ();
    slots[indirect::EXECUTE_SLOT] = indirect::execute as *const ();
    slots[draw::DEPTH_BOUNDS_SLOT] = draw::depth_bounds as *const ();
    slots[values::WRITE32] = values::write32 as *const ();
    slots[values::WRITE64] = values::write64 as *const ();
    slots[values::WAIT32] = values::wait32 as *const ();
    slots[values::WAIT64] = values::wait64 as *const ();
    slots[draw::DEPTH_ORDER_SLOT] = draw::depth_order as *const ();
    slots[shading_rate::SLOT] = shading_rate::set as *const ();
    slots[131] = sync_cache as *const ();
    slots[132] = sync_wait as *const ();
    slots[139] = reset_x as *const ();
    slots[draw::QUAD_MASK_SLOT] = draw::quad_mask as *const ();
    slots[barriers::SLOT] = barriers::record as *const ();
    Vtable(slots)
};

unsafe fn validate_request(iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() {
        return E_INVALIDARG;
    }
    let iid = unsafe { &*iid };
    let interfaces = [
        XBOX_GRAPHICS_LIST6_IID,
        GRAPHICS_LIST_IID,
        COMMAND_LIST_IID,
        DEVICE_CHILD,
        OBJECT,
        IUNKNOWN,
    ];
    if interfaces
        .iter()
        .any(|supported| same_interface(iid, supported))
    {
        S_OK
    } else {
        E_NOINTERFACE
    }
}

fn new_recording(
    device: &Device,
    nodes: u32,
    kind: D3D12_COMMAND_LIST_TYPE,
    allocator: &AllocatorRef,
    commands: Option<&mut submission::Runtime>,
) -> Result<NativeRecording, i32> {
    let mut commands = commands;
    let id = match (
        commands.as_deref_mut(),
        submission::kind(kind),
        allocator.id(),
    ) {
        (Some(commands), Some(kind), Some(allocator)) => Some(
            commands
                .tracker
                .create_list(kind, allocator)
                .map_err(submission::hresult)?,
        ),
        _ => None,
    };
    let host: ID3D12GraphicsCommandList = match unsafe {
        device
            .host
            .CreateCommandList(nodes, kind, allocator.host(), None::<&ID3D12PipelineState>)
    } {
        Ok(host) => host,
        Err(error) => {
            if let (Some(commands), Some(id)) = (commands, id) {
                commands.retire_list(id);
            }
            return Err(error.code().0);
        }
    };
    let enhanced_barriers = matches!(
        kind,
        D3D12_COMMAND_LIST_TYPE_DIRECT | D3D12_COMMAND_LIST_TYPE_COMPUTE
    ) && device.supports_enhanced_barriers();
    Ok(NativeRecording::new(host, enhanced_barriers, id))
}

unsafe fn initial_program(
    parent: *mut Device,
    kind: D3D12_COMMAND_LIST_TYPE,
    object: *const c_void,
) -> Result<Option<Arc<Program>>, i32> {
    if object.is_null() {
        return Ok(None);
    }
    let program = unsafe { compute::program(parent, object) }.ok_or(E_INVALIDARG)?;
    match kind {
        D3D12_COMMAND_LIST_TYPE_DIRECT => Ok(Some(program)),
        D3D12_COMMAND_LIST_TYPE_COMPUTE if program.kind == PipelineKind::Compute => {
            Ok(Some(program))
        }
        _ => Err(E_INVALIDARG),
    }
}

pub(super) unsafe extern "system" fn create_x(
    parent: *mut Device,
    desc: *const ListDescX,
    allocator: *mut c_void,
    pipeline: *const c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_request(iid, out) };
    if result != S_OK {
        return result;
    }
    if desc.is_null() || !desc.is_aligned() {
        return E_INVALIDARG;
    }
    let desc = unsafe { &*desc };
    if desc.nodes > 1 {
        return E_INVALIDARG;
    }
    if !matches!(desc.flags, 0 | SUPPORTED_XBOX_FLAGS | 6) || desc.barrier_batch != 0 {
        return E_NOTIMPL;
    }
    let Some(allocator) = (unsafe { AllocatorRef::acquire(allocator, parent, desc.kind) }) else {
        return E_INVALIDARG;
    };
    let program = match unsafe { initial_program(parent, desc.kind, pipeline) } {
        Ok(program) => program,
        Err(error) => return error,
    };
    let device = unsafe { &*parent };
    let mut commands = if submission::kind(desc.kind).is_some() {
        match device.commands.lock() {
            Ok(commands) => Some(commands),
            Err(error) => return error,
        }
    } else {
        None
    };
    let native = match new_recording(
        device,
        desc.nodes,
        desc.kind,
        &allocator,
        commands.as_deref_mut(),
    ) {
        Ok(native) => native,
        Err(error) => return error,
    };
    drop(commands);
    let list = Box::new(List {
        guest: GuestList {
            object: Header::new(&VTABLE),
            kind: desc.kind,
            _padding: 0,
            command_buffer: UnsafeCell::new([0; 5]),
            inline_state: UnsafeCell::new([0; 0x920]),
        },
        recording: Mutex::new(Recording {
            native,
            earlier: Vec::new(),
            allocator,
            bindings: Bindings::default(),
            graphics_bindings: Bindings::default(),
            raster: draw::Raster::default(),
            heaps: ShaderHeaps::default(),
            program,
            targets: Vec::new(),
            queries: queries::Queries::default(),
            pending_cache_sync: false,
            closed: false,
        }),
        parent: unsafe { DeviceRef::retain(parent) },
        nodes: desc.nodes,
    });
    unsafe { out.write(Box::into_raw(list).cast()) };
    S_OK
}

unsafe extern "system" fn query(this: *mut List, iid: *const GUID, out: *mut *mut c_void) -> i32 {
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

unsafe extern "system" fn retain(this: *const List) -> u32 {
    unsafe { (*this).guest.object.retain() }
}

unsafe extern "system" fn release(this: *mut List) -> u32 {
    let remaining = unsafe { (*this).guest.object.release() };
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn set_name(this: *const List, name: *const u16) -> i32 {
    if name.is_null() {
        return E_INVALIDARG;
    }
    let list = unsafe { &*this };
    let Ok(recording) = list.recording.lock() else {
        return E_FAIL;
    };
    unsafe { recording.native.list.SetName(PCWSTR(name)) }
        .map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn get_device(
    this: *const List,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { (*this).parent.query(iid, out) }
}

unsafe extern "system" fn list_type(this: *const List) -> i32 {
    unsafe { (*this).guest.kind.0 }
}

unsafe extern "system" fn close(this: *const List) -> i32 {
    let list = unsafe { &*this };
    let Ok(mut recording) = list.recording.lock() else {
        return E_FAIL;
    };
    let mut commands = if let Some(id) = recording.native.id {
        let commands = match unsafe { &*list.parent.as_ptr() }.commands.lock() {
            Ok(commands) => commands,
            Err(error) => return error,
        };
        if let Err(error) = commands.tracker.can_close_list(id) {
            return submission::hresult(error);
        }
        Some(commands)
    } else {
        None
    };
    if !recording.queries.balanced() {
        return E_INVALIDARG;
    }
    if let Err(error) = unsafe { recording.native.list.Close() } {
        return error.code().0;
    }
    if let (Some(commands), Some(id)) = (&mut commands, recording.native.id)
        && let Err(error) = commands.tracker.close_list(id)
    {
        return submission::hresult(error);
    }
    recording.pending_cache_sync = false;
    recording.closed = true;
    S_OK
}

unsafe extern "system" fn reset(
    this: *const List,
    allocator: *mut c_void,
    pipeline: *const c_void,
) -> i32 {
    let list = unsafe { &*this };
    let program = match unsafe { initial_program(list.parent.as_ptr(), list.guest.kind, pipeline) }
    {
        Ok(program) => program,
        Err(error) => return error,
    };
    let Some(next) =
        (unsafe { AllocatorRef::acquire(allocator, list.parent.as_ptr(), list.guest.kind) })
    else {
        return E_INVALIDARG;
    };
    let Ok(mut recording) = list.recording.lock() else {
        return E_FAIL;
    };
    let device = unsafe { &*list.parent.as_ptr() };
    if let Err(error) = recording.restart(device, list.nodes, list.guest.kind, &next) {
        return error;
    }
    recording.allocator = next;
    recording.earlier.clear();
    recording.bindings = Bindings::default();
    recording.graphics_bindings = Bindings::default();
    recording.raster = draw::Raster::default();
    recording.heaps = ShaderHeaps::default();
    recording.program = program;
    recording.targets.clear();
    recording.queries = queries::Queries::default();
    recording.pending_cache_sync = false;
    recording.closed = false;
    S_OK
}

unsafe extern "system" fn reset_x(
    this: *const List,
    allocator: *mut c_void,
    pipeline: *const c_void,
    flags: u32,
) -> i32 {
    if flags & !SUPPORTED_XBOX_FLAGS != 0 {
        return E_NOTIMPL;
    }
    unsafe { reset(this, allocator, pipeline) }
}

pub(super) struct DxrRecording<'a> {
    pub(super) native: ID3D12GraphicsCommandList4,
    recording: &'a mut Recording,
}

impl DxrRecording<'_> {
    pub(super) fn hold(&self, resource: &ID3D12Resource) -> Result<(), i32> {
        self.recording.allocator.hold_upload(resource)
    }

    pub(super) fn stage(
        &mut self,
        device: &Device,
        guest: usize,
        length: usize,
    ) -> Result<u64, i32> {
        self.recording
            .native
            .address_reads
            .try_reserve(1)
            .map_err(|_| windows_sys::Win32::Foundation::E_OUTOFMEMORY)?;
        let read = AddressRead::new(device, guest, length)?;
        let address = unsafe { read.resource.GetGPUVirtualAddress() };
        self.hold(&read.resource)?;
        self.recording.native.address_reads.push(read);
        Ok(address)
    }

    pub(super) fn hold_inactive(
        &self,
        inactive: sxng_raytracing::host::Inactive,
    ) -> Result<(), i32> {
        self.recording.allocator.hold_inactive(inactive)
    }
}

pub(super) unsafe fn record_dxr(
    object: *const c_void,
    parent: *mut Device,
    work: impl FnOnce(&mut DxrRecording<'_>) -> Result<(), i32>,
) -> Result<(), i32> {
    let table = object.cast::<*const Vtable<160>>();
    if table.is_null() || !table.is_aligned() || unsafe { table.read() } != &raw const VTABLE {
        return Err(E_INVALIDARG);
    }
    let list = unsafe { &*object.cast::<List>() };
    if list.parent.as_ptr() != parent
        || !matches!(
            list.guest.kind,
            D3D12_COMMAND_LIST_TYPE_DIRECT | D3D12_COMMAND_LIST_TYPE_COMPUTE
        )
    {
        return Err(E_INVALIDARG);
    }
    let mut recording = list.recording.lock().map_err(|_| E_FAIL)?;
    if recording.closed {
        return Err(E_INVALIDARG);
    }
    let native = recording
        .native
        .list
        .cast()
        .map_err(|error| error.code().0)?;
    work(&mut DxrRecording {
        native,
        recording: &mut recording,
    })
}

pub(super) unsafe fn append_for_execution(
    object: *const c_void,
    parent: *mut Device,
    kind: D3D12_COMMAND_LIST_TYPE,
    output: &mut Vec<SubmissionList>,
) -> Option<()> {
    let table = object.cast::<*const Vtable<160>>();
    if table.is_null() || !table.is_aligned() || unsafe { table.read() } != &raw const VTABLE {
        return None;
    }
    let list = unsafe { &*object.cast::<List>() };
    if list.parent.as_ptr() != parent || list.guest.kind != kind {
        return None;
    }
    let recording = list.recording.lock().ok()?;
    if !recording.closed {
        return None;
    }
    let allocator = recording.allocator.id()?;
    output.try_reserve(recording.earlier.len() + 1).ok()?;
    for segment in recording.segments() {
        output.push(SubmissionList {
            id: segment.id?,
            generation: segment.generation,
            native: segment.list.clone(),
            allocator,
            wait_before: segment.wait_before,
            reads: segment.address_reads.clone(),
            shader_work: segment.shader_work.clone(),
            value_writes: segment.value_writes.clone(),
            _allocator: recording.allocator.snapshot(),
            _split_allocator: segment.split_allocator.clone(),
            _targets: recording.targets.clone(),
            _queries: recording.queries.snapshot(),
        });
    }
    Some(())
}

impl Recording {
    fn restart(
        &mut self,
        device: &Device,
        nodes: u32,
        kind: D3D12_COMMAND_LIST_TYPE,
        next: &AllocatorRef,
    ) -> Result<(), i32> {
        let mut runtime = if self.native.id.is_some() {
            Some(device.commands.lock()?)
        } else {
            None
        };
        let tracked = self.native.id.zip(next.id());
        if let (Some(commands), Some((id, next_id))) = (&mut runtime, tracked) {
            commands
                .tracker
                .can_reset_list(id, next_id)
                .map_err(submission::hresult)?;
            if self
                .segments()
                .filter_map(|segment| segment.id)
                .any(|id| commands.list_queued(id))
            {
                let fresh = new_recording(device, nodes, kind, next, Some(commands))?;
                for id in self.segments().filter_map(|segment| segment.id) {
                    commands.retire_list(id);
                }
                drop(runtime);
                self.native = fresh;
                return Ok(());
            }
        }
        let generation = self.native.generation.checked_add(1).ok_or(E_FAIL)?;
        unsafe {
            self.native
                .list
                .Reset(next.host(), None::<&ID3D12PipelineState>)
        }
        .map_err(|error| error.code().0)?;
        if let (Some(commands), Some((id, next_id))) = (&mut runtime, tracked) {
            commands
                .tracker
                .reset_list(id, next_id)
                .map_err(submission::hresult)?;
            for id in self.earlier.iter().filter_map(|segment| segment.id) {
                commands.retire_list(id);
            }
        }
        drop(runtime);
        self.native.clear();
        self.native.split_allocator = None;
        self.native.wait_before = None;
        self.native.generation = generation;
        Ok(())
    }

    fn segments(&self) -> impl Iterator<Item = &NativeRecording> {
        self.earlier.iter().chain(std::iter::once(&self.native))
    }

    fn copy_source(
        &mut self,
        device: &Device,
        source: resource::CopySource<'_>,
        offset: u64,
        bytes: u64,
    ) -> Option<(ID3D12Resource, u64)> {
        let (host, offset) = match source {
            resource::CopySource::Native(host) => (host.clone(), offset),
            resource::CopySource::Address(address) => {
                let read = AddressRead::new(device, address, bytes.try_into().ok()?).ok()?;
                let host = read.resource.clone();
                self.native.address_reads.try_reserve(1).ok()?;
                self.native.address_reads.push(read);
                (host, 0)
            }
        };
        self.allocator.hold_upload(&host).ok()?;
        Some((host, offset))
    }
}

impl List {
    fn split_at_wait(&self, condition: values::WaitCondition) -> Result<(), i32> {
        let kind = self.guest.kind;
        if !matches!(
            kind,
            D3D12_COMMAND_LIST_TYPE_DIRECT | D3D12_COMMAND_LIST_TYPE_COMPUTE
        ) {
            return Err(E_INVALIDARG);
        }
        let device = unsafe { &*self.parent.as_ptr() };
        let mut recording = self.recording.lock().map_err(|_| E_FAIL)?;
        if recording.closed || !recording.queries.balanced() {
            return Err(E_INVALIDARG);
        }
        recording
            .earlier
            .try_reserve(1)
            .map_err(|_| E_OUTOFMEMORY)?;
        let id = recording.native.id.ok_or(E_INVALIDARG)?;
        let mut commands = device.commands.lock()?;
        let split = commands
            .tracker
            .prepare_list_split(id)
            .map_err(submission::hresult)?;
        let allocator: ID3D12CommandAllocator =
            unsafe { device.host.CreateCommandAllocator(kind) }.map_err(|error| error.code().0)?;
        let host = unsafe {
            device.host.CreateCommandList(
                self.nodes,
                kind,
                &allocator,
                None::<&ID3D12PipelineState>,
            )
        }
        .map_err(|error| error.code().0)?;
        if kind == D3D12_COMMAND_LIST_TYPE_DIRECT {
            recording
                .raster
                .restore(&host)
                .map_err(|error| error.code().0)?;
        }
        unsafe { recording.native.list.Close() }.map_err(|error| error.code().0)?;
        let id = split.commit();
        let mut next = NativeRecording::new(host, recording.native.barriers.is_some(), Some(id));
        next.split_allocator = Some(allocator);
        next.wait_before = Some(condition);
        let prefix = std::mem::replace(&mut recording.native, next);
        recording.earlier.push(prefix);
        Ok(())
    }

    fn record_shader_state(&self, set: impl FnOnce(&mut Recording) -> Option<()>) -> bool {
        if !matches!(
            self.guest.kind,
            D3D12_COMMAND_LIST_TYPE_DIRECT | D3D12_COMMAND_LIST_TYPE_COMPUTE
        ) {
            return false;
        }
        self.recording
            .lock()
            .is_ok_and(|mut recording| !recording.closed && set(&mut recording).is_some())
    }

    fn compute_binding(&self, set: impl FnOnce(&mut Bindings) -> Option<()>) -> bool {
        self.record_shader_state(|recording| set(&mut recording.bindings))
    }

    fn record_dispatch(&self, x: u32, y: u32, z: u32) -> Option<()> {
        if !matches!(
            self.guest.kind,
            D3D12_COMMAND_LIST_TYPE_DIRECT | D3D12_COMMAND_LIST_TYPE_COMPUTE
        ) || [x, y, z].iter().any(|n| *n > 65535)
        {
            return None;
        }
        let call = writeback::ShaderCall::Dispatch([x, y, z]);
        self.record_work(
            call,
            ![x, y, z].contains(&0),
            indirect::Operands::default(),
            |host| unsafe { host.Dispatch(x, y, z) },
        )
    }

    fn record_work(
        &self,
        call: writeback::ShaderCall,
        active: bool,
        mut operands: indirect::Operands,
        command: impl FnOnce(&ID3D12GraphicsCommandList),
    ) -> Option<()> {
        let mut recording = self.recording.lock().ok()?;
        if recording.closed {
            return None;
        }
        let (bindings, kind) = match call {
            writeback::ShaderCall::Dispatch(_) | writeback::ShaderCall::IndirectDispatch => {
                (&recording.bindings, PipelineKind::Compute)
            }
            writeback::ShaderCall::Draw
            | writeback::ShaderCall::Indexed(_)
            | writeback::ShaderCall::Mesh => {
                if !recording
                    .raster
                    .ready(matches!(call, writeback::ShaderCall::Mesh))
                {
                    return None;
                }
                if let writeback::ShaderCall::Indexed(range) = call {
                    let index = recording.raster.index.as_ref()?;
                    if let Some((first, count)) = range
                        && first.checked_add(count)? > index.count()
                    {
                        return None;
                    }
                    operands.index = Some(index.clone());
                }
                let kind = if matches!(call, writeback::ShaderCall::Mesh) {
                    PipelineKind::Mesh
                } else if recording.raster.uses_rectangles() {
                    PipelineKind::Rectangles
                } else {
                    PipelineKind::Graphics
                };
                if kind != PipelineKind::Mesh {
                    operands.vertices = recording.raster.vertices.clone();
                }
                (&recording.graphics_bindings, kind)
            }
        };
        let program = recording
            .program
            .as_ref()
            .filter(|program| program.kind == kind)?;
        let device = unsafe { &*self.parent.as_ptr() };
        let mut work = bindings.prepare(device, program, &recording.heaps, active)?;
        work.operands = operands;
        let work = Arc::new(work);
        recording.native.shader_work.try_reserve(1).ok()?;
        recording.allocator.hold_shader_work(work.clone()).ok()?;
        let uses: Vec<_> = work.shadow_uses().collect();
        if !uses.is_empty() {
            let id = recording.native.id?;
            let barriers = recording.native.barriers.as_ref()?;
            let mut runtime = device.commands.lock().ok()?;
            writeback::record_shader_work(&mut runtime.tracker, id, barriers, call, &uses).ok()?;
        }
        work.bind(&recording.native.list);
        if let Some(vertices) = &work.operands.vertices {
            recording.native.bind_vertices(vertices);
        }
        work.operands.issue(&recording.native.list, command);
        recording.native.shader_work.push(work);
        recording.pending_cache_sync = false;
        Some(())
    }
}

unsafe extern "system" fn set_pipeline(this: *const List, object: *const c_void) {
    let list = unsafe { &*this };
    if !list.record_shader_state(|recording| {
        let program = unsafe { compute::program(list.parent.as_ptr(), object) }?;
        if program.kind != PipelineKind::Compute
            && list.guest.kind != D3D12_COMMAND_LIST_TYPE_DIRECT
        {
            return None;
        }
        recording.program = Some(program);
        Some(())
    }) {
        unsupported_slot::<COMMAND_LIST, 25>()
    }
}

unsafe extern "system" fn set_compute_root(this: *const List, object: *const c_void) {
    let list = unsafe { &*this };
    if !list.compute_binding(|bindings| unsafe { bindings.root(list.parent.as_ptr(), object) }) {
        unsupported_slot::<COMMAND_LIST, 33>()
    }
}

unsafe extern "system" fn set_heaps(this: *const List, count: u32, heaps: *const *mut c_void) {
    let list = unsafe { &*this };
    if !list.record_shader_state(|recording| {
        let heaps = unsafe { ShaderHeaps::acquire(list.parent.as_ptr(), count, heaps) }?;
        if recording.heaps != heaps {
            recording.bindings.invalidate_tables();
            recording.graphics_bindings.invalidate_tables();
            recording.heaps = heaps;
        }
        Some(())
    }) {
        unsupported_slot::<COMMAND_LIST, 32>()
    }
}

unsafe extern "system" fn set_compute_table(this: *const List, slot: u32, start: usize) {
    let list = unsafe { &*this };
    if !list
        .record_shader_state(|recording| recording.bindings.table(&recording.heaps, slot, start))
    {
        unsupported_slot::<COMMAND_LIST, 35>()
    }
}

fn root_argument<const GRAPHICS: bool>(
    list: &List,
    set: impl FnOnce(&mut Bindings) -> Option<()>,
) -> bool {
    if GRAPHICS {
        list.guest.kind == D3D12_COMMAND_LIST_TYPE_DIRECT
            && list.record_shader_state(|recording| set(&mut recording.graphics_bindings))
    } else {
        list.compute_binding(set)
    }
}

unsafe extern "system" fn set_root_constant<const SLOT: usize, const GRAPHICS: bool>(
    this: *const List,
    slot: u32,
    data: u32,
    offset: u32,
) {
    if !root_argument::<GRAPHICS>(unsafe { &*this }, |bindings| {
        bindings.constants(slot, offset, &[data])
    }) {
        unsupported_slot::<COMMAND_LIST, SLOT>()
    }
}

unsafe extern "system" fn set_root_constants<const SLOT: usize, const GRAPHICS: bool>(
    this: *const List,
    slot: u32,
    count: u32,
    data: *const u32,
    offset: u32,
) {
    let values = unsafe { draw::input(count, data, 64) };
    if !root_argument::<GRAPHICS>(unsafe { &*this }, |bindings| {
        bindings.constants(slot, offset, values?)
    }) {
        unsupported_slot::<COMMAND_LIST, SLOT>()
    }
}

unsafe extern "system" fn set_root_view<const SLOT: usize, const GRAPHICS: bool, const KIND: u8>(
    this: *const List,
    slot: u32,
    address: u64,
) {
    let kind = match KIND {
        0 => RootKind::Constant,
        1 => RootKind::Read,
        _ => RootKind::Write,
    };
    if !root_argument::<GRAPHICS>(unsafe { &*this }, |bindings| {
        bindings.view(slot, kind, address)
    }) {
        unsupported_slot::<COMMAND_LIST, SLOT>()
    }
}

unsafe extern "system" fn dispatch(this: *const List, x: u32, y: u32, z: u32) {
    if unsafe { &*this }.record_dispatch(x, y, z).is_none() {
        unsupported_slot::<COMMAND_LIST, 14>()
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct GuestTransition {
    object: *const c_void,
    subresource: u32,
    before: i32,
    after: i32,
}

#[repr(C)]
union GuestBarrierData {
    transition: GuestTransition,
    uav: *const c_void,
}

#[repr(C)]
struct GuestBarrier {
    kind: i32,
    flags: u32,
    data: GuestBarrierData,
}

const _: () = {
    assert!(size_of::<GuestBarrier>() == 32);
    assert!(std::mem::offset_of!(GuestBarrier, data) == 8);
};

#[derive(Clone, Copy)]
enum TranslatedBarrier<'a> {
    Transition(GuestTransition, &'a ID3D12Resource),
    Uav(Option<&'a ID3D12Resource>),
}

impl TranslatedBarrier<'_> {
    fn resource(&self) -> Option<&ID3D12Resource> {
        match self {
            Self::Transition(_, host) => Some(host),
            Self::Uav(host) => *host,
        }
    }

    fn native(self) -> D3D12_RESOURCE_BARRIER {
        match self {
            Self::Transition(desc, host) => D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                        pResource: ManuallyDrop::new(Some(host.clone())),
                        Subresource: desc.subresource,
                        StateBefore: D3D12_RESOURCE_STATES(desc.before),
                        StateAfter: D3D12_RESOURCE_STATES(desc.after),
                    }),
                },
            },
            Self::Uav(host) => D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                        pResource: ManuallyDrop::new(host.cloned()),
                    }),
                },
            },
        }
    }
}

fn record_transitions(list: &List, barriers: &[GuestBarrier]) -> Option<()> {
    let mut recording = list.recording.lock().ok()?;
    if recording.closed {
        return None;
    }
    let mut translated = Vec::new();
    translated.try_reserve_exact(barriers.len()).ok()?;
    for barrier in barriers {
        if barrier.flags != 0 {
            return None;
        }
        let native_kind = if barrier.kind == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION.0 {
            let desc = unsafe { barrier.data.transition };
            if desc.before == desc.after {
                return None;
            }
            let host = unsafe {
                resource::transition_target(
                    desc.object,
                    list.parent.as_ptr(),
                    desc.subresource,
                    [desc.before, desc.after],
                )
            }?;
            TranslatedBarrier::Transition(desc, host)
        } else if barrier.kind == D3D12_RESOURCE_BARRIER_TYPE_UAV.0 {
            if list.guest.kind == D3D12_COMMAND_LIST_TYPE_COPY {
                return None;
            }
            let object = unsafe { barrier.data.uav };
            let host = if object.is_null() {
                None
            } else {
                Some(unsafe { resource::uav_target(object, list.parent.as_ptr()) }?)
            };
            TranslatedBarrier::Uav(host)
        } else {
            return None;
        };
        translated.push(native_kind);
    }
    let mut native = Vec::new();
    native.try_reserve_exact(barriers.len()).ok()?;
    for host in translated.iter().filter_map(TranslatedBarrier::resource) {
        recording.allocator.hold_upload(host).ok()?;
    }
    emit_transitions(&recording.native.list, &translated, &mut native);
    recording.pending_cache_sync = false;
    Some(())
}

fn emit_transitions(
    list: &ID3D12GraphicsCommandList,
    translated: &[TranslatedBarrier<'_>],
    native: &mut Vec<D3D12_RESOURCE_BARRIER>,
) {
    native.extend(translated.iter().copied().map(TranslatedBarrier::native));
    unsafe { list.ResourceBarrier(native) };
    for barrier in native.drain(..) {
        let resource = if barrier.Type == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION {
            unsafe { ManuallyDrop::into_inner(barrier.Anonymous.Transition) }.pResource
        } else {
            unsafe { ManuallyDrop::into_inner(barrier.Anonymous.UAV) }.pResource
        };
        drop(ManuallyDrop::into_inner(resource));
    }
}

unsafe extern "system" fn resource_barrier(
    this: *const List,
    count: u32,
    barriers: *const GuestBarrier,
) -> u32 {
    if count == 0 {
        return 0;
    }
    if barriers.is_null() || !barriers.is_aligned() {
        unsupported_slot::<COMMAND_LIST, 26>()
    }
    if record_transitions(unsafe { &*this }, unsafe {
        std::slice::from_raw_parts(barriers, count as usize)
    })
    .is_none()
    {
        unsupported_slot::<COMMAND_LIST, 26>()
    }
    0
}

unsafe extern "system" fn copy_buffer_region(
    this: *const List,
    destination: *const c_void,
    destination_offset: u64,
    source: *const c_void,
    source_offset: u64,
    bytes: u64,
) {
    let list = unsafe { &*this };
    if !matches!(
        list.guest.kind,
        D3D12_COMMAND_LIST_TYPE_DIRECT
            | D3D12_COMMAND_LIST_TYPE_COMPUTE
            | D3D12_COMMAND_LIST_TYPE_COPY
    ) {
        unsupported_slot::<COMMAND_LIST, 15>();
    }
    let parent = list.parent.as_ptr();
    let destination =
        unsafe { resource::copy_destination(destination, parent, destination_offset, bytes) };
    let source = unsafe { resource::copy_source(source, parent, source_offset, bytes) };
    let (Some(destination), Some(source)) = (destination, source) else {
        unsupported_slot::<COMMAND_LIST, 15>();
    };
    let Ok(mut recording) = list.recording.lock() else {
        unsupported_slot::<COMMAND_LIST, 15>();
    };
    if recording.closed {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 15>();
    }
    if bytes == 0 {
        return;
    }
    let device = unsafe { &*parent };
    let Some((source, source_offset)) = recording.copy_source(device, source, source_offset, bytes)
    else {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 15>();
    };
    if recording.allocator.hold_upload(destination).is_err() {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 15>();
    }
    unsafe {
        recording.native.list.CopyBufferRegion(
            destination,
            destination_offset,
            &source,
            source_offset,
            bytes,
        )
    };
    recording.pending_cache_sync = false;
}

#[repr(C)]
union GuestCopyData {
    subresource: u32,
    placed: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}

#[repr(C)]
struct GuestCopyLocation {
    object: *const c_void,
    kind: i32,
    data: GuestCopyData,
}

const _: () = {
    assert!(size_of::<GuestCopyLocation>() == 48);
    assert!(size_of::<GuestCopyLocation>() == size_of::<D3D12_TEXTURE_COPY_LOCATION>());
    assert!(std::mem::offset_of!(GuestCopyLocation, data) == 16);
};

impl GuestCopyLocation {
    fn subresource(&self) -> Option<u32> {
        if self.kind != D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX.0 {
            return None;
        }
        Some(unsafe { self.data.subresource })
    }

    fn footprint(&self) -> Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT> {
        if self.kind != D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT.0 {
            return None;
        }
        let placed = unsafe { self.data.placed };
        placed
            .Offset
            .is_multiple_of(u64::from(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT))
            .then_some(placed)
    }
}

struct CopyEnd {
    location: D3D12_TEXTURE_COPY_LOCATION,
    extent: [u32; 2],
    format: DXGI_FORMAT,
    depth: bool,
}

impl CopyEnd {
    fn texture(
        host: &ID3D12Resource,
        subresource: u32,
        extent: [u32; 2],
        format: DXGI_FORMAT,
        depth: bool,
    ) -> Self {
        Self {
            location: D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(host.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: subresource,
                },
            },
            extent,
            format,
            depth,
        }
    }

    fn buffer(
        host: &ID3D12Resource,
        offset: u64,
        placed: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    ) -> Self {
        Self {
            location: D3D12_TEXTURE_COPY_LOCATION {
                pResource: ManuallyDrop::new(Some(host.clone())),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                        Offset: offset,
                        Footprint: placed.Footprint,
                    },
                },
            },
            extent: [placed.Footprint.Width, placed.Footprint.Height],
            format: placed.Footprint.Format,
            depth: false,
        }
    }
}

impl Drop for CopyEnd {
    fn drop(&mut self) {
        unsafe { ManuallyDrop::drop(&mut self.location.pResource) };
    }
}

pub(super) fn upload_texture(
    list: &ID3D12GraphicsCommandList,
    texture: &ID3D12Resource,
    state: D3D12_RESOURCE_STATES,
    upload: &ID3D12Resource,
    footprints: impl Iterator<Item = D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
) {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, D3D12_RESOURCE_STATE_COPY_DEST,
    };

    let transition = |before: D3D12_RESOURCE_STATES, after: D3D12_RESOURCE_STATES| {
        let desc = GuestTransition {
            object: ptr::null(),
            subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
            before: before.0,
            after: after.0,
        };
        let barrier = TranslatedBarrier::Transition(desc, texture).native();
        unsafe { list.ResourceBarrier(std::slice::from_ref(&barrier)) };
        let resource = unsafe { ManuallyDrop::into_inner(barrier.Anonymous.Transition) }.pResource;
        drop(ManuallyDrop::into_inner(resource));
    };
    transition(state, D3D12_RESOURCE_STATE_COPY_DEST);
    for (index, footprint) in footprints.enumerate() {
        let source = CopyEnd::buffer(upload, footprint.Offset, footprint);
        let destination =
            CopyEnd::texture(texture, index as u32, source.extent, source.format, false);
        unsafe { list.CopyTextureRegion(&destination.location, 0, 0, 0, &source.location, None) };
    }
    transition(D3D12_RESOURCE_STATE_COPY_DEST, state);
}

fn copied_extent(
    source: [u32; 2],
    region: Option<&D3D12_BOX>,
    block: [u32; 2],
) -> Option<[u32; 2]> {
    let Some(region) = region else {
        return Some(source);
    };
    if !region.left.is_multiple_of(block[0])
        || !region.right.is_multiple_of(block[0])
        || !region.top.is_multiple_of(block[1])
        || !region.bottom.is_multiple_of(block[1])
        || region.left >= region.right
        || region.top >= region.bottom
        || (region.front, region.back) != (0, 1)
        || region.right > source[0]
        || region.bottom > source[1]
    {
        return None;
    }
    Some([region.right - region.left, region.bottom - region.top])
}

fn fits(origin: u32, length: u32, limit: u32) -> bool {
    origin.checked_add(length).is_some_and(|end| end <= limit)
}

unsafe fn record_texture_copy(
    list: &List,
    destination: &GuestCopyLocation,
    origin: [u32; 2],
    source: &GuestCopyLocation,
    region: Option<&D3D12_BOX>,
) -> Option<()> {
    let parent = list.parent.as_ptr();
    let device = unsafe { &*parent };
    if source.object == destination.object
        && let Some(index) = source.subresource()
        && destination.subresource() == Some(index)
    {
        return None;
    }
    let to = if let Some(index) = destination.subresource() {
        let (host, desc) = unsafe { resource::copy_texture(destination.object, parent) }?;
        let depth = texture::is_depth(desc);
        CopyEnd::texture(
            host,
            index,
            texture::extent(desc, index)?,
            texture::copy_format(device, desc, index)?,
            depth,
        )
    } else {
        let placed = destination.footprint()?;
        let offset = placed.Offset;
        let bytes = texture::footprint_bytes(device, &placed.Footprint)?;
        let host =
            unsafe { resource::copy_destination(destination.object, parent, offset, bytes) }?;
        CopyEnd::buffer(host, offset, placed)
    };
    let (source_extent, source_format, source_depth) = if let Some(index) = source.subresource() {
        let (_, desc) = unsafe { resource::copy_texture(source.object, parent) }?;
        (
            texture::extent(desc, index)?,
            texture::copy_format(device, desc, index)?,
            texture::is_depth(desc),
        )
    } else {
        let placed = source.footprint()?;
        (
            [placed.Footprint.Width, placed.Footprint.Height],
            placed.Footprint.Format,
            false,
        )
    };
    if (source_depth || to.depth) && (region.is_some() || origin != [0, 0]) {
        return None;
    }
    let block = texture::block_extent(to.format);
    if !texture::copy_compatible(to.format, source_format)
        || !origin[0].is_multiple_of(block[0])
        || !origin[1].is_multiple_of(block[1])
    {
        return None;
    }
    let copied = copied_extent(source_extent, region, block)?;
    if !fits(origin[0], copied[0], to.extent[0]) || !fits(origin[1], copied[1], to.extent[1]) {
        return None;
    }
    let mut recording = list.recording.lock().ok()?;
    if recording.closed {
        return None;
    }
    let from = if let Some(index) = source.subresource() {
        let (host, _) = unsafe { resource::copy_texture(source.object, parent) }?;
        recording.allocator.hold_upload(host).ok()?;
        CopyEnd::texture(host, index, source_extent, source_format, source_depth)
    } else {
        destination.subresource()?;
        let placed = source.footprint()?;
        let offset = placed.Offset;
        let bytes = texture::footprint_bytes(device, &placed.Footprint)?;
        let backing = unsafe { resource::copy_source(source.object, parent, offset, bytes) }?;
        let (host, offset) = recording.copy_source(device, backing, offset, bytes)?;
        CopyEnd::buffer(&host, offset, placed)
    };
    recording
        .allocator
        .hold_upload(to.location.pResource.as_ref()?)
        .ok()?;
    unsafe {
        recording.native.list.CopyTextureRegion(
            &to.location,
            origin[0],
            origin[1],
            0,
            &from.location,
            region.map(std::ptr::from_ref),
        )
    };
    recording.pending_cache_sync = false;
    Some(())
}

unsafe extern "system" fn resolve_subresource(
    this: *const List,
    destination: *const c_void,
    destination_index: u32,
    source: *const c_void,
    source_index: u32,
    format: DXGI_FORMAT,
) {
    let list = unsafe { &*this };
    let parent = list.parent.as_ptr();
    let device = unsafe { &*parent };
    let valid = || {
        let (source, src) = unsafe { resource::copy_texture(source, parent) }?;
        let (destination, dst) = unsafe { resource::copy_texture(destination, parent) }?;
        let extent = |desc: &windows::Win32::Graphics::Direct3D12::D3D12_RESOURCE_DESC,
                      index: u32| {
            let mip = index % u32::from(desc.MipLevels.max(1));
            ((desc.Width >> mip).max(1), (desc.Height >> mip).max(1))
        };
        if list.guest.kind != D3D12_COMMAND_LIST_TYPE_DIRECT
            || src.SampleDesc.Count <= 1
            || dst.SampleDesc.Count != 1
            || dst.Dimension != src.Dimension
            || texture::is_depth(src)
            || texture::is_depth(dst)
            || texture::view_format(src.Format, format) != Some(format)
            || texture::view_format(dst.Format, format) != Some(format)
            || source_index >= texture::subresource_count(src)
            || destination_index >= texture::subresource_count(dst)
            || extent(src, source_index) != extent(dst, destination_index)
            || !texture::supports(
                device,
                format,
                windows::Win32::Graphics::Direct3D12::D3D12_FORMAT_SUPPORT1_MULTISAMPLE_RESOLVE,
            )
        {
            return None;
        }
        let recording = list.recording.lock().ok()?;
        if recording.closed {
            return None;
        }
        recording.allocator.hold_upload(source).ok()?;
        recording.allocator.hold_upload(destination).ok()?;
        unsafe {
            recording.native.list.ResolveSubresource(
                destination,
                destination_index,
                source,
                source_index,
                format,
            )
        };
        Some(())
    };
    if valid().is_none() {
        unsupported_slot::<COMMAND_LIST, 19>();
    }
}

unsafe extern "system" fn copy_texture_region(
    this: *const List,
    destination: *const GuestCopyLocation,
    x: u32,
    y: u32,
    z: u32,
    source: *const GuestCopyLocation,
    region: *const D3D12_BOX,
) {
    let list = unsafe { &*this };
    let readable = !destination.is_null()
        && destination.is_aligned()
        && !source.is_null()
        && source.is_aligned()
        && region.is_aligned()
        && z == 0
        && matches!(
            list.guest.kind,
            D3D12_COMMAND_LIST_TYPE_DIRECT
                | D3D12_COMMAND_LIST_TYPE_COMPUTE
                | D3D12_COMMAND_LIST_TYPE_COPY
        );
    if !readable
        || unsafe { record_texture_copy(list, &*destination, [x, y], &*source, region.as_ref()) }
            .is_none()
    {
        unsupported_slot::<COMMAND_LIST, 16>();
    }
}

unsafe extern "system" fn sync_wait(
    this: *const List,
    flags: u32,
    control: u32,
    address: u64,
    size: u64,
) {
    let list = unsafe { &*this };
    if (control, address, size) != (0, 0, GLOBAL_PIPELINE_RANGE_SIZE)
        || !matches!(
            (list.guest.kind, flags),
            (D3D12_COMMAND_LIST_TYPE_DIRECT, GLOBAL_WAIT_WITH_CACHE_FLAGS)
                | (D3D12_COMMAND_LIST_TYPE_COMPUTE, GLOBAL_COMPUTE_WAIT_FLAGS)
        )
    {
        unsupported_slot::<COMMAND_LIST, 132>();
    }
    let Ok(mut recording) = list.recording.lock() else {
        unsupported_slot::<COMMAND_LIST, 132>();
    };
    let Some(barriers) = recording.native.barriers.as_ref() else {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 132>();
    };
    if recording.closed {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 132>();
    }
    let global = D3D12_GLOBAL_BARRIER {
        SyncBefore: D3D12_BARRIER_SYNC_ALL,
        SyncAfter: D3D12_BARRIER_SYNC_ALL,
        AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
        AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
    };
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_GLOBAL,
        NumBarriers: 1,
        Anonymous: D3D12_BARRIER_GROUP_0 {
            pGlobalBarriers: &raw const global,
        },
    };
    unsafe { barriers.Barrier(&[group]) };
    recording.pending_cache_sync = true;
}

unsafe extern "system" fn sync_cache(
    this: *const List,
    flags: u32,
    control: u32,
    address: u64,
    size: u64,
) {
    let list = unsafe { &*this };
    let request = (list.guest.kind, flags, control);
    let texture_cache = request
        == (
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            TEXTURE_CACHE_FLAGS,
            TEXTURE_CACHE_CONTROL,
        );
    let paired = matches!(
        request,
        (
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            DIRECT_CACHE_SYNC_FLAGS,
            DIRECT_CACHE_SYNC_CONTROL
        ) | (
            D3D12_COMMAND_LIST_TYPE_COMPUTE,
            COMPUTE_CACHE_SYNC_FLAGS,
            COMPUTE_CACHE_SYNC_CONTROL
        )
    );
    if (address, size) != (0, GLOBAL_PIPELINE_RANGE_SIZE) || !(texture_cache || paired) {
        unsupported_slot::<COMMAND_LIST, 131>();
    }
    let covered = list.recording.lock().is_ok_and(|mut recording| {
        !recording.closed && (texture_cache || std::mem::take(&mut recording.pending_cache_sync))
    });
    if !covered {
        unsupported_slot::<COMMAND_LIST, 131>();
    }
}

unsafe fn read_rects(count: u32, rects: *const RECT, extent: [u32; 2]) -> Option<Vec<RECT>> {
    if count == 0 {
        return Some(Vec::new());
    }
    if rects.is_null() || !rects.is_aligned() {
        return None;
    }
    let rects = unsafe { std::slice::from_raw_parts(rects, count as usize) };
    let [width, height] = extent.map(|edge| i32::try_from(edge).unwrap_or(i32::MAX));
    rects
        .iter()
        .all(|rect| {
            0 <= rect.left
                && rect.left < rect.right
                && rect.right <= width
                && 0 <= rect.top
                && rect.top < rect.bottom
                && rect.bottom <= height
        })
        .then(|| rects.to_vec())
}

impl List {
    fn record_clear(
        &self,
        handle: usize,
        depth: bool,
        count: u32,
        rects: *const RECT,
        clear: impl FnOnce(&ID3D12GraphicsCommandList, &views::HostTarget, Option<&[RECT]>) -> bool,
    ) -> Option<()> {
        if self.guest.kind != D3D12_COMMAND_LIST_TYPE_DIRECT {
            return None;
        }
        let target = views::host_target(unsafe { &*self.parent.as_ptr() }, handle, depth)?;
        let rects = unsafe { read_rects(count, rects, target.extent) }?;
        let mut recording = self.recording.lock().ok()?;
        if recording.closed {
            return None;
        }
        recording.targets.try_reserve(1).ok()?;
        recording.allocator.hold_upload(&target.resource).ok()?;
        let rects = (!rects.is_empty()).then_some(rects.as_slice());
        if !clear(&recording.native.list, &target, rects) {
            return None;
        }
        recording.targets.push(target.heap);
        recording.pending_cache_sync = false;
        Some(())
    }
}

unsafe extern "system" fn clear_render(
    this: *const List,
    handle: usize,
    color: *const [f32; 4],
    count: u32,
    rects: *const RECT,
) {
    let color = if color.is_aligned() {
        unsafe { color.as_ref() }
    } else {
        None
    };
    let color = color.filter(|color| color.iter().all(|value| !value.is_nan()));
    let recorded = color.and_then(|color| {
        unsafe { &*this }.record_clear(handle, false, count, rects, |list, target, rects| {
            unsafe { list.ClearRenderTargetView(target.handle, color, rects) };
            true
        })
    });
    if recorded.is_none() {
        unsupported_slot::<COMMAND_LIST, 52>();
    }
}

unsafe extern "system" fn clear_depth(
    this: *const List,
    handle: usize,
    flags: u32,
    depth: f32,
    stencil: u8,
    count: u32,
    rects: *const RECT,
) {
    let valid = (1..=DEPTH_CLEAR | STENCIL_CLEAR).contains(&flags)
        && (flags & DEPTH_CLEAR == 0 || (0.0..=1.0).contains(&depth));
    let recorded = valid
        .then(|| {
            unsafe { &*this }.record_clear(handle, true, count, rects, |list, target, rects| {
                if target.read_only & flags != 0 || (flags & STENCIL_CLEAR != 0 && !target.stencil)
                {
                    return false;
                }
                let flags = D3D12_CLEAR_FLAGS(flags as i32);
                unsafe { list.ClearDepthStencilView(target.handle, flags, depth, stencil, rects) };
                true
            })
        })
        .flatten();
    if recorded.is_none() {
        unsupported_slot::<COMMAND_LIST, 51>();
    }
}
