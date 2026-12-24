use crate::container::FourCc;
use crate::isa::{Encoding, Opcode};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Container,
    Part(FourCc),
    Program,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Truncated { needed: usize, available: usize },
    InvalidMagic(u32),
    UnsupportedVersion { major: u16, minor: u16 },
    InvalidSize(usize),
    OverlappingPart,
    MissingPart(FourCc),
    DuplicatePart(FourCc),
    InvalidString,
    InvalidIndex(u32),
    InvalidEnumeration(u32),
    InvalidRange { first: u32, last: u32 },
    UnknownEncoding(u32),
    UnsupportedInstruction { encoding: Encoding, code: u16 },
    UnsupportedModifier,
    UnsupportedControlFlow(Opcode),
    InvalidOperand(u32),
    ReservedBits,
    InvalidBranchTarget(i64),
    OverlappingInstruction,
    MissingTerminator,
    StageMismatch,
    WaveSizeMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error {
    pub section: Section,
    pub offset: usize,
    pub kind: ErrorKind,
}

impl Error {
    pub(crate) const fn new(section: Section, offset: usize, kind: ErrorKind) -> Self {
        Self {
            section,
            offset,
            kind,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.section {
            Section::Container => write!(f, "container")?,
            Section::Part(name) => write!(f, "part {name}")?,
            Section::Program => write!(f, "program")?,
        }
        write!(f, " offset {:#x}: ", self.offset)?;
        match self.kind {
            ErrorKind::UnsupportedControlFlow(opcode) => {
                write!(f, "unsupported control flow {}", opcode.name())
            }
            kind => write!(f, "{kind:?}"),
        }
    }
}

impl std::error::Error for Error {}
