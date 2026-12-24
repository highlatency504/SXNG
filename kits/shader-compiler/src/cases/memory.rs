use anyhow::{Context, Result, ensure};
use shader_compiler::Options;
use shader_compiler::shader::{
    Access, AtomicOperation, AtomicTarget, Axis, Barrier, Binary, BufferLayout, Builtin, Component,
    Conversion, IntegerComparison, Operation, Resource, ResourceAccess, ResourceKind, Texel, Type,
    Unary, Value,
};

use crate::Lab;
use crate::gpu::Dispatch;
use crate::kernel::{Built, COLUMNS, CONSTANT_ROWS, Kernel, WRITE, bindings};

const THREADS: u32 = 32;

pub fn execute(
    lab: &mut Lab,
    name: &str,
    build: impl FnOnce(&mut Kernel) -> Built<()>,
    constants: &[u32],
    input: &[u32],
    expect: impl Fn(u32) -> Vec<u32>,
) -> Result<()> {
    let compile = || {
        let mut kernel = Kernel::new(THREADS)?;
        build(&mut kernel)?;
        kernel.finish(&Options::default())
    };
    let shader = compile().with_context(|| format!("compile {name}"))?;
    let Some(output) = lab.dispatch(
        name,
        &Dispatch {
            shader: &shader,
            constants,
            input,
            output: (THREADS * COLUMNS) as usize,
            groups: 1,
        },
    )?
    else {
        return Ok(());
    };
    for thread in 0..THREADS {
        let row = &output[(thread * COLUMNS) as usize..];
        let expected = expect(thread);
        ensure!(
            row[..expected.len()] == expected,
            "{name}: thread {thread} produced {:08x?}, expected {expected:08x?}",
            &row[..expected.len()]
        );
    }
    Ok(())
}

fn pattern(count: u32) -> Vec<u32> {
    (0..count)
        .map(|index| index.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995)
        .collect()
}

fn raw(lab: &mut Lab) -> Result<()> {
    let input = pattern(THREADS * 4 + 4);
    let source = input.clone();
    execute(
        lab,
        "raw-vectors",
        |k| {
            let address = k.scale(k.thread, 16)?;
            let buffer = k.access(k.input);
            for count in 1..=4_u8 {
                let results = k.b.emit(Operation::LoadBuffer {
                    buffer,
                    address: vec![address],
                    ty: Type::I32,
                    count,
                })?;
                let mut sum = k.number(0);
                for value in results {
                    sum = k.b.binary(Binary::Add, sum, value)?;
                }
                k.write(sum)?;
            }
            let output = k.access(k.output);
            let address = k.scale(k.thread, COLUMNS * 4)?;
            let address = k.add(address, 16)?;
            let words = (0..3).map(|value| k.number(value + 7)).collect();
            k.b.emit(Operation::StoreBuffer {
                buffer: output,
                address: vec![address],
                values: words,
            })?;
            Ok(())
        },
        &[],
        &input,
        move |thread| {
            let row = &source[thread as usize * 4..][..4];
            let mut expected: Vec<u32> = (1..=4)
                .map(|count| {
                    row[..count]
                        .iter()
                        .fold(0_u32, |sum, v| sum.wrapping_add(*v))
                })
                .collect();
            expected.extend([7, 8, 9]);
            expected
        },
    )
}

fn narrow(lab: &mut Lab) -> Result<()> {
    let input = pattern(THREADS + 1);
    let source = input.clone();
    execute(
        lab,
        "raw-16",
        |k| {
            let address = k.scale(k.thread, 2)?;
            let buffer = k.access(k.input);
            let [low, high] = k.b.values(Operation::LoadBuffer {
                buffer,
                address: vec![address],
                ty: Type::I16,
                count: 2,
            })?;
            k.write(low)?;
            k.write(high)?;
            let row = k.scale(k.thread, COLUMNS * 4)?;
            let address = k.add(row, 8)?;
            let output = k.access(k.output);
            k.b.emit(Operation::StoreBuffer {
                buffer: output,
                address: vec![address],
                values: vec![high, low],
            })?;
            Ok(())
        },
        &[],
        &input,
        move |thread| {
            let half = |index: u32| source[index as usize / 2] >> (index % 2 * 16) & 0xffff;
            let (low, high) = (half(thread), half(thread + 1));
            vec![low, high, high | low << 16]
        },
    )
}

