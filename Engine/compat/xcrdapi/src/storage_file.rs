use std::{
    ffi::{OsString, c_void},
    fs::File,
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, IntoRawHandle},
    },
    ptr,
    sync::{Arc, Condvar, Mutex, atomic::AtomicU32},
};

use windows_sys::{
    Win32::{
        Foundation::{
            E_INVALIDARG, E_NOINTERFACE, ERROR_INVALID_HANDLE, GENERIC_READ, HANDLE,
            INVALID_HANDLE_VALUE, S_OK, SetLastError,
        },
        Storage::FileSystem::{FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, ReOpenFile},
    },
    core::GUID,
};

use super::{
    factory::Registration,
    lock,
    metrics::{Held, METRICS, count},
    object::{
        IUNKNOWN, Out, Reserved, add_reference, from_win32, prepare_output, remove_reference,
        same_interface, unsupported,
    },
    wait,
};

const XBOX_FILE: GUID = GUID::from_u128(0x43704f9f_27c6_4a9f_8815_d16527894df4);

pub(super) struct FileCore {
    path: Box<[u16]>,
    state: Mutex<State>,
    idle: Condvar,
}

struct State {
    handles: Option<Handles>,
    outstanding: usize,
}

struct Handles {
    shared: File,
    overlapped: Arc<File>,
    _open: Held,
}

pub(super) struct FileUse {
    core: Arc<FileCore>,
    handle: Arc<File>,
}

impl FileCore {
    fn open(path: Box<[u16]>) -> io::Result<Self> {
        let shared = File::options()
            .access_mode(GENERIC_READ)
            .share_mode(FILE_SHARE_READ)
            .open(OsString::from_wide(&path))?;
        let overlapped = unsafe {
            ReOpenFile(
                shared.as_raw_handle(),
                GENERIC_READ,
                FILE_SHARE_READ,
                FILE_FLAG_OVERLAPPED,
            )
        };
        if overlapped == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let overlapped = Arc::new(unsafe { File::from_raw_handle(overlapped) });
        count(&METRICS.opened_files);
        Ok(Self {
            path,
            state: Mutex::new(State {
                handles: Some(Handles {
                    shared,
                    overlapped,
                    _open: METRICS.files.hold(1),
                }),
                outstanding: 0,
            }),
            idle: Condvar::new(),
        })
    }

    pub(super) fn path(&self) -> &[u16] {
        &self.path
    }

    pub(super) fn begin(self: &Arc<Self>) -> Result<FileUse, i32> {
        let mut state = lock(&self.state);
        let handle = state
            .handles
            .as_ref()
            .map(|handles| Arc::clone(&handles.overlapped))
            .ok_or(from_win32(ERROR_INVALID_HANDLE))?;
        state.outstanding += 1;
        Ok(FileUse {
            core: Arc::clone(self),
            handle,
        })
    }

    fn close(&self) {
        let mut state = lock(&self.state);
        let handles = state.handles.take();
        while state.outstanding != 0 {
            state = wait(&self.idle, state);
        }
        drop(state);
        drop(handles);
    }

    fn duplicate(&self) -> io::Result<HANDLE> {
        lock(&self.state)
            .handles
            .as_ref()
            .ok_or_else(|| io::Error::from_raw_os_error(ERROR_INVALID_HANDLE as i32))?
            .shared
            .try_clone()
            .map(IntoRawHandle::into_raw_handle)
    }
}

impl FileUse {
    pub(super) fn handle(&self) -> &File {
        &self.handle
    }
}

impl Drop for FileUse {
    fn drop(&mut self) {
        let mut state = lock(&self.core.state);
        state.outstanding -= 1;
        if state.outstanding == 0 {
            self.core.idle.notify_all();
        }
    }
}

#[repr(C)]
struct StorageFile {
    vtable: &'static Vtable,
    references: AtomicU32,
    core: Arc<FileCore>,
    registration: Registration,
}

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(*const StorageFile, *const GUID, Out) -> i32,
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
    let interface = match unsafe { prepare_output(iid, out) } {
        Ok(interface) => interface,
        Err(error) => return error,
    };
    if path.is_null() || !path.is_aligned() {
        return E_INVALIDARG;
    }
    if !same_interface(&interface, &XBOX_FILE) {
        return E_NOINTERFACE;
    }
    let registration = Registration::acquire();
    let core = match FileCore::open(unsafe { wide_string(path) }) {
        Ok(core) => Arc::new(core),
        Err(error) => {
            return error
                .raw_os_error()
                .map_or(E_INVALIDARG, |code| from_win32(code as u32));
        }
    };
    let object = Box::new(StorageFile {
        vtable: &VTABLE,
        references: AtomicU32::new(1),
        core,
        registration,
    });
    unsafe { out.write(Box::into_raw(object).cast()) };
    S_OK
}

pub(super) unsafe fn core(object: *mut c_void) -> Option<Arc<FileCore>> {
    let file = object.cast::<StorageFile>();
    if file.is_null() || !file.is_aligned() {
        return None;
    }
    let vtable = unsafe { file.cast::<*const Vtable>().read() };
    ptr::eq(vtable, &VTABLE).then(|| Arc::clone(unsafe { &(*file).core }))
}

unsafe fn wide_string(start: *const u16) -> Box<[u16]> {
    let mut length = 0;
    while unsafe { start.add(length).read() } != 0 {
        length += 1;
    }
    unsafe { std::slice::from_raw_parts(start, length) }.into()
}

unsafe extern "system" fn query(this: *const StorageFile, iid: *const GUID, out: Out) -> i32 {
    let requested = match unsafe { prepare_output(iid, out) } {
        Ok(requested) => requested,
        Err(error) => return error,
    };
    if !same_interface(&requested, &XBOX_FILE) && !same_interface(&requested, &IUNKNOWN) {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast_mut().cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: *const StorageFile) -> u32 {
    add_reference(unsafe { &(*this).references })
}

unsafe extern "system" fn release(this: *mut StorageFile) -> u32 {
    let remaining = remove_reference(unsafe { &(*this).references });
    if remaining == 0 {
        let object = unsafe { Box::from_raw(this) };
        object.core.close();
        drop(object.registration);
    }
    remaining
}

unsafe extern "system" fn close(this: *const StorageFile) {
    unsafe { &(*this).core }.close();
}

unsafe extern "system" fn get_handle(this: *const StorageFile) -> HANDLE {
    match unsafe { &(*this).core }.duplicate() {
        Ok(handle) => handle,
        Err(error) => {
            let code = error
                .raw_os_error()
                .map_or(ERROR_INVALID_HANDLE, |value| value as u32);
            unsafe { SetLastError(code) };
            INVALID_HANDLE_VALUE
        }
    }
}
