mod api;
mod gpu;
mod stream;

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use windows::{
    Win32::Graphics::{
        Direct3D12::*,
        Dxgi::Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32G32_FLOAT},
    },
    core::PCSTR,
};

use api::{
    Api, BIND_CONSTANTS, BIND_TABLE, BIND_VIEW, Binding, Blob, CACHE_DAMAGED, CACHE_DISABLED,
    CACHE_HIT, CACHE_REJECTED, CACHE_STORED, CONSOLE_NUMBERING, Diagnostic, Factory,
    GraphicsRequest, INPUT_LAYOUT, InterfaceDesc, NONE, PHASE_BINDING, PHASE_CONFIG, PHASE_CREATE,
    PHASE_ROOT, PHASE_SHADER, PHASE_STATE, PHASE_STREAM, RESOURCE_HEAP, RootView, S_OK,
    SAMPLER_HEAP, StageInterface, VIEW_CBV, VIEW_SRV_TABLE,
};
use gpu::{Gpu, TARGET};
use stream::Stream;

const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
const E_NOTIMPL: i32 = 0x8000_4001_u32 as i32;
const E_BOUNDS: i32 = 0x8000_000B_u32 as i32;
const INSUFFICIENT_BUFFER: i32 = 0x8007_007A_u32 as i32;
const HEAP: u32 = 16;
const ELEMENTS: u32 = 4096;
const CONSTANTS: [u32; 2] = [3, 7];
const TINT: [f32; 4] = [1.0, 1.0, 0.0, 1.0];
const CLEAR: [f32; 4] = [0.0, 0.0, 64.0 / 255.0, 0.0];

type Variant<'a> = (&'a str, Vec<u8>, Vec<u8>, Vec<u8>, Stream);

struct Programs {
    compute: Vec<u8>,
    vertex: Vec<u8>,
    pixel: Vec<u8>,
    compute_root: Vec<u8>,
    narrow_root: Vec<u8>,
    draw_root: Vec<u8>,
}

fn constants(
    register: u32,
    count: u32,
    visibility: D3D12_SHADER_VISIBILITY,
) -> D3D12_ROOT_PARAMETER1 {
    D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            Constants: D3D12_ROOT_CONSTANTS {
                ShaderRegister: register,
                RegisterSpace: 0,
                Num32BitValues: count,
            },
        },
        ShaderVisibility: visibility,
    }
}

fn table(
    ranges: &[D3D12_DESCRIPTOR_RANGE1],
    visibility: D3D12_SHADER_VISIBILITY,
) -> D3D12_ROOT_PARAMETER1 {
    D3D12_ROOT_PARAMETER1 {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        Anonymous: D3D12_ROOT_PARAMETER1_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                NumDescriptorRanges: ranges.len() as u32,
                pDescriptorRanges: ranges.as_ptr(),
            },
        },
        ShaderVisibility: visibility,
    }
}

fn range(
    kind: D3D12_DESCRIPTOR_RANGE_TYPE,
    count: u32,
    register: u32,
    space: u32,
    offset: u32,
) -> D3D12_DESCRIPTOR_RANGE1 {
    D3D12_DESCRIPTOR_RANGE1 {
        RangeType: kind,
        NumDescriptors: count,
        BaseShaderRegister: register,
        RegisterSpace: space,
        Flags: if count == u32::MAX {
            D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE
        } else {
            D3D12_DESCRIPTOR_RANGE_FLAG_NONE
        },
        OffsetInDescriptorsFromTableStart: offset,
    }
}

fn root(
    parameters: &[D3D12_ROOT_PARAMETER1],
    samplers: &[D3D12_STATIC_SAMPLER_DESC],
    flags: D3D12_ROOT_SIGNATURE_FLAGS,
) -> Result<Vec<u8>> {
    gpu::serialize(&D3D12_ROOT_SIGNATURE_DESC1 {
        NumParameters: parameters.len() as u32,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: samplers.len() as u32,
        pStaticSamplers: if samplers.is_empty() {
            std::ptr::null()
        } else {
            samplers.as_ptr()
        },
        Flags: flags,
    })
}

impl Programs {
    fn build() -> Result<Self> {
        let compute_source = include_str!("compute.hlsl");
        let draw_source = include_str!("draw.hlsl");
        let all = D3D12_SHADER_VISIBILITY_ALL;
        let append = D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND;
        let views = [
            range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0),
            range(D3D12_DESCRIPTOR_RANGE_TYPE_UAV, 1, 0, 0, append),
            range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, u32::MAX, 0, 1, append),
        ];
        let root_view = D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_CBV,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                    ShaderRegister: 1,
                    RegisterSpace: 0,
                    Flags: D3D12_ROOT_DESCRIPTOR_FLAG_NONE,
                },
            },
            ShaderVisibility: all,
        };
        let compute_root = root(
            &[constants(0, 2, all), table(&views, all), root_view],
            &[],
            D3D12_ROOT_SIGNATURE_FLAG_NONE,
        )?;
        let narrow_root = root(
            &[constants(0, 2, all), table(&views[..1], all)],
            &[],
            D3D12_ROOT_SIGNATURE_FLAG_NONE,
        )?;
        let pixel = D3D12_SHADER_VISIBILITY_PIXEL;
        let texture = [range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0)];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_POINT,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            MaxLOD: D3D12_FLOAT32_MAX,
            ShaderVisibility: pixel,
            ..Default::default()
        };
        let draw_root = root(
            &[constants(0, 4, pixel), table(&texture, pixel)],
            &[sampler],
            D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
        )?;
        Ok(Self {
            compute: gpu::compile(compute_source, "main", "cs_5_1")?,
            vertex: gpu::compile(draw_source, "vs_main", "vs_5_1")?,
            pixel: gpu::compile(draw_source, "ps_main", "ps_5_1")?,
            compute_root,
            narrow_root,
            draw_root,
        })
    }
}

fn elements() -> [D3D12_INPUT_ELEMENT_DESC; 2] {
    let element = |name: &'static [u8], offset| D3D12_INPUT_ELEMENT_DESC {
        SemanticName: PCSTR(name.as_ptr()),
        SemanticIndex: 0,
        Format: DXGI_FORMAT_R32G32_FLOAT,
        InputSlot: 0,
        AlignedByteOffset: offset,
        InputSlotClass: D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA,
        InstanceDataStepRate: 0,
    };
    [element(b"POSITION\0", 0), element(b"TEXCOORD\0", 8)]
}

fn texels() -> Vec<u8> {
    let mut pixels = Vec::with_capacity(64);
    for y in 0..4u32 {
        for x in 0..4u32 {
            pixels.extend_from_slice(&[
                (x * 85) as u8,
                (y * 85) as u8,
                (((x + y) % 4) * 85) as u8,
                255,
            ]);
        }
    }
    pixels
}

