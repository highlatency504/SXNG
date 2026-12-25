use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use shader_compiler::shader::{
    Binary, Builtin, Conversion, IntegerComparison, Operation, QuadDirection, Reduction, Scan,
    Type, Unary, Value,
};
use shader_compiler::{Options, WaveSize};

use crate::Lab;
use crate::gpu::Dispatch;
use crate::kernel::{Built, COLUMNS, Kernel};

const THREADS: u32 = 128;
const GROUPS: u32 = 2;

struct Lane {
    thread: u32,
    index: u32,
}

type Fold = fn(&[Lane], &Lane) -> u32;

struct Column {
    name: &'static str,
    build: fn(&mut Kernel) -> Built,
    expect: Fold,
}

const fn odd(thread: u32) -> bool {
    thread % 2 == 1
}

const fn sample(thread: u32) -> u32 {
    thread.wrapping_mul(0x9e37_79b9)
}

fn oddness(k: &mut Kernel) -> Built {
    let one = k.number(1);
    let bit = k.b.binary(Binary::And, k.thread, one)?;
    k.b.compare_integer(IntegerComparison::Equal, bit, one)
}

fn sampled(k: &mut Kernel) -> Built {
    k.scale(k.thread, 0x9e37_79b9)
}

fn reduce(k: &mut Kernel, reduction: Reduction, value: Value) -> Built {
    k.b.value(Operation::Reduce(reduction, value))
}

macro_rules! reduction {
    ($name:literal, $reduction:ident, $initial:expr, |$total:ident, $value:ident| $next:expr) => {
        Column {
            name: $name,
            build: |k| {
                let value = sampled(k)?;
                reduce(k, Reduction::$reduction, value)
            },
            expect: |lanes, _| {
                lanes.iter().fold($initial, |$total: u32, lane| {
                    let $value = sample(lane.thread);
                    $next
                })
            },
        }
    };
}

fn neighbour(lanes: &[Lane], lane: &Lane, index: u32) -> u32 {
    lanes
        .iter()
        .find(|other| other.index == lane.index / 4 * 4 + index)
        .map_or(u32::MAX, |other| other.thread)
}

const COLUMN_TABLE: &[Column] = &[
    Column {
        name: "first-lane",
        build: |k| k.b.value(Operation::IsFirstLane),
        expect: |lanes, lane| u32::from(lanes[0].index == lane.index),
    },
    Column {
        name: "any",
        build: |k| {
            let last = k.number(THREADS - 1);
            let found =
                k.b.compare_integer(IntegerComparison::Equal, k.thread, last)?;
            k.b.value(Operation::AnyLane(found))
        },
        expect: |lanes, _| u32::from(lanes.iter().any(|lane| lane.thread == THREADS - 1)),
    },
    Column {
        name: "all",
        build: |k| {
            let last = k.number(THREADS - 1);
            let differs =
                k.b.compare_integer(IntegerComparison::NotEqual, k.thread, last)?;
            k.b.value(Operation::AllLanes(differs))
        },
        expect: |lanes, _| u32::from(lanes.iter().all(|lane| lane.thread != THREADS - 1)),
    },
    Column {
        name: "ballot-low",
        build: |k| {
            let odd = oddness(k)?;
            k.b.values::<4>(Operation::Ballot(odd)).map(|mask| mask[0])
        },
        expect: |lanes, _| ballot(lanes) as u32,
    },
    Column {
        name: "ballot-high",
        build: |k| {
            let odd = oddness(k)?;
            k.b.values::<4>(Operation::Ballot(odd)).map(|mask| mask[1])
        },
        expect: |lanes, _| (ballot(lanes) >> 32) as u32,
    },
    Column {
        name: "count",
        build: |k| {
            let odd = oddness(k)?;
            k.b.value(Operation::CountLanes(odd))
        },
        expect: |lanes, _| lanes.iter().filter(|lane| odd(lane.thread)).count() as u32,
    },
    Column {
        name: "count-previous",
        build: |k| {
            let odd = oddness(k)?;
            k.b.value(Operation::CountPreviousLanes(odd))
        },
        expect: |lanes, lane| {
            lanes
                .iter()
                .filter(|other| other.index < lane.index && odd(other.thread))
                .count() as u32
        },
    },
    Column {
        name: "read-lane",
        build: |k| {
            let lane = k.number(1);
            k.b.value(Operation::ReadLane {
                value: k.thread,
                lane,
            })
        },
        expect: |lanes, _| lanes[1].thread,
    },
    Column {
        name: "scan",
        build: |k| k.b.value(Operation::Scan(Scan::Sum, k.thread)),
        expect: |lanes, lane| {
            lanes
                .iter()
                .filter(|other| other.index < lane.index)
                .map(|other| other.thread)
                .sum()
        },
    },
    Column {
        name: "float-sum",
        build: |k| {
            let value =
                k.b.convert(Conversion::UnsignedToFloat, k.thread, Type::F32)?;
            let value = k.b.unary(Unary::Negate, value)?;
            reduce(k, Reduction::Sum, value)
        },
        expect: |lanes, _| {
            let sum: u32 = lanes.iter().map(|lane| lane.thread).sum();
            (-(sum as f32)).to_bits()
        },
    },
    Column {
        name: "quad-lane",
        build: |k| {
            let lane = k.number(2);
            k.b.value(Operation::ReadQuadLane {
                value: k.thread,
                lane,
            })
        },
        expect: |lanes, lane| neighbour(lanes, lane, 2),
    },
    Column {
        name: "quad-horizontal",
        build: |k| {
            k.b.value(Operation::SwapQuad(QuadDirection::Horizontal, k.thread))
        },
        expect: |lanes, lane| neighbour(lanes, lane, (lane.index % 4) ^ 1),
    },
    Column {
        name: "quad-vertical",
        build: |k| {
            k.b.value(Operation::SwapQuad(QuadDirection::Vertical, k.thread))
        },
        expect: |lanes, lane| neighbour(lanes, lane, (lane.index % 4) ^ 2),
    },
    Column {
        name: "quad-diagonal",
        build: |k| {
            k.b.value(Operation::SwapQuad(QuadDirection::Diagonal, k.thread))
        },
        expect: |lanes, lane| neighbour(lanes, lane, (lane.index % 4) ^ 3),
    },
    reduction!("sum", Sum, 0, |total, value| total.wrapping_add(value)),
    reduction!("product", Product, 1, |total, value| total
        .wrapping_mul(value)),
    reduction!(
        "minimum",
        Minimum,
        i32::MAX as u32,
        |total, value| (total as i32).min(value as i32) as u32
    ),
    reduction!(
        "maximum",
        Maximum,
        i32::MIN as u32,
        |total, value| (total as i32).max(value as i32) as u32
    ),
    reduction!(
        "unsigned-minimum",
        UnsignedMinimum,
        u32::MAX,
        |total, value| total.min(value)
    ),
    reduction!("unsigned-maximum", UnsignedMaximum, 0, |total, value| total
        .max(value)),
    reduction!("and", And, u32::MAX, |total, value| total & value),
    reduction!("or", Or, 0, |total, value| total | value),
    reduction!("xor", Xor, 0, |total, value| total ^ value),
];