fn wide(lab: &mut Lab) -> Result<()> {
    let input = pattern(THREADS * 2 + 2);
    let source = input.clone();
    execute(
        lab,
        "raw-64",
        |k| {
            let address = k.scale(k.thread, 8)?;
            let buffer = k.access(k.input);
            let value = k.b.value(Operation::LoadBuffer {
                buffer,
                address: vec![address],
                ty: Type::I64,
                count: 1,
            })?;
            let one = k.b.constant(Type::I64, 0x1_0000_0001);
            let value = k.b.binary(Binary::Add, value, one)?;
            let address = k.scale(k.thread, COLUMNS * 4)?;
            let output = k.access(k.output);
            k.b.emit(Operation::StoreBuffer {
                buffer: output,
                address: vec![address],
                values: vec![value],
            })?;
            Ok(())
        },
        &[],
        &input,
        move |thread| {
            let row = &source[thread as usize * 2..][..2];
            let value = (u64::from(row[1]) << 32 | u64::from(row[0])).wrapping_add(0x1_0000_0001);
            vec![value as u32, (value >> 32) as u32]
        },
    )
}

fn constants(lab: &mut Lab) -> Result<()> {
    let constants = pattern(CONSTANT_ROWS * 4);
    let source = constants.clone();
    execute(
        lab,
        "constants",
        |k| {
            let buffer = k.access(k.constants);
            let mask = k.number(CONSTANT_ROWS - 1);
            let row = k.b.binary(Binary::And, k.thread, mask)?;
            for row in [row, k.number(3)] {
                for value in k.b.emit(Operation::LoadConstants {
                    buffer,
                    row,
                    ty: Type::I32,
                })? {
                    k.write(value)?;
                }
            }
            Ok(())
        },
        &constants,
        &[],
        move |thread| {
            let row = (thread % CONSTANT_ROWS) as usize;
            [&source[row * 4..][..4], &source[12..16]].concat()
        },
    )
}

fn structured(lab: &mut Lab) -> Result<()> {
    const STRIDE: u32 = 12;
    let input = pattern(THREADS * 3);
    let source = input.clone();
    let layout = BufferLayout::Structured { stride: STRIDE };
    execute(
        lab,
        "structured",
        |k| {
            let mut b = shader_compiler::Builder::new(shader_compiler::shader::Stage::Compute {
                thread_group: [THREADS, 1, 1],
            });
            for (register, access) in [(0, Access::Read), (0, WRITE)] {
                b.resource(Resource {
                    kind: ResourceKind::Buffer { layout, access },
                    space: 0,
                    register,
                    count: Some(1),
                });
            }
            let thread = b.value(Operation::Builtin(Builtin::ThreadId(Axis::X)))?;
            let index = b.integer(0);
            let access = |resource| ResourceAccess {
                resource: shader_compiler::shader::ResourceId(resource),
                index,
                non_uniform: false,
            };
            let offset = b.integer(4);
            let [first, second] = b.values(Operation::LoadBuffer {
                buffer: access(0),
                address: vec![thread, offset],
                ty: Type::I32,
                count: 2,
            })?;
            let shift = b.integer(8);
            let base = b.binary(Binary::ShiftLeft, thread, shift)?;
            let stride = b.integer(STRIDE);
            let element = b.binary(Binary::UnsignedDivide, base, stride)?;
            let offset = b.binary(Binary::UnsignedRemainder, base, stride)?;
            b.emit(Operation::StoreBuffer {
                buffer: access(1),
                address: vec![element, offset],
                values: vec![first],
            })?;
            let word = b.integer(4);
            let base = b.binary(Binary::Add, base, word)?;
            let element = b.binary(Binary::UnsignedDivide, base, stride)?;
            let offset = b.binary(Binary::UnsignedRemainder, base, stride)?;
            b.emit(Operation::StoreBuffer {
                buffer: access(1),
                address: vec![element, offset],
                values: vec![second],
            })?;
            k.b = b;
            Ok(())
        },
        &[],
        &input,
        move |thread| source[thread as usize * 3 + 1..][..2].to_vec(),
    )
}

