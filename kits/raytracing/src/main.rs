mod gpu;
mod scene;

use anyhow::{Context, Result, ensure};
use std::process::ExitCode;
use std::sync::Arc;
use sxng_raytracing::Error;
use sxng_raytracing::build::{
    AddressSpace, Boxes, Build, Geometry, INSTANCE_ALIGNMENT, Kind, Level, MAX_GEOMETRIES,
    MAX_INSTANCES, MAX_PRIMITIVES, STRUCTURE_ALIGNMENT, Shape, Strided, TRANSFORM_ALIGNMENT,
    Triangles, flags, format,
};
use sxng_raytracing::capability::{Feature, Support, Tier};
use sxng_raytracing::host;
use sxng_raytracing::instance::Instance;
use sxng_raytracing::registry::Registry;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

#[derive(Default)]
pub struct Report {
    failures: usize,
}

impl Report {
    pub fn pass(&mut self, case: &str, detail: impl AsRef<str>) {
        println!("{case} pass {}", detail.as_ref());
    }

    fn check(&mut self, case: &str, result: Result<String>) {
        match result {
            Ok(detail) => self.pass(case, detail),
            Err(error) => {
                self.failures += 1;
                println!("{case} FAIL {error:#}");
            }
        }
    }
}

fn triangles(vertex_format: u32, vertex_count: u32, address: u64, stride: u64) -> Triangles {
    Triangles {
        transform: 0,
        index_format: format::UNKNOWN,
        index_count: 0,
        indices: 0,
        vertex_format,
        vertex_count,
        vertices: Strided { address, stride },
    }
}

fn bottom(build_flags: u32, shapes: Vec<Shape>) -> Build {
    Build {
        flags: build_flags,
        level: Level::Bottom(
            shapes
                .into_iter()
                .map(|shape| Geometry {
                    flags: flags::OPAQUE,
                    shape,
                })
                .collect(),
        ),
    }
}

fn valid() -> Triangles {
    triangles(format::R32G32B32_FLOAT, 3, 0x1000, 12)
}

