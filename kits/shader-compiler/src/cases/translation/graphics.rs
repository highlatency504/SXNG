use anyhow::{Context, Result, ensure};
use shader_compiler::Options;
use shader_compiler::shader::{Component, Element, Interpolation, Register, Semantic, Stage};
use shader_ir::WaveSize;
use shader_translator::Environment;
use shader_translator::environment::{
    BarycentricMode, Input, Output, Packing, ScalarInput, Slot, VectorInput,
};

use super::super::graphics::{Scene, center, depth_target, expect, targets, varyings};
use super::Failures;
use crate::Lab;
use crate::gpu::{SIZE, texel};
use crate::guest;

const VERTEX: &str = "
s_movk_i32 m0, 0x3003
s_sendmsg sendmsg(MSG_GS_ALLOC_REQ)
exp prim v0, off, off, off done
v_lshlrev_b32 v2, 1, v0
v_and_b32 v2, 2, v2
v_and_b32 v3, 2, v0
v_cvt_f32_u32 v2, v2
v_cvt_f32_u32 v3, v3
v_fma_f32 v4, v2, 2.0, -1.0
v_fma_f32 v5, v3, -2.0, 1.0
v_mov_b32 v6, s10
v_mov_b32 v7, s11
v_cmp_eq_u32_e32 $vcc, 1, v1
v_cndmask_b32_e32 v6, v6, v7, $vcc
v_mov_b32 v7, 1.0
s_waitcnt_vscnt null, 0
exp pos0 v4, v5, v6, v7 done
exp param0 v2, v3, off, off
exp param1 v1, off, off, off
";

fn system(semantic: Semantic, row: u8) -> Input {
    Input {
        element: Element {
            name: String::new(),
            index: 0,
            semantic,
            component: Component::Unsigned32,
            columns: 1,
            register: Some(Register { row, column: 0 }),
            interpolation: Interpolation::Undefined,
        },
        attribute: None,
    }
}

fn output(element: Element, slot: Slot) -> Output {
    Output {
        element,
        slot,
        packing: Packing::Float,
    }
}

fn vertex() -> Environment {
    let mut environment = guest::environment(Stage::Vertex);
    environment.scalars[11] = Some(ScalarInput::UserData(4));
    environment.inputs = vec![
        system(Semantic::VertexId, 0),
        system(Semantic::InstanceId, 1),
    ];
    environment.vectors = vec![
        Some(VectorInput::Input {
            index: 0,
            column: 0,
        }),
        Some(VectorInput::Input {
            index: 1,
            column: 0,
        }),
    ];
    let slots = [Slot::Position(0), Slot::Parameter(0), Slot::Parameter(1)];
    environment.outputs = varyings()
        .into_iter()
        .zip(slots)
        .map(|(element, slot)| output(element, slot))
        .collect();
    environment
}

pub fn pixel(early_depth_stencil: bool) -> Environment {
    let mut environment = guest::environment(Stage::Pixel {
        early_depth_stencil,
    });
    environment.inputs = varyings()
        .into_iter()
        .zip([None, Some(0), Some(1)])
        .map(|(element, attribute)| Input { element, attribute })
        .collect();
    environment.vectors = vec![
        Some(VectorInput::BarycentricI(BarycentricMode::Center)),
        Some(VectorInput::BarycentricJ(BarycentricMode::Center)),
    ];
    environment
        .vectors
        .extend((0..3).map(|column| Some(VectorInput::Input { index: 0, column })));
    environment.outputs = targets()
        .into_iter()
        .zip(0..)
        .map(|(element, index)| output(element, Slot::Color(index)))
        .collect();
    environment
}

struct Test {
    name: &'static str,
    source: &'static str,
    environment: Environment,
    depths: [f32; 2],
    output: usize,
    color: fn(u32, u32) -> [f32; 4],
    counter: fn(u32, u32) -> u32,
}

