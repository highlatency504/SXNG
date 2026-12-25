#![forbid(unsafe_code)]

pub mod environment;
pub mod error;
pub mod interface;
mod lower;

pub use environment::Environment;
pub use error::{Error, ErrorKind};
pub use interface::Interface;

use shader_compiler::Shader;
use shader_ir::Program;

pub const VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translation {
    pub shader: Shader,
    pub interface: Interface,
}

pub fn translate(program: &Program, environment: &Environment) -> Result<Translation, Error> {
    environment.verify()?;
    lower::lower(program, environment)
}
