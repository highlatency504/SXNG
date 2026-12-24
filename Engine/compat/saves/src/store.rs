use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use windows_sys::Win32::{
    Foundation::ERROR_SHARING_VIOLATION,
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
};

use crate::{
    ContainerName, SaveError, Update,
    format::{self, Decoded, MAX_FILE_BYTES},
};

const STORE_DIRECTORY: &str = ".containers";
const LOCK_FILE: &str = "store.lock";
const PENDING_FILE: &str = "pending.tmp";
const REVISION_SUFFIX: &str = ".save";
const REMOVED_PREFIX: &str = "removed-";

pub struct SaveStore {
    directory: PathBuf,
    operations: Mutex<()>,
    _held: [File; 3],
}

#[derive(Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub revision: u64,
    pub blobs: BTreeMap<String, Vec<u8>>,
    pub damaged: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Commit {
    pub revision: u64,
    pub damaged: Option<u64>,
}

impl SaveStore {
    pub fn open(root: &Path) -> Result<Self, SaveError> {
        let root = std::path::absolute(root).map_err(SaveError::at(root))?;
        let held_root = hold_directory(&root)?;
        let directory = root.join(STORE_DIRECTORY);
        let held_directory = create_directory(&directory)?;
        let lock_path = directory.join(LOCK_FILE);
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&lock_path)
            .map_err(|cause| {
                if cause.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) {
                    SaveError::Busy
                } else {
                    SaveError::at(&lock_path)(cause)
                }
            })?;
        for name in entries(&directory)? {
            if name.starts_with(REMOVED_PREFIX) {
                let _ = fs::remove_dir_all(directory.join(name));
            }
        }
        Ok(Self {
            directory,
            operations: Mutex::new(()),
            _held: [held_root, held_directory, lock],
        })
    }

    pub fn containers(&self) -> Result<Vec<ContainerName>, SaveError> {
        let _operation = self.begin();
        let mut names = Vec::new();
        for directory in entries(&self.directory)? {
            let Some(name) = ContainerName::from_directory(&directory) else {
                continue;
            };
            if !revisions(&self.directory.join(directory))?.is_empty() {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    pub fn load(&self, container: &ContainerName) -> Result<Option<Snapshot>, SaveError> {
        let _operation = self.begin();
        let path = self.directory.join(container.directory());
        let Some(_held) = open_existing(&path)? else {
            return Ok(None);
        };
        newest_intact(&path, &revisions(&path)?)
    }

    pub fn commit(&self, container: &ContainerName, update: &Update) -> Result<Commit, SaveError> {
        let _operation = self.begin();
        let path = self.directory.join(container.directory());
        let _held = create_directory(&path)?;
        let existing = revisions(&path)?;
        let current = newest_intact(&path, &existing)?;
        let revision = existing
            .last()
            .map_or(Some(1), |newest| newest.checked_add(1))
            .ok_or(SaveError::Limit("revisions"))?;
        let empty = BTreeMap::new();
        let committed = current.as_ref().map_or(&empty, |current| &current.blobs);
        let blobs = update.apply(committed)?;
        let content = format::encode(&blobs).map_err(SaveError::at(&path))?;
        publish(&path, revision, &content)?;
        let retained = current.as_ref().map(|current| current.revision);
        for stale in existing.into_iter().filter(|&old| Some(old) != retained) {
            let _ = fs::remove_file(revision_path(&path, stale));
        }
        Ok(Commit {
            revision,
            damaged: current.and_then(|current| current.damaged),
        })
    }

    pub fn remove(&self, container: &ContainerName) -> Result<bool, SaveError> {
        let _operation = self.begin();
        let path = self.directory.join(container.directory());
        if open_existing(&path)?.is_none() {
            return Ok(false);
        }
        let mut attempt = 0_u32;
        let removed = loop {
            let candidate = self.directory.join(format!("{REMOVED_PREFIX}{attempt}"));
            if fs::symlink_metadata(&candidate)
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
            {
                break candidate;
            }
            attempt = attempt
                .checked_add(1)
                .ok_or(SaveError::Limit("removed containers"))?;
        };
        fs::rename(&path, &removed).map_err(SaveError::at(&path))?;
        let _ = fs::remove_dir_all(&removed);
        Ok(true)
    }

    fn begin(&self) -> MutexGuard<'_, ()> {
        self.operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn newest_intact(path: &Path, revisions: &[u64]) -> Result<Option<Snapshot>, SaveError> {
    let mut damaged = None;
    for &revision in revisions.iter().rev() {
        let path = revision_path(path, revision);
        let content = read(&path)?;
        match format::decode(&content).map_err(SaveError::at(&path))? {
            Decoded::Intact(blobs) => {
                return Ok(Some(Snapshot {
                    revision,
                    blobs,
                    damaged,
                }));
            }
            Decoded::Unsupported(version) => {
                return Err(SaveError::Unsupported { revision, version });
            }
            Decoded::Damaged => damaged = damaged.or(Some(revision)),
        }
    }
    damaged.map_or(Ok(None), |revision| Err(SaveError::Damaged { revision }))
}

fn publish(directory: &Path, revision: u64, content: &[u8]) -> Result<(), SaveError> {
    let pending = directory.join(PENDING_FILE);
    let published = remove_if_present(&pending)
        .and_then(|()| write_flushed(&pending, content))
        .and_then(|()| fs::rename(&pending, revision_path(directory, revision)));
    published.map_err(|cause| {
        let _ = fs::remove_file(&pending);
        SaveError::at(&pending)(cause)
    })
}

fn write_flushed(path: &Path, content: &[u8]) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    file.write_all(content)?;
    file.sync_all()
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn read(path: &Path) -> Result<Vec<u8>, SaveError> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(SaveError::at(path))?;
    let metadata = file.metadata().map_err(SaveError::at(path))?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(SaveError::at(path)(unexpected("reparse point")));
    }
    if metadata.len() > MAX_FILE_BYTES {
        return Err(SaveError::Limit("revision file bytes"));
    }
    let mut content = Vec::new();
    content
        .try_reserve_exact(metadata.len() as usize)
        .map_err(|error| SaveError::at(path)(error.into()))?;
    file.take(MAX_FILE_BYTES)
        .read_to_end(&mut content)
        .map_err(SaveError::at(path))?;
    Ok(content)
}

fn revisions(directory: &Path) -> Result<Vec<u64>, SaveError> {
    let mut revisions: Vec<u64> = entries(directory)?
        .iter()
        .filter_map(|name| parse_revision(name))
        .collect();
    revisions.sort_unstable();
    Ok(revisions)
}

fn parse_revision(name: &str) -> Option<u64> {
    let revision = u64::from_str_radix(name.get(..16)?, 16).ok()?;
    revision_name(revision)
        .eq_ignore_ascii_case(name)
        .then_some(revision)
}

fn revision_name(revision: u64) -> String {
    format!("{revision:016x}{REVISION_SUFFIX}")
}

fn revision_path(directory: &Path, revision: u64) -> PathBuf {
    directory.join(revision_name(revision))
}

fn entries(directory: &Path) -> Result<Vec<String>, SaveError> {
    fs::read_dir(directory)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<io::Result<Vec<_>>>()
        })
        .map(|names| {
            names
                .into_iter()
                .filter_map(|name| name.into_string().ok())
                .collect()
        })
        .map_err(SaveError::at(directory))
}

fn create_directory(path: &Path) -> Result<File, SaveError> {
    match fs::create_dir(path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
            Err(SaveError::at(path)(error))
        }
        _ => hold_directory(path),
    }
}

fn open_existing(path: &Path) -> Result<Option<File>, SaveError> {
    match hold_directory(path) {
        Err(SaveError::Io { cause, .. }) if cause.kind() == io::ErrorKind::NotFound => Ok(None),
        outcome => outcome.map(Some),
    }
}

fn hold_directory(path: &Path) -> Result<File, SaveError> {
    let directory = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(SaveError::at(path))?;
    let metadata = directory.metadata().map_err(SaveError::at(path))?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(SaveError::at(path)(unexpected("reparse point")));
    }
    if !metadata.is_dir() {
        return Err(SaveError::at(path)(io::ErrorKind::NotADirectory.into()));
    }
    Ok(directory)
}

fn unexpected(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("unexpected {what}"))
}
