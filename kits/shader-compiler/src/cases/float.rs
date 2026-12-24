use anyhow::Result;
use shader_compiler::shader::{
    Binary, Conversion, FloatClass, FloatComparison, Operation, Ternary, Type, Unary, Value,
};
use shader_compiler::{Denormals, Options};

use super::{Expected, Probe, probe};
use crate::Lab;
use crate::kernel::{Built, Kernel, float, word_of};

const EDGES: [f32; 13] = [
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
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NAN,
];

fn real(bits: u32) -> f32 {
    f32::from_bits(bits)
}

fn close(value: f32) -> Expected {
    let relative = if value.is_subnormal() { 1.0 } else { 1.0e-6 };
    Expected::Near(value, value.abs() * relative)
}

macro_rules! binary {
    ($name:literal, $operation:ident, |$a:ident, $b:ident| $expect:expr) => {
        Probe {
            name: $name,
            build: |k, [a, b, _]| {
                let (a, b) = (float(&mut k.b, a)?, float(&mut k.b, b)?);
                k.b.binary(Binary::$operation, a, b)
            },
            expect: |[a, b, _]| {
                let ($a, $b) = (real(a), real(b));
                $expect
            },
        }
    };
}

macro_rules! unary {
    ($name:literal, $operation:ident, |$a:ident| $expect:expr) => {
        Probe {
            name: $name,
            build: |k, [a, ..]| {
                let a = float(&mut k.b, a)?;
                k.b.unary(Unary::$operation, a)
            },
            expect: |[a, ..]| {
                let $a = real(a);
                $expect
            },
        }
    };
}

macro_rules! compare {
    ($name:literal, $comparison:ident, |$a:ident, $b:ident| $expect:expr) => {
        Probe {
            name: $name,
            build: |k, [a, b, _]| {
                let (a, b) = (float(&mut k.b, a)?, float(&mut k.b, b)?);
                k.b.compare_float(FloatComparison::$comparison, a, b)
            },
            expect: |[a, b, _]| {
                let ($a, $b) = (real(a), real(b));
                Expected::Exact(u32::from($expect))
            },
        }
    };
}

macro_rules! class {
    ($name:literal, $class:ident, |$a:ident| $expect:expr) => {
        Probe {
            name: $name,
            build: |k, [a, ..]| {
                let a = float(&mut k.b, a)?;
                k.b.value(Operation::Classify(FloatClass::$class, a))
            },
            expect: |[a, ..]| {
                let $a = real(a);
                Expected::Exact(u32::from($expect))
            },
        }
    };
}

fn bounded(value: f32, limit: f32, expected: Expected) -> Expected {
    if value.abs() <= limit {
        expected
    } else {
        Expected::Undefined
    }
}

