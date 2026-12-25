#![cfg(all(windows, target_arch = "x86_64"))]

mod abi;
mod stream;

use std::{
    alloc::{Layout, alloc_zeroed, dealloc},
    collections::{HashMap, VecDeque},
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

use windows_sys::Win32::{
    Foundation::{
        CloseHandle, E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, E_POINTER, ERROR_INVALID_HANDLE, S_OK,
        SetLastError,
    },
    System::Threading::{CreateEventW, SetEvent},
};

use abi::*;
use stream::{Mode, Stream};

struct Memory {
    address: usize,
    layout: Layout,
}

impl Memory {
    fn new(size: usize) -> Result<Self, i32> {
        let layout = Layout::from_size_align(size, 16).map_err(|_| E_INVALIDARG)?;
        let address = unsafe { alloc_zeroed(layout) } as usize;
        if address == 0 {
            return Err(E_OUTOFMEMORY);
        }
        Ok(Self { address, layout })
    }

    fn contains(&self, address: usize, length: usize) -> bool {
        address
            .checked_sub(self.address)
            .and_then(|offset| offset.checked_add(length))
            .is_some_and(|end| end <= self.layout.size())
    }

    unsafe fn read_bytes(&self, address: usize, length: usize) -> Option<&[u8]> {
        self.contains(address, length)
            .then(|| unsafe { std::slice::from_raw_parts(address as *const u8, length) })
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        unsafe { dealloc(self.address as *mut u8, self.layout) };
    }
}

struct Event(usize);

impl Event {
    fn new(enabled: bool) -> Result<Self, i32> {
        let handle = if enabled {
            (unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) }) as usize
        } else {
            0
        };
        if enabled && handle == 0 {
            return Err(E_OUTOFMEMORY);
        }
        Ok(Self(handle))
    }

    fn notify(&self) {
        if self.0 != 0 {
            unsafe { SetEvent(self.0 as *mut c_void) };
        }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { CloseHandle(self.0 as *mut c_void) };
        }
    }
}

struct StreamSlot {
    decoder: Option<Stream>,
    pending: u32,
}

struct Connection {
    memory: Memory,
    event: Event,
    mode: Mode,
    queue_depth: u32,
    options: u32,
    chunk: usize,
    streams: Vec<StreamSlot>,
    completions: VecDeque<Completion>,
    accepted: u32,
    consumed: u32,
    signals_due: usize,
    closed: bool,
}

impl Connection {
    fn new(request: ConnectRequest) -> Result<Self, i32> {
        if !(1..=500).contains(&request.stream_count)
            || !(1..=16).contains(&request.queue_depth)
            || request.memory_size == 0
        {
            return Err(E_INVALIDARG);
        }
        let mode = Mode::from_request(request)?;
        let streams_len = request.stream_count as usize;
        let mut streams = Vec::new();
        streams
            .try_reserve_exact(streams_len)
            .map_err(|_| E_OUTOFMEMORY)?;
        streams.resize_with(streams_len, || StreamSlot {
            decoder: None,
            pending: 0,
        });
        let mut completions = VecDeque::new();
        completions
            .try_reserve_exact(streams_len * request.queue_depth as usize)
            .map_err(|_| E_OUTOFMEMORY)?;
        Ok(Self {
            memory: Memory::new(request.memory_size as usize)?,
            event: Event::new(request.options & RESULT_EVENT != 0)?,
            mode,
            queue_depth: request.queue_depth,
            options: request.options,
            chunk: request.output_frames as usize,
            streams,
            completions,
            accepted: 0,
            consumed: 0,
            signals_due: 0,
            closed: false,
        })
    }

    fn response(&self) -> ConnectResponse {
        ConnectResponse {
            memory: self.memory.address,
            event: self.event.0,
        }
    }

    unsafe fn enqueue(&mut self, command_address: *const c_void) -> Result<u32, i32> {
        let header = unsafe { command_address.cast::<CommandHeader>().read_unaligned() };
        let stream_index = header.stream_index as usize;
        let Some(slot) = self.streams.get_mut(stream_index) else {
            return Err(INVALID_STREAM);
        };
        if slot.pending >= self.queue_depth {
            return Err(QUEUE_FULL);
        }
        let command = unsafe { Command::read(command_address, header) }.ok_or(INVALID_COMMAND)?;
        let mut completion = Completion::new(header);
        let result = catch_unwind(AssertUnwindSafe(|| match command {
            Command::Activate(activation) => {
                if slot.decoder.is_some() {
                    ALREADY_ACTIVE
                } else {
                    match Stream::new(self.mode, activation) {
                        Ok(stream) => {
                            slot.decoder = Some(stream);
                            S_OK
                        }
                        Err(error) => error,
                    }
                }
            }
            Command::Deactivate => {
                slot.decoder = None;
                S_OK
            }
            Command::Reset => slot.decoder.as_mut().map_or(S_OK, |stream| {
                stream.reset(header.flags & RESET_DECODER != 0)
            }),
            Command::Notify => S_OK,
            Command::Process(command) => {
                if let Some(stream) = &mut slot.decoder {
                    unsafe {
                        stream.process(
                            &self.memory,
                            self.options,
                            self.chunk,
                            command,
                            &mut completion,
                        )
                    }
                } else {
                    INVALID_STREAM
                }
            }
        }));
        completion.error = result.unwrap_or_else(|_| {
            slot.decoder = None;
            completion = Completion::new(header);
            E_FAIL
        });
        slot.pending += 1;
        self.completions.push_back(completion);
        self.accepted = self.accepted.wrapping_add(1);
        if header.flags & SIGNAL != 0 {
            self.signals_due += 1;
            self.event.notify();
        }
        Ok(self.accepted)
    }