fn constants() -> Result<String> {
    let formats = [
        (format::UNKNOWN, DXGI_FORMAT_UNKNOWN),
        (format::R32G32B32_FLOAT, DXGI_FORMAT_R32G32B32_FLOAT),
        (format::R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT),
        (format::R16G16B16A16_UNORM, DXGI_FORMAT_R16G16B16A16_UNORM),
        (format::R16G16B16A16_SNORM, DXGI_FORMAT_R16G16B16A16_SNORM),
        (format::R32G32_FLOAT, DXGI_FORMAT_R32G32_FLOAT),
        (format::R10G10B10A2_UNORM, DXGI_FORMAT_R10G10B10A2_UNORM),
        (format::R8G8B8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM),
        (format::R8G8B8A8_SNORM, DXGI_FORMAT_R8G8B8A8_SNORM),
        (format::R16G16_FLOAT, DXGI_FORMAT_R16G16_FLOAT),
        (format::R16G16_UNORM, DXGI_FORMAT_R16G16_UNORM),
        (format::R16G16_SNORM, DXGI_FORMAT_R16G16_SNORM),
        (format::R32_UINT, DXGI_FORMAT_R32_UINT),
        (format::R8G8_UNORM, DXGI_FORMAT_R8G8_UNORM),
        (format::R8G8_SNORM, DXGI_FORMAT_R8G8_SNORM),
        (format::R16_UINT, DXGI_FORMAT_R16_UINT),
    ];
    ensure!(
        formats.iter().all(|(ours, host)| *ours == host.0 as u32),
        "format constants differ"
    );
    let build_flags = [
        (
            flags::ALLOW_UPDATE,
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_UPDATE,
        ),
        (
            flags::ALLOW_COMPACTION,
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_COMPACTION,
        ),
        (
            flags::PREFER_FAST_TRACE,
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_TRACE,
        ),
        (
            flags::PREFER_FAST_BUILD,
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PREFER_FAST_BUILD,
        ),
        (
            flags::MINIMIZE_MEMORY,
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_MINIMIZE_MEMORY,
        ),
        (
            flags::PERFORM_UPDATE,
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_PERFORM_UPDATE,
        ),
    ];
    ensure!(
        build_flags
            .iter()
            .all(|(ours, host)| *ours == host.0 as u32),
        "build flags differ"
    );
    ensure!(
        flags::OPAQUE == D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE.0 as u32
            && flags::NO_DUPLICATE_ANY_HIT
                == D3D12_RAYTRACING_GEOMETRY_FLAG_NO_DUPLICATE_ANYHIT_INVOCATION.0 as u32,
        "geometry flags differ"
    );
    let limits = [
        (
            STRUCTURE_ALIGNMENT,
            D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BYTE_ALIGNMENT,
        ),
        (
            INSTANCE_ALIGNMENT,
            D3D12_RAYTRACING_INSTANCE_DESCS_BYTE_ALIGNMENT,
        ),
        (
            TRANSFORM_ALIGNMENT,
            D3D12_RAYTRACING_TRANSFORM3X4_BYTE_ALIGNMENT,
        ),
        (
            sxng_raytracing::build::BOX_ALIGNMENT,
            D3D12_RAYTRACING_AABB_BYTE_ALIGNMENT,
        ),
        (
            MAX_INSTANCES,
            D3D12_RAYTRACING_MAX_INSTANCES_PER_TOP_LEVEL_ACCELERATION_STRUCTURE,
        ),
        (
            MAX_GEOMETRIES,
            D3D12_RAYTRACING_MAX_GEOMETRIES_PER_BOTTOM_LEVEL_ACCELERATION_STRUCTURE,
        ),
        (
            MAX_PRIMITIVES,
            D3D12_RAYTRACING_MAX_PRIMITIVES_PER_BOTTOM_LEVEL_ACCELERATION_STRUCTURE,
        ),
    ];
    ensure!(
        limits.iter().all(|(ours, host)| *ours == *host as u64),
        "alignment or limit constants differ"
    );
    ensure!(
        size_of::<Instance>() == size_of::<D3D12_RAYTRACING_INSTANCE_DESC>(),
        "instance size differs"
    );
    let instance = Instance::new([0.0; 12], 0x12_3456, 0xab, 0x65_4321, 0x0c, 0x1000);
    let bytes = Instance::write(&[instance]);
    ensure!(
        Instance::read(&bytes)? == vec![instance],
        "instance round trip"
    );
    ensure!(
        (
            instance.id(),
            instance.mask(),
            instance.contribution(),
            instance.flags()
        ) == (0x12_3456, 0xab, 0x65_4321, 0x0c),
        "instance fields"
    );
    ensure!(
        Instance::read(&bytes[..63]) == Err(Error::Invalid("instance description length")),
        "short instance data"
    );

    let geometries = [
        D3D12_RAYTRACING_GEOMETRY_DESC {
            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
            Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_OPAQUE,
            Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                    Transform3x4: 0x2000,
                    IndexFormat: DXGI_FORMAT_R16_UINT,
                    VertexFormat: DXGI_FORMAT_R32G32B32_FLOAT,
                    IndexCount: 6,
                    VertexCount: 4,
                    IndexBuffer: 0x3000,
                    VertexBuffer: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                        StartAddress: 0x4000,
                        StrideInBytes: 16,
                    },
                },
            },
        },
        D3D12_RAYTRACING_GEOMETRY_DESC {
            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS,
            Flags: D3D12_RAYTRACING_GEOMETRY_FLAG_NO_DUPLICATE_ANYHIT_INVOCATION,
            Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                AABBs: D3D12_RAYTRACING_GEOMETRY_AABBS_DESC {
                    AABBCount: 5,
                    AABBs: D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
                        StartAddress: 0x5000,
                        StrideInBytes: 32,
                    },
                },
            },
        },
    ];
    let expected = Build {
        flags: flags::ALLOW_UPDATE,
        level: Level::Bottom(vec![
            Geometry {
                flags: flags::OPAQUE,
                shape: Shape::Triangles(Triangles {
                    transform: 0x2000,
                    index_format: format::R16_UINT,
                    index_count: 6,
                    indices: 0x3000,
                    vertex_format: format::R32G32B32_FLOAT,
                    vertex_count: 4,
                    vertices: Strided {
                        address: 0x4000,
                        stride: 16,
                    },
                }),
            },
            Geometry {
                flags: flags::NO_DUPLICATE_ANY_HIT,
                shape: Shape::Boxes(Boxes {
                    count: 5,
                    boxes: Strided {
                        address: 0x5000,
                        stride: 32,
                    },
                }),
            },
        ]),
    };
    let pointers = [&raw const geometries[0], &raw const geometries[1]];
    let inputs = |kind, layout, anonymous| D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: kind,
        Flags: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAG_ALLOW_UPDATE,
        NumDescs: 2,
        DescsLayout: layout,
        Anonymous: anonymous,
    };
    let array = inputs(
        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        D3D12_ELEMENTS_LAYOUT_ARRAY,
        D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            pGeometryDescs: geometries.as_ptr(),
        },
    );
    let indirect = inputs(
        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
        D3D12_ELEMENTS_LAYOUT_ARRAY_OF_POINTERS,
        D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            ppGeometryDescs: pointers.as_ptr(),
        },
    );
    let top = inputs(
        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
        D3D12_ELEMENTS_LAYOUT_ARRAY,
        D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
            InstanceDescs: 0x6000,
        },
    );
    let top_pointers = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY_OF_POINTERS,
        ..top
    };
    let unknown = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
        Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE(7),
        ..top
    };
    unsafe {
        ensure!(host::read_inputs(&array)? == expected, "array inputs");
        ensure!(
            host::read_inputs(&indirect)? == expected,
            "pointer array inputs"
        );
        let expected_top = Build {
            flags: flags::ALLOW_UPDATE,
            level: Level::Top {
                count: 2,
                instances: 0x6000,
            },
        };
        ensure!(host::read_inputs(&top)? == expected_top, "top-level inputs");
        ensure!(
            host::read_inputs(&top_pointers)
                == Err(Error::Unsupported("instance description pointer arrays")),
            "top-level pointer arrays"
        );
        ensure!(
            host::read_inputs(&unknown) == Err(Error::Invalid("structure type")),
            "unknown structure type"
        );
        ensure!(
            host::read_inputs(std::ptr::null()) == Err(Error::Invalid("build input pointer")),
            "null inputs"
        );
    }
    Ok(format!(
        "{} formats, {} build flags, 2 geometry flags and {} alignments and limits match the Windows headers; the input reader returns the same build for array and pointer layouts",
        formats.len(),
        build_flags.len(),
        limits.len()
    ))
}

