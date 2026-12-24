use anyhow::Result;
use shader_ir::WaveSize;

use super::super::Expected::{self, Exact};
use super::{Case, Failures, execute};
use crate::Lab;
use crate::gpu::{shadow, texel};

const POSITION: &str = "
v_and_b32 v8, 3, v0
v_lshrrev_b32 v9, 2, v0
v_and_b32 v9, 3, v9
v_lshrrev_b32 v10, 4, v0
v_and_b32 v10, 1, v10
v_cvt_f32_u32 v11, v8
v_cvt_f32_u32 v12, v9
v_add_f32 v11, 0.5, v11
v_add_f32 v12, 0.5, v12
v_mul_f32 v11, 0x3e800000, v11
v_mul_f32 v12, 0x3e800000, v12
v_cvt_f32_u32 v13, v10
v_and_b32 v14, 1, v8
v_and_b32 v15, 1, v9
";
const STORE: &str = "
v_lshlrev_b32 v3, 4, v0
global_store_dwordx4 v3, v[4:7], s[2:3]
";

#[derive(Clone, Copy)]
struct Texel {
    x: u32,
    y: u32,
    z: u32,
}

impl Texel {
    fn half(self) -> [u32; 2] {
        [self.x >> 1, self.y >> 1]
    }
}

fn case(name: &'static str, slot: u32, body: &str, want: impl Fn(Texel) -> [f32; 4]) -> Case {
    exact(name, slot, body, |texel| {
        want(texel).map(|value| Expected::Near(value, 1.0e-3))
    })
}

fn exact(name: &'static str, slot: u32, body: &str, want: impl Fn(Texel) -> [Expected; 4]) -> Case {
    let want = (0..64)
        .flat_map(|thread| {
            want(Texel {
                x: thread & 3,
                y: thread >> 2 & 3,
                z: thread >> 4 & 1,
            })
        })
        .collect();
    let source = format!(
        "s_load_dwordx8 s[16:23], s[4:5], {:#x}
         s_load_dwordx4 s[24:27], s[6:7], 0
         s_load_dwordx4 s[28:31], s[6:7], 16
         {POSITION}{body}{STORE}",
        slot * 32
    );
    Case::new(name, source, Vec::new(), want)
}

fn loads() -> Vec<Case> {
    vec![
        case(
            "image-load",
            0,
            "image_load v[4:7], v[8:9], s[16:23] dmask:0xf dim:SQ_RSRC_IMG_2D unorm",
            |at| texel(1, 0, 0, at.y, at.x),
        ),
        case(
            "image-load-level",
            0,
            "v_mov_b32 v20, 1
             image_load_mip v[4:7], [v14, v15, v20], s[16:23] dmask:0xf dim:SQ_RSRC_IMG_2D unorm",
            |at| texel(1, 1, 0, at.y & 1, at.x & 1),
        ),
        case(
            "image-load-array",
            1,
            "v_mov_b32 v20, v14
             v_mov_b32 v21, v15
             v_mov_b32 v22, v10
             image_load v[4:7], v[20:22], s[16:23] dmask:0xf dim:SQ_RSRC_IMG_2D_ARRAY unorm",
            |at| texel(2, 0, at.z, at.y & 1, at.x & 1),
        ),
        case(
            "image-load-volume",
            2,
            "image_load v[4:7], [v14, v15, v10], s[16:23] dmask:0xf dim:SQ_RSRC_IMG_3D unorm",
            |at| texel(3, 0, at.z, at.y & 1, at.x & 1),
        ),
        case(
            "image-load-line",
            4,
            "image_load v[4:7], v8, s[16:23] dmask:0xf dim:SQ_RSRC_IMG_1D unorm",
            |at| texel(5, 0, 0, 0, at.x),
        ),
        case(
            "image-load-half-address",
            0,
            "v_lshl_or_b32 v20, v9, 16, v8
             image_load v[4:7], v20, s[16:23] dmask:0xf dim:SQ_RSRC_IMG_2D unorm a16",
            |at| texel(1, 0, 0, at.y, at.x),
        ),
        case(
            "image-load-masked",
            0,
            "v_mov_b32 v6, 0x41100000
             v_mov_b32 v7, 0x41200000
             image_load v[4:5], v[8:9], s[16:23] dmask:0xc dim:SQ_RSRC_IMG_2D unorm",
            |at| [at.y as f32, at.x as f32, 9.0, 10.0],
        ),
        exact(
            "image-size",
            0,
            "v_mov_b32 v20, 1
             image_get_resinfo v[4:7], v20, s[16:23] dmask:0xf dim:SQ_RSRC_IMG_2D unorm",
            |_| [2, 2, 1, 2].map(Exact),
        ),
        exact(
            "image-size-array",
            1,
            "v_mov_b32 v20, 0
             v_mov_b32 v5, 5
             v_mov_b32 v6, 6
             v_mov_b32 v7, 7
             image_get_resinfo v[4:5], v20, s[16:23] dmask:0x5 dim:SQ_RSRC_IMG_2D_ARRAY unorm",
            |_| [2, 3, 6, 7].map(Exact),
        ),
    ]
}

