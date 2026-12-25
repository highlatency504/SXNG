use std::{
    collections::BTreeMap,
    ffi::c_void,
    mem::ManuallyDrop,
    ops::Range,
    ptr, slice,
    sync::{Arc, Mutex},
};

use sxng_command_state::{
    Access, AccessMode, AllocatorId, Barrier, ByteRange, Capabilities, CompletionPoint,
    DeviceState, ListId, MemoryClass, PlannedReadback, PublicationOutcome, QueueKind,
    ReadbackBarrier, ReadbackCopy, ReadbackStatus, ReadbackTicket, ResourceDesc, ResourceId,
    ResourceKind, State, Subresources, UavOrdering,
};
use windows::{
    Win32::Graphics::{Direct3D12::*, Dxgi::Common::DXGI_SAMPLE_DESC},
    core::Interface,
};
use windows_sys::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, S_OK};

use super::{
    device::Device,
    resource,
    submission::{self, Flight},
    upload::AddressRead,
};

#[repr(C)]
struct GraphicsWriteSpan {
    offset: usize,
    bytes: usize,
    data: *const c_void,
}

#[link(name = "xmem", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngCaptureGraphicsWriteRange(address: usize, bytes: usize, out: *mut u64) -> i32;
    fn SxngCaptureGraphicsValue(address: usize, bytes: usize, out: *mut u64) -> i32;
    fn SxngReadCapturedGraphicsValue(token: u64, out: *mut u64) -> i32;
    fn SxngCancelGraphicsWriteRange(token: u64) -> i32;
    fn SxngValidateGraphicsWriteCapture(token: u64) -> i32;
    fn SxngPublishGraphicsValue(token: u64, value: u64) -> i32;
    fn SxngPublishGraphicsWriteRange(
        token: u64,
        spans: *const GraphicsWriteSpan,
        count: usize,
    ) -> i32;
}

pub(super) struct Capture(Option<u64>);

impl Capture {
    fn new(address: usize, bytes: usize) -> Result<Self, i32> {
        Self::with(address, bytes, SxngCaptureGraphicsWriteRange)
    }

    pub(super) fn value(address: usize, bytes: usize) -> Result<Self, i32> {
        Self::with(address, bytes, SxngCaptureGraphicsValue)
    }

    pub(super) fn read_value(&self) -> Result<u64, i32> {
        let token = self.0.ok_or(E_INVALIDARG)?;
        let mut value = 0;
        let status = unsafe { SxngReadCapturedGraphicsValue(token, &mut value) };
        if status == S_OK {
            Ok(value)
        } else {
            Err(status)
        }
    }

    fn with(
        address: usize,
        bytes: usize,
        capture: unsafe extern "system" fn(usize, usize, *mut u64) -> i32,
    ) -> Result<Self, i32> {
        let mut token = 0;
        let status = unsafe { capture(address, bytes, &mut token) };
        if status != S_OK {
            return Err(status);
        }
        Ok(Self(Some(token)))
    }

    fn publish(&mut self, data: *const c_void, bytes: usize) -> Result<(), i32> {
        let token = self.0.take().ok_or(E_INVALIDARG)?;
        let span = GraphicsWriteSpan {
            offset: 0,
            bytes,
            data,
        };
        let status = unsafe { SxngPublishGraphicsWriteRange(token, &span, 1) };
        if status == S_OK { Ok(()) } else { Err(status) }
    }

    fn publish_value(&mut self, value: u64) -> Result<(), i32> {
        let token = self.0.take().ok_or(E_INVALIDARG)?;
        let status = unsafe { SxngPublishGraphicsValue(token, value) };
        if status == S_OK { Ok(()) } else { Err(status) }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(token) = self.0.take() {
            let _ = unsafe { SxngCancelGraphicsWriteRange(token) };
        }
    }
}

pub(super) struct AddressBuffer {
    base: usize,
    bytes: u64,
    shadow: Mutex<Option<Arc<Shadow>>>,
}

impl AddressBuffer {
    pub(super) fn new(base: usize, bytes: u64) -> Self {
        Self {
            base,
            bytes,
            shadow: Mutex::new(None),
        }
    }

    pub(super) fn base(&self) -> usize {
        self.base
    }

    pub(super) fn existing_shadow(&self) -> Result<Option<Arc<Shadow>>, i32> {
        Ok(self.shadow.lock().map_err(|_| E_FAIL)?.clone())
    }

