use anyhow::Result;
use shader_compiler::Options;
use shader_compiler::shader::{
    Binary, Conversion, IntegerComparison, Operation, Ternary, Type, Unary, Value,
};

use super::{Expected, Probe, probe};
use crate::Lab;
use crate::kernel::{Built, Kernel};

const EDGES: [u32; 14] = [
    0,
    1,
    2,
    7,
    31,
    33,
    0xff,
    0x8000,
    0xffff,
    0x0001_0000,
    0x7fff_ffff,
    0x8000_0000,
    0xdead_beef,
    0xffff_ffff,
];

macro_rules! binary {
    ($name:literal, $operation:ident, |$a:ident, $b:ident| $expect:expr) => {
        Probe {
            name: $name,
            build: |k, [a, b, _]| k.b.binary(Binary::$operation, a, b),
            expect: |[$a, $b, _]| $expect,
        }
    };
}

macro_rules! unary {
    ($name:literal, $operation:ident, |$a:ident| $expect:expr) => {
        Probe {
            name: $name,
            build: |k, [a, ..]| k.b.unary(Unary::$operation, a),
            expect: |[$a, ..]| Expected::Exact($expect),
        }
    };
}

macro_rules! compare {
    ($name:literal, $comparison:ident, |$a:ident, $b:ident| $expect:expr) => {
        Probe {
            name: $name,
            build: |k, [a, b, _]| k.b.compare_integer(IntegerComparison::$comparison, a, b),
            expect: |[$a, $b, _]| Expected::Exact(u32::from($expect)),
        }
    };
}

macro_rules! wide {
    ($name:literal, $operation:expr, $index:literal, |$a:ident, $b:ident| $expect:expr) => {
        Probe {
            name: $name,
            build: |k, [a, b, _]| {
                let make: fn([Value; 2]) -> Operation = $operation;
                k.b.values::<2>(make([a, b])).map(|values| values[$index])
            },
            expect: |[$a, $b, _]| Expected::Exact($expect),
        }
    };
}

fn divided(divisor: u32, result: impl FnOnce() -> u32) -> Expected {
    if divisor == 0 {
        Expected::Undefined
    } else {
        Expected::Exact(result())
    }
}

fn extract(kernel: &mut Kernel, operation: Ternary, [width, offset, value]: [Value; 3]) -> Built {
    kernel.b.ternary(operation, [width, offset, value])
}

fn field(width: u32, offset: u32, value: u32, signed: bool) -> u32 {
    let (width, offset) = (width & 31, offset & 31);
    if width == 0 {
        return 0;
    }
    let shifted = if width + offset < 32 {
        value << (32 - width - offset)
    } else {
        value
    };
    let amount = if width + offset < 32 {
        32 - width
    } else {
        offset
    };
    if signed {
        ((shifted as i32) >> amount) as u32
    } else {
        shifted >> amount
    }
}

fn long(kernel: &mut Kernel, [low, high, _]: [Value; 3]) -> Built {
    let low = kernel.b.convert(Conversion::ZeroExtend, low, Type::I64)?;
    let high = kernel.b.convert(Conversion::ZeroExtend, high, Type::I64)?;
    let amount = kernel.b.constant(Type::I64, 32);
    let high = kernel.b.binary(Binary::ShiftLeft, high, amount)?;
    kernel.b.binary(Binary::Or, high, low)
}

fn high(kernel: &mut Kernel, value: Value) -> Built {
    let amount = kernel.b.constant(Type::I64, 32);
    kernel.b.binary(Binary::ShiftRight, value, amount)
}

fn joined([low, high, _]: [u32; 3]) -> u64 {
    u64::from(high) << 32 | u64::from(low)
}

fn short(kernel: &mut Kernel, value: Value) -> Built {
    kernel.b.convert(Conversion::Truncate, value, Type::I16)
}

