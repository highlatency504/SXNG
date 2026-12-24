use crate::Report;
use crate::gpu::{self, Gpu};
use anyhow::{Context, Result, anyhow, ensure};
use std::mem::ManuallyDrop;
use std::sync::{Arc, Weak};
use sxng_raytracing::Error;
use sxng_raytracing::build::{
    AddressSpace, Boxes, Build, Geometry, Kind, Level, STRUCTURE_ALIGNMENT, Shape, Strided,
    Triangles, flags, format,
};
use sxng_raytracing::capability::{Feature, Prebuild, Support, Tier};
use sxng_raytracing::host::{self, Copy, Target};
use sxng_raytracing::instance::Instance;
use sxng_raytracing::registry::{Allocation, Registry};
use sxng_raytracing::rewrite::{Rewrite as GpuRewrite, Rewriter, table_bytes};
use windows::Win32::Graphics::Direct3D12::*;

pub const RAY_MASK: u32 = 0xfd;
const GUEST_GEOMETRY: u64 = 0x7_0000_0000;
const GUEST_SCRATCH: u64 = 0x7_1000_0000;
const GUEST_INSTANCES: u64 = 0x7_2000_0000;
const GUEST_BOTTOM: u64 = 0x9_0000_0000;
const GUEST_TOP: u64 = 0xa_0000_0000;
const GUEST_COPY: u64 = 0xb_0000_0000;
const GUEST_MISSING: u64 = GUEST_BOTTOM + 0x8_0000;
const BLOCK: u64 = 1 << 20;
const QUAD_VERTICES: u64 = 0;
const QUAD_INDICES: u64 = 256;
const SMALL_VERTICES: u64 = 512;
const SMALL_TRANSFORM: u64 = 768;
const CORNER_VERTICES: u64 = 1024;
const GEOMETRY_BYTES: u64 = 4096;
const BOX_DATA: u64 = 1280;
const GUEST_BOX_INSTANCES: u64 = GUEST_INSTANCES + 0x1000;
const BOX_AT: u64 = GUEST_BOTTOM + 0xc_0000;
const BOX_TOP_AT: u64 = GUEST_TOP + 0x8_0000;
const COMPACT_AT: u64 = GUEST_COPY + 0x8_0000;
const GUEST_GPU_INSTANCES: u64 = 0x7_3000_0000;
const BOXES: [[f32; 6]; 2] = [
    [-0.6, -0.6, 0.0, 0.6, 0.6, 0.5],
    [1.0, -1.3, 0.2, 1.7, -0.4, 0.6],
];
const BOX_PLACEMENTS: [(u32, [f32; 3]); 2] = [(70, [0.2, 0.1, 4.0]), (80, [2.3, 0.9, 6.0])];
const T_TOLERANCE: f64 = 1e-4;
const WEIGHT_TOLERANCE: f64 = 1e-3;
const EDGE_MARGIN: f64 = 1e-3;