    pub(super) fn shadow(&self, device: &Device) -> Result<Arc<Shadow>, i32> {
        if !device.supports_enhanced_barriers() {
            return Err(E_NOTIMPL);
        }
        let mut slot = self.shadow.lock().map_err(|_| E_FAIL)?;
        if let Some(shadow) = slot.as_ref() {
            return Ok(shadow.clone());
        }
        let shadow = device
            .commands
            .lock()?
            .register_shadow(self.base, self.bytes)?;
        *slot = Some(shadow.clone());
        Ok(shadow)
    }
}

pub(super) struct Shadow {
    pub id: ResourceId,
    pub native: ID3D12Resource,
    base: usize,
    bytes: u64,
}

impl Shadow {
    pub(super) fn create(
        host: &ID3D12Device,
        tracker: &mut DeviceState<Flight>,
        base: usize,
        bytes: u64,
    ) -> Result<Self, i32> {
        let native = buffer(
            host,
            bytes,
            D3D12_HEAP_TYPE_DEFAULT,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COMMON,
        )?;
        let id = tracker
            .register_enhanced_resource(
                tracked_buffer(bytes, MemoryClass::Device),
                sxng_command_state::Layout::Undefined,
            )
            .map_err(submission::hresult)?;
        Ok(Self {
            id,
            native,
            base,
            bytes,
        })
    }

    fn guest_range(&self, range: ByteRange) -> Range<usize> {
        let start = self.base + range.offset() as usize;
        start..start + range.bytes() as usize
    }
}

#[derive(Clone, Copy)]
pub(super) enum BufferRead {
    Constant,
    Indirect,
    Index,
    Vertex,
}

impl BufferRead {
    fn state(self) -> State {
        match self {
            Self::Constant | Self::Vertex => State::VERTEX_CONSTANT,
            Self::Indirect => State::INDIRECT_ARGUMENT,
            Self::Index => State::INDEX,
        }
    }

    fn visibility(self) -> (D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS) {
        match self {
            Self::Constant => (
                D3D12_BARRIER_SYNC_ALL_SHADING,
                D3D12_BARRIER_ACCESS_CONSTANT_BUFFER,
            ),
            Self::Indirect => (
                D3D12_BARRIER_SYNC_EXECUTE_INDIRECT,
                D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT,
            ),
            Self::Index => (
                D3D12_BARRIER_SYNC_INDEX_INPUT,
                D3D12_BARRIER_ACCESS_INDEX_BUFFER,
            ),
            Self::Vertex => (
                D3D12_BARRIER_SYNC_VERTEX_SHADING,
                D3D12_BARRIER_ACCESS_VERTEX_BUFFER,
            ),
        }
    }
}

pub(super) struct ShadowUse {
    pub shadow: Arc<Shadow>,
    pub range: ByteRange,
    pub writes: bool,
    buffer_read: Option<BufferRead>,
}

impl ShadowUse {
    pub(super) fn new(shadow: Arc<Shadow>, offset: u64, bytes: u64, writes: bool) -> Option<Self> {
        if offset.checked_add(bytes)? > shadow.bytes {
            return None;
        }
        Some(Self {
            shadow,
            range: ByteRange::new(offset, bytes).ok()?,
            writes,
            buffer_read: None,
        })
    }

    pub(super) fn buffer(
        shadow: Arc<Shadow>,
        offset: u64,
        bytes: u64,
        read: BufferRead,
    ) -> Option<Self> {
        let mut usage = Self::new(shadow, offset, bytes, false)?;
        usage.buffer_read = Some(read);
        Some(usage)
    }

    fn access(&self, read_state: State) -> Access {
        let id = self.shadow.id;
        let access = if self.writes {
            Access::uav(
                id,
                Subresources::All,
                AccessMode::ReadWrite,
                UavOrdering::Required,
            )
        } else {
            Access::read(
                id,
                Subresources::All,
                self.buffer_read.map_or(read_state, BufferRead::state),
            )
        };
        access.with_buffer_range(self.range)
    }
}

pub(super) enum ShaderCall {
    Dispatch([u32; 3]),
    IndirectDispatch,
    Draw,
    Indexed(Option<(u32, u32)>),
    Mesh,
}