fn samples() -> Vec<Case> {
    let near = |at: Texel| texel(1, 0, 0, at.y, at.x);
    let mut cases = vec![
        case(
            "sample-zero",
            0,
            "image_sample_lz v[4:7], v[11:12], s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_2D",
            near,
        ),
        case(
            "sample-level",
            0,
            "v_mov_b32 v13, 1.0
             image_sample_l v[4:7], v[11:13], s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_2D",
            |at| {
                let [x, y] = at.half();
                texel(1, 1, 0, y, x)
            },
        ),
        case(
            "sample-gradient",
            0,
            "v_mov_b32 v20, 0.5
             v_mov_b32 v21, 0
             v_mov_b32 v22, 0
             v_mov_b32 v23, 0.5
             image_sample_d v[4:7], [v20, v21, v22, v23, v11, v12], s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_2D",
            |at| {
                let [x, y] = at.half();
                texel(1, 1, 0, y, x)
            },
        ),
        case(
            "sample-offset",
            0,
            "v_mov_b32 v10, 0x3f01
             image_sample_lz_o v[4:7], v[10:12], s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_2D",
            |at| texel(1, 0, 0, at.y.saturating_sub(1), (at.x + 1).min(3)),
        ),
        case(
            "sample-linear",
            0,
            "v_add_f32 v11, 0.125, v11
             image_sample_lz v[4:7], v[11:12], s[16:23], s[28:31] dmask:0xf dim:SQ_RSRC_IMG_2D",
            |at| {
                let x = (at.x as f32 + 0.5).min(3.0);
                [1.0, 0.0, at.y as f32, x]
            },
        ),
        case(
            "sample-array",
            1,
            "image_sample_lz v[4:7], v[11:13], s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_2D_ARRAY",
            |at| {
                let [x, y] = at.half();
                texel(2, 0, at.z, y, x)
            },
        ),
        case(
            "sample-volume",
            2,
            "v_add_f32 v13, 0.5, v13
             v_mul_f32 v13, 0.5, v13
             image_sample_lz v[4:7], v[11:13], s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_3D",
            |at| {
                let [x, y] = at.half();
                texel(3, 0, at.z, y, x)
            },
        ),
        case(
            "sample-line",
            4,
            "image_sample_lz v[4:7], v11, s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_1D",
            |at| texel(5, 0, 0, 0, at.x),
        ),
        case(
            "sample-compare",
            5,
            "s_movk_i32 s24, 0x92
             s_mov_b32 s25, 0xfff000
             s_mov_b32 s26, 0
             s_mov_b32 s27, 0
             v_mov_b32 v10, 0.5
             v_mov_b32 v5, 5.0
             v_mov_b32 v6, 6.0
             v_mov_b32 v7, 7.0
             image_sample_c_lz v4, v[10:12], s[16:23], s[24:27] dmask:0x1 dim:SQ_RSRC_IMG_2D",
            |at| {
                let passes = 0.5 <= shadow(at.y, at.x);
                [f32::from(u8::from(passes)), 5.0, 6.0, 7.0]
            },
        ),
        case(
            "gather",
            0,
            "v_mov_b32 v11, 0.5
             v_mov_b32 v12, 0.5
             image_gather4_lz v[4:7], v[11:12], s[16:23], s[24:27] dmask:0x8 dim:SQ_RSRC_IMG_2D",
            |_| [1.0, 2.0, 2.0, 1.0],
        ),
        case(
            "gather-offset",
            0,
            "v_mov_b32 v10, 0x0100
             v_mov_b32 v11, 0.5
             v_mov_b32 v12, 0.5
             image_gather4_lz_o v[4:7], v[10:12], s[16:23], s[24:27] dmask:0x4 dim:SQ_RSRC_IMG_2D",
            |_| [3.0, 3.0, 2.0, 2.0],
        ),
    ];
    let halves = case(
        "sample-half",
        0,
        "v_mov_b32 v6, 6.0
         v_mov_b32 v7, 7.0
         image_sample_lz v[20:21], v[11:12], s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_2D d16
         v_cvt_f32_f16 v4, v21
         v_lshrrev_b32 v21, 16, v21
         v_cvt_f32_f16 v5, v21",
        |at| [at.y as f32, at.x as f32, 6.0, 7.0],
    );
    cases.push(halves);
    cases.push(cubes());
    cases
}

