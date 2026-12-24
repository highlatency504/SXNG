use std::{fs::File, io, mem, os::windows::io::AsRawHandle, ptr, thread, time::Duration};

use miniz_oxide::inflate::{
    TINFLStatus,
    core::{
        DecompressorOxide, decompress,
        inflate_flags::{TINFL_FLAG_HAS_MORE_INPUT, TINFL_FLAG_PARSE_ZLIB_HEADER},
    },
};
use windows_sys::Win32::{
    Foundation::{
        E_OUTOFMEMORY, E_UNEXPECTED, ERROR_HANDLE_EOF, ERROR_INVALID_DATA, ERROR_INVALID_HANDLE,
        ERROR_IO_PENDING, ERROR_LOCK_VIOLATION, ERROR_NO_SYSTEM_RESOURCES, ERROR_NOT_ENOUGH_MEMORY,
        ERROR_WORKING_SET_QUOTA, GetLastError, S_OK,
    },
    Storage::FileSystem::ReadFile,
    System::IO::{GetOverlappedResult, OVERLAPPED},
};

use super::{
    event::Event,
    memory,
    metrics::{Held, METRICS, count},
    object::from_win32,
    request::{ReadRequest, Source},
    staging::{LeaseError, MAX_BLOCK_BYTES, STAGING},
    storage_file::FileUse,
};

const MEMORY_BLOCK_BYTES: usize = 1 << 20;
const WINDOW_BYTES: usize = 256 << 10;
const INPUT_BYTES: usize = 64 << 10;
const RETRY_LIMIT: u32 = 8;

pub(super) struct Worker {
    completed: Event,
    inflater: Box<DecompressorOxide>,
    window: Box<[u8]>,
    input: Box<[u8]>,
    _accounted: Held,
}

#[derive(Clone, Copy)]
struct Transfer<'a> {
    request: &'a ReadRequest,
    destination: *mut u8,
}

enum Stop {
    Canceled,
    Failed(i32),
}

enum Inflate {
    Pending { published: usize, buffered: usize },
    Done,
}

impl Worker {
    pub(super) fn new() -> io::Result<Self> {
        Ok(Self {
            completed: Event::manual_reset()?,
            inflater: Box::default(),
            window: vec![0; WINDOW_BYTES].into_boxed_slice(),
            input: vec![0; INPUT_BYTES].into_boxed_slice(),
            _accounted: METRICS.memory.hold((WINDOW_BYTES + INPUT_BYTES) as u32),
        })
    }

    pub(super) fn execute(&mut self, request: &ReadRequest, file: Option<&FileUse>) -> i32 {
        let _decompression = request.options.zlib().then(|| {
            count(&METRICS.decompression_requests);
            METRICS.decompressions.hold(1)
        });
        match self.run(request, file) {
            Ok(()) | Err(Stop::Canceled) => S_OK,
            Err(Stop::Failed(error)) => error,
        }
    }

    fn run(&mut self, request: &ReadRequest, file: Option<&FileUse>) -> Result<(), Stop> {
        if request.is_canceled() {
            return Err(Stop::Canceled);
        }
        let transfer = Transfer {
            request,
            destination: request.destination.resolve().map_err(Stop::Failed)? as *mut u8,
        };
        match &request.source {
            Source::File { offset, .. } => {
                let file = file.ok_or(Stop::Failed(from_win32(ERROR_INVALID_HANDLE)))?;
                self.read_file(transfer, file.handle(), *offset)
            }
            Source::Memory(source) => {
                let source = source.resolve().map_err(Stop::Failed)?;
                self.read_memory(transfer, source as *const u8)
            }
        }
    }

    fn read_file(&mut self, transfer: Transfer, file: &File, offset: u64) -> Result<(), Stop> {
        let request = transfer.request;
        let total = request.source_size as usize;
        if !request.options.zlib() {
            for start in (0..total).step_by(MAX_BLOCK_BYTES) {
                let length = MAX_BLOCK_BYTES.min(total - start);
                let target = unsafe { transfer.destination.add(start) };
                self.read_block(request, file, offset + start as u64, target, length)?;
            }
            return Ok(());
        }
        let mut staging = STAGING.lease(total).map_err(|error| {
            Stop::Failed(match error {
                LeaseError::Disabled => E_UNEXPECTED,
                LeaseError::Exhausted => E_OUTOFMEMORY,
            })
        })?;
        let mut progress = self.begin_inflate();
        let block = staging.len();
        for start in (0..total).step_by(block) {
            let length = block.min(total - start);
            let target = staging.as_mut_ptr();
            self.read_block(request, file, offset + start as u64, target, length)?;
            let last = start + length == total;
            progress = self.inflate(transfer, progress, &staging[..length], last)?;
        }
        finish_inflate(progress)
    }

    fn read_memory(&mut self, transfer: Transfer, source: *const u8) -> Result<(), Stop> {
        let request = transfer.request;
        let total = request.source_size as usize;
        if !request.options.zlib() {
            for start in (0..total).step_by(MEMORY_BLOCK_BYTES) {
                if request.is_canceled() {
                    return Err(Stop::Canceled);
                }
                let length = MEMORY_BLOCK_BYTES.min(total - start);
                let target = unsafe { transfer.destination.add(start) };
                unsafe { memory::copy(source.add(start), target, length) }.map_err(inaccessible)?;
            }
            return Ok(());
        }
        let mut input = mem::take(&mut self.input);
        let result = self.inflate_memory(transfer, source, &mut input);
        self.input = input;
        result
    }