fn buffer_read_sync(kind: D3D12_COMMAND_LIST_TYPE) -> D3D12_BARRIER_SYNC {
    let common = shader_sync(kind) | D3D12_BARRIER_SYNC_EXECUTE_INDIRECT;
    if kind == D3D12_COMMAND_LIST_TYPE_DIRECT {
        common | D3D12_BARRIER_SYNC_INDEX_INPUT
    } else {
        common
    }
}

pub(super) fn record_shader_work(
    tracker: &mut DeviceState<Flight>,
    list: ListId,
    native: &ID3D12GraphicsCommandList7,
    call: ShaderCall,
    uses: &[&ShadowUse],
) -> Result<(), i32> {
    if uses.is_empty() {
        return Ok(());
    }
    let (read_state, after_sync) = match call {
        ShaderCall::Dispatch(_) | ShaderCall::IndirectDispatch => {
            (State::NON_PIXEL_SHADER, D3D12_BARRIER_SYNC_COMPUTE_SHADING)
        }
        ShaderCall::Draw | ShaderCall::Indexed(_) | ShaderCall::Mesh => (
            State::NON_PIXEL_SHADER
                .combine_reads(State::PIXEL_SHADER)
                .map_err(submission::hresult)?,
            D3D12_BARRIER_SYNC_ALL_SHADING,
        ),
    };
    let mut resources =
        BTreeMap::<ResourceId, (&Shadow, D3D12_BARRIER_SYNC, D3D12_BARRIER_ACCESS)>::new();
    let mut accesses = Vec::new();
    accesses
        .try_reserve_exact(uses.len())
        .map_err(|_| E_OUTOFMEMORY)?;
    for usage in uses {
        let (sync, access) = match usage.buffer_read {
            Some(read) => read.visibility(),
            None if usage.writes => (after_sync, D3D12_BARRIER_ACCESS_UNORDERED_ACCESS),
            None => (after_sync, D3D12_BARRIER_ACCESS_SHADER_RESOURCE),
        };
        resources
            .entry(usage.shadow.id)
            .and_modify(|entry| {
                entry.1 |= sync;
                entry.2 |= access;
            })
            .or_insert((&usage.shadow, sync, access));
        accesses.push(usage.access(read_state));
    }
    let mut barriers = Vec::new();
    barriers
        .try_reserve_exact(resources.len())
        .map_err(|_| E_OUTOFMEMORY)?;
    barriers.extend(resources.keys().map(|&id| Barrier::EnhancedBuffer(id)));
    match call {
        ShaderCall::Dispatch(groups) => {
            tracker.record_dispatch_with_barriers(list, groups, &barriers, &accesses)
        }
        ShaderCall::IndirectDispatch => {
            tracker.record_indirect_dispatch_with_barriers(list, &barriers, &accesses)
        }
        ShaderCall::Draw | ShaderCall::Indexed(_) | ShaderCall::Mesh => {
            tracker.record_draw_with_barriers(list, &barriers, &accesses)
        }
    }
    .map_err(submission::hresult)?;
    let kind = unsafe { native.GetType() };
    let before_sync = D3D12_BARRIER_SYNC_COPY | buffer_read_sync(kind);
    let mut before_access = D3D12_BARRIER_ACCESS_COPY_DEST
        | D3D12_BARRIER_ACCESS_UNORDERED_ACCESS
        | D3D12_BARRIER_ACCESS_SHADER_RESOURCE
        | D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT;
    if kind == D3D12_COMMAND_LIST_TYPE_DIRECT {
        before_access |= D3D12_BARRIER_ACCESS_INDEX_BUFFER | D3D12_BARRIER_ACCESS_VERTEX_BUFFER;
    }
    for (shadow, sync, after) in resources.values() {
        buffer_barrier(
            native,
            &shadow.native,
            before_sync,
            before_access,
            *sync,
            *after,
        );
    }
    Ok(())
}

fn shader_sync(kind: D3D12_COMMAND_LIST_TYPE) -> D3D12_BARRIER_SYNC {
    if kind == D3D12_COMMAND_LIST_TYPE_DIRECT {
        D3D12_BARRIER_SYNC_ALL_SHADING
    } else {
        D3D12_BARRIER_SYNC_COMPUTE_SHADING
    }
}

