use crate::{
    memory::Guarded,
    raw::{self, Inputs, TriangleFields},
};
use anyhow::{Result, ensure};
use sxng_raytracing::{
    Error,
    build::{Boxes, Build, Geometry, Level, MAX_GEOMETRIES, Shape, Strided, Triangles},
    host,
};

const POINTER: Error = Error::Invalid("geometry description pointer");

fn fields() -> TriangleFields {
    TriangleFields {
        flags: 1,
        transform: 0x1_0000_0010,
        index_format: 57,
        vertex_format: 13,
        index_count: 6,
        vertex_count: 4,
        indices: 0x2_0000_0020,
        vertices: 0x3_0000_0030,
        stride: 6,
    }
}

fn expected() -> Vec<Geometry> {
    vec![
        Geometry {
            flags: 1,
            shape: Shape::Triangles(Triangles {
                transform: 0x1_0000_0010,
                index_format: 57,
                index_count: 6,
                indices: 0x2_0000_0020,
                vertex_format: 13,
                vertex_count: 4,
                vertices: Strided {
                    address: 0x3_0000_0030,
                    stride: 6,
                },
            }),
        },
        Geometry {
            flags: 2,
            shape: Shape::Boxes(Boxes {
                count: 5,
                boxes: Strided {
                    address: 0x4_0000_0040,
                    stride: 32,
                },
            }),
        },
    ]
}

pub fn run() -> Result<String> {
    let descs = [
        raw::triangles(fields()),
        raw::boxes(2, 5, 0x4_0000_0040, 32),
    ];
    let array = Guarded::new()?;
    let first = array.at_end(&descs.concat())? as u64;
    let inputs = Inputs {
        kind: raw::BOTTOM,
        flags: 3,
        count: 2,
        layout: raw::ARRAY,
        descs: first,
    };
    let want = Build {
        flags: 3,
        level: Level::Bottom(expected()),
    };
    ensure!(inputs.read()? == want, "array fields");

    let table = Guarded::new()?;
    let entries = [first, first + raw::GEOMETRY_SIZE as u64].map(u64::to_le_bytes);
    let pointers = Inputs {
        layout: raw::POINTERS,
        descs: table.at_end(&entries.concat())? as u64,
        ..inputs
    };
    ensure!(pointers.read()? == want, "pointer array fields");

    let block = Guarded::new()?;
    let last = block.at_end(&inputs.bytes())?;
    ensure!(
        unsafe { host::read_inputs(last.cast()) }? == want,
        "inputs at the end of a page"
    );

    let empty = Build {
        flags: 3,
        level: Level::Bottom(Vec::new()),
    };
    for layout in [raw::ARRAY, raw::POINTERS] {
        for descs in [0, array.guard() as u64] {
            let none = Inputs {
                count: 0,
                layout,
                descs,
                ..inputs
            };
            ensure!(
                none.read()? == empty,
                "empty bottom level, layout {layout}, descriptions {descs:#x}"
            );
        }
    }

    let top = Inputs {
        kind: raw::TOP,
        descs: array.guard() as u64,
        ..inputs
    };
    ensure!(
        top.read()?
            == Build {
                flags: 3,
                level: Level::Top {
                    count: 2,
                    instances: array.guard() as u64,
                },
            },
        "top level read its instance memory or changed its address"
    );

    let null_entry = [first, 0].map(u64::to_le_bytes).concat();
    let null_table = Guarded::new()?;
    let odd_entry = [first, first + 4].map(u64::to_le_bytes).concat();
    let odd_table = Guarded::new()?;
    let mut micromap = raw::triangles(fields());
    raw::put32(&mut micromap, 0, 2);
    let other = Guarded::new()?;
    let refused = [
        ("null array", Inputs { descs: 0, ..inputs }, POINTER),
        (
            "misaligned array",
            Inputs {
                descs: first + 4,
                ..inputs
            },
            POINTER,
        ),
        (
            "null pointer array",
            Inputs {
                descs: 0,
                ..pointers
            },
            Error::Invalid("geometry description pointer array"),
        ),
        (
            "misaligned pointer array",
            Inputs {
                descs: pointers.descs + 4,
                ..pointers
            },
            Error::Invalid("geometry description pointer array"),
        ),
        (
            "null pointer entry",
            Inputs {
                descs: null_table.at_end(&null_entry)? as u64,
                ..pointers
            },
            POINTER,
        ),
        (
            "misaligned pointer entry",
            Inputs {
                descs: odd_table.at_end(&odd_entry)? as u64,
                ..pointers
            },
            POINTER,
        ),
        (
            "unknown layout",
            Inputs {
                layout: 2,
                ..inputs
            },
            Error::Invalid("description layout"),
        ),
        (
            "unknown structure type",
            Inputs { kind: 2, ..inputs },
            Error::Invalid("structure type"),
        ),
        (
            "instance pointer array",
            Inputs {
                layout: raw::POINTERS,
                ..top
            },
            Error::Unsupported("instance description pointer arrays"),
        ),
        (
            "unknown geometry type",
            Inputs {
                count: 1,
                descs: other.at_end(&micromap)? as u64,
                ..inputs
            },
            Error::Unsupported("geometry type"),
        ),
        (
            "geometry count, before reading any description",
            Inputs {
                count: MAX_GEOMETRIES as u32 + 1,
                descs: array.guard() as u64,
                ..inputs
            },
            Error::Limit {
                field: "geometry count",
                maximum: MAX_GEOMETRIES,
            },
        ),
    ];
    for (name, inputs, error) in &refused {
        let found = inputs.read();
        ensure!(
            found == Err(*error),
            "{name}: expected {error:?}, found {found:?}"
        );
    }
    let misaligned = unsafe { host::read_inputs(last.add(4).cast()) };
    ensure!(
        misaligned == Err(Error::Invalid("build input pointer")),
        "misaligned inputs"
    );

    let wide = raw::bottom(
        &[
            raw::triangles(TriangleFields {
                stride: 0xdead_beef_0000_0006,
                ..fields()
            }),
            raw::boxes(2, 5, 0x4_0000_0040, 0xffff_ffff_0000_0020),
        ],
        3,
    )?;
    ensure!(
        wide == want,
        "strides must use their low 32 bits: {:?}",
        wide.level
    );
    Ok(format!(
        "two description layouts read within their pages; {} malformed inputs refused; strides use 32 bits",
        refused.len() + 1
    ))
}
