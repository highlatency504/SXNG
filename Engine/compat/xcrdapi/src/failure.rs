use std::{ffi::c_void, io, mem, sync::Mutex};

use windows_sys::Win32::Foundation::{HANDLE, S_OK};

use super::{
    abi::{
        COMMAND_NONE, COMMAND_REQUEST, COMMAND_SIGNAL, COMMAND_STATUS, ErrorRecord, FailureDetail,
        FirstFailure, RequestFailure, SignalFailure, StatusFailure,
    },
    event::Event,
    lock,
    metrics::{METRICS, count},
};

pub(super) struct ErrorLog {
    state: Mutex<State>,
    signaled: Event,
}

struct State {
    count: u32,
    first: Option<Box<FirstFailure>>,
}

unsafe impl Send for State {}

impl ErrorLog {
    pub(super) fn new() -> io::Result<Self> {
        Ok(Self {
            state: Mutex::new(State {
                count: 0,
                first: None,
            }),
            signaled: Event::manual_reset()?,
        })
    }

    pub(super) fn request(&self, hresult: i32, describe: impl FnOnce() -> RequestFailure) {
        self.record(hresult, COMMAND_REQUEST, || FailureDetail {
            request: describe(),
        });
    }

    pub(super) fn status(&self, hresult: i32, array: usize, index: u32) {
        self.record(hresult, COMMAND_STATUS, || FailureDetail {
            status: StatusFailure {
                array: array as *mut c_void,
                index,
            },
        });
    }

    pub(super) fn signal(&self, hresult: i32, fence: usize, value: u64) {
        self.record(hresult, COMMAND_SIGNAL, || FailureDetail {
            signal: SignalFailure {
                fence: fence as *mut c_void,
                value,
            },
        });
    }

    fn record(&self, hresult: i32, command: i32, detail: impl FnOnce() -> FailureDetail) {
        count(&METRICS.errors);
        let mut state = lock(&self.state);
        state.count = state.count.saturating_add(1);
        if state.first.is_none() {
            state.first = Some(Box::new(FirstFailure {
                hresult,
                command,
                detail: detail(),
            }));
        }
        self.signaled.set();
    }

    pub(super) fn retrieve(&self) -> ErrorRecord {
        let mut state = lock(&self.state);
        self.signaled.reset();
        let failure_count = mem::take(&mut state.count);
        let first = state.first.take().map_or_else(
            || FirstFailure {
                hresult: S_OK,
                command: COMMAND_NONE,
                detail: unsafe { mem::zeroed() },
            },
            |first| *first,
        );
        ErrorRecord {
            failure_count,
            first,
        }
    }

    pub(super) fn event(&self) -> io::Result<HANDLE> {
        self.signaled.duplicate()
    }
}