fn buffer_barrier(
    list: &ID3D12GraphicsCommandList7,
    resource: &ID3D12Resource,
    before_sync: D3D12_BARRIER_SYNC,
    before_access: D3D12_BARRIER_ACCESS,
    after_sync: D3D12_BARRIER_SYNC,
    after_access: D3D12_BARRIER_ACCESS,
) {
    let mut barrier = D3D12_BUFFER_BARRIER {
        SyncBefore: before_sync,
        SyncAfter: after_sync,
        AccessBefore: before_access,
        AccessAfter: after_access,
        pResource: ManuallyDrop::new(Some(resource.clone())),
        Offset: 0,
        Size: u64::MAX,
    };
    let group = D3D12_BARRIER_GROUP {
        Type: D3D12_BARRIER_TYPE_BUFFER,
        NumBarriers: 1,
        Anonymous: D3D12_BARRIER_GROUP_0 {
            pBufferBarriers: &raw const barrier,
        },
    };
    unsafe {
        list.Barrier(&[group]);
        ManuallyDrop::drop(&mut barrier.pResource);
    }
}

fn buffer(
    host: &ID3D12Device,
    bytes: u64,
    kind: D3D12_HEAP_TYPE,
    flags: D3D12_RESOURCE_FLAGS,
    state: D3D12_RESOURCE_STATES,
) -> Result<ID3D12Resource, i32> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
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
    resource::committed_on(host, &resource::heap_properties(kind), &desc, state, None)
}

fn tracked_buffer(bytes: u64, memory: MemoryClass) -> ResourceDesc {
    ResourceDesc {
        kind: ResourceKind::Buffer { bytes },
        memory,
        capabilities: Capabilities {
            shader_resource: memory == MemoryClass::Device,
            unordered_access: memory == MemoryClass::Device,
            ..Default::default()
        },
        initial: match memory {
            MemoryClass::Device => State::COMMON,
            MemoryClass::Upload => State::GENERIC_READ,
            MemoryClass::Readback => State::COPY_DEST,
        },
        placement: None,
    }
}

pub(super) struct PendingWrite {
    resource: Option<ResourceId>,
    pub guest: Range<usize>,
    pub point: CompletionPoint,
    token: u64,
}

#[derive(Clone)]
pub(super) struct ValueWrite {
    address: usize,
    bytes: usize,
    source: ValueSource,
}

#[derive(Clone)]
enum ValueSource {
    Literal(u64),
    Timestamp(ID3D12QueryHeap, u32),
}

impl ValueWrite {
    pub(super) fn new(address: usize, bytes: usize, value: u64) -> Option<Self> {
        (matches!(bytes, 4 | 8)
            && address.is_multiple_of(bytes)
            && resource::graphics_readable_range(address, bytes))
        .then_some(Self {
            address,
            bytes,
            source: ValueSource::Literal(value),
        })
    }

    pub(super) fn use_timestamp(&mut self, heap: ID3D12QueryHeap, index: u32) {
        self.source = ValueSource::Timestamp(heap, index);
    }

    fn range(&self) -> Range<usize> {
        self.address..self.address + self.bytes
    }
}

pub(super) fn can_publish(point: CompletionPoint, pending: &[PendingWrite]) -> bool {
    let Some(first) = pending.iter().position(|write| write.point == point) else {
        return true;
    };
    pending[first..]
        .iter()
        .take_while(|write| write.point == point)
        .all(|write| {
            !pending[..first].iter().any(|earlier| {
                earlier.resource == write.resource && overlaps(&earlier.guest, &write.guest)
            })
        })
}

pub(super) struct ShadowPlan {
    shadow: Arc<Shadow>,
    uploads: Vec<ByteRange>,
    writes: Vec<ByteRange>,
    reused: Vec<u64>,
}

fn normalize(ranges: &mut Vec<ByteRange>) {
    ranges.sort_unstable_by_key(|range| range.offset());
    let mut count = 0;
    for index in 0..ranges.len() {
        let range = ranges[index];
        if count > 0 {
            let last = &mut ranges[count - 1];
            let end = last.offset() + last.bytes();
            if range.offset() <= end {
                *last = ByteRange::new(
                    last.offset(),
                    end.max(range.offset() + range.bytes()) - last.offset(),
                )
                .unwrap();
                continue;
            }
        }
        ranges[count] = range;
        count += 1;
    }
    ranges.truncate(count);
}

fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn subtract(ranges: &mut Vec<ByteRange>, blocked: ByteRange) {
    let mut index = 0;
    while index < ranges.len() {
        let range = ranges[index];
        if !range.overlaps(blocked) {
            index += 1;
            continue;
        }
        ranges.swap_remove(index);
        if range.offset() < blocked.offset() {
            ranges.push(ByteRange::new(range.offset(), blocked.offset() - range.offset()).unwrap());
        }
        let end = range.offset() + range.bytes();
        let blocked_end = blocked.offset() + blocked.bytes();
        if blocked_end < end {
            ranges.push(ByteRange::new(blocked_end, end - blocked_end).unwrap());
        }
    }
}

