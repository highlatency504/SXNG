use anyhow::{Context, Result, bail, ensure};
use shader_compiler::shader::{Binary, BlockId, IntegerComparison, Stage, Terminator, Type, Value};
use shader_compiler::{Builder, ErrorKind, Options};

use crate::Lab;
use crate::gpu::Dispatch;
use crate::kernel::{Built, COLUMNS, Kernel};

const THREADS: u32 = 64;
const SCAN_LIMIT: u32 = 32;
const NESTING: u32 = 16;
const DIAMONDS: u32 = 32;
const CHAIN: u32 = 300;
const ITERATIONS: u32 = 4096;

type Oracle = fn([u32; 3]) -> Vec<u32>;
type Build = fn(&mut Kernel, [Value; 3]) -> Built<()>;

fn rows() -> Vec<[u32; 3]> {
    (0..THREADS)
        .map(|thread| {
            [
                thread,
                (thread * 37 + 11) % 23,
                thread.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995,
            ]
        })
        .collect()
}

fn compare(k: &mut Kernel, comparison: IntegerComparison, left: Value, right: u32) -> Built {
    let right = k.b.integer(right);
    k.b.compare_integer(comparison, left, right)
}

fn apply(k: &mut Kernel, operation: Binary, left: Value, right: u32) -> Built {
    let right = k.b.integer(right);
    k.b.binary(operation, left, right)
}

fn merge(k: &mut Kernel, incoming: &[(BlockId, Value)]) -> Built {
    let phi = k.b.phi(Type::I32);
    for &(from, value) in incoming {
        k.b.incoming(phi, from, value)?;
    }
    Ok(phi)
}

fn choose(
    k: &mut Kernel,
    condition: Value,
    yes: impl FnOnce(&mut Kernel) -> Built,
    no: impl FnOnce(&mut Kernel) -> Built,
) -> Built {
    let (taken, otherwise, join) = (k.b.block(), k.b.block(), k.b.block());
    k.b.terminate(Terminator::Branch {
        condition,
        taken,
        otherwise,
    });
    k.b.enter(taken)?;
    let first = yes(k)?;
    let first_end = k.b.current();
    k.b.terminate(Terminator::Jump(join));
    k.b.enter(otherwise)?;
    let second = no(k)?;
    let second_end = k.b.current();
    k.b.terminate(Terminator::Jump(join));
    k.b.enter(join)?;
    merge(k, &[(first_end, first), (second_end, second)])
}

fn counted(
    k: &mut Kernel,
    count: Value,
    initial: Value,
    body: impl FnOnce(&mut Kernel, Value, Value) -> Built,
) -> Built<(Value, Value)> {
    let entry = k.b.current();
    let (header, inside, exit) = (k.b.block(), k.b.block(), k.b.block());
    k.b.terminate(Terminator::Jump(header));
    k.b.enter(header)?;
    let index = k.b.phi(Type::I32);
    let state = k.b.phi(Type::I32);
    let zero = k.b.integer(0);
    k.b.incoming(index, entry, zero)?;
    k.b.incoming(state, entry, initial)?;
    let more =
        k.b.compare_integer(IntegerComparison::UnsignedLess, index, count)?;
    k.b.terminate(Terminator::Branch {
        condition: more,
        taken: inside,
        otherwise: exit,
    });
    k.b.enter(inside)?;
    let next_state = body(k, index, state)?;
    let next_index = apply(k, Binary::Add, index, 1)?;
    let latch = k.b.current();
    k.b.terminate(Terminator::Jump(header));
    k.b.incoming(index, latch, next_index)?;
    k.b.incoming(state, latch, next_state)?;
    k.b.enter(exit)?;
    Ok((index, state))
}

fn branches(k: &mut Kernel, [a, b, c]: [Value; 3]) -> Built<()> {
    let odd = apply(k, Binary::And, a, 1)?;
    let odd = compare(k, IntegerComparison::NotEqual, odd, 0)?;
    let diamond = choose(
        k,
        odd,
        |k| apply(k, Binary::Xor, c, 0x55),
        |k| apply(k, Binary::Add, c, 7),
    )?;
    k.write(diamond)?;

    let third = apply(k, Binary::UnsignedRemainder, a, 3)?;
    let third = compare(k, IntegerComparison::Equal, third, 0)?;
    let nested = choose(
        k,
        third,
        |k| {
            let large = compare(k, IntegerComparison::UnsignedGreater, b, 10)?;
            choose(k, large, |k| Ok(k.b.integer(1)), |k| Ok(k.b.integer(2)))
        },
        |k| {
            let negative = compare(k, IntegerComparison::SignedLess, c, 0)?;
            choose(k, negative, |k| Ok(k.b.integer(3)), |k| Ok(k.b.integer(4)))
        },
    )?;
    k.write(nested)?;

    let shared = k.b.block();
    let positive = compare(k, IntegerComparison::UnsignedGreater, b, 5)?;
    let doubled = apply(k, Binary::Multiply, b, 2)?;
    let before = k.b.current();
    k.b.terminate(Terminator::Branch {
        condition: positive,
        taken: shared,
        otherwise: shared,
    });
    k.b.enter(shared)?;
    let same = merge(k, &[(before, doubled)])?;
    k.write(same)?;

    let always = k.b.boolean(true);
    let uniform = choose(
        k,
        always,
        |k| apply(k, Binary::Add, a, 100),
        |k| Ok(k.b.integer(0)),
    )?;
    k.write(uniform)?;

    let orphan = k.b.block();
    let current = k.b.current();
    k.b.enter(orphan)?;
    k.b.terminate(Terminator::Return);
    k.b.enter(current)?;
    Ok(())
}

