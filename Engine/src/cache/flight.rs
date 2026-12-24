use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
};

use super::Fetched;
use crate::digest::Digest;

enum Progress {
    Pending,
    Landed(Fetched),
    Abandoned,
}

struct Flight {
    progress: Mutex<Progress>,
    settled: Condvar,
}

#[derive(Default)]
pub(super) struct Flights(Mutex<HashMap<Digest, Arc<Flight>>>);

pub(super) enum Turn<'a> {
    Leader(Leader<'a>),
    Landed(Fetched),
}

impl Flights {
    pub(super) fn join(&self, key: Digest) -> Turn<'_> {
        loop {
            let flight = match self.board(key) {
                Ok(leader) => return Turn::Leader(leader),
                Err(flight) => flight,
            };
            let progress = flight
                .settled
                .wait_while(lock(&flight.progress), |progress| {
                    matches!(progress, Progress::Pending)
                })
                .unwrap_or_else(PoisonError::into_inner);
            if let Progress::Landed(fetched) = &*progress {
                return Turn::Landed(fetched.clone());
            }
        }
    }

    pub(super) fn lead(&self, key: Digest) -> Leader<'_> {
        loop {
            if let Turn::Leader(leader) = self.join(key) {
                return leader;
            }
        }
    }

    fn board(&self, key: Digest) -> Result<Leader<'_>, Arc<Flight>> {
        let mut flights = lock(&self.0);
        if let Some(flight) = flights.get(&key) {
            return Err(Arc::clone(flight));
        }
        let flight = Arc::new(Flight {
            progress: Mutex::new(Progress::Pending),
            settled: Condvar::new(),
        });
        flights.insert(key, Arc::clone(&flight));
        Ok(Leader {
            flights: self,
            key,
            flight,
            landed: None,
        })
    }
}

pub(super) struct Leader<'a> {
    flights: &'a Flights,
    key: Digest,
    flight: Arc<Flight>,
    landed: Option<Fetched>,
}

impl Leader<'_> {
    pub(super) fn land(mut self, fetched: Fetched) {
        self.landed = Some(fetched);
    }
}

impl Drop for Leader<'_> {
    fn drop(&mut self) {
        lock(&self.flights.0).remove(&self.key);
        *lock(&self.flight.progress) = match self.landed.take() {
            Some(fetched) => Progress::Landed(fetched),
            None => Progress::Abandoned,
        };
        self.flight.settled.notify_all();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