    fn dequeue(&mut self) -> Option<Completion> {
        let completion = self.completions.pop_front()?;
        self.streams[completion.header.stream_index as usize].pending -= 1;
        self.consumed = self.consumed.wrapping_add(1);
        if completion.header.flags & SIGNAL != 0 {
            self.signals_due -= 1;
        }
        if self.signals_due > 0 {
            self.event.notify();
        }
        Some(completion)
    }
}

type SharedConnection = Arc<Mutex<Connection>>;

struct Registry {
    next: usize,
    connections: HashMap<usize, SharedConnection>,
}

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn registry() -> MutexGuard<'static, Registry> {
    lock(REGISTRY.get_or_init(|| {
        Mutex::new(Registry {
            next: 1,
            connections: HashMap::new(),
        })
    }))
}

fn connection(handle: *mut c_void) -> Option<SharedConnection> {
    registry().connections.get(&(handle as usize)).cloned()
}

#[unsafe(export_name = "XApuConnect")]
unsafe extern "system" fn connect(
    input: *const ConnectRequest,
    output: *mut ConnectResponse,
    handle: *mut *mut c_void,
) -> i32 {
    if handle.is_null() {
        return E_POINTER;
    }
    unsafe { handle.write_unaligned(ptr::null_mut()) };
    if output.is_null() {
        return E_INVALIDARG;
    }
    unsafe { output.write_unaligned(ConnectResponse::default()) };
    if input.is_null() {
        return E_INVALIDARG;
    }
    let request = unsafe { input.read_unaligned() };
    let connection = match Connection::new(request) {
        Ok(connection) => connection,
        Err(error) => return error,
    };
    let response = connection.response();
    let mut registry = registry();
    if registry.connections.try_reserve(1).is_err() {
        return E_OUTOFMEMORY;
    }
    let token = registry.next;
    let Some(next) = token.checked_add(1) else {
        return E_OUTOFMEMORY;
    };
    registry.next = next;
    registry
        .connections
        .insert(token, Arc::new(Mutex::new(connection)));
    unsafe {
        output.write_unaligned(response);
        handle.write_unaligned(token as *mut c_void);
    }
    S_OK
}

#[unsafe(export_name = "XApuDisconnect")]
extern "system" fn disconnect(handle: *mut c_void) -> i32 {
    let connection = registry().connections.remove(&(handle as usize));
    let Some(connection) = connection else {
        return E_INVALIDARG;
    };
    lock(&connection).closed = true;
    S_OK
}

#[unsafe(export_name = "XApuEnqueueCommand")]
unsafe extern "system" fn enqueue(
    handle: *mut c_void,
    command: *const c_void,
    count: *mut u32,
) -> i32 {
    if command.is_null() {
        return E_INVALIDARG;
    }
    let Some(connection) = connection(handle) else {
        return E_INVALIDARG;
    };
    let mut connection = lock(&connection);
    if connection.closed {
        return E_INVALIDARG;
    }
    match unsafe { connection.enqueue(command) } {
        Ok(accepted) => {
            if !count.is_null() {
                unsafe { count.write_unaligned(accepted) };
            }
            S_OK
        }
        Err(error) => error,
    }
}

#[unsafe(export_name = "XApuDequeueResult")]
unsafe extern "system" fn dequeue(handle: *mut c_void, result: *mut Completion) -> i32 {
    if result.is_null() {
        return E_INVALIDARG;
    }
    let Some(connection) = connection(handle) else {
        return E_INVALIDARG;
    };
    let mut connection = lock(&connection);
    if connection.closed {
        return E_INVALIDARG;
    }
    let Some(completion) = connection.dequeue() else {
        return NO_RESULT;
    };
    unsafe { result.write_unaligned(completion) };
    S_OK
}

#[unsafe(export_name = "XApuGetResultCount")]
unsafe extern "system" fn count(handle: *mut c_void, consumed: *mut u32) -> u32 {
    let Some(connection) = connection(handle) else {
        unsafe { SetLastError(ERROR_INVALID_HANDLE) };
        return 0;
    };
    let connection = lock(&connection);
    if connection.closed {
        unsafe { SetLastError(ERROR_INVALID_HANDLE) };
        return 0;
    }
    if !consumed.is_null() {
        unsafe { consumed.write_unaligned(connection.consumed) };
    }
    connection.completions.len() as u32
}
