use anyhow::Result;
use shader_ir::WaveSize;

use super::vector::{INTEGERS, count_or_ones, field, rows};
use super::{Failures, Probe, Want, probe, scalar};
use crate::Lab;

const STATUS: &str = "s_cselect_b32 s27, 1, 0";

fn plain(code: &str, want: impl Fn(u32, u32) -> u32 + 'static) -> Probe {
    probe(code, move |[a, b, _]| Want::Word(want(a as u32, b as u32)))
}

fn flagged(code: &str, want: impl Fn(u32, u32) -> (u32, bool) + 'static) -> Probe {
    probe(format!("{code}\n{STATUS}"), move |[a, b, _]| {
        let (value, flag) = want(a as u32, b as u32);
        Want::Wide(u64::from(value) | u64::from(flag) << 32)
    })
}

fn nonzero(code: &str, want: impl Fn(u32, u32) -> u32 + 'static) -> Probe {
    flagged(code, move |a, b| {
        let value = want(a, b);
        (value, value != 0)
    })
}

fn wide(code: &str, want: impl Fn(u64, u64) -> u64 + 'static) -> Probe {
    probe(code, move |[a, b, _]| Want::Wide(want(a, b)))
}

fn wide_flag(code: &str, want: impl Fn(u64, u64) -> bool + 'static) -> Probe {
    probe(
        format!("{code}\ns_cselect_b32 s26, 1, 0"),
        move |[a, b, _]| Want::Word(u32::from(want(a, b))),
    )
}

const fn signed(value: u32) -> i32 {
    value as i32
}

fn arithmetic() -> Vec<Probe> {
    vec![
        plain("s_mov_b32 s26, s20", |a, _| a),
        plain("s_movk_i32 s26, -5", |_, _| -5_i32 as u32),
        plain("s_mov_b32 s26, 0x1234567", |_, _| 0x123_4567),
        flagged("s_add_u32 s26, s20, s22", u32::overflowing_add),
        flagged("s_sub_u32 s26, s20, s22", u32::overflowing_sub),
        flagged("s_add_i32 s26, s20, s22", |a, b| {
            let (value, flag) = signed(a).overflowing_add(signed(b));
            (value as u32, flag)
        }),
        flagged("s_sub_i32 s26, s20, s22", |a, b| {
            let (value, flag) = signed(a).overflowing_sub(signed(b));
            (value as u32, flag)
        }),
        wide(
            "s_add_u32 s26, s20, s22\ns_addc_u32 s27, s21, s23",
            u64::wrapping_add,
        ),
        wide(
            "s_sub_u32 s26, s20, s22\ns_subb_u32 s27, s21, s23",
            u64::wrapping_sub,
        ),
        wide_flag(
            "s_add_u32 s26, s20, s22\ns_addc_u32 s27, s21, s23",
            |a, b| a.checked_add(b).is_none(),
        ),
        wide_flag(
            "s_sub_u32 s26, s20, s22\ns_subb_u32 s27, s21, s23",
            |a, b| a < b,
        ),
        flagged("s_min_i32 s26, s20, s22", |a, b| {
            (signed(a).min(signed(b)) as u32, signed(a) < signed(b))
        }),
        flagged("s_max_u32 s26, s20, s22", |a, b| (a.max(b), a >= b)),
        flagged("s_min_u32 s26, s20, s22", |a, b| (a.min(b), a < b)),
        plain("s_mul_i32 s26, s20, s22", u32::wrapping_mul),
        plain("s_mul_hi_u32 s26, s20, s22", |a, b| {
            ((u64::from(a) * u64::from(b)) >> 32) as u32
        }),
        plain("s_mul_hi_i32 s26, s20, s22", |a, b| {
            ((i64::from(signed(a)) * i64::from(signed(b))) >> 32) as u32
        }),
        nonzero("s_absdiff_i32 s26, s20, s22", |a, b| {
            signed(signed(a).wrapping_sub(signed(b)) as u32).wrapping_abs() as u32
        }),
        nonzero("s_abs_i32 s26, s20", |a, _| signed(a).wrapping_abs() as u32),
        flagged("s_lshl1_add_u32 s26, s20, s22", |a, b| {
            let value = (u64::from(a) << 1) + u64::from(b);
            (value as u32, value >> 32 != 0)
        }),
        flagged("s_lshl4_add_u32 s26, s20, s22", |a, b| {
            let value = (u64::from(a) << 4) + u64::from(b);
            (value as u32, value >> 32 != 0)
        }),
        plain("s_mov_b32 s26, s20\ns_mulk_i32 s26, -3", |a, _| {
            a.wrapping_mul(-3_i32 as u32)
        }),
        flagged("s_mov_b32 s26, s20\ns_addk_i32 s26, 0x7fff", |a, _| {
            let (value, flag) = signed(a).overflowing_add(0x7fff);
            (value as u32, flag)
        }),
        plain("s_sext_i32_i8 s26, s20", |a, _| a as u8 as i8 as u32),
        plain("s_sext_i32_i16 s26, s20", |a, _| a as u16 as i16 as u32),
        plain("s_pack_ll_b32_b16 s26, s20, s22", |a, b| {
            a & 0xffff | b << 16
        }),
        plain("s_pack_lh_b32_b16 s26, s20, s22", |a, b| {
            a & 0xffff | b & 0xffff_0000
        }),
        plain("s_pack_hh_b32_b16 s26, s20, s22", |a, b| {
            a >> 16 | b & 0xffff_0000
        }),
    ]
}

