#![cfg(all(windows, target_arch = "x86_64"))]

mod convolution;

use convolution::PartitionedResponse;
use std::{
    collections::HashMap,
    ffi::c_void,
    ptr,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicI32, AtomicU32, Ordering},
    },
};
use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, S_OK};

const CONVOLUTION_MODE: u32 = 1;
const STEREO_FLAGS: u32 = 0b1010;
const TRANSFORM_ONLY_FLAG: u32 = 0b0100;

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct StreamDescription {
    mode: u32,
    flags: u32,
    frames: u32,
    channels: u32,
    response_words: u32,
    response: *const f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BlockCommand {
    gains: [f32; 2],
    input: *const f32,
    output: *mut f32,
    _reserved: u64,
}

#[repr(C)]
struct Completion {
    submitted: AtomicU32,
    completed: AtomicU32,
    reserved: AtomicU32,
    result: AtomicI32,
}

const _: () = {
    assert!(size_of::<StreamDescription>() == 28);
    assert!(std::mem::offset_of!(StreamDescription, response) == 20);
    assert!(size_of::<BlockCommand>() == 32);
    assert!(std::mem::offset_of!(BlockCommand, output) == 16);
    assert!(size_of::<Completion>() == 16);
    assert!(align_of::<Completion>() == 4);
    assert!(std::mem::offset_of!(Completion, completed) == 4);
    assert!(std::mem::offset_of!(Completion, result) == 12);
};

struct Connection {
    stream_limit: u32,
    occupied: u32,
}

struct Registry {
    connections: HashMap<usize, Connection>,
    streams: HashMap<usize, Arc<Stream>>,
    next_key: usize,
}

struct Stream {
    connection: usize,
    samples: usize,
    processor: Mutex<Option<Processor>>,
    completion: Completion,
}

enum Processor {
    Convolution(PartitionedResponse),
    Unsupported,
}

impl Registry {
    fn new() -> Self {
        Self {
            connections: HashMap::new(),
            streams: HashMap::new(),
            next_key: 8,
        }
    }

    fn allocate_key(&mut self) -> Result<usize, i32> {
        let key = self.next_key;
        self.next_key = key.checked_add(8).ok_or(E_OUTOFMEMORY)?;
        Ok(key)
    }

    fn release_slot(&mut self, connection: usize) {
        if let Some(owner) = self.connections.get_mut(&connection) {
            owner.occupied -= 1;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn registry() -> MutexGuard<'static, Registry> {
    static LIVE: OnceLock<Mutex<Registry>> = OnceLock::new();
    lock(LIVE.get_or_init(|| Mutex::new(Registry::new())))
}

impl StreamDescription {
    fn validate(self) -> Result<(), i32> {
        let convolution = self.mode == CONVOLUTION_MODE;
        let channels = self.channels;
        let frames = self.frames;
        let flags = self.flags;
        let shape_supported = if convolution {
            matches!(channels, 1 | 2)
                && matches!(frames, 512 | 1024)
                && flags & TRANSFORM_ONLY_FLAG == 0
        } else {
            channels == 1 && matches!(frames, 512 | 1024 | 2048)
        };
        if !shape_supported || (channels != 2 && flags & STEREO_FLAGS != 0) {
            return Err(E_INVALIDARG);
        }
        Ok(())
    }
}

impl Processor {
    unsafe fn create(description: StreamDescription) -> Result<Self, i32> {
        if description.mode != CONVOLUTION_MODE || description.channels != 1 {
            return Ok(Self::Unsupported);
        }
        let frames = description.frames as usize;
        let words = description.response_words as usize;
        let address = description.response;
        if !PartitionedResponse::valid_word_count(frames, words) {
            return Err(E_INVALIDARG);
        }
        let response = if words == 0 {
            &[]
        } else {
            if address.is_null() || !address.is_aligned() {
                return Err(E_INVALIDARG);
            }
            unsafe { std::slice::from_raw_parts(address, words) }
        };
        PartitionedResponse::new(frames, response).map(Self::Convolution)
    }

    unsafe fn render(&mut self, command: BlockCommand, samples: usize) -> i32 {
        if command.output.is_null() {
            return S_OK;
        }
        match self {
            Self::Convolution(response) => {
                if command.input.is_null() {
                    unsafe { command.output.write_bytes(0, samples) };
                } else {
                    let rendered = {
                        let input = unsafe { std::slice::from_raw_parts(command.input, samples) };
                        response.render(input, command.gains)
                    };
                    unsafe { ptr::copy_nonoverlapping(rendered.as_ptr(), command.output, samples) };
                }
                S_OK
            }
            Self::Unsupported => {
                unsafe { command.output.write_bytes(0, samples) };
                E_NOTIMPL
            }
        }
    }
}

impl Completion {
    fn new() -> Self {
        Self {
            submitted: AtomicU32::new(0),
            completed: AtomicU32::new(0),
            reserved: AtomicU32::new(0),
            result: AtomicI32::new(S_OK),
        }
    }

    fn begin(&self) -> u32 {
        let ticket = self.submitted.load(Ordering::Relaxed).wrapping_add(1);
        self.submitted.store(ticket, Ordering::Release);
        ticket
    }

    fn finish(&self, ticket: u32, result: i32) {
        self.result.store(result, Ordering::Relaxed);
        self.completed.store(ticket, Ordering::Release);
    }
}

#[unsafe(export_name = "XDspConnectWithMaximumStreamLimit")]
unsafe extern "system" fn connect(
    base: *mut c_void,
    bytes: u32,
    response_seconds: u32,
    stream_limit: u32,
    channel_limit: u32,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write_unaligned(ptr::null_mut()) };
    if base.is_null()
        || !(0x1_0000..=0x1f40_0000).contains(&bytes)
        || response_seconds > 128
        || stream_limit > 256
        || channel_limit > 2
    {
        return E_INVALIDARG;
    }
    let mut live = registry();
    if live.connections.try_reserve(1).is_err() {
        return E_OUTOFMEMORY;
    }
    let key = match live.allocate_key() {
        Ok(key) => key,
        Err(error) => return error,
    };
    live.connections.insert(
        key,
        Connection {
            stream_limit,
            occupied: 0,
        },
    );
    unsafe { out.write_unaligned(key as *mut c_void) };
    S_OK
}

#[unsafe(export_name = "XDspDisconnect")]
extern "system" fn disconnect(connection: *mut c_void) -> i32 {
    if registry()
        .connections
        .remove(&(connection as usize))
        .is_none()
    {
        return E_INVALIDARG;
    }
    S_OK
}

#[unsafe(export_name = "XDspActivate")]
unsafe extern "system" fn activate(
    connection: *mut c_void,
    description: *const StreamDescription,
    status: *mut *const Completion,
    stream: *mut *mut c_void,
) -> i32 {
    if !status.is_null() {
        unsafe { status.write_unaligned(ptr::null()) };
    }
    if !stream.is_null() {
        unsafe { stream.write_unaligned(ptr::null_mut()) };
    }
    if status.is_null() || stream.is_null() {
        return E_POINTER;
    }
    if description.is_null() {
        return E_INVALIDARG;
    }
    let description = unsafe { description.read_unaligned() };
    if let Err(error) = description.validate() {
        return error;
    }
    let owner_key = connection as usize;
    {
        let mut live = registry();
        let Some(owner) = live.connections.get_mut(&owner_key) else {
            return E_INVALIDARG;
        };
        if owner.occupied >= owner.stream_limit {
            return E_OUTOFMEMORY;
        }
        owner.occupied += 1;
    }
    let prepared = unsafe { Processor::create(description) };
    let mut live = registry();
    if !live.connections.contains_key(&owner_key) {
        return E_INVALIDARG;
    }
    let processor = match prepared {
        Ok(processor) => processor,
        Err(error) => {
            live.release_slot(owner_key);
            return error;
        }
    };
    if live.streams.try_reserve(1).is_err() {
        live.release_slot(owner_key);
        return E_OUTOFMEMORY;
    }
    let key = match live.allocate_key() {
        Ok(key) => key,
        Err(error) => {
            live.release_slot(owner_key);
            return error;
        }
    };
    let entry = Arc::new(Stream {
        connection: owner_key,
        samples: (description.frames * description.channels) as usize,
        processor: Mutex::new(Some(processor)),
        completion: Completion::new(),
    });
    let completion_address = ptr::from_ref(&entry.completion);
    live.streams.insert(key, entry);
    unsafe {
        status.write_unaligned(completion_address);
        stream.write_unaligned(key as *mut c_void);
    }
    S_OK
}

#[unsafe(export_name = "XDspDeactivate")]
extern "system" fn deactivate(stream: *mut c_void) -> i32 {
    let entry = registry().streams.remove(&(stream as usize));
    let Some(entry) = entry else {
        return E_INVALIDARG;
    };
    let processor = lock(&entry.processor).take();
    drop(processor);
    registry().release_slot(entry.connection);
    S_OK
}

#[unsafe(export_name = "XDspSubmitCommand")]
unsafe extern "system" fn submit(
    stream: *mut c_void,
    command: *const BlockCommand,
    ticket_out: *mut u32,
) -> i32 {
    if !ticket_out.is_null() {
        unsafe { ticket_out.write_unaligned(0) };
    }
    if command.is_null() {
        return E_INVALIDARG;
    }
    let entry = registry().streams.get(&(stream as usize)).cloned();
    let Some(entry) = entry else {
        return E_INVALIDARG;
    };
    let command = unsafe { command.read_unaligned() };
    if !command.input.is_aligned()
        || !command.output.is_aligned()
        || command.gains.iter().any(|gain| !gain.is_finite())
    {
        return E_INVALIDARG;
    }
    let mut processor = lock(&entry.processor);
    let Some(processor) = processor.as_mut() else {
        return E_INVALIDARG;
    };
    let ticket = entry.completion.begin();
    let result = unsafe { processor.render(command, entry.samples) };
    entry.completion.finish(ticket, result);
    if !ticket_out.is_null() {
        unsafe { ticket_out.write_unaligned(ticket) };
    }
    S_OK
}
