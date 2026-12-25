use std::sync::Mutex;

use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_OK};

use super::device::{Device, DeviceRef};

#[derive(Default)]
pub(super) struct Pool(Mutex<State>);

#[derive(Default)]
struct State {
    limit: Option<u64>,
    started: bool,
    reserved: u64,
    used: u64,
}

#[derive(Default)]
#[repr(C)]
struct Snapshot {
    limit: u64,
    used: u64,
}

impl Pool {
    fn configure(&self, limit: u64) -> Result<(), i32> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match state.limit {
            Some(current) if limit == current => Ok(()),
            None if limit != 0 && !state.started => {
                state.limit = Some(limit);
                Ok(())
            }
            _ => Err(E_INVALIDARG),
        }
    }

    pub(super) fn reserve(
        &self,
        footprint: impl FnOnce() -> Option<u64>,
    ) -> Result<Option<Reservation<'_>>, i32> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.started = true;
        let Some(limit) = state.limit else {
            return Ok(None);
        };
        let bytes = footprint().ok_or(E_NOTIMPL)?;
        let reserved = state.reserved.checked_add(bytes).ok_or(E_OUTOFMEMORY)?;
        if reserved > limit {
            return Err(E_OUTOFMEMORY);
        }
        state.reserved = reserved;
        Ok(Some(Reservation { pool: self, bytes }))
    }

    pub(super) fn release(&self, bytes: u64) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        state.reserved -= bytes;
        state.used -= bytes;
    }

    fn snapshot(&self) -> Result<Snapshot, i32> {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        Ok(Snapshot {
            limit: state.limit.ok_or(E_NOTIMPL)?,
            used: state.used,
        })
    }
}

pub(super) struct Reservation<'a> {
    pool: &'a Pool,
    bytes: u64,
}

impl Reservation<'_> {
    pub(super) fn commit(mut self) -> u64 {
        let mut state = self.pool.0.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = std::mem::take(&mut self.bytes);
        state.used += bytes;
        bytes
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if self.bytes != 0 {
            self.pool
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .reserved -= self.bytes;
        }
    }
}

#[unsafe(export_name = "SxngConfigureDisplayBudget")]
unsafe extern "system" fn configure(device: *mut Device, limit: u64) -> i32 {
    let Some(device) = (unsafe { DeviceRef::acquire(device) }) else {
        return E_INVALIDARG;
    };
    unsafe { &*device.as_ptr() }
        .display_budget
        .configure(limit)
        .err()
        .unwrap_or(S_OK)
}

#[unsafe(export_name = "SxngGetDisplayBudget")]
unsafe extern "system" fn snapshot(device: *mut Device, out: *mut Snapshot) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(Snapshot::default()) };
    let Some(device) = (unsafe { DeviceRef::acquire(device) }) else {
        return E_INVALIDARG;
    };
    match unsafe { &*device.as_ptr() }.display_budget.snapshot() {
        Ok(value) => {
            unsafe { out.write(value) };
            S_OK
        }
        Err(error) => error,
    }
}
