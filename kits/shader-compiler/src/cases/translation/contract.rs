use anyhow::{Context, Result, ensure};
use shader_compiler::Options;
use shader_compiler::shader::Stage;
use shader_ir::instruction::ExportTarget;
use shader_ir::isa::op;
use shader_ir::{Program, WaveSize};
use shader_translator::environment::{
    MAXIMUM_USER_DATA, Region, RootKind, ScalarInput, VectorInput, View,
};
use shader_translator::interface::{RootView, StaticSampler};
use shader_translator::{Environment, ErrorKind, Translation, VERSION, translate};

use super::graphics::pixel;
use crate::Lab;
use crate::guest::{build, compute};

struct Fault {
    source: &'static str,
    environment: fn() -> Environment,
    kind: ErrorKind,
}

fn group() -> Environment {
    compute(64)
}

fn color() -> Environment {
    pixel(false)
}

fn faults() -> Vec<Fault> {
    let compute = |source, kind| Fault {
        source,
        environment: group,
        kind,
    };
    let pixel = |source, kind| Fault {
        source,
        environment: color,
        kind,
    };
    vec![
        compute(
            "s_nop 0
             v_movrels_b32 v4, v5",
            ErrorKind::UnsupportedInstruction(op::V_MOVRELS_B32),
        ),
        compute(
            "s_nop 0
             v_mov_b32_dpp v4, v0 dpp8:[7,6,5,4,3,2,1,0]",
            ErrorKind::UnsupportedLanes,
        ),
        compute(
            "s_nop 0
             v_mov_b32_dpp v4, v0 row_shl:1 row_mask:0xf bank_mask:0xf",
            ErrorKind::UnsupportedLanes,
        ),
        compute(
            "s_nop 0
             v_pk_add_u16 v4, v0, v0 clamp",
            ErrorKind::UnsupportedModifier,
        ),
        compute(
            "s_nop 0
             v_mov_b32 v4, s0",
            ErrorKind::OpaqueRegister,
        ),
        compute(
            "s_setreg_imm32_b32 hwreg(HW_REG_MODE, 0, 8), 0xf0
             s_setreg_imm32_b32 hwreg(HW_REG_MODE, 0, 4), 0xf",
            ErrorKind::UnsupportedOperand(shader_ir::Value::HardwareRegister {
                id: 1,
                offset: 0,
                bits: 4,
            }),
        ),
        compute(
            "s_round_mode 0
             s_round_mode 3",
            ErrorKind::UnsupportedInstruction(op::S_ROUND_MODE),
        ),
        compute(
            "s_mov_b64 s[20:21], s[10:11]
             buffer_load_dword v4, off, s[20:23], 0",
            ErrorKind::UnresolvedDescriptor,
        ),
        compute(
            "s_load_dwordx8 s[16:23], s[4:5], 0x200
             image_load v[4:7], v[0:1], s[16:23] dmask:0xf dim:SQ_RSRC_IMG_2D unorm",
            ErrorKind::UnsupportedView,
        ),
        compute(
            "s_load_dwordx8 s[16:23], s[4:5], 0
             image_store v[4:7], v[0:1], s[16:23] dmask:0xf dim:SQ_RSRC_IMG_2D unorm",
            ErrorKind::UnsupportedView,
        ),
        compute(
            "s_load_dwordx4 s[16:19], s[4:5], 0x200
             buffer_load_format_x v4, v0, s[16:19], 0 idxen",
            ErrorKind::UnsupportedView,
        ),
        compute(
            "s_load_dwordx4 s[16:19], s[4:5], 0xc0
             buffer_load_format_x v4, v0, s[16:19], 0 offen",
            ErrorKind::UnsupportedAddress,
        ),
        pixel(
            "s_nop 0
             v_interp_p1_f32 v4, v0, attr5.x",
            ErrorKind::MissingInput {
                attribute: 5,
                channel: 0,
            },
        ),
        pixel(
            "s_nop 0
             v_interp_mov_f32 v4, p10, attr1.x",
            ErrorKind::UnsupportedInterpolation,
        ),
        pixel(
            "s_nop 0
             v_interp_mov_f32 v4, p0, attr0.x",
            ErrorKind::UnsupportedInterpolation,
        ),
        pixel(
            "s_nop 0
             exp mrt5 v0, v0, v0, v0 done vm",
            ErrorKind::MissingOutput(ExportTarget::Color(5)),
        ),
    ]
}

fn errors(lab: &mut Lab) -> Result<()> {
    let faults = faults();
    let sources: Vec<&str> = faults.iter().map(|fault| fault.source).collect();
    let programs = lab.assembler.assemble(&sources, WaveSize::Wave32)?;
    for (fault, program) in faults.iter().zip(&programs) {
        let error = translate(program, &(fault.environment)())
            .err()
            .with_context(|| format!("{} was accepted", fault.source))?;
        let offset = program.instructions()[1].offset;
        ensure!(
            error.kind == fault.kind && error.offset == Some(offset),
            "{}: {error:?}, expected {:?} at {offset:#x}",
            fault.source,
            fault.kind
        );
    }
    Ok(())
}

