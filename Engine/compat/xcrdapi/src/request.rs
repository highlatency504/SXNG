use std::{
    ffi::{c_char, c_void},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL};

use super::{
    abi::{
        COMPRESSED_OFFSET_ALIGNMENT, MAX_NAME_CHARS, MAX_PATH_CHARS, MAX_REQUEST_BYTES, Request,
        RequestFailure, RequestOptions, SOURCE_FILE,
    },
    pages::Range,
    storage_file::{self, FileCore},
};

const LAST_BCPACK_MODE: u64 = 7;
const LAST_SWIZZLE_MODE: u64 = 4;

pub(super) enum Source {
    File { core: Arc<FileCore>, offset: u64 },
    Memory(Range),
}

pub(super) struct ReadRequest {
    pub options: RequestOptions,
    pub destination: Range,
    pub destination_size: u32,
    pub source: Source,
    pub source_size: u32,
    tag: u64,
    name: usize,
    canceled: AtomicBool,
}

impl ReadRequest {
    pub(super) unsafe fn capture(request: &Request, queue_source: u64) -> (Self, Result<(), i32>) {
        let options = request.options;
        let from_file = options.source_type() == SOURCE_FILE;
        let core = from_file
            .then(|| unsafe { storage_file::core(request.source.address) })
            .flatten();
        let verdict = if options.source_type() != queue_source || from_file && core.is_none() {
            Err(E_INVALIDARG)
        } else {
            validate(request, from_file)
        };
        let source = match core {
            Some(core) => Source::File {
                core,
                offset: request.source.file_offset,
            },
            None => Source::Memory(Range::new(request.source.address.expose_provenance())),
        };
        let mut captured = Self {
            options,
            destination: Range::new(request.destination.address.expose_provenance()),
            destination_size: request.destination_size,
            source,
            source_size: request.source_size,
            tag: request.cancellation_tag,
            name: request.name.addr(),
            canceled: AtomicBool::new(false),
        };
        let verdict = verdict.and_then(|()| captured.retain_pages(request));
        (captured, verdict)
    }

    fn retain_pages(&mut self, request: &Request) -> Result<(), i32> {
        if self.options.physical_destination() {
            self.destination
                .retain_pages(request.destination.page_offset, self.destination_size)?;
        }
        if self.options.physical_source()
            && let Source::Memory(source) = &mut self.source
        {
            source.retain_pages(request.source.file_offset as u16, self.source_size)?;
        }
        Ok(())
    }

    pub(super) fn matches(&self, mask: u64, value: u64) -> bool {
        self.tag & mask == value
    }

    pub(super) fn cancel(&self) {
        self.canceled.store(true, Ordering::Relaxed);
    }

    pub(super) fn is_canceled(&self) -> bool {
        self.canceled.load(Ordering::Relaxed)
    }

    pub(super) fn describe(&self) -> RequestFailure {
        let mut filename = [0; MAX_PATH_CHARS];
        let (file_offset, source) = match &self.source {
            Source::File { core, offset } => {
                let path = core.path();
                let length = path.len().min(MAX_PATH_CHARS - 1);
                filename[..length].copy_from_slice(&path[..length]);
                (*offset, ptr::null_mut())
            }
            Source::Memory(range) => (0, range.address as *mut c_void),
        };
        RequestFailure {
            options: self.options,
            destination: self.destination.address as *mut c_void,
            destination_size: self.destination_size,
            filename,
            file_offset,
            source,
            source_size: self.source_size,
            cancellation_tag: self.tag,
            name: unsafe { copy_name(self.name as *const c_char) },
        }
    }
}

fn validate(request: &Request, from_file: bool) -> Result<(), i32> {
    let options = request.options;
    if options.reserved() != 0
        || options.bcpack_mode() > LAST_BCPACK_MODE
        || options.swizzle_mode() > LAST_SWIZZLE_MODE
        || from_file && options.physical_source()
    {
        return Err(E_INVALIDARG);
    }
    if options.bcpack_mode() != 0 || options.swizzle_mode() != 0 {
        return Err(E_NOTIMPL);
    }
    let source_bytes = u64::from(request.source_size);
    let destination_bytes = u64::from(request.destination_size);
    let resident_source = if from_file { 0 } else { source_bytes };
    let destination = (!options.physical_destination()).then(|| request.destination.address.addr());
    if source_bytes == 0
        || destination_bytes == 0
        || resident_source + destination_bytes > MAX_REQUEST_BYTES
        || !options.zlib() && source_bytes != destination_bytes
        || destination.is_some_and(|address| !valid_range(address, request.destination_size))
    {
        return Err(E_INVALIDARG);
    }
    let valid_source = if from_file {
        let offset = request.source.file_offset;
        offset
            .checked_add(source_bytes)
            .is_some_and(|end| end <= i64::MAX as u64)
            && (!options.zlib() || offset.is_multiple_of(COMPRESSED_OFFSET_ALIGNMENT))
    } else if options.physical_source() {
        true
    } else {
        let source = request.source.address.addr();
        valid_range(source, request.source_size)
            && destination.is_none_or(|destination| {
                source + request.source_size as usize <= destination
                    || destination + request.destination_size as usize <= source
            })
    };
    valid_source.then_some(()).ok_or(E_INVALIDARG)
}

fn valid_range(address: usize, bytes: u32) -> bool {
    address != 0
        && address
            .checked_add(bytes as usize)
            .is_some_and(|end| end <= isize::MAX as usize)
}

unsafe fn copy_name(name: *const c_char) -> [u8; MAX_NAME_CHARS] {
    let mut copied = [0; MAX_NAME_CHARS];
    if name.is_null() {
        return copied;
    }
    for (index, slot) in copied[..MAX_NAME_CHARS - 1].iter_mut().enumerate() {
        let value = unsafe { name.cast::<u8>().add(index).read() };
        if value == 0 {
            break;
        }
        *slot = value;
    }
    copied
}
