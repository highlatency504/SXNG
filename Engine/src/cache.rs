mod directory;
mod entry;
mod flight;
mod key;

use std::{
    ffi::OsString,
    io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf, Prefix},
    sync::Arc,
};

use directory::Directory;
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
    root: PathBuf,
    staging_failure: Option<Arc<io::Error>>,
    flights: Flights,
}

impl Cache {
    pub fn open(root: &Path, mode: Mode) -> io::Result<Self> {
        let root = verbatim(root)?;
        let staging_failure = match mode {
            Mode::ReadWrite => prepare_staging(&root).err().map(Arc::new),
            Mode::ReadOnly | Mode::Off => None,
        };
        Ok(Self {
            mode,
            root,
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
        let location = match self.entry_location(key) {
            Ok(location) => location,
            Err(error) if not_present(&error) => return Ok(false),
            Err(error) => return Err(error),
        };
        let file = match entry::open(&location.path, Access::ReadAndRemove) {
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
        if let Some(bytes) = self.read(key) {
            return Ok(Fetched {
                bytes,
                source: Source::Hit,
                store: Store::Present,
            });
        }
        let bytes: Arc<[u8]> = convert()?.into();
        let store = self.store(key, &bytes);
        Ok(Fetched {
            bytes,
            source: Source::Converted,
            store,
        })
    }

    fn read(&self, key: &CacheKey) -> Option<Arc<[u8]>> {
        let location = self.entry_location(key).ok()?;
        let access = if self.mode == Mode::ReadWrite && self.staging_failure.is_none() {
            Access::ReadAndRemove
        } else {
            Access::Read
        };
        let file = entry::open(&location.path, access)
            .or_else(|error| match error.kind() {
                io::ErrorKind::PermissionDenied => entry::open(&location.path, Access::Read),
                _ => Err(error),
            })
            .ok()?;
        let payload = entry::validated_payload(&file, key.digest()).ok()?;
        if payload.is_none() && matches!(access, Access::ReadAndRemove) {
            let _ = entry::remove(&file);
        }
        payload
    }

    fn store(&self, key: &CacheKey, bytes: &[u8]) -> Store {
        if self.mode != Mode::ReadWrite {
            return Store::Skipped;
        }
        if let Some(error) = &self.staging_failure {
            return Store::Failed(Arc::clone(error));
        }
        match self.publish(key, bytes) {
            Ok(store) => store,
            Err(error) => Store::Failed(Arc::new(error)),
        }
    }

    fn publish(&self, key: &CacheKey, bytes: &[u8]) -> io::Result<Store> {
        let directories = CacheDirectories::open(&self.root, false)?;
        let staging = directories.entries.child(STAGING, false)?;
        let location = directories.entry(key, true)?;
        let winner = match entry::publish(staging.path(), &location.path, key.digest(), bytes)? {
            Race::Won => return Ok(Store::Stored),
            Race::Lost => entry::open(&location.path, Access::Read)
                .and_then(|file| entry::validated_payload(&file, key.digest()))?,
        };
        match winner {
            Some(_) => Ok(Store::Present),
            None => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "existing cache entry is damaged",
            )),
        }
    }

    fn entry_location(&self, key: &CacheKey) -> io::Result<EntryLocation> {
        CacheDirectories::open(&self.root, false)?.entry(key, false)
    }
}

struct CacheDirectories {
    root: Directory,
    entries: Directory,
}

impl CacheDirectories {
    fn open(root: &Path, create: bool) -> io::Result<Self> {
        let root = Directory::root(root, create)?;
        let entries = root.child(LAYOUT, create)?;
        Ok(Self { root, entries })
    }

    fn entry(self, key: &CacheKey, create: bool) -> io::Result<EntryLocation> {
        let digest = key.digest().to_string();
        let domain = self.entries.child(key.domain(), create)?;
        let shard = domain.child(&digest[..2], create)?;
        let path = shard.path().join(format!("{digest}.bin"));
        Ok(EntryLocation {
            path,
            _held: [self.root, self.entries, domain, shard],
        })
    }
}

struct EntryLocation {
    path: PathBuf,
    _held: [Directory; 4],
}

fn not_present(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

fn prepare_staging(root: &Path) -> io::Result<()> {
    let directories = CacheDirectories::open(root, true)?;
    let staging = directories.entries.child(STAGING, true)?;
    entry::remove_abandoned_temporaries(staging.path())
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