struct OneRange;

impl AddressSpace for OneRange {
    fn translate(&self, address: u64, length: u64) -> Option<u64> {
        (address >= 0x1000 && address + length <= 0x2000).then_some(address + 0x10_0000)
    }
}

fn validation() -> Result<String> {
    let full = Support { tier: Tier::V1_1 };
    let base = Support { tier: Tier::V1_0 };
    let tri = |change: fn(&mut Triangles)| {
        let mut triangles = valid();
        change(&mut triangles);
        bottom(0, vec![Shape::Triangles(triangles)])
    };
    let boxes = |count, address, stride| {
        Shape::Boxes(Boxes {
            count,
            boxes: Strided { address, stride },
        })
    };
    let cases: Vec<(&str, Build, Support, Error)> = vec![
        (
            "extended vertex format on tier 1.0",
            tri(|t| {
                t.vertex_format = format::R8G8B8A8_UNORM;
                t.vertices.stride = 4
            }),
            base,
            Error::Unsupported("tier 1.1 vertex formats"),
        ),
        (
            "unknown vertex format",
            tri(|t| t.vertex_format = 2),
            full,
            Error::Invalid("vertex format"),
        ),
        (
            "unknown index format",
            tri(|t| {
                t.index_format = 62;
                t.index_count = 3;
                t.indices = 0x1800
            }),
            full,
            Error::Invalid("index format"),
        ),
        (
            "indices without a format",
            tri(|t| t.index_count = 3),
            full,
            Error::Invalid("index data without an index format"),
        ),
        (
            "vertex count",
            tri(|t| t.vertex_count = 4),
            full,
            Error::Invalid("vertex count that is not a multiple of 3"),
        ),
        (
            "index count",
            tri(|t| {
                t.index_format = format::R16_UINT;
                t.index_count = 4;
                t.indices = 0x1800
            }),
            full,
            Error::Invalid("index count that is not a multiple of 3"),
        ),
        (
            "index alignment",
            tri(|t| {
                t.index_format = format::R32_UINT;
                t.index_count = 3;
                t.indices = 0x1802
            }),
            full,
            Error::Misaligned {
                field: "index buffer",
                alignment: 4,
            },
        ),
        (
            "vertex alignment",
            tri(|t| t.vertices.address = 0x1002),
            full,
            Error::Misaligned {
                field: "vertex buffer",
                alignment: 4,
            },
        ),
        (
            "vertex stride",
            tri(|t| t.vertices.stride = 6),
            full,
            Error::Misaligned {
                field: "vertex stride",
                alignment: 4,
            },
        ),
        (
            "transform alignment",
            tri(|t| t.transform = 0x1008),
            full,
            Error::Misaligned {
                field: "transform",
                alignment: 16,
            },
        ),
        (
            "missing vertices",
            tri(|t| t.vertices.address = 0),
            full,
            Error::Invalid("vertex buffer address"),
        ),
        (
            "mixed geometry",
            bottom(0, vec![Shape::Triangles(valid()), boxes(1, 0x1000, 24)]),
            full,
            Error::Invalid("bottom level mixing triangles and boxes"),
        ),
        (
            "box stride",
            bottom(0, vec![boxes(2, 0x1000, 16)]),
            full,
            Error::Invalid("box stride smaller than a box"),
        ),
        (
            "box alignment",
            bottom(0, vec![boxes(1, 0x1004, 24)]),
            full,
            Error::Misaligned {
                field: "box buffer",
                alignment: 8,
            },
        ),
        (
            "fast trace and fast build",
            bottom(flags::PREFER_FAST_TRACE | flags::PREFER_FAST_BUILD, vec![]),
            full,
            Error::Invalid("build flags preferring both fast trace and fast build"),
        ),
        (
            "update without permission",
            bottom(flags::PERFORM_UPDATE, vec![]),
            full,
            Error::Invalid("update without ALLOW_UPDATE"),
        ),
        (
            "unknown build flag",
            bottom(0x40, vec![]),
            full,
            Error::Unsupported("build flags"),
        ),
        (
            "unknown geometry flag",
            Build {
                flags: 0,
                level: Level::Bottom(vec![Geometry {
                    flags: 4,
                    shape: Shape::Triangles(valid()),
                }]),
            },
            full,
            Error::Unsupported("geometry flags"),
        ),
        (
            "instance count",
            Build {
                flags: 0,
                level: Level::Top {
                    count: MAX_INSTANCES as u32 + 1,
                    instances: 0x1000,
                },
            },
            full,
            Error::Limit {
                field: "instance count",
                maximum: MAX_INSTANCES,
            },
        ),
        (
            "instance alignment",
            Build {
                flags: 0,
                level: Level::Top {
                    count: 1,
                    instances: 0x1008,
                },
            },
            full,
            Error::Misaligned {
                field: "instance descriptions",
                alignment: 16,
            },
        ),
        (
            "no ray tracing",
            tri(|_| {}),
            Support { tier: Tier::None },
            Error::Unsupported("acceleration structures"),
        ),
    ];
    for (name, build, support, expected) in &cases {
        let found = build.validate(support);
        ensure!(
            found == Err(*expected),
            "{name}: expected {expected:?}, found {found:?}"
        );
    }
    ensure!(
        tri(|t| {
            t.vertex_format = format::R8G8B8A8_UNORM;
            t.vertices.stride = 4
        })
        .validate(&full)
        .is_ok(),
        "tier 1.1 format refused"
    );
    let outside = tri(|t| t.vertices.address = 0x1ff0);
    ensure!(
        outside.resolve(&OneRange)
            == Err(Error::Unmapped {
                field: "vertex buffer",
                address: 0x1ff0
            }),
        "unmapped vertex buffer"
    );
    let resolved = tri(|_| {}).resolve(&OneRange)?;
    let Level::Bottom(geometries) = &resolved.level else {
        unreachable!()
    };
    let Shape::Triangles(triangles) = geometries[0].shape else {
        unreachable!()
    };
    ensure!(
        triangles.vertices.address == 0x10_1000,
        "resolved vertex address"
    );
    ensure!(
        Error::Unsupported("x").hresult() == 0x8000_4001_u32 as i32
            && Error::Invalid("x").hresult() == 0x8007_0057_u32 as i32,
        "result codes"
    );
    Ok(format!(
        "{} invalid builds return their explicit error; resolution translates and reports unmapped ranges",
        cases.len()
    ))
}

