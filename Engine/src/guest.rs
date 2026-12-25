mod executable;
mod files;
mod installation;
mod modules;
mod resources;
mod services;
mod threads;
mod windows;
mod wire;

use std::{
    ffi::CStr,
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process,
    time::Duration,
};

use serde::Serialize;
use sxng_engine::pe::{self, ImageKind, InspectError};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use files::Files;
pub(crate) use installation::{PrepareError, Prepared, Request, SessionReport};
pub(crate) use modules::LinkedModule;
use services::{AVAILABLE_SERVICES, ObservationV1, Session};
use windows::Module;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunReport {
    process_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    guest_process_id: Option<u32>,
    guest_exit_code: u32,
    guest_observation: ObservationV1,
    events: Vec<RunEvent>,
}

#[derive(Serialize)]
#[serde(tag = "event", rename_all = "camelCase")]
enum RunEvent {
    ImageValidated,
    ModuleLoaded,
    ProcessStarted,
    ServicesConnected,
    GuestEntered,
    ClockRead {
        calls: u64,
        #[serde(rename = "lastNs")]
        last_ns: u64,
    },
    GuestReturned,
    GuestFinished,
    ResourcesReleased {
        #[serde(rename = "threadsJoined")]
        threads_joined: usize,
        #[serde(rename = "filesClosed")]
        files_closed: usize,
    },
    ModuleReleased,
    ProcessExited,
}

pub(crate) enum RunError {
    State(io::Error),
    Load(String),
    Loader(u32),
    Disconnected(io::Error),
    MissingExport(&'static CStr),
    UnavailableServices(u64),
    Unload(io::Error),
    Handshake(String),
    Protocol(String),
    Timeout(&'static str),
    Child(io::Error),
}

pub(crate) struct GuestImage {
    path: PathBuf,
    file: File,
    kind: ImageKind,
}

impl GuestImage {
    pub(crate) fn open(path: &Path) -> Result<Self, InspectError> {
        let open_error = |cause| InspectError::Io {
            phase: "open",
            cause,
        };
        let path = fs::canonicalize(path).map_err(open_error)?;
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&path)
            .map_err(open_error)?;
        let kind = pe::inspect_kind(file.try_clone().map_err(open_error)?)?;
        if kind == ImageKind::Executable
            && !path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
        {
            return Err(InspectError::Invalid {
                phase: "headers",
                reason: "native guest path must end in .exe",
            });
        }
        Ok(Self { path, file, kind })
    }

    pub(crate) fn link(&self) -> Result<Vec<LinkedModule>, InspectError> {
        modules::link(&self.path, self.kind)
    }
}

pub(crate) unsafe fn run(
    image: GuestImage,
    state_dir: &Path,
    time_limit: Option<Duration>,
    trace: impl Fn(&'static str),
) -> Result<RunReport, RunError> {
    let files = Files::new(state_dir).map_err(RunError::State)?;
    let modules = modules::directory().map_err(|error| RunError::Load(error.to_string()))?;
    modules::report_load_errors_to_caller();
    match image.kind {
        ImageKind::Dll => unsafe { run_module(&image.path, &modules, files, trace) },
        ImageKind::Executable => run_executable(&image.path, &modules, files, time_limit, trace),
    }
}

unsafe fn run_module(
    image: &Path,
    modules: &Path,
    files: Files,
    trace: impl Fn(&'static str),
) -> Result<RunReport, RunError> {
    trace("load");
    let module = unsafe { Module::load(image, modules) }.map_err(|error| {
        RunError::Load(format!(
            "{error}; {}",
            modules::explain(image, ImageKind::Dll)
        ))
    })?;
    trace("link");
    let required = unsafe { module.required_services() }.map_err(RunError::MissingExport)?;
    let missing = required & !AVAILABLE_SERVICES;
    if missing != 0 {
        return Err(RunError::UnavailableServices(missing));
    }

    let session = Session::new(files);
    let services = session.services();
    let mut observation = ObservationV1::default();
    let mut events = vec![
        RunEvent::ImageValidated,
        RunEvent::ModuleLoaded,
        RunEvent::GuestEntered,
    ];
    trace("guest");
    let guest_exit_code =
        unsafe { module.invoke(&services, &mut observation) }.map_err(RunError::MissingExport)?;
    trace("cleanup");
    let summary = session.finish();
    if summary.clock_calls != 0 {
        events.push(RunEvent::ClockRead {
            calls: summary.clock_calls,
            last_ns: summary.clock_last_ns,
        });
    }
    events.push(RunEvent::GuestReturned);
    if summary.threads_joined != 0 || summary.files_closed != 0 {
        events.push(RunEvent::ResourcesReleased {
            threads_joined: summary.threads_joined,
            files_closed: summary.files_closed,
        });
    }
    drop(session);
    trace("unload");
    module.close().map_err(RunError::Unload)?;
    events.push(RunEvent::ModuleReleased);
    Ok(RunReport {
        process_id: process::id(),
        guest_process_id: None,
        guest_exit_code,
        guest_observation: observation,
        events,
    })
}

fn run_executable(
    image: &Path,
    modules: &Path,
    files: Files,
    time_limit: Option<Duration>,
    trace: impl Fn(&'static str),
) -> Result<RunReport, RunError> {
    let (guest_process_id, guest_exit_code, outcome) =
        executable::run(image, modules, files, time_limit, trace).map_err(|error| match error {
            RunError::Loader(status) => RunError::Load(format!(
                "Windows could not load the guest process (0x{status:08X}); {}",
                modules::explain(image, ImageKind::Executable)
            )),
            error => error,
        })?;
    let mut events = vec![
        RunEvent::ImageValidated,
        RunEvent::ProcessStarted,
        RunEvent::ServicesConnected,
    ];
    if outcome.clock.calls != 0 {
        events.push(RunEvent::ClockRead {
            calls: outcome.clock.calls,
            last_ns: outcome.clock.last_ns,
        });
    }
    events.push(RunEvent::GuestFinished);
    if outcome.files_closed != 0 {
        events.push(RunEvent::ResourcesReleased {
            threads_joined: 0,
            files_closed: outcome.files_closed,
        });
    }
    events.push(RunEvent::ProcessExited);

    Ok(RunReport {
        process_id: process::id(),
        guest_process_id: Some(guest_process_id),
        guest_exit_code,
        guest_observation: ObservationV1::new(guest_process_id, outcome.marker, outcome.value),
        events,
    })
}