fn typed(lab: &mut Lab) -> Result<()> {
    let input = pattern(THREADS * 4);
    let source = input.clone();
    execute(
        lab,
        "typed",
        |k| {
            let texel = |count| Texel {
                component: Component::Unsigned32,
                count,
            };
            let input = k.b.resource(Resource {
                kind: ResourceKind::Buffer {
                    layout: BufferLayout::Typed(texel(4)),
                    access: Access::Read,
                },
                space: 0,
                register: 7,
                count: Some(1),
            });
            let output = k.b.resource(Resource {
                kind: ResourceKind::Buffer {
                    layout: BufferLayout::Typed(texel(1)),
                    access: Access::Write { coherent: true },
                },
                space: 0,
                register: 2,
                count: Some(1),
            });
            let buffer = k.access(input);
            let values = k.b.values::<4>(Operation::LoadBuffer {
                buffer,
                address: vec![k.thread],
                ty: Type::I32,
                count: 4,
            })?;
            let row = k.scale(k.thread, COLUMNS)?;
            let buffer = k.access(output);
            for (column, value) in values.into_iter().rev().enumerate() {
                let index = k.add(row, column as u32)?;
                k.b.emit(Operation::StoreBuffer {
                    buffer,
                    address: vec![index],
                    values: vec![value; 4],
                })?;
            }
            let address = k.add(row, 4)?;
            for (operation, value) in [(AtomicOperation::Exchange, 40), (AtomicOperation::Add, 2)] {
                let value = k.number(value);
                k.b.emit(Operation::Atomic {
                    operation,
                    target: AtomicTarget::Resource {
                        access: buffer,
                        address: vec![address],
                    },
                    value,
                })?;
            }
            Ok(())
        },
        &[],
        &input,
        move |thread| {
            let mut row = source[thread as usize * 4..][..4].to_vec();
            row.reverse();
            row.push(42);
            row
        },
    )
}

const ATOMICS: [(AtomicOperation, u32); 9] = [
    (AtomicOperation::Add, 5),
    (AtomicOperation::And, u32::MAX),
    (AtomicOperation::Or, 0),
    (AtomicOperation::Xor, 0),
    (AtomicOperation::SignedMinimum, 100),
    (AtomicOperation::SignedMaximum, 0xffff_ff00),
    (AtomicOperation::UnsignedMinimum, 0xffff_ff00),
    (AtomicOperation::UnsignedMaximum, 3),
    (AtomicOperation::Exchange, 9),
];

fn reduce(operation: AtomicOperation, mut value: u32) -> u32 {
    for thread in 0..THREADS {
        value = match operation {
            AtomicOperation::Add => value.wrapping_add(thread + 1),
            AtomicOperation::And => value & !(1 << (thread % 8)),
            AtomicOperation::Or => value | 1 << thread,
            AtomicOperation::Xor => value ^ (3 << (thread % 30)),
            AtomicOperation::SignedMinimum => (value as i32).min(thread as i32 - 7) as u32,
            AtomicOperation::SignedMaximum => (value as i32).max(thread as i32 - 7) as u32,
            AtomicOperation::UnsignedMinimum => value.min(thread.wrapping_sub(7)),
            AtomicOperation::UnsignedMaximum => value.max(thread.wrapping_sub(7)),
            AtomicOperation::Exchange => 77,
        };
    }
    value
}