fn tests() -> Vec<Test> {
    let mut packed = pixel(false);
    packed.outputs[1].packing = Packing::Unsigned;
    let mut depth = pixel(false);
    depth.outputs.push(output(depth_target(), Slot::Depth));
    vec![
        Test {
            name: "translated-interpolation",
            source: "
                s_mov_$b $m30, $exec
                s_wqm_$b $exec, $exec
                v_interp_p1_f32 v5, v0, attr0.x
                v_interp_p2_f32 v5, v1, attr0.x
                v_interp_p1ll_f16 v6, v0, attr0.y
                v_interp_p2_f16 v6, v1, attr0.y, v6
                v_cvt_f32_f16 v6, v6
                v_mov_b32_dpp v7, v2 quad_perm:[1,1,1,1] row_mask:0xf bank_mask:0xf
                v_mov_b32_dpp v8, v2 quad_perm:[0,0,0,0] row_mask:0xf bank_mask:0xf
                v_sub_f32 v8, v7, v8
                v_mov_b32 v7, v4
                v_interp_mov_f32 v9, p0, attr1.x
                v_add_nc_u32 v9, 1, v9
                s_and_$b $exec, $exec, $m30
                exp mrt0 v5, v6, v7, v8 vm
                exp mrt1 v9, off, off, off done vm",
            environment: pixel(true),
            depths: [0.25, 0.75],
            output: 4,
            color: |x, y| [center(x), center(y), 0.25, 1.0],
            counter: |_, _| 1,
        },
        Test {
            name: "translated-discard",
            source: "
                v_cvt_u32_f32 v4, v2
                v_cvt_u32_f32 v5, v3
                v_add_nc_u32 v4, v4, v5
                v_and_b32 v4, 1, v4
                v_interp_mov_f32 v6, p0, attr1.x
                v_cmp_ne_u32_e32 $vcc, v4, v6
                s_and_$b $exec, $exec, $vcc
                s_cbranch_execz 1f
                v_cvt_f32_u32 v7, v6
                v_cvt_pkrtz_f16_f32 v9, v7, 1.0
                exp mrt0 v9, v9, v9, v9 compr vm
                v_add_nc_u32 v6, 1, v6
                v_cvt_pk_u16_u32 v6, v6, 0
                exp mrt1 v6, v6, off, off done compr vm
                s_endpgm
                1:
                exp null off, off, off, off done vm",
            environment: packed,
            depths: [0.25, 0.75],
            output: 4,
            color: |x, y| {
                let layer = (1 - (x + y) % 2) as f32;
                [layer, 1.0, layer, 1.0]
            },
            counter: |x, y| 2 - (x + y) % 2,
        },
        Test {
            name: "translated-depth",
            source: "
                v_mul_f32 v5, 0x3e000000, v2
                v_sub_f32 v6, 1.0, v5
                v_interp_mov_f32 v7, p0, attr1.x
                v_cmp_eq_u32_e32 $vcc, 1, v7
                v_cndmask_b32_e32 v5, v5, v6, $vcc
                v_mov_b32 v6, 1.0
                exp mrtz v5, off, off, off
                exp mrt0 v5, v6, v6, v6 vm
                exp mrt1 v7, off, off, off done vm",
            environment: depth,
            depths: [0.5, 0.5],
            output: 4,
            color: |x, _| [center(x).min(1.0 - center(x)), 1.0, 1.0, 1.0],
            counter: |x, _| u32::from(center(x) > 0.5),
        },
        Test {
            name: "translated-resources",
            source: "
                s_load_dwordx8 s[16:23], s[4:5], 0
                s_load_dwordx4 s[24:27], s[6:7], 0
                v_interp_p1_f32 v5, v0, attr0.x
                v_interp_p2_f32 v5, v1, attr0.x
                v_interp_p1_f32 v6, v0, attr0.y
                v_interp_p2_f32 v6, v1, attr0.y
                image_sample v[8:11], v[5:6], s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_2D
                v_cvt_u32_f32 v2, v2
                v_cvt_u32_f32 v3, v3
                v_lshl_add_u32 v2, v3, 3, v2
                v_lshlrev_b32 v3, 2, v2
                v_add_nc_u32 v4, 100, v2
                global_store_dword v3, v4, s[2:3]
                s_waitcnt_vscnt null, 0
                exp mrt0 v8, v9, v10, v11 vm
                exp mrt1 v2, off, off, off done vm",
            environment: pixel(true),
            depths: [0.25, 0.75],
            output: (SIZE * SIZE) as usize,
            color: |x, y| texel(1, 0, 0, y / 2, x / 2),
            counter: |x, y| y * SIZE + x,
        },
    ]
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let tests = tests();
    let mut failures = Failures::default();
    for wave in [WaveSize::Wave32, WaveSize::Wave64] {
        let mut sources = vec![VERTEX];
        sources.extend(tests.iter().map(|test| test.source));
        let programs = lab.assembler.assemble(&sources, wave)?;
        let options = Options::default();
        let (vertex, _) = guest::build(&programs[0], &vertex(), &options).context("vertex")?;
        for (test, program) in tests.iter().zip(&programs[1..]) {
            failures.record(draw(lab, test, &vertex, || {
                guest::build(program, &test.environment, &options).map(|(shader, _)| shader)
            }));
        }
    }
    failures.finish()
}

fn draw(
    lab: &mut Lab,
    test: &Test,
    vertex: &[u8],
    pixel: impl FnOnce() -> Result<Vec<u8>>,
) -> Result<()> {
    let scene = Scene {
        name: test.name,
        vertex: vertex.to_vec(),
        pixel: pixel().context(test.name)?,
        depths: test.depths,
        output: test.output,
    };
    let Some(frame) = scene.draw(lab)? else {
        return Ok(());
    };
    expect(test.name, &frame, test.color, test.counter)?;
    if test.output > 4 {
        let want: Vec<u32> = (100..100 + SIZE * SIZE).collect();
        ensure!(frame.output == want, "{}: buffer mismatch", test.name);
    }
    Ok(())
}
