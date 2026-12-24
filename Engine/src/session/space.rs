use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Foundation::ERROR_SHARING_VIOLATION,
    Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
};

use super::{
    document,
    identity::{Build, BuildChange, InstallationId},
};

#[derive(Debug)]
pub enum SpaceError {
    Busy,
    Io { path: PathBuf, cause: io::Error },
    Record(String),
}

impl fmt::Display for SpaceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy => formatter.write_str("the installation already has an open session"),
            Self::Io { path, cause } => {
                write!(formatter, "could not prepare {}: {cause}", path.display())
            }
            Self::Record(reason) => write!(formatter, "installation.json: {reason}"),
        }
    }
}

impl std::error::Error for SpaceError {}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    installation_id: InstallationId,
    build: Build,
}

#[derive(Debug)]
pub struct InstallationSpace {
    id: InstallationId,
    build: Build,
    change: BuildChange,
    root: PathBuf,
    saves: PathBuf,
    cache: PathBuf,
    logs: PathBuf,
    settings: PathBuf,
    _directories: [File; 6],
    _lock: File,
}

#[derive(Debug)]
pub struct PendingInstallationSpace(InstallationSpace);

impl InstallationSpace {
    pub fn open(data_root: &Path, id: InstallationId, build: Build) -> Result<Self, SpaceError> {
        Self::prepare(data_root, id, build)?.commit()
    }

    pub fn prepare(
        data_root: &Path,
        id: InstallationId,
        build: Build,
    ) -> Result<PendingInstallationSpace, SpaceError> {
        let data_root = at(data_root, |root| fs::canonicalize(root))?;
        let data_directory = at(&data_root, hold_directory)?;
        let installations = data_root.join("installations");
        let installations_directory = at(&installations, ensure_directory)?;
        let root = installations.join(id.to_string());
        let root_directory = at(&root, ensure_directory)?;
        let lock = lock(&root.join("session.lock"))?;

        let record_path = root.join("installation.json");
        let change = recorded_change(&record_path, id, build)?;

        let saves = root.join("saves");
        let cache = root.join("cache");
        let logs = root.join("logs");
        let directories = [
            at(&saves, ensure_directory)?,
            at(&cache, ensure_directory)?,
            at(&logs, ensure_directory)?,
            root_directory,
            installations_directory,
            data_directory,
        ];
        Ok(PendingInstallationSpace(Self {
            id,
            build,
            change,
            settings: root.join("settings.json"),
            root,
            saves,
            cache,
            logs,
            _directories: directories,
            _lock: lock,
        }))
    }

    pub fn id(&self) -> InstallationId {
        self.id
    }

    pub fn build(&self) -> Build {
        self.build
    }

    pub fn change(&self) -> BuildChange {
        self.change
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn saves(&self) -> &Path {
        &self.saves
    }

    pub fn cache(&self) -> &Path {
        &self.cache
    }

    pub fn logs(&self) -> &Path {
        &self.logs
    }

    pub fn settings(&self) -> &Path {
        &self.settings
    }
}

impl PendingInstallationSpace {
    pub fn settings(&self) -> &Path {
        self.0.settings()
    }

    pub fn commit(self) -> Result<InstallationSpace, SpaceError> {
        let space = self.0;
        if space.change != BuildChange::Unchanged {
            let record = Record {
                installation_id: space.id,
                build: space.build,
            };
            at(&space.root.join("installation.json"), |path| {
                document::publish(path, &record)
            })?;
        }
        Ok(space)
    }
}

fn at<T>(path: &Path, operation: impl FnOnce(&Path) -> io::Result<T>) -> Result<T, SpaceError> {
    operation(path).map_err(|cause| SpaceError::Io {
        path: path.to_owned(),
        cause,
    })
}

fn ensure_directory(path: &Path) -> io::Result<File> {
    match fs::create_dir(path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    hold_directory(path)
}

fn hold_directory(path: &Path) -> io::Result<File> {
    let directory = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    document::reject_reparse_point(&directory)?;
    if !directory.metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    Ok(directory)
}

fn lock(path: &Path) -> Result<File, SpaceError> {
    let opened = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path);
    match opened {
        Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
            Err(SpaceError::Busy)
        }
        opened => at(path, |_| {
            let file = opened?;
            document::reject_reparse_point(&file)?;
            Ok(file)
        }),
    }
}

fn recorded_change(
    path: &Path,
    id: InstallationId,
    build: Build,
) -> Result<BuildChange, SpaceError> {
    let Some(record) = document::load::<Record>(path).map_err(SpaceError::Record)? else {
        return Ok(BuildChange::First);
    };
    if record.installation_id != id {
        return Err(SpaceError::Record(format!(
            "it belongs to installation {}",
            record.installation_id
        )));
    }
    Ok(if record.build == build {
        BuildChange::Unchanged
    } else {
        BuildChange::Updated {
            previous: record.build,
        }
    })
}