fn contribution(k: &mut Kernel, operation: AtomicOperation) -> Built {
    let thread = k.thread;
    let modulo = |k: &mut Kernel, divisor| {
        let divisor = k.number(divisor);
        k.b.binary(Binary::UnsignedRemainder, thread, divisor)
    };
    match operation {
        AtomicOperation::Add => k.add(thread, 1),
        AtomicOperation::And => {
            let amount = modulo(k, 8)?;
            let one = k.number(1);
            let bit = k.b.binary(Binary::ShiftLeft, one, amount)?;
            let ones = k.number(u32::MAX);
            k.b.binary(Binary::Xor, bit, ones)
        }
        AtomicOperation::Or => {
            let one = k.number(1);
            k.b.binary(Binary::ShiftLeft, one, thread)
        }
        AtomicOperation::Xor => {
            let amount = modulo(k, 30)?;
            let three = k.number(3);
            k.b.binary(Binary::ShiftLeft, three, amount)
        }
        AtomicOperation::Exchange => Ok(k.number(77)),
        _ => k.add(thread, 7_u32.wrapping_neg()),
    }
}

fn barrier(k: &mut Kernel) -> Built<()> {
    k.b.emit(Operation::Barrier(Barrier {
        synchronize_group: true,
        global_resources: true,
        group_resources: false,
        shared_memory: true,
    }))
    .map(|_| ())
}

fn atomics(lab: &mut Lab, shared: bool) -> Result<()> {
    let expected: Vec<u32> = ATOMICS
        .iter()
        .map(|&(operation, initial)| reduce(operation, initial))
        .chain([THREADS * (THREADS - 1) / 2])
        .collect();
    let columns = ATOMICS.len() as u32;
    execute(
        lab,
        if shared {
            "atomics-shared"
        } else {
            "atomics-buffer"
        },
        |k| {
            if shared {
                k.b.shared_words(columns + 1);
            }
            let output = k.access(k.output);
            let target = |k: &mut Kernel, column: u32| {
                if shared {
                    AtomicTarget::Shared(k.number(column))
                } else {
                    AtomicTarget::Resource {
                        access: output,
                        address: vec![k.number((COLUMNS * (THREADS - 1) + 32 + column) * 4)],
                    }
                }
            };
            for (column, &(_, initial)) in ATOMICS.iter().enumerate() {
                let value = k.number(initial);
                let target = target(k, column as u32);
                k.b.emit(Operation::Atomic {
                    operation: AtomicOperation::Exchange,
                    target,
                    value,
                })?;
            }
            let zero = k.number(0);
            let last = target(k, columns);
            k.b.emit(Operation::Atomic {
                operation: AtomicOperation::Exchange,
                target: last.clone(),
                value: zero,
            })?;
            barrier(k)?;
            for (column, &(operation, _)) in ATOMICS.iter().enumerate() {
                let value = contribution(k, operation)?;
                let target = target(k, column as u32);
                k.b.emit(Operation::Atomic {
                    operation,
                    target,
                    value,
                })?;
            }
            compare_exchange_sum(k, &last)?;
            barrier(k)?;
            for column in 0..=columns {
                let value = match target(k, column) {
                    AtomicTarget::Shared(address) => k.b.value(Operation::LoadShared(address))?,
                    AtomicTarget::Resource { access, address } => {
                        k.b.value(Operation::LoadBuffer {
                            buffer: access,
                            address,
                            ty: Type::I32,
                            count: 1,
                        })?
                    }
                };
                k.write(value)?;
            }
            Ok(())
        },
        &[],
        &[],
        |_| expected.clone(),
    )
}

