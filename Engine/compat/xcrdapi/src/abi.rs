use std::{
    ffi::{c_char, c_void},
    mem::offset_of,
};

pub(super) const MIN_QUEUE_CAPACITY: u16 = 0x80;
pub(super) const MAX_QUEUE_CAPACITY: u16 = 0x2000;
pub(super) const MAX_REQUEST_BYTES: u64 = 1 << 30;
pub(super) const COMPRESSED_OFFSET_ALIGNMENT: u64 = 16;
pub(super) const MAX_NAME_CHARS: usize = 64;
pub(super) const MAX_PATH_CHARS: usize = 260;

pub(super) const SOURCE_FILE: u64 = 0;
pub(super) const SOURCE_MEMORY: u64 = 1;

pub(super) const COMMAND_NONE: i32 = -1;
pub(super) const COMMAND_REQUEST: i32 = 0;
pub(super) const COMMAND_STATUS: i32 = 1;
pub(super) const COMMAND_SIGNAL: i32 = 2;

pub(super) const AUTO_SUBMIT_DISABLED: u64 = 1;

#[repr(transparent)]
#[derive(Clone, Copy)]
pub(super) struct RequestOptions(pub u64);

impl RequestOptions {
    pub(super) const fn zlib(self) -> bool {
        self.0 & 1 != 0
    }

    pub(super) const fn bcpack_mode(self) -> u64 {
        self.0 >> 1 & 0xf
    }

    pub(super) const fn swizzle_mode(self) -> u64 {
        self.0 >> 5 & 0xffff
    }

    pub(super) const fn physical_destination(self) -> bool {
        self.0 >> 21 & 1 != 0
    }

    pub(super) const fn source_type(self) -> u64 {
        self.0 >> 22 & 1
    }

    pub(super) const fn physical_source(self) -> bool {
        self.0 >> 23 & 1 != 0
    }

    pub(super) const fn reserved(self) -> u64 {
        self.0 >> 24
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Destination {
    pub address: *mut c_void,
    pub page_offset: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Source {
    pub address: *mut c_void,
    pub file_offset: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Request {
    pub options: RequestOptions,
    pub destination: Destination,
    pub destination_size: u32,
    pub source: Source,
    pub source_size: u32,
    pub intermediate_size: u32,
    pub cancellation_tag: u64,
    pub name: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct QueueDesc {
    pub source_type: u64,
    pub capacity: u16,
    pub priority: i8,
    pub name: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct QueueDesc1 {
    pub base: QueueDesc,
    pub options: u64,
}

#[repr(C)]
pub(super) struct QueueInfo {
    pub desc: QueueDesc,
    pub empty_slots: u16,
    pub until_auto_submit: u16,
}

#[repr(C)]
pub(super) struct QueueInfo1 {
    pub desc: QueueDesc1,
    pub empty_slots: u16,
    pub until_auto_submit: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct RequestFailure {
    pub options: RequestOptions,
    pub destination: *mut c_void,
    pub destination_size: u32,
    pub filename: [u16; MAX_PATH_CHARS],
    pub file_offset: u64,
    pub source: *mut c_void,
    pub source_size: u32,
    pub cancellation_tag: u64,
    pub name: [u8; MAX_NAME_CHARS],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct StatusFailure {
    pub array: *mut c_void,
    pub index: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct SignalFailure {
    pub fence: *mut c_void,
    pub value: u64,
}

#[repr(C)]
pub(super) union FailureDetail {
    pub request: RequestFailure,
    pub status: StatusFailure,
    pub signal: SignalFailure,
}

#[repr(C)]
pub(super) struct ErrorRecord {
    pub failure_count: u32,
    pub first: FirstFailure,
}

#[repr(C)]
pub(super) struct FirstFailure {
    pub hresult: i32,
    pub command: i32,
    pub detail: FailureDetail,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct PriorityStats {
    pub current_queues: u32,
    pub max_queues: u32,
    pub cumulative_queues: u32,
    pub total_statuses: u32,
    pub total_fences: u32,
    pub pending_requests: u32,
    pub total_requests: u32,
    pub reserved: u32,
    pub total_source_bytes: u64,
    pub total_destination_bytes: u64,
}

#[repr(C)]
#[derive(Default)]
pub(super) struct Stats {
    pub priorities: [PriorityStats; 4],
    pub current_virtual_disks: u8,
    pub max_virtual_disks: u8,
    pub reserved: u16,
    pub cumulative_virtual_disks: u32,
    pub pending_storage_requests: u32,
    pub total_storage_requests: u32,
    pub storage_retries: u32,
    pub storage_errors: u32,
    pub pending_decompressions: u32,
    pub total_decompressions: u32,
    pub decompression_errors: u32,
    pub staging_stalls: u32,
    pub current_open_files: u32,
    pub max_open_files: u32,
    pub cumulative_open_files: u32,
    pub current_memory_bytes: u32,
    pub max_memory_bytes: u32,
    pub errors: u32,
}

const _: () = {
    assert!(size_of::<Request>() == 72);
    assert!(offset_of!(Request, destination_size) == 24);
    assert!(offset_of!(Request, source) == 32);
    assert!(offset_of!(Request, source_size) == 48);
    assert!(offset_of!(Request, cancellation_tag) == 56);
    assert!(offset_of!(Request, name) == 64);
    assert!(size_of::<QueueDesc>() == 24);
    assert!(offset_of!(QueueDesc, priority) == 10);
    assert!(size_of::<QueueDesc1>() == 32);
    assert!(size_of::<QueueInfo>() == 32);
    assert!(size_of::<QueueInfo1>() == 40);
    assert!(offset_of!(ErrorRecord, first) == 8);
    assert!(offset_of!(FirstFailure, detail) == 8);
    assert!(offset_of!(RequestFailure, filename) == 20);
    assert!(offset_of!(RequestFailure, file_offset) == 544);
    assert!(offset_of!(RequestFailure, name) == 576);
    assert!(size_of::<ErrorRecord>() == 656);
    assert!(size_of::<PriorityStats>() == 48);
    assert!(offset_of!(Stats, cumulative_virtual_disks) == 196);
    assert!(size_of::<Stats>() == 256);
};
