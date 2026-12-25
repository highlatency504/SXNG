use anyhow::Result;
use shader_ir::WaveSize;

use super::super::Expected::Exact;
use super::{Case, Failures, execute};
use crate::Lab;

const LOAD: &str = "
v_lshlrev_b32 v3, 2, v0
global_load_dword v4, v3, s[0:1]
";
const STORE: &str = "global_store_dword v3, v5, s[2:3]\n";

fn values() -> Vec<u32> {
    (0..64_u32)
        .map(|index| index.wrapping_mul(0x9e37_79b9) >> 25)
        .collect()
}

fn case(name: &'static str, body: &str, want: impl Fn(u32, u32) -> u32) -> Case {
    let input = values();
    let want = (0_u32..)
        .zip(&input)
        .map(|(thread, &value)| Exact(want(thread, value)))
        .collect();
    Case::new(name, format!("{LOAD}{body}\n{STORE}"), input, want)
}

fn collatz(mut value: u32) -> u32 {
    let mut steps = 0;
    while value > 1 {
        value = if value & 1 == 0 {
            value / 2
        } else {
            value * 3 + 1
        };
        steps += 1;
    }
    steps
}

fn nested(value: u32) -> u32 {
    let mut total = 0;
    for outer in 0..5 {
        for inner in 0..value % 7 {
            if inner == 4 && outer & 1 == 1 {
                break;
            }
            total += outer * inner + 1;
        }
        if total > value {
            break;
        }
    }
    total
}

fn structured() -> Vec<Case> {
    vec![
        case(
            "flow-select",
            "v_cmp_gt_u32_e32 $vcc, 50, v4
             s_and_saveexec_$b $m30, $vcc
             s_xor_$b $m30, $exec, $m30
             s_cbranch_execz 1f
             v_add_nc_u32 v5, 100, v4
             1:
             s_or_saveexec_$b $m30, $m30
             s_xor_$b $exec, $exec, $m30
             s_cbranch_execz 2f
             v_mul_lo_u32 v5, v4, 3
             2:
             s_or_$b $exec, $exec, $m30",
            |_, value| if value < 50 { value + 100 } else { value * 3 },
        ),
        case(
            "flow-loop",
            "v_mov_b32 v5, 0
             s_mov_$b $m30, 0
             1:
             v_cmp_ge_u32_e32 $vcc, 1, v4
             s_or_$b $m30, $vcc, $m30
             s_andn2_$b $exec, $exec, $m30
             s_cbranch_execz 2f
             v_and_b32 v6, 1, v4
             v_lshrrev_b32 v7, 1, v4
             v_mad_u32_u24 v8, v4, 3, 1
             v_cmp_eq_u32_e32 $vcc, 1, v6
             v_cndmask_b32_e32 v4, v7, v8, $vcc
             v_add_nc_u32 v5, 1, v5
             s_branch 1b
             2:
             s_or_$b $exec, $exec, $m30",
            |_, value| collatz(value),
        ),
        case(
            "flow-nested",
            "v_mov_b32 v5, 0
             v_mul_hi_u32 v9, v4, 0x24924925
             v_mul_u32_u24 v9, v9, 7
             v_sub_nc_u32 v9, v4, v9
             s_mov_b32 s20, 0
             s_mov_$b $m40, $exec
             1:
             v_mov_b32 v10, 0
             s_mov_$b $m42, $exec
             2:
             v_cmp_lt_u32_e32 $vcc, v10, v9
             s_and_$b $exec, $exec, $vcc
             s_cbranch_execz 3f
             s_and_b32 s21, s20, 1
             s_cmp_eq_u32 s21, 1
             s_cselect_$b $m44, -1, 0
             v_cmp_eq_u32_e64 $m46, 4, v10
             s_and_$b $m44, $m44, $m46
             s_andn2_$b $exec, $exec, $m44
             s_cbranch_execz 3f
             v_mul_u32_u24 v11, s20, v10
             v_add3_u32 v5, v5, v11, 1
             v_add_nc_u32 v10, 1, v10
             s_branch 2b
             3:
             s_mov_$b $exec, $m42
             v_cmp_le_u32_e32 $vcc, v5, v4
             s_and_$b $exec, $exec, $vcc
             s_cbranch_execz 4f
             s_add_u32 s20, s20, 1
             s_cmp_lt_u32 s20, 5
             s_cbranch_scc1 1b
             4:
             s_mov_$b $exec, $m40",
            |_, value| nested(value),
        ),
        case(
            "flow-uniform",
            "s_mov_b32 s20, 0
             s_mov_b32 s21, 1
             v_mov_b32 v5, v4
             1:
             s_mul_i32 s21, s21, 3
             s_add_u32 s20, s20, 1
             v_add_nc_u32 v5, s21, v5
             s_cmp_lg_u32 s20, 6
             s_cbranch_scc1 1b
             s_bitcmp1_b32 s21, 0
             s_cbranch_scc0 2f
             v_add_nc_u32 v5, 0x1000, v5
             2:",
            |_, value| value + 1092 + 0x1000,
        ),
        case(
            "flow-mask-join",
            "v_cmp_lt_u32_e64 $m30, 20, v4
             v_cmp_lt_u32_e64 $m32, 90, v4
             v_mov_b32 v5, 1
             s_cmp_eq_u32 s10, 7
             s_cbranch_scc1 1f
             s_andn2_$b $m34, $m30, $m32
             s_branch 2f
             1:
             s_orn2_$b $m34, $m32, $m30
             2:
             v_cndmask_b32_e64 v5, 3, 8, $m34",
            |_, value| if value > 20 && value <= 90 { 8 } else { 3 },
        ),
        case(
            "flow-early-end",
            "v_mov_b32 v5, v0
             v_cmp_gt_u32_e32 $vcc, 32, v0
             s_and_saveexec_$b $m30, $vcc
             global_store_dword v3, v5, s[2:3]
             s_andn2_$b $exec, $m30, $exec
             s_cbranch_execnz 1f
             s_endpgm
             1:
             v_add_nc_u32 v5, 1000, v0",
            |thread, _| if thread < 32 { thread } else { thread + 1000 },
        ),
        case(
            "flow-vcc",
            "v_mov_b32 v5, 5
             v_cmp_gt_u32_e32 $vcc, 0, v4
             s_cbranch_vccz 1f
             v_mov_b32 v5, 6
             1:
             v_cmp_le_u32_e32 $vcc, 0, v4
             s_cbranch_vccnz 2f
             v_mov_b32 v5, 7
             2:",
            |_, _| 5,
        ),
        case(
            "flow-compare-exec",
            "v_mov_b32 v5, 1
             s_mov_$b $m30, $exec
             v_cmpx_lt_u32_e32 30, v4
             v_mov_b32 v5, 2
             v_cmpx_lt_u32_e32 60, v4
             v_mov_b32 v5, v4
             s_mov_$b $exec, $m30",
            |_, value| match value {
                61.. => value,
                31.. => 2,
                _ => 1,
            },
        ),
        case(
            "flow-switch",
            "v_and_b32 v6, 3, v4
             v_mov_b32 v5, 0
             s_mov_$b $m40, $exec
             v_cmp_eq_u32_e32 $vcc, 0, v6
             s_and_saveexec_$b $m30, $vcc
             v_mov_b32 v5, 10
             s_andn2_$b $exec, $m30, $exec
             v_cmp_eq_u32_e32 $vcc, 1, v6
             s_and_saveexec_$b $m30, $vcc
             v_mov_b32 v5, 21
             s_andn2_$b $exec, $m30, $exec
             v_cmp_eq_u32_e32 $vcc, 2, v6
             s_and_saveexec_$b $m30, $vcc
             v_mov_b32 v5, 32
             s_andn2_$b $exec, $m30, $exec
             v_add_nc_u32 v5, 40, v4
             s_mov_$b $exec, $m40",
            |_, value| match value & 3 {
                0 => 10,
                1 => 21,
                2 => 32,
                _ => value + 40,
            },
        ),
    ]
}

