use windows::Win32::Graphics::Direct3D12::{
    D3D12_QUERY_HEAP_DESC, D3D12_QUERY_HEAP_TYPE_TIMESTAMP, D3D12_QUERY_TYPE_TIMESTAMP,
    ID3D12QueryHeap,
};

use super::{COMMAND_LIST, List, unsupported_slot, writeback::ValueWrite};

pub(super) const WRITE32: usize = 71;
pub(super) const WRITE64: usize = 72;
const GPU_TIMESTAMP: u32 = 1;
const QUERIES_PER_HEAP: u32 = 64;

pub(super) struct TimestampQueries {
    heap: ID3D12QueryHeap,
    next: u32,
}

pub(super) unsafe extern "system" fn write32(
    this: *const List,
    address: usize,
    value: u32,
    flush: u32,
    flags: u32,
) {
    let list = unsafe { &*this };
    if record(list, address, u64::from(value), 4, flush, flags).is_none() {
        unsupported_slot::<COMMAND_LIST, WRITE32>();
    }
}

pub(super) unsafe extern "system" fn write64(
    this: *const List,
    address: usize,
    value: u64,
    flush: u32,
    flags: u32,
) {
    let list = unsafe { &*this };
    let result = if flags == GPU_TIMESTAMP && flush == 0 {
        record_timestamp(list, address)
    } else {
        record(list, address, value, 8, flush, flags)
    };
    if result.is_none() {
        unsupported_slot::<COMMAND_LIST, WRITE64>();
    }
}

fn record_timestamp(list: &List, address: usize) -> Option<()> {
    let mut write = ValueWrite::new(address, 8, 0)?;
    let device = unsafe { &*list.parent.as_ptr() };
    list.record_shader_state(|recording| {
        recording.native.value_writes.try_reserve(1).ok()?;
        if recording
            .native
            .timestamp_queries
            .as_ref()
            .is_none_or(|queries| queries.next == QUERIES_PER_HEAP)
        {
            let desc = D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                Count: QUERIES_PER_HEAP,
                NodeMask: 0,
            };
            let mut heap = None;
            unsafe { device.host.CreateQueryHeap(&desc, &mut heap) }.ok()?;
            recording.native.timestamp_queries = Some(TimestampQueries {
                heap: heap?,
                next: 0,
            });
        }
        let queries = recording.native.timestamp_queries.as_mut()?;
        let index = queries.next;
        queries.next += 1;
        unsafe {
            recording
                .native
                .list
                .EndQuery(&queries.heap, D3D12_QUERY_TYPE_TIMESTAMP, index)
        };
        write.use_timestamp(queries.heap.clone(), index);
        recording.native.value_writes.push(write);
        recording.pending_cache_sync = false;
        Some(())
    })
    .then_some(())
}

fn record(
    list: &List,
    address: usize,
    value: u64,
    bytes: usize,
    flush: u32,
    flags: u32,
) -> Option<()> {
    if flush != 0 || flags != 0 {
        return None;
    }
    let write = ValueWrite::new(address, bytes, value)?;
    list.record_shader_state(|recording| {
        recording.native.value_writes.try_reserve(1).ok()?;
        recording.native.value_writes.push(write);
        recording.pending_cache_sync = false;
        Some(())
    })
    .then_some(())
}
