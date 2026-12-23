mod entry;
mod flight;
mod key;

use std::{
    ffi::OsString,
    fs, io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Component, Path, PathBuf, Prefix},
    sync::Arc,
};

use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

use entry::{Access, Race};
use flight::{Flights, Turn};

pub use key::{CacheKey, KeyBuilder, KeyError};

const LAYOUT: &str = "v1";
const STAGING: &str = "staging";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    ReadWrite,
    ReadOnly,
    Off,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Hit,
    Converted,
    Shared,
}

#[derive(Clone, Debug)]
pub enum Store {
    Stored,
    Present,
    Skipped,
    Failed(Arc<io::Error>),
}

#[derive(Clone, Debug)]
pub struct Fetched {
    pub bytes: Arc<[u8]>,
    pub source: Source,
    pub store: Store,
}

pub struct Cache {
    mode: Mode,
    entries: PathBuf,
    staging: PathBuf,
    staging_failure: Option<Arc<io::Error>>,
    flights: Flights,
}

impl Cache {
    pub fn open(root: &Path, mode: Mode) -> io::Result<Self> {
        let entries = verbatim(root)?.join(LAYOUT);
        let staging = entries.join(STAGING);
        let staging_failure = match mode {
            Mode::ReadWrite => prepare_staging(&entries, &staging).err().map(Arc::new),
            Mode::ReadOnly | Mode::Off => None,
        };
        Ok(Self {
            mode,
            entries,
            staging,
            staging_failure,
            flights: Flights::default(),
        })
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn staging_failure(&self) -> Option<&io::Error> {
        self.staging_failure.as_deref()
    }

    pub fn get_or_convert<E>(
        &self,
        key: &CacheKey,
        convert: impl FnOnce() -> Result<Vec<u8>, E>,
    ) -> Result<Fetched, E> {
        if self.mode == Mode::Off {
            return Ok(Fetched {
                bytes: convert()?.into(),
                source: Source::Converted,
                store: Store::Skipped,
            });
        }
        match self.flights.join(*key.digest()) {
            Turn::Landed(fetched) => Ok(Fetched {
                source: Source::Shared,
                ..fetched
            }),
            Turn::Leader(leader) => {
                let fetched = self.read_or_convert(key, convert)?;
                leader.land(fetched.clone());
                Ok(fetched)
            }
        }
    }

    pub fn discard(&self, key: &CacheKey, refused: &[u8]) -> io::Result<bool> {
        if self.mode != Mode::ReadWrite {
            return Ok(false);
        }
        let _leader = self.flights.lead(*key.digest());
        let file = match entry::open(&self.entry_path(key), Access::ReadAndRemove) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        match entry::validated_payload(&file, key.digest())? {
            Some(payload) if *payload == *refused => entry::remove(&file).map(|()| true),
            _ => Ok(false),
        }
    }

    fn read_or_convert<E>(
        &self,
        key: &CacheKey,
        convert: impl FnOnce() -> Result<Vec<u8>, E>,
    ) -> Result<Fetched, E> {
        let path = self.entry_path(key);
        if let Some(bytes) = self.read(&path, key) {
            return Ok(Fetched {
                bytes,
                source: Source::Hit,
                store: Store::Present,
            });
        }
        let bytes: Arc<[u8]> = convert()?.into();
        let store = self.store(&path, key, &bytes);
        Ok(Fetched {
            bytes,
            source: Source::Converted,
            store,
        })
    }

    fn read(&self, path: &Path, key: &CacheKey) -> Option<Arc<[u8]>> {
        let access = if self.mode == Mode::ReadWrite && self.staging_failure.is_none() {
            Access::ReadAndRemove
        } else {
            Access::Read
        };
        let file = entry::open(path, access)
            .or_else(|error| match error.kind() {
                io::ErrorKind::PermissionDenied => entry::open(path, Access::Read),
                _ => Err(error),
            })
            .ok()?;
        let payload = entry::validated_payload(&file, key.digest()).ok()?;
        if payload.is_none() && matches!(access, Access::ReadAndRemove) {
            let _ = entry::remove(&file);
        }
        payload
    }

    fn store(&self, path: &Path, key: &CacheKey, bytes: &[u8]) -> Store {
        if self.mode != Mode::ReadWrite {
            return Store::Skipped;
        }
        if let Some(error) = &self.staging_failure {
            return Store::Failed(Arc::clone(error));
        }
        let winner = match entry::publish(&self.staging, path, key.digest(), bytes) {
            Ok(Race::Won) => return Store::Stored,
            Ok(Race::Lost) => entry::open(path, Access::Read)
                .and_then(|file| entry::validated_payload(&file, key.digest())),
            Err(error) => Err(error),
        };
        match winner {
            Ok(Some(_)) => Store::Present,
            Ok(None) => Store::Failed(Arc::new(io::Error::new(
                io::ErrorKind::InvalidData,
                "existing cache entry is damaged",
            ))),
            Err(error) => Store::Failed(Arc::new(error)),
        }
    }

    fn entry_path(&self, key: &CacheKey) -> PathBuf {
        let digest = key.digest().to_string();
        self.entries
            .join(key.domain())
            .join(&digest[..2])
            .join(format!("{digest}.bin"))
    }
}

fn prepare_staging(entries: &Path, staging: &Path) -> io::Result<()> {
    fs::create_dir_all(staging)?;
    for directory in [entries, staging] {
        if fs::symlink_metadata(directory)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cache directory must not be a reparse point",
            ));
        }
    }
    entry::remove_abandoned_temporaries(staging)
}

fn verbatim(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let prefix = match path.components().next() {
        Some(Component::Prefix(prefix)) => prefix.kind(),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cache root has no volume",
            ));
        }
    };
    let (marker, replaced) = match prefix {
        Prefix::Disk(_) => (r"\\?\", 0),
        Prefix::UNC(..) => (r"\\?\UNC\", 2),
        _ => return Ok(path),
    };
    let units: Vec<u16> = marker
        .encode_utf16()
        .chain(path.as_os_str().encode_wide().skip(replaced))
        .collect();
    Ok(OsString::from_wide(&units).into())
}
