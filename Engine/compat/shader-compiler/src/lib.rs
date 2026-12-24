#![forbid(unsafe_code)]

mod dxil;
pub mod error;
pub mod options;
pub mod shader;

pub use error::{Error, ErrorKind, Location};
pub use options::{Denormals, Options, WaveSize};
pub use shader::{Builder, Shader};

pub const VERSION: u32 = 1;

pub fn compile(shader: &Shader, options: &Options) -> Result<Vec<u8>, Error> {
    let analysis = shader::Analysis::new(shader)?;
    dxil::emit(shader, &analysis, options)
}
