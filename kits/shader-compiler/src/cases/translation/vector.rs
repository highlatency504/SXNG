use anyhow::Result;
use shader_ir::WaveSize;

use super::{Failures, Probe, Want, half, probe, to_half, vector};
use crate::Lab;

const LOOSE: f32 = 1.0e-6;
const NARROWED: f32 = 1.0e-3;

pub const INTEGERS: [u64; 14] = [
    0,
    1,
    0xffff_ffff_ffff_ffff,
    0x0000_0001_8000_0000,
    0x7fff_ffff_7fff_ffff,
    0x8000_0000_0000_0000,
    0x1234_5678_9abc_def0,
    0x0001_0002_ffff_0001,
    0x0000_0007_0000_0010,
    0x00ff_00ff_00ff_00ff,
    0x0000_0004_8000_7fff,
    0xdead_beef_0000_8000,
    0x0000_001f_0000_0021,
    0x5555_5555_0101_0408,
];

const REALS: [f32; 17] = [
    0.0,
    -0.0,
    1.0,
    -1.5,
    2.5,
    0.333_333_34,
    1024.75,
    -65504.0,
    1.0e20,
    -1.0e-20,
    3.0e9,
    -3.0e9,
    0.49999997,
    -0.5,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NAN,
];

const HALVES: [u64; 12] = [
    0x3c00_0000,
    0xbc00_3c00,
    0x0001_8000,
    0x7bff_4200,
    0xfbff_3555,
    0x7c00_7e00,
    0xfc00_0400,
    0x4248_c248,
    0x5640_3800,
    0x03ff_b800,
    0x7fff_8001,
    0x0010_ffe0,
];

const DOUBLES: [f64; 11] = [
    0.0,
    -0.0,
    1.0,
    -2.5,
    0.1,
    1.0e300,
    -4.5e9,
    3.0e9,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NAN,
];

pub fn rows(values: &[u64]) -> Vec<[u64; 3]> {
    let count = values.len();
    let mut rows = Vec::with_capacity(count * count);
    for (first, &a) in values.iter().enumerate() {
        for (second, &b) in values.iter().enumerate() {
            rows.push([a, b, values[(first * 5 + second * 3 + 1) % count]]);
        }
    }
    rows
}

fn real(bits: u64) -> f32 {
    f32::from_bits(bits as u32)
}

fn double(bits: u64) -> f64 {
    f64::from_bits(bits)
}

fn close(value: f32) -> Want {
    Want::Float(value, LOOSE)
}

fn words(code: &str, want: impl Fn(u32, u32, u32) -> u32 + 'static) -> Probe {
    probe(code, move |[a, b, c]| {
        Want::Word(want(a as u32, b as u32, c as u32))
    })
}

fn wides(code: &str, want: impl Fn(u64, u64, u64) -> u64 + 'static) -> Probe {
    probe(code, move |[a, b, c]| Want::Wide(want(a, b, c)))
}

fn reals(code: &str, want: impl Fn(f32, f32, f32) -> f32 + 'static) -> Probe {
    probe(code, move |[a, b, c]| {
        close(want(real(a), real(b), real(c)))
    })
}

fn fused(code: &str, operands: fn(f32, f32, f32) -> [f32; 3]) -> Probe {
    probe(code, move |[a, b, c]| {
        let [a, b, c] = operands(real(a), real(b), real(c));
        let value = a.mul_add(b, c);
        let cancelled = value.abs() < (a * b).abs().max(c.abs()) * 1.0e-3;
        if value.is_finite() && cancelled {
            Want::Any
        } else {
            close(value)
        }
    })
}

fn doubles(code: &str, want: impl Fn(f64, f64, f64) -> f64 + 'static) -> Probe {
    probe(code, move |[a, b, c]| {
        Want::Double(want(double(a), double(b), double(c)), 1.0e-14)
    })
}

fn low_halves(code: &str, want: impl Fn(f64, f64, f64) -> f64 + 'static) -> Probe {
    probe(
        format!("v_mov_b32 v20, 0x5a5a0000\n{code}"),
        move |[a, b, c]| {
            let value = want(half(a as u32), half(b as u32), half(c as u32));
            Want::Half(0x5a5a_0000 | to_half(value), 2.0e-3)
        },
    )
}

fn pairs(code: &str, want: impl Fn(u32, u32, u32) -> u32 + 'static) -> Probe {
    words(code, move |a, b, c| {
        let part = |at: u32| want(a >> at & 0xffff, b >> at & 0xffff, c >> at & 0xffff) & 0xffff;
        part(0) | part(16) << 16
    })
}

const fn signed(value: u32) -> i32 {
    value as i32
}

const fn short(value: u32) -> i32 {
    value as u16 as i16 as i32
}

fn sign24(value: u32) -> i32 {
    signed(value << 8) >> 8
}

pub fn field(value: u32, offset: u32, width: u32, extend: bool) -> u32 {
    let (offset, width) = (offset & 31, width & 31);
    if width == 0 {
        return 0;
    }
    let shifted = if extend {
        (signed(value) >> offset) as u32
    } else {
        value >> offset
    };
    if width + offset >= 32 {
        return shifted;
    }
    let left = 32 - width;
    if extend {
        (signed(shifted << left) >> left) as u32
    } else {
        shifted << left >> left
    }
}

