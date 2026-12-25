pub mod contract;
pub mod flow;
pub mod graphics;
pub mod image;
pub mod memory;
pub mod random;
pub mod scalar;
pub mod vector;
pub mod wave;

use anyhow::{Context, Result, ensure};
use shader_compiler::Options;
use shader_ir::{Program, WaveSize};

use super::Expected;
use crate::Lab;
use crate::gpu::Dispatch;
use crate::guest;

const PROBES: usize = 32;
const THREADS: usize = 64;

#[derive(Clone, Copy, Debug)]
pub enum Want {
    Word(u32),
    Wide(u64),
    Float(f32, f32),
    Half(u32, f32),
    Double(f64, f64),
    Any,
}

fn near(found: f64, value: f64, tolerance: f64) -> bool {
    value.is_nan() && found.is_nan()
        || value == found
        || (value - found).abs() <= value.abs() * tolerance
}

impl Want {
    fn accepts(self, [low, high]: [u32; 2]) -> bool {
        let wide = u64::from(high) << 32 | u64::from(low);
        match self {
            Self::Word(value) => value == low,
            Self::Wide(value) => value == wide,
            Self::Float(value, tolerance) => {
                let tolerance = if value.is_subnormal() { 1.0 } else { tolerance };
                near(f32::from_bits(low).into(), value.into(), tolerance.into())
            }
            Self::Half(value, tolerance) => {
                low >> 16 == value >> 16 && near(half(low), half(value), tolerance.into())
            }
            Self::Double(value, tolerance) => near(f64::from_bits(wide), value, tolerance),
            Self::Any => true,
        }
    }
}

pub fn half(bits: u32) -> f64 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let mantissa = f64::from(bits & 0x3ff);
    sign * match bits >> 10 & 0x1f {
        0 => mantissa * 2.0_f64.powi(-24),
        31 if mantissa == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        exponent => (mantissa + 1024.0) * 2.0_f64.powi(exponent as i32 - 25),
    }
}

pub fn to_half(value: f64) -> u32 {
    let sign = u32::from(value.is_sign_negative()) << 15;
    let magnitude = value.abs();
    if value.is_nan() {
        return sign | 0x7e00;
    }
    if magnitude >= 65520.0 {
        return sign | 0x7c00;
    }
    let exponent = ((magnitude.to_bits() >> 52) as i32 - 1023).max(-14);
    let scaled = (magnitude * 2.0_f64.powi(10 - exponent)).round_ties_even() as u32;
    let base = if scaled < 1024 {
        0
    } else {
        ((exponent + 14) as u32) << 10
    };
    sign | (base + scaled)
}

pub struct Probe {
    pub code: String,
    pub want: Box<dyn Fn([u64; 3]) -> Want>,
}

pub fn probe(code: impl Into<String>, want: impl Fn([u64; 3]) -> Want + 'static) -> Probe {
    Probe {
        code: code.into(),
        want: Box::new(want),
    }
}

const VECTOR_OPERANDS: &str = "
s_lshl_b32 s13, s12, 6
v_add_nc_u32 v0, s13, v0
v_lshlrev_b32 v3, 5, v0
global_load_dwordx4 v[4:7], v3, s[0:1]
global_load_dwordx2 v[8:9], v3, s[0:1] offset:16
v_lshlrev_b32 v3, 8, v0
";

fn program(probes: &[Probe], operands: &str) -> String {
    let mut text = operands.to_owned();
    for (column, probe) in probes.iter().enumerate() {
        text.push_str("v_mov_b32 v20, 0\nv_mov_b32 v21, 0\n");
        text.push_str(&probe.code);
        text.push_str(&format!(
            "\nglobal_store_dwordx2 v3, v[20:21], s[2:3] offset:{}\n",
            column * 8
        ));
    }
    text
}

const SCALAR_OPERANDS: &str = "
s_lshl_b32 s13, s12, 5
s_load_dwordx4 s[20:23], s[0:1], s13
s_load_dwordx2 s[24:25], s[0:1], s13 offset:16
s_lshl_b32 s13, s12, 8
v_mov_b32 v3, s13
";

pub struct Case {
    pub name: &'static str,
    pub source: String,
    pub threads: u32,
    pub groups: u32,
    pub shared_bytes: u32,
    pub whole_waves: bool,
    pub constants: Vec<u32>,
    pub input: Vec<u32>,
    pub want: Vec<Expected>,
}

impl Case {
    pub fn new(
        name: &'static str,
        source: impl Into<String>,
        input: Vec<u32>,
        want: Vec<Expected>,
    ) -> Self {
        Self {
            name,
            source: source.into(),
            threads: 64,
            groups: 1,
            shared_bytes: 0,
            whole_waves: false,
            constants: Vec::new(),
            input,
            want,
        }
    }
}

pub fn execute(lab: &mut Lab, wave: WaveSize, cases: &[Case]) -> Result<()> {
    let sources: Vec<&str> = cases.iter().map(|case| case.source.as_str()).collect();
    let programs = lab.assembler.assemble(&sources, wave)?;
    let mut failures = Failures::default();
    for (case, program) in cases.iter().zip(&programs) {
        let name = format!("{}-{}", case.name, wave.lanes());
        failures.record(run(lab, &name, case, program).with_context(|| name));
    }
    failures.finish()
}

