use std::{ffi::c_void, ops::Range, slice};

use windows::Win32::Graphics::Direct3D12::*;

use super::{
    COMMAND_LIST, GuestTransition, List, TranslatedBarrier, emit_transitions, resource, texture,
    unsupported_slot,
};

pub(super) const SLOT: usize = 146;
const MAX_GROUPS: u32 = 256;
const MAX_BARRIERS: u32 = 1024;
const DIRECT_QUEUE_GENERIC_READ_COMPUTE_ACCESSIBLE: D3D12_BARRIER_LAYOUT = D3D12_BARRIER_LAYOUT(31);
const GRAPHICS_SYNC_BITS: i32 = 0x0180_ffff;
const GRAPHICS_ACCESS_BITS: i32 = D3D12_BARRIER_ACCESS_NO_ACCESS.0 | 0x0001_ffff;
const COMPUTE_SYNC_BITS: i32 = D3D12_BARRIER_SYNC_ALL.0
    | D3D12_BARRIER_SYNC_COMPUTE_SHADING.0
    | D3D12_BARRIER_SYNC_RAYTRACING.0
    | D3D12_BARRIER_SYNC_COPY.0
    | D3D12_BARRIER_SYNC_EXECUTE_INDIRECT.0
    | D3D12_BARRIER_SYNC_ALL_SHADING.0
    | D3D12_BARRIER_SYNC_NON_PIXEL_SHADING.0
    | D3D12_BARRIER_SYNC_EMIT_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO.0
    | D3D12_BARRIER_SYNC_CLEAR_UNORDERED_ACCESS_VIEW.0
    | D3D12_BARRIER_SYNC_BUILD_RAYTRACING_ACCELERATION_STRUCTURE.0
    | D3D12_BARRIER_SYNC_COPY_RAYTRACING_ACCELERATION_STRUCTURE.0;
const COMPUTE_ACCESS_BITS: i32 = D3D12_BARRIER_ACCESS_CONSTANT_BUFFER.0
    | D3D12_BARRIER_ACCESS_UNORDERED_ACCESS.0
    | D3D12_BARRIER_ACCESS_SHADER_RESOURCE.0
    | D3D12_BARRIER_ACCESS_INDIRECT_ARGUMENT.0
    | D3D12_BARRIER_ACCESS_COPY_DEST.0
    | D3D12_BARRIER_ACCESS_COPY_SOURCE.0
    | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_READ.0
    | D3D12_BARRIER_ACCESS_RAYTRACING_ACCELERATION_STRUCTURE_WRITE.0
    | D3D12_BARRIER_ACCESS_NO_ACCESS.0;

#[repr(C)]
pub(super) struct Group {
    kind: D3D12_BARRIER_TYPE,
    count: u32,
    records: *const c_void,
}

impl Group {
    unsafe fn records<T>(&self) -> Option<&[T]> {
        let records = self.records.cast::<T>();
        (self.count <= MAX_BARRIERS).then_some(())?;
        if self.count == 0 {
            return Some(&[]);
        }
        if records.is_null() || !records.is_aligned() {
            return None;
        }
        Some(unsafe { slice::from_raw_parts(records, self.count as usize) })
    }
}

#[repr(C)]
struct Texture {
    scope: D3D12_GLOBAL_BARRIER,
    before: D3D12_BARRIER_LAYOUT,
    after: D3D12_BARRIER_LAYOUT,
    resource: *const c_void,
    range: D3D12_BARRIER_SUBRESOURCE_RANGE,
    flags: D3D12_TEXTURE_BARRIER_FLAGS,
}

#[repr(C)]
struct Buffer {
    scope: D3D12_GLOBAL_BARRIER,
    resource: *const c_void,
    offset: u64,
    size: u64,
}

const _: () = {
    assert!(size_of::<Group>() == 16);
    assert!(size_of::<Texture>() == 64);
    assert!(size_of::<Buffer>() == 40);
    assert!(size_of::<D3D12_GLOBAL_BARRIER>() == 16);
};

enum Batch<'a> {
    Texture(Vec<TranslatedBarrier<'a>>),
    Memory(Vec<D3D12_GLOBAL_BARRIER>),
}

#[derive(Default)]
struct Prepared<'a>(Vec<Batch<'a>>);

impl<'a> Prepared<'a> {
    fn memory(&mut self, scope: D3D12_GLOBAL_BARRIER, kind: D3D12_COMMAND_LIST_TYPE) -> Option<()> {
        if !valid_scope(&scope, kind) {
            return None;
        }
        if !matches!(self.0.last(), Some(Batch::Memory(_))) {
            self.0.try_reserve(1).ok()?;
            self.0.push(Batch::Memory(Vec::new()));
        }
        let Some(Batch::Memory(scopes)) = self.0.last_mut() else {
            unreachable!()
        };
        scopes.try_reserve(1).ok()?;
        scopes.push(scope);
        Some(())
    }