pub fn count_or_ones(value: u32, count: impl Fn(u32) -> u32) -> u32 {
    if value == 0 { u32::MAX } else { count(value) }
}

fn median(a: i64, b: i64, c: i64) -> i64 {
    let mut values = [a, b, c];
    values.sort_unstable();
    values[1]
}

fn integers() -> Vec<Probe> {
    let mut probes = vec![
        words("v_mov_b32 v20, v4", |a, _, _| a),
        words("v_mov_b32 v20, 0x12345678", |_, _, _| 0x1234_5678),
        words("v_mov_b32 v20, -7", |_, _, _| -7_i32 as u32),
        words("v_not_b32 v20, v4", |a, _, _| !a),
        words("v_bfrev_b32 v20, v4", |a, _, _| a.reverse_bits()),
        words("v_ffbh_u32 v20, v4", |a, _, _| {
            count_or_ones(a, u32::leading_zeros)
        }),
        words("v_ffbl_b32 v20, v4", |a, _, _| {
            count_or_ones(a, u32::trailing_zeros)
        }),
        words("v_ffbh_i32 v20, v4", |a, _, _| {
            let folded = if signed(a) < 0 { !a } else { a };
            count_or_ones(folded, u32::leading_zeros)
        }),
        words("v_add_nc_u32 v20, v4, v6", |a, b, _| a.wrapping_add(b)),
        words("v_sub_nc_u32 v20, v4, v6", |a, b, _| a.wrapping_sub(b)),
        words("v_subrev_nc_u32 v20, v4, v6", |a, b, _| b.wrapping_sub(a)),
        words("v_and_b32 v20, v4, v6", |a, b, _| a & b),
        words("v_or_b32 v20, v4, v6", |a, b, _| a | b),
        words("v_xor_b32 v20, v4, v6", |a, b, _| a ^ b),
        words("v_xnor_b32 v20, v4, v6", |a, b, _| !(a ^ b)),
        words("v_lshlrev_b32 v20, v4, v6", |a, b, _| b << (a & 31)),
        words("v_lshrrev_b32 v20, v4, v6", |a, b, _| b >> (a & 31)),
        words("v_ashrrev_i32 v20, v4, v6", |a, b, _| {
            (signed(b) >> (a & 31)) as u32
        }),
        words("v_min_i32 v20, v4, v6", |a, b, _| {
            signed(a).min(signed(b)) as u32
        }),
        words("v_max_i32 v20, v4, v6", |a, b, _| {
            signed(a).max(signed(b)) as u32
        }),
        words("v_min_u32 v20, v4, v6", |a, b, _| a.min(b)),
        words("v_max_u32 v20, v4, v6", |a, b, _| a.max(b)),
        words("v_mul_i32_i24 v20, v4, v6", |a, b, _| {
            sign24(a).wrapping_mul(sign24(b)) as u32
        }),
        words("v_mul_u32_u24 v20, v4, v6", |a, b, _| {
            (a & 0xff_ffff).wrapping_mul(b & 0xff_ffff)
        }),
        words("v_mul_hi_u32_u24 v20, v4, v6", |a, b, _| {
            ((u64::from(a & 0xff_ffff) * u64::from(b & 0xff_ffff)) >> 32) as u32
        }),
        words("v_mul_hi_i32_i24 v20, v4, v6", |a, b, _| {
            ((i64::from(sign24(a)) * i64::from(sign24(b))) >> 32) as u32
        }),
        words("v_mul_lo_u32 v20, v4, v6", |a, b, _| a.wrapping_mul(b)),
        words("v_mul_hi_u32 v20, v4, v6", |a, b, _| {
            ((u64::from(a) * u64::from(b)) >> 32) as u32
        }),
        words("v_mul_hi_i32 v20, v4, v6", |a, b, _| {
            ((i64::from(signed(a)) * i64::from(signed(b))) >> 32) as u32
        }),
        words("v_mad_i32_i24 v20, v4, v6, v8", |a, b, c| {
            (sign24(a).wrapping_mul(sign24(b)) as u32).wrapping_add(c)
        }),
        words("v_mad_u32_u24 v20, v4, v6, v8", |a, b, c| {
            (a & 0xff_ffff).wrapping_mul(b & 0xff_ffff).wrapping_add(c)
        }),
        words("v_mad_u32_u16 v20, v4, v6, v8", |a, b, c| {
            (a & 0xffff).wrapping_mul(b & 0xffff).wrapping_add(c)
        }),
        words("v_mad_i32_i16 v20, v4, v6, v8", |a, b, c| {
            (short(a).wrapping_mul(short(b)) as u32).wrapping_add(c)
        }),
        words(
            "v_mad_i32_i16 v20, v4, v6, v8 op_sel:[1,0,0,0]",
            |a, b, c| (short(a >> 16).wrapping_mul(short(b)) as u32).wrapping_add(c),
        ),
        words("v_bfe_u32 v20, v4, v6, v8", |a, b, c| field(a, b, c, false)),
        words("v_bfe_i32 v20, v4, v6, v8", |a, b, c| field(a, b, c, true)),
        words("v_bfe_u32 v20, v4, 4, 9", |a, _, _| field(a, 4, 9, false)),
        words("v_bfi_b32 v20, v4, v6, v8", |a, b, c| a & b | !a & c),
        words("v_bfm_b32 v20, v4, v6", |a, b, _| {
            ((1_u32 << (a & 31)) - 1) << (b & 31)
        }),
        words("v_bcnt_u32_b32 v20, v4, v6", |a, b, _| {
            a.count_ones().wrapping_add(b)
        }),
        words("v_alignbit_b32 v20, v4, v6, v8", |a, b, c| {
            ((u64::from(a) << 32 | u64::from(b)) >> (c & 31)) as u32
        }),
        words("v_alignbyte_b32 v20, v4, v6, v8", |a, b, c| {
            ((u64::from(a) << 32 | u64::from(b)) >> ((c & 3) * 8)) as u32
        }),
        words("v_xor3_b32 v20, v4, v6, v8", |a, b, c| a ^ b ^ c),
        words("v_or3_b32 v20, v4, v6, v8", |a, b, c| a | b | c),
        words("v_and_or_b32 v20, v4, v6, v8", |a, b, c| a & b | c),
        words("v_add3_u32 v20, v4, v6, v8", |a, b, c| {
            a.wrapping_add(b).wrapping_add(c)
        }),
        words("v_xad_u32 v20, v4, v6, v8", |a, b, c| {
            (a ^ b).wrapping_add(c)
        }),
        words("v_lshl_add_u32 v20, v4, v6, v8", |a, b, c| {
            (a << (b & 31)).wrapping_add(c)
        }),
        words("v_lshl_or_b32 v20, v4, v6, v8", |a, b, c| a << (b & 31) | c),
        words("v_add_lshl_u32 v20, v4, v6, v8", |a, b, c| {
            a.wrapping_add(b) << (c & 31)
        }),
        words("v_sad_u32 v20, v4, v6, v8", |a, b, c| {
            a.abs_diff(b).wrapping_add(c)
        }),
        words("v_min3_i32 v20, v4, v6, v8", |a, b, c| {
            signed(a).min(signed(b)).min(signed(c)) as u32
        }),
        words("v_max3_u32 v20, v4, v6, v8", |a, b, c| a.max(b).max(c)),
        words("v_med3_i32 v20, v4, v6, v8", |a, b, c| {
            median(signed(a).into(), signed(b).into(), signed(c).into()) as u32
        }),
        words("v_med3_u32 v20, v4, v6, v8", |a, b, c| {
            median(a.into(), b.into(), c.into()) as u32
        }),
        words("v_add_nc_u32_e64 v20, v4, v6 clamp", |a, b, _| {
            a.saturating_add(b)
        }),
        words("v_sub_nc_u32_e64 v20, v4, v6 clamp", |a, b, _| {
            a.saturating_sub(b)
        }),
        words("v_add_nc_i32 v20, v4, v6 clamp", |a, b, _| {
            signed(a).saturating_add(signed(b)) as u32
        }),
        words("v_sub_nc_i32 v20, v4, v6 clamp", |a, b, _| {
            signed(a).saturating_sub(signed(b)) as u32
        }),
        words("v_perm_b32 v20, v4, v6, 0x0d0c0702", |a, b, _| {
            0xff00_0000 | (a >> 24) << 8 | b >> 16 & 0xff
        }),
        words(
            "v_mov_b32 v20, v4\nv_mov_b32 v21, v6\nv_swap_b32 v20, v21",
            |_, b, _| b,
        ),
        probe(
            "v_mov_b32 v20, v4\nv_mov_b32 v21, v6\nv_swap_b32 v20, v21",
            |[a, b, _]| Want::Wide(a << 32 | b & 0xffff_ffff),
        ),
        wides("v_lshlrev_b64 v[20:21], v4, v[6:7]", |a, b, _| {
            b << (a & 63)
        }),
        wides("v_lshrrev_b64 v[20:21], v4, v[6:7]", |a, b, _| {
            b >> (a & 63)
        }),
        wides("v_ashrrev_i64 v[20:21], v4, v[6:7]", |a, b, _| {
            ((b as i64) >> (a & 63)) as u64
        }),
        wides(
            "v_add_co_u32 v20, $vcc, v4, v6\nv_add_co_ci_u32_e32 v21, $vcc, v5, v7, $vcc",
            |a, b, _| a.wrapping_add(b),
        ),
        wides(
            "v_sub_co_u32 v20, $m30, v4, v6\nv_sub_co_ci_u32_e64 v21, $m30, v5, v7, $m30",
            |a, b, _| a.wrapping_sub(b),
        ),
        wides(
            "v_subrev_co_u32 v20, $vcc, v4, v6\nv_subrev_co_ci_u32_e32 v21, $vcc, v5, v7, $vcc",
            |a, b, _| b.wrapping_sub(a),
        ),
        wides("v_mad_u64_u32 v[20:21], $vcc, v4, v6, v[8:9]", |a, b, c| {
            ((a & 0xffff_ffff) * (b & 0xffff_ffff)).wrapping_add(c)
        }),
        wides("v_mad_i64_i32 v[20:21], $vcc, v4, v6, v[8:9]", |a, b, c| {
            (i64::from(a as i32) * i64::from(b as i32)).wrapping_add(c as i64) as u64
        }),
        words("v_cvt_pk_u16_u32 v20, v4, v6", |a, b, _| {
            a.min(0xffff) | b.min(0xffff) << 16
        }),
        words("v_cvt_pk_i16_i32 v20, v4, v6", |a, b, _| {
            let narrow = |value| signed(value).clamp(-32768, 32767) as u32 & 0xffff;
            narrow(a) | narrow(b) << 16
        }),
    ];
    probes.push(probe(
        "v_mad_u64_u32 v[22:23], $m30, v4, v6, v[8:9]\nv_cndmask_b32 v20, 5, 9, $m30",
        |[a, b, c]| {
            let product = (a & 0xffff_ffff) * (b & 0xffff_ffff);
            Want::Word(if product.checked_add(c).is_none() {
                9
            } else {
                5
            })
        },
    ));
    probes.extend([
        pairs("v_pk_add_u16 v20, v4, v6", |a, b, _| a + b),
        pairs("v_pk_sub_i16 v20, v4, v6", |a, b, _| a.wrapping_sub(b)),
        pairs("v_pk_mul_lo_u16 v20, v4, v6", |a, b, _| a.wrapping_mul(b)),
        pairs("v_pk_mad_u16 v20, v4, v6, v8", |a, b, c| {
            a.wrapping_mul(b).wrapping_add(c)
        }),
        pairs("v_pk_min_i16 v20, v4, v6", |a, b, _| {
            short(a).min(short(b)) as u32
        }),
        pairs("v_pk_max_u16 v20, v4, v6", |a, b, _| a.max(b)),
        pairs("v_pk_lshlrev_b16 v20, v4, v6", |a, b, _| b << (a & 15)),
        pairs("v_pk_ashrrev_i16 v20, v4, v6", |a, b, _| {
            (short(b) >> (a & 15)) as u32
        }),
        words(
            "v_pk_add_u16 v20, v4, v6 op_sel:[1,0] op_sel_hi:[0,1]",
            |a, b, _| (a >> 16).wrapping_add(b) & 0xffff | (a << 16).wrapping_add(b) & 0xffff_0000,
        ),
    ]);
    let keep = |code: &str, want: fn(u32, u32, u32) -> u32| {
        words(
            &format!("v_mov_b32 v20, 0x5a5a0000\n{code}"),
            move |a, b, c| 0x5a5a_0000 | want(a, b, c) & 0xffff,
        )
    };
    probes.extend([
        keep("v_add_nc_u16 v20, v4, v6", |a, b, _| a.wrapping_add(b)),
        keep("v_sub_nc_u16 v20, v4, v6", |a, b, _| a.wrapping_sub(b)),
        keep("v_mul_lo_u16 v20, v4, v6", |a, b, _| a.wrapping_mul(b)),
        keep("v_mad_u16 v20, v4, v6, v8", |a, b, c| {
            a.wrapping_mul(b).wrapping_add(c)
        }),
        keep("v_min_i16 v20, v4, v6", |a, b, _| short(a).min(short(b)) as u32),
        keep("v_max_u16 v20, v4, v6", |a, b, _| (a & 0xffff).max(b & 0xffff)),
        keep("v_lshlrev_b16 v20, v4, v6", |a, b, _| b << (a & 15)),
        keep("v_lshrrev_b16 v20, v4, v6", |a, b, _| (b & 0xffff) >> (a & 15)),
        keep("v_ashrrev_i16 v20, v4, v6", |a, b, _| {
            (short(b) >> (a & 15)) as u32
        }),
        keep("v_med3_i16 v20, v4, v6, v8", |a, b, c| {
            median(short(a).into(), short(b).into(), short(c).into()) as u32
        }),
        keep("v_max3_u16 v20, v4, v6, v8", |a, b, c| {
            (a & 0xffff).max(b & 0xffff).max(c & 0xffff)
        }),
        keep("v_add_nc_i16 v20, v4, v6 clamp", |a, b, _| {
            (short(a) + short(b)).clamp(-32768, 32767) as u32
        }),
        words(
            "v_mov_b32 v20, 0x5a5a1234\nv_add_nc_u16 v20, v4, v6 op_sel:[1,0,1]",
            |a, b, _| (a >> 16).wrapping_add(b) << 16 | 0x1234,
        ),
        words("v_mov_b32 v20, v6\nv_mov_b32_sdwa v20, v4 dst_sel:BYTE_1 dst_unused:UNUSED_PRESERVE src0_sel:BYTE_2", |a, b, _| {
            b & 0xffff_00ff | (a >> 16 & 0xff) << 8
        }),
        words("v_mov_b32_sdwa v20, sext(v4) dst_sel:DWORD dst_unused:UNUSED_PAD src0_sel:WORD_1", |a, _, _| {
            short(a >> 16) as u32
        }),
        words("v_add_nc_u32_sdwa v20, v4, v6 dst_sel:WORD_1 dst_unused:UNUSED_PAD src0_sel:BYTE_0 src1_sel:WORD_0", |a, b, _| {
            (a & 0xff).wrapping_add(b & 0xffff) << 16
        }),
    ]);
    probes
}