pub(super) fn plan<'a>(
    uses: impl Iterator<Item = &'a ShadowUse>,
    staged_reads: impl Iterator<Item = Range<usize>>,
    values: &[ValueWrite],
    pending: &[PendingWrite],
) -> Result<Vec<ShadowPlan>, i32> {
    if values.iter().any(|write| {
        pending
            .iter()
            .any(|active| active.resource.is_some() && overlaps(&write.range(), &active.guest))
    }) {
        return Err(E_INVALIDARG);
    }
    let mut plans = BTreeMap::<ResourceId, ShadowPlan>::new();
    for usage in uses {
        let plan = plans.entry(usage.shadow.id).or_insert_with(|| ShadowPlan {
            shadow: usage.shadow.clone(),
            uploads: Vec::new(),
            writes: Vec::new(),
            reused: Vec::new(),
        });
        plan.uploads.push(usage.range);
        if usage.writes {
            plan.writes.push(usage.range);
        }
    }
    let mut plans: Vec<_> = plans.into_values().collect();
    for plan in &mut plans {
        normalize(&mut plan.uploads);
        normalize(&mut plan.writes);
        if plan.uploads.iter().any(|&range| {
            let guest = plan.shadow.guest_range(range);
            values.iter().any(|write| overlaps(&guest, &write.range()))
        }) {
            return Err(E_INVALIDARG);
        }
    }
    for (index, plan) in plans.iter().enumerate() {
        for &written in &plan.writes {
            let guest = plan.shadow.guest_range(written);
            if plans.iter().enumerate().any(|(other, plan)| {
                other != index
                    && plan
                        .uploads
                        .iter()
                        .any(|&range| overlaps(&guest, &plan.shadow.guest_range(range)))
            }) {
                return Err(E_INVALIDARG);
            }
        }
    }
    for staged in staged_reads {
        if pending
            .iter()
            .any(|active| overlaps(&active.guest, &staged))
            || plans.iter().any(|plan| {
                plan.writes
                    .iter()
                    .any(|&range| overlaps(&plan.shadow.guest_range(range), &staged))
            })
            || values.iter().any(|write| overlaps(&write.range(), &staged))
        {
            return Err(E_INVALIDARG);
        }
    }
    for plan in &mut plans {
        let mut blocked_ranges = Vec::new();
        for active in pending {
            if !plan
                .uploads
                .iter()
                .any(|&range| overlaps(&plan.shadow.guest_range(range), &active.guest))
            {
                continue;
            }
            if Some(plan.shadow.id) != active.resource {
                return Err(E_INVALIDARG);
            }
            let offset = active
                .guest
                .start
                .checked_sub(plan.shadow.base)
                .ok_or(E_INVALIDARG)?;
            let blocked = ByteRange::new(offset as u64, active.guest.len() as u64)
                .map_err(submission::hresult)?;
            blocked_ranges.push(blocked);
            plan.reused.push(active.token);
        }
        for blocked in blocked_ranges {
            subtract(&mut plan.uploads, blocked);
        }
        normalize(&mut plan.uploads);
    }
    Ok(plans)
}

struct Upload {
    id: ResourceId,
    shadow: Arc<Shadow>,
    range: ByteRange,
    read: AddressRead,
}

struct Download {
    id: ResourceId,
    shadow: Arc<Shadow>,
    range: ByteRange,
    native: ID3D12Resource,
    capture: Capture,
    ticket: Option<ReadbackTicket>,
}

impl Download {
    fn copy(&self) -> ReadbackCopy {
        ReadbackCopy {
            source: self.shadow.id,
            source_offset: self.range.offset(),
            destination: self.id,
            destination_offset: 0,
            bytes: self.range.bytes(),
        }
    }