fn verify_draw(pixels: &[u8], blue: u8) -> Result<()> {
    let texels = texels();
    for y in 0..TARGET {
        for x in 0..TARGET {
            let texel = (((y / 16) * 4 + x / 16) * 4) as usize;
            let expected = [texels[texel], texels[texel + 1], blue, 255];
            let at = ((y * TARGET + x) * 4) as usize;
            ensure!(
                pixels[at..at + 4] == expected,
                "pixel ({x},{y}) {:?} expected {expected:?}",
                &pixels[at..at + 4]
            );
        }
    }
    Ok(())
}

fn expect(code: i32, diagnostic: Diagnostic, hresult: i32, phase: u32, what: &str) -> Result<()> {
    ensure!(
        code == hresult && diagnostic.phase == phase && diagnostic.hresult == hresult,
        "{what}: expected {hresult:#010x} phase {phase}, observed {code:#010x} {diagnostic:?}"
    );
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn compute_case(api: &Api, gpu: &mut Gpu, programs: &Programs) -> Result<()> {
    let factory = api.factory(&gpu.device, None)?;
    let outcome = factory.compute(&programs.compute_root, &programs.compute);
    let pipeline = match outcome.pipeline {
        Some(pipeline) if outcome.code == S_OK => pipeline,
        _ => bail!(
            "compute create {:#010x} {:?}",
            outcome.code,
            outcome.diagnostic
        ),
    };
    ensure!(
        outcome.result.kind == 2 && outcome.result.cache == CACHE_DISABLED,
        "compute result {:?}",
        outcome.result
    );
    let view = gpu.upload(&[0u32; 64])?;
    let address = unsafe { view.GetGPUVirtualAddress() };
    let bindings = [
        Binding::new(0, BIND_CONSTANTS, 2, 0),
        Binding::new(1, BIND_TABLE, 3, 0),
        Binding::new(2, BIND_VIEW, 0, address),
    ];
    let (code, diagnostic) = pipeline.check(&bindings, HEAP, 0);
    ensure!(code == S_OK, "bindings {code:#010x} {diagnostic:?}");
    let input: Vec<u32> = (0..ELEMENTS)
        .map(|index| index.wrapping_mul(2_654_435_761))
        .collect();
    let output = gpu.dispatch(
        &pipeline.state()?,
        &pipeline.root()?,
        CONSTANTS,
        &input,
        3,
        address,
    )?;
    for (index, (value, source)) in output.iter().zip(&input).enumerate() {
        let expected = source.wrapping_mul(CONSTANTS[0]).wrapping_add(CONSTANTS[1]);
        ensure!(
            *value == expected,
            "element {index} {value:#x} expected {expected:#x}"
        );
    }
    let sum = output
        .iter()
        .fold(0u64, |sum, value| sum + u64::from(*value));
    println!("K01 compute=pass elements={ELEMENTS} bindings=pass checksum={sum}");
    Ok(())
}

fn draw_case(api: &Api, gpu: &mut Gpu, programs: &Programs) -> Result<()> {
    let factory = api.factory(&gpu.device, None)?;
    let elements = elements();
    let layout = gpu::input_layout(&elements);
    let texture = gpu.texture(4, 4, &texels())?;
    let quad: [[f32; 4]; 6] = [
        [-1.0, 1.0, 0.0, 0.0],
        [1.0, 1.0, 1.0, 0.0],
        [1.0, -1.0, 1.0, 1.0],
        [-1.0, 1.0, 0.0, 0.0],
        [1.0, -1.0, 1.0, 1.0],
        [-1.0, -1.0, 0.0, 1.0],
    ];
    let vertices = gpu.upload(&quad)?;
    let bindings = [
        Binding::new(0, BIND_CONSTANTS, 4, 0),
        Binding::new(1, BIND_TABLE, 7, 0),
    ];
    let cases = [
        (
            "explicit",
            stream::draw_state(&layout, stream::default_blend()),
            0u8,
        ),
        (
            "additive",
            stream::draw_state(&layout, stream::additive_blend()),
            64u8,
        ),
        ("implicit-defaults", stream::implicit_defaults(&layout), 0u8),
    ];
    for (name, state, blue) in cases {
        let request = GraphicsRequest::new(
            &programs.draw_root,
            &programs.vertex,
            &programs.pixel,
            &state.words,
        );
        let outcome = factory.graphics(&request);
        let pipeline = match outcome.pipeline {
            Some(pipeline) if outcome.code == S_OK => pipeline,
            _ => bail!(
                "{name} create {:#010x} {:?}",
                outcome.code,
                outcome.diagnostic
            ),
        };
        ensure!(outcome.result.kind == 1, "{name} kind {:?}", outcome.result);
        let (code, diagnostic) = pipeline.check(&bindings, HEAP, 0);
        ensure!(code == S_OK, "{name} bindings {code:#010x} {diagnostic:?}");
        let pixels = gpu.draw(
            &pipeline.state()?,
            &pipeline.root()?,
            &texture,
            &vertices,
            16,
            CLEAR,
            7,
            |list, table| unsafe {
                list.SetGraphicsRoot32BitConstants(0, 4, TINT.as_ptr().cast(), 0);
                list.SetGraphicsRootDescriptorTable(1, table);
            },
        )?;
        verify_draw(&pixels, blue).with_context(|| name.to_string())?;
    }
    println!("K02 draw=pass target={TARGET}x{TARGET} blend=default,additive defaults=implicit");
    Ok(())
}

fn identity_case(api: &Api, gpu: &Gpu, programs: &Programs) -> Result<()> {
    let first = api.factory(&gpu.device, None)?;
    let second = api.factory(&gpu.device, None)?;
    let module = first.adapter();
    let queried = gpu.adapter_identity()?;
    ensure!(
        (
            module.vendor,
            module.device,
            module.subsystem,
            module.revision,
            module.driver,
            module.luid
        ) == (
            queried.vendor,
            queried.device,
            queried.subsystem,
            queried.revision,
            queried.driver,
            queried.luid
        ),
        "adapter identity {module:?} {queried:?}"
    );
    let elements = elements();
    let layout = gpu::input_layout(&elements);
    let identify = |factory: &Factory, root: &[u8], vs: &[u8], ps: &[u8], state: &Stream| {
        let request = GraphicsRequest::new(root, vs, ps, &state.words);
        let (code, result, diagnostic) = factory.identify(&request);
        ensure!(code == S_OK, "identify {code:#010x} {diagnostic:?}");
        Ok::<_, anyhow::Error>(result)
    };
    let base_state = stream::draw_state(&layout, stream::default_blend());
    let base = identify(
        &first,
        &programs.draw_root,
        &programs.vertex,
        &programs.pixel,
        &base_state,
    )?;
    ensure!(
        identify(
            &second,
            &programs.draw_root,
            &programs.vertex,
            &programs.pixel,
            &base_state
        )? == base,
        "identity differs between factories"
    );
    let request = GraphicsRequest::new(
        &programs.draw_root,
        &programs.vertex,
        &programs.pixel,
        &base_state.words,
    );
    let created = first.graphics(&request);
    ensure!(
        created.code == S_OK && created.result.identity == base.identity,
        "create identity {:?}",
        created.result
    );

    let mut prefix = b"SXNGPSO\0".to_vec();
    for value in [
        1,
        queried.vendor,
        queried.device,
        queried.subsystem,
        queried.revision,
    ] {
        prefix.extend_from_slice(&u32::to_le_bytes(value));
    }
    prefix.extend_from_slice(&queried.driver.to_le_bytes());
    prefix.extend_from_slice(&base.content);
    ensure!(
        gpu::sha256(&prefix)? == base.identity,
        "identity is not SHA-256 of adapter, driver and content"
    );

    let explicit = identify(
        &first,
        &programs.draw_root,
        &programs.vertex,
        &programs.pixel,
        &stream::explicit_defaults(&layout),
    )?;
    let implicit = identify(
        &first,
        &programs.draw_root,
        &programs.vertex,
        &programs.pixel,
        &stream::implicit_defaults(&layout),
    )?;
    ensure!(
        explicit == implicit,
        "explicit defaults differ from omitted subobjects"
    );

    let mut vertex = programs.vertex.clone();
    let middle = vertex.len() / 2;
    vertex[middle] ^= 1;
    let mut pixel = programs.pixel.clone();
    let last = pixel.len() - 1;
    pixel[last] ^= 1;
    let mut cull = stream::default_rasterizer();
    cull.CullMode = D3D12_CULL_MODE_NONE;
    let mut depth = stream::no_depth();
    depth.DepthFunc = D3D12_COMPARISON_FUNC_GREATER;
    let renamed = {
        let mut list = elements;
        list[1].SemanticName = PCSTR(c"COLOR".as_ptr().cast());
        list
    };
    let renamed_layout = gpu::input_layout(&renamed);
    let variants: Vec<Variant> = vec![
        (
            "vertex",
            programs.draw_root.clone(),
            vertex,
            programs.pixel.clone(),
            stream::draw_state(&layout, stream::default_blend()),
        ),
        (
            "pixel",
            programs.draw_root.clone(),
            programs.vertex.clone(),
            pixel,
            stream::draw_state(&layout, stream::default_blend()),
        ),
        (
            "root",
            programs.compute_root.clone(),
            programs.vertex.clone(),
            programs.pixel.clone(),
            stream::draw_state(&layout, stream::default_blend()),
        ),
        (
            "blend",
            programs.draw_root.clone(),
            programs.vertex.clone(),
            programs.pixel.clone(),
            stream::draw_state(&layout, stream::additive_blend()),
        ),
        (
            "rasterizer",
            programs.draw_root.clone(),
            programs.vertex.clone(),
            programs.pixel.clone(),
            stream::draw_state(&layout, stream::default_blend()).with(stream::RASTERIZER, cull),
        ),
        (
            "depth",
            programs.draw_root.clone(),
            programs.vertex.clone(),
            programs.pixel.clone(),
            Stream::default()
                .with(stream::DEPTH_STENCIL1, depth)
                .with(stream::INPUT_LAYOUT, layout)
                .with(stream::TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
                .with(stream::TARGETS, stream::targets(DXGI_FORMAT_R8G8B8A8_UNORM)),
        ),
        (
            "sample-mask",
            programs.draw_root.clone(),
            programs.vertex.clone(),
            programs.pixel.clone(),
            stream::draw_state(&layout, stream::default_blend()).with(stream::SAMPLE_MASK, 0xffu32),
        ),
        (
            "target-format",
            programs.draw_root.clone(),
            programs.vertex.clone(),
            programs.pixel.clone(),
            Stream::default()
                .with(stream::BLEND, stream::default_blend())
                .with(stream::DEPTH_STENCIL1, stream::no_depth())
                .with(stream::INPUT_LAYOUT, layout)
                .with(stream::TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
                .with(
                    stream::TARGETS,
                    stream::targets(
                        windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                    ),
                ),
        ),
        (
            "input-layout",
            programs.draw_root.clone(),
            programs.vertex.clone(),
            programs.pixel.clone(),
            stream::draw_state(&renamed_layout, stream::default_blend()),
        ),
        (
            "topology",
            programs.draw_root.clone(),
            programs.vertex.clone(),
            programs.pixel.clone(),
            Stream::default()
                .with(stream::BLEND, stream::default_blend())
                .with(stream::DEPTH_STENCIL1, stream::no_depth())
                .with(stream::INPUT_LAYOUT, layout)
                .with(stream::TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_LINE)
                .with(stream::TARGETS, stream::targets(DXGI_FORMAT_R8G8B8A8_UNORM)),
        ),
    ];
    let mut seen = vec![base.identity];
    for (name, root, vs, ps, state) in &variants {
        let result = identify(&first, root, vs, ps, state).with_context(|| name.to_string())?;
        ensure!(
            !seen.contains(&result.identity),
            "{name} did not change the identity"
        );
        seen.push(result.identity);
    }
    let compute = first.compute(&programs.compute_root, &programs.compute);
    ensure!(
        compute.code == S_OK && !seen.contains(&compute.result.identity),
        "compute identity"
    );
    println!(
        "K03 identity=pass adapter={:04x}:{:04x} driver={:#018x} variants={} defaults=equal sample={}",
        queried.vendor,
        queried.device,
        queried.driver,
        variants.len() + 1,
        &hex(&base.identity)[..16]
    );
    Ok(())
}

fn rewrite_blob(path: &Path, blob: &[u8]) -> Result<()> {
    let mut bytes = fs::read(path)?;
    ensure!(bytes.len() > 88, "cache entry too short");
    bytes.truncate(88);
    bytes[48..56].copy_from_slice(&(blob.len() as u64).to_le_bytes());
    bytes[56..88].copy_from_slice(&gpu::sha256(blob)?);
    bytes.extend_from_slice(blob);
    fs::write(path, bytes)?;
    Ok(())
}

fn cache_case(api: &Api, gpu: &Gpu, programs: &Programs, directory: &Path) -> Result<()> {
    let create = |expected: u32, what: &str| -> Result<[u8; 32]> {
        let factory = api.factory(&gpu.device, Some(directory))?;
        let outcome = factory.compute(&programs.compute_root, &programs.compute);
        ensure!(
            outcome.code == S_OK && outcome.pipeline.is_some() && outcome.result.cache == expected,
            "{what}: {:#010x} cache {} expected {expected} {:?}",
            outcome.code,
            outcome.result.cache,
            outcome.diagnostic
        );
        Ok(outcome.result.identity)
    };
    let identity = create(CACHE_STORED, "first")?;
    let entry = directory.join(format!("{}.pso", hex(&identity)));
    let stored = fs::read(&entry).context("cache entry")?;
    ensure!(
        &stored[..8] == b"SXNGPSOC" && stored[16..48] == identity,
        "cache header"
    );
    create(CACHE_HIT, "second")?;

    let mut damaged = stored.clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 0xff;
    fs::write(&entry, &damaged)?;
    create(CACHE_DAMAGED, "flipped")?;
    create(CACHE_HIT, "after flip")?;

    fs::write(&entry, &stored[..stored.len() / 2])?;
    create(CACHE_DAMAGED, "truncated")?;
    create(CACHE_HIT, "after truncation")?;

    let garbage: Vec<u8> = (0..stored.len() - 88)
        .map(|index| (index * 31 + 7) as u8)
        .collect();
    rewrite_blob(&entry, &garbage)?;
    create(CACHE_REJECTED, "rejected")?;
    create(CACHE_HIT, "after rejection")?;
    let leftovers = fs::read_dir(directory)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "tmp")
        })
        .count();
    ensure!(leftovers == 0, "temporary cache files remain");
    println!(
        "K04 cache=pass stored hit damaged=flip,truncate rejected=rewritten entry={}B",
        stored.len()
    );
    Ok(())
}

