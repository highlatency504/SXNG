use crate::{
    gpu::{self, Gpu},
    raw::{self, TriangleFields},
};
use anyhow::{Context, Result, ensure};
use sxng_raytracing::{
    Error,
    build::{AddressSpace, Build, Level, flags},
    capability::Support,
    host::{self, Target},
    instance::Instance,
};
use windows::Win32::Graphics::Direct3D12::*;

const RAYS: usize = 64;
const GUEST: u64 = 0x40_0000;

struct Exact {
    host: u64,
    size: u64,
}

impl AddressSpace for Exact {
    fn translate(&self, address: u64, length: u64) -> Option<u64> {
        let offset = address.checked_sub(GUEST)?;
        (offset.checked_add(length)? <= self.size).then_some(self.host + offset)
    }
}

struct Case {
    name: &'static str,
    data: Vec<u8>,
    desc: [u8; raw::GEOMETRY_SIZE],
    boxes: bool,
}

const CORNERS: [[f32; 2]; 6] = [
    [0.0, 0.0],
    [1.0, 0.0],
    [0.0, 1.0],
    [1.0, 0.0],
    [1.0, 1.0],
    [0.0, 1.0],
];

fn vertices(format: u32, stride: u64, encode: fn(f32) -> Vec<u8>) -> Case {
    let data = CORNERS
        .iter()
        .flat_map(|corner| [corner[0], corner[1], 0.0].into_iter().flat_map(encode))
        .collect();
    Case {
        name: "",
        data,
        desc: raw::triangles(TriangleFields {
            vertex_format: format,
            vertex_count: 6,
            vertices: GUEST,
            stride,
            ..Default::default()
        }),
        boxes: false,
    }
}

fn cases() -> Vec<Case> {
    let float = |value: f32| value.to_le_bytes().to_vec();
    let wide = |value: f32| ((value * 32767.0) as i16).to_le_bytes().to_vec();
    let narrow = |value: f32| vec![(value * 127.0) as i8 as u8];
    let bounds: Vec<u8> = [0.0_f32, 0.0, -0.1, 0.5, 1.0, 0.1]
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let named = |name, case| Case { name, ..case };
    vec![
        named("three floats", vertices(6, 12, float)),
        named(
            "a stride with its high half set",
            vertices(6, 0xdead_beef_0000_000c, float),
        ),
        named("six-byte vertices", vertices(13, 6, wide)),
        named("three-byte vertices", vertices(31, 3, narrow)),
        Case {
            name: "three boxes with stride 0",
            data: bounds,
            desc: raw::boxes(0, 3, GUEST, 0),
            boxes: true,
        },
    ]
}

fn expected(boxes: bool) -> Vec<[u32; 2]> {
    (0..RAYS)
        .map(|ray| {
            let x = ((ray % 8) as f32 + 0.25) / 8.0;
            let y = ((ray / 8) as f32 + 0.5) / 8.0;
            let hit = 1.0_f32.to_bits();
            match boxes {
                true if x < 0.5 => [16, hit],
                true => [0, 0],
                false if x + y < 1.0 => [1, hit],
                false => [2, hit],
            }
        })
        .collect()
}

struct Built {
    structure: ID3D12Resource,
    _scratch: ID3D12Resource,
}

fn build(gpu: &Gpu, support: &Support, build: &Build) -> Result<Built> {
    let sizes = host::prebuild(&gpu.device, support, build)?;
    let (structure, destination) = host::structure_buffer(&gpu.device, sizes.result)?;
    let scratch = gpu.buffer(D3D12_HEAP_TYPE_DEFAULT, sizes.scratch)?;
    let target = Target {
        destination,
        source: 0,
        scratch: gpu::address(&scratch),
    };
    for (name, broken) in [
        (
            "destination",
            Target {
                destination: destination + 128,
                ..target
            },
        ),
        (
            "scratch",
            Target {
                scratch: target.scratch + 128,
                ..target
            },
        ),
        (
            "missing scratch",
            Target {
                scratch: 0,
                ..target
            },
        ),
        (
            "source of a full build",
            Target {
                source: destination,
                ..target
            },
        ),
    ] {
        ensure!(
            matches!(
                host::record_build(&gpu.list, support, build, broken),
                Err(Error::Invalid(_) | Error::Misaligned { .. })
            ),
            "{name} accepted"
        );
    }
    host::record_build(&gpu.list, support, build, target)?;
    Ok(Built {
        structure,
        _scratch: scratch,
    })
}

