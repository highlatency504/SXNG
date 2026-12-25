use std::{collections::BTreeMap, ffi::c_void, ops::Range};

use windows::{
    Win32::Graphics::Direct3D12::{
        D3D12_QUERY_TYPE, D3D12_QUERY_TYPE_TIMESTAMP, ID3D12QueryHeap, ID3D12Resource,
    },
    core::Interface,
};

use super::{COMMAND_LIST, List, resource, unsupported_slot};
use crate::query_heap::Heap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Active(D3D12_QUERY_TYPE),
    Complete(D3D12_QUERY_TYPE),
}

struct TrackedHeap {
    native: ID3D12QueryHeap,
    slots: BTreeMap<u32, Slot>,
}

#[derive(Default)]
pub(super) struct Queries {
    heaps: BTreeMap<usize, TrackedHeap>,
    destinations: Vec<ID3D12Resource>,
    active: usize,
}

pub(super) struct RetainedQueries {
    _heaps: Vec<ID3D12QueryHeap>,
    _destinations: Vec<ID3D12Resource>,
}

impl Queries {
    fn track(&mut self, heap: &Heap) -> &mut TrackedHeap {
        self.heaps
            .entry(heap.native.as_raw() as usize)
            .or_insert_with(|| TrackedHeap {
                native: heap.native.clone(),
                slots: BTreeMap::new(),
            })
    }

    pub(super) fn balanced(&self) -> bool {
        self.active == 0
    }

    pub(super) fn snapshot(&self) -> RetainedQueries {
        RetainedQueries {
            _heaps: self
                .heaps
                .values()
                .map(|heap| heap.native.clone())
                .collect(),
            _destinations: self.destinations.clone(),
        }
    }

    fn complete(&self, heap: &Heap, kind: D3D12_QUERY_TYPE, range: Range<u32>) -> bool {
        let expected = range.len();
        self.heaps
            .get(&(heap.native.as_raw() as usize))
            .is_some_and(|tracked| {
                tracked
                    .slots
                    .range(range)
                    .take_while(|(_, slot)| **slot == Slot::Complete(kind))
                    .count()
                    == expected
            })
    }
}

pub(super) unsafe extern "system" fn begin(
    this: *const List,
    heap: *const c_void,
    kind: D3D12_QUERY_TYPE,
    index: u32,
) {
    let list = unsafe { &*this };
    let Some(heap) =
        (unsafe { Heap::acquire(heap, list.parent.as_ptr(), list.guest.kind, kind, index, 1) })
    else {
        unsupported_slot::<COMMAND_LIST, 28>();
    };
    let Ok(mut recording) = list.recording.lock() else {
        unsupported_slot::<COMMAND_LIST, 28>();
    };
    if recording.closed || kind == D3D12_QUERY_TYPE_TIMESTAMP {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 28>();
    }
    let slots = &mut recording.queries.track(heap).slots;
    if matches!(slots.get(&index), Some(Slot::Active(_))) {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 28>();
    }
    slots.insert(index, Slot::Active(kind));
    recording.queries.active += 1;
    unsafe { recording.native.list.BeginQuery(&heap.native, kind, index) };
    recording.pending_cache_sync = false;
}

pub(super) unsafe extern "system" fn end(
    this: *const List,
    heap: *const c_void,
    kind: D3D12_QUERY_TYPE,
    index: u32,
) {
    let list = unsafe { &*this };
    let Some(heap) =
        (unsafe { Heap::acquire(heap, list.parent.as_ptr(), list.guest.kind, kind, index, 1) })
    else {
        unsupported_slot::<COMMAND_LIST, 29>();
    };
    let Ok(mut recording) = list.recording.lock() else {
        unsupported_slot::<COMMAND_LIST, 29>();
    };
    if recording.closed {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 29>();
    }
    let slots = &mut recording.queries.track(heap).slots;
    let paired = kind != D3D12_QUERY_TYPE_TIMESTAMP;
    if paired && slots.get(&index) != Some(&Slot::Active(kind)) {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 29>();
    }
    slots.insert(index, Slot::Complete(kind));
    recording.queries.active -= usize::from(paired);
    unsafe { recording.native.list.EndQuery(&heap.native, kind, index) };
    recording.pending_cache_sync = false;
}

pub(super) unsafe extern "system" fn resolve(
    this: *const List,
    heap: *const c_void,
    kind: D3D12_QUERY_TYPE,
    first: u32,
    count: u32,
    output: *const c_void,
    offset: u64,
) {
    let list = unsafe { &*this };
    let parent = list.parent.as_ptr();
    let Some(heap) = (unsafe { Heap::acquire(heap, parent, list.guest.kind, kind, first, count) })
    else {
        unsupported_slot::<COMMAND_LIST, 30>();
    };
    if count == 0 {
        return;
    }
    let Some(destination) =
        (unsafe { resource::copy_destination(output, parent, offset, u64::from(count) * 8) })
    else {
        unsupported_slot::<COMMAND_LIST, 30>();
    };
    let Ok(mut recording) = list.recording.lock() else {
        unsupported_slot::<COMMAND_LIST, 30>();
    };
    if recording.closed
        || !offset.is_multiple_of(8)
        || !recording.queries.complete(heap, kind, first..first + count)
        || recording.queries.destinations.try_reserve(1).is_err()
    {
        drop(recording);
        unsupported_slot::<COMMAND_LIST, 30>();
    }
    unsafe {
        recording.native.list.ResolveQueryData(
            &heap.native,
            kind,
            first,
            count,
            destination,
            offset,
        );
    }
    recording.queries.destinations.push(destination.clone());
    recording.pending_cache_sync = false;
}