type Vertex = [f32; 3];
const QUAD: [Vertex; 4] = [
    [-1.0, -1.0, 0.0],
    [1.0, -1.0, 0.0],
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
];
const QUAD_INDEX: [u16; 6] = [0, 1, 2, 0, 2, 3];
const SMALL: [Vertex; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
const SMALL_MATRIX: [f32; 12] = [2.0, 0.0, 0.0, 0.5, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
const CORNER: [Vertex; 3] = [[-1.0, -1.0, 0.0], [-0.2, -1.0, 0.0], [-1.0, -0.2, 0.0]];
const CORNER_MOVED: [Vertex; 3] = [[-0.7, -0.7, 0.0], [0.1, -0.7, 0.0], [-0.7, 0.1, 0.0]];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mesh {
    Quad,
    Pair,
    Missing,
}

struct Placement {
    mesh: Mesh,
    id: u32,
    mask: u8,
    offset: [f32; 3],
}

const PLACEMENTS: [Placement; 5] = [
    Placement {
        mesh: Mesh::Quad,
        id: 10,
        mask: 0xff,
        offset: [0.0, 0.0, 5.0],
    },
    Placement {
        mesh: Mesh::Pair,
        id: 20,
        mask: 0xff,
        offset: [0.25, 0.25, 3.0],
    },
    Placement {
        mesh: Mesh::Quad,
        id: 30,
        mask: 0x01,
        offset: [2.5, 0.0, 8.0],
    },
    Placement {
        mesh: Mesh::Missing,
        id: 40,
        mask: 0xff,
        offset: [0.0, 0.0, 1.0],
    },
    Placement {
        mesh: Mesh::Quad,
        id: 50,
        mask: 0x02,
        offset: [2.5, 0.0, 2.0],
    },
];

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    instance: u32,
    id: u32,
    geometry: u32,
    primitive: u32,
    t: f64,
    u: f64,
    v: f64,
}

#[derive(Default)]
struct Space(Vec<(u64, u64, u64)>);

impl Space {
    fn map(&mut self, guest: u64, size: u64, host: u64) {
        self.0.push((guest, size, host));
    }
}

impl AddressSpace for Space {
    fn translate(&self, address: u64, length: u64) -> Option<u64> {
        self.0
            .iter()
            .find(|(guest, size, _)| {
                address >= *guest
                    && address
                        .checked_add(length)
                        .is_some_and(|end| end <= guest + size)
            })
            .map(|(guest, _, host)| host + (address - guest))
    }
}

fn translation(offset: [f32; 3]) -> [f32; 12] {
    [
        1.0, 0.0, 0.0, offset[0], 0.0, 1.0, 0.0, offset[1], 0.0, 0.0, 1.0, offset[2],
    ]
}

fn apply(matrix: &[f32; 12], vertex: [f64; 3]) -> [f64; 3] {
    let row = |index: usize| {
        let base = index * 4;
        matrix[base] as f64 * vertex[0]
            + matrix[base + 1] as f64 * vertex[1]
            + matrix[base + 2] as f64 * vertex[2]
            + matrix[base + 3] as f64
    };
    [row(0), row(1), row(2)]
}

fn widen(vertex: Vertex) -> [f64; 3] {
    vertex.map(f64::from)
}

fn triangles(mesh: Mesh, corner: &[Vertex; 3]) -> Vec<(u32, u32, [[f64; 3]; 3])> {
    match mesh {
        Mesh::Quad => QUAD_INDEX
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .map(|(primitive, index)| {
                (
                    0,
                    primitive as u32,
                    [0, 1, 2].map(|corner| widen(QUAD[index[corner] as usize])),
                )
            })
            .collect(),
        Mesh::Pair => vec![
            (
                0,
                0,
                SMALL.map(|vertex| apply(&SMALL_MATRIX, widen(vertex))),
            ),
            (1, 0, corner.map(widen)),
        ],
        Mesh::Missing => QUAD_INDEX
            .as_chunks::<3>()
            .0
            .iter()
            .map(|index| {
                (
                    0,
                    0,
                    [0, 1, 2].map(|corner| widen(QUAD[index[corner] as usize])),
                )
            })
            .collect(),
    }
}

fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

pub fn origins() -> Vec<[f32; 2]> {
    (0..12)
        .flat_map(|row| {
            (0..16).map(move |column| {
                [
                    -1.9 + 0.37 * column as f32 + 0.0113,
                    -1.9 + 0.33 * row as f32 + 0.0071,
                ]
            })
        })
        .collect()
}

fn reference(
    origins: &[[f32; 2]],
    active: impl Fn(&Placement) -> bool,
    corner: &[Vertex; 3],
) -> Result<Vec<Option<Hit>>> {
    let mut world = Vec::new();
    for (instance, placement) in PLACEMENTS
        .iter()
        .enumerate()
        .filter(|(_, placement)| active(placement))
    {
        let matrix = translation(placement.offset);
        for (geometry, primitive, vertices) in triangles(placement.mesh, corner) {
            world.push((
                instance as u32,
                placement.id,
                geometry,
                primitive,
                vertices.map(|vertex| apply(&matrix, vertex)),
            ));
        }
    }
    origins
        .iter()
        .enumerate()
        .map(|(ray, origin)| {
            let point = [origin[0] as f64, origin[1] as f64];
            let mut hits = Vec::new();
            for (instance, id, geometry, primitive, [a, b, c]) in &world {
                let ab = [b[0] - a[0], b[1] - a[1]];
                let ac = [c[0] - a[0], c[1] - a[1]];
                let ap = [point[0] - a[0], point[1] - a[1]];
                let det = cross(ab, ac);
                let u = cross(ap, ac) / det;
                let v = cross(ab, ap) / det;
                let w = 1.0 - u - v;
                if [u, v, w].iter().any(|weight| weight.abs() < EDGE_MARGIN) {
                    return Err(anyhow!(
                        "ray {ray} passes within {EDGE_MARGIN} of a triangle edge"
                    ));
                }
                let t = a[2] + u * (b[2] - a[2]) + v * (c[2] - a[2]);
                if u > 0.0 && v > 0.0 && w > 0.0 && (0.001..=100.0).contains(&t) {
                    hits.push(Hit {
                        instance: *instance,
                        id: *id,
                        geometry: *geometry,
                        primitive: *primitive,
                        t,
                        u,
                        v,
                    });
                }
            }
            hits.sort_by(|first, second| first.t.total_cmp(&second.t));
            if let [first, second, ..] = hits.as_slice() {
                ensure!(
                    second.t - first.t > EDGE_MARGIN,
                    "ray {ray} has two hits at the same distance"
                );
            }
            Ok(hits.first().copied())
        })
        .collect()
}

fn compare(found: &[Option<Hit>], expected: &[Option<Hit>]) -> Result<(usize, usize)> {
    ensure!(found.len() == expected.len(), "result count");
    for (ray, (found, expected)) in found.iter().zip(expected).enumerate() {
        match (found, expected) {
            (None, None) => {}
            (Some(found), Some(expected)) => ensure!(
                (found.instance, found.id, found.geometry, found.primitive)
                    == (
                        expected.instance,
                        expected.id,
                        expected.geometry,
                        expected.primitive
                    )
                    && (found.t - expected.t).abs() <= T_TOLERANCE
                    && (found.u - expected.u).abs() <= WEIGHT_TOLERANCE
                    && (found.v - expected.v).abs() <= WEIGHT_TOLERANCE,
                "ray {ray}: found {found:?}, expected {expected:?}"
            ),
            _ => return Err(anyhow!("ray {ray}: found {found:?}, expected {expected:?}")),
        }
    }
    let hits = found.iter().flatten().count();
    Ok((hits, found.len() - hits))
}

fn geometry_bytes(corner: &[Vertex; 3]) -> Vec<u8> {
    let mut bytes = vec![0; GEOMETRY_BYTES as usize];
    let mut put = |offset: u64, values: &[u8]| {
        bytes[offset as usize..offset as usize + values.len()].copy_from_slice(values);
    };
    let floats = |values: &[f32]| {
        values
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>()
    };
    put(QUAD_VERTICES, &floats(QUAD.as_flattened()));
    put(
        QUAD_INDICES,
        &QUAD_INDEX
            .iter()
            .flat_map(|index| index.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    put(SMALL_VERTICES, &floats(SMALL.as_flattened()));
    put(SMALL_TRANSFORM, &floats(&SMALL_MATRIX));
    put(CORNER_VERTICES, &floats(corner.as_flattened()));
    put(BOX_DATA, &floats(BOXES.as_flattened()));
    bytes
}

fn triangles_at(transform: u64, vertices: u64, count: u32) -> Triangles {
    Triangles {
        transform,
        index_format: format::UNKNOWN,
        index_count: 0,
        indices: 0,
        vertex_format: format::R32G32B32_FLOAT,
        vertex_count: count,
        vertices: Strided {
            address: vertices,
            stride: 12,
        },
    }
}

pub fn quad_build() -> Build {
    let quad = Triangles {
        index_format: format::R16_UINT,
        index_count: 6,
        indices: GUEST_GEOMETRY + QUAD_INDICES,
        ..triangles_at(0, GUEST_GEOMETRY + QUAD_VERTICES, 4)
    };
    Build {
        flags: flags::ALLOW_COMPACTION | flags::PREFER_FAST_TRACE,
        level: Level::Bottom(vec![Geometry {
            flags: flags::OPAQUE,
            shape: Shape::Triangles(quad),
        }]),
    }
}

fn pair_build(build_flags: u32) -> Build {
    let small = triangles_at(
        GUEST_GEOMETRY + SMALL_TRANSFORM,
        GUEST_GEOMETRY + SMALL_VERTICES,
        3,
    );
    let corner = triangles_at(0, GUEST_GEOMETRY + CORNER_VERTICES, 3);
    Build {
        flags: build_flags,
        level: Level::Bottom(vec![
            Geometry {
                flags: flags::OPAQUE,
                shape: Shape::Triangles(small),
            },
            Geometry {
                flags: flags::OPAQUE,
                shape: Shape::Triangles(corner),
            },
        ]),
    }
}

fn top_build() -> Build {
    Build {
        flags: flags::PREFER_FAST_TRACE,
        level: Level::Top {
            count: PLACEMENTS.len() as u32,
            instances: GUEST_INSTANCES,
        },
    }
}

fn guest_instances(first: u64, quad: u64, pair: u64) -> Vec<Instance> {
    PLACEMENTS
        .iter()
        .enumerate()
        .map(|(index, placement)| {
            let structure = match placement.mesh {
                Mesh::Quad if index == 0 => first,
                Mesh::Quad => quad,
                Mesh::Pair => pair,
                Mesh::Missing => GUEST_MISSING,
            };
            Instance::new(
                translation(placement.offset),
                placement.id,
                placement.mask,
                0,
                0,
                structure,
            )
        })
        .collect()
}

fn box_build() -> Build {
    let boxes = Boxes {
        count: BOXES.len() as u64,
        boxes: Strided {
            address: GUEST_GEOMETRY + BOX_DATA,
            stride: 24,
        },
    };
    Build {
        flags: flags::PREFER_FAST_TRACE,
        level: Level::Bottom(vec![Geometry {
            flags: flags::OPAQUE,
            shape: Shape::Boxes(boxes),
        }]),
    }
}

fn box_top_build() -> Build {
    Build {
        flags: flags::PREFER_FAST_TRACE,
        level: Level::Top {
            count: BOX_PLACEMENTS.len() as u32,
            instances: GUEST_BOX_INSTANCES,
        },
    }
}

fn box_reference(origins: &[[f32; 2]]) -> Result<Vec<Option<Hit>>> {
    origins
        .iter()
        .enumerate()
        .map(|(ray, origin)| {
            let (x, y) = (origin[0] as f64, origin[1] as f64);
            let mut hits = Vec::new();
            for (instance, (id, offset)) in BOX_PLACEMENTS.iter().enumerate() {
                for (primitive, bounds) in BOXES.iter().enumerate() {
                    let low = [0, 1, 2].map(|axis| bounds[axis] as f64 + offset[axis] as f64);
                    let high = [0, 1, 2].map(|axis| bounds[axis + 3] as f64 + offset[axis] as f64);
                    let edges = [x - low[0], high[0] - x, y - low[1], high[1] - y];
                    ensure!(
                        edges.iter().all(|edge| edge.abs() >= EDGE_MARGIN),
                        "ray {ray} passes within {EDGE_MARGIN} of a box edge"
                    );
                    if edges.iter().all(|edge| *edge > 0.0) {
                        hits.push(Hit {
                            instance: instance as u32,
                            id: *id,
                            geometry: 0,
                            primitive: primitive as u32,
                            t: low[2],
                            u: 0.0,
                            v: 0.0,
                        });
                    }
                }
            }
            hits.sort_by(|first, second| first.t.total_cmp(&second.t));
            if let [first, second, ..] = hits.as_slice() {
                ensure!(
                    second.t - first.t > EDGE_MARGIN,
                    "ray {ray} has two box hits at the same distance"
                );
            }
            Ok(hits.first().copied())
        })
        .collect()
}

fn round_up(value: u64) -> u64 {
    value.div_ceil(STRUCTURE_ALIGNMENT) * STRUCTURE_ALIGNMENT
}

struct Tracer {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    origins: ID3D12Resource,
    results: ID3D12Resource,
    readback: ID3D12Resource,
    count: u32,
    boxes: u64,
}

impl Tracer {
    fn new(gpu: &Gpu, shader: &[u8], origins: &[[f32; 2]], boxes: Option<u64>) -> Result<Self> {
        let root: ID3D12RootSignature =
            unsafe { gpu.device.CreateRootSignature(0, shader) }.context("root signature")?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: shader.as_ptr().cast(),
                BytecodeLength: shader.len(),
            },
            ..Default::default()
        };
        let pipeline = unsafe { gpu.device.CreateComputePipelineState(&desc) };
        drop(ManuallyDrop::into_inner(desc.pRootSignature));
        let pipeline: ID3D12PipelineState = pipeline.context("ray query pipeline")?;
        let bytes = origins
            .as_flattened()
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect::<Vec<_>>();
        let origin_buffer = gpu.buffer(D3D12_HEAP_TYPE_UPLOAD, bytes.len() as u64)?;
        gpu::write(&origin_buffer, 0, &bytes)?;
        let size = origins.len() as u64 * 32;
        let boxes = boxes.unwrap_or(gpu::address(&origin_buffer));
        Ok(Self {
            root,
            pipeline,
            boxes,
            origins: origin_buffer,
            results: gpu.buffer(D3D12_HEAP_TYPE_DEFAULT, size)?,
            readback: gpu.buffer(D3D12_HEAP_TYPE_READBACK, size)?,
            count: origins.len() as u32,
        })
    }

    fn record(&self, gpu: &Gpu, scene: u64) {
        let list = &gpu.list;
        let constants = [self.count, RAY_MASK];
        unsafe {
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRootShaderResourceView(0, scene);
            list.SetComputeRootShaderResourceView(1, gpu::address(&self.origins));
            list.SetComputeRootUnorderedAccessView(2, gpu::address(&self.results));
            list.SetComputeRoot32BitConstants(3, 2, constants.as_ptr().cast(), 0);
            list.SetComputeRootShaderResourceView(4, self.boxes);
            list.Dispatch(self.count.div_ceil(64), 1, 1);
        }
        gpu::transition(
            list,
            &self.results,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        );
        unsafe {
            list.CopyBufferRegion(&self.readback, 0, &self.results, 0, self.count as u64 * 32)
        };
        gpu::transition(
            list,
            &self.results,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        );
    }

    fn results(&self) -> Result<Vec<Option<Hit>>> {
        let bytes = gpu::read(&self.readback, self.count as usize * 32)?;
        Ok(bytes
            .as_chunks::<32>()
            .0
            .iter()
            .map(|record| {
                let word = |index: usize| {
                    u32::from_le_bytes(record[index * 4..index * 4 + 4].try_into().unwrap())
                };
                let float = |index: usize| f32::from_bits(word(index)) as f64;
                (word(0) != 0).then(|| Hit {
                    id: word(1),
                    instance: word(2),
                    primitive: word(3),
                    geometry: word(4),
                    t: float(5),
                    u: float(6),
                    v: float(7),
                })
            })
            .collect())
    }
}

struct Scene<'a> {
    gpu: &'a mut Gpu,
    support: Support,
    space: Space,
    registry: Registry<ID3D12Resource>,
    scratch: u64,
    geometry: ID3D12Resource,
    instances: ID3D12Resource,
    inactive: host::Inactive,
}

