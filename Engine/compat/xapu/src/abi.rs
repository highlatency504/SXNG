use std::ffi::c_void;

pub(crate) const QUEUE_FULL: i32 = 0x8ac8_1000_u32 as i32;
pub(crate) const NO_RESULT: i32 = 0x8ac8_1001_u32 as i32;
pub(crate) const INVALID_COMMAND: i32 = 0x8ac8_1002_u32 as i32;
pub(crate) const INVALID_STREAM: i32 = 0x8ac8_1003_u32 as i32;
pub(crate) const ALREADY_ACTIVE: i32 = 0x8ac8_1005_u32 as i32;
pub(crate) const BAD_PACKET: i32 = 0x8ac8_1008_u32 as i32;

pub(crate) const ACTIVATE: u32 = 1;
pub(crate) const DEACTIVATE: u32 = 2;
pub(crate) const PROCESS: u32 = 3;
pub(crate) const NOTIFY: u32 = 4;
pub(crate) const RESET: u32 = 5;

pub(crate) const SIGNAL: u32 = 1;
pub(crate) const FLUSH: u32 = 2;
pub(crate) const RESET_DECODER: u32 = 4;
pub(crate) const PLANAR_INPUT: u32 = 2;
pub(crate) const PLANAR_OUTPUT: u32 = 4;
pub(crate) const RESULT_EVENT: u32 = 8;

pub(crate) const OUTPUT_READY: u32 = 1;
pub(crate) const NEED_MORE_INPUT: u32 = 2;
pub(crate) const MORE_OUTPUT_AVAILABLE: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ConnectRequest {
    pub(crate) operation: u32,
    pub(crate) stream_count: u32,
    pub(crate) queue_depth: u32,
    pub(crate) memory_size: u32,
    pub(crate) output_frames: u32,
    pub(crate) options: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct ConnectResponse {
    pub(crate) memory: usize,
    pub(crate) event: usize,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub(crate) struct CommandHeader {
    pub(crate) operation: u32,
    pub(crate) stream_index: u32,
    pub(crate) sequence: u32,
    pub(crate) flags: u32,
    pub(crate) context: u64,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub(crate) struct Activation {
    pub(crate) header: CommandHeader,
    pub(crate) channels: u32,
    pub(crate) initialization_size: u32,
    pub(crate) initialization_address: usize,
    pub(crate) initial_ratio: f32,
    pub(crate) processing_size: u32,
    pub(crate) processing_address: usize,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub(crate) struct Processing {
    pub(crate) header: CommandHeader,
    pub(crate) ramp: f32,
    pub(crate) target_ratio: f32,
    pub(crate) skip_frames: u32,
    pub(crate) max_frames: u32,
    pub(crate) input_size: u32,
    pub(crate) input_address: usize,
    pub(crate) output_size: u32,
    pub(crate) output_address: usize,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub(crate) struct Completion {
    pub(crate) header: CommandHeader,
    pub(crate) state_flags: u32,
    pub(crate) state_data: u64,
    pub(crate) elapsed_us: u64,
    pub(crate) error: i32,
    pub(crate) frames: u32,
    pub(crate) output_size: u32,
    pub(crate) output_address: usize,
    pub(crate) ratio: f32,
    pub(crate) input_size: u32,
    pub(crate) input_address: usize,
}

impl Completion {
    pub(crate) fn new(header: CommandHeader) -> Self {
        Self {
            header,
            state_flags: 0,
            state_data: 0,
            elapsed_us: 0,
            error: 0,
            frames: 0,
            output_size: 0,
            output_address: 0,
            ratio: 1.0,
            input_size: 0,
            input_address: 0,
        }
    }
}

pub(crate) enum Command {
    Activate(Activation),
    Deactivate,
    Process(Processing),
    Notify,
    Reset,
}

impl Command {
    pub(crate) unsafe fn read(address: *const c_void, header: CommandHeader) -> Option<Self> {
        Some(match header.operation {
            ACTIVATE => Self::Activate(unsafe { address.cast::<Activation>().read_unaligned() }),
            DEACTIVATE => Self::Deactivate,
            PROCESS => Self::Process(unsafe { address.cast::<Processing>().read_unaligned() }),
            NOTIFY => Self::Notify,
            RESET => Self::Reset,
            _ => return None,
        })
    }
}

const _: () = {
    assert!(size_of::<ConnectRequest>() == 24);
    assert!(size_of::<ConnectResponse>() == 16);
    assert!(size_of::<CommandHeader>() == 24);
    assert!(size_of::<Activation>() == 56);
    assert!(size_of::<Processing>() == 64);
    assert!(size_of::<Completion>() == 80);
};