    fn publish(&mut self, tracker: &DeviceState<Flight>) -> Result<(), i32> {
        let ticket = self.ticket.ok_or(E_FAIL)?;
        if tracker
            .readback_status(ticket)
            .map_err(submission::hresult)?
            != ReadbackStatus::Ready
        {
            return Err(E_FAIL);
        }
        let bytes = self.range.bytes() as usize;
        let mut mapped = ptr::null_mut();
        let range = D3D12_RANGE {
            Begin: 0,
            End: bytes,
        };
        unsafe { self.native.Map(0, Some(&range), Some(&mut mapped)) }
            .map_err(|error| error.code().0)?;
        let result = if mapped.is_null() {
            Err(E_FAIL)
        } else {
            self.capture.publish(mapped, bytes)
        };
        unsafe {
            self.native
                .Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }))
        };
        result
    }
}

struct NativeList {
    _allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
}

impl NativeList {
    fn new(host: &ID3D12Device, kind: D3D12_COMMAND_LIST_TYPE) -> Result<Self, i32> {
        let allocator: ID3D12CommandAllocator =
            unsafe { host.CreateCommandAllocator(kind) }.map_err(|error| error.code().0)?;
        let list =
            unsafe { host.CreateCommandList(1, kind, &allocator, None::<&ID3D12PipelineState>) }
                .map_err(|error| error.code().0)?;
        Ok(Self {
            _allocator: allocator,
            list,
        })
    }
}

struct TimestampResults {
    native: ID3D12Resource,
    count: usize,
}

impl TimestampResults {
    fn map(&self) -> Result<MappedTimestamps<'_>, i32> {
        let mut data = ptr::null_mut::<c_void>();
        let range = D3D12_RANGE {
            Begin: 0,
            End: self.count * size_of::<u64>(),
        };
        unsafe { self.native.Map(0, Some(&range), Some(&mut data)) }
            .map_err(|error| error.code().0)?;
        let data = data.cast::<u64>();
        if data.is_null() || !data.is_aligned() {
            unsafe { self.native.Unmap(0, Some(&D3D12_RANGE::default())) };
            return Err(E_FAIL);
        }
        Ok(MappedTimestamps {
            native: &self.native,
            values: unsafe { slice::from_raw_parts(data, self.count) },
        })
    }
}

struct MappedTimestamps<'a> {
    native: &'a ID3D12Resource,
    values: &'a [u64],
}

impl Drop for MappedTimestamps<'_> {
    fn drop(&mut self) {
        unsafe { self.native.Unmap(0, Some(&D3D12_RANGE::default())) };
    }
}

#[derive(Default)]
pub(super) struct Transfers {
    uploads: Vec<Upload>,
    downloads: Vec<Download>,
    values: Vec<(ValueWrite, Capture)>,
    prelude: Option<NativeList>,
    prelude_ids: Option<(AllocatorId, ListId)>,
    tail: Option<NativeList>,
    timestamps: Option<TimestampResults>,
    reused: Vec<u64>,
}

impl Transfers {
    pub(super) fn prepare(
        tracker: &mut DeviceState<Flight>,
        host: &ID3D12Device,
        native_kind: D3D12_COMMAND_LIST_TYPE,
        kind: QueueKind,
        plans: Vec<ShadowPlan>,
        values: Vec<ValueWrite>,
    ) -> Result<Self, i32> {
        let mut transfers = Self::default();
        transfers
            .values
            .try_reserve_exact(values.len())
            .map_err(|_| E_OUTOFMEMORY)?;
        for value in values {
            let capture = Capture::value(value.address, value.bytes)?;
            transfers.values.push((value, capture));
        }
        if let Err(error) = transfers.prepare_inner(tracker, host, native_kind, kind, plans) {
            transfers.release(tracker);
            return Err(error);
        }
        Ok(transfers)
    }

