use std::{env, io, path::Path, process::ExitCode};

use serde::Serialize;
use sxng_engine::pe::{self, InspectError};
#[cfg(all(windows, target_arch = "x86_64"))]
use sxng_engine::{
    hle,
    session::{EffectiveConfig, INPUT_PROFILE_VARIABLE, SpaceError},
};

mod arguments;
#[cfg(all(windows, target_arch = "x86_64"))]
mod guest;

use arguments::{Command, Installation, State};
#[cfg(all(windows, target_arch = "x86_64"))]
use guest::{
    GuestImage, LinkedModule, PrepareError, Prepared, Request, RunError, RunReport, SessionReport,
};

const SCHEMA_VERSION: u32 = 1;
const USAGE: &str = "usage: sxng-runner inspect <image> | link <guest.exe|guest.dll> | \
    session <image> --data-dir <dir> --installation <guid> [--set key=value]... \
    [--input-profile <file>] | \
    run <guest.exe|guest.dll> (--state-dir <dir> | --data-dir <dir> --installation <guid> \
    [--set key=value]... [--input-profile <file>]) [--trace]";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report<T> {
    schema_version: u32,
    #[serde(flatten)]
    data: T,
}

#[derive(Serialize)]
struct Diagnostic<'a> {
    phase: &'a str,
    message: &'a str,
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[derive(Serialize)]
struct SessionOnly<'a> {
    session: SessionReport<'a>,
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[derive(Serialize)]
struct InstallationRun<'a> {
    #[serde(flatten)]
    run: RunReport,
    session: SessionReport<'a>,
}

fn main() -> ExitCode {
    match Command::parse(env::args_os().skip(1)) {
        Some(Command::Inspect { image }) => match pe::inspect(&image) {
            Ok(report) => success(report),
            Err(error) => image_diagnostic(error),
        },
        Some(Command::Link { image }) => link(&image),
        Some(Command::Session {
            image,
            installation,
        }) => session(&image, installation),
        Some(Command::Run {
            image,
            state,
            trace,
        }) => run(&image, state, trace),
        None => diagnostic(2, "arguments", USAGE),
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[derive(Serialize)]
struct Linkage {
    modules: Vec<LinkedModule>,
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn link(image: &Path) -> ExitCode {
    match GuestImage::open(image).and_then(|image| image.link()) {
        Ok(modules) => success(Linkage { modules }),
        Err(error) => image_diagnostic(error),
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn session(image: &Path, installation: Installation) -> ExitCode {
    match prepare(image, installation) {
        Ok((_, prepared)) => success(SessionOnly {
            session: prepared.report(),
        }),
        Err(code) => code,
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn run(image: &Path, state: State, trace: bool) -> ExitCode {
    use std::io::Write;

    let emit_phase = |phase| {
        if trace {
            let _ = writeln!(io::stderr().lock(), "{phase}");
        }
    };
    emit_phase("preflight");
    unsafe { env::remove_var(INPUT_PROFILE_VARIABLE) };
    match state {
        State::Directory(directory) => {
            let image = match GuestImage::open(image) {
                Ok(image) => image,
                Err(error) => return image_diagnostic(error),
            };
            let time_limit = EffectiveConfig::default().session_timeout.value;
            match unsafe { guest::run(image, &directory, time_limit, emit_phase) } {
                Ok(report) => success(report),
                Err(error) => run_diagnostic(error),
            }
        }
        State::Installation(installation) => {
            let (image, prepared) = match prepare(image, installation) {
                Ok(ready) => ready,
                Err(code) => return code,
            };
            if let Err(error) = unsafe { prepared.publish_input() } {
                return diagnostic(6, "input", &error.to_string());
            }
            match unsafe { guest::run(image, prepared.saves(), prepared.time_limit(), emit_phase) }
            {
                Ok(run) => success(InstallationRun {
                    run,
                    session: prepared.report(),
                }),
                Err(error) => run_diagnostic(error),
            }
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn prepare(image: &Path, installation: Installation) -> Result<(GuestImage, Prepared), ExitCode> {
    let request =
        Request::parse(installation).map_err(|message| diagnostic(2, "arguments", &message))?;
    let mut image = GuestImage::open(image).map_err(image_diagnostic)?;
    let prepared = request.prepare(&mut image).map_err(|error| match error {
        PrepareError::Image(error) => diagnostic(3, "read", &error.to_string()),
        PrepareError::Space(SpaceError::Busy) => {
            diagnostic(13, "busy", "the installation already has an open session")
        }
        PrepareError::Space(error) => diagnostic(6, "state", &error.to_string()),
        PrepareError::Settings(error) => diagnostic(6, "settings", &error.to_string()),
        PrepareError::Input(error) => diagnostic(6, "input", &error.to_string()),
    })?;
    Ok((image, prepared))
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn run_diagnostic(error: RunError) -> ExitCode {
    match error {
        RunError::State(error) => diagnostic(6, "state", &error.to_string()),
        RunError::Load(message) => diagnostic(7, "load", &message),
        RunError::Loader(status) => diagnostic(
            7,
            "load",
            &format!("Windows could not load the guest process (0x{status:08X})"),
        ),
        RunError::Disconnected(error) => {
            diagnostic(10, "protocol", &format!("guest pipe: {error}"))
        }
        RunError::MissingExport(symbol) => diagnostic(
            8,
            "link",
            &format!("missing guest export {}", symbol.to_string_lossy()),
        ),
        RunError::UnavailableServices(mask) => {
            let known: Vec<_> = hle::names(mask).collect();
            let names = if known.is_empty() {
                String::new()
            } else {
                format!(" ({})", known.join(", "))
            };
            diagnostic(
                8,
                "link",
                &format!("unsupported SXNG service mask 0x{mask:016X}{names}"),
            )
        }
        RunError::Unload(error) => diagnostic(9, "unload", &error.to_string()),
        RunError::Handshake(message) => diagnostic(8, "handshake", &message),
        RunError::Protocol(message) => diagnostic(10, "protocol", &message),
        RunError::Timeout(phase) => {
            diagnostic(11, phase, "guest process exceeded its execution deadline")
        }
        RunError::Child(error) => diagnostic(12, "process", &error.to_string()),
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn link(_: &Path) -> ExitCode {
    diagnostic(6, "host", "link requires Windows x64")
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn session(_: &Path, _: Installation) -> ExitCode {
    diagnostic(6, "host", "session requires Windows x64")
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn run(_: &Path, _: State, _: bool) -> ExitCode {
    diagnostic(6, "host", "run requires Windows x64")
}

fn image_diagnostic(error: InspectError) -> ExitCode {
    let code = match error {
        InspectError::Io { .. } => 3,
        InspectError::Unsupported { .. } => 4,
        InspectError::Invalid { .. } => 5,
    };
    diagnostic(code, error.phase(), &error.to_string())
}

fn success<T: Serialize>(data: T) -> ExitCode {
    let report = Report {
        schema_version: SCHEMA_VERSION,
        data,
    };
    if serde_json::to_writer(io::stdout().lock(), &report).is_err() {
        return diagnostic(3, "stdout", "could not write runner report");
    }
    ExitCode::SUCCESS
}

fn diagnostic(code: u8, phase: &str, message: &str) -> ExitCode {
    let report = Report {
        schema_version: SCHEMA_VERSION,
        data: Diagnostic { phase, message },
    };
    let _ = serde_json::to_writer(io::stderr().lock(), &report);
    ExitCode::from(code)
}