fn environments(program: &Program) -> Result<()> {
    type Break = fn(&mut Environment);
    let invalid: [Break; 6] = [
        |environment| {
            environment.scalars[10] = Some(ScalarInput::UserData(MAXIMUM_USER_DATA));
        },
        |environment| {
            environment.scalars[0] = Some(ScalarInput::PointerHigh { region: 9 });
        },
        |environment| {
            environment.vectors[0] = Some(VectorInput::Input {
                index: 0,
                column: 0,
            });
        },
        |environment| environment.program = Some(3),
        |environment| environment.shared_bytes = 32772,
        |environment| {
            environment.regions.push(Region::Memory {
                kind: RootKind::Read,
                register: 0,
            });
        },
    ];
    for (index, change) in invalid.iter().enumerate() {
        let mut environment = group();
        change(&mut environment);
        let error = translate(program, &environment)
            .err()
            .with_context(|| format!("invalid environment {index} was accepted"))?;
        ensure!(
            error.kind == ErrorKind::InvalidEnvironment && error.offset.is_none(),
            "environment {index}: {error:?}"
        );
    }
    Ok(())
}

fn cache() -> Result<()> {
    type Change = fn(&mut Environment);
    let fields = group().cache_fields();
    ensure!(fields == group().cache_fields(), "unstable cache fields");
    ensure!(
        fields[0] == ("translator", VERSION.to_string()),
        "missing translator version"
    );
    let changes: [Change; 5] = [
        |environment| environment.stage = Stage::Vertex,
        |environment| environment.scalars[10] = Some(ScalarInput::UserData(3)),
        |environment| environment.shared_bytes = 4,
        |environment| environment.program = None,
        |environment| {
            if let Region::Resources(ranges) = &mut environment.regions[2] {
                ranges[0].view = View::Raw;
            }
        },
    ];
    for (index, change) in changes.iter().enumerate() {
        let mut environment = group();
        change(&mut environment);
        ensure!(
            environment.cache_fields() != fields,
            "environment change {index} keeps the cache fields"
        );
    }
    Ok(())
}

fn interface(program: &Program) -> Result<()> {
    let first = translate(program, &group())?;
    ensure!(
        first == translate(program, &group())?,
        "unstable translation"
    );
    let Translation { interface, .. } = first;
    let views = [(RootKind::Read, 0), (RootKind::Write, 0)]
        .map(|(kind, register)| RootView { kind, register });
    let sampler = StaticSampler {
        words: [0x92, 0x00ff_f000, 0, 0],
        comparison: false,
    };
    ensure!(
        interface.user_data == 2
            && interface.views == views
            && interface.samplers == [sampler]
            && interface.resource_heap
            && !interface.sampler_heap
            && interface.wave_size.is_none(),
        "{interface:?}"
    );
    let compiled = build(program, &group(), &Options::default())?.0;
    ensure!(
        compiled == build(program, &group(), &Options::default())?.0,
        "unstable translated shader"
    );
    Ok(())
}

pub fn run(lab: &mut Lab) -> Result<()> {
    errors(lab)?;
    let programs = lab.assembler.assemble(
        &[
            "s_load_dwordx8 s[16:23], s[4:5], 0
             s_movk_i32 s24, 0x92
             s_mov_b32 s25, 0xfff000
             s_mov_b64 s[26:27], 0
             v_lshlrev_b32 v3, 2, v0
             global_load_dwordx2 v[4:5], v3, s[0:1]
             image_sample_lz v4, v[4:5], s[16:23], s[24:27] dmask:0x1 dim:SQ_RSRC_IMG_2D
             v_add_nc_u32 v4, s11, v4
             global_store_dword v3, v4, s[2:3]",
            "s_cmp_eq_u32 s10, 0
             s_mov_b32 s20, 0
             s_cbranch_scc1 2f
             1:
             s_add_u32 s20, s20, 1
             s_cmp_lt_u32 s20, 4
             s_cbranch_scc0 3f
             2:
             s_add_u32 s20, s20, 2
             s_branch 1b
             3:",
        ],
        WaveSize::Wave64,
    )?;
    environments(&programs[0])?;
    cache()?;
    interface(&programs[0])?;
    let Translation { shader, .. } = translate(&programs[1], &group())?;
    let error = shader_compiler::compile(&shader, &Options::default())
        .err()
        .context("irreducible control flow was accepted")?;
    ensure!(
        error.kind == shader_compiler::ErrorKind::IrreducibleControlFlow,
        "{error:?}"
    );
    Ok(())
}