fn toward_zero(value: f32) -> u32 {
    let value = f64::from(value);
    let nearest = to_half(value);
    if value.is_finite() && half(nearest).abs() > value.abs() {
        nearest - 1
    } else {
        nearest
    }
}

fn conversions() -> Vec<Probe> {
    let unsigned = |value: f32| value as u32;
    vec![
        probe("v_cvt_f32_i32 v20, v4", |[a, ..]| {
            close(a as u32 as i32 as f32)
        }),
        probe("v_cvt_f32_u32 v20, v4", |[a, ..]| close(a as u32 as f32)),
        probe("v_cvt_f32_ubyte0 v20, v4", |[a, ..]| {
            close((a & 0xff) as f32)
        }),
        probe("v_cvt_f32_ubyte2 v20, v4", |[a, ..]| {
            close((a >> 16 & 0xff) as f32)
        }),
        probe("v_cvt_f32_ubyte3 v20, v4", |[a, ..]| {
            close((a >> 24 & 0xff) as f32)
        }),
        probe("v_cvt_off_f32_i4 v20, v4", |[a, ..]| {
            close(((a as i32) << 28 >> 28) as f32 / 16.0)
        }),
        words("v_cvt_u32_f32 v20, v4", move |a, _, _| {
            unsigned(f32::from_bits(a))
        }),
        words("v_cvt_i32_f32 v20, v4", |a, _, _| {
            f32::from_bits(a) as i32 as u32
        }),
        words("v_cvt_flr_i32_f32 v20, v4", |a, _, _| {
            f32::from_bits(a).floor() as i32 as u32
        }),
        words("v_cvt_rpi_i32_f32 v20, v4", |a, _, _| {
            (f32::from_bits(a) + 0.5).floor() as i32 as u32
        }),
        words("v_cvt_pk_u8_f32 v20, v4, v6, v8", |a, b, c| {
            let at = (b & 3) * 8;
            c & !(0xff << at) | u32::from(f32::from_bits(a) as u8) << at
        }),
        probe(
            "v_cvt_pkrtz_f16_f32 v20, v4, v6\nv_lshrrev_b32 v20, 16, v20",
            |[_, b, _]| Want::Half(toward_zero(real(b)), 0.0),
        ),
        probe(
            "v_cvt_pkrtz_f16_f32 v20, v4, v6\nv_and_b32 v20, 0xffff, v20",
            |[a, ..]| Want::Half(toward_zero(real(a)), 0.0),
        ),
        words("v_cvt_pknorm_i16_f32 v20, v4, v6", |a, b, _| {
            let pack = |bits: u32| {
                let value = f32::from_bits(bits);
                let value = if value.is_nan() { 0.0 } else { value };
                (value.clamp(-1.0, 1.0) * 32767.0).round_ties_even() as i32 as u32 & 0xffff
            };
            pack(a) | pack(b) << 16
        }),
        words("v_cvt_pknorm_u16_f32 v20, v4, v6", |a, b, _| {
            let pack = |bits: u32| {
                let value = f32::from_bits(bits);
                let value = if value.is_nan() { 0.0 } else { value };
                (value.clamp(0.0, 1.0) * 65535.0).round_ties_even() as u32
            };
            pack(a) | pack(b) << 16
        }),
        words("v_frexp_exp_i32_f32 v20, v4", |a, _, _| {
            let value = f32::from_bits(a);
            if value == 0.0 || !value.is_finite() {
                0
            } else {
                (value.abs().log2().floor() as i32 + 1) as u32
            }
        }),
        probe("v_frexp_mant_f32 v20, v4", |[a, ..]| {
            let value = real(a);
            if value == 0.0 || !value.is_finite() {
                return close(value);
            }
            let exponent = value.abs().log2().floor() as i32 + 1;
            close((f64::from(value) / 2.0_f64.powi(exponent)) as f32)
        }),
        probe("v_cvt_f16_f32 v20, v4", |[a, ..]| {
            Want::Half(to_half(real(a).into()), NARROWED)
        }),
    ]
}