const REALS: &[Probe] = &[
    binary!("add", Add, |a, b| close(a + b)),
    binary!("subtract", Subtract, |a, b| close(a - b)),
    binary!("multiply", Multiply, |a, b| close(a * b)),
    binary!("divide", Divide, |a, b| if b == 0.0 {
        Expected::Undefined
    } else {
        close(a / b)
    }),
    binary!("minimum", Minimum, |a, b| Expected::float(a.min(b))),
    binary!("maximum", Maximum, |a, b| Expected::float(a.max(b))),
    Probe {
        name: "multiply-add",
        build: |k, values| {
            let values = [
                float(&mut k.b, values[0])?,
                float(&mut k.b, values[1])?,
                float(&mut k.b, values[2])?,
            ];
            k.b.ternary(Ternary::MultiplyAdd, values)
        },
        expect: |[a, b, c]| {
            let (a, b, c) = (real(a), real(b), real(c));
            let sum = a * b + c;
            if sum.is_finite() {
                Expected::Near(sum, ((a * b).abs() + c.abs()) * 1.0e-6)
            } else {
                Expected::float(sum)
            }
        },
    },
    unary!("negate", Negate, |a| Expected::float(-a)),
    unary!("absolute", Absolute, |a| Expected::float(a.abs())),
    unary!("saturate", Saturate, |a| Expected::float(if a.is_nan() {
        0.0
    } else {
        a.clamp(0.0, 1.0)
    })),
    unary!("round-down", RoundDown, |a| Expected::float(a.floor())),
    unary!("round-up", RoundUp, |a| Expected::float(a.ceil())),
    unary!("round-zero", RoundZero, |a| Expected::float(a.trunc())),
    unary!("round-even", RoundEven, |a| Expected::float(
        a.round_ties_even()
    )),
    unary!("fraction", Fraction, |a| if a.is_finite() {
        Expected::Near(a - a.floor(), 1.0e-6)
    } else {
        Expected::Undefined
    }),
    unary!("square-root", SquareRoot, |a| close(a.sqrt())),
    unary!("reciprocal-square-root", ReciprocalSquareRoot, |a| {
        if a == 0.0 {
            Expected::Undefined
        } else {
            close(1.0 / a.sqrt())
        }
    }),
    unary!("exponential", Exponential, |a| bounded(
        a,
        8.0,
        Expected::Near(a.exp2(), a.exp2() * 2.0e-5)
    )),
    unary!("logarithm", Logarithm, |a| if a > 0.0 && a.is_finite() {
        Expected::Near(a.log2(), a.log2().abs().max(1.0) * 1.0e-5)
    } else {
        Expected::Undefined
    }),
    unary!("sine", Sine, |a| bounded(
        a,
        100.0,
        Expected::Near(a.sin(), 1.0e-3)
    )),
    unary!("cosine", Cosine, |a| bounded(
        a,
        100.0,
        Expected::Near(a.cos(), 1.0e-3)
    )),
    compare!("ordered-equal", OrderedEqual, |a, b| a == b),
    compare!("ordered-greater", OrderedGreater, |a, b| a > b),
    compare!("ordered-greater-equal", OrderedGreaterEqual, |a, b| a >= b),
    compare!("ordered-less", OrderedLess, |a, b| a < b),
    compare!("ordered-less-equal", OrderedLessEqual, |a, b| a <= b),
    compare!("ordered-not-equal", OrderedNotEqual, |a, b| a != b
        && !a.is_nan()
        && !b.is_nan()),
    compare!("ordered", Ordered, |a, b| !a.is_nan() && !b.is_nan()),
    compare!("unordered", Unordered, |a, b| a.is_nan() || b.is_nan()),
    compare!("unordered-equal", UnorderedEqual, |a, b| a == b
        || a.is_nan()
        || b.is_nan()),
    compare!("unordered-greater", UnorderedGreater, |a, b| a > b
        || a.is_nan()
        || b.is_nan()),
    compare!("unordered-greater-equal", UnorderedGreaterEqual, |a, b| a
        >= b
        || a.is_nan()
        || b.is_nan()),
    compare!("unordered-less", UnorderedLess, |a, b| a < b
        || a.is_nan()
        || b.is_nan()),
    compare!("unordered-less-equal", UnorderedLessEqual, |a, b| a <= b
        || a.is_nan()
        || b.is_nan()),
    compare!("unordered-not-equal", UnorderedNotEqual, |a, b| a != b),
    class!("not-a-number", NotANumber, |a| a.is_nan()),
    class!("infinite", Infinite, |a| a.is_infinite()),
    class!("finite", Finite, |a| a.is_finite()),
    class!("normal", Normal, |a| a.is_normal()),
    Probe {
        name: "to-signed",
        build: |k, [a, ..]| {
            let a = float(&mut k.b, a)?;
            k.b.convert(Conversion::FloatToSigned, a, Type::I32)
        },
        expect: |[a, ..]| bounded(real(a), 2.0e9, Expected::Exact(real(a) as i32 as u32)),
    },
    Probe {
        name: "to-unsigned",
        build: |k, [a, ..]| {
            let a = float(&mut k.b, a)?;
            k.b.convert(Conversion::FloatToUnsigned, a, Type::I32)
        },
        expect: |[a, ..]| {
            if (0.0..4.0e9).contains(&real(a)) {
                Expected::Exact(real(a) as u32)
            } else {
                Expected::Undefined
            }
        },
    },
    Probe {
        name: "from-signed",
        build: |k, [a, ..]| k.b.convert(Conversion::SignedToFloat, a, Type::F32),
        expect: |[a, ..]| close(a as i32 as f32),
    },
    Probe {
        name: "from-unsigned",
        build: |k, [a, ..]| k.b.convert(Conversion::UnsignedToFloat, a, Type::F32),
        expect: |[a, ..]| close(a as f32),
    },
];

fn half(kernel: &mut Kernel, value: Value) -> Built {
    let value = float(&mut kernel.b, value)?;
    kernel
        .b
        .convert(Conversion::FloatTruncate, value, Type::F16)
}

fn single(kernel: &mut Kernel, value: Value) -> Built {
    kernel.b.convert(Conversion::FloatExtend, value, Type::F32)
}

fn rough(value: f32, magnitude: f32) -> Expected {
    Expected::Near(value, magnitude / 256.0 + 1.0e-7)
}

const HALVES: &[Probe] = &[
    Probe {
        name: "half-add",
        build: |k, [a, b, _]| {
            let (a, b) = (half(k, a)?, half(k, b)?);
            let sum = k.b.binary(Binary::Add, a, b)?;
            single(k, sum)
        },
        expect: |[a, b, _]| {
            let (a, b) = (real(a), real(b));
            bounded(
                a,
                2000.0,
                bounded(b, 2000.0, rough(a + b, a.abs() + b.abs())),
            )
        },
    },
    Probe {
        name: "half-square-root",
        build: |k, [a, ..]| {
            let a = half(k, a)?;
            let root = k.b.unary(Unary::SquareRoot, a)?;
            single(k, root)
        },
        expect: |[a, ..]| {
            let a = real(a);
            bounded(
                a,
                2000.0,
                if a < 0.0 && a > -1.0 {
                    Expected::Undefined
                } else {
                    rough(a.sqrt(), a.abs())
                },
            )
        },
    },
    Probe {
        name: "half-constant",
        build: |k, [a, ..]| {
            let a = half(k, a)?;
            let two = k.b.constant(Type::F16, 0x4000);
            let product = k.b.binary(Binary::Multiply, a, two)?;
            single(k, product)
        },
        expect: |[a, ..]| {
            let a = real(a);
            bounded(a, 2000.0, rough(a * 2.0, a.abs()))
        },
    },
];