fn branches_oracle([a, b, c]: [u32; 3]) -> Vec<u32> {
    let diamond = if a & 1 != 0 {
        c ^ 0x55
    } else {
        c.wrapping_add(7)
    };
    let nested = match (a % 3 == 0, b > 10, (c as i32) < 0) {
        (true, true, _) => 1,
        (true, false, _) => 2,
        (false, _, true) => 3,
        (false, _, false) => 4,
    };
    vec![diamond, nested, b * 2, a + 100]
}

fn loops(k: &mut Kernel, [a, b, c]: [Value; 3]) -> Built<()> {
    let zero = k.b.integer(0);
    let (index, sum) = counted(k, b, zero, |k, index, sum| {
        let product = k.b.binary(Binary::Multiply, index, a)?;
        k.b.binary(Binary::Add, sum, product)
    })?;
    k.write(sum)?;
    k.write(index)?;

    let outer = apply(k, Binary::UnsignedRemainder, a, 5)?;
    let inner = apply(k, Binary::UnsignedRemainder, b, 7)?;
    let (_, total) = counted(k, outer, zero, |k, i, total| {
        let (_, total) = counted(k, inner, total, |k, j, total| {
            let scaled = apply(k, Binary::Multiply, i, 7)?;
            let term = k.b.binary(Binary::Add, scaled, j)?;
            k.b.binary(Binary::Add, total, term)
        })?;
        Ok(total)
    })?;
    k.write(total)?;

    let entry = k.b.current();
    let (header, check, bit, late, latch) = (
        k.b.block(),
        k.b.block(),
        k.b.block(),
        k.b.block(),
        k.b.block(),
    );
    let (limit, equal, found, join) = (k.b.block(), k.b.block(), k.b.block(), k.b.block());
    k.b.terminate(Terminator::Jump(header));
    k.b.enter(header)?;
    let index = k.b.phi(Type::I32);
    k.b.incoming(index, entry, zero)?;
    let exhausted = compare(
        k,
        IntegerComparison::UnsignedGreaterEqual,
        index,
        SCAN_LIMIT,
    )?;
    k.b.terminate(Terminator::Branch {
        condition: exhausted,
        taken: limit,
        otherwise: check,
    });
    k.b.enter(check)?;
    let matched = k.b.compare_integer(IntegerComparison::Equal, index, b)?;
    k.b.terminate(Terminator::Branch {
        condition: matched,
        taken: equal,
        otherwise: bit,
    });
    k.b.enter(bit)?;
    let position = apply(k, Binary::And, index, 31)?;
    let shifted = k.b.binary(Binary::ShiftRight, c, position)?;
    let flag = apply(k, Binary::And, shifted, 1)?;
    let set = compare(k, IntegerComparison::Equal, flag, 1)?;
    k.b.terminate(Terminator::Branch {
        condition: set,
        taken: late,
        otherwise: latch,
    });
    k.b.enter(late)?;
    let past = compare(k, IntegerComparison::UnsignedGreater, index, 3)?;
    k.b.terminate(Terminator::Branch {
        condition: past,
        taken: found,
        otherwise: latch,
    });
    k.b.enter(latch)?;
    let next = apply(k, Binary::Add, index, 1)?;
    k.b.terminate(Terminator::Jump(header));
    k.b.incoming(index, latch, next)?;
    k.b.enter(limit)?;
    let none = k.b.integer(9999);
    k.b.terminate(Terminator::Jump(join));
    k.b.enter(equal)?;
    let twice = apply(k, Binary::Multiply, index, 2)?;
    k.b.terminate(Terminator::Jump(join));
    k.b.enter(found)?;
    let offset = apply(k, Binary::Add, index, 1000)?;
    k.b.terminate(Terminator::Jump(join));
    k.b.enter(join)?;
    let exit = merge(k, &[(limit, none), (equal, twice), (found, offset)])?;
    k.write(exit)
}