    fn inflate_memory(
        &mut self,
        transfer: Transfer,
        source: *const u8,
        input: &mut [u8],
    ) -> Result<(), Stop> {
        let request = transfer.request;
        let total = request.source_size as usize;
        let mut progress = self.begin_inflate();
        for start in (0..total).step_by(INPUT_BYTES) {
            if request.is_canceled() {
                return Err(Stop::Canceled);
            }
            let block = &mut input[..INPUT_BYTES.min(total - start)];
            unsafe { memory::copy(source.add(start), block.as_mut_ptr(), block.len()) }
                .map_err(inaccessible)?;
            let last = start + block.len() == total;
            progress = self.inflate(transfer, progress, block, last)?;
            if matches!(progress, Inflate::Done) {
                break;
            }
        }
        finish_inflate(progress)
    }

    fn begin_inflate(&mut self) -> Inflate {
        self.inflater.init();
        Inflate::Pending {
            published: 0,
            buffered: 0,
        }
    }

    fn inflate(
        &mut self,
        transfer: Transfer,
        progress: Inflate,
        mut input: &[u8],
        last: bool,
    ) -> Result<Inflate, Stop> {
        let Inflate::Pending {
            mut published,
            mut buffered,
        } = progress
        else {
            return Ok(progress);
        };
        let more = if last { 0 } else { TINFL_FLAG_HAS_MORE_INPUT };
        let flags = TINFL_FLAG_PARSE_ZLIB_HEADER | more;
        loop {
            let (status, consumed, produced) =
                decompress(&mut self.inflater, input, &mut self.window, buffered, flags);
            buffered += produced;
            input = &input[consumed..];
            match status {
                TINFLStatus::HasMoreOutput => {
                    published = publish(transfer, published, &self.window[..buffered])?;
                    buffered = 0;
                }
                TINFLStatus::Done => {
                    published = publish(transfer, published, &self.window[..buffered])?;
                    return if published == transfer.request.destination_size as usize {
                        Ok(Inflate::Done)
                    } else {
                        Err(corrupt_stream())
                    };
                }
                TINFLStatus::NeedsMoreInput if !last => {
                    return Ok(Inflate::Pending {
                        published,
                        buffered,
                    });
                }
                _ => return Err(corrupt_stream()),
            }
        }
    }

    fn read_block(
        &self,
        request: &ReadRequest,
        file: &File,
        offset: u64,
        target: *mut u8,
        length: usize,
    ) -> Result<(), Stop> {
        let _pending = METRICS.storage.hold(1);
        count(&METRICS.storage_requests);
        let mut read = 0;
        let mut attempt = 0;
        while read < length {
            if request.is_canceled() {
                return Err(Stop::Canceled);
            }
            let start = unsafe { target.add(read) };
            match self.read_once(file, offset + read as u64, start, (length - read) as u32) {
                Ok(0) => return Err(storage_failure(ERROR_HANDLE_EOF)),
                Ok(bytes) => {
                    read += bytes as usize;
                    attempt = 0;
                }
                Err(error) if is_transient(error) && attempt < RETRY_LIMIT => {
                    count(&METRICS.storage_retries);
                    thread::sleep(Duration::from_millis(1 << attempt));
                    attempt += 1;
                }
                Err(error) => return Err(storage_failure(error)),
            }
        }
        Ok(())
    }

    fn read_once(
        &self,
        file: &File,
        offset: u64,
        target: *mut u8,
        length: u32,
    ) -> Result<u32, u32> {
        let handle = file.as_raw_handle();
        let mut overlapped = OVERLAPPED {
            hEvent: self.completed.raw(),
            ..OVERLAPPED::default()
        };
        overlapped.Anonymous.Anonymous.Offset = offset as u32;
        overlapped.Anonymous.Anonymous.OffsetHigh = (offset >> 32) as u32;
        let mut read = 0;
        unsafe {
            if ReadFile(handle, target, length, ptr::null_mut(), &raw mut overlapped) == 0 {
                let error = GetLastError();
                if error != ERROR_IO_PENDING {
                    return Err(error);
                }
            }
            if GetOverlappedResult(handle, &raw const overlapped, &raw mut read, 1) == 0 {
                return Err(GetLastError());
            }
        }
        Ok(read)
    }
}

fn finish_inflate(progress: Inflate) -> Result<(), Stop> {
    match progress {
        Inflate::Done => Ok(()),
        Inflate::Pending { .. } => Err(corrupt_stream()),
    }
}

fn publish(transfer: Transfer, published: usize, block: &[u8]) -> Result<usize, Stop> {
    let end = published + block.len();
    if end > transfer.request.destination_size as usize {
        return Err(corrupt_stream());
    }
    if !block.is_empty() {
        let target = unsafe { transfer.destination.add(published) };
        unsafe { memory::copy(block.as_ptr(), target, block.len()) }.map_err(inaccessible)?;
    }
    Ok(end)
}

fn inaccessible(error: u32) -> Stop {
    Stop::Failed(from_win32(error))
}

fn corrupt_stream() -> Stop {
    count(&METRICS.decompression_errors);
    Stop::Failed(from_win32(ERROR_INVALID_DATA))
}

fn storage_failure(error: u32) -> Stop {
    count(&METRICS.storage_errors);
    Stop::Failed(from_win32(error))
}

fn is_transient(error: u32) -> bool {
    matches!(
        error,
        ERROR_LOCK_VIOLATION
            | ERROR_NO_SYSTEM_RESOURCES
            | ERROR_NOT_ENOUGH_MEMORY
            | ERROR_WORKING_SET_QUOTA
    )
}
