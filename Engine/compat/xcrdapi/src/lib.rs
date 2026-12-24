#![cfg(all(windows, target_arch = "x86_64"))]

mod abi;
mod event;
mod factory;
mod failure;
mod fence;
mod memory;
mod metrics;
mod object;
mod pages;
mod queue;
mod queue_object;
mod request;
mod scheduler;
mod staging;
mod status_array;
mod storage_file;
mod transfer;

use std::{
    ffi::c_void,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
};

use windows_sys::core::GUID;

#[unsafe(export_name = "DStorageGetFactory")]
unsafe extern "system" fn storage_factory(iid: *const GUID, out: *mut *mut c_void) -> i32 {
    unsafe { factory::open(iid, out) }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wait<'a, T>(condition: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    condition
        .wait(guard)
        .unwrap_or_else(PoisonError::into_inner)
}