const WORDS: &[Probe] = &[
    binary!("add", Add, |a, b| Expected::Exact(a.wrapping_add(b))),
    binary!("subtract", Subtract, |a, b| Expected::Exact(
        a.wrapping_sub(b)
    )),
    binary!("multiply", Multiply, |a, b| Expected::Exact(
        a.wrapping_mul(b)
    )),
    binary!("unsigned-divide", UnsignedDivide, |a, b| divided(b, || a
        / b)),
    binary!("unsigned-remainder", UnsignedRemainder, |a, b| divided(
        b,
        || a % b
    )),
    binary!("unsigned-minimum", UnsignedMinimum, |a, b| Expected::Exact(
        a.min(b)
    )),
    binary!("unsigned-maximum", UnsignedMaximum, |a, b| Expected::Exact(
        a.max(b)
    )),
    binary!("signed-minimum", SignedMinimum, |a, b| Expected::Exact(
        (a as i32).min(b as i32) as u32
    )),
    binary!("signed-maximum", SignedMaximum, |a, b| Expected::Exact(
        (a as i32).max(b as i32) as u32
    )),
    binary!("shift-left", ShiftLeft, |a, b| Expected::Exact(
        a.wrapping_shl(b)
    )),
    binary!("shift-right", ShiftRight, |a, b| Expected::Exact(
        a.wrapping_shr(b)
    )),
    binary!("signed-shift-right", SignedShiftRight, |a, b| {
        Expected::Exact((a as i32).wrapping_shr(b) as u32)
    }),
    binary!("and", And, |a, b| Expected::Exact(a & b)),
    binary!("or", Or, |a, b| Expected::Exact(a | b)),
    binary!("xor", Xor, |a, b| Expected::Exact(a ^ b)),
    Probe {
        name: "constant-shift",
        build: |k, [a, ..]| {
            let amount = k.number(35);
            k.b.binary(Binary::ShiftLeft, a, amount)
        },
        expect: |[a, ..]| Expected::Exact(a << 3),
    },
    unary!("negate", Negate, |a| a.wrapping_neg()),
    unary!("reverse", ReverseBits, |a| a.reverse_bits()),
    unary!("count", CountBits, |a| a.count_ones()),
    unary!("trailing-zeros", TrailingZeros, |a| if a == 0 {
        u32::MAX
    } else {
        a.trailing_zeros()
    }),
    unary!("leading-zeros", LeadingZeros, |a| if a == 0 {
        u32::MAX
    } else {
        a.leading_zeros()
    }),
    unary!("leading-sign", LeadingSignBits, |a| {
        let bits = if a >> 31 == 1 { !a } else { a };
        if bits == 0 {
            u32::MAX
        } else {
            bits.leading_zeros()
        }
    }),
    Probe {
        name: "multiply-add",
        build: |k, values| k.b.ternary(Ternary::MultiplyAdd, values),
        expect: |[a, b, c]| Expected::Exact(a.wrapping_mul(b).wrapping_add(c)),
    },
    Probe {
        name: "unsigned-extract",
        build: |k, values| extract(k, Ternary::UnsignedExtract, values),
        expect: |[width, offset, value]| Expected::Exact(field(width, offset, value, false)),
    },
    Probe {
        name: "signed-extract",
        build: |k, values| extract(k, Ternary::SignedExtract, values),
        expect: |[width, offset, value]| Expected::Exact(field(width, offset, value, true)),
    },
    Probe {
        name: "insert",
        build: |k, [width, offset, value]| {
            let base = k.number(0x1234_5678);
            k.b.value(Operation::InsertBits {
                width,
                offset,
                value,
                base,
            })
        },
        expect: |[width, offset, value]| {
            let (width, offset) = (width & 31, offset & 31);
            let mask = ((1 << width) - 1) << offset;
            Expected::Exact(value << offset & mask | 0x1234_5678 & !mask)
        },
    },
    wide!(
        "unsigned-high",
        |operands| Operation::WideMultiply {
            signed: false,
            operands
        },
        0,
        |a, b| ((u64::from(a) * u64::from(b)) >> 32) as u32
    ),
    wide!(
        "unsigned-low",
        |operands| Operation::WideMultiply {
            signed: false,
            operands
        },
        1,
        |a, b| a.wrapping_mul(b)
    ),
    wide!(
        "signed-high",
        |operands| Operation::WideMultiply {
            signed: true,
            operands
        },
        0,
        |a, b| ((i64::from(a as i32) * i64::from(b as i32)) >> 32) as u32
    ),
    wide!("carry-sum", Operation::AddCarry, 0, |a, b| a
        .wrapping_add(b)),
    wide!("carry", Operation::AddCarry, 1, |a, b| a
        .overflowing_add(b)
        .1
        .into()),
    wide!("borrow-difference", Operation::SubtractBorrow, 0, |a, b| a
        .wrapping_sub(b)),
    wide!("borrow", Operation::SubtractBorrow, 1, |a, b| a
        .overflowing_sub(b)
        .1
        .into()),
    compare!("equal", Equal, |a, b| a == b),
    compare!("not-equal", NotEqual, |a, b| a != b),
    compare!("unsigned-greater", UnsignedGreater, |a, b| a > b),
    compare!("unsigned-greater-equal", UnsignedGreaterEqual, |a, b| a
        >= b),
    compare!("unsigned-less", UnsignedLess, |a, b| a < b),
    compare!("unsigned-less-equal", UnsignedLessEqual, |a, b| a <= b),
    compare!("signed-greater", SignedGreater, |a, b| a as i32 > b as i32),
    compare!("signed-greater-equal", SignedGreaterEqual, |a, b| a as i32
        >= b as i32),
    compare!("signed-less", SignedLess, |a, b| (a as i32) < b as i32),
    compare!("signed-less-equal", SignedLessEqual, |a, b| a as i32
        <= b as i32),
    Probe {
        name: "select",
        build: |k, [a, b, c]| {
            let condition = k.b.compare_integer(IntegerComparison::UnsignedLess, a, b)?;
            k.b.select(condition, c, a)
        },
        expect: |[a, b, c]| Expected::Exact(if a < b { c } else { a }),
    },
    Probe {
        name: "sign-extend-flag",
        build: |k, [a, b, _]| {
            let condition = k.b.compare_integer(IntegerComparison::Equal, a, b)?;
            k.b.convert(Conversion::SignExtend, condition, Type::I32)
        },
        expect: |[a, b, _]| Expected::Exact(if a == b { u32::MAX } else { 0 }),
    },
    Probe {
        name: "flags",
        build: |k, [a, b, c]| {
            let left = k.b.compare_integer(IntegerComparison::UnsignedLess, a, b)?;
            let right = k.b.compare_integer(IntegerComparison::UnsignedLess, b, c)?;
            let both = k.b.binary(Binary::And, left, right)?;
            let truth = k.b.boolean(true);
            k.b.binary(Binary::Xor, both, truth)
        },
        expect: |[a, b, c]| Expected::Exact(u32::from(!(a < b && b < c))),
    },
];

