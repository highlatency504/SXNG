use std::collections::BTreeMap;

use super::services::Status;

pub(super) struct Resources<T> {
    next: u32,
    limit: usize,
    entries: BTreeMap<u32, T>,
}

impl<T> Resources<T> {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            next: 1,
            limit,
            entries: BTreeMap::new(),
        }
    }

    pub(super) fn open(&mut self, make: impl FnOnce() -> Result<T, Status>) -> Result<u32, Status> {
        if self.entries.len() >= self.limit || self.next == u32::MAX {
            return Err(Status::Limit);
        }
        let value = make()?;
        let id = self.next;
        self.next += 1;
        self.entries.insert(id, value);
        Ok(id)
    }

    pub(super) fn get_mut(&mut self, id: u32) -> Result<&mut T, Status> {
        self.entries.get_mut(&id).ok_or(Status::InvalidHandle)
    }

    pub(super) fn close(&mut self, id: u32) -> Result<T, Status> {
        self.entries.remove(&id).ok_or(Status::InvalidHandle)
    }

    pub(super) fn take_all(&mut self) -> BTreeMap<u32, T> {
        std::mem::take(&mut self.entries)
    }
}
