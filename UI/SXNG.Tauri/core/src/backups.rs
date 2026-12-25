use crate::space::{copy, discard, entries, hold, is_directory, totals};
use crate::storage::{LauncherError, Result, installation_directory, read, write};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const DOCUMENT: &str = "backup.json";
const SAVES: &str = "saves";
const PARTIAL: &str = "partial";
const AUTOMATIC_LIMIT: usize = 5;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub automatic: bool,
    pub files: u64,
    pub bytes: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Document {
    schema_version: u32,
    installation_id: Uuid,
    #[serde(flatten)]
    backup: Backup,
}

pub struct Backups {
    root: PathBuf,
    installation: Uuid,
}

pub(crate) fn directory(root: &Path) -> PathBuf {
    root.join("backups")
}

impl Backups {
    pub fn new(root: impl Into<PathBuf>, installation: Uuid) -> Self {
        Self {
            root: root.into(),
            installation,
        }
    }

    pub fn list(&self) -> Result<Vec<Backup>> {
        let directory = self.directory();
        if !is_directory(&directory)? {
            return Ok(Vec::new());
        }
        let mut backups = Vec::new();
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let Ok(Some(document)) = read::<Document>(&entry.path().join(DOCUMENT)) else {
                continue;
            };
            if document.schema_version == 1
                && document.installation_id == self.installation
                && entry.file_name() == *document.backup.id.to_string()
            {
                backups.push(document.backup);
            }
        }
        backups.sort_by_key(|backup| std::cmp::Reverse(backup.created_at));
        Ok(backups)
    }

    pub fn create(&self) -> Result<Backup> {
        let _session = hold(&self.root, self.installation)?;
        self.publish(false)?
            .ok_or_else(|| LauncherError("There are no saves to copy.".into()))
    }

    pub fn protect(&self) -> Result<()> {
        let _session = hold(&self.root, self.installation)?;
        self.publish_changes()?;
        self.prune(None)
    }

    pub fn restore(&self, id: Uuid) -> Result<()> {
        let source = self.saved(id)?;
        let installation = installation_directory(&self.root, self.installation);
        fs::create_dir_all(&installation)?;
        let _session = hold(&self.root, self.installation)?;
        let content = entries(&source)?;
        let saves = installation.join(SAVES);
        let staged = installation.join("saves.restoring");
        let replaced = installation.join("saves.replaced");
        if is_directory(&replaced)? && !is_directory(&saves)? {
            fs::rename(&replaced, &saves)?;
        }
        self.publish_changes()?;
        discard(&staged)?;
        discard(&replaced)?;
        copy(&content, &source, &staged)?;
        let current = is_directory(&saves)?;
        if current {
            fs::rename(&saves, &replaced)?;
        }
        if let Err(error) = fs::rename(&staged, &saves) {
            if current {
                fs::rename(&replaced, &saves)?;
            }
            return Err(error.into());
        }
        discard(&replaced)?;
        self.prune(Some(id))
    }

    pub fn remove(&self, id: Uuid) -> Result<()> {
        self.saved(id)?;
        discard(&self.directory().join(id.to_string()))
    }

    pub fn directory(&self) -> PathBuf {
        directory(&self.root).join(self.installation.to_string())
    }

    fn saved(&self, id: Uuid) -> Result<PathBuf> {
        if !self.list()?.iter().any(|backup| backup.id == id) {
            return Err(LauncherError("The copy no longer exists.".into()));
        }
        Ok(self.directory().join(id.to_string()).join(SAVES))
    }

    fn publish_changes(&self) -> Result<()> {
        let current = entries(&installation_directory(&self.root, self.installation).join(SAVES))?;
        for backup in self.list()? {
            let saves = self.directory().join(backup.id.to_string()).join(SAVES);
            if entries(&saves).is_ok_and(|content| content == current) {
                return Ok(());
            }
        }
        self.publish(true).map(|_| ())
    }

    fn publish(&self, automatic: bool) -> Result<Option<Backup>> {
        let saves = installation_directory(&self.root, self.installation).join(SAVES);
        let content = entries(&saves)?;
        let (files, bytes) = totals(&content);
        if files == 0 {
            return Ok(None);
        }
        let backup = Backup {
            id: Uuid::new_v4(),
            created_at: Utc::now(),
            automatic,
            files,
            bytes,
        };
        let directory = self.directory();
        fs::create_dir_all(&directory)?;
        let partial = directory.join(PARTIAL);
        discard(&partial)?;
        copy(&content, &saves, &partial.join(SAVES))?;
        write(
            &partial,
            DOCUMENT,
            &Document {
                schema_version: 1,
                installation_id: self.installation,
                backup: backup.clone(),
            },
        )?;
        fs::rename(partial, directory.join(backup.id.to_string()))?;
        Ok(Some(backup))
    }

    fn prune(&self, keep: Option<Uuid>) -> Result<()> {
        for backup in self
            .list()?
            .into_iter()
            .filter(|backup| backup.automatic && Some(backup.id) != keep)
            .skip(AUTOMATIC_LIMIT)
        {
            discard(&self.directory().join(backup.id.to_string()))?;
        }
        Ok(())
    }
}
