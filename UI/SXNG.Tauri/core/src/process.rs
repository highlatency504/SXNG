use crate::catalog::GameInstallation;
use crate::storage::LauncherError;
use crate::{EffectiveProfile, TitleProfile};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const OUTPUT_LIMIT: usize = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub schema_version: u32,
    pub architecture: String,
    pub entry_point_rva: u32,
    pub sections: Vec<Value>,
    pub imports: Vec<String>,
    pub has_tls: bool,
}

#[derive(Clone, Debug)]
pub enum RunnerError {
    Failed(String),
    Cancelled,
}

impl std::fmt::Display for RunnerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed(message) => formatter.write_str(message),
            Self::Cancelled => formatter.write_str("The session was cancelled."),
        }
    }
}

impl std::error::Error for RunnerError {}

impl From<io::Error> for RunnerError {
    fn from(error: io::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<RunnerError> for LauncherError {
    fn from(error: RunnerError) -> Self {
        Self(error.to_string())
    }
}

#[derive(Clone)]
pub struct Runner {
    executable: PathBuf,
}

impl Runner {
    pub fn new(executable: PathBuf) -> Self {
        Self { executable }
    }

    pub fn locate() -> crate::Result<Self> {
        let path = match std::env::var_os("SXNG_RUNNER_PATH").filter(|value| !value.is_empty()) {
            Some(path) => std::path::absolute(PathBuf::from(path))?,
            None => std::env::current_exe()?.with_file_name("sxng-runner.exe"),
        };
        Ok(Self::new(path))
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    pub fn available(&self) -> bool {
        self.executable.is_file()
    }

    pub fn inspect(&self, game: &GameInstallation) -> Result<Inspection, RunnerError> {
        let mut command = self.command("inspect", game);
        let output = execute(
            &mut command,
            &AtomicBool::new(false),
            Some(Duration::from_secs(15)),
        )?;
        let inspection: Inspection = serde_json::from_value(output).map_err(|error| {
            RunnerError::Failed(format!("Invalid inspection response: {error}"))
        })?;
        Ok(inspection)
    }

    pub(crate) fn run(
        &self,
        game: &GameInstallation,
        data_root: &Path,
        profile: &TitleProfile,
        controls: &Path,
        cancel: &AtomicBool,
    ) -> Result<Value, RunnerError> {
        let mut command = self.installation_command("run", game, data_root, profile);
        command.arg("--input-profile").arg(controls);
        let report = execute(&mut command, cancel, None)?;
        if report
            .get("guestExitCode")
            .and_then(Value::as_u64)
            .is_none()
        {
            return Err(RunnerError::Failed(
                "Runner response is missing its guest exit code.".into(),
            ));
        }
        Ok(report)
    }

    pub fn effective_profile(
        &self,
        game: &GameInstallation,
        data_root: &Path,
        profile: &TitleProfile,
    ) -> Result<EffectiveProfile, RunnerError> {
        let mut command = self.installation_command("session", game, data_root, profile);
        let report = execute(
            &mut command,
            &AtomicBool::new(false),
            Some(Duration::from_secs(30)),
        )?;
        if report["session"]["installationId"]
            .as_str()
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            != Some(game.id)
        {
            return Err(RunnerError::Failed(
                "Runner returned another installation identity.".into(),
            ));
        }
        serde_json::from_value(report["session"]["config"].clone())
            .map_err(|error| RunnerError::Failed(format!("Invalid effective profile: {error}")))
    }

    fn installation_command(
        &self,
        operation: &str,
        game: &GameInstallation,
        data_root: &Path,
        profile: &TitleProfile,
    ) -> Command {
        let mut command = self.command(operation, game);
        command
            .arg("--data-dir")
            .arg(data_root)
            .arg("--installation")
            .arg(game.id.to_string())
            .args(profile.arguments());
        command
    }

    fn command(&self, operation: &str, game: &GameInstallation) -> Command {
        let mut command = Command::new(&self.executable);
        command.arg(operation).arg(&game.executable_path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        command
    }
}

fn capture(
    mut pipe: impl Read + Send + 'static,
) -> thread::JoinHandle<io::Result<(Vec<u8>, bool)>> {
    thread::spawn(move || {
        let mut result = Vec::new();
        let mut buffer = [0; 8192];
        let mut overflow = false;
        loop {
            let count = pipe.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            let copy = count.min(OUTPUT_LIMIT.saturating_sub(result.len()));
            result.extend_from_slice(&buffer[..copy]);
            overflow |= copy < count;
        }
        Ok((result, overflow))
    })
}

#[cfg(windows)]
mod job {
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::process::Child;
    use std::ptr;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    pub struct Job(#[expect(dead_code)] OwnedHandle);

    impl Job {
        pub fn contain(child: &Child) -> io::Result<Self> {
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let owner = Self(unsafe { OwnedHandle::from_raw_handle(job) });
            let contained = unsafe {
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    ptr::from_ref(&limits).cast(),
                    size_of_val(&limits) as u32,
                ) != 0
                    && AssignProcessToJobObject(job, child.as_raw_handle()) != 0
            };
            if contained {
                Ok(owner)
            } else {
                Err(io::Error::last_os_error())
            }
        }
    }
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn execute(
    command: &mut Command,
    cancel: &AtomicBool,
    timeout: Option<Duration>,
) -> Result<Value, RunnerError> {
    if cancel.load(Ordering::Acquire) {
        return Err(RunnerError::Cancelled);
    }
    let mut guard = ChildGuard(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?,
    );
    let child = &mut guard.0;
    #[cfg(windows)]
    let _job = job::Job::contain(child)?;
    let stdout = capture(child.stdout.take().expect("piped stdout"));
    let stderr = capture(child.stderr.take().expect("piped stderr"));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Ok(status);
        }
        let interrupted = cancel.load(Ordering::Acquire);
        let expired = timeout.is_some_and(|limit| start.elapsed() >= limit);
        if interrupted || expired {
            let result = child.kill();
            if result.is_err() && child.try_wait()?.is_none() {
                result?;
            }
            child.wait()?;
            break Err(if interrupted {
                RunnerError::Cancelled
            } else {
                RunnerError::Failed("The runner operation timed out.".into())
            });
        }
        thread::sleep(Duration::from_millis(25));
    };
    let join = |handle: thread::JoinHandle<io::Result<(Vec<u8>, bool)>>| {
        handle
            .join()
            .map_err(|_| RunnerError::Failed("Runner output capture failed.".into()))?
            .map_err(RunnerError::from)
    };
    let (stdout, truncated) = join(stdout)?;
    let (stderr, _) = join(stderr)?;
    let status = status?;
    if !status.success() {
        let message = String::from_utf8_lossy(&stderr);
        return Err(RunnerError::Failed(format!(
            "Runner exited with {}. {}",
            status,
            message.trim()
        )));
    }
    if truncated {
        return Err(RunnerError::Failed(
            "Runner output exceeded the limit.".into(),
        ));
    }
    let result: Value = serde_json::from_slice(&stdout)
        .map_err(|error| RunnerError::Failed(format!("Invalid runner response: {error}")))?;
    if result.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err(RunnerError::Failed(
            "Unsupported runner response schema.".into(),
        ));
    }
    Ok(result)
}