fn trace(gpu: &mut Gpu, support: &Support, case: &Case, shader: &Probe) -> Result<Vec<[u32; 2]>> {
    let size = case.data.len() as u64;
    let geometry = gpu.buffer(D3D12_HEAP_TYPE_UPLOAD, size)?;
    gpu::write(&geometry, 0, &case.data)?;
    let space = Exact {
        host: gpu::address(&geometry),
        size,
    };
    let guest = raw::bottom(&[case.desc], flags::PREFER_FAST_TRACE)?;
    guest.validate(support)?;
    let bottom = build(gpu, support, &guest.resolve(&space)?)?;

    let transform = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let address = gpu::address(&bottom.structure);
    let instance = Instance::write(&[Instance::new(transform, 0, 0xff, 0, 0, address)]);
    let instances = gpu.buffer(D3D12_HEAP_TYPE_UPLOAD, instance.len() as u64)?;
    gpu::write(&instances, 0, &instance)?;
    let scene = Build {
        flags: flags::PREFER_FAST_TRACE,
        level: Level::Top {
            count: 1,
            instances: gpu::address(&instances),
        },
    };
    let top = build(gpu, support, &scene)?;

    let bytes = (RAYS * 8) as u64;
    let results = gpu.buffer(D3D12_HEAP_TYPE_DEFAULT, bytes)?;
    let readback = gpu.buffer(D3D12_HEAP_TYPE_READBACK, bytes)?;
    unsafe {
        let list = &gpu.list;
        list.SetComputeRootSignature(&shader.root);
        list.SetPipelineState(&shader.pipeline);
        list.SetComputeRootShaderResourceView(0, gpu::address(&top.structure));
        list.SetComputeRootUnorderedAccessView(1, gpu::address(&results));
        list.Dispatch(1, 1, 1);
        gpu::transition(
            list,
            &results,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        );
        list.CopyResource(&readback, &results);
    }
    gpu.run()?;
    let hits = gpu::read(&readback, bytes as usize)?;
    let (words, _) = hits.as_chunks::<4>();
    let (hits, _) = words.as_chunks::<2>();
    Ok(hits.iter().map(|hit| hit.map(u32::from_le_bytes)).collect())
}

struct Probe {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

impl Probe {
    fn new(gpu: &Gpu, code: &[u8]) -> Result<Self> {
        unsafe {
            let root: ID3D12RootSignature = gpu
                .device
                .CreateRootSignature(0, code)
                .context("probe root signature")?;
            let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: code.as_ptr().cast(),
                    BytecodeLength: code.len(),
                },
                ..Default::default()
            };
            let pipeline = gpu
                .device
                .CreateComputePipelineState(&desc)
                .context("probe pipeline")?;
            Ok(Self { root, pipeline })
        }
    }
}

pub fn run(gpu: &mut Gpu, support: &Support, code: &[u8]) -> Result<String> {
    let shader = Probe::new(gpu, code)?;
    let cases = cases();
    for case in &cases {
        let found = trace(gpu, support, case, &shader).with_context(|| case.name.to_string())?;
        let want = expected(case.boxes);
        let wrong = found.iter().zip(&want).filter(|(a, b)| a != b).count();
        ensure!(
            wrong == 0,
            "{}: {wrong} of {RAYS} rays differ from the reference",
            case.name
        );
    }
    Ok(format!(
        "{} geometry forms built from buffers of their exact size; {RAYS} rays each match the reference",
        cases.len()
    ))
}