    fn transitions(&mut self) -> Option<&mut Vec<TranslatedBarrier<'a>>> {
        if !matches!(self.0.last(), Some(Batch::Texture(_))) {
            self.0.try_reserve(1).ok()?;
            self.0.push(Batch::Texture(Vec::new()));
        }
        let Some(Batch::Texture(transitions)) = self.0.last_mut() else {
            unreachable!()
        };
        Some(transitions)
    }

    unsafe fn texture(&mut self, list: &List, record: &Texture) -> Option<()> {
        let kind = list.guest.kind;
        if record.flags != D3D12_TEXTURE_BARRIER_FLAG_NONE || !valid_scope(&record.scope, kind) {
            return None;
        }
        let states = [
            texture_state(record.before, kind)?,
            texture_state(record.after, kind)?,
        ];
        let (_, desc) = unsafe { resource::copy_texture(record.resource, list.parent.as_ptr()) }?;
        let host = unsafe {
            resource::transition_target(record.resource, list.parent.as_ptr(), u32::MAX, states)
        }?;
        let indices = texture_indices(desc, record.range)?;
        if states[0] == states[1] && states[0] != D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 {
            return self.memory(record.scope, kind);
        }
        let transitions = self.transitions()?;
        if states[0] == states[1] {
            transitions.try_reserve(1).ok()?;
            transitions.push(TranslatedBarrier::Uav(Some(host)));
            return Some(());
        }
        for subresource in indices {
            transitions.try_reserve(1).ok()?;
            transitions.push(TranslatedBarrier::Transition(
                GuestTransition {
                    object: record.resource,
                    subresource,
                    before: states[0],
                    after: states[1],
                },
                host,
            ));
        }
        Some(())
    }
}

fn valid_scope(scope: &D3D12_GLOBAL_BARRIER, kind: D3D12_COMMAND_LIST_TYPE) -> bool {
    let (sync_bits, access_bits) = if kind == D3D12_COMMAND_LIST_TYPE_COMPUTE {
        (COMPUTE_SYNC_BITS, COMPUTE_ACCESS_BITS)
    } else {
        (GRAPHICS_SYNC_BITS, GRAPHICS_ACCESS_BITS)
    };
    [
        (scope.SyncBefore, scope.AccessBefore),
        (scope.SyncAfter, scope.AccessAfter),
    ]
    .into_iter()
    .all(|(sync, access)| {
        sync.0 & !sync_bits == 0
            && access.0 & !access_bits == 0
            && (sync != D3D12_BARRIER_SYNC_NONE || access == D3D12_BARRIER_ACCESS_NO_ACCESS)
            && (access.0 & D3D12_BARRIER_ACCESS_NO_ACCESS.0 == 0
                || access == D3D12_BARRIER_ACCESS_NO_ACCESS)
    })
}

fn texture_state(layout: D3D12_BARRIER_LAYOUT, kind: D3D12_COMMAND_LIST_TYPE) -> Option<i32> {
    let canonical = match (kind, layout) {
        (D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COMMON)
        | (D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COMMON) => {
            D3D12_BARRIER_LAYOUT_COMMON
        }
        (
            D3D12_COMMAND_LIST_TYPE_DIRECT,
            D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_GENERIC_READ
            | DIRECT_QUEUE_GENERIC_READ_COMPUTE_ACCESSIBLE,
        ) => D3D12_BARRIER_LAYOUT_GENERIC_READ,
        (D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_UNORDERED_ACCESS)
        | (D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_UNORDERED_ACCESS) => {
            D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS
        }
        (D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_SHADER_RESOURCE) => {
            D3D12_BARRIER_LAYOUT_SHADER_RESOURCE
        }
        (D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COPY_SOURCE)
        | (D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COPY_SOURCE) => {
            D3D12_BARRIER_LAYOUT_COPY_SOURCE
        }
        (D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_BARRIER_LAYOUT_DIRECT_QUEUE_COPY_DEST)
        | (D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_COPY_DEST) => {
            D3D12_BARRIER_LAYOUT_COPY_DEST
        }
        (
            D3D12_COMMAND_LIST_TYPE_COMPUTE,
            D3D12_BARRIER_LAYOUT_COMPUTE_QUEUE_SHADER_RESOURCE
            | D3D12_BARRIER_LAYOUT_SHADER_RESOURCE,
        ) => return Some(D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE.0),
        (
            D3D12_COMMAND_LIST_TYPE_COMPUTE,
            D3D12_BARRIER_LAYOUT_RENDER_TARGET
            | D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_READ
            | D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE
            | D3D12_BARRIER_LAYOUT_RESOLVE_SOURCE
            | D3D12_BARRIER_LAYOUT_RESOLVE_DEST
            | D3D12_BARRIER_LAYOUT_GENERIC_READ,
        ) => return None,
        (_, layout) => layout,
    };
    texture::state_for_layout(canonical).map(|state| state.0)
}