fn cubes() -> Case {
    let directions: Vec<[f32; 3]> = (0..64_u32)
        .map(|thread| {
            let (face, s, t) = (thread % 6, thread / 6 % 2, thread / 12 % 2);
            let [s, t] = [s, t].map(|value| value as f32 - 0.5);
            match face {
                0 => [1.0, -t, -s],
                1 => [-1.0, -t, s],
                2 => [s, 1.0, t],
                3 => [s, -1.0, -t],
                4 => [s, -t, 1.0],
                _ => [-s, -t, -1.0],
            }
        })
        .collect();
    let input = directions
        .iter()
        .flat_map(|[x, y, z]| [*x, *y, *z, 0.0].map(f32::to_bits))
        .collect();
    let want = (0..64_u32)
        .flat_map(|thread| {
            texel(4, 0, thread % 6, thread / 12 % 2, thread / 6 % 2).map(Expected::float)
        })
        .collect();
    Case::new(
        "sample-cube",
        format!(
            "s_load_dwordx8 s[16:23], s[4:5], 0x60
             s_load_dwordx4 s[24:27], s[6:7], 0
             v_lshlrev_b32 v3, 4, v0
             global_load_dwordx3 v[4:6], v3, s[0:1]
             v_cubema_f32 v7, v4, v5, v6
             v_rcp_f32_e64 v7, |v7|
             v_cubesc_f32 v8, v4, v5, v6
             v_cubetc_f32 v9, v4, v5, v6
             v_cubeid_f32 v10, v4, v5, v6
             v_fma_f32 v8, v8, v7, 0x3fc00000
             v_fma_f32 v9, v9, v7, 0x3fc00000
             image_sample_lz v[4:7], v[8:10], s[16:23], s[24:27] dmask:0xf dim:SQ_RSRC_IMG_CUBE
             {STORE}"
        ),
        input,
        want,
    )
}

fn stores() -> Vec<Case> {
    const PLACE: &str = "
        v_and_b32 v8, 7, v0
        v_lshrrev_b32 v9, 3, v0
    ";
    vec![
        exact(
            "image-store",
            11,
            &format!(
                "{PLACE}
                 v_mul_u32_u24 v4, 3, v0
                 image_store v4, v[8:9], s[16:23] dmask:0x1 dim:SQ_RSRC_IMG_2D unorm glc
                 v_mov_b32 v5, 5
                 image_atomic_add v5, v[8:9], s[16:23] dmask:0x1 dim:SQ_RSRC_IMG_2D unorm glc
                 image_load v6, v[8:9], s[16:23] dmask:0x1 dim:SQ_RSRC_IMG_2D unorm glc
                 v_mul_u32_u24 v20, 3, v0
                 v_sub_nc_u32 v5, v5, v20
                 v_sub_nc_u32 v6, v6, v20
                 v_mov_b32 v4, 1
                 v_mov_b32 v7, v4"
            ),
            |_| [1, 0, 5, 1].map(Exact),
        ),
        exact(
            "image-atomic",
            11,
            &format!(
                "{PLACE}
                 v_mov_b32 v4, 9
                 image_store v4, v[8:9], s[16:23] dmask:0x1 dim:SQ_RSRC_IMG_2D unorm glc
                 v_mov_b32 v5, 9
                 image_atomic_inc v5, v[8:9], s[16:23] dmask:0x1 dim:SQ_RSRC_IMG_2D unorm glc
                 v_mov_b32 v6, 77
                 v_mov_b32 v7, 0
                 image_atomic_cmpswap v[6:7], v[8:9], s[16:23] dmask:0x3 dim:SQ_RSRC_IMG_2D unorm glc
                 image_load v7, v[8:9], s[16:23] dmask:0x1 dim:SQ_RSRC_IMG_2D unorm glc"
            ),
            |_| [9, 9, 0, 77].map(Exact),
        ),
        exact(
            "image-store-volume",
            13,
            &format!(
                "{PLACE}
                 v_mov_b32 v10, 3
                 v_cvt_f32_u32 v4, v0
                 image_store v4, v[8:10], s[16:23] dmask:0x1 dim:SQ_RSRC_IMG_3D unorm glc
                 image_load v5, v[8:10], s[16:23] dmask:0x1 dim:SQ_RSRC_IMG_3D unorm glc
                 v_sub_f32 v4, v5, v4
                 v_mov_b32 v5, 0
                 v_mov_b32 v6, 0
                 v_mov_b32 v7, 0"
            ),
            |_| [Exact(0); 4],
        ),
    ]
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let mut failures = Failures::default();
    for cases in [loads(), samples(), stores()] {
        failures.record(execute(lab, WaveSize::Wave32, &cases));
    }
    failures.finish()
}
