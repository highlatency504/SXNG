use std::{
    io::{self, BufReader, BufWriter},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::{Child, Command, Stdio},
    ptr,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
        Threading::{CREATE_NO_WINDOW, WaitForSingleObject},
    },
};

use super::{
    RunError,
    files::Files,
    wire::{self, Outcome},
};

const SESSION_LIMIT: Duration = Duration::from_secs(8);

pub(super) fn run(
    image: &Path,
    files: Files,
    trace: impl Fn(&'static str),
) -> Result<(u32, u32, Outcome), RunError> {
    trace("process");
    let mut child = GuestProcess::start(image).map_err(RunError::Load)?;
    let deadline = Instant::now() + SESSION_LIMIT;
    let process_id = child.process.id();
    let input = child
        .process
        .stdout
        .take()
        .ok_or_else(|| RunError::Protocol("missing guest output pipe".into()))?;
    let output = child
        .process
        .stdin
        .take()
        .ok_or_else(|| RunError::Protocol("missing guest input pipe".into()))?;
    let (sender, receiver) = mpsc::sync_channel(1);
    let broker = thread::Builder::new()
        .name("sxng-guest-protocol".into())
        .spawn(move || {
            let result = wire::serve(BufReader::new(input), BufWriter::new(output), files);
            let _ = sender.send(result);
        })
        .map_err(RunError::Child)?;

    trace("protocol");
    let result = receiver.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    let result = match result {
        Ok(result) => result,
        Err(RecvTimeoutError::Disconnected) => {
            return Err(RunError::Protocol("guest service broker stopped".into()));
        }
        Err(RecvTimeoutError::Timeout) => return Err(RunError::Timeout("protocol")),
    };
    broker
        .join()
        .map_err(|_| RunError::Protocol("guest service broker stopped".into()))?;
    let outcome = result?;

    trace("wait");
    let exit_code = child.wait_until(deadline)?;
    Ok((process_id, exit_code, outcome))
}

struct GuestProcess {
    process: Child,
    job: Option<OwnedHandle>,
}

impl GuestProcess {
    fn start(image: &Path) -> io::Result<Self> {
        let job = job_for_guest()?;
        let parent = image.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "guest image has no parent directory",
            )
        })?;
        let process = Command::new(image)
            .current_dir(parent)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        let assigned =
            unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) };
        let guest = Self {
            process,
            job: Some(job),
        };
        if assigned == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(guest)
    }

    fn wait_until(&mut self, deadline: Instant) -> Result<u32, RunError> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let timeout_ms = u32::try_from(remaining.as_millis()).unwrap_or_default();
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), timeout_ms) } {
            WAIT_OBJECT_0 => {
                let status = self.process.wait().map_err(RunError::Child)?;
                status.code().map(|code| code as u32).ok_or_else(|| {
                    RunError::Child(io::Error::other("guest process has no exit code"))
                })
            }
            WAIT_TIMEOUT => Err(RunError::Timeout("wait")),
            _ => Err(RunError::Child(io::Error::last_os_error())),
        }
    }
}

impl Drop for GuestProcess {
    fn drop(&mut self) {
        drop(self.job.take());
        if !matches!(self.process.try_wait(), Ok(Some(_))) {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }
}

fn job_for_guest() -> io::Result<OwnedHandle> {
    let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}
