use std::{
    ffi::c_void,
    slice,
    sync::Mutex,
    thread::{self, ThreadId},
    time::Instant,
};

use super::{
    files::{Files, MAX_NAME_BYTES, MAX_TRANSFER_BYTES},
    threads::{ThreadEntry, Threads},
};

const CLOCK_SERVICE: u64 = 1 << 0;
const THREAD_SERVICE: u64 = 1 << 1;
const FILE_SERVICE: u64 = 1 << 2;
pub(super) const AVAILABLE_SERVICES: u64 = CLOCK_SERVICE | THREAD_SERVICE | FILE_SERVICE;
pub(super) const PROCESS_SERVICES: u64 = CLOCK_SERVICE | FILE_SERVICE;

#[repr(u32)]
#[derive(Clone, Copy)]
pub(super) enum Status {
    Ok = 0,
    InvalidArgument = 1,
    InvalidHandle = 2,
    Io = 3,
    Timeout = 4,
    Limit = 5,
    WrongThread = 6,
    InvalidPath = 7,
    AlreadyExists = 8,
    NotFound = 9,
    AccessDenied = 10,
}

#[repr(C)]
pub(super) struct ServicesV1 {
    context: *mut c_void,
    monotonic_ns: unsafe extern "system" fn(*mut c_void) -> u64,
    thread_start:
        unsafe extern "system" fn(*mut c_void, Option<ThreadEntry>, u64, *mut u32) -> Status,
    thread_wait: unsafe extern "system" fn(*mut c_void, u32, u32, *mut u32) -> Status,
    file_open: unsafe extern "system" fn(*mut c_void, *const u8, u32, u32, *mut u32) -> Status,
    file_read: unsafe extern "system" fn(*mut c_void, u32, *mut u8, u32, *mut u32) -> Status,
    file_write: unsafe extern "system" fn(*mut c_void, u32, *const u8, u32, *mut u32) -> Status,
    file_close: unsafe extern "system" fn(*mut c_void, u32) -> Status,
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[repr(C)]
pub(super) struct ObservationV1 {
    process_id: u32,
    marker: u32,
    value: u64,
}

impl ObservationV1 {
    pub(super) fn new(process_id: u32, marker: u32, value: u64) -> Self {
        Self {
            process_id,
            marker,
            value,
        }
    }
}

pub(super) struct Session {
    owner: ThreadId,
    state: Mutex<SessionState>,
}

struct SessionState {
    threads: Threads,
    files: Files,
    clock: Clock,
}

pub(super) struct Clock {
    started: Instant,
    pub(super) calls: u64,
    pub(super) last_ns: u64,
}

impl Clock {
    pub(super) fn new() -> Self {
        Self {
            started: Instant::now(),
            calls: 0,
            last_ns: 0,
        }
    }

    pub(super) fn sample(&mut self) -> u64 {
        self.calls = self.calls.saturating_add(1);
        self.last_ns = u64::try_from(self.started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.last_ns
    }
}

pub(super) struct SessionSummary {
    pub(super) clock_calls: u64,
    pub(super) clock_last_ns: u64,
    pub(super) threads_joined: usize,
    pub(super) files_closed: usize,
}

impl Session {
    pub(super) fn new(files: Files) -> Self {
        Self {
            owner: thread::current().id(),
            state: Mutex::new(SessionState {
                threads: Threads::new(),
                files,
                clock: Clock::new(),
            }),
        }
    }

    pub(super) fn services(&self) -> ServicesV1 {
        ServicesV1 {
            context: std::ptr::from_ref(self).cast_mut().cast(),
            monotonic_ns,
            thread_start,
            thread_wait,
            file_open,
            file_read,
            file_write,
            file_close,
        }
    }

    pub(super) fn finish(&self) -> SessionSummary {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        SessionSummary {
            threads_joined: state.threads.finish(),
            files_closed: state.files.finish(),
            clock_calls: state.clock.calls,
            clock_last_ns: state.clock.last_ns,
        }
    }
}

unsafe fn with_state<T>(
    context: *mut c_void,
    action: impl FnOnce(&mut SessionState) -> Result<T, Status>,
) -> Result<T, Status> {
    let session = unsafe { context.cast::<Session>().as_ref() }.ok_or(Status::InvalidArgument)?;
    if session.owner != thread::current().id() {
        return Err(Status::WrongThread);
    }
    let mut state = session.state.lock().map_err(|_| Status::Io)?;
    action(&mut state)
}

unsafe fn with_output(
    context: *mut c_void,
    output: *mut u32,
    action: impl FnOnce(&mut SessionState) -> Result<u32, Status>,
) -> Status {
    if output.is_null() {
        return Status::InvalidArgument;
    }
    match unsafe { with_state(context, action) } {
        Ok(value) => {
            unsafe { output.write(value) };
            Status::Ok
        }
        Err(status) => status,
    }
}

unsafe extern "system" fn monotonic_ns(context: *mut c_void) -> u64 {
    unsafe { with_state(context, |state| Ok(state.clock.sample())) }.unwrap_or_default()
}

unsafe extern "system" fn thread_start(
    context: *mut c_void,
    entry: Option<ThreadEntry>,
    argument: u64,
    id: *mut u32,
) -> Status {
    let Some(entry) = entry else {
        return Status::InvalidArgument;
    };
    unsafe { with_output(context, id, |state| state.threads.start(entry, argument)) }
}

unsafe extern "system" fn thread_wait(
    context: *mut c_void,
    id: u32,
    timeout_ms: u32,
    exit_code: *mut u32,
) -> Status {
    unsafe {
        with_output(context, exit_code, |state| {
            state.threads.wait(id, timeout_ms)
        })
    }
}

unsafe extern "system" fn file_open(
    context: *mut c_void,
    name: *const u8,
    length: u32,
    mode: u32,
    id: *mut u32,
) -> Status {
    if name.is_null() || !(1..=MAX_NAME_BYTES).contains(&length) {
        return Status::InvalidPath;
    }
    unsafe {
        with_output(context, id, |state| {
            let name = slice::from_raw_parts(name, length as usize);
            state.files.open(name, mode)
        })
    }
}

unsafe extern "system" fn file_read(
    context: *mut c_void,
    id: u32,
    buffer: *mut u8,
    length: u32,
    transferred: *mut u32,
) -> Status {
    if buffer.is_null() || length > MAX_TRANSFER_BYTES {
        return Status::InvalidArgument;
    }
    unsafe {
        with_output(context, transferred, |state| {
            let mut data = vec![0; length as usize];
            let count = state.files.read(id, &mut data)?;
            data.as_ptr().copy_to_nonoverlapping(buffer, count);
            Ok(count as u32)
        })
    }
}

unsafe extern "system" fn file_write(
    context: *mut c_void,
    id: u32,
    buffer: *const u8,
    length: u32,
    transferred: *mut u32,
) -> Status {
    if buffer.is_null() || length > MAX_TRANSFER_BYTES {
        return Status::InvalidArgument;
    }
    unsafe {
        with_output(context, transferred, |state| {
            let data = slice::from_raw_parts(buffer, length as usize);
            state.files.write(id, data).map(|count| count as u32)
        })
    }
}

unsafe extern "system" fn file_close(context: *mut c_void, id: u32) -> Status {
    match unsafe { with_state(context, |state| state.files.close(id)) } {
        Ok(()) => Status::Ok,
        Err(status) => status,
    }
}