fn floats() -> Vec<Probe> {
    vec![
        reals("v_add_f32 v20, v4, v6", |a, b, _| a + b),
        reals("v_sub_f32 v20, v4, v6", |a, b, _| a - b),
        reals("v_subrev_f32 v20, v4, v6", |a, b, _| b - a),
        reals("v_mul_f32 v20, v4, v6", |a, b, _| a * b),
        reals("v_mul_legacy_f32 v20, v4, v6", |a, b, _| {
            if a == 0.0 || b == 0.0 { 0.0 } else { a * b }
        }),
        reals("v_min_f32 v20, v4, v6", |a, b, _| a.min(b)),
        reals("v_max_f32 v20, v4, v6", |a, b, _| a.max(b)),
        reals("v_add_f32_e64 v20, -v4, |v6|", |a, b, _| -a + b.abs()),
        reals("v_add_f32_e64 v20, -|v4|, v6 mul:2", |a, b, _| {
            (-a.abs() + b) * 2.0
        }),
        reals("v_mul_f32_e64 v20, v4, v6 div:2", |a, b, _| a * b * 0.5),
        reals("v_mul_f32_e64 v20, v4, v6 clamp mul:4", |a, b, _| {
            let value = a * b * 4.0;
            if value.is_nan() {
                0.0
            } else {
                value.clamp(0.0, 1.0)
            }
        }),
        reals("v_add_f32_e64 v20, v4, v6 clamp", |a, b, _| {
            let value = a + b;
            if value.is_nan() {
                0.0
            } else {
                value.clamp(0.0, 1.0)
            }
        }),
        fused("v_fma_f32 v20, v4, v6, v8", |a, b, c| [a, b, c]),
        fused("v_mov_b32 v20, v8\nv_fmac_f32 v20, v4, v6", |a, b, c| {
            [a, b, c]
        }),
        fused("v_fmamk_f32 v20, v4, 0x40400000, v8", |a, _, c| [a, 3.0, c]),
        fused("v_fmaak_f32 v20, v4, v6, 0x40400000", |a, b, _| [a, b, 3.0]),
        reals("v_min3_f32 v20, v4, v6, v8", |a, b, c| a.min(b).min(c)),
        reals("v_max3_f32 v20, v4, v6, v8", |a, b, c| a.max(b).max(c)),
        reals("v_med3_f32 v20, v4, v6, v8", |a, b, c| {
            if a.is_nan() || b.is_nan() || c.is_nan() {
                a.min(b).min(c)
            } else {
                a.min(b).max(a.max(b).min(c))
            }
        }),
        reals("v_floor_f32 v20, v4", |a, _, _| a.floor()),
        reals("v_ceil_f32 v20, v4", |a, _, _| a.ceil()),
        reals("v_trunc_f32 v20, v4", |a, _, _| a.trunc()),
        reals("v_rndne_f32 v20, v4", |a, _, _| a.round_ties_even()),
        probe("v_fract_f32 v20, v4", |[a, ..]| {
            let value = real(a);
            if value.is_infinite() || value.abs() < 1.0e-10 {
                Want::Any
            } else {
                close(value - value.floor())
            }
        }),
        reals("v_rcp_f32 v20, v4", |a, _, _| 1.0 / a),
        reals("v_sqrt_f32 v20, v4", |a, _, _| a.sqrt()),
        probe("v_rsq_f32 v20, v4", |[a, ..]| {
            let value = real(a);
            if value == 0.0 {
                Want::Any
            } else {
                Want::Float(1.0 / value.sqrt(), 1.0e-5)
            }
        }),
        probe("v_exp_f32 v20, v4", |[a, ..]| {
            Want::Float(real(a).exp2(), 1.0e-4)
        }),
        probe("v_log_f32 v20, v4", |[a, ..]| {
            Want::Float(real(a).log2(), 1.0e-4)
        }),
        probe("v_sin_f32 v20, v4", |[a, ..]| {
            let value = real(a);
            if value.abs() < 4.0 {
                let sine = (f64::from(value) * std::f64::consts::TAU).sin() as f32;
                if sine.abs() < 0.01 {
                    Want::Any
                } else {
                    Want::Float(sine, 1.0e-2)
                }
            } else {
                Want::Any
            }
        }),
        probe("v_cos_f32 v20, v4", |[a, ..]| {
            let value = real(a);
            if value.abs() < 4.0 {
                let cosine = (f64::from(value) * std::f64::consts::TAU).cos() as f32;
                Want::Float(cosine, 1.0e-2)
            } else {
                Want::Any
            }
        }),
        reals("v_ldexp_f32 v20, v4, 3", |a, _, _| a * 8.0),
        reals("v_ldexp_f32 v20, v4, -150", |a, _, _| {
            (f64::from(a) * 2.0_f64.powi(-150)) as f32
        }),
        reals("v_ldexp_f32 v20, v4, 0x64", |a, _, _| {
            (f64::from(a) * 2.0_f64.powi(100)) as f32
        }),
        probe(
            "v_div_scale_f32 v22, $vcc, v6, v6, v4\nv_div_fixup_f32 v20, v22, v6, v4",
            |[a, b, _]| {
                let (a, b) = (real(a), real(b));
                if b == 0.0 { Want::Any } else { close(a / b) }
            },
        ),
        probe(
            "v_cvt_f16_f32 v22, v4\nv_cvt_f32_f16 v20, v22",
            |[a, ..]| Want::Float(half(to_half(real(a).into())) as f32, NARROWED),
        ),
    ]
}