fn loops_oracle([a, b, c]: [u32; 3]) -> Vec<u32> {
    let sum = (0..b).fold(0u32, |sum, index| sum.wrapping_add(index.wrapping_mul(a)));
    let total = (0..a % 5).fold(0u32, |total, i| {
        (0..b % 7).fold(total, |total, j| total.wrapping_add(i * 7 + j))
    });
    let exit = (0..SCAN_LIMIT)
        .find_map(|index| {
            if index == b {
                Some(index * 2)
            } else if (c >> (index & 31)) & 1 == 1 && index > 3 {
                Some(index + 1000)
            } else {
                None
            }
        })
        .unwrap_or(9999);
    vec![sum, b, total, exit]
}

fn nested(k: &mut Kernel, a: Value, depth: u32) -> Built {
    if depth == NESTING {
        return Ok(k.b.integer(NESTING));
    }
    let deeper = compare(k, IntegerComparison::UnsignedGreater, a, depth)?;
    choose(
        k,
        deeper,
        |k| nested(k, a, depth + 1),
        |k| Ok(k.b.integer(depth)),
    )
}

fn limits(k: &mut Kernel, [a, _, c]: [Value; 3]) -> Built<()> {
    let reached = nested(k, a, 0)?;
    k.write(reached)?;

    let mut bits = k.b.integer(0);
    for position in 0..DIAMONDS {
        let shifted = apply(k, Binary::ShiftRight, c, position)?;
        let flag = apply(k, Binary::And, shifted, 1)?;
        let set = compare(k, IntegerComparison::Equal, flag, 1)?;
        let current = bits;
        bits = choose(
            k,
            set,
            |k| apply(k, Binary::Add, current, position),
            |_| Ok(current),
        )?;
    }
    k.write(bits)?;

    let mut chained = a;
    for _ in 0..CHAIN {
        let next = k.b.block();
        chained = apply(k, Binary::Add, chained, 1)?;
        k.b.terminate(Terminator::Jump(next));
        k.b.enter(next)?;
    }
    k.write(chained)?;

    let count = k.b.integer(ITERATIONS);
    let (_, state) = counted(k, count, c, |k, _, state| {
        let scaled = apply(k, Binary::Multiply, state, 1_664_525)?;
        apply(k, Binary::Add, scaled, 1_013_904_223)
    })?;
    k.write(state)
}

fn limits_oracle([a, _, c]: [u32; 3]) -> Vec<u32> {
    let bits = (0..DIAMONDS)
        .filter(|position| (c >> position) & 1 == 1)
        .sum::<u32>();
    let state = (0..ITERATIONS).fold(c, |state, _| {
        state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)
    });
    vec![a.min(NESTING), bits, a + CHAIN, state]
}

fn execute(lab: &mut Lab, name: &str, build: Build, oracle: Oracle) -> Result<()> {
    let options = Options::default();
    let rows = rows();
    let shader = (|| {
        let mut kernel = Kernel::new(THREADS)?;
        let operands = [
            kernel.operand(0, 3)?,
            kernel.operand(1, 3)?,
            kernel.operand(2, 3)?,
        ];
        build(&mut kernel, operands)?;
        kernel.finish(&options)
    })()
    .with_context(|| format!("compile control-flow/{name}"))?;
    let input: Vec<u32> = rows.iter().flatten().copied().collect();
    let Some(output) = lab.dispatch(
        &format!("control-flow-{name}"),
        &Dispatch {
            shader: &shader,
            input: &input,
            output: THREADS as usize * COLUMNS as usize,
            groups: 1,
            ..Dispatch::default()
        },
    )?
    else {
        return Ok(());
    };
    for (thread, row) in rows.iter().enumerate() {
        let expected = oracle(*row);
        let start = thread * COLUMNS as usize;
        let found = &output[start..start + expected.len()];
        ensure!(
            found == expected.as_slice(),
            "control-flow/{name}: thread {thread} input {row:08x?} produced {found:08x?}, expected {expected:08x?}"
        );
    }
    Ok(())
}

fn rejected(
    name: &str,
    expected: fn(&ErrorKind) -> bool,
    build: fn(&mut Builder) -> Built<()>,
) -> Result<()> {
    let mut b = Builder::new(Stage::Compute {
        thread_group: [1, 1, 1],
    });
    let outcome =
        build(&mut b).and_then(|()| shader_compiler::compile(&b.finish(), &Options::default()));
    match outcome {
        Err(error) if expected(&error.kind) => Ok(()),
        Err(error) => bail!("control-flow/{name}: unexpected error {error}"),
        Ok(_) => bail!("control-flow/{name}: compiled an invalid shader"),
    }
}

