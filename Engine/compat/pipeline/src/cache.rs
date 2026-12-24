use std::{
    fs,
    io::{ErrorKind, Write},
    path::PathBuf,
    process,
    sync::atomic::{AtomicU64, Ordering},
};

use super::identity::{DIGEST, Digest, sha256};

const MAGIC: &[u8; 8] = b"SXNGPSOC";
const FORMAT: u32 = 1;
const HEADER: usize = 8 + 4 + 4 + DIGEST + 8 + DIGEST;
pub const MAX_BLOB: u64 = 1 << 30;

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Disabled = 0,
    Hit = 1,
    Stored = 2,
    Rejected = 3,
    Damaged = 4,
    WriteFailed = 5,
}

pub enum Lookup {
    Found(Vec<u8>),
    Missing,
    Damaged,
}

pub struct Cache {
    directory: PathBuf,
    writes: AtomicU64,
}

fn hex(identity: &Digest) -> String {
    identity.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Cache {
    pub fn open(directory: PathBuf) -> std::io::Result<Self> {
        fs::create_dir_all(&directory)?;
        Ok(Self {
            directory,
            writes: AtomicU64::new(0),
        })
    }

    fn path(&self, identity: &Digest) -> PathBuf {
        self.directory.join(format!("{}.pso", hex(identity)))
    }

    pub fn load(&self, identity: &Digest) -> Lookup {
        let bytes = match fs::read(self.path(identity)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Lookup::Missing,
            Err(_) => return Lookup::Damaged,
        };
        if bytes.len() < HEADER
            || &bytes[..8] != MAGIC
            || bytes[8..12] != FORMAT.to_le_bytes()
            || bytes[12..16] != [0; 4]
            || bytes[16..16 + DIGEST] != identity[..]
        {
            return Lookup::Damaged;
        }
        let length_at = 16 + DIGEST;
        let mut length = [0; 8];
        length.copy_from_slice(&bytes[length_at..length_at + 8]);
        let length = u64::from_le_bytes(length);
        let blob = &bytes[HEADER..];
        if length != blob.len() as u64 || length == 0 || length > MAX_BLOB {
            return Lookup::Damaged;
        }
        match sha256(blob) {
            Ok(digest) if bytes[length_at + 8..HEADER] == digest[..] => {
                Lookup::Found(blob.to_vec())
            }
            _ => Lookup::Damaged,
        }
    }

    pub fn store(&self, identity: &Digest, blob: &[u8]) -> bool {
        if blob.is_empty() || blob.len() as u64 > MAX_BLOB {
            return false;
        }
        let Ok(digest) = sha256(blob) else {
            return false;
        };
        let target = self.path(identity);
        let sequence = self.writes.fetch_add(1, Ordering::Relaxed);
        let temporary = self.directory.join(format!(
            "{}.{}-{sequence}.tmp",
            hex(identity),
            process::id()
        ));
        let written = (|| {
            let mut file = fs::File::create_new(&temporary)?;
            file.write_all(MAGIC)?;
            file.write_all(&FORMAT.to_le_bytes())?;
            file.write_all(&[0; 4])?;
            file.write_all(identity)?;
            file.write_all(&(blob.len() as u64).to_le_bytes())?;
            file.write_all(&digest)?;
            file.write_all(blob)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &target)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written.is_ok()
    }
}
