use anyhow::Result;
use shader_compiler::shader::{Binary, IntegerComparison, Terminator, Type, Value};

use super::memory::execute;
use crate::Lab;
use crate::kernel::{Built, Kernel};

fn branch(k: &mut Kernel, condition: Value) -> Built<[shader_compiler::shader::BlockId; 2]> {
    let (taken, otherwise) = (k.b.block(), k.b.block());
    k.b.terminate(Terminator::Branch {
        condition,
        taken,
        otherwise,
    });
    Ok([taken, otherwise])
}

fn less(k: &mut Kernel, left: Value, right: Value) -> Built {
    k.b.compare_integer(IntegerComparison::UnsignedLess, left, right)
}

fn collatz(lab: &mut Lab) -> Result<()> {
    execute(
        lab,
        "collatz",
        |k| {
            let entry = k.b.current();
            let start = k.add(k.thread, 1)?;
            let (zero, one) = (k.number(0), k.number(1));
            let (header, body, exit) = (k.b.block(), k.b.block(), k.b.block());
            k.b.terminate(Terminator::Jump(header));
            k.b.enter(header)?;
            let value = k.b.phi(Type::I32);
            let steps = k.b.phi(Type::I32);
            let done = k.b.compare_integer(IntegerComparison::Equal, value, one)?;
            k.b.terminate(Terminator::Branch {
                condition: done,
                taken: exit,
                otherwise: body,
            });
            k.b.enter(body)?;
            let bit = k.b.binary(Binary::And, value, one)?;
            let odd =
                k.b.compare_integer(IntegerComparison::NotEqual, bit, zero)?;
            let [odd_block, even_block] = branch(k, odd)?;
            let join = k.b.block();
            k.b.enter(odd_block)?;
            let tripled = k.scale(value, 3)?;
            let tripled = k.add(tripled, 1)?;
            k.b.terminate(Terminator::Jump(join));
            k.b.enter(even_block)?;
            let halved = k.b.binary(Binary::ShiftRight, value, one)?;
            k.b.terminate(Terminator::Jump(join));
            k.b.enter(join)?;
            let next = k.b.phi(Type::I32);
            k.b.incoming(next, odd_block, tripled)?;
            k.b.incoming(next, even_block, halved)?;
            let more = k.add(steps, 1)?;
            k.b.terminate(Terminator::Jump(header));
            for (phi, first, repeated) in [(value, start, next), (steps, zero, more)] {
                k.b.incoming(phi, entry, first)?;
                k.b.incoming(phi, join, repeated)?;
            }
            k.b.enter(exit)?;
            k.write(steps)
        },
        &[],
        &[],
        |thread| {
            let (mut value, mut steps) = (thread + 1, 0);
            while value != 1 {
                value = if value % 2 == 1 {
                    value * 3 + 1
                } else {
                    value / 2
                };
                steps += 1;
            }
            vec![steps]
        },
    )
}

fn swap(lab: &mut Lab) -> Result<()> {
    execute(
        lab,
        "phi-swap",
        |k| {
            let entry = k.b.current();
            let (zero, seven) = (k.number(0), k.number(7));
            let (body, exit) = (k.b.block(), k.b.block());
            k.b.terminate(Terminator::Jump(body));
            k.b.enter(body)?;
            let [first, second, index] = std::array::from_fn(|_| k.b.phi(Type::I32));
            let next = k.add(index, 1)?;
            let more = less(k, next, k.thread)?;
            for (phi, start, repeated) in [
                (first, k.thread, second),
                (second, seven, first),
                (index, zero, next),
            ] {
                k.b.incoming(phi, entry, start)?;
                k.b.incoming(phi, body, repeated)?;
            }
            k.b.terminate(Terminator::Branch {
                condition: more,
                taken: body,
                otherwise: exit,
            });
            k.b.enter(exit)?;
            k.write(first)?;
            k.write(second)
        },
        &[],
        &[],
        |thread| {
            if thread.max(1) % 2 == 1 {
                vec![thread, 7]
            } else {
                vec![7, thread]
            }
        },
    )
}