    fn prepare_inner(
        &mut self,
        tracker: &mut DeviceState<Flight>,
        host: &ID3D12Device,
        native_kind: D3D12_COMMAND_LIST_TYPE,
        kind: QueueKind,
        plans: Vec<ShadowPlan>,
    ) -> Result<(), i32> {
        let upload_count = plans.iter().map(|plan| plan.uploads.len()).sum();
        let download_count = plans.iter().map(|plan| plan.writes.len()).sum();
        self.uploads
            .try_reserve_exact(upload_count)
            .map_err(|_| E_OUTOFMEMORY)?;
        self.downloads
            .try_reserve_exact(download_count)
            .map_err(|_| E_OUTOFMEMORY)?;
        for plan in plans {
            self.reused.extend(plan.reused);
            for range in plan.writes {
                let guest = plan.shadow.guest_range(range);
                let capture = Capture::new(guest.start, guest.len())?;
                let native = buffer(
                    host,
                    range.bytes(),
                    D3D12_HEAP_TYPE_READBACK,
                    D3D12_RESOURCE_FLAG_NONE,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                )?;
                let id = tracker
                    .register_resource(tracked_buffer(range.bytes(), MemoryClass::Readback))
                    .map_err(submission::hresult)?;
                self.downloads.push(Download {
                    id,
                    shadow: plan.shadow.clone(),
                    range,
                    native,
                    capture,
                    ticket: None,
                });
            }
            for range in plan.uploads {
                let guest = plan.shadow.guest_range(range);
                let read = AddressRead::new_on(host, guest.start, guest.len())?;
                let id = tracker
                    .register_resource(tracked_buffer(range.bytes(), MemoryClass::Upload))
                    .map_err(submission::hresult)?;
                self.uploads.push(Upload {
                    id,
                    shadow: plan.shadow.clone(),
                    range,
                    read,
                });
            }
        }
        if self.uploads.is_empty() {
            return Ok(());
        }
        let allocator = tracker
            .create_allocator(kind)
            .map_err(submission::hresult)?;
        let list = match tracker.create_list(kind, allocator) {
            Ok(list) => list,
            Err(error) => {
                let _ = tracker.release_allocator(allocator);
                return Err(submission::hresult(error));
            }
        };
        self.prelude_ids = Some((allocator, list));
        let native = NativeList::new(host, native_kind)?;
        for upload in &self.uploads {
            tracker
                .record_copy_buffer(
                    list,
                    upload.shadow.id,
                    upload.range.offset(),
                    upload.id,
                    0,
                    upload.range.bytes(),
                )
                .map_err(submission::hresult)?;
            unsafe {
                native.list.CopyBufferRegion(
                    &upload.shadow.native,
                    upload.range.offset(),
                    &upload.read.resource,
                    0,
                    upload.range.bytes(),
                )
            };
        }
        tracker.close_list(list).map_err(submission::hresult)?;
        unsafe { native.list.Close() }.map_err(|error| error.code().0)?;
        self.prelude = Some(native);
        Ok(())
    }

    pub(super) fn prelude_id(&self) -> Option<ListId> {
        self.prelude_ids.map(|(_, list)| list)
    }

    pub(super) fn prelude(&self) -> Option<&ID3D12GraphicsCommandList> {
        self.prelude.as_ref().map(|native| &native.list)
    }

    pub(super) fn tail(&self) -> Option<&ID3D12GraphicsCommandList> {
        self.tail.as_ref().map(|native| &native.list)
    }

    pub(super) fn copies(&self) -> Vec<ReadbackCopy> {
        self.downloads.iter().map(Download::copy).collect()
    }

    pub(super) fn write_count(&self) -> usize {
        self.downloads.len() + self.values.len()
    }

    pub(super) fn refresh(&self) -> Result<(), i32> {
        for &token in &self.reused {
            let result = unsafe { SxngValidateGraphicsWriteCapture(token) };
            if result != S_OK {
                return Err(result);
            }
        }
        for upload in &self.uploads {
            upload.read.refresh()?;
        }
        Ok(())
    }

