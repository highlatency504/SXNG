use crate::container::{Container, FourCc};
use crate::error::{Error, ErrorKind, Section};
use crate::instruction::{Attributes, ExportTarget, Instruction, WaveSize};
use crate::isa::Encoding;
use crate::pipeline::{Pipeline, Stage};
use crate::program::Program;
use crate::signature::Signature;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module<'a> {
    pub stage: Stage,
    pub features: u64,
    pub pipeline: Pipeline<'a>,
    pub inputs: Signature<'a>,
    pub outputs: Signature<'a>,
    pub patch: Signature<'a>,
    pub program: Program,
}

impl<'a> Module<'a> {
    pub fn decode(container: &Container<'a>, code: &[u8], wave: WaveSize) -> Result<Self, Error> {
        let part = container.require(FourCc::PIPELINE_STATE)?;
        let pipeline = Pipeline::parse(&part)?;
        let fail = |at: usize, kind| Error::new(Section::Part(part.name), part.offset + at, kind);
        let stage = pipeline
            .stage
            .ok_or_else(|| fail(0, ErrorKind::StageMismatch))?;
        let lanes = wave.lanes();
        if pipeline
            .minimum_lanes
            .is_some_and(|minimum| lanes < minimum)
            || pipeline
                .maximum_lanes
                .is_some_and(|maximum| lanes > maximum)
        {
            return Err(fail(20, ErrorKind::WaveSizeMismatch));
        }
        let signature = |name| match container.find(name)? {
            Some(part) => Signature::parse(&part),
            None => Ok(Signature::default()),
        };
        let module = Self {
            stage,
            features: container.features()?.unwrap_or(0),
            inputs: signature(FourCc::INPUT_SIGNATURE)?,
            outputs: signature(FourCc::OUTPUT_SIGNATURE)?,
            patch: signature(FourCc::PATCH_SIGNATURE)?,
            pipeline,
            program: Program::decode(code, wave)?,
        };
        match module
            .program
            .instructions()
            .iter()
            .find(|instruction| !allowed(stage, instruction))
        {
            Some(instruction) => Err(Error::new(
                Section::Program,
                instruction.offset as usize,
                ErrorKind::StageMismatch,
            )),
            None => Ok(module),
        }
    }
}

fn allowed(stage: Stage, instruction: &Instruction) -> bool {
    let pixel = stage == Stage::Pixel;
    let geometry = matches!(
        stage,
        Stage::Vertex | Stage::Domain | Stage::Geometry | Stage::Mesh
    );
    match instruction.attributes {
        Attributes::Export { target, .. } => match target {
            ExportTarget::Color(_) | ExportTarget::Depth | ExportTarget::Null => pixel,
            ExportTarget::Position(_) | ExportTarget::Primitive | ExportTarget::Parameter(_) => {
                geometry
            }
        },
        _ => pixel || instruction.opcode.encoding != Encoding::Vintrp,
    }
}
