use serde::{Serialize, de::DeserializeOwned};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;
use uuid::Uuid;

const LOCK_ATTEMPTS: u32 = 30;
const LOCK_INTERVAL: Duration = Duration::from_millis(50);
const SHARING_VIOLATION: i32 = 32;

#[derive(Debug)]
pub struct LauncherError(pub String);

impl fmt::Display for LauncherError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LauncherError {}
impl From<io::Error> for LauncherError {
    fn from(error: io::Error) -> Self {
        Self(error.to_string())
    }
}
impl From<serde_json::Error> for LauncherError {
    fn from(error: serde_json::Error) -> Self {
        Self(error.to_string())
    }
}
pub type Result<T> = std::result::Result<T, LauncherError>;

fn isolated_data() -> Option<PathBuf> {
    std::env::var_os("SXNG_DATA_DIRECTORY")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub fn has_isolated_data() -> bool {
    isolated_data().is_some()
}

pub fn data_directory() -> Result<PathBuf> {
    let path = match isolated_data() {
        Some(path) => path,
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(|| {
            LauncherError("No local application data directory is available.".into())
        })?)
        .join("SXNG"),
    };
    Ok(std::path::absolute(path)?)
}

pub fn installation_directory(root: &Path, id: Uuid) -> PathBuf {
    root.join("installations").join(id.to_string())
}

pub(crate) fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => {
            let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
            Ok(Some(serde_json::from_slice(bytes)?))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn write<T: Serialize>(root: &Path, name: &str, value: &T) -> Result<()> {
    fs::create_dir_all(root)?;
    let mut temporary = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(temporary.as_file_mut(), value)?;
    temporary.flush()?;
    temporary.as_file().sync_all()?;
    temporary
        .persist(root.join(name))
        .map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn open_exclusive(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
        options.open(path)
    }
    #[cfg(not(windows))]
    {
        let file = options.open(path)?;
        file.try_lock().map_err(io::Error::from)?;
        Ok(file)
    }
}

pub(crate) fn is_shared(error: &io::Error) -> bool {
    error.raw_os_error() == Some(SHARING_VIOLATION) || error.kind() == io::ErrorKind::WouldBlock
}

pub(crate) fn lock(root: &Path, name: &str) -> Result<File> {
    fs::create_dir_all(root)?;
    let path = root.join(name);
    for _ in 0..LOCK_ATTEMPTS {
        match open_exclusive(&path) {
            Err(error) if is_shared(&error) => thread::sleep(LOCK_INTERVAL),
            opened => return Ok(opened?),
        }
    }
    Err(LauncherError("The launcher data is busy.".into()))
}
