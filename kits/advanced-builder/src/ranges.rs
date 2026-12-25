use crate::{
    oracle::{self, FORMATS},
    raw::{self, TriangleFields},
};
use anyhow::{Result, ensure};
use sxng_raytracing::{
    Error,
    build::{AddressSpace, Build, Level, Shape},
    capability::{Support, Tier},
};

const GUEST: u64 = 0xffff_ff00_0000;
const HOST: u64 = 0x10_0000;

struct Window(u64);

impl AddressSpace for Window {
    fn translate(&self, address: u64, length: u64) -> Option<u64> {
        address.checked_add(length)?;
        let offset = address.checked_sub(GUEST)?;
        (offset.checked_add(length)? <= self.0).then_some(HOST + offset)
    }
}

fn exact(
    name: &str,
    build: &Build,
    field: &'static str,
    translated: fn(&Shape) -> u64,
) -> Result<()> {
    let support = Support { tier: Tier::V1_1 };
    ensure!(
        build.validate(&support) == Ok(()),
        "{name}: {:?}",
        build.validate(&support)
    );
    let reads = oracle::reads(build);
    ensure!(reads.len() == 1, "{name}: one range expected");
    let (address, length) = reads[0];
    let end = address - GUEST + u64::try_from(length)?;
    let resolved = build.resolve(&Window(end));
    let Ok(Build {
        level: Level::Bottom(geometries),
        ..
    }) = &resolved
    else {
        anyhow::bail!("{name}: {length} readable bytes refused: {resolved:?}");
    };
    ensure!(
        translated(&geometries[0].shape) == HOST + (address - GUEST),
        "{name}: host address"
    );
    let short = build.resolve(&Window(end - 1));
    ensure!(
        short == Err(Error::Unmapped { field, address }),
        "{name}: one byte short: {short:?}"
    );
    Ok(())
}

pub fn run() -> Result<String> {
    let vertex_address = |shape: &Shape| match shape {
        Shape::Triangles(triangles) => triangles.vertices.address,
        Shape::Boxes(boxes) => boxes.boxes.address,
    };
    let mut cases = 0;
    for format in &FORMATS {
        let tight = format.read.next_multiple_of(format.component);
        for stride in [0, tight, tight + format.component, 256] {
            for count in [3, 300] {
                let desc = raw::triangles(TriangleFields {
                    vertex_format: format.code,
                    vertex_count: count,
                    vertices: GUEST + 0x40,
                    stride,
                    ..Default::default()
                });
                let name = format!("format {} stride {stride} count {count}", format.code);
                let build = raw::bottom(&[desc], 0)?;
                exact(&name, &build, "vertex buffer", vertex_address)?;
                cases += 1;
            }
        }
    }
    for stride in [0, 8, 16, 24, 40] {
        for count in [1, 2, 33] {
            let build = raw::bottom(&[raw::boxes(0, count, GUEST + 8, stride)], 0)?;
            exact(
                &format!("box stride {stride} count {count}"),
                &build,
                "box buffer",
                vertex_address,
            )?;
            cases += 1;
        }
    }

    let indexed = |format, indices, transform| {
        raw::bottom(
            &[raw::triangles(TriangleFields {
                transform,
                index_format: format,
                vertex_format: 6,
                index_count: 9,
                vertex_count: 1,
                indices,
                vertices: GUEST,
                stride: 12,
                ..Default::default()
            })],
            0,
        )
    };
    for (format, size) in [(57, 2), (42, 4)] {
        let build = indexed(format, GUEST + 0x100, 0)?;
        ensure!(
            build.resolve(&Window(0x100 + 9 * size)).is_ok()
                && build.resolve(&Window(0x100 + 9 * size - 1))
                    == Err(Error::Unmapped {
                        field: "index buffer",
                        address: GUEST + 0x100,
                    }),
            "index format {format} extent"
        );
        cases += 1;
    }
    let build = indexed(57, GUEST + 0x20, GUEST + 0x100)?;
    ensure!(
        build.resolve(&Window(0x130)).is_ok()
            && build.resolve(&Window(0x12f))
                == Err(Error::Unmapped {
                    field: "transform",
                    address: GUEST + 0x100,
                }),
        "transform extent"
    );
    cases += 1;

    let last = u64::MAX - 7;
    let wrapping = raw::bottom(&[raw::boxes(0, 2, last, 0xffff_fff8)], 0)?;
    ensure!(
        wrapping.resolve(&Window(u64::MAX))
            == Err(Error::Unmapped {
                field: "box buffer",
                address: last,
            }),
        "a range past the end of the address space"
    );
    Ok(format!(
        "{} ranges accepted at their exact end and refused one byte short, for {} vertex formats",
        cases,
        FORMATS.len()
    ))
}
