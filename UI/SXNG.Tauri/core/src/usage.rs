use crate::backups::{Backup, Backups, directory};
use crate::space::{is_directory, measure};
use crate::storage::{Result, installation_directory};
use crate::system::volume;
use crate::{Library, RemovedTitle};
use serde::Serialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallationUsage {
    pub id: Uuid,
    pub title: Option<String>,
    pub saves: u64,
    pub cache: u64,
    pub logs: u64,
    pub backups: Vec<Backup>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsage {
    pub installations: Vec<InstallationUsage>,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

fn identities(directory: &Path) -> Result<Vec<Uuid>> {
    if !is_directory(directory)? {
        return Ok(Vec::new());
    }
    Ok(fs::read_dir(directory)?
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect())
}

pub fn storage_usage(root: &Path) -> Result<StorageUsage> {
    let library = Library::new(root);
    let games = library.list()?;
    let removed = library.removed_titles()?;
    let title = |id: Uuid| {
        games
            .iter()
            .find(|game| game.id == id)
            .map(|game| game.title.clone())
            .or_else(|| {
                removed
                    .iter()
                    .find(|entry: &&RemovedTitle| entry.id == id)
                    .map(|entry| entry.title.clone())
            })
    };
    let mut ids: BTreeSet<_> = identities(&root.join("installations"))?
        .into_iter()
        .collect();
    ids.extend(identities(&directory(root))?);
    let installations = ids
        .into_iter()
        .map(|id| {
            let space = installation_directory(root, id);
            Ok(InstallationUsage {
                id,
                title: title(id),
                saves: measure(&space.join("saves"))?,
                cache: measure(&space.join("cache"))?,
                logs: measure(&space.join("logs"))?,
                backups: Backups::new(root, id).list()?,
            })
        })
        .collect::<Result<_>>()?;
    let volume = volume(root);
    Ok(StorageUsage {
        installations,
        free_bytes: volume.map(|(free, _)| free),
        total_bytes: volume.map(|(_, total)| total),
    })
}
