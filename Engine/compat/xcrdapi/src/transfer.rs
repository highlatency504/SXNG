use std::{fs::File, io, os::windows::io::AsRawHandle, ptr, slice, thread, time::Duration};

use miniz_oxide::inflate::{
    TINFLStatus,
    core::{
        DecompressorOxide, decompress,
        inflate_flags::{
            TINFL_FLAG_HAS_MORE_INPUT, TINFL_FLAG_PARSE_ZLIB_HEADER,
            TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF,
        },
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
    metrics::{METRICS, count},
    object::from_win32,
    request::{ReadRequest, Source},
    staging::{LeaseError, MAX_BLOCK_BYTES, STAGING},
    storage_file::FileUse,
};

const MEMORY_BLOCK_BYTES: usize = 1 << 20;
const RETRY_LIMIT: u32 = 8;

pub(super) struct Worker {
    completed: Event,
    inflater: Box<DecompressorOxide>,
}

enum Stop {
    Canceled,
    Failed(i32),
}

enum Inflate {
    Pending(usize),
    Done,
}

impl Worker {
    pub(super) fn new() -> io::Result<Self> {
        Ok(Self {
            completed: Event::manual_reset()?,
            inflater: Box::default(),
        })
    }

    pub(super) fn execute(&mut self, request: &ReadRequest, file: Option<&FileUse>) -> i32 {
        let _decompression = request.options.zlib().then(|| {
            count(&METRICS.decompression_requests);
            METRICS.decompressions.hold(1)
        });
        let result = match &request.source {
            Source::File { offset, .. } => file
                .ok_or(Stop::Failed(from_win32(ERROR_INVALID_HANDLE)))
                .and_then(|file| self.read_file(request, file.handle(), *offset)),
            Source::Memory(source) => self.read_memory(request, *source),
        };
        match result {
            Ok(()) | Err(Stop::Canceled) => S_OK,
            Err(Stop::Failed(error)) => error,
        }
    }

    fn read_file(&mut self, request: &ReadRequest, file: &File, offset: u64) -> Result<(), Stop> {
        let total = request.source_size as usize;
        if !request.options.zlib() {
            let destination = request.destination as *mut u8;
            for start in (0..total).step_by(MAX_BLOCK_BYTES) {
                let length = MAX_BLOCK_BYTES.min(total - start);
                let target = unsafe { destination.add(start) };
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
            progress = self.inflate(request, progress, &staging[..length], last)?;
        }
        finish_inflate(progress)
    }

    fn read_memory(&mut self, request: &ReadRequest, source: usize) -> Result<(), Stop> {
        let source = source as *const u8;
        let total = request.source_size as usize;
        let mut progress = self.begin_inflate();
        for start in (0..total).step_by(MEMORY_BLOCK_BYTES) {
            if request.is_canceled() {
                return Err(Stop::Canceled);
            }
            let length = MEMORY_BLOCK_BYTES.min(total - start);
            let block = unsafe { slice::from_raw_parts(source.add(start), length) };
            if request.options.zlib() {
                progress = self.inflate(request, progress, block, start + length == total)?;
            } else {
                let target = unsafe { (request.destination as *mut u8).add(start) };
                unsafe { ptr::copy_nonoverlapping(block.as_ptr(), target, length) };
            }
        }
        if request.options.zlib() {
            finish_inflate(progress)
        } else {
            Ok(())
        }
    }

    fn begin_inflate(&mut self) -> Inflate {
        self.inflater.init();
        Inflate::Pending(0)
    }

    fn inflate(
        &mut self,
        request: &ReadRequest,
        progress: Inflate,
        mut input: &[u8],
        last: bool,
    ) -> Result<Inflate, Stop> {
        let Inflate::Pending(mut written) = progress else {
            return Ok(progress);
        };
        let output = unsafe {
            slice::from_raw_parts_mut(
                request.destination as *mut u8,
                request.destination_size as usize,
            )
        };
        let more = if last { 0 } else { TINFL_FLAG_HAS_MORE_INPUT };
        let flags = TINFL_FLAG_PARSE_ZLIB_HEADER | TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF | more;
        loop {
            let (status, consumed, produced) =
                decompress(&mut self.inflater, input, output, written, flags);
            written += produced;
            input = &input[consumed..];
            match status {
                TINFLStatus::Done if written == output.len() => return Ok(Inflate::Done),
                TINFLStatus::NeedsMoreInput if !last && input.is_empty() => {
                    return Ok(Inflate::Pending(written));
                }
                TINFLStatus::NeedsMoreInput if !last && consumed != 0 => {}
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
        Inflate::Pending(_) => Err(corrupt_stream()),
    }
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