fn span(start: u32, length: u32, limit: u32) -> Option<Range<u32>> {
    let end = start.checked_add(length)?;
    (start < end && end <= limit).then_some(start..end)
}

fn texture_indices(
    desc: &D3D12_RESOURCE_DESC,
    range: D3D12_BARRIER_SUBRESOURCE_RANGE,
) -> Option<impl Iterator<Item = u32>> {
    let mips = u32::from(desc.MipLevels);
    let layers = u32::from(desc.DepthOrArraySize);
    let planes = u32::from(texture::planes(desc));
    let first = range.IndexOrFirstMipLevel;
    let (single, m, l, p) = if range.NumMipLevels == 0 {
        (first == u32::MAX || first < mips * layers * planes).then_some(())?;
        (Some(first), 0..0, 0..0, 0..0)
    } else {
        (
            None,
            span(first, range.NumMipLevels, mips)?,
            span(range.FirstArraySlice, range.NumArraySlices, layers)?,
            span(range.FirstPlane, range.NumPlanes, planes)?,
        )
    };
    Some(single.into_iter().chain(p.flat_map(move |plane| {
        let m = m.clone();
        l.clone().flat_map(move |layer| {
            let base = (plane * layers + layer) * mips;
            m.clone().map(move |mip| base + mip)
        })
    })))
}

unsafe fn prepare<'a>(list: &List, groups: &[Group]) -> Option<Prepared<'a>> {
    let mut prepared = Prepared::default();
    for group in groups {
        match group.kind {
            D3D12_BARRIER_TYPE_TEXTURE => {
                for record in unsafe { group.records::<Texture>() }? {
                    unsafe { prepared.texture(list, record) }?;
                }
            }
            D3D12_BARRIER_TYPE_BUFFER => {
                for record in unsafe { group.records::<Buffer>() }? {
                    let size =
                        unsafe { resource::buffer_size(record.resource, list.parent.as_ptr()) }?;
                    if record.offset != 0 || (record.size != u64::MAX && record.size != size) {
                        return None;
                    }
                    prepared.memory(record.scope, list.guest.kind)?;
                }
            }
            D3D12_BARRIER_TYPE_GLOBAL => {
                for &scope in unsafe { group.records::<D3D12_GLOBAL_BARRIER>() }? {
                    prepared.memory(scope, list.guest.kind)?;
                }
            }
            _ => return None,
        }
    }
    Some(prepared)
}

unsafe fn record_groups(list: &List, groups: &[Group]) -> Option<()> {
    let mut recording = list.recording.lock().ok()?;
    if recording.closed {
        return None;
    }
    let prepared = unsafe { prepare(list, groups) }?;
    let mut most_transitions = 0;
    for batch in &prepared.0 {
        match batch {
            Batch::Memory(_) if recording.native.barriers.is_none() => return None,
            Batch::Memory(_) => {}
            Batch::Texture(transitions) => {
                for host in transitions.iter().filter_map(TranslatedBarrier::resource) {
                    recording.allocator.hold_upload(host).ok()?;
                }
                most_transitions = most_transitions.max(transitions.len());
            }
        }
    }
    let mut native = Vec::new();
    native.try_reserve_exact(most_transitions).ok()?;
    for batch in &prepared.0 {
        match batch {
            Batch::Texture(transitions) => {
                emit_transitions(&recording.native.list, transitions, &mut native)
            }
            Batch::Memory(scopes) => {
                let group = D3D12_BARRIER_GROUP {
                    Type: D3D12_BARRIER_TYPE_GLOBAL,
                    NumBarriers: u32::try_from(scopes.len()).ok()?,
                    Anonymous: D3D12_BARRIER_GROUP_0 {
                        pGlobalBarriers: scopes.as_ptr(),
                    },
                };
                unsafe { recording.native.barriers.as_ref()?.Barrier(&[group]) };
            }
        }
    }
    if !prepared.0.is_empty() {
        recording.pending_cache_sync = false;
    }
    Some(())
}

pub(super) unsafe extern "system" fn record(this: *const List, count: u32, groups: *const Group) {
    let list = unsafe { &*this };
    if count == 0 {
        return;
    }
    if count > MAX_GROUPS
        || groups.is_null()
        || !groups.is_aligned()
        || !matches!(
            list.guest.kind,
            D3D12_COMMAND_LIST_TYPE_DIRECT | D3D12_COMMAND_LIST_TYPE_COMPUTE
        )
        || (unsafe { record_groups(list, slice::from_raw_parts(groups, count as usize)) }).is_none()
    {
        unsupported_slot::<COMMAND_LIST, SLOT>();
    }
}