fn diamond_parts(b: &mut Builder) -> Built<(BlockId, BlockId, BlockId)> {
    let (taken, otherwise, join) = (b.block(), b.block(), b.block());
    let condition = b.boolean(true);
    b.terminate(Terminator::Branch {
        condition,
        taken,
        otherwise,
    });
    for block in [taken, otherwise] {
        b.enter(block)?;
        b.terminate(Terminator::Jump(join));
    }
    b.enter(join)?;
    Ok((taken, otherwise, join))
}

fn diagnostics() -> Result<()> {
    rejected(
        "irreducible",
        |kind| matches!(kind, ErrorKind::IrreducibleControlFlow),
        |b| {
            let (first, second, exit) = (b.block(), b.block(), b.block());
            let condition = b.boolean(true);
            b.terminate(Terminator::Branch {
                condition,
                taken: first,
                otherwise: second,
            });
            b.enter(first)?;
            b.terminate(Terminator::Jump(second));
            b.enter(second)?;
            b.terminate(Terminator::Branch {
                condition,
                taken: first,
                otherwise: exit,
            });
            b.enter(exit)?;
            b.terminate(Terminator::Return);
            Ok(())
        },
    )?;
    rejected(
        "entry-predecessor",
        |kind| matches!(kind, ErrorKind::EntryPredecessor),
        |b| {
            let (body, exit) = (b.block(), b.block());
            b.terminate(Terminator::Jump(body));
            b.enter(body)?;
            let condition = b.boolean(false);
            b.terminate(Terminator::Branch {
                condition,
                taken: BlockId(0),
                otherwise: exit,
            });
            b.enter(exit)?;
            b.terminate(Terminator::Return);
            Ok(())
        },
    )?;
    rejected(
        "phi-missing-edge",
        |kind| matches!(kind, ErrorKind::PhiMismatch(_)),
        |b| {
            let (taken, _, _) = diamond_parts(b)?;
            let phi = b.phi(Type::I32);
            let one = b.integer(1);
            b.incoming(phi, taken, one)?;
            b.terminate(Terminator::Return);
            Ok(())
        },
    )?;
    rejected(
        "phi-type",
        |kind| {
            matches!(
                kind,
                ErrorKind::TypeMismatch { .. } | ErrorKind::PhiMismatch(_)
            )
        },
        |b| {
            let (taken, otherwise, _) = diamond_parts(b)?;
            let phi = b.phi(Type::I32);
            let (one, half) = (b.integer(1), b.float(0.5));
            b.incoming(phi, taken, one)?;
            b.incoming(phi, otherwise, half)?;
            b.terminate(Terminator::Return);
            Ok(())
        },
    )?;
    rejected(
        "undominated-use",
        |kind| matches!(kind, ErrorKind::UndominatedUse(_)),
        |b| {
            let (taken, otherwise, join) = (b.block(), b.block(), b.block());
            let condition = b.boolean(true);
            b.terminate(Terminator::Branch {
                condition,
                taken,
                otherwise,
            });
            b.enter(taken)?;
            let one = b.integer(1);
            let local = b.binary(Binary::Add, one, one)?;
            b.terminate(Terminator::Jump(join));
            b.enter(otherwise)?;
            b.terminate(Terminator::Jump(join));
            b.enter(join)?;
            b.binary(Binary::Add, local, one)?;
            b.terminate(Terminator::Return);
            Ok(())
        },
    )?;
    rejected(
        "missing-terminator",
        |kind| matches!(kind, ErrorKind::MissingTerminator),
        |b| {
            let next = b.block();
            b.terminate(Terminator::Jump(next));
            Ok(())
        },
    )?;
    rejected(
        "unknown-block",
        |kind| matches!(kind, ErrorKind::UnknownBlock(_)),
        |b| {
            b.terminate(Terminator::Jump(BlockId(999)));
            Ok(())
        },
    )?;
    rejected(
        "integer-condition",
        |kind| {
            matches!(
                kind,
                ErrorKind::TypeMismatch {
                    expected: Type::Bool,
                    ..
                }
            )
        },
        |b| {
            let (taken, otherwise) = (b.block(), b.block());
            let condition = b.integer(1);
            b.terminate(Terminator::Branch {
                condition,
                taken,
                otherwise,
            });
            for block in [taken, otherwise] {
                b.enter(block)?;
                b.terminate(Terminator::Return);
            }
            Ok(())
        },
    )
}

pub fn run(lab: &mut Lab) -> Result<()> {
    diagnostics()?;
    execute(lab, "branches", branches, branches_oracle)?;
    execute(lab, "loops", loops, loops_oracle)?;
    execute(lab, "limits", limits, limits_oracle)
}