fn nested(lab: &mut Lab) -> Result<()> {
    const LIMIT: u32 = 9;
    execute(
        lab,
        "nested-exits",
        |k| {
            let entry = k.b.current();
            let zero = k.number(0);
            let limit = k.number(LIMIT);
            let [outer, inner, check, skip, step, advance, exit] =
                std::array::from_fn(|_| k.b.block());
            k.b.terminate(Terminator::Jump(outer));

            k.b.enter(outer)?;
            let row = k.b.phi(Type::I32);
            let total = k.b.phi(Type::I32);
            let more = less(k, row, limit)?;
            k.b.terminate(Terminator::Branch {
                condition: more,
                taken: inner,
                otherwise: exit,
            });

            k.b.enter(inner)?;
            let column = k.b.phi(Type::I32);
            let sum = k.b.phi(Type::I32);
            let product = k.b.binary(Binary::Multiply, row, column)?;
            let bound = k.add(k.thread, 20)?;
            let overflow = less(k, bound, product)?;
            k.b.terminate(Terminator::Branch {
                condition: overflow,
                taken: exit,
                otherwise: check,
            });

            k.b.enter(check)?;
            let mixed = k.b.binary(Binary::Xor, product, k.thread)?;
            let one = k.number(1);
            let bit = k.b.binary(Binary::And, mixed, one)?;
            let odd = k.b.compare_integer(IntegerComparison::Equal, bit, one)?;
            k.b.terminate(Terminator::Branch {
                condition: odd,
                taken: skip,
                otherwise: step,
            });

            k.b.enter(skip)?;
            let bumped = k.b.binary(Binary::Add, sum, product)?;
            k.b.terminate(Terminator::Jump(step));

            k.b.enter(step)?;
            let merged = k.b.phi(Type::I32);
            k.b.incoming(merged, check, sum)?;
            k.b.incoming(merged, skip, bumped)?;
            let next = k.add(column, 1)?;
            let again = less(k, next, limit)?;
            k.b.terminate(Terminator::Branch {
                condition: again,
                taken: inner,
                otherwise: advance,
            });

            k.b.enter(advance)?;
            let below = k.add(row, 1)?;
            k.b.terminate(Terminator::Jump(outer));

            for (phi, from, value) in [
                (row, entry, zero),
                (row, advance, below),
                (total, entry, zero),
                (total, advance, merged),
                (column, outer, zero),
                (column, step, next),
                (sum, outer, total),
                (sum, step, merged),
            ] {
                k.b.incoming(phi, from, value)?;
            }

            k.b.enter(exit)?;
            let result = k.b.phi(Type::I32);
            k.b.incoming(result, outer, total)?;
            k.b.incoming(result, inner, sum)?;
            k.write(result)
        },
        &[],
        &[],
        |thread| {
            let mut total = 0;
            'outer: for row in 0..LIMIT {
                for column in 0..LIMIT {
                    let product = row * column;
                    if product > thread + 20 {
                        break 'outer;
                    }
                    if (product ^ thread) & 1 == 1 {
                        total += product;
                    }
                }
            }
            vec![total]
        },
    )
}

fn unreachable(lab: &mut Lab) -> Result<()> {
    execute(
        lab,
        "unreachable",
        |k| {
            let entry = k.b.current();
            let (orphan, exit) = (k.b.block(), k.b.block());
            let one = k.number(1);
            let bit = k.b.binary(Binary::And, k.thread, one)?;
            let odd = k.b.compare_integer(IntegerComparison::Equal, bit, one)?;
            k.b.terminate(Terminator::Branch {
                condition: odd,
                taken: exit,
                otherwise: exit,
            });
            k.b.enter(orphan)?;
            let lost = k.add(k.thread, 100)?;
            k.b.terminate(Terminator::Jump(exit));
            k.b.enter(exit)?;
            let value = k.b.phi(Type::I32);
            k.b.incoming(value, entry, k.thread)?;
            k.b.incoming(value, orphan, lost)?;
            k.write(value)
        },
        &[],
        &[],
        |thread| vec![thread],
    )
}

pub fn run(lab: &mut Lab) -> Result<()> {
    collatz(lab)?;
    swap(lab)?;
    nested(lab)?;
    unreachable(lab)
}
