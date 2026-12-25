use crate::native::{HardwareStage, Parameter, ParameterKind};
use shader_ir::signature::{ComponentType, SystemValue};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    Container,
    Index,
    Block,
    Payload,
    Stage(HardwareStage),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Container(shader_ir::ErrorKind),
    MissingProgram,
    MissingIndex,
    Truncated { needed: usize, available: usize },
    InvalidMagic(u32),
    UnsupportedVersion(u32),
    InvalidSize(u64),
    InvalidCompression,
    InvalidCount(u32),
    InvalidEnumeration(u32),
    UnsupportedStage,
    UnsupportedParameter(ParameterKind),
    UnsupportedSystemRegister,
    UnsupportedSemantic(SystemValue),
    UnsupportedComponent(ComponentType),
    UnsupportedPacking,
    UnresolvedParameter { word: u8 },
    UnresolvedResource { register: u32 },
    ConflictingParameters { first: Parameter, second: Parameter },
    MissingElement { row: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    pub location: Location,
    pub offset: usize,
    pub kind: ErrorKind,
}

impl From<shader_ir::Error> for Error {
    fn from(error: shader_ir::Error) -> Self {
        Self {
            location: Location::Container,
            offset: error.offset,
            kind: ErrorKind::Container(error.kind),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} offset {:#x}: {:?}",
            self.location, self.offset, self.kind
        )
    }
}

impl std::error::Error for Error {}