impl Scene<'_> {
    fn block(&mut self, guest: u64) -> Result<Arc<Allocation<ID3D12Resource>>> {
        let (buffer, address) = host::structure_buffer(&self.gpu.device, BLOCK)?;
        Ok(self.registry.add_block(guest, BLOCK, address, buffer)?)
    }

    fn bottom(&mut self, build: &Build, at: u64, size: u64, source: Option<u64>) -> Result<()> {
        let destination =
            self.registry
                .record(at, Kind::Bottom, build.flags, size, source, Vec::new())?;
        let resolved = build.resolve(&self.space)?;
        let target = Target {
            destination,
            source: if build.is_update() { destination } else { 0 },
            scratch: self.scratch,
        };
        Ok(host::record_build(
            &self.gpu.list,
            &self.support,
            &resolved,
            target,
        )?)
    }

    fn top(&mut self, at: u64, size: u64, guest: &[Instance]) -> Result<u32> {
        let mut instances = Instance::read(&Instance::write(guest))?;
        let rewrite = self.registry.rewrite(&mut instances, self.inactive.address);
        ensure!(
            instances
                .iter()
                .filter(|instance| instance.structure == self.inactive.address)
                .all(|instance| instance.mask() == 0),
            "an instance of the inactive structure is visible"
        );
        gpu::write(&self.instances, 0, &Instance::write(&instances))?;
        let build = top_build();
        let destination =
            self.registry
                .record(at, Kind::Top, build.flags, size, None, rewrite.holds)?;
        let host_build = build.with_instances(gpu::address(&self.instances));
        host::record_build(
            &self.gpu.list,
            &self.support,
            &host_build,
            Target {
                destination,
                source: 0,
                scratch: self.scratch,
            },
        )?;
        Ok(rewrite.cleared)
    }
}

