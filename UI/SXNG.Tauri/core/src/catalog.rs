use crate::discovery::{discover, upgrade_artwork};
use crate::storage::{LauncherError, Result, lock, read, write};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const DOCUMENT: &str = "game-library.json";
const LOCK: &str = "game-library.lock";
const REMOVED: &str = "launcher-removed.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Artwork {
    pub tile_path: Option<PathBuf>,
    pub landscape_path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GameInstallation {
    pub id: Uuid,
    pub title: String,
    pub executable_path: PathBuf,
    pub title_id: Option<String>,
    pub version: Option<String>,
    pub artwork_path: Option<PathBuf>,
    pub imported_at: String,
    #[serde(default)]
    pub is_favorite: bool,
    #[serde(default)]
    pub is_trusted: bool,
    pub artwork: Option<Artwork>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ImportResult {
    pub games: Vec<GameInstallation>,
    pub imported: Vec<GameInstallation>,
    pub added: usize,
    pub skipped_folders: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Catalog {
    version: u32,
    games: Vec<GameInstallation>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemovedInstallation {
    id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    executable_path: PathBuf,
    imported_at: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemovedTitle {
    pub id: Uuid,
    pub title: String,
    pub executable_path: PathBuf,
    pub available: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Removed {
    schema_version: u32,
    installations: Vec<RemovedInstallation>,
}

pub struct Library {
    root: PathBuf,
}

impl Library {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn list(&self) -> Result<Vec<GameInstallation>> {
        let Some(catalog) = read::<Catalog>(&self.root.join(DOCUMENT))? else {
            return Ok(Vec::new());
        };
        if catalog.version != 1 {
            return Err(LauncherError("Unsupported game library format.".into()));
        }
        for (index, game) in catalog.games.iter().enumerate() {
            if game.id.is_nil()
                || game.title.trim().is_empty()
                || !game.executable_path.is_absolute()
                || chrono::DateTime::parse_from_rfc3339(&game.imported_at).is_err()
                || catalog.games[..index].iter().any(|other| {
                    other.id == game.id
                        || paths_equal(&other.executable_path, &game.executable_path)
                })
            {
                return Err(LauncherError("Invalid game library entry.".into()));
            }
        }
        Ok(catalog.games.into_iter().map(upgrade_artwork).collect())
    }

    pub fn get(&self, id: Uuid) -> Result<GameInstallation> {
        self.list()?
            .into_iter()
            .find(|game| game.id == id)
            .ok_or_else(|| LauncherError("The installation is no longer in the library.".into()))
    }

    pub fn import(&self, path: &Path) -> Result<ImportResult> {
        self.merge(path, true)
    }

    pub fn scan(&self, path: &Path) -> Result<ImportResult> {
        self.merge(path, false)
    }

    fn merge(&self, path: &Path, restore: bool) -> Result<ImportResult> {
        let (detected, skipped_folders) = discover(path)?;
        if detected.is_empty() {
            return Ok(ImportResult {
                games: self.list()?,
                imported: Vec::new(),
                added: 0,
                skipped_folders,
            });
        }
        let _gate = lock(&self.root, LOCK)?;
        let mut games = self.list()?;
        let mut removed = self.removed()?;
        let retained = removed.len();
        let mut imported = Vec::new();
        let mut added = 0;
        for mut candidate in detected {
            if imported.iter().any(|game: &GameInstallation| {
                paths_equal(&game.executable_path, &candidate.executable_path)
            }) {
                continue;
            }
            if let Some(current) = games
                .iter_mut()
                .find(|game| paths_equal(&game.executable_path, &candidate.executable_path))
            {
                candidate.id = current.id;
                candidate.imported_at = current.imported_at.clone();
                candidate.is_favorite = current.is_favorite;
                candidate.is_trusted = current.is_trusted;
                *current = candidate.clone();
            } else {
                if let Some(index) = removed.iter().position(|entry| {
                    paths_equal(&entry.executable_path, &candidate.executable_path)
                        && games.iter().all(|game| game.id != entry.id)
                }) {
                    if !restore {
                        continue;
                    }
                    let entry = removed.swap_remove(index);
                    candidate.id = entry.id;
                    candidate.imported_at = entry.imported_at;
                }
                games.push(candidate.clone());
                added += 1;
            }
            imported.push(candidate);
        }
        self.save(&games)?;
        if removed.len() != retained {
            self.save_removed(removed)?;
        }
        Ok(ImportResult {
            games,
            imported,
            added,
            skipped_folders,
        })
    }

    pub fn set_favorite(&self, id: Uuid, favorite: bool) -> Result<Vec<GameInstallation>> {
        self.update(id, |game| game.is_favorite = favorite)
    }

    pub fn set_trusted(&self, id: Uuid, trusted: bool) -> Result<Vec<GameInstallation>> {
        self.update(id, |game| game.is_trusted = trusted)
    }

    fn update(
        &self,
        id: Uuid,
        change: impl FnOnce(&mut GameInstallation),
    ) -> Result<Vec<GameInstallation>> {
        let _gate = lock(&self.root, LOCK)?;
        let mut games = self.list()?;
        let game = games
            .iter_mut()
            .find(|game| game.id == id)
            .ok_or_else(|| LauncherError("The installation is no longer in the library.".into()))?;
        change(game);
        self.save(&games)?;
        Ok(games)
    }

    pub fn remove(&self, id: Uuid) -> Result<Vec<GameInstallation>> {
        let _gate = lock(&self.root, LOCK)?;
        let mut games = self.list()?;
        let index = games
            .iter()
            .position(|game| game.id == id)
            .ok_or_else(|| LauncherError("The installation is no longer in the library.".into()))?;
        let game = games.remove(index);
        let mut removed = self.removed()?;
        removed.retain(|entry| {
            entry.id != id && !paths_equal(&entry.executable_path, &game.executable_path)
        });
        removed.push(RemovedInstallation {
            id,
            title: Some(game.title),
            executable_path: game.executable_path,
            imported_at: game.imported_at,
        });
        self.save_removed(removed)?;
        self.save(&games)?;
        Ok(games)
    }

    pub fn artwork(&self, id: Uuid, landscape: bool) -> Result<Option<String>> {
        let game = self.get(id)?;
        let Some(artwork) = crate::discovery::verified_artwork(&game.executable_path) else {
            return Ok(None);
        };
        let path = if landscape {
            artwork.landscape_path.or(artwork.tile_path)
        } else {
            artwork.tile_path.or(artwork.landscape_path)
        };
        let Some(path) = path else {
            return Ok(None);
        };
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut bytes = Vec::new();
        file.take(8 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Ok(None);
        }
        let mime = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            "image/jpeg"
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            "image/webp"
        } else {
            return Ok(None);
        };
        Ok(Some(format!(
            "data:{mime};base64,{}",
            STANDARD.encode(bytes)
        )))
    }

    pub fn removed_titles(&self) -> Result<Vec<RemovedTitle>> {
        let games = self.list()?;
        Ok(self
            .removed()?
            .into_iter()
            .filter(|entry| {
                games.iter().all(|game| {
                    game.id != entry.id
                        && !paths_equal(&game.executable_path, &entry.executable_path)
                })
            })
            .map(|entry| RemovedTitle {
                id: entry.id,
                title: entry.title.unwrap_or_else(|| {
                    entry
                        .executable_path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                }),
                available: entry.executable_path.is_file(),
                executable_path: entry.executable_path,
            })
            .collect())
    }

    fn removed(&self) -> Result<Vec<RemovedInstallation>> {
        match read::<Removed>(&self.root.join(REMOVED))? {
            Some(document) if document.schema_version == 1 => Ok(document.installations),
            Some(_) => Err(LauncherError(
                "Unsupported removed installation schema.".into(),
            )),
            None => Ok(Vec::new()),
        }
    }

    fn save_removed(&self, installations: Vec<RemovedInstallation>) -> Result<()> {
        write(
            &self.root,
            REMOVED,
            &Removed {
                schema_version: 1,
                installations,
            },
        )
    }

    fn save(&self, games: &[GameInstallation]) -> Result<()> {
        write(
            &self.root,
            DOCUMENT,
            &Catalog {
                version: 1,
                games: games.to_vec(),
            },
        )
    }
}

#[cfg(windows)]
pub(crate) fn paths_equal(first: &Path, second: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
    let first: Vec<_> = first.as_os_str().encode_wide().collect();
    let second: Vec<_> = second.as_os_str().encode_wide().collect();
    let Ok(first_len) = i32::try_from(first.len()) else {
        return false;
    };
    let Ok(second_len) = i32::try_from(second.len()) else {
        return false;
    };
    unsafe {
        CompareStringOrdinal(first.as_ptr(), first_len, second.as_ptr(), second_len, 1)
            == CSTR_EQUAL
    }
}

#[cfg(not(windows))]
pub(crate) fn paths_equal(first: &Path, second: &Path) -> bool {
    first == second
}
