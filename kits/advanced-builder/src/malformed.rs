use crate::{
    oracle,
    raw::{self, Inputs, TriangleFields},
};
use anyhow::{Result, ensure};
use std::cell::RefCell;
use sxng_raytracing::{
    Error,
    build::{AddressSpace, Build},
    capability::{Support, Tier},
};

const ROUNDS: u32 = 40_000;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[(self.next() % values.len() as u64) as usize]
    }

    fn mostly<T: Copy>(&mut self, usual: &[T], rare: &[T]) -> T {
        if self.next().is_multiple_of(24) {
            self.pick(rare)
        } else {
            self.pick(usual)
        }
    }
}

struct Recorder(RefCell<Vec<(u64, u128)>>);

impl AddressSpace for Recorder {
    fn translate(&self, address: u64, length: u64) -> Option<u64> {
        self.0.borrow_mut().push((address, length as u128));
        Some(address)
    }
}

fn triangle_desc(random: &mut Random) -> [u8; raw::GEOMETRY_SIZE] {
    let index_format = random.mostly(&[0, 57, 42], &[1, 53, 62]);
    let indexed = index_format != 0 || random.next().is_multiple_of(32);
    let vertex_format = random.mostly(
        &[6, 10, 13, 16, 24, 28, 34, 37, 51],
        &[0, 2, 11, 31, 35, 49, 87],
    );
    let component = oracle::FORMATS
        .iter()
        .find(|format| format.code == vertex_format)
        .map_or(4, |format| format.component);
    raw::triangles(TriangleFields {
        flags: random.mostly(&[0, 1, 2, 3], &[4, 0x8000_0000]),
        transform: random.mostly(&[0, 0x1000, 0x7010], &[8, 0x1004]),
        index_format,
        vertex_format,
        index_count: if indexed {
            random.mostly(&[0, 3, 6, 300], &[1, 4, u32::MAX, u32::MAX - 1])
        } else {
            0
        },
        vertex_count: random.mostly(&[3, 6, 9, 300], &[0, 4, u32::MAX, 5]),
        indices: if indexed {
            random.mostly(&[0x2000, 0x2004, 0x9_0000_0000], &[0, 1, 2])
        } else {
            0
        },
        vertices: random.mostly(&[0x3000, 0x3004, 0xa_0000_0000], &[0, 1, 2, u64::MAX - 3]),
        stride: random.mostly(&[1, 2, 3, 4, 16], &[0]) * component
            + random.mostly(&[0, 0xffff_0000_0000_0000], &[1]),
    })
}

fn box_desc(random: &mut Random) -> [u8; raw::GEOMETRY_SIZE] {
    let flags = random.mostly(&[0, 1, 2, 3], &[4]);
    let count = random.mostly(&[0, 1, 2, 100], &[1 << 29, (1 << 29) + 1, u64::MAX]);
    let address = random.mostly(&[0x4000, 0x4008, 0xb_0000_0000], &[0, 4, u64::MAX - 7]);
    let stride = random.mostly(&[0, 8, 16, 24, 32, 0x1_0000_0018], &[4, 25]);
    raw::boxes(flags, count, address, stride)
}

fn inputs(random: &mut Random) -> Result<Build, Error> {
    let flags = random.mostly(
        &[0, 1, 2, 3, 5, 9, 0x12, 0x21, 0x20],
        &[0xc, 0x40, 0x8000_0000],
    );
    if random.next().is_multiple_of(5) {
        return Inputs {
            kind: raw::TOP,
            flags,
            count: random.mostly(&[0, 1, 9], &[1 << 24, (1 << 24) + 1, u32::MAX]),
            layout: raw::ARRAY,
            descs: random.mostly(&[0x5000, 0x5010], &[0, 8, 0x5001]),
        }
        .read();
    }
    let procedural = random.next().is_multiple_of(3);
    let count = random.next() % 4;
    let descs: Vec<_> = (0..count)
        .map(|_| {
            if procedural != random.next().is_multiple_of(40) {
                box_desc(random)
            } else {
                triangle_desc(random)
            }
        })
        .collect();
    raw::bottom(&descs, flags)
}

pub fn run() -> Result<String> {
    let mut random = Random(0x5eed_0b11_d0c5_1234);
    let (mut accepted, mut refused) = (0, 0);
    for round in 0..ROUNDS {
        let build = inputs(&mut random)?;
        for tier in [Tier::V1_0, Tier::V1_1] {
            let support = Support { tier };
            let broken = oracle::broken_rules(&build, tier == Tier::V1_1, true);
            match build.validate(&support) {
                Ok(()) => {
                    ensure!(
                        broken.is_empty(),
                        "round {round}: accepted with {broken:?}: {build:?}"
                    );
                    accepted += 1;
                    let recorder = Recorder(RefCell::default());
                    let resolved = build.resolve(&recorder);
                    let want = oracle::reads(&build);
                    ensure!(
                        resolved.as_ref() == Ok(&build) && recorder.0.into_inner() == want,
                        "round {round}: extents differ from {want:x?}: {build:?}"
                    );
                }
                Err(error) => {
                    let class = oracle::class(&error);
                    ensure!(
                        class.is_some_and(|class| broken.contains(&class)),
                        "round {round}: {error:?} with broken rules {broken:?}: {build:?}"
                    );
                    refused += 1;
                }
            }
        }
    }
    ensure!(
        accepted > ROUNDS / 10 && refused > ROUNDS / 10,
        "the generator is unbalanced: {accepted} accepted, {refused} refused"
    );
    Ok(format!(
        "{ROUNDS} generated inputs on two tiers agree with the reference rules: {accepted} accepted with exact extents, {refused} refused"
    ))
}