const LONGS: &[Probe] = &[
    Probe {
        name: "long-add-high",
        build: |k, values| {
            let value = long(k, values)?;
            let other = k.b.convert(Conversion::SignExtend, values[2], Type::I64)?;
            let sum = k.b.binary(Binary::Add, value, other)?;
            high(k, sum)
        },
        expect: |values| {
            let sum = joined(values).wrapping_add(i64::from(values[2] as i32) as u64);
            Expected::Exact((sum >> 32) as u32)
        },
    },
    Probe {
        name: "long-multiply-high",
        build: |k, values| {
            let value = long(k, values)?;
            let other = k.b.convert(Conversion::ZeroExtend, values[2], Type::I64)?;
            let product = k.b.binary(Binary::Multiply, value, other)?;
            high(k, product)
        },
        expect: |values| {
            let product = joined(values).wrapping_mul(values[2].into());
            Expected::Exact((product >> 32) as u32)
        },
    },
    Probe {
        name: "long-shift",
        build: |k, values| {
            let value = long(k, values)?;
            let amount = k.b.convert(Conversion::ZeroExtend, values[2], Type::I64)?;
            let shifted = k.b.binary(Binary::SignedShiftRight, value, amount)?;
            high(k, shifted)
        },
        expect: |values| {
            let shifted = (joined(values) as i64).wrapping_shr(values[2]);
            Expected::Exact((shifted >> 32) as u32)
        },
    },
    Probe {
        name: "long-compare",
        build: |k, values| {
            let value = long(k, values)?;
            let other = k.b.constant(Type::I64, 0x7fff_ffff_0000_0001);
            k.b.compare_integer(IntegerComparison::SignedLess, value, other)
        },
        expect: |values| {
            Expected::Exact(u32::from((joined(values) as i64) < 0x7fff_ffff_0000_0001))
        },
    },
    Probe {
        name: "long-count",
        build: |k, values| {
            let value = long(k, values)?;
            k.b.unary(Unary::CountBits, value)
        },
        expect: |values| Expected::Exact(joined(values).count_ones()),
    },
];

const SHORTS: &[Probe] = &[
    Probe {
        name: "short-add",
        build: |k, [a, b, _]| {
            let (a, b) = (short(k, a)?, short(k, b)?);
            k.b.binary(Binary::Add, a, b)
        },
        expect: |[a, b, _]| Expected::Exact(a.wrapping_add(b) & 0xffff),
    },
    Probe {
        name: "short-multiply",
        build: |k, [a, b, _]| {
            let (a, b) = (short(k, a)?, short(k, b)?);
            k.b.binary(Binary::Multiply, a, b)
        },
        expect: |[a, b, _]| Expected::Exact(a.wrapping_mul(b) & 0xffff),
    },
    Probe {
        name: "short-shift",
        build: |k, [a, b, _]| {
            let (a, b) = (short(k, a)?, short(k, b)?);
            k.b.binary(Binary::SignedShiftRight, a, b)
        },
        expect: |[a, b, _]| Expected::Exact(((a as u16 as i16).wrapping_shr(b & 15) as u16).into()),
    },
    Probe {
        name: "short-signed-minimum",
        build: |k, [a, b, _]| {
            let (a, b) = (short(k, a)?, short(k, b)?);
            let value = k.b.binary(Binary::SignedMinimum, a, b)?;
            k.b.convert(Conversion::SignExtend, value, Type::I32)
        },
        expect: |[a, b, _]| Expected::Exact(i32::from((a as i16).min(b as i16)) as u32),
    },
];

pub fn run(lab: &mut Lab) -> Result<()> {
    let options = Options::default();
    let rows: Vec<[u32; 3]> = EDGES
        .iter()
        .enumerate()
        .flat_map(|(left, &a)| {
            EDGES
                .iter()
                .enumerate()
                .map(move |(right, &b)| [a, b, EDGES[(left * 5 + right * 3) % EDGES.len()]])
        })
        .collect();
    probe(lab, "integer", WORDS, &rows, &options)?;
    if lab.supports_wide_integers() {
        probe(lab, "integer-64", LONGS, &rows, &options)?;
    }
    if lab.supports_native_half() {
        probe(lab, "integer-16", SHORTS, &rows, &options)?;
    }
    Ok(())
}