fn cube([x, y, z]: [f32; 3]) -> [f32; 4] {
    let sign = |axis: f32, value: f32| if axis < 0.0 { -value } else { value };
    if z.abs() >= x.abs() && z.abs() >= y.abs() {
        [if z < 0.0 { 5.0 } else { 4.0 }, sign(z, x), -y, z * 2.0]
    } else if y.abs() >= x.abs() {
        [if y < 0.0 { 3.0 } else { 2.0 }, x, sign(y, z), y * 2.0]
    } else {
        [if x < 0.0 { 1.0 } else { 0.0 }, sign(x, -z), -y, x * 2.0]
    }
}

fn cubes() -> Vec<Probe> {
    ["id", "sc", "tc", "ma"]
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            reals(
                &format!("v_cube{name}_f32 v20, v4, v6, v8"),
                move |a, b, c| cube([a, b, c])[index],
            )
        })
        .collect()
}

fn half_floats() -> Vec<Probe> {
    let mut probes = vec![
        low_halves("v_add_f16 v20, v4, v6", |a, b, _| a + b),
        low_halves("v_sub_f16 v20, v4, v6", |a, b, _| a - b),
        low_halves("v_mul_f16 v20, v4, v6", |a, b, _| a * b),
        low_halves("v_min_f16 v20, v4, v6", |a, b, _| a.min(b)),
        low_halves("v_max_f16 v20, v4, v6", |a, b, _| a.max(b)),
        low_halves("v_floor_f16 v20, v4", |a, _, _| a.floor()),
        low_halves("v_rcp_f16 v20, v4", |a, _, _| 1.0 / a),
        low_halves("v_fma_f16 v20, v4, 2.0, v8", |a, _, c| a * 2.0 + c),
        low_halves("v_max3_f16 v20, v4, v6, v8", |a, b, c| a.max(b).max(c)),
        low_halves("v_add_f16_e64 v20, -v4, |v6| clamp", |a, b, _| {
            let value = -a + b.abs();
            if value.is_nan() {
                0.0
            } else {
                value.clamp(0.0, 1.0)
            }
        }),
        words("v_cvt_i16_f16 v20, v4", |a, _, _| {
            half(a) as i16 as u16 as u32
        }),
        words("v_cvt_u16_f16 v20, v4", |a, _, _| u32::from(half(a) as u16)),
        low_halves("v_cvt_f16_i16 v20, v4", |_, _, _| 0.0),
        low_halves("v_cvt_f16_u16 v20, v4", |_, _, _| 0.0),
        probe("v_cvt_f32_f16 v20, v4", |[a, ..]| {
            close(half(a as u32) as f32)
        }),
        words("v_pack_b32_f16 v20, v4, v6", |a, b, _| a & 0xffff | b << 16),
        words("v_pack_b32_f16 v20, v4, v6 op_sel:[1,1,0]", |a, b, _| {
            a >> 16 | b & 0xffff_0000
        }),
        probe(
            "v_fma_mix_f32 v20, v4, v6, 0.5 op_sel_hi:[1,1,0]",
            |[a, b, _]| Want::Float((half(a as u32) * half(b as u32) + 0.5) as f32, NARROWED),
        ),
        probe(
            "v_fma_mix_f32 v20, -v4, |v6|, 1.0 op_sel:[1,1,0] op_sel_hi:[1,1,0]",
            |[a, b, _]| {
                let value = -half((a >> 16) as u32) * half((b >> 16) as u32).abs() + 1.0;
                Want::Float(value as f32, NARROWED)
            },
        ),
        probe(
            "v_mov_b32 v20, 0x5a5a0000\nv_fma_mixlo_f16 v20, v4, 1.0, 0 op_sel_hi:[1,0,0]",
            |[a, ..]| Want::Half(0x5a5a_0000 | to_half(half(a as u32)), 0.0),
        ),
    ];
    for probe in &mut probes {
        let signed = probe.code.contains("v_cvt_f16_i16");
        if signed || probe.code.contains("v_cvt_f16_u16") {
            probe.want = Box::new(move |[a, ..]| {
                let value = if signed {
                    f64::from(a as u16 as i16)
                } else {
                    f64::from(a as u16)
                };
                Want::Half(0x5a5a_0000 | to_half(value), NARROWED)
            });
        }
    }
    type Pair = fn(f64, f64, f64) -> f64;
    let packed: [(&str, Pair); 5] = [
        ("v_pk_add_f16 v20, v4, v6", |a, b, _| a + b),
        ("v_pk_mul_f16 v20, v4, v6", |a, b, _| a * b),
        ("v_pk_min_f16 v20, v4, v6", |a, b, _| a.min(b)),
        ("v_pk_max_f16 v20, v4, v6", |a, b, _| a.max(b)),
        (
            "v_pk_fma_f16 v20, v4, 2.0, v8 op_sel_hi:[1,0,1]",
            |a, _, c| a * 2.0 + c,
        ),
    ];
    for (code, want) in packed {
        for at in [0, 16] {
            probes.push(probe(
                format!("{code}\nv_lshrrev_b32 v20, {at}, v20\nv_and_b32 v20, 0xffff, v20"),
                move |[a, b, c]| {
                    let part = |value: u64| half((value >> at) as u32);
                    Want::Half(to_half(want(part(a), part(b), part(c))), 2.0e-3)
                },
            ));
        }
    }
    probes
}

