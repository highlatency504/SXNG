use super::{COMMAND_LIST, List, unsupported_slot, writeback::ValueWrite};

pub(super) const WRITE32: usize = 71;
pub(super) const WRITE64: usize = 72;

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
    if record(list, address, value, 8, flush, flags).is_none() {
        unsupported_slot::<COMMAND_LIST, WRITE64>();
    }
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
        recording.value_writes.try_reserve(1).ok()?;
        recording.value_writes.push(write);
        recording.pending_cache_sync = false;
        Some(())
    })
    .then_some(())
}