fn errors_case(api: &Api, gpu: &Gpu, programs: &Programs) -> Result<()> {
    let factory = api.factory(&gpu.device, None)?;
    let elements = elements();
    let layout = gpu::input_layout(&elements);
    let draw = |stream: &Stream| {
        GraphicsRequest::new(
            &programs.draw_root,
            &programs.vertex,
            &programs.pixel,
            &stream.words,
        )
    };
    let fail = |request: &GraphicsRequest,
                hresult: i32,
                phase: u32,
                subobject: u32,
                what: &str|
     -> Result<Diagnostic> {
        let outcome = factory.graphics(request);
        ensure!(outcome.pipeline.is_none(), "{what}: pipeline created");
        expect(outcome.code, outcome.diagnostic, hresult, phase, what)?;
        ensure!(
            subobject == NONE || outcome.diagnostic.subobject == subobject,
            "{what}: subobject {} expected {subobject}",
            outcome.diagnostic.subobject
        );
        Ok(outcome.diagnostic)
    };

    let diagnostic = fail(
        &draw(&Stream::default().with(23, 0u32)),
        E_INVALIDARG,
        PHASE_STREAM,
        23,
        "unknown subobject",
    )?;
    ensure!(
        diagnostic.offset == 0,
        "unknown offset {}",
        diagnostic.offset
    );
    let duplicate = stream::draw_state(&layout, stream::default_blend())
        .with(stream::BLEND, stream::default_blend());
    fail(
        &draw(&duplicate),
        E_INVALIDARG,
        PHASE_STREAM,
        stream::BLEND,
        "duplicate blend",
    )?;
    let both = stream::draw_state(&layout, stream::default_blend())
        .with(stream::DEPTH_STENCIL, stream::default_depth());
    fail(
        &draw(&both),
        E_INVALIDARG,
        PHASE_STREAM,
        stream::DEPTH_STENCIL,
        "depth and depth1",
    )?;
    let whole = stream::draw_state(&layout, stream::default_blend());
    let mut truncated = draw(&whole);
    truncated.stream = Blob {
        data: whole.words.as_ptr().cast(),
        size: whole.words.len() * 8 - 12,
    };
    fail(
        &truncated,
        E_INVALIDARG,
        PHASE_STREAM,
        stream::TARGETS,
        "truncated",
    )?;
    let declaration = D3D12_SO_DECLARATION_ENTRY {
        SemanticName: PCSTR(c"POSITION".as_ptr().cast()),
        ComponentCount: 4,
        ..Default::default()
    };
    let output = D3D12_STREAM_OUTPUT_DESC {
        pSODeclaration: &declaration,
        NumEntries: 1,
        ..Default::default()
    };
    fail(
        &draw(
            &stream::draw_state(&layout, stream::default_blend())
                .with(stream::STREAM_OUTPUT, output),
        ),
        E_NOTIMPL,
        PHASE_STREAM,
        stream::STREAM_OUTPUT,
        "stream output",
    )?;

    let mut nine = stream::targets(DXGI_FORMAT_R8G8B8A8_UNORM);
    nine.NumRenderTargets = 9;
    let overflow = Stream::default()
        .with(stream::INPUT_LAYOUT, layout)
        .with(stream::TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
        .with(stream::TARGETS, nine);
    fail(
        &draw(&overflow),
        E_INVALIDARG,
        PHASE_STATE,
        stream::TARGETS,
        "nine targets",
    )?;
    let untyped = Stream::default()
        .with(stream::INPUT_LAYOUT, layout)
        .with(stream::TARGETS, stream::targets(DXGI_FORMAT_R8G8B8A8_UNORM));
    fail(
        &draw(&untyped),
        E_INVALIDARG,
        PHASE_STATE,
        stream::TOPOLOGY,
        "undefined topology",
    )?;

    let valid = stream::draw_state(&layout, stream::default_blend());
    let mut hull = draw(&valid);
    hull.hs = Blob::of(&programs.vertex);
    fail(&hull, E_INVALIDARG, PHASE_SHADER, 3, "hull without domain")?;
    let mut mixed = draw(&valid);
    mixed.mesh = Blob::of(&programs.pixel);
    fail(&mixed, E_INVALIDARG, PHASE_SHADER, 25, "vertex and mesh")?;
    let foreign = vec![0x5au8; 64];
    let mut container = draw(&valid);
    container.vs = Blob::of(&foreign);
    fail(
        &container,
        E_INVALIDARG,
        PHASE_SHADER,
        1,
        "foreign container",
    )?;

    let mut rootless = draw(&valid);
    rootless.root_signature = Blob::EMPTY;
    fail(
        &rootless,
        E_INVALIDARG,
        PHASE_ROOT,
        NONE,
        "missing root signature",
    )?;
    let mut corrupt = draw(&valid);
    corrupt.root_signature = Blob::of(&foreign);
    let outcome = factory.graphics(&corrupt);
    ensure!(
        outcome.pipeline.is_none() && outcome.code < 0 && outcome.diagnostic.phase == PHASE_ROOT,
        "corrupt root {:?}",
        outcome.diagnostic
    );

    let partial = [elements[0]];
    let mismatch = stream::draw_state(&gpu::input_layout(&partial), stream::default_blend());
    let outcome = factory.graphics(&draw(&mismatch));
    ensure!(
        outcome.pipeline.is_none() && outcome.code < 0 && outcome.diagnostic.phase == PHASE_CREATE,
        "input mismatch {:#010x} {:?}",
        outcome.code,
        outcome.diagnostic
    );
    let input_code = outcome.code;
    let outcome = factory.compute(&programs.narrow_root, &programs.compute);
    ensure!(
        outcome.pipeline.is_none() && outcome.code < 0 && outcome.diagnostic.phase == PHASE_CREATE,
        "root mismatch {:#010x} {:?}",
        outcome.code,
        outcome.diagnostic
    );

    let valid = factory.graphics(&draw(&stream::draw_state(&layout, stream::default_blend())));
    ensure!(
        valid.code == S_OK,
        "factory unusable after errors {:?}",
        valid.diagnostic
    );
    println!(
        "K05 errors=pass stream=5 state=2 shader=3 root=2 create={input_code:#010x},{:#010x}",
        outcome.code
    );
    Ok(())
}

fn bindings_case(api: &Api, gpu: &Gpu, programs: &Programs) -> Result<()> {
    let factory = api.factory(&gpu.device, None)?;
    let outcome = factory.compute(&programs.compute_root, &programs.compute);
    let pipeline = outcome.pipeline.context("compute pipeline")?;
    let address = 0x1_0000u64;
    let set = |table: u32, constants: u32, view: u64| {
        [
            Binding::new(0, BIND_CONSTANTS, constants, 0),
            Binding::new(1, BIND_TABLE, table, 0),
            Binding::new(2, BIND_VIEW, 0, view),
        ]
    };
    let (code, diagnostic) = pipeline.check(&set(HEAP - 3, 2, address), HEAP, 0);
    ensure!(code == S_OK, "unbounded tail {code:#010x} {diagnostic:?}");
    let cases: Vec<(&str, Vec<Binding>, i32, u32, u32)> = vec![
        (
            "unbounded at end",
            set(HEAP - 2, 2, address).to_vec(),
            E_BOUNDS,
            1,
            2,
        ),
        (
            "view past end",
            set(HEAP - 1, 2, address).to_vec(),
            E_BOUNDS,
            1,
            1,
        ),
        (
            "constant count",
            set(0, 3, address).to_vec(),
            E_INVALIDARG,
            0,
            NONE,
        ),
        (
            "misaligned view",
            set(0, 2, address + 4).to_vec(),
            E_INVALIDARG,
            2,
            NONE,
        ),
        (
            "missing view",
            set(0, 2, address)[..2].to_vec(),
            E_INVALIDARG,
            2,
            NONE,
        ),
        (
            "duplicate",
            [
                set(0, 2, address).to_vec(),
                vec![Binding::new(0, BIND_CONSTANTS, 2, 0)],
            ]
            .concat(),
            E_INVALIDARG,
            0,
            NONE,
        ),
        (
            "kind",
            vec![
                Binding::new(0, BIND_CONSTANTS, 2, 0),
                Binding::new(1, BIND_CONSTANTS, 2, 0),
                Binding::new(2, BIND_VIEW, 0, address),
            ],
            E_INVALIDARG,
            1,
            NONE,
        ),
        (
            "parameter",
            [
                set(0, 2, address).to_vec(),
                vec![Binding::new(9, BIND_TABLE, 0, 0)],
            ]
            .concat(),
            E_INVALIDARG,
            9,
            NONE,
        ),
    ];
    for (name, bindings, hresult, parameter, range) in &cases {
        let (code, diagnostic) = pipeline.check(bindings, HEAP, 0);
        expect(code, diagnostic, *hresult, PHASE_BINDING, name)?;
        ensure!(
            diagnostic.parameter == *parameter && diagnostic.range == *range,
            "{name}: parameter {} range {} expected {parameter} {range}",
            diagnostic.parameter,
            diagnostic.range
        );
    }
    println!(
        "K06 bindings=pass cases={} bounds=0x8000000b",
        cases.len() + 1
    );
    Ok(())
}

fn cost_case(api: &Api, gpu: &Gpu, programs: &Programs, directory: &Path) -> Result<()> {
    let elements = elements();
    let layout = gpu::input_layout(&elements);
    let state = stream::draw_state(&layout, stream::default_blend());
    let request = GraphicsRequest::new(
        &programs.draw_root,
        &programs.vertex,
        &programs.pixel,
        &state.words,
    );
    let measure = |cache: Option<&Path>, expected: u32| -> Result<Vec<Duration>> {
        let factory = api.factory(&gpu.device, cache)?;
        let mut samples = Vec::with_capacity(20);
        for _ in 0..20 {
            let started = Instant::now();
            let outcome = factory.graphics(&request);
            samples.push(started.elapsed());
            ensure!(
                outcome.code == S_OK && outcome.result.cache == expected,
                "timed create {:?}",
                outcome.result
            );
        }
        samples.sort();
        Ok(samples)
    };
    let uncached = measure(None, CACHE_DISABLED)?;
    let warm = api
        .factory(&gpu.device, Some(directory))?
        .graphics(&request);
    ensure!(warm.code == S_OK, "warm create");
    let cached = measure(Some(directory), CACHE_HIT)?;
    let median = |samples: &[Duration]| samples[samples.len().div_ceil(2) - 1].as_micros();
    println!(
        "COST create-graphics samples=20 uncached-p50={}us cache-hit-p50={}us",
        median(&uncached),
        median(&cached)
    );
    Ok(())
}

fn interface_desc(stages: &[StageInterface], views: &[RootView], flags: u32) -> InterfaceDesc {
    InterfaceDesc {
        version: 1,
        flags,
        stage_count: stages.len() as u32,
        view_count: views.len() as u32,
        stages: stages.as_ptr(),
        views: if views.is_empty() {
            std::ptr::null()
        } else {
            views.as_ptr()
        },
    }
}

fn interface_case(api: &Api, gpu: &mut Gpu) -> Result<()> {
    let sampler = D3D12_STATIC_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_MIP_POINT,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxLOD: D3D12_FLOAT32_MAX,
        ShaderRegister: 9,
        RegisterSpace: 9,
        ..Default::default()
    };
    let stage =
        |stage: u32, user_data: u32, samplers: &[D3D12_STATIC_SAMPLER_DESC]| StageInterface {
            stage,
            user_data,
            sampler_count: samplers.len() as u32,
            reserved: 0,
            samplers: if samplers.is_empty() {
                std::ptr::null()
            } else {
                samplers.as_ptr()
            },
        };
    let samplers = [sampler];
    let stages = [stage(1, 4, &[]), stage(2, 4, &samplers)];
    let views = [
        RootView {
            kind: VIEW_SRV_TABLE,
            register: 0,
        },
        RootView {
            kind: VIEW_CBV,
            register: 0,
        },
        RootView {
            kind: VIEW_SRV_TABLE,
            register: 0,
        },
    ];
    let desc = interface_desc(&stages, &views, INPUT_LAYOUT);
    let (code, _, size, diagnostic) = api.build_root(&desc, 4);
    ensure!(
        code == INSUFFICIENT_BUFFER && size > 4 && diagnostic.phase == 0,
        "short buffer {code:#010x} {size}"
    );
    let (code, root, built, diagnostic) = api.build_root(&desc, size);
    ensure!(
        code == S_OK && built == size && root.len() == size,
        "build {code:#010x} {diagnostic:?}"
    );
    let layout = gpu::describe_root(&root)?;
    let constants = D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS.0;
    let expected = vec![
        (constants, 0, 1000, 4, D3D12_SHADER_VISIBILITY_VERTEX.0),
        (constants, 0, 1000, 4, D3D12_SHADER_VISIBILITY_PIXEL.0),
        (
            D3D12_ROOT_PARAMETER_TYPE_CBV.0,
            0,
            1001,
            1,
            D3D12_SHADER_VISIBILITY_ALL.0,
        ),
        (
            D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE.0,
            0,
            1001,
            1,
            D3D12_SHADER_VISIBILITY_ALL.0,
        ),
    ];
    ensure!(
        layout.parameters == expected,
        "parameters {:?}",
        layout.parameters
    );
    ensure!(
        layout.samplers == vec![(0, 1002, D3D12_SHADER_VISIBILITY_PIXEL.0)],
        "samplers {:?}",
        layout.samplers
    );
    ensure!(
        layout.flags == D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT.0 as u32,
        "flags {:#x}",
        layout.flags
    );

    let vertex = gpu::compile(include_str!("interface_vs.hlsl"), "main", "vs_5_1")?;
    let pixel = gpu::compile(include_str!("interface_ps.hlsl"), "main", "ps_5_1")?;
    let factory = api.factory(&gpu.device, None)?;
    let elements = elements();
    let state = stream::draw_state(&gpu::input_layout(&elements), stream::default_blend());
    let outcome = factory.graphics(&GraphicsRequest::new(&root, &vertex, &pixel, &state.words));
    let pipeline = match outcome.pipeline {
        Some(pipeline) if outcome.code == S_OK => pipeline,
        _ => bail!(
            "interface pipeline {:#010x} {:?}",
            outcome.code,
            outcome.diagnostic
        ),
    };
    let bias = gpu.upload(&CLEAR)?;
    let address = unsafe { bias.GetGPUVirtualAddress() };
    let bindings = [
        Binding::new(0, BIND_CONSTANTS, 4, 0),
        Binding::new(1, BIND_CONSTANTS, 4, 0),
        Binding::new(2, BIND_VIEW, 0, address),
        Binding::new(3, BIND_TABLE, 7, 0),
    ];
    let (code, diagnostic) = pipeline.check(&bindings, HEAP, 0);
    ensure!(
        code == S_OK,
        "interface bindings {code:#010x} {diagnostic:?}"
    );
    let texture = gpu.texture(4, 4, &texels())?;
    let quad: [[f32; 4]; 6] = [
        [-1.0, 1.0, 0.0, 0.0],
        [1.0, 1.0, 1.0, 0.0],
        [1.0, -1.0, 1.0, 1.0],
        [-1.0, 1.0, 0.0, 0.0],
        [1.0, -1.0, 1.0, 1.0],
        [-1.0, -1.0, 0.0, 1.0],
    ];
    let vertices = gpu.upload(&quad)?;
    let transform = [1.0f32, 1.0, 0.0, 0.0];
    let pixels = gpu.draw(
        &pipeline.state()?,
        &pipeline.root()?,
        &texture,
        &vertices,
        16,
        [0.0; 4],
        7,
        |list, table| unsafe {
            list.SetGraphicsRoot32BitConstants(0, 4, transform.as_ptr().cast(), 0);
            list.SetGraphicsRoot32BitConstants(1, 4, TINT.as_ptr().cast(), 0);
            list.SetGraphicsRootConstantBufferView(2, address);
            list.SetGraphicsRootDescriptorTable(3, table);
        },
    )?;
    verify_draw(&pixels, 64).context("interface draw")?;

    let compute_stage = [stage(6, 2, &[])];
    let heaps = interface_desc(&compute_stage, &[], RESOURCE_HEAP | SAMPLER_HEAP);
    let (code, compute_root, _, diagnostic) = api.build_root(&heaps, 4096);
    ensure!(
        code == S_OK,
        "heap-indexed root {code:#010x} {diagnostic:?}"
    );
    let compute_layout = gpu::describe_root(&compute_root)?;
    ensure!(
        compute_layout.flags
            == (D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED.0
                | D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED.0) as u32
            && compute_layout.parameters
                == vec![(constants, 0, 1000, 2, D3D12_SHADER_VISIBILITY_ALL.0)],
        "heap-indexed layout {:#x} {:?}",
        compute_layout.flags,
        compute_layout.parameters
    );

    let duplicate = [stage(1, 4, &[]), stage(1, 4, &[])];
    let mixed = [stage(1, 4, &[]), stage(6, 4, &[])];
    let unknown = [stage(7, 4, &[])];
    let oversized = [stage(1, 65, &[])];
    let single = [stage(1, 4, &[])];
    let bad_view = [RootView {
        kind: 9,
        register: 0,
    }];
    let budget = [stage(1, 64, &[]), stage(2, 1, &[])];
    let failures: Vec<(&str, InterfaceDesc, i32, u32, u32)> = vec![
        (
            "duplicate stage",
            interface_desc(&duplicate, &[], 0),
            E_INVALIDARG,
            PHASE_CONFIG,
            1,
        ),
        (
            "mixed compute",
            interface_desc(&mixed, &[], 0),
            E_INVALIDARG,
            PHASE_CONFIG,
            1,
        ),
        (
            "unknown stage",
            interface_desc(&unknown, &[], 0),
            E_INVALIDARG,
            PHASE_CONFIG,
            0,
        ),
        (
            "user data",
            interface_desc(&oversized, &[], 0),
            E_INVALIDARG,
            PHASE_CONFIG,
            0,
        ),
        (
            "view kind",
            interface_desc(&single, &bad_view, 0),
            E_INVALIDARG,
            PHASE_CONFIG,
            1,
        ),
        (
            "budget",
            interface_desc(&budget, &[], 0),
            E_INVALIDARG,
            PHASE_ROOT,
            1,
        ),
    ];
    for (name, desc, hresult, phase, parameter) in &failures {
        let (code, _, _, diagnostic) = api.build_root(desc, 4096);
        expect(code, diagnostic, *hresult, *phase, name)?;
        ensure!(
            diagnostic.parameter == *parameter,
            "{name}: parameter {}",
            diagnostic.parameter
        );
    }
    println!(
        "K07 interface=pass layout=vs4,ps4,cbv,srv-table samplers=ps:s0 heaps=indexed draw=pass errors={} size={size}B",
        failures.len() + 1
    );
    Ok(())
}

