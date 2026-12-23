mod executable;
mod files;
mod resources;
mod services;
mod threads;
mod windows;
mod wire;

use std::{
    ffi::CStr,
    fs::{self, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process,
};

use serde::Serialize;
use sxng_engine::pe::{self, ImageKind, InspectError};
use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

use files::Files;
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
    Image(InspectError),
    State(io::Error),
    Load(io::Error),
    MissingExport(&'static CStr),
    UnavailableServices(u64),
    Unload(io::Error),
    Handshake(String),
    Protocol(String),
    Timeout(&'static str),
    Child(io::Error),
}

pub(crate) unsafe fn run(
    image: &Path,
    state_dir: &Path,
    trace: impl Fn(&'static str),
) -> Result<RunReport, RunError> {
    trace("preflight");
    let open_error = |cause| {
        RunError::Image(InspectError::Io {
            phase: "open",
            cause,
        })
    };
    let image = fs::canonicalize(image).map_err(open_error)?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&image)
        .map_err(open_error)?;
    let kind = pe::inspect_kind(file.try_clone().map_err(open_error)?).map_err(RunError::Image)?;
    if kind == ImageKind::Executable
        && !image
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"))
    {
        return Err(RunError::Image(InspectError::Invalid {
            phase: "headers",
            reason: "native guest path must end in .exe",
        }));
    }
    let files = Files::new(state_dir).map_err(RunError::State)?;
    let report = match kind {
        ImageKind::Dll => unsafe { run_module(&image, files, trace) },
        ImageKind::Executable => run_executable(&image, files, trace),
    };
    drop(file);
    report
}

unsafe fn run_module(
    image: &Path,
    files: Files,
    trace: impl Fn(&'static str),
) -> Result<RunReport, RunError> {
    trace("load");
    let module = unsafe { Module::load(image) }.map_err(RunError::Load)?;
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
    files: Files,
    trace: impl Fn(&'static str),
) -> Result<RunReport, RunError> {
    let (guest_process_id, guest_exit_code, outcome) = executable::run(image, files, trace)?;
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
