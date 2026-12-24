pub mod contract;
pub mod control;
pub mod control_flow;
pub mod coverage;
pub mod float;
pub mod graphics;
pub mod integer;
pub mod memory;
pub mod texture;
pub mod translation;
pub mod wave;

use anyhow::{Context, Result, ensure};
use shader_compiler::Options;
use shader_compiler::shader::Value;

use crate::Lab;
use crate::gpu::Dispatch;
use crate::kernel::{Built, COLUMNS, Kernel};

type Run = fn(&mut Lab) -> Result<()>;

pub const ALL: &[(&str, Run)] = &[
    ("integer", integer::run),
    ("float", float::run),
    ("memory", memory::run),
    ("control", control::run),
    ("control-flow", control_flow::run),
    ("texture", texture::run),
    ("wave", wave::run),
    ("graphics", graphics::run),
    ("coverage", coverage::run),
    ("contract", contract::run),
    ("translate-vector", translation::vector::run),
    ("translate-scalar", translation::scalar::run),
    ("translate-flow", translation::flow::run),
    ("translate-wave", translation::wave::run),
    ("translate-memory", translation::memory::run),
    ("translate-image", translation::image::run),
    ("translate-graphics", translation::graphics::run),
    ("translate-random", translation::random::run),
    ("translate-contract", translation::contract::run),
];

#[derive(Clone, Copy, Debug)]
pub enum Expected {
    Exact(u32),
    Near(f32, f32),
    Undefined,
}

impl Expected {
    pub fn float(value: f32) -> Self {
        Self::Near(value, 0.0)
    }

    pub fn accepts(self, found: u32) -> bool {
        match self {
            Self::Exact(value) => value == found,
            Self::Near(value, tolerance) => {
                let found = f32::from_bits(found);
                value.is_nan() && found.is_nan()
                    || value == found
                    || (value - found).abs() <= tolerance
            }
            Self::Undefined => true,
        }
    }
}

pub struct Probe {
    pub name: &'static str,
    pub build: fn(&mut Kernel, [Value; 3]) -> Built,
    pub expect: fn([u32; 3]) -> Expected,
}

pub fn probe(
    lab: &mut Lab,
    group: &str,
    probes: &[Probe],
    rows: &[[u32; 3]],
    options: &Options,
) -> Result<()> {
    const THREADS: u32 = 64;
    for (part, probes) in probes.chunks(COLUMNS as usize).enumerate() {
        let name = format!("{group}-{part}");
        let build = || {
            let mut kernel = Kernel::new(THREADS)?;
            let operands = [
                kernel.operand(0, 3)?,
                kernel.operand(1, 3)?,
                kernel.operand(2, 3)?,
            ];
            for probe in probes {
                let value = (probe.build)(&mut kernel, operands)?;
                kernel.write(value)?;
            }
            kernel.finish(options)
        };
        let shader = build().with_context(|| format!("compile {name}"))?;
        let groups = (rows.len() as u32).div_ceil(THREADS);
        let threads = (groups * THREADS) as usize;
        let input: Vec<u32> = rows
            .iter()
            .chain(std::iter::repeat(&rows[0]))
            .take(threads)
            .flatten()
            .copied()
            .collect();
        let Some(output) = lab.dispatch(
            &name,
            &Dispatch {
                shader: &shader,
                input: &input,
                output: threads * COLUMNS as usize,
                groups,
                ..Dispatch::default()
            },
        )?
        else {
            continue;
        };
        for (row, input) in rows.iter().enumerate() {
            for (column, probe) in probes.iter().enumerate() {
                let found = output[row * COLUMNS as usize + column];
                let expected = (probe.expect)(*input);
                ensure!(
                    expected.accepts(found),
                    "{group}/{}: {input:08x?} produced {found:#010x} ({}), expected {expected:?}",
                    probe.name,
                    f32::from_bits(found),
                );
            }
        }
    }
    Ok(())
}