fn locate_dxc() -> Option<PathBuf> {
    if let Some(path) = env::var_os("SXNG_DXC").map(PathBuf::from) {
        return path.is_file().then_some(path);
    }
    let root = PathBuf::from(env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(root)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path().join("x64/dxc.exe")))
        .filter(|path| path.is_file())
        .collect();
    versions.sort();
    versions.pop()
}

fn dxc(compiler: &Path, source: &Path, entry: &str, profile: &str) -> Result<Vec<u8>> {
    let output = env::current_dir()?.join(format!("{entry}.dxil"));
    let status = std::process::Command::new(compiler)
        .args(["-nologo", "-T", profile, "-E", entry, "-Fo"])
        .arg(&output)
        .arg(source)
        .output()
        .with_context(|| format!("run {}", compiler.display()))?;
    ensure!(
        status.status.success(),
        "dxc {entry}: {}",
        String::from_utf8_lossy(&status.stderr)
    );
    let code = fs::read(&output)?;
    fs::remove_file(&output)?;
    ensure!(
        code.starts_with(b"DXBC"),
        "dxc {entry}: unexpected container"
    );
    Ok(code)
}

fn verify_fill(pixels: &[u8], expected: [u8; 4]) -> Result<()> {
    for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        ensure!(
            *pixel == expected,
            "pixel {index} {pixel:?} expected {expected:?}"
        );
    }
    Ok(())
}

