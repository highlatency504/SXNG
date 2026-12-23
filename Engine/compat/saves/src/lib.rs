#![cfg(windows)]

mod error;
mod format;
mod name;
mod store;
mod update;

pub use error::SaveError;
pub use name::{ContainerName, MAX_NAME_BYTES};
pub use store::{Commit, SaveStore, Snapshot};
pub use update::{MAX_BLOBS, MAX_CONTAINER_BYTES, Update};