fn unsupported_host(gpu: &Gpu) -> Result<()> {
    let none = Support { tier: Tier::None };
    let build = quad_build();
    ensure!(
        host::prebuild(&gpu.device, &none, &build)? == Prebuild::NONE,
        "unsupported prebuild was not zero"
    );
    let target = Target {
        destination: 256,
        source: 0,
        scratch: 256,
    };
    let refused = host::record_build(&gpu.list, &none, &build, target);
    ensure!(
        refused == Err(Error::Unsupported("acceleration structures")),
        "unsupported build was not refused: {refused:?}"
    );
    Ok(())
}

pub fn exercise(
    gpu: &mut Gpu,
    shader: &[u8],
    box_shader: &[u8],
    report: &mut Report,
) -> Result<()> {
    let support = host::support(&gpu.device);
    unsupported_host(gpu)?;
    let tier = format!("{} reports tier {:?}", gpu.name, support.tier);
    if !support.allows(Feature::InlineQueries) {
        let refused = support.require(Feature::InlineQueries);
        ensure!(
            refused == Err(Error::Unsupported("inline ray queries")),
            "inline query refusal"
        );
        report.pass("P08", format!("{tier}; inline queries return an explicit unsupported result and trace cases are skipped"));
        return Ok(());
    }
    report.pass(
        "P08",
        format!("{tier}; a forced unsupported tier gives zero prebuild sizes and refuses builds"),
    );

    let origins = origins();
    let expected = reference(
        &origins,
        |placement| placement.mesh != Mesh::Missing && placement.mask as u32 & RAY_MASK != 0,
        &CORNER,
    )?;
    let unmasked = reference(&origins, |_| true, &CORNER)?;
    let moved = reference(
        &origins,
        |placement| placement.mesh != Mesh::Missing && placement.mask as u32 & RAY_MASK != 0,
        &CORNER_MOVED,
    )?;
    let tracer = Tracer::new(gpu, shader, &origins, None)?;

    let geometry = gpu.buffer(D3D12_HEAP_TYPE_UPLOAD, GEOMETRY_BYTES)?;
    gpu::write(&geometry, 0, &geometry_bytes(&CORNER))?;
    let instances = gpu.buffer(D3D12_HEAP_TYPE_UPLOAD, PLACEMENTS.len() as u64 * 64)?;
    let quad = quad_build();
    let pair = pair_build(flags::ALLOW_UPDATE);
    let pre_quad = host::prebuild(&gpu.device, &support, &quad)?;
    let pre_pair = host::prebuild(&gpu.device, &support, &pair)?;
    let pre_top = host::prebuild(&gpu.device, &support, &top_build())?;
    let box_tracer = Tracer::new(
        gpu,
        box_shader,
        &origins,
        Some(gpu::address(&geometry) + BOX_DATA),
    )?;
    let pre_box = host::prebuild(&gpu.device, &support, &box_build())?;
    let pre_box_top = host::prebuild(&gpu.device, &support, &box_top_build())?;
    let scratch_size = round_up(
        [pre_quad, pre_pair, pre_top, pre_box, pre_box_top]
            .iter()
            .flat_map(|prebuild| [prebuild.scratch, prebuild.update_scratch])
            .max()
            .unwrap_or(0),
    );
    let scratch_buffer = gpu.buffer(D3D12_HEAP_TYPE_DEFAULT, scratch_size)?;
    let mut space = Space::default();
    space.map(GUEST_GEOMETRY, GEOMETRY_BYTES, gpu::address(&geometry));
    space.map(GUEST_SCRATCH, scratch_size, gpu::address(&scratch_buffer));
    let scratch = space
        .translate(GUEST_SCRATCH, scratch_size)
        .context("scratch")?;
    let quad_at = GUEST_BOTTOM;
    let pair_at = GUEST_BOTTOM + round_up(pre_quad.result);
    let inactive = host::inactive_structure(&gpu.device, &gpu.list, &support)?;
    let mut scene = Scene {
        inactive,
        gpu,
        support,
        space,
        registry: Registry::default(),
        scratch,
        geometry,
        instances,
    };
    let bottom_block = Arc::downgrade(&scene.block(GUEST_BOTTOM)?);
    let top_block = Arc::downgrade(&scene.block(GUEST_TOP)?);
    let copy_block = Arc::downgrade(&scene.block(GUEST_COPY)?);

    scene.bottom(&quad, quad_at, pre_quad.result, None)?;
    scene.bottom(&pair, pair_at, pre_pair.result, None)?;
    let cleared = scene.top(
        GUEST_TOP,
        pre_top.result,
        &guest_instances(quad_at, quad_at, pair_at),
    )?;
    scene.gpu.run()?;
    let scene_host = scene
        .registry
        .structure(GUEST_TOP)
        .context("top level")?
        .host;
    tracer.record(scene.gpu, scene_host);
    scene.gpu.run()?;
    let first = tracer.results()?;
    let (hits, misses) = compare(&first, &expected)?;
    report.pass(
        "P03",
        format!(
            "{hits} hits and {misses} misses over {} rays; IDs, instance, geometry and primitive indices exact; t within {T_TOLERANCE}, barycentrics within {WEIGHT_TOLERANCE}",
            origins.len()
        ),
    );

    let hidden = |instance: u32| {
        unmasked
            .iter()
            .flatten()
            .filter(|hit| hit.instance == instance)
            .count()
    };
    let reported = |instance: u32| {
        first
            .iter()
            .flatten()
            .filter(|hit| hit.instance == instance)
            .count()
    };
    ensure!(
        cleared == 1,
        "expected one cleared instance, found {cleared}"
    );
    ensure!(
        hidden(3) > 0 && hidden(4) > 0,
        "the grid does not cover the cleared or masked instances"
    );
    ensure!(
        reported(3) == 0 && reported(4) == 0,
        "a cleared or masked instance was hit"
    );
    report.pass(
        "P04",
        format!(
            "unknown structure address redirected to the inactive structure with mask 0 and masked instance excluded; they would be closest for {} and {} rays",
            hidden(3),
            hidden(4)
        ),
    );

    let rewriter = Rewriter::new(&scene.gpu.device, &scene.support)?;
    let guest_bytes = Instance::write(&guest_instances(quad_at, quad_at, pair_at));
    let length = guest_bytes.len() as u64;
    let guest_buffer = scene.gpu.buffer(D3D12_HEAP_TYPE_UPLOAD, length)?;
    gpu::write(&guest_buffer, 0, &guest_bytes)?;
    scene
        .space
        .map(GUEST_GPU_INSTANCES, length, gpu::address(&guest_buffer));
    let source = scene
        .space
        .translate(GUEST_GPU_INSTANCES, length)
        .context("guest instances")?;
    let (table, holds) = scene.registry.bottom_table();
    ensure!(
        table.windows(2).all(|pair| pair[0][0] < pair[1][0]),
        "the bottom table is not sorted"
    );
    let table_data = table_bytes(&table);
    let table_buffer = scene
        .gpu
        .buffer(D3D12_HEAP_TYPE_UPLOAD, table_data.len() as u64)?;
    gpu::write(&table_buffer, 0, &table_data)?;
    let rewritten = scene.gpu.buffer(D3D12_HEAP_TYPE_DEFAULT, length)?;
    let rewritten_readback = scene.gpu.buffer(D3D12_HEAP_TYPE_READBACK, length)?;
    rewriter.record(
        &scene.gpu.list,
        GpuRewrite {
            table: gpu::address(&table_buffer),
            entries: table.len() as u32,
            source,
            destination: gpu::address(&rewritten),
            count: PLACEMENTS.len() as u32,
            inactive: scene.inactive.address,
        },
    )?;
    gpu::transition(
        &scene.gpu.list,
        &rewritten,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
    );
    unsafe {
        scene
            .gpu
            .list
            .CopyBufferRegion(&rewritten_readback, 0, &rewritten, 0, length)
    };
    gpu::transition(
        &scene.gpu.list,
        &rewritten,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
    );
    let gpu_top = top_build();
    let destination = scene.registry.record(
        GUEST_TOP,
        Kind::Top,
        gpu_top.flags,
        pre_top.result,
        None,
        holds,
    )?;
    host::record_build(
        &scene.gpu.list,
        &scene.support,
        &gpu_top.with_instances(gpu::address(&rewritten)),
        Target {
            destination,
            source: 0,
            scratch: scene.scratch,
        },
    )?;
    scene.gpu.run()?;
    let mut on_cpu = Instance::read(&guest_bytes)?;
    scene.registry.rewrite(&mut on_cpu, scene.inactive.address);
    ensure!(
        gpu::read(&rewritten_readback, length as usize)? == Instance::write(&on_cpu),
        "the GPU rewrite differs from the CPU rewrite"
    );
    tracer.record(scene.gpu, scene_host);
    scene.gpu.run()?;
    let (hits, misses) = compare(&tracer.results()?, &expected)?;
    report.pass(
        "P11",
        format!(
            "instance descriptions in guest GPU memory rewritten by a compute pass over a {}-entry table match the CPU rewrite byte for byte; {hits} hits and {misses} misses unchanged",
            table.len()
        ),
    );

    let sizes = scene.gpu.buffer(D3D12_HEAP_TYPE_DEFAULT, 256)?;
    let sizes_readback = scene.gpu.buffer(D3D12_HEAP_TYPE_READBACK, 256)?;
    ensure!(
        scene.registry.compactable(pair_at)
            == Err(Error::Invalid(
                "compaction of a structure built without ALLOW_COMPACTION"
            )),
        "a structure without ALLOW_COMPACTION was accepted for compaction"
    );
    let quad_host = scene.registry.compactable(quad_at)?;
    host::record_compacted_sizes(
        &scene.gpu.list,
        &scene.support,
        gpu::address(&sizes),
        &[quad_host],
    )?;
    gpu::transition(
        &scene.gpu.list,
        &sizes,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_COPY_SOURCE,
    );
    unsafe {
        scene
            .gpu
            .list
            .CopyBufferRegion(&sizes_readback, 0, &sizes, 0, 8)
    };
    scene.gpu.run()?;
    let compacted = u64::from_le_bytes(gpu::read(&sizes_readback, 8)?.try_into().unwrap());
    ensure!(
        compacted > 0 && compacted <= pre_quad.result,
        "compacted size {compacted} is outside 1..={}",
        pre_quad.result
    );
    let (source, destination) = scene.registry.compact(quad_at, COMPACT_AT, compacted)?;
    host::record_copy(
        &scene.gpu.list,
        &scene.support,
        destination,
        source,
        Copy::Compact,
    )?;
    scene.top(
        GUEST_TOP,
        pre_top.result,
        &guest_instances(COMPACT_AT, quad_at, pair_at),
    )?;
    scene.gpu.run()?;
    tracer.record(scene.gpu, scene_host);
    scene.gpu.run()?;
    let (hits, misses) = compare(&tracer.results()?, &expected)?;
    report.pass(
        "P09",
        format!(
            "the quad compacted from {} to {compacted} bytes using the emitted size; {hits} hits and {misses} misses unchanged; a structure without ALLOW_COMPACTION is refused",
            pre_quad.result
        ),
    );

    let copy_at = GUEST_COPY;
    let (source, destination) = scene.registry.copy(quad_at, copy_at, pre_quad.result)?;
    host::record_copy(
        &scene.gpu.list,
        &scene.support,
        destination,
        source,
        Copy::Clone,
    )?;
    gpu::write(
        &scene.geometry,
        CORNER_VERTICES as usize,
        &geometry_bytes(&CORNER_MOVED)[CORNER_VERTICES as usize..CORNER_VERTICES as usize + 36],
    )?;
    scene.bottom(
        &pair_build(flags::ALLOW_UPDATE | flags::PERFORM_UPDATE),
        pair_at,
        pre_pair.result,
        Some(pair_at),
    )?;
    scene.top(
        GUEST_TOP,
        pre_top.result,
        &guest_instances(copy_at, quad_at, pair_at),
    )?;
    scene.gpu.run()?;
    tracer.record(scene.gpu, scene_host);
    scene.gpu.run()?;
    let second = tracer.results()?;
    let (hits, misses) = compare(&second, &moved)?;
    let changed = first
        .iter()
        .zip(&second)
        .filter(|(before, after)| {
            before.map(|hit| (hit.instance, hit.geometry))
                != after.map(|hit| (hit.instance, hit.geometry))
        })
        .count();
    ensure!(changed > 0, "the update did not change any result");
    report.pass("P06", format!("clone copy of the quad and in-place update of the pair: {hits} hits and {misses} misses match the moved geometry; {changed} rays changed"));

    let box_reference = box_reference(&origins)?;
    scene.bottom(&box_build(), BOX_AT, pre_box.result, None)?;
    let box_instances = scene
        .gpu
        .buffer(D3D12_HEAP_TYPE_UPLOAD, BOX_PLACEMENTS.len() as u64 * 64)?;
    let mut placed = BOX_PLACEMENTS
        .iter()
        .map(|(id, offset)| Instance::new(translation(*offset), *id, 0xff, 0, 0, BOX_AT))
        .collect::<Vec<_>>();
    let rewrite = scene.registry.rewrite(&mut placed, scene.inactive.address);
    ensure!(rewrite.cleared == 0, "a box instance was cleared");
    gpu::write(&box_instances, 0, &Instance::write(&placed))?;
    let box_top = box_top_build();
    let destination = scene.registry.record(
        BOX_TOP_AT,
        Kind::Top,
        box_top.flags,
        pre_box_top.result,
        None,
        rewrite.holds,
    )?;
    host::record_build(
        &scene.gpu.list,
        &scene.support,
        &box_top.with_instances(gpu::address(&box_instances)),
        Target {
            destination,
            source: 0,
            scratch: scene.scratch,
        },
    )?;
    scene.gpu.run()?;
    box_tracer.record(scene.gpu, destination);
    scene.gpu.run()?;
    let (hits, misses) = compare(&box_tracer.results()?, &box_reference)?;
    let primitives = |index: u32| {
        box_reference
            .iter()
            .flatten()
            .filter(|hit| hit.primitive == index)
            .count()
    };
    ensure!(
        primitives(0) > 0 && primitives(1) > 0,
        "the grid does not reach both boxes"
    );
    report.pass(
        "P10",
        format!("two procedural boxes in two instances: {hits} hits and {misses} misses with exact instance and primitive indices and t within {T_TOLERANCE}"),
    );

    scene.registry.release(GUEST_BOTTOM)?;
    ensure!(
        bottom_block.upgrade().is_some(),
        "the top level did not keep its bottom levels"
    );
    tracer.record(scene.gpu, scene_host);
    let fence = scene.gpu.submit()?;
    let holds = scene.registry.holds_of(GUEST_TOP)?;
    scene.registry.retain(fence, holds);
    scene.registry.release(GUEST_TOP)?;
    scene.registry.release(GUEST_COPY)?;
    let alive = |blocks: &[&Weak<Allocation<ID3D12Resource>>]| {
        blocks
            .iter()
            .filter(|block| block.upgrade().is_some())
            .count()
    };
    let blocks = [&bottom_block, &top_block, &copy_block];
    ensure!(
        scene.registry.blocks() == 0 && scene.registry.structures() == 0,
        "registry still names structures"
    );
    ensure!(
        alive(&blocks) == 3,
        "a structure buffer was released during in-flight work"
    );
    scene.gpu.wait(fence)?;
    compare(&tracer.results()?, &moved)?;
    scene.registry.complete(fence);
    ensure!(
        scene.registry.pending() == 0 && alive(&blocks) == 0,
        "structure buffers survived completion"
    );
    report.pass("P05", format!("blocks released before and during fence {fence} stayed alive until completion; results unchanged; all three host buffers released after it"));
    Ok(())
}