fn registry() -> Result<String> {
    let mut registry = Registry::<u32>::default();
    ensure!(
        registry.add_block(0x180, 0x1000, 0, 0).err()
            == Some(Error::Misaligned {
                field: "structure block",
                alignment: 256
            }),
        "block alignment"
    );
    let bottom_block = registry.add_block(0x1000_0000, 0x1_0000, 0x2000_0000, 1)?;
    ensure!(
        registry
            .add_block(0x1000_8000, 0x1_0000, 0x3000_0000, 2)
            .err()
            == Some(Error::Overlap {
                address: 0x1000_8000
            }),
        "overlap"
    );
    let top_block = registry.add_block(0x1100_0000, 0x1_0000, 0x3000_0000, 3)?;
    ensure!(
        registry.place(0x1000_0080, 64).err()
            == Some(Error::Misaligned {
                field: "structure",
                alignment: 256
            }),
        "placement alignment"
    );
    ensure!(
        registry.place(0x1200_0000, 64).err()
            == Some(Error::Unmapped {
                field: "structure",
                address: 0x1200_0000
            }),
        "placement outside"
    );
    ensure!(
        registry.place(0x1000_ff00, 0x200).err()
            == Some(Error::TooSmall {
                address: 0x1000_ff00,
                required: 0x200,
                available: 0x100
            }),
        "placement size"
    );

    let update = flags::ALLOW_UPDATE | flags::PERFORM_UPDATE;
    ensure!(
        registry.record(0x1000_0000, Kind::Bottom, update, 0x400, None, vec![])
            == Err(Error::Invalid("update without a source structure")),
        "update source"
    );
    ensure!(
        registry.record(
            0x1000_0000,
            Kind::Bottom,
            update,
            0x400,
            Some(0x1000_0000),
            vec![]
        ) == Err(Error::NoStructure {
            address: 0x1000_0000
        }),
        "update of nothing"
    );
    ensure!(
        registry.record(
            0x1000_0000,
            Kind::Bottom,
            flags::ALLOW_UPDATE,
            0x400,
            None,
            vec![]
        )? == 0x2000_0000,
        "host placement"
    );
    ensure!(
        registry.record(
            0x1000_0000,
            Kind::Bottom,
            update | flags::PREFER_FAST_BUILD,
            0x400,
            Some(0x1000_0000),
            vec![]
        ) == Err(Error::Invalid(
            "update that does not match its source structure"
        )),
        "update flags"
    );
    ensure!(
        registry.record(
            0x1000_0000,
            Kind::Top,
            update,
            0x400,
            Some(0x1000_0000),
            vec![]
        ) == Err(Error::Invalid(
            "update that does not match its source structure"
        )),
        "update level"
    );
    registry.record(
        0x1000_0000,
        Kind::Bottom,
        update,
        0x400,
        Some(0x1000_0000),
        vec![],
    )?;
    registry.record(0x1000_0400, Kind::Bottom, 0, 0x400, None, vec![])?;
    ensure!(
        registry.record(
            0x1000_0400,
            Kind::Bottom,
            update,
            0x400,
            Some(0x1000_0400),
            vec![]
        ) == Err(Error::Invalid(
            "update that does not match its source structure"
        )),
        "update without permission"
    );
    registry.record(0x1000_0800, Kind::Bottom, 0, 0x400, None, vec![])?;
    registry.record(0x1000_0600, Kind::Bottom, 0, 0x400, None, vec![])?;
    ensure!(
        registry.structure(0x1000_0400).is_none() && registry.structure(0x1000_0800).is_none(),
        "overwritten structures remain"
    );
    registry.record(
        0x1000_0c00,
        Kind::Bottom,
        flags::ALLOW_COMPACTION,
        0x200,
        None,
        vec![],
    )?;
    ensure!(
        registry.compact(0x1000_0c00, 0x1000_2000, 0x100)? == (0x2000_0c00, 0x2000_2000),
        "compaction placement"
    );
    ensure!(
        registry.compact(0x1000_0000, 0x1000_3000, 0x100).err()
            == Some(Error::Invalid(
                "compaction of a structure built without ALLOW_COMPACTION"
            )),
        "compaction without permission"
    );
    ensure!(
        registry.compact(0x1000_0c00, 0x1000_4000, 0).err()
            == Some(Error::Invalid("compacted size")),
        "empty compaction"
    );
    ensure!(
        registry.compact(0x1000_5000, 0x1000_6000, 0x100).err()
            == Some(Error::NoStructure {
                address: 0x1000_5000
            }),
        "compaction of nothing"
    );

    let mut instances = vec![
        Instance::new([0.0; 12], 1, 0xff, 0, 0, 0x1000_0000),
        Instance::new([0.0; 12], 2, 0xff, 0, 0, 0x1100_0000),
        Instance::new([0.0; 12], 3, 0xff, 0, 0, 0x1000_0100),
        Instance::new([0.0; 12], 4, 0xff, 0, 0, 0),
    ];
    registry.record(0x1100_0000, Kind::Top, 0, 0x400, None, vec![])?;
    let rewrite = registry.rewrite(&mut instances, 0x4000_0000);
    ensure!(
        rewrite.cleared == 2 && rewrite.holds.len() == 1,
        "rewrite counts"
    );
    ensure!(
        instances[0].structure == 0x2000_0000 && instances[0].mask() == 0xff,
        "bottom level translated"
    );
    ensure!(
        instances[1..3]
            .iter()
            .all(|instance| instance.structure == 0x4000_0000 && instance.mask() == 0),
        "invalid references redirected to the inactive structure"
    );
    ensure!(
        instances[3].structure == 0 && instances[3].mask() == 0xff,
        "null reference kept"
    );

    let (table, table_holds) = registry.bottom_table();
    ensure!(
        table.iter().map(|entry| entry[0]).collect::<Vec<_>>()
            == vec![0x1000_0000, 0x1000_0600, 0x1000_0c00, 0x1000_2000]
            && table[0][1] == 0x2000_0000
            && table_holds.len() == 1,
        "bottom table"
    );
    drop(table_holds);
    registry.record(0x1100_0000, Kind::Top, 0, 0x400, None, rewrite.holds)?;
    let (source, destination) = registry.copy(0x1100_0000, 0x1100_1000, 0x400)?;
    ensure!(
        (source, destination) == (0x3000_0000, 0x3000_1000),
        "copy placement"
    );
    ensure!(
        registry.copy(0x1100_2000, 0x1100_3000, 0x400).err()
            == Some(Error::NoStructure {
                address: 0x1100_2000
            }),
        "copy of nothing"
    );
    let weak_bottom = Arc::downgrade(&bottom_block);
    let weak_top = Arc::downgrade(&top_block);
    drop((bottom_block, top_block));
    registry.release(0x1000_0000)?;
    ensure!(
        weak_bottom.upgrade().is_some(),
        "top level did not hold its bottom level"
    );
    let holds = registry.holds_of(0x1100_0000)?;
    registry.retain(5, holds);
    registry.release(0x1100_0000)?;
    ensure!(
        registry.structures() == 0 && registry.blocks() == 0,
        "released blocks still listed"
    );
    registry.complete(4);
    ensure!(
        weak_bottom.upgrade().is_some() && weak_top.upgrade().is_some(),
        "released before its fence"
    );
    registry.complete(5);
    ensure!(
        weak_bottom.upgrade().is_none() && weak_top.upgrade().is_none() && registry.pending() == 0,
        "kept after its fence"
    );
    ensure!(
        registry.release(0x1100_0000).err()
            == Some(Error::Unmapped {
                field: "structure block",
                address: 0x1100_0000
            }),
        "second release"
    );
    Ok("block, placement, update, overwrite, copy, compaction, bottom table, instance rewrite and fence-retained release rules hold".into())
}

