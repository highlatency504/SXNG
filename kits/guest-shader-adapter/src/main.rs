#[allow(dead_code)]
#[path = "../../shader-compiler/src/assembler.rs"]
mod assembler;
#[allow(dead_code)]
#[path = "../../shader-ir/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "../../guest-shader/src/native.rs"]
mod native;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use shader_ir::{FourCc, WaveSize};

const SAME_BUFFER: &str = "
.long 0xd580ffff, 0xffffffff
.long 0xd580ffff, 0x03fc0000, 0xfc000001
s_and_b32 s3, s3, 0xffff
v_mov_b32 v4, s0
v_mov_b32 v5, s1
v_mov_b32 v6, s0
v_mov_b32 v7, s1
v_lshlrev_b32 v3, 4, v0
global_store_dwordx4 v3, v[4:7], s[2:3]
";

const PROGRAM_DATA: &str = "
s_getpc_b64 s[14:15]
s_add_u32 s14, s14, 56
s_addc_u32 s15, s15, 0
s_load_dwordx4 s[20:23], s[14:15], 0x0
s_and_b32 s3, s3, 0xffff
v_mov_b32 v4, s20
v_mov_b32 v5, s21
v_mov_b32 v6, s22
v_mov_b32 v7, s23
v_lshlrev_b32 v3, 4, v0
global_store_dwordx4 v3, v[4:7], s[2:3]
s_endpgm
.long 0x11111111, 0x22222222, 0x33333333, 0x44444444
";

const VERTEX: &str = "
v_cmp_eq_u32_e32 $vcc, 1, v0
v_cndmask_b32_e64 v4, -0.5, 0.5, $vcc
v_cmp_eq_u32_e32 $vcc, 2, v0
v_cndmask_b32_e64 v5, 0.5, -0.5, $vcc
v_mov_b32 v6, 0
v_mov_b32 v7, 1.0
exp pos0 v4, v5, v6, v7 done
";

const PIXEL: &str = "
v_mov_b32 v4, s0
v_mov_b32 v5, s1
v_mov_b32 v6, s2
v_mov_b32 v7, s3
exp mrt0 v4, v5, v6, v7 done vm
";

fn graphics(code: Vec<u8>, vertex: bool) -> Vec<u8> {
    let element = |name, system, component, mask| fixture::Element {
        name,
        index: 0,
        stream: 0,
        system,
        component,
        register: 0,
        mask,
        usage: mask,
    };
    let (input, output, parameters, state) = if vertex {
        (
            vec![element("SV_VertexID", 6, 1, 1)],
            vec![element("SV_Position", 1, 3, 15)],
            vec![],
            native::State::Vertex {
                inputs: vec![],
                outputs: vec![],
            },
        )
    } else {
        (
            vec![],
            vec![element("SV_Target", 64, 3, 15)],
            vec![native::Parameter {
                kind: native::CONSTANTS,
                index: 0,
                first: 0,
                words: 4,
                offset: 0,
            }],
            native::State::Pixel {
                inputs: vec![],
                enabled: 0,
                color_mask: 15,
                patches: vec![],
            },
        )
    };
    let stage = native::Native {
        slot: if vertex {
            native::VERTEX
        } else {
            native::PIXEL
        },
        wave32: true,
        parameters,
        resources: Vec::new(),
        state,
        code,
    };
    let mut pipeline = fixture::Pipeline::new(3, u8::from(vertex));
    let interface = |value: &fixture::Element| fixture::Interface {
        name: "",
        indices: &[0],
        row: 0,
        columns: (value.mask.count_ones() | 1 << 6) as u8,
        component: value.component as u8,
        semantic: match value.system {
            6 => 1,
            1 => 3,
            _ => 16,
        },
        interpolation: if value.system == 1 { 4 } else { 0 },
        dynamic: 0,
    };
    pipeline.interfaces[0] = input.iter().map(interface).collect();
    pipeline.interfaces[1] = output.iter().map(interface).collect();
    shader_container(&stage, &pipeline, &input, &output)
}

fn shader_container(
    stage: &native::Native,
    pipeline: &fixture::Pipeline,
    input: &[fixture::Element],
    output: &[fixture::Element],
) -> Vec<u8> {
    fixture::container(&[
        (FourCc::INPUT_SIGNATURE, fixture::signature(input)),
        (FourCc::OUTPUT_SIGNATURE, fixture::signature(output)),
        (FourCc::PIPELINE_STATE, pipeline.encode()),
        (
            FourCc::BYTECODE,
            native::part(&[(
                0x0d,
                native::block(&native::payload(std::slice::from_ref(stage))),
            )]),
        ),
    ])
}

fn container(code: Vec<u8>, wave32: bool, use_constants: bool) -> Vec<u8> {
    let parameter = |kind, index, first| native::Parameter {
        kind,
        index,
        first,
        words: 2,
        offset: 0,
    };
    let mut parameters = vec![parameter(native::VIEW, 1, 2)];
    if use_constants {
        parameters.push(parameter(native::CONSTANTS, 0, 0));
    }
    let stage = native::Native {
        slot: native::COMPUTE,
        wave32,
        parameters,
        resources: vec![native::Resource {
            class: native::WRITE,
            kind: native::VIEW,
            index: 1,
            first: 2,
            offset: 0,
            register: 1,
            stride: 16,
        }],
        state: native::State::Compute {
            resources: 4 << 1,
            group: [8, 1, 1],
        },
        code,
    };
    let mut pipeline = fixture::Pipeline::new(3, 5);
    pipeline.group = [8, 1, 1];
    pipeline.bindings = vec![[7, 0, 1, 1, 11, 0]];
    shader_container(&stage, &pipeline, &[], &[])
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let rustc = PathBuf::from(args.next().context("rustc path")?);
    let directory = PathBuf::from(args.next().context("fixture directory")?);
    ensure!(
        directory.is_dir() && args.next().is_none(),
        "expected an existing fixture directory"
    );
    write_programs(&mut assembler::Assembler::new(rustc), &directory)
}

fn write_programs(assembler: &mut assembler::Assembler, directory: &Path) -> Result<()> {
    for (width, wave) in [(32, WaveSize::Wave32), (64, WaveSize::Wave64)] {
        let codes = assembler.encode(&[SAME_BUFFER, PROGRAM_DATA], wave)?;
        for (index, code) in codes.into_iter().enumerate() {
            let name = if index == 0 {
                "constants"
            } else {
                "program-data"
            };
            let fixture = container(code, width == 32, index == 0);
            std::fs::write(directory.join(format!("{name}-{width}.dxbc")), fixture)?;
        }
    }
    let mut shaders = assembler
        .encode(&[VERTEX, PIXEL], WaveSize::Wave32)?
        .into_iter();
    for (name, vertex) in [("vertex", true), ("pixel", false)] {
        let code = shaders.next().context("missing graphics shader")?;
        std::fs::write(
            directory.join(format!("{name}.dxbc")),
            graphics(code, vertex),
        )?;
    }
    Ok(())
}
