use std::collections::BTreeMap;

use crate::{SaveError, name};

pub const MAX_BLOBS: usize = 1_024;
pub const MAX_CONTAINER_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct Update {
    changes: BTreeMap<String, Option<Vec<u8>>>,
}

impl Update {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(&mut self, blob: &str, bytes: Vec<u8>) -> Result<(), SaveError> {
        name::validate(blob)?;
        if bytes.len() > MAX_CONTAINER_BYTES {
            return Err(SaveError::Limit("container bytes"));
        }
        self.changes.insert(blob.to_owned(), Some(bytes));
        Ok(())
    }

    pub fn delete(&mut self, blob: &str) -> Result<(), SaveError> {
        name::validate(blob)?;
        self.changes.insert(blob.to_owned(), None);
        Ok(())
    }

    pub(crate) fn apply<'a>(
        &'a self,
        committed: &'a BTreeMap<String, Vec<u8>>,
    ) -> Result<BTreeMap<&'a str, &'a [u8]>, SaveError> {
        let mut blobs: BTreeMap<&str, &[u8]> = committed
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect();
        for (name, change) in &self.changes {
            match change {
                Some(bytes) => blobs.insert(name, bytes),
                None => blobs.remove(name.as_str()),
            };
        }
        if blobs.len() > MAX_BLOBS {
            return Err(SaveError::Limit("blob count"));
        }
        if blobs.values().map(|bytes| bytes.len()).sum::<usize>() > MAX_CONTAINER_BYTES {
            return Err(SaveError::Limit("container bytes"));
        }
        Ok(blobs)
    }
}