fn capability() -> Result<String> {
    ensure!(
        [0, 9, 10, 11, 12].map(Tier::from_host)
            == [Tier::None, Tier::None, Tier::V1_0, Tier::V1_1, Tier::V1_1],
        "tier mapping"
    );
    let none = Support { tier: Tier::None };
    let base = Support { tier: Tier::V1_0 };
    let full = Support { tier: Tier::V1_1 };
    ensure!(
        none.require(Feature::Structures) == Err(Error::Unsupported("acceleration structures")),
        "no structures"
    );
    ensure!(
        base.require(Feature::DispatchRays).is_ok()
            && base.require(Feature::InlineQueries)
                == Err(Error::Unsupported("inline ray queries")),
        "tier 1.0"
    );
    ensure!(
        base.require(Feature::IndirectDispatch) == Err(Error::Unsupported("indirect ray dispatch")),
        "indirect dispatch"
    );
    ensure!(
        [
            Feature::Structures,
            Feature::DispatchRays,
            Feature::InlineQueries,
            Feature::IndirectDispatch,
            Feature::ExtendedVertexFormats
        ]
        .iter()
        .all(|feature| full.allows(*feature)),
        "tier 1.1"
    );
    ensure!(
        Error::Unsupported("inline ray queries").hresult() == 0x8000_4001_u32 as i32,
        "unsupported result code"
    );
    Ok("tiers 0, 1.0 and 1.1 map to their features; missing features return E_NOTIMPL".into())
}

fn argument(name: &str) -> Option<String> {
    let arguments: Vec<String> = std::env::args().collect();
    arguments
        .iter()
        .position(|argument| argument == name)
        .and_then(|index| arguments.get(index + 1).cloned())
}

fn main() -> ExitCode {
    let warp = std::env::args().any(|argument| argument == "--warp");
    let mut report = Report::default();
    report.check("P01", constants());
    report.check(
        "P02",
        validation().and_then(|validation| Ok(format!("{validation}; {}", registry()?))),
    );
    report.check("P07", capability());
    let gpu_cases = (|| {
        let shader =
            std::fs::read(argument("--shader").context("missing --shader")?).context("shader")?;
        let boxes =
            std::fs::read(argument("--boxes").context("missing --boxes")?).context("box shader")?;
        let mut gpu = gpu::Gpu::open(warp)?;
        scene::exercise(&mut gpu, &shader, &boxes, &mut report)
    })();
    report.check("GPU", gpu_cases.map(|()| "cases completed".into()));
    if report.failures == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
