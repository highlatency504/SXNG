use crate::shader::{BlockId, ResourceId, Type, Value};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    Shader,
    Input(u32),
    Output(u32),
    Resource(ResourceId),
    Block(BlockId),
    Instruction { block: BlockId, index: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    InvalidThreadGroup,
    InvalidSharedMemory,
    InvalidSemantic,
    InvalidRegister,
    InvalidBinding,
    InvalidLayout,
    MissingTerminator,
    UnknownBlock(BlockId),
    UnknownValue(Value),
    UnknownResource(ResourceId),
    UnknownElement(u32),
    EntryPredecessor,
    PhiMismatch(Value),
    UndominatedUse(Value),
    IrreducibleControlFlow,
    ResultMismatch,
    TypeMismatch { expected: Type, found: Type },
    UnsupportedType(Type),
    OperandCount { expected: u8, found: u8 },
    ResourceMismatch(ResourceId),
    StageMismatch,
    OptionMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    pub location: Location,
    pub kind: ErrorKind,
}

impl Error {
    pub(crate) const fn new(location: Location, kind: ErrorKind) -> Self {
        Self { location, kind }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.location {
            Location::Shader => write!(f, "shader")?,
            Location::Input(index) => write!(f, "input {index}")?,
            Location::Output(index) => write!(f, "output {index}")?,
            Location::Resource(id) => write!(f, "resource {}", id.0)?,
            Location::Block(id) => write!(f, "block {}", id.0)?,
            Location::Instruction { block, index } => {
                write!(f, "block {} instruction {index}", block.0)?;
            }
        }
        write!(f, ": {:?}", self.kind)
    }
}

impl std::error::Error for Error {}