fn mesh_case(api: &Api, gpu: &mut Gpu) -> Result<()> {
    let Some(compiler) = locate_dxc() else {
        println!("K08 mesh=skip reason=dxc-unavailable");
        return Ok(());
    };
    let tier = gpu.mesh_tier();
    if tier == 0 {
        println!("K08 mesh=skip reason=mesh-shaders-unsupported");
        return Ok(());
    }
    let source = env::current_dir()?.join("mesh.hlsl");
    fs::write(&source, include_str!("mesh.hlsl"))?;
    let amplification = dxc(&compiler, &source, "amplify", "as_6_5")?;
    let direct = dxc(&compiler, &source, "direct", "ms_6_5")?;
    let amplified = dxc(&compiler, &source, "amplified", "ms_6_5")?;
    let pixel = dxc(&compiler, &source, "shade", "ps_6_5")?;
    fs::remove_file(&source)?;

    let stage = |stage: u32, user_data: u32| StageInterface {
        stage,
        user_data,
        sampler_count: 0,
        reserved: 0,
        samplers: std::ptr::null(),
    };
    let direct_stages = [stage(25, 4), stage(2, 0)];
    let amplified_stages = [stage(24, 0), stage(25, 4), stage(2, 0)];
    let (code, direct_root, _, diagnostic) =
        api.build_root(&interface_desc(&direct_stages, &[], 0), 4096);
    ensure!(code == S_OK, "mesh root {code:#010x} {diagnostic:?}");
    let (code, amplified_root, _, diagnostic) =
        api.build_root(&interface_desc(&amplified_stages, &[], 0), 4096);
    ensure!(
        code == S_OK,
        "amplification root {code:#010x} {diagnostic:?}"
    );
    let layout = gpu::describe_root(&amplified_root)?;
    let visibilities: Vec<i32> = layout
        .parameters
        .iter()
        .map(|parameter| parameter.4)
        .collect();
    ensure!(
        visibilities
            == [
                D3D12_SHADER_VISIBILITY_AMPLIFICATION.0,
                D3D12_SHADER_VISIBILITY_MESH.0,
                D3D12_SHADER_VISIBILITY_PIXEL.0
            ],
        "mesh visibilities {visibilities:?}"
    );

    let factory = api.factory(&gpu.device, None)?;
    let base = Stream::default()
        .with(stream::BLEND, stream::default_blend())
        .with(stream::DEPTH_STENCIL1, stream::no_depth())
        .with(stream::TARGETS, stream::targets(DXGI_FORMAT_R8G8B8A8_UNORM));
    let typed = Stream::default()
        .with(stream::BLEND, stream::default_blend())
        .with(stream::DEPTH_STENCIL1, stream::no_depth())
        .with(stream::TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
        .with(stream::TARGETS, stream::targets(DXGI_FORMAT_R8G8B8A8_UNORM));
    let request = |root: &[u8], amplify: &[u8], mesh: &[u8], state: &Stream| {
        let mut request = GraphicsRequest::new(root, &[], &pixel, &state.words);
        request.amplification = Blob::of(amplify);
        request.mesh = Blob::of(mesh);
        request
    };
    let untyped = factory.graphics(&request(&direct_root, &[], &direct, &base));
    let untyped_code = untyped.code;
    drop(untyped);
    let tint = [1.0f32, 0.2, 0.0, 1.0];
    let mut identities = Vec::new();
    for (name, root, amplify, mesh, mesh_parameter, count, expected) in [
        (
            "direct",
            &direct_root,
            &[][..],
            &direct,
            0u32,
            2u32,
            [255u8, 51, 0, 255],
        ),
        (
            "amplified",
            &amplified_root,
            &amplification[..],
            &amplified,
            1,
            3,
            [255, 153, 0, 255],
        ),
    ] {
        let outcome = factory.graphics(&request(root, amplify, mesh, &typed));
        let pipeline = match outcome.pipeline {
            Some(pipeline) if outcome.code == S_OK => pipeline,
            _ => bail!(
                "{name} mesh pipeline {:#010x} {:?}",
                outcome.code,
                outcome.diagnostic
            ),
        };
        identities.push(outcome.result.identity);
        let bindings: Vec<Binding> = (0..count)
            .map(|parameter| {
                let values = if parameter == mesh_parameter { 4 } else { 1 };
                Binding::new(parameter, BIND_CONSTANTS, values, 0)
            })
            .collect();
        let (code, diagnostic) = pipeline.check(&bindings, HEAP, 0);
        ensure!(code == S_OK, "{name} bindings {code:#010x} {diagnostic:?}");
        let pixels = gpu.render_mesh(&pipeline.state()?, &pipeline.root()?, |list| unsafe {
            list.SetGraphicsRoot32BitConstants(mesh_parameter, 4, tint.as_ptr().cast(), 0);
        })?;
        verify_fill(&pixels, expected).with_context(|| name.to_string())?;
    }
    ensure!(identities[0] != identities[1], "mesh identities collide");
    let console_stream = Stream::default()
        .with(24, bytecode(&direct))
        .with(stream::BLEND, stream::default_blend())
        .with(stream::DEPTH_STENCIL1, stream::no_depth())
        .with(stream::TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
        .with(stream::TARGETS, stream::targets(DXGI_FORMAT_R8G8B8A8_UNORM));
    let mut console = request(&direct_root, &[], &direct, &console_stream);
    console.flags = CONSOLE_NUMBERING;
    let outcome = factory.graphics(&console);
    let pipeline = match outcome.pipeline {
        Some(pipeline) if outcome.code == S_OK => pipeline,
        _ => bail!(
            "console mesh pipeline {:#010x} {:?}",
            outcome.code,
            outcome.diagnostic
        ),
    };
    ensure!(
        outcome.result.identity == identities[0],
        "console numbering changed the identity"
    );
    let pixels = gpu.render_mesh(&pipeline.state()?, &pipeline.root()?, |list| unsafe {
        list.SetGraphicsRoot32BitConstants(0, 4, tint.as_ptr().cast(), 0);
    })?;
    verify_fill(&pixels, [255, 51, 0, 255]).context("console stream")?;

    let elements = elements();
    let with_layout = Stream::default()
        .with(stream::INPUT_LAYOUT, gpu::input_layout(&elements))
        .with(stream::TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
        .with(stream::TARGETS, stream::targets(DXGI_FORMAT_R8G8B8A8_UNORM));
    let outcome = factory.graphics(&request(&direct_root, &[], &direct, &with_layout));
    ensure!(outcome.pipeline.is_none(), "mesh with input layout created");
    expect(
        outcome.code,
        outcome.diagnostic,
        E_INVALIDARG,
        PHASE_STATE,
        "mesh input layout",
    )?;
    ensure!(
        outcome.diagnostic.subobject == stream::INPUT_LAYOUT,
        "mesh input layout subobject"
    );
    let mut orphan = request(&amplified_root, &amplification, &[], &typed);
    orphan.vs = Blob::of(&pixel);
    let outcome = factory.graphics(&orphan);
    ensure!(
        outcome.pipeline.is_none(),
        "amplification without mesh created"
    );
    expect(
        outcome.code,
        outcome.diagnostic,
        E_INVALIDARG,
        PHASE_SHADER,
        "amplification without mesh",
    )?;
    ensure!(
        outcome.diagnostic.subobject == 24,
        "amplification subobject {}",
        outcome.diagnostic.subobject
    );
    println!(
        "K08 mesh=pass tier={tier:#x} direct=pass amplified=pass console-stream=pass undefined-topology={untyped_code:#010x} errors=2"
    );
    Ok(())
}

fn bytecode(code: &[u8]) -> D3D12_SHADER_BYTECODE {
    D3D12_SHADER_BYTECODE {
        pShaderBytecode: code.as_ptr().cast(),
        BytecodeLength: code.len(),
    }
}

fn console_case(api: &Api, gpu: &Gpu) -> Result<()> {
    let factory = api.factory(&gpu.device, None)?;
    let mut mesh = b"DXBC".to_vec();
    mesh.resize(64, 0);
    let mut pixel = b"DXBC".to_vec();
    pixel.resize(64, 1);
    let root = [0u8; 4];
    let state = |kind: u32| {
        Stream::default()
            .with(kind, bytecode(&mesh))
            .with(stream::BLEND, stream::default_blend())
            .with(stream::DEPTH_STENCIL1, stream::no_depth())
            .with(stream::TARGETS, stream::targets(DXGI_FORMAT_R8G8B8A8_UNORM))
    };
    let identify = |stream: &Stream, flags: u32| {
        let mut request = GraphicsRequest::new(&root, &[], &pixel, &stream.words);
        request.mesh = Blob::of(&mesh);
        request.flags = flags;
        factory.identify(&request)
    };
    let desktop = state(25);
    let console = state(24);
    let (code, desktop_result, diagnostic) = identify(&desktop, 0);
    ensure!(
        code == S_OK,
        "desktop numbering {code:#010x} {diagnostic:?}"
    );
    let (code, console_result, diagnostic) = identify(&console, CONSOLE_NUMBERING);
    ensure!(
        code == S_OK,
        "console numbering {code:#010x} {diagnostic:?}"
    );
    ensure!(
        console_result.identity == desktop_result.identity,
        "numbering changed the identity"
    );

    let amplification = state(23);
    let (code, _, diagnostic) = identify(&amplification, 0);
    expect(
        code,
        diagnostic,
        E_INVALIDARG,
        PHASE_STREAM,
        "type 23 on desktop numbering",
    )?;
    ensure!(
        diagnostic.subobject == 23,
        "desktop type 23 subobject {}",
        diagnostic.subobject
    );
    let extension = state(24).with(25, 0u32);
    let (code, _, diagnostic) = identify(&extension, CONSOLE_NUMBERING);
    expect(
        code,
        diagnostic,
        E_NOTIMPL,
        PHASE_STREAM,
        "console extension type",
    )?;
    ensure!(
        diagnostic.subobject == 25,
        "console extension subobject {}",
        diagnostic.subobject
    );
    let repeated = state(24).with(24, bytecode(&mesh));
    let (code, _, diagnostic) = identify(&repeated, CONSOLE_NUMBERING);
    expect(
        code,
        diagnostic,
        E_INVALIDARG,
        PHASE_STREAM,
        "repeated console mesh",
    )?;
    ensure!(
        diagnostic.subobject == 24,
        "repeated subobject {}",
        diagnostic.subobject
    );
    let (code, _, diagnostic) = identify(&console, 2);
    expect(
        code,
        diagnostic,
        E_INVALIDARG,
        PHASE_CONFIG,
        "unknown request flag",
    )?;
    println!(
        "K09 console-numbering=pass identity=equal desktop23=invalid extension25=notimpl repeated=invalid flags=checked"
    );
    Ok(())
}

fn run(directory: PathBuf, warp: bool) -> Result<()> {
    let api = Api::load(&directory)?;
    let mut gpu = Gpu::open(warp)?;
    println!("adapter={} warp={warp}", gpu.name);
    let programs = Programs::build()?;
    let cache = env::current_dir()?.join("pipeline-cache");
    let timing = env::current_dir()?.join("pipeline-timing");
    compute_case(&api, &mut gpu, &programs)?;
    draw_case(&api, &mut gpu, &programs)?;
    identity_case(&api, &gpu, &programs)?;
    cache_case(&api, &gpu, &programs, &cache)?;
    errors_case(&api, &gpu, &programs)?;
    bindings_case(&api, &gpu, &programs)?;
    interface_case(&api, &mut gpu)?;
    mesh_case(&api, &mut gpu)?;
    console_case(&api, &gpu)?;
    cost_case(&api, &gpu, &programs, &timing)
}

fn main() -> ExitCode {
    let mut arguments = env::args().skip(1);
    let mut directory = None;
    let mut warp = false;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--bin" => directory = arguments.next().map(PathBuf::from),
            "--warp" => warp = true,
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::from(2);
            }
        }
    }
    let result = directory
        .context("--bin <directory containing sxng_pipeline.dll> is required")
        .and_then(|directory| run(directory, warp));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FAIL {error:#}");
            ExitCode::FAILURE
        }
    }
}