fn logic() -> Vec<Case> {
    type Combine = fn(bool, bool) -> bool;
    let operations: [(&'static str, &str, Combine); 8] = [
        ("mask-and", "and", |a, b| a && b),
        ("mask-or", "or", |a, b| a || b),
        ("mask-xor", "xor", |a, b| a != b),
        ("mask-andn2", "andn2", |a, b| a && !b),
        ("mask-orn2", "orn2", |a, b| a || !b),
        ("mask-nand", "nand", |a, b| !(a && b)),
        ("mask-nor", "nor", |a, b| !(a || b)),
        ("mask-xnor", "xnor", |a, b| a == b),
    ];
    operations
        .into_iter()
        .map(|(name, operation, combine)| {
            let body = format!(
                "v_cmp_lt_u32_e64 $m30, 40, v4
                 v_and_b32 v6, 1, v4
                 v_cmp_eq_u32_e64 $m32, 1, v6
                 s_{operation}_$b $m34, $m30, $m32
                 v_cndmask_b32_e64 v5, 0, 1, $m34
                 s_mov_$b $m40, $exec
                 s_mov_$b $exec, $m32
                 s_{operation}_saveexec_$b $m36, $m30
                 v_or_b32 v5, 2, v5
                 s_mov_$b $exec, $m40
                 v_cndmask_b32_e64 v6, 0, 4, $m36
                 v_or_b32 v5, v5, v6"
            );
            case(name, &body, move |_, value| {
                let (a, b) = (value > 40, value & 1 == 1);
                u32::from(combine(a, b)) | u32::from(combine(a, b)) << 1 | u32::from(b) << 2
            })
        })
        .collect()
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let mut cases = structured();
    cases.extend(logic());
    let mut failures = Failures::default();
    for wave in [WaveSize::Wave32, WaveSize::Wave64] {
        failures.record(execute(lab, wave, &cases));
    }
    failures.finish()
}