fn run(lab: &mut Lab, name: &str, case: &Case, program: &Program) -> Result<()> {
    let mut environment = guest::compute(case.threads);
    environment.shared_bytes = case.shared_bytes;
    let (shader, interface) = guest::build(program, &environment, &Options::default())?;
    let run = |lab: &mut Lab| {
        lab.dispatch(
            name,
            &Dispatch {
                shader: &shader,
                constants: &case.constants,
                input: &case.input,
                output: case.want.len(),
                groups: case.groups,
            },
        )
    };
    let output = if case.whole_waves || interface.wave_size.is_some() {
        lab.with_lanes(program.wave().lanes(), run)?
    } else {
        run(lab)?
    };
    let Some(output) = output else {
        return Ok(());
    };
    let wrong: Vec<String> = case
        .want
        .iter()
        .zip(&output)
        .enumerate()
        .filter(|(_, (want, found))| !want.accepts(**found))
        .take(4)
        .map(|(index, (want, found))| {
            format!(
                "[{index}] {found:#x} ({}), expected {want:x?}",
                f32::from_bits(*found)
            )
        })
        .collect();
    ensure!(wrong.is_empty(), "{}", wrong.join("; "));
    Ok(())
}

pub fn scalar(lab: &mut Lab, probes: &[Probe], rows: &[[u64; 3]], wave: WaveSize) -> Result<()> {
    let sources: Vec<String> = probes
        .chunks(PROBES)
        .map(|probes| {
            let probes: Vec<Probe> = probes
                .iter()
                .map(|scalar| {
                    let code = format!(
                        "s_mov_b64 s[26:27], 0\n{}\nv_mov_b32 v20, s26\nv_mov_b32 v21, s27",
                        scalar.code
                    );
                    probe(code, |_| Want::Any)
                })
                .collect();
            program(&probes, SCALAR_OPERANDS)
        })
        .collect();
    let programs = lab.assembler.assemble(&sources, wave)?;
    let mut failures = Failures::default();
    for (part, (probes, program)) in probes.chunks(PROBES).zip(&programs).enumerate() {
        let name = format!("scalar-{}-{part}", wave.lanes());
        let (shader, _) = guest::build(program, &guest::compute(1), &Options::default())
            .with_context(|| name.clone())?;
        let Some(output) = lab.dispatch(
            &name,
            &Dispatch {
                shader: &shader,
                input: &operand_words(rows, rows.len()),
                output: rows.len() * PROBES * 2,
                groups: rows.len() as u32,
                ..Dispatch::default()
            },
        )?
        else {
            continue;
        };
        failures.record(check(&name, probes, rows, &output));
    }
    failures.finish()
}

fn operand_words(rows: &[[u64; 3]], count: usize) -> Vec<u32> {
    rows.iter()
        .chain(std::iter::repeat(&rows[0]))
        .take(count)
        .flat_map(|[a, b, c]| [*a, *b, *c, 0])
        .flat_map(|value| [value as u32, (value >> 32) as u32])
        .collect()
}

pub fn vector(
    lab: &mut Lab,
    group: &str,
    probes: &[Probe],
    rows: &[[u64; 3]],
    wave: WaveSize,
) -> Result<()> {
    let sources: Vec<String> = probes
        .chunks(PROBES)
        .map(|probes| program(probes, VECTOR_OPERANDS))
        .collect();
    let programs = lab.assembler.assemble(&sources, wave)?;
    let groups = rows.len().div_ceil(THREADS);
    let count = groups * THREADS;
    let input = operand_words(rows, count);
    let mut failures = Failures::default();
    for (part, (probes, program)) in probes.chunks(PROBES).zip(&programs).enumerate() {
        let name = format!("vector-{group}-{}-{part}", wave.lanes());
        let environment = guest::compute(THREADS as u32);
        let (shader, _) = guest::build(program, &environment, &Options::default())
            .with_context(|| name.clone())?;
        let Some(output) = lab.dispatch(
            &name,
            &Dispatch {
                shader: &shader,
                input: &input,
                output: count * PROBES * 2,
                groups: groups as u32,
                ..Dispatch::default()
            },
        )?
        else {
            continue;
        };
        failures.record(check(&name, probes, rows, &output));
    }
    failures.finish()
}

#[derive(Default)]
pub struct Failures(Vec<String>);

impl Failures {
    pub fn record(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.0.push(format!("{error:#}"));
        }
    }

    pub fn finish(self) -> Result<()> {
        ensure!(self.0.is_empty(), "{}", self.0.join("\n"));
        Ok(())
    }
}

fn check(name: &str, probes: &[Probe], rows: &[[u64; 3]], output: &[u32]) -> Result<()> {
    let mut failures = Vec::new();
    for (column, probe) in probes.iter().enumerate() {
        for (row, input) in rows.iter().enumerate() {
            let at = (row * PROBES + column) * 2;
            let found = [output[at], output[at + 1]];
            let want = (probe.want)(*input);
            if !want.accepts(found) {
                failures.push(format!(
                    "{}: {input:x?} produced {found:x?}, expected {want:x?}",
                    probe.code
                ));
                break;
            }
        }
    }
    ensure!(failures.is_empty(), "{name}:\n{}", failures.join("\n"));
    Ok(())
}