fn wide_floats() -> Vec<Probe> {
    vec![
        doubles("v_add_f64 v[20:21], v[4:5], v[6:7]", |a, b, _| a + b),
        doubles("v_add_f64 v[20:21], -v[4:5], |v[6:7]|", |a, b, _| {
            -a + b.abs()
        }),
        doubles("v_mul_f64 v[20:21], v[4:5], v[6:7]", |a, b, _| a * b),
        doubles("v_min_f64 v[20:21], v[4:5], v[6:7]", |a, b, _| a.min(b)),
        doubles("v_max_f64 v[20:21], v[4:5], v[6:7]", |a, b, _| a.max(b)),
        doubles("v_mul_f64 v[20:21], v[4:5], 0.5", |a, _, _| a * 0.5),
        probe("v_cvt_f32_f64 v20, v[4:5]", |[a, ..]| {
            close(double(a) as f32)
        }),
    ]
}

const RELATIONS: [&str; 16] = [
    "f", "lt", "eq", "le", "gt", "lg", "ge", "o", "u", "nge", "nlg", "ngt", "nle", "neq", "nlt",
    "tru",
];

fn holds(relation: usize, a: f64, b: f64) -> bool {
    let ordered = !a.is_nan() && !b.is_nan();
    let plain = |index| match index {
        0 => false,
        1 => a < b,
        2 => a == b,
        3 => a <= b,
        4 => a > b,
        5 => ordered && a != b,
        6 => a >= b,
        _ => ordered,
    };
    if relation < 8 {
        plain(relation)
    } else {
        !plain(15 - relation)
    }
}

