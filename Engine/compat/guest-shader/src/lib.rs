#![forbid(unsafe_code)]

pub mod error;
pub mod link;
pub mod native;

pub use error::{Error, ErrorKind, Location};
pub use link::{Linkage, RootBinding, Source, link, program_register};
pub use native::{HardwareStage, NativeProgram, programs};