fn compare_exchange_sum(k: &mut Kernel, target: &AtomicTarget) -> Built<()> {
    use shader_compiler::shader::Terminator;
    let entry = k.b.current();
    let (body, exit) = (k.b.block(), k.b.block());
    k.b.terminate(Terminator::Jump(body));
    k.b.enter(body)?;
    let expected = k.b.phi(Type::I32);
    let value = k.b.binary(Binary::Add, expected, k.thread)?;
    let found = k.b.value(Operation::CompareExchange {
        target: target.clone(),
        expected,
        value,
    })?;
    let matched =
        k.b.compare_integer(IntegerComparison::Equal, found, expected)?;
    let zero = k.number(0);
    k.b.incoming(expected, entry, zero)?;
    k.b.incoming(expected, body, found)?;
    k.b.terminate(Terminator::Branch {
        condition: matched,
        taken: exit,
        otherwise: body,
    });
    k.b.enter(exit)
}

fn builtins(lab: &mut Lab) -> Result<()> {
    let compile = || -> Built<Vec<u8>> {
        let mut b = shader_compiler::Builder::new(shader_compiler::shader::Stage::Compute {
            thread_group: [4, 2, 3],
        });
        let (_, output, _) = bindings(&mut b);
        let mut values: Vec<Value> = Vec::new();
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            for builtin in [
                Builtin::ThreadId(axis),
                Builtin::GroupId(axis),
                Builtin::GroupThreadId(axis),
            ] {
                values.push(b.value(Operation::Builtin(builtin))?);
            }
        }
        let index = b.value(Operation::Builtin(Builtin::GroupIndex))?;
        let threads = b.integer(24);
        let row = b.ternary(
            shader_compiler::shader::Ternary::MultiplyAdd,
            [values[1], threads, index],
        )?;
        values.push(index);
        let width = b.integer(COLUMNS * 4);
        let base = b.binary(Binary::Multiply, row, width)?;
        let buffer = crate::kernel::access(&mut b, output);
        for (column, value) in values.into_iter().enumerate() {
            let offset = b.integer(column as u32 * 4);
            let address = b.binary(Binary::Add, base, offset)?;
            b.emit(Operation::StoreBuffer {
                buffer,
                address: vec![address],
                values: vec![value],
            })?;
        }
        b.terminate(shader_compiler::shader::Terminator::Return);
        shader_compiler::compile(&b.finish(), &Options::default())
    };
    let shader = compile().context("compile builtins")?;
    let Some(output) = lab.dispatch(
        "builtins",
        &Dispatch {
            shader: &shader,
            output: (2 * 24 * COLUMNS) as usize,
            groups: 2,
            ..Dispatch::default()
        },
    )?
    else {
        return Ok(());
    };
    for group in 0..2 {
        for index in 0..24 {
            let [x, y, z] = [index % 4, index / 4 % 2, index / 8];
            let row = &output[((group * 24 + index) * COLUMNS) as usize..][..10];
            let expected = [group * 4 + x, group, x, y, 0, y, z, 0, z, index];
            ensure!(row == expected, "builtins: {row:?}, expected {expected:?}");
        }
    }
    Ok(())
}

fn unused(lab: &mut Lab) -> Result<()> {
    execute(
        lab,
        "dead-code",
        |k| {
            let unused = k.b.convert(Conversion::ZeroExtend, k.thread, Type::I64)?;
            k.b.unary(Unary::Negate, unused)?;
            k.write(k.thread)
        },
        &[],
        &[],
        |thread| vec![thread],
    )
}

pub fn run(lab: &mut Lab) -> Result<()> {
    raw(lab)?;
    if lab.supports_native_half() {
        narrow(lab)?;
    }
    if lab.supports_wide_integers() {
        wide(lab)?;
    }
    constants(lab)?;
    structured(lab)?;
    typed(lab)?;
    atomics(lab, true)?;
    atomics(lab, false)?;
    builtins(lab)?;
    unused(lab)
}
