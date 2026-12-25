use shader_ir::instruction::ExportTarget;
use shader_ir::{Opcode, Value};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    InvalidEnvironment,
    UnsupportedInstruction(Opcode),
    UnsupportedOperand(Value),
    UnsupportedModifier,
    UnsupportedLanes,
    UnsupportedView,
    UnsupportedAddress,
    UnsupportedInterpolation,
    OpaqueRegister,
    UnresolvedRegister,
    UnresolvedDescriptor,
    MissingInput { attribute: u8, channel: u8 },
    MissingOutput(ExportTarget),
    Host(shader_compiler::ErrorKind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    pub offset: Option<u32>,
    pub kind: ErrorKind,
}

impl From<shader_compiler::Error> for ErrorKind {
    fn from(error: shader_compiler::Error) -> Self {
        Self::Host(error.kind)
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedInstruction(opcode) => {
                write!(f, "unsupported instruction {}", opcode.name())
            }
            other => write!(f, "{other:?}"),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.offset {
            Some(offset) => write!(f, "program+{offset:#x}: {}", self.kind),
            None => write!(f, "environment: {}", self.kind),
        }
    }
}

impl std::error::Error for Error {}