fn bits() -> Vec<Probe> {
    vec![
        nonzero("s_and_b32 s26, s20, s22", |a, b| a & b),
        nonzero("s_or_b32 s26, s20, s22", |a, b| a | b),
        nonzero("s_xor_b32 s26, s20, s22", |a, b| a ^ b),
        nonzero("s_andn2_b32 s26, s20, s22", |a, b| a & !b),
        nonzero("s_orn2_b32 s26, s20, s22", |a, b| a | !b),
        nonzero("s_nand_b32 s26, s20, s22", |a, b| !(a & b)),
        nonzero("s_nor_b32 s26, s20, s22", |a, b| !(a | b)),
        nonzero("s_xnor_b32 s26, s20, s22", |a, b| !(a ^ b)),
        nonzero("s_not_b32 s26, s20", |a, _| !a),
        wide("s_and_b64 s[26:27], s[20:21], s[22:23]", |a, b| a & b),
        wide("s_orn2_b64 s[26:27], s[20:21], s[22:23]", |a, b| a | !b),
        wide("s_xor_b64 s[26:27], s[20:21], -1", |a, _| !a),
        wide_flag("s_and_b64 s[28:29], s[20:21], s[22:23]", |a, b| a & b != 0),
        wide_flag("s_xnor_b64 s[28:29], s[20:21], s[22:23]", |a, b| a != !b),
        nonzero("s_lshl_b32 s26, s20, s22", |a, b| a << (b & 31)),
        nonzero("s_lshr_b32 s26, s20, s22", |a, b| a >> (b & 31)),
        nonzero("s_ashr_i32 s26, s20, s22", |a, b| {
            (signed(a) >> (b & 31)) as u32
        }),
        wide("s_lshl_b64 s[26:27], s[20:21], s22", |a, b| a << (b & 63)),
        wide("s_lshr_b64 s[26:27], s[20:21], s22", |a, b| a >> (b & 63)),
        wide("s_ashr_i64 s[26:27], s[20:21], s22", |a, b| {
            ((a as i64) >> (b & 63)) as u64
        }),
        wide_flag("s_lshl_b64 s[28:29], s[20:21], s22", |a, b| {
            a << (b & 63) != 0
        }),
        plain("s_bfm_b32 s26, s20, s22", |a, b| {
            ((1_u32 << (a & 31)) - 1) << (b & 31)
        }),
        wide("s_bfm_b64 s[26:27], s20, s22", |a, b| {
            ((1_u64 << (a & 63)) - 1) << (b & 63)
        }),
        nonzero("s_bfe_u32 s26, s20, s22", |a, b| scalar_field(a, b, false)),
        nonzero("s_bfe_i32 s26, s20, s22", |a, b| scalar_field(a, b, true)),
        nonzero("s_bfe_u32 s26, s20, 0x80004", |a, _| a >> 4 & 0xff),
        wide("s_bfe_u64 s[26:27], s[20:21], s22", |a, b| {
            wide_field(a, b as u32, false)
        }),
        wide("s_bfe_i64 s[26:27], s[20:21], s22", |a, b| {
            wide_field(a, b as u32, true)
        }),
        wide("s_bfe_u64 s[26:27], s[20:21], 0x240010", |a, _| {
            a >> 16 & 0xf_ffff_ffff
        }),
        plain("s_brev_b32 s26, s20", |a, _| a.reverse_bits()),
        wide("s_brev_b64 s[26:27], s[20:21]", |a, _| a.reverse_bits()),
        nonzero("s_bcnt1_i32_b32 s26, s20", |a, _| a.count_ones()),
        nonzero("s_bcnt0_i32_b32 s26, s20", |a, _| a.count_zeros()),
        wide("s_bcnt1_i32_b64 s26, s[20:21]", |a, _| {
            a.count_ones().into()
        }),
        wide("s_bcnt0_i32_b64 s26, s[20:21]", |a, _| {
            a.count_zeros().into()
        }),
        plain("s_ff1_i32_b32 s26, s20", |a, _| {
            count_or_ones(a, u32::trailing_zeros)
        }),
        plain("s_ff0_i32_b32 s26, s20", |a, _| {
            count_or_ones(!a, u32::trailing_zeros)
        }),
        wide("s_ff1_i32_b64 s26, s[20:21]", |a, _| first(a)),
        wide("s_ff0_i32_b64 s26, s[20:21]", |a, _| first(!a)),
        plain("s_flbit_i32_b32 s26, s20", |a, _| {
            count_or_ones(a, u32::leading_zeros)
        }),
        wide("s_flbit_i32_b64 s26, s[20:21]", |a, _| last(a)),
        plain("s_flbit_i32 s26, s20", |a, _| {
            let folded = if signed(a) < 0 { !a } else { a };
            count_or_ones(folded, u32::leading_zeros)
        }),
        wide("s_flbit_i32_i64 s26, s[20:21]", |a, _| {
            last(if (a as i64) < 0 { !a } else { a })
        }),
        plain("s_mov_b32 s26, s20\ns_bitset1_b32 s26, s22", |a, b| {
            a | 1 << (b & 31)
        }),
        plain("s_mov_b32 s26, s20\ns_bitset0_b32 s26, s22", |a, b| {
            a & !(1 << (b & 31))
        }),
        wide(
            "s_mov_b64 s[26:27], s[20:21]\ns_bitset1_b64 s[26:27], s22",
            |a, b| a | 1 << (b & 63),
        ),
    ]
}

