use std::{
    fs::File,
    os::windows::io::{FromRawHandle, IntoRawHandle},
    ptr,
    sync::{Mutex, atomic::AtomicU32},
};

use windows_sys::{
    Win32::{
        Foundation::{
            E_INVALIDARG, E_NOINTERFACE, E_POINTER, ERROR_INVALID_HANDLE, GENERIC_READ,
            GetLastError, HANDLE, INVALID_HANDLE_VALUE, S_OK, SetLastError,
        },
        Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, OPEN_EXISTING},
    },
    core::GUID,
};

use super::factory::{
    FileRegistration, IUNKNOWN, Out, Reserved, add_reference, remove_reference, same_interface,
    unsupported,
};

const XBOX_FILE: GUID = GUID::from_u128(0x43704f9f_27c6_4a9f_8815_d16527894df4);

#[repr(C)]
struct StorageFile {
    vtable: &'static Vtable,
    references: AtomicU32,
    file: Mutex<Option<File>>,
    registration: FileRegistration,
}

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(*mut StorageFile, *const GUID, Out) -> i32,
    retain: unsafe extern "system" fn(*const StorageFile) -> u32,
    release: unsafe extern "system" fn(*mut StorageFile) -> u32,
    close: unsafe extern "system" fn(*const StorageFile),
    get_handle: unsafe extern "system" fn(*const StorageFile) -> HANDLE,
    reserved: [Reserved; 3],
}

const _: () = {
    assert!(std::mem::offset_of!(StorageFile, vtable) == 0);
    assert!(size_of::<Vtable>() == 0x40);
};

static VTABLE: Vtable = Vtable {
    query,
    retain,
    release,
    close,
    get_handle,
    reserved: [unsupported; 3],
};

pub(super) unsafe fn open(path: *const u16, iid: *const GUID, out: Out) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if path.is_null() {
        return E_INVALIDARG;
    }
    if !same_interface(iid, &XBOX_FILE) {
        return E_NOINTERFACE;
    }
    let handle = unsafe {
        CreateFileW(
            path,
            GENERIC_READ,
            FILE_SHARE_READ,
            ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let error = unsafe { GetLastError() };
        return (0x8007_0000 | error & 0xffff) as i32;
    }
    let file = unsafe { File::from_raw_handle(handle) };
    let object = Box::new(StorageFile {
        vtable: &VTABLE,
        references: AtomicU32::new(1),
        file: Mutex::new(Some(file)),
        registration: FileRegistration::acquire(),
    });
    unsafe { out.write(Box::into_raw(object).cast()) };
    S_OK
}

unsafe extern "system" fn query(this: *mut StorageFile, iid: *const GUID, out: Out) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if !same_interface(iid, &XBOX_FILE) && !same_interface(iid, &IUNKNOWN) {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: *const StorageFile) -> u32 {
    add_reference(&unsafe { &*this }.references)
}

unsafe extern "system" fn release(this: *mut StorageFile) -> u32 {
    let remaining = remove_reference(&unsafe { &*this }.references);
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn close(this: *const StorageFile) {
    let mut file = unsafe { &*this }
        .file
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    file.take();
}

unsafe extern "system" fn get_handle(this: *const StorageFile) -> HANDLE {
    let file = unsafe { &*this }
        .file
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(file) = file.as_ref() else {
        unsafe { SetLastError(ERROR_INVALID_HANDLE) };
        return INVALID_HANDLE_VALUE;
    };
    match file.try_clone() {
        Ok(handle) => handle.into_raw_handle(),
        Err(error) => {
            let code = error
                .raw_os_error()
                .map_or(ERROR_INVALID_HANDLE, |value| value as u32);
            unsafe { SetLastError(code) };
            INVALID_HANDLE_VALUE
        }
    }
}
