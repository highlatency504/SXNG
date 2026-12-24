mod bitcode;
mod bits;
mod calls;
mod codes;
mod container;
mod digest;
mod emitter;
mod features;
mod interface;
mod module;
mod signature;

use crate::error::{Error, ErrorKind, Location};
use crate::options::Options;
use crate::shader::{Analysis, Shader, Stage};

pub(crate) const TARGET: &str = "dxil-6.6";
const SHADER_MODEL: (u32, u32) = (6, 6);
const DXIL_VERSION: (u32, u32) = (1, 6);
const VALIDATOR_VERSION: (u32, u32) = (1, 8);
const ENTRY_NAME: &str = "main";

pub(crate) fn emit(
    shader: &Shader,
    analysis: &Analysis,
    options: &Options,
) -> Result<Vec<u8>, Error> {
    if options.wave_size.is_some() && !matches!(shader.stage, Stage::Compute { .. }) {
        return Err(Error::new(Location::Shader, ErrorKind::OptionMismatch));
    }
    let features = features::Features::new(shader, analysis);
    let usage = signature::Usage::new(shader, analysis);
    let mut module = emitter::emit(shader, analysis, options, &features);
    interface::describe(&mut module, shader, options, &features, &usage);
    let bitcode = bitcode::write(&module);
    Ok(container::write(
        shader, options, &features, &usage, &bitcode,
    ))
}
