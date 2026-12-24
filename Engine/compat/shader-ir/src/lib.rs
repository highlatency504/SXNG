#![forbid(unsafe_code)]

mod bytes;
pub mod container;
mod decode;
mod enumeration;
pub mod error;
pub mod instruction;
pub mod isa;
pub mod module;
pub mod pipeline;
pub mod program;
pub mod signature;

pub use container::{Container, FourCc, Part};
pub use error::{Error, ErrorKind, Section};
pub use instruction::{Attributes, Instruction, Operand, Value, WaveSize};
pub use isa::{Encoding, Opcode, Type};
pub use module::Module;
pub use pipeline::{Pipeline, Stage};
pub use program::{Block, BlockId, Program, Terminator};
pub use signature::Signature;