fn ballot(lanes: &[Lane]) -> u64 {
    lanes
        .iter()
        .filter(|lane| odd(lane.thread))
        .fold(0, |mask, lane| mask | 1 << lane.index)
}

fn operations(lab: &mut Lab, name: &str, options: &Options) -> Result<()> {
    let build = || {
        let mut k = Kernel::new(THREADS)?;
        let first = k.b.value(Operation::ReadFirstLane(k.thread))?;
        k.write(first)?;
        for builtin in [Builtin::LaneIndex, Builtin::LaneCount] {
            let value = k.b.value(Operation::Builtin(builtin))?;
            k.write(value)?;
        }
        for column in COLUMN_TABLE {
            let value = (column.build)(&mut k)?;
            k.write(value)?;
        }
        k.finish(options)
    };
    let shader = build().with_context(|| format!("compile {name}"))?;
    let Some(output) = lab.dispatch(
        name,
        &Dispatch {
            shader: &shader,
            output: (THREADS * GROUPS * COLUMNS) as usize,
            groups: GROUPS,
            ..Dispatch::default()
        },
    )?
    else {
        return Ok(());
    };
    let rows: Vec<&[u32]> = output.chunks(COLUMNS as usize).collect();
    let mut waves: BTreeMap<u32, Vec<Lane>> = BTreeMap::new();
    for (thread, row) in rows.iter().enumerate() {
        waves.entry(row[0]).or_default().push(Lane {
            thread: thread as u32,
            index: row[1],
        });
        if let Some(size) = options.wave_size {
            ensure!(row[2] == size.lanes(), "{name}: wave of {} lanes", row[2]);
        }
    }
    for lanes in waves.values_mut() {
        lanes.sort_by_key(|lane| lane.index);
        for lane in lanes.iter() {
            for (column, value) in COLUMN_TABLE.iter().zip(&rows[lane.thread as usize][3..]) {
                let expected = (column.expect)(lanes, lane);
                ensure!(
                    *value == expected,
                    "{name}/{}: lane {} of thread {} produced {value:#x}, expected {expected:#x}",
                    column.name,
                    lane.index,
                    lane.thread,
                );
            }
        }
    }
    Ok(())
}

pub fn run(lab: &mut Lab) -> Result<()> {
    operations(lab, "waves", &Options::default())?;
    for size in [WaveSize::Wave32, WaveSize::Wave64] {
        let options = Options {
            wave_size: Some(size),
            ..Options::default()
        };
        let name = format!("waves-{}", size.lanes());
        lab.with_lanes(size.lanes(), |lab| operations(lab, &name, &options))?;
    }
    Ok(())
}
