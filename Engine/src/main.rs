use std::{env, io, path::Path, process::ExitCode};

use serde::Serialize;
use sxng_engine::pe::{self, InspectError};

#[cfg(all(windows, target_arch = "x86_64"))]
mod guest;

const SCHEMA_VERSION: u32 = 1;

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

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let (Some(operation), Some(path)) = (args.next(), args.next()) else {
        return usage();
    };
    if path.is_empty() {
        return usage();
    }

    if operation == "inspect" && args.next().is_none() {
        return match pe::inspect(Path::new(&path)) {
            Ok(report) => success(report),
            Err(error) => image_diagnostic(error),
        };
    }
    if operation == "run"
        && let (Some(flag), Some(state_dir)) = (args.next(), args.next())
        && flag == "--state-dir"
        && !state_dir.is_empty()
    {
        let trace = match args.next() {
            None => false,
            Some(flag) if flag == "--trace" && args.next().is_none() => true,
            _ => return usage(),
        };
        return run(Path::new(&path), Path::new(&state_dir), trace);
    }
    usage()
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn run(path: &Path, state_dir: &Path, trace: bool) -> ExitCode {
    use std::io::Write;

    use guest::RunError;

    let emit_phase = |phase| {
        if trace {
            let _ = writeln!(io::stderr().lock(), "{phase}");
        }
    };
    match unsafe { guest::run(path, state_dir, emit_phase) } {
        Ok(report) => success(report),
        Err(RunError::Image(error)) => image_diagnostic(error),
        Err(RunError::State(error)) => diagnostic(6, "state", &error.to_string()),
        Err(RunError::Load(error)) => diagnostic(7, "load", &error.to_string()),
        Err(RunError::MissingExport(symbol)) => diagnostic(
            8,
            "link",
            &format!("missing guest export {}", symbol.to_string_lossy()),
        ),
        Err(RunError::UnavailableServices(mask)) => diagnostic(
            8,
            "link",
            &format!("unsupported SXNG service mask 0x{mask:016X}"),
        ),
        Err(RunError::Unload(error)) => diagnostic(9, "unload", &error.to_string()),
        Err(RunError::Handshake(message)) => diagnostic(8, "handshake", &message),
        Err(RunError::Protocol(message)) => diagnostic(10, "protocol", &message),
        Err(RunError::Timeout(phase)) => {
            diagnostic(11, phase, "guest process exceeded its execution deadline")
        }
        Err(RunError::Child(error)) => diagnostic(12, "process", &error.to_string()),
    }
}

#[cfg(not(all(windows, target_arch = "x86_64")))]
fn run(_: &Path, _: &Path, _: bool) -> ExitCode {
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

fn usage() -> ExitCode {
    diagnostic(
        2,
        "arguments",
        "usage: sxng-runner inspect <image> | run <guest.exe|guest.dll> --state-dir <dir> [--trace]",
    )
}

fn diagnostic(code: u8, phase: &str, message: &str) -> ExitCode {
    let report = Report {
        schema_version: SCHEMA_VERSION,
        data: Diagnostic { phase, message },
    };
    let _ = serde_json::to_writer(io::stderr().lock(), &report);
    ExitCode::from(code)
}