fn scalar_field(value: u32, control: u32, extend: bool) -> u32 {
    let width = control >> 16 & 0x7f;
    if width >= 32 {
        let offset = control & 31;
        return if extend {
            (signed(value) >> offset) as u32
        } else {
            value >> offset
        };
    }
    field(value, control, width, extend)
}

fn wide_field(value: u64, control: u32, extend: bool) -> u64 {
    let (offset, width) = (control & 63, control >> 16 & 0x7f);
    if width == 0 {
        return 0;
    }
    let shifted = if extend {
        ((value as i64) >> offset) as u64
    } else {
        value >> offset
    };
    if width + offset >= 64 {
        return shifted;
    }
    let left = 64 - width;
    if extend {
        ((shifted << left) as i64 >> left) as u64
    } else {
        shifted << left >> left
    }
}

fn first(value: u64) -> u64 {
    if value == 0 {
        u32::MAX.into()
    } else {
        value.trailing_zeros().into()
    }
}

fn last(value: u64) -> u64 {
    if value == 0 {
        u32::MAX.into()
    } else {
        value.leading_zeros().into()
    }
}

fn comparisons() -> Vec<Probe> {
    type Test = fn(i64, i64) -> bool;
    let relations: [(&str, Test); 6] = [
        ("eq", |a, b| a == b),
        ("lg", |a, b| a != b),
        ("gt", |a, b| a > b),
        ("ge", |a, b| a >= b),
        ("lt", |a, b| a < b),
        ("le", |a, b| a <= b),
    ];
    let mut probes = Vec::new();
    for (name, test) in relations {
        for ty in ["i32", "u32"] {
            let read = move |value: u32| {
                if ty == "i32" {
                    i64::from(signed(value))
                } else {
                    i64::from(value)
                }
            };
            probes.push(plain(
                &format!("s_cmp_{name}_{ty} s20, s22\ns_cselect_b32 s26, 7, 9"),
                move |a, b| if test(read(a), read(b)) { 7 } else { 9 },
            ));
            probes.push(plain(
                &format!("s_cmpk_{name}_{ty} s20, 0x10\ns_cselect_b32 s26, 7, 9"),
                move |a, _| if test(read(a), 16) { 7 } else { 9 },
            ));
        }
    }
    probes.extend([
        wide_flag("s_cmp_eq_u64 s[20:21], s[22:23]", |a, b| a == b),
        wide_flag("s_cmp_lg_u64 s[20:21], s[22:23]", |a, b| a != b),
        wide_flag("s_cmp_lg_u64 s[20:21], 0", |a, _| a != 0),
        wide_flag("s_bitcmp1_b32 s20, s22", |a, b| a >> (b & 31) & 1 != 0),
        wide_flag("s_bitcmp0_b32 s20, s22", |a, b| a >> (b & 31) & 1 == 0),
        wide_flag("s_bitcmp1_b64 s[20:21], s22", |a, b| a >> (b & 63) & 1 != 0),
        plain(
            "s_mov_b32 s26, s22\ns_cmp_gt_u32 s20, s22\ns_cmov_b32 s26, s20",
            u32::max,
        ),
        wide(
            "s_cmp_gt_u32 s20, 5\ns_cselect_b64 s[26:27], s[20:21], s[22:23]",
            |a, b| if a as u32 > 5 { a } else { b },
        ),
        wide(
            "s_mov_b64 s[26:27], s[22:23]\ns_cmp_gt_u32 s20, 5\ns_cmov_b64 s[26:27], s[20:21]",
            |a, b| if a as u32 > 5 { a } else { b },
        ),
        plain(
            "s_mov_b32 s26, 3\ns_cmp_gt_u32 s20, 5\ns_cmovk_i32 s26, -4",
            |a, _| if a > 5 { -4_i32 as u32 } else { 3 },
        ),
        plain("s_mov_b32 m0, s20\ns_mov_b32 s26, m0", |a, _| a),
        plain(
            "s_mov_b32 vcc_lo, s20\ns_mov_b32 vcc_hi, s22\ns_add_u32 s26, vcc_lo, vcc_hi",
            u32::wrapping_add,
        ),
    ]);
    probes
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let rows = rows(&INTEGERS);
    let mut probes = arithmetic();
    probes.extend(bits());
    probes.extend(comparisons());
    let mut failures = Failures::default();
    for wave in [WaveSize::Wave32, WaveSize::Wave64] {
        failures.record(scalar(lab, &probes, &rows, wave));
    }
    failures.finish()
}