fn double(kernel: &mut Kernel, value: Value) -> Built {
    let value = float(&mut kernel.b, value)?;
    kernel.b.convert(Conversion::FloatExtend, value, Type::F64)
}

const DOUBLES: &[Probe] = &[
    Probe {
        name: "double-multiply-add",
        build: |k, [a, b, c]| {
            let values = [double(k, a)?, double(k, b)?, double(k, c)?];
            let sum = k.b.ternary(Ternary::MultiplyAdd, values)?;
            k.b.convert(Conversion::FloatTruncate, sum, Type::F32)
        },
        expect: |values| {
            let [a, b, c] = values.map(|bits| f64::from(real(bits)));
            close(a.mul_add(b, c) as f32)
        },
    },
    Probe {
        name: "double-quotient",
        build: |k, [a, b, _]| {
            let (a, b) = (double(k, a)?, double(k, b)?);
            let bias = k.b.constant(Type::F64, 0.125_f64.to_bits());
            let quotient = k.b.binary(Binary::Divide, a, b)?;
            let sum = k.b.binary(Binary::Add, quotient, bias)?;
            k.b.convert(Conversion::FloatTruncate, sum, Type::F32)
        },
        expect: |[a, b, _]| {
            let (a, b) = (f64::from(real(a)), f64::from(real(b)));
            if b == 0.0 {
                Expected::Undefined
            } else {
                close((a / b + 0.125) as f32)
            }
        },
    },
];

const DOUBLE_CONVERSIONS: &[Probe] = &[Probe {
    name: "double-from-integer",
    build: |k, [a, ..]| {
        let value = k.b.convert(Conversion::SignedToFloat, a, Type::F64)?;
        let half = k.b.constant(Type::F64, 0.5_f64.to_bits());
        let value = k.b.binary(Binary::Multiply, value, half)?;
        k.b.convert(Conversion::FloatToSigned, value, Type::I32)
    },
    expect: |[a, ..]| Expected::Exact((f64::from(a as i32) * 0.5) as i32 as u32),
}];

const TINY: &[Probe] = &[
    Probe {
        name: "denormal-scale",
        build: |k, [a, ..]| {
            let a = float(&mut k.b, a)?;
            let two = k.b.float(2.0);
            let value = k.b.binary(Binary::Multiply, a, two)?;
            word_of(&mut k.b, value)
        },
        expect: |[a, ..]| Expected::Exact((real(a) * 2.0).to_bits()),
    },
    Probe {
        name: "denormal-sum",
        build: |k, [a, b, _]| {
            let (a, b) = (float(&mut k.b, a)?, float(&mut k.b, b)?);
            let value = k.b.binary(Binary::Add, a, b)?;
            word_of(&mut k.b, value)
        },
        expect: |[a, b, _]| Expected::Exact((real(a) + real(b)).to_bits()),
    },
];

const FLUSHED: &[Probe] = &[
    Probe {
        name: "flushed-scale",
        build: TINY[0].build,
        expect: |_| Expected::float(0.0),
    },
    Probe {
        name: "flushed-sum",
        build: TINY[1].build,
        expect: |_| Expected::float(0.0),
    },
];

pub fn run(lab: &mut Lab) -> Result<()> {
    let options = Options::default();
    let rows: Vec<[u32; 3]> = EDGES
        .iter()
        .enumerate()
        .flat_map(|(left, a)| {
            EDGES.iter().enumerate().map(move |(right, b)| {
                let c = EDGES[(left * 5 + right * 3) % EDGES.len()];
                [a.to_bits(), b.to_bits(), c.to_bits()]
            })
        })
        .collect();
    probe(lab, "float", REALS, &rows, &options)?;
    if lab.supports_native_half() {
        probe(lab, "float-16", HALVES, &rows, &options)?;
    }
    if lab.supports_doubles() {
        probe(lab, "float-64", DOUBLES, &rows, &options)?;
        lab.on_hardware(|lab| {
            probe(
                lab,
                "double-conversion",
                DOUBLE_CONVERSIONS,
                &rows,
                &options,
            )
        })?;
    }
    let tiny = [[0x1234, 0x4321, 0], [0x0012_3456, 0x0001_0000, 0]];
    for (denormals, probes) in [(Denormals::Preserve, TINY), (Denormals::Flush, FLUSHED)] {
        let options = Options {
            denormals,
            ..options
        };
        let group = format!("denormals-{}", denormals.name());
        probe(lab, &group, probes, &tiny, &options)?;
    }
    Ok(())
}
