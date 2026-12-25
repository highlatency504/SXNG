use crate::storage::{LauncherError, Result, installation_directory, is_shared, open_exclusive};
use serde::Deserialize;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum StorageArea {
    Cache,
    Logs,
}

impl StorageArea {
    fn directory(self) -> &'static str {
        match self {
            Self::Cache => "cache",
            Self::Logs => "logs",
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Entry {
    path: PathBuf,
    file: Option<(u64, SystemTime)>,
}

pub(crate) fn is_directory(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Ok(_) => Err(LauncherError("A data folder is a link or a file.".into())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn hold(root: &Path, id: Uuid) -> Result<Option<File>> {
    let directory = installation_directory(root, id);
    if !is_directory(&root.join("installations"))? || !is_directory(&directory)? {
        return Ok(None);
    }
    match open_exclusive(&directory.join("session.lock")) {
        Ok(file) => Ok(Some(file)),
        Err(error) if is_shared(&error) => Err(LauncherError(
            "The installation has a running session.".into(),
        )),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn measure(directory: &Path) -> Result<u64> {
    let mut pending = vec![directory.to_path_buf()];
    let mut bytes = 0;
    while let Some(directory) = pending.pop() {
        if !fs::symlink_metadata(&directory).is_ok_and(|metadata| metadata.is_dir()) {
            continue;
        }
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let metadata = entry.metadata()?;
            if metadata.is_dir() {
                pending.push(entry.path());
            } else if metadata.is_file() {
                bytes += metadata.len();
            }
        }
    }
    Ok(bytes)
}

pub(crate) fn entries(directory: &Path) -> Result<Vec<Entry>> {
    if !is_directory(directory)? {
        return Ok(Vec::new());
    }
    let mut entries = Vec::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(parent) = pending.pop() {
        for entry in fs::read_dir(directory.join(&parent))? {
            let entry = entry?;
            let metadata = entry.metadata()?;
            let path = parent.join(entry.file_name());
            if metadata.is_dir() {
                pending.push(path.clone());
            } else if !metadata.is_file() {
                return Err(LauncherError("The saves contain a link.".into()));
            }
            entries.push(Entry {
                path,
                file: metadata
                    .is_file()
                    .then(|| Ok::<_, io::Error>((metadata.len(), metadata.modified()?)))
                    .transpose()?,
            });
        }
    }
    entries.sort_by(|first, second| first.path.cmp(&second.path));
    Ok(entries)
}

pub(crate) fn copy(entries: &[Entry], from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in entries {
        let target = to.join(&entry.path);
        if entry.file.is_some() {
            fs::copy(from.join(&entry.path), target)?;
        } else {
            fs::create_dir_all(target)?;
        }
    }
    Ok(())
}

pub(crate) fn totals(entries: &[Entry]) -> (u64, u64) {
    entries
        .iter()
        .filter_map(|entry| entry.file)
        .fold((0, 0), |(files, bytes), (size, _)| {
            (files + 1, bytes + size)
        })
}

pub(crate) fn discard(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

pub fn clear_storage(root: &Path, id: Uuid, area: StorageArea) -> Result<()> {
    let Some(_session) = hold(root, id)? else {
        return Ok(());
    };
    let directory = installation_directory(root, id).join(area.directory());
    if !is_directory(&directory)? {
        return Ok(());
    }
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(path)?;
        } else {
            fs::remove_file(&path).or_else(|_| fs::remove_dir(&path))?;
        }
    }
    Ok(())
}