fn compare(ty: &str, registers: [&str; 2], index: usize) -> String {
    format!(
        "v_cmp_{}_{ty} $m30, {}, {}\nv_cndmask_b32_e64 v20, 0, 1, $m30",
        RELATIONS[index], registers[0], registers[1]
    )
}

type Read = fn(u64) -> f64;

fn float_comparisons(ty: &str, registers: [&str; 2], read: Read) -> Vec<Probe> {
    (0..16)
        .map(|index| {
            probe(compare(ty, registers, index), move |[a, b, _]| {
                Want::Word(u32::from(holds(index, read(a), read(b))))
            })
        })
        .collect()
}

fn integer_comparisons() -> Vec<Probe> {
    type Read = fn(u64) -> i128;
    let types: [(&str, [&str; 2], Read); 6] = [
        ("i32", ["v4", "v6"], |value| (value as i32).into()),
        ("u32", ["v4", "v6"], |value| (value as u32).into()),
        ("i64", ["v[4:5]", "v[6:7]"], |value| (value as i64).into()),
        ("u64", ["v[4:5]", "v[6:7]"], |value| value.into()),
        ("i16", ["v4", "v6"], |value| (value as i16).into()),
        ("u16", ["v4", "v6"], |value| (value as u16).into()),
    ];
    let mut probes = Vec::new();
    for (ty, [left, right], read) in types {
        for (index, name) in ["f", "lt", "eq", "le", "gt", "ne", "ge", "t"]
            .into_iter()
            .enumerate()
        {
            if ty.ends_with("16") && matches!(name, "f" | "t") {
                continue;
            }
            probes.push(probe(
                format!(
                    "v_cmp_{name}_{ty} $m30, {left}, {right}\nv_cndmask_b32_e64 v20, 0, 1, $m30"
                ),
                move |[a, b, _]| {
                    let (a, b) = (read(a), read(b));
                    Want::Word(u32::from(match index {
                        0 => false,
                        1 => a < b,
                        2 => a == b,
                        3 => a <= b,
                        4 => a > b,
                        5 => a != b,
                        6 => a >= b,
                        _ => true,
                    }))
                },
            ));
        }
    }
    probes
}

