use std::{
    ops::{Deref, DerefMut},
    sync::{Condvar, Mutex},
};

use super::{
    lock,
    metrics::{Held, METRICS, count},
    wait,
};

pub(super) const DEFAULT_BYTES: usize = 32 << 20;
pub(super) const MAX_BLOCK_BYTES: usize = 4 << 20;
const GRANULARITY: usize = 64 << 10;
const SUPPORTED_MIB: [usize; 6] = [0, 16, 20, 24, 28, 32];

pub(super) static STAGING: Staging = Staging {
    state: Mutex::new(State {
        budget: DEFAULT_BYTES,
        leased: 0,
        retained: 0,
        free: Vec::new(),
    }),
    available: Condvar::new(),
};

pub(super) struct Staging {
    state: Mutex<State>,
    available: Condvar,
}

struct State {
    budget: usize,
    leased: usize,
    retained: usize,
    free: Vec<Block>,
}

struct Block {
    bytes: Vec<u8>,
    _accounted: Held,
}

pub(super) struct Lease<'a> {
    pool: &'a Staging,
    block: Option<Block>,
}

pub(super) enum LeaseError {
    Disabled,
    Exhausted,
}

pub(super) fn supported(bytes: usize) -> bool {
    SUPPORTED_MIB.iter().any(|&size| size << 20 == bytes)
}

impl Staging {
    pub(super) fn configure(&self, budget: usize) {
        let mut state = lock(&self.state);
        state.budget = budget;
        state.trim(0);
    }

    pub(super) fn release_idle(&self) {
        let mut state = lock(&self.state);
        state.free.clear();
        state.retained = 0;
    }

    pub(super) fn lease(&self, bytes: usize) -> Result<Lease<'_>, LeaseError> {
        let bytes = bytes
            .clamp(1, MAX_BLOCK_BYTES)
            .next_multiple_of(GRANULARITY);
        let mut state = lock(&self.state);
        if state.budget < bytes {
            return Err(LeaseError::Disabled);
        }
        if state.leased + bytes > state.budget {
            count(&METRICS.staging_stalls);
            while state.leased + bytes > state.budget {
                state = wait(&self.available, state);
            }
        }
        let reusable = state
            .free
            .iter()
            .enumerate()
            .filter(|(_, block)| block.bytes.len() >= bytes)
            .min_by_key(|(_, block)| block.bytes.len())
            .map(|(index, _)| index)
            .filter(|&index| state.leased + state.free[index].bytes.len() <= state.budget);
        let block = if let Some(index) = reusable {
            let block = state.free.swap_remove(index);
            state.retained -= block.bytes.len();
            block
        } else {
            state.trim(bytes);
            let mut storage = Vec::new();
            storage
                .try_reserve_exact(bytes)
                .map_err(|_| LeaseError::Exhausted)?;
            storage.resize(bytes, 0);
            Block {
                bytes: storage,
                _accounted: METRICS.memory.hold(bytes as u32),
            }
        };
        state.leased += block.bytes.len();
        Ok(Lease {
            pool: self,
            block: Some(block),
        })
    }
}

impl State {
    fn trim(&mut self, incoming: usize) {
        while self.leased + self.retained + incoming > self.budget {
            let Some(block) = self.free.pop() else {
                return;
            };
            self.retained -= block.bytes.len();
        }
    }
}

impl Deref for Lease<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        self.block.as_ref().map_or(&[], |block| &block.bytes)
    }
}

impl DerefMut for Lease<'_> {
    fn deref_mut(&mut self) -> &mut [u8] {
        self.block
            .as_mut()
            .map_or(&mut [], |block| &mut block.bytes)
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let Some(block) = self.block.take() else {
            return;
        };
        let mut state = lock(&self.pool.state);
        let bytes = block.bytes.len();
        state.leased -= bytes;
        if state.leased + state.retained + bytes <= state.budget {
            state.retained += bytes;
            state.free.push(block);
        }
        drop(state);
        self.pool.available.notify_all();
    }
}
