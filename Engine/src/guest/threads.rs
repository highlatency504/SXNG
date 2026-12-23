use std::{
    os::windows::io::AsRawHandle,
    thread::{self, JoinHandle},
};

use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::WaitForSingleObject,
};

use super::{resources::Resources, services::Status};

const MAX_ACTIVE_THREADS: usize = 8;
const MAX_WAIT_MS: u32 = 30_000;

pub(super) type ThreadEntry = unsafe extern "system" fn(u64) -> u32;

pub(super) struct Threads(Resources<JoinHandle<u32>>);

impl Threads {
    pub(super) fn new() -> Self {
        Self(Resources::new(MAX_ACTIVE_THREADS))
    }

    pub(super) unsafe fn start(
        &mut self,
        entry: ThreadEntry,
        argument: u64,
    ) -> Result<u32, Status> {
        self.0.open(|| {
            thread::Builder::new()
                .spawn(move || unsafe { entry(argument) })
                .map_err(|_| Status::Io)
        })
    }

    pub(super) fn wait(&mut self, id: u32, timeout_ms: u32) -> Result<u32, Status> {
        if timeout_ms > MAX_WAIT_MS {
            return Err(Status::InvalidArgument);
        }
        let worker = self.0.get_mut(id)?;
        match unsafe { WaitForSingleObject(worker.as_raw_handle(), timeout_ms) } {
            WAIT_OBJECT_0 => self.0.close(id)?.join().map_err(|_| Status::Io),
            WAIT_TIMEOUT => Err(Status::Timeout),
            _ => Err(Status::Io),
        }
    }

    pub(super) fn finish(&mut self) -> usize {
        let workers = self.0.take_all();
        let count = workers.len();
        for worker in workers.into_values() {
            let _ = worker.join();
        }
        count
    }
}

impl Drop for Threads {
    fn drop(&mut self) {
        self.finish();
    }
}
