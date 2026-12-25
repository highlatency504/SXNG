use crate::catalog::{ImportResult, Library, paths_equal};
use crate::storage::{LauncherError, Result, lock, read, write};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DOCUMENT: &str = "launcher-folders.json";
const LOCK: &str = "launcher-folders.lock";
const SCHEMA: u32 = 1;
const FOLDER_LIMIT: usize = 32;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LibraryFolders {
    schema_version: u32,
    pub scan_on_start: bool,
    pub folders: Vec<PathBuf>,
}

impl Default for LibraryFolders {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA,
            scan_on_start: false,
            folders: Vec::new(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderScan {
    pub library: ImportResult,
    pub missing: Vec<PathBuf>,
}

pub struct FolderStore {
    root: PathBuf,
}

impl FolderStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn load(&self) -> Result<LibraryFolders> {
        let folders = read::<LibraryFolders>(&self.root.join(DOCUMENT))?.unwrap_or_default();
        if folders.schema_version != SCHEMA {
            return Err(LauncherError("Unsupported library folder schema.".into()));
        }
        Ok(folders)
    }

    pub fn add(&self, path: &Path) -> Result<LibraryFolders> {
        let path = std::path::absolute(path)?;
        if !path.is_dir() {
            return Err(LauncherError("The folder does not exist.".into()));
        }
        self.change(|state| {
            if state
                .folders
                .iter()
                .any(|folder| paths_equal(folder, &path))
            {
                return Ok(());
            }
            if state.folders.len() == FOLDER_LIMIT {
                return Err(LauncherError(format!(
                    "At most {FOLDER_LIMIT} library folders are supported."
                )));
            }
            state.folders.push(path);
            Ok(())
        })
    }

    pub fn remove(&self, path: &Path) -> Result<LibraryFolders> {
        self.change(|state| {
            state.folders.retain(|folder| !paths_equal(folder, path));
            Ok(())
        })
    }

    pub fn set_scan_on_start(&self, enabled: bool) -> Result<LibraryFolders> {
        self.change(|state| {
            state.scan_on_start = enabled;
            Ok(())
        })
    }

    pub fn scan(&self) -> Result<FolderScan> {
        let library = Library::new(&self.root);
        let mut scan = FolderScan {
            library: ImportResult {
                games: Vec::new(),
                imported: Vec::new(),
                added: 0,
                skipped_folders: 0,
            },
            missing: Vec::new(),
        };
        for folder in self.load()?.folders {
            if !folder.is_dir() {
                scan.missing.push(folder);
                continue;
            }
            let result = library.scan(&folder)?;
            scan.library.added += result.added;
            scan.library.skipped_folders += result.skipped_folders;
            scan.library.imported.extend(result.imported);
        }
        scan.library.games = library.list()?;
        Ok(scan)
    }

    fn change(
        &self,
        action: impl FnOnce(&mut LibraryFolders) -> Result<()>,
    ) -> Result<LibraryFolders> {
        let _gate = lock(&self.root, LOCK)?;
        let mut state = self.load()?;
        action(&mut state)?;
        write(&self.root, DOCUMENT, &state)?;
        Ok(state)
    }
}