    pub(super) fn record_tail(
        &mut self,
        host: &ID3D12Device,
        kind: D3D12_COMMAND_LIST_TYPE,
        plan: &[PlannedReadback],
        tickets: &[ReadbackTicket],
    ) -> Result<(), i32> {
        if plan.len() != self.downloads.len() || plan.len() != tickets.len() {
            return Err(E_INVALIDARG);
        }
        let queries = self
            .values
            .iter()
            .filter_map(|(write, _)| match &write.source {
                ValueSource::Timestamp(heap, index) => Some((heap, *index)),
                ValueSource::Literal(_) => None,
            });
        let query_count = queries.clone().count();
        if plan.is_empty() && query_count == 0 {
            return Ok(());
        }
        let tail = NativeList::new(host, kind)?;
        let enhanced = if plan.is_empty() {
            None
        } else {
            Some(
                tail.list
                    .cast::<ID3D12GraphicsCommandList7>()
                    .map_err(|error| error.code().0)?,
            )
        };
        for ((copy, ticket), download) in plan.iter().zip(tickets).zip(&mut self.downloads) {
            if copy.copy != download.copy() || ticket.destination() != download.id {
                return Err(E_INVALIDARG);
            }
            if let Some(barrier) = copy.barrier {
                let ReadbackBarrier::EnhancedBuffer {
                    resource,
                    producers,
                } = barrier
                else {
                    return Err(E_INVALIDARG);
                };
                if resource != download.shadow.id {
                    return Err(E_INVALIDARG);
                }
                let mut sync = D3D12_BARRIER_SYNC_NONE;
                let mut access = D3D12_BARRIER_ACCESS_COMMON;
                if producers.shader_uav {
                    sync |= shader_sync(kind);
                    access |= D3D12_BARRIER_ACCESS_UNORDERED_ACCESS;
                }
                if producers.copy_destination {
                    sync |= D3D12_BARRIER_SYNC_COPY;
                    access |= D3D12_BARRIER_ACCESS_COPY_DEST;
                }
                if producers.other_write {
                    sync = D3D12_BARRIER_SYNC_ALL;
                    access = D3D12_BARRIER_ACCESS_COMMON;
                }
                buffer_barrier(
                    enhanced.as_ref().ok_or(E_INVALIDARG)?,
                    &download.shadow.native,
                    sync,
                    access,
                    D3D12_BARRIER_SYNC_COPY,
                    D3D12_BARRIER_ACCESS_COPY_SOURCE,
                );
            }
            unsafe {
                tail.list.CopyBufferRegion(
                    &download.native,
                    0,
                    &download.shadow.native,
                    download.range.offset(),
                    download.range.bytes(),
                )
            };
            download.ticket = Some(*ticket);
        }
        if query_count != 0 {
            let bytes = query_count
                .checked_mul(size_of::<u64>())
                .ok_or(E_OUTOFMEMORY)?;
            let native = buffer(
                host,
                bytes as u64,
                D3D12_HEAP_TYPE_READBACK,
                D3D12_RESOURCE_FLAG_NONE,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )?;
            for (offset, (heap, index)) in queries.enumerate() {
                unsafe {
                    tail.list.ResolveQueryData(
                        heap,
                        D3D12_QUERY_TYPE_TIMESTAMP,
                        index,
                        1,
                        &native,
                        (offset * size_of::<u64>()) as u64,
                    );
                }
            }
            self.timestamps = Some(TimestampResults {
                native,
                count: query_count,
            });
        }
        unsafe { tail.list.Close() }.map_err(|error| error.code().0)?;
        self.tail = Some(tail);
        Ok(())
    }

    pub(super) fn append_pending(&self, point: CompletionPoint, pending: &mut Vec<PendingWrite>) {
        pending.extend(self.downloads.iter().map(|download| PendingWrite {
            resource: Some(download.shadow.id),
            guest: download.shadow.guest_range(download.range),
            point,
            token: download.capture.0.unwrap(),
        }));
        pending.extend(self.values.iter().map(|(value, capture)| PendingWrite {
            resource: None,
            guest: value.range(),
            point,
            token: capture.0.unwrap(),
        }));
    }

    pub(super) fn publish_and_release(
        mut self,
        tracker: &mut DeviceState<Flight>,
        point: CompletionPoint,
    ) -> Result<(), i32> {
        let mut outcome = PublicationOutcome::Published;
        for download in &mut self.downloads {
            if download.publish(tracker).is_err() {
                outcome = PublicationOutcome::Failed;
            }
        }
        {
            let timestamps = self
                .timestamps
                .as_ref()
                .and_then(|results| results.map().ok());
            let mut samples = timestamps
                .as_ref()
                .into_iter()
                .flat_map(|mapped| mapped.values);
            for (write, capture) in &mut self.values {
                let value = match &write.source {
                    ValueSource::Literal(value) => Some(*value),
                    ValueSource::Timestamp(..) => samples.next().copied(),
                };
                if value.is_none_or(|value| capture.publish_value(value).is_err()) {
                    outcome = PublicationOutcome::Failed;
                }
            }
        }
        let result = if self.write_count() == 0 {
            Ok(())
        } else {
            tracker
                .finish_publication(point, outcome)
                .map_err(submission::hresult)
        };
        self.release(tracker);
        result
    }

    pub(super) fn release(&mut self, tracker: &mut DeviceState<Flight>) {
        if let Some((allocator, list)) = self.prelude_ids.take() {
            let _ = tracker.release_list(list);
            let _ = tracker.release_allocator(allocator);
        }
        for upload in &self.uploads {
            let _ = tracker.retire_resource(upload.id);
        }
        for download in &self.downloads {
            let _ = tracker.retire_resource(download.id);
        }
    }
}