fn class(value: f64, quiet: bool, subnormal: bool) -> u32 {
    let negative = value.is_sign_negative();
    let pick = |minus: u32, plus: u32| 1 << if negative { minus } else { plus };
    if value.is_nan() {
        1 << u32::from(quiet)
    } else if value.is_infinite() {
        pick(2, 9)
    } else if value == 0.0 {
        pick(5, 6)
    } else if subnormal {
        pick(4, 7)
    } else {
        pick(3, 8)
    }
}

fn classes() -> Vec<Probe> {
    [0x003, 0x204, 0x108, 0x090, 0x060, 0x001, 0x3ff]
        .into_iter()
        .map(|mask: u32| {
            probe(
                format!(
                    "v_mov_b32 v22, {mask:#x}\nv_cmp_class_f32 $vcc, v4, v22\nv_cndmask_b32_e32 v20, 3, v20, $vcc"
                ),
                move |[a, ..]| {
                    let value = real(a);
                    let quiet = a >> 22 & 1 != 0;
                    let found = class(value.into(), quiet, value.is_subnormal());
                    Want::Word(if found & mask != 0 { 0 } else { 3 })
                },
            )
        })
        .collect()
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let bits: Vec<u64> = REALS.iter().map(|value| value.to_bits().into()).collect();
    let real_rows = rows(&bits);
    let integer_rows = rows(&INTEGERS);
    let finite: Vec<[u64; 3]> = real_rows
        .iter()
        .copied()
        .filter(|row| row.iter().all(|&bits| real(bits).is_finite()))
        .collect();
    let mut from_reals = conversions();
    let from_integers = from_reals.drain(..6).collect();
    let mut groups = vec![
        ("integer", integers(), integer_rows.clone()),
        ("compare", integer_comparisons(), integer_rows.clone()),
        (
            "relation",
            float_comparisons("f32", ["v4", "v6"], |bits| real(bits).into()),
            real_rows.clone(),
        ),
        ("class", classes(), real_rows.clone()),
        ("float", floats(), real_rows.clone()),
        ("integer-convert", from_integers, integer_rows),
        ("float-convert", from_reals, real_rows),
        ("cube", cubes(), finite),
    ];
    if lab.supports_native_half() {
        let mut probes = half_floats();
        probes.extend(float_comparisons("f16", ["v4", "v6"], |bits| {
            half(bits as u32)
        }));
        groups.push(("half", probes, rows(&HALVES)));
    }
    if lab.supports_doubles() {
        let bits: Vec<u64> = DOUBLES.iter().map(|value| value.to_bits()).collect();
        let mut probes = wide_floats();
        probes.extend(float_comparisons("f64", ["v[4:5]", "v[6:7]"], double));
        groups.push(("double", probes, rows(&bits)));
    }
    let mut failures = Failures::default();
    for (index, (name, probes, rows)) in groups.iter().enumerate() {
        failures.record(vector(lab, name, probes, rows, WaveSize::Wave32));
        if index < 4 {
            failures.record(vector(lab, name, probes, rows, WaveSize::Wave64));
        }
    }
    failures.finish()
}
