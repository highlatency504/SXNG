use anyhow::{Context, Result, ensure};
use shader_ir::{FourCc, WaveSize};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

use crate::Lab;
use crate::api::{GraphicsRequest, S_OK};
use crate::fixture::{self, Element, Interface, Pipeline};
use crate::gpu;
use crate::host::{self, Argument, Bindings, FLOAT, UINT};
use crate::native::{self, Native, Parameter, Patch, Resource, State};
use crate::stream::{self, DEPTH_STENCIL1, INPUT_LAYOUT, RASTERIZER, Stream, TARGETS, TOPOLOGY};

const SIZE: u32 = 8;
const PITCH: usize = 256;
const SIDE: u32 = 4;
const PATCH_MARK: u32 = 0xbf80_1234;
const CONSTANTS: [u32; 2] = [0x3e80_0000, 0x40];
const TINT: [f32; 2] = [0.5, 2.0];
const RESOURCE_TABLE: u32 = 5;
const SAMPLER_TABLE: u32 = 3;

const VERTEX: &str = "
s_mov_b32 s20, s2
s_and_b32 s21, s3, 0xffff
s_mov_b32 s22, 0x1000
s_mov_b32 s23, 0x4dfac
s_buffer_load_dwordx2 s[24:25], s[20:23], 0x20
v_cvt_f32_u32 v12, v3
v_fma_f32 v13, v12, s24, v4
v_mov_b32 v14, 0.5
v_mov_b32 v15, 1.0
exp pos0 v13, v5, v14, v15 done
v_add_f32 v16, 1.0, v4
v_mul_f32 v17, -0.5, v5
v_add_f32 v17, 0.5, v17
v_mov_b32 v18, s0
v_lshlrev_b32 v20, 4, v3
v_add_nc_u32 v20, v20, v0
v_add_nc_u32 v20, s1, v20
exp param0 v8, v9, v10, v11
exp param1 v16, v17, v18, v12
exp param2 v20, off, off, off
";

const PIXEL: &str = "
s_mov_b32 m0, s4
s_mov_$b $m30, $exec
s_wqm_$b $exec, $exec
v_interp_p1_f32 v5, v0, attr0.x
v_interp_p2_f32 v5, v1, attr0.x
v_interp_p1_f32 v6, v0, attr0.y
v_interp_p2_f32 v6, v1, attr0.y
v_interp_p1_f32 v7, v0, attr1.x
v_interp_p2_f32 v7, v1, attr1.x
v_interp_p1_f32 v8, v0, attr1.y
v_interp_p2_f32 v8, v1, attr1.y
v_interp_p1_f32 v9, v0, attr1.z
v_interp_p2_f32 v9, v1, attr1.z
v_interp_p1_f32 v10, v0, attr1.w
v_interp_p2_f32 v10, v1, attr1.w
v_interp_mov_f32 v11, p0, attr2.x
s_mov_b32 s6, s0
s_mov_b32 s7, 0
s_load_dwordx8 s[8:15], s[6:7], 0x20
s_mov_b32 s16, s1
s_mov_b32 s17, 0
s_load_dwordx4 s[20:23], s[16:17], 0x0
image_sample v[12:15], v[7:8], s[8:15], s[20:23] dmask:0xf dim:SQ_RSRC_IMG_2D
v_fma_f32 v12, v5, s2, v12
v_fma_f32 v13, v6, s3, v13
v_add_f32 v14, v14, v9
v_add_f32 v15, v15, v10
v_cmp_ne_u32_e32 $vcc, 0, v4
v_cndmask_b32_e64 v16, 0, 1, $vcc
v_cvt_u32_f32 v2, v2
v_cvt_u32_f32 v3, v3
v_lshlrev_b32 v16, 8, v16
v_lshl_or_b32 v16, v2, 16, v16
v_lshl_or_b32 v16, v3, 24, v16
v_or_b32 v16, v11, v16
s_and_$b $exec, $exec, $m30
s_nop 0x1234
s_nop 0x1234
s_nop 0x1234
s_nop 0x1234
";

const COLOR_EXPORT: &str = "exp mrt0 v12, v13, v14, v15 vm";
const COUNTER_EXPORT: &str = "exp mrt1 v16, off, off, off done vm";

struct Row {
    name: &'static str,
    system: (u32, u8),
    component: u32,
    row: u8,
    mask: u8,
    mode: u8,
}

const fn row(name: &'static str, system: (u32, u8), component: u32, at: (u8, u8), mode: u8) -> Row {
    Row {
        name,
        system,
        component,
        row: at.0,
        mask: at.1,
        mode,
    }
}

const GENERIC: (u32, u8) = (0, 0);
const POSITION: Row = row("SV_Position", (1, 3), FLOAT, (0, 0xf), 4);
const VARYINGS: [Row; 4] = [
    row("COLOR", GENERIC, FLOAT, (1, 0xf), 2),
    row("UV", GENERIC, FLOAT, (2, 0x3), 2),
    row("FOG", GENERIC, FLOAT, (2, 0xc), 2),
    row("ID", GENERIC, UINT, (3, 0x1), 1),
];

fn signature<'a>(rows: impl IntoIterator<Item = &'a Row>) -> (Vec<u8>, Vec<Interface>) {
    let mut elements = Vec::new();
    let mut interfaces = Vec::new();
    for row in rows {
        let index = row
            .name
            .strip_prefix("SV_Target")
            .and_then(|index| index.parse().ok());
        let name = if index.is_some() {
            "SV_Target"
        } else {
            row.name
        };
        let position = index.unwrap_or_else(|| u32::from(row.row));
        elements.push(Element {
            name,
            index: index.unwrap_or(0),
            stream: 0,
            system: row.system.0,
            component: row.component,
            register: position,
            mask: row.mask,
            usage: row.mask,
        });
        interfaces.push(Interface {
            name: if row.system == GENERIC { row.name } else { "" },
            indices: if index == Some(2) { &[2] } else { &[0] },
            row: position as u8,
            columns: (row.mask.count_ones() | row.mask.trailing_zeros() << 4 | 1 << 6) as u8,
            semantic: row.system.1,
            component: if row.component == FLOAT { 3 } else { 1 },
            interpolation: row.mode,
            dynamic: 0,
        });
    }
    (fixture::signature(&elements), interfaces)
}

fn container<'a>(
    stage: u8,
    inputs: impl IntoIterator<Item = &'a Row>,
    outputs: impl IntoIterator<Item = &'a Row>,
    bindings: Vec<[u32; 6]>,
    native: Native,
) -> Vec<u8> {
    let (inputs, input_rows) = signature(inputs);
    let (outputs, output_rows) = signature(outputs);
    let mut pipeline = Pipeline::new(3, stage);
    pipeline.bindings = bindings;
    pipeline.interfaces = [input_rows, output_rows, Vec::new()];
    fixture::container(&[
        (FourCc::INPUT_SIGNATURE, inputs),
        (FourCc::OUTPUT_SIGNATURE, outputs),
        (FourCc::PIPELINE_STATE, pipeline.encode()),
        (
            FourCc::BYTECODE,
            native::part(&[(0x0d, native::block(&native::payload(&[native])))]),
        ),
    ])
}

const fn parameter(kind: u8, index: u8, first: u8, words: u32) -> Parameter {
    Parameter {
        kind,
        index,
        first,
        words,
        offset: 0,
    }
}

pub fn vertex(code: Vec<u8>, wave32: bool) -> Vec<u8> {
    let inputs = [
        row("POSITION", GENERIC, FLOAT, (0, 0x3), 0),
        row("COLOR", GENERIC, FLOAT, (1, 0xf), 0),
        row("SV_VertexID", (6, 1), UINT, (2, 0x1), 0),
        row("SV_InstanceID", (8, 2), UINT, (3, 0x1), 0),
    ];
    let native = Native {
        slot: native::VERTEX,
        wave32,
        parameters: vec![
            parameter(native::CONSTANTS, 0, 0, 2),
            parameter(native::VIEW, 1, 2, 2),
        ],
        resources: vec![Resource {
            class: native::CONSTANT,
            kind: native::VIEW,
            index: 1,
            first: 2,
            offset: 0,
            register: 1,
            stride: 0,
        }],
        state: State::Vertex {
            inputs: vec![[6, 0, 0x3, 4, 1], [6, 1, 0xf, 8, 3]],
            outputs: vec![[6, 1, 0, 1, 0, 0], [6, 2, 1, 2, 1, 0], [6, 3, 2, 3, 2, 0]],
        },
        code,
    };
    let outputs = std::iter::once(&POSITION).chain(&VARYINGS);
    container(1, &inputs, outputs, vec![[2, 0, 1, 1, 13, 0]], native)
}

pub fn pixel(code: Vec<u8>, patches: Vec<Patch>, wave32: bool) -> Vec<u8> {
    let front = row("SV_IsFrontFace", (9, 13), UINT, (4, 0x1), 1);
    let outputs = [
        row("SV_Target0", (64, 16), FLOAT, (0, 0xf), 0),
        row("SV_Target2", (64, 16), UINT, (2, 0x1), 0),
    ];
    let entry = |class, index, first, offset, register| Resource {
        class,
        kind: native::TABLE,
        index,
        first,
        offset,
        register,
        stride: 0,
    };
    let native = Native {
        slot: native::PIXEL,
        wave32,
        parameters: vec![
            parameter(native::TABLE, 2, 0, 1),
            parameter(native::TABLE, 3, 1, 1),
            parameter(native::CONSTANTS, 4, 2, 2),
            Parameter {
                words: 0,
                ..parameter(native::STATIC_SAMPLER, 5, 0, 0)
            },
        ],
        resources: vec![
            entry(native::READ, 2, 0, 32, 1),
            entry(native::SAMPLER, 3, 1, 0, 0),
        ],
        state: State::Pixel {
            inputs: vec![
                [6, 1, 0xf, 0, 0, 0, 0, 0],
                [6, 2, 0x3, 1, 0, 0, 1, 0],
                [6, 2, 0xc, 1, 0, 0, 1, 0],
                [6, 3, 0x1, 2, 0, 0, 2, 1],
            ],
            enabled: 1 << 1 | 0b11 << 8 | 1 << 12,
            color_mask: 0xf | 1 << 8,
            patches,
        },
        code,
    };
    let inputs = std::iter::once(&POSITION)
        .chain(&VARYINGS)
        .chain(std::iter::once(&front));
    let bindings = vec![[1, 0, 0, 0, 14, 0], [3, 0, 1, 1, 2, 0]];
    container(0, inputs, &outputs, bindings, native)
}

fn words(code: &[u8]) -> Vec<u32> {
    code.as_chunks::<4>()
        .0
        .iter()
        .map(|&word| u32::from_le_bytes(word))
        .collect()
}

pub fn stages(lab: &mut Lab, wave: WaveSize) -> Result<[Vec<u8>; 2]> {
    let codes = lab
        .assembler
        .encode(&[VERTEX, PIXEL, COLOR_EXPORT, COUNTER_EXPORT], wave)?;
    let at = words(&codes[1])
        .iter()
        .position(|&word| word == PATCH_MARK)
        .context("patch mark")? as u32;
    let patches = (0..)
        .zip(&codes[2..])
        .map(|(index, code)| Patch {
            at: at + index * 2,
            code: words(code)[..2].to_vec(),
        })
        .collect();
    let wave32 = wave == WaveSize::Wave32;
    Ok([
        vertex(codes[0].clone(), wave32),
        pixel(codes[1].clone(), patches, wave32),
    ])
}

fn texel(x: u32, y: u32) -> [u8; 4] {
    [
        x as u8 * 60,
        y as u8 * 70,
        (x + y) as u8 * 30,
        250 - x as u8,
    ]
}

fn vertices() -> Vec<[f32; 6]> {
    let corners = [
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 0.0],
        [0.0, 1.0],
        [1.0, 1.0],
    ];
    corners
        .iter()
        .map(|&[u, v]| [u - 1.0, 1.0 - 2.0 * v, u, v, 0.25, 1.0])
        .collect()
}

fn location(
    resource: &ID3D12Resource,
    footprint: Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
) -> D3D12_TEXTURE_COPY_LOCATION {
    let (kind, value) = match footprint {
        Some(footprint) => (
            D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: footprint,
            },
        ),
        None => (
            D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        ),
    };
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { std::mem::transmute_copy(resource) },
        Type: kind,
        Anonymous: value,
    }
}

struct Frame {
    color: Vec<[f32; 4]>,
    untouched: Vec<[f32; 4]>,
    counter: Vec<u32>,
}

fn draw(lab: &mut Lab, containers: &[Vec<u8>; 2]) -> Result<Frame> {
    let vertex = host::translate(&containers[0]).context("vertex")?.remove(0);
    let pixel = host::translate(&containers[1]).context("pixel")?.remove(0);
    lab.validator
        .check(&vertex.shader)
        .context("validate vertex")?;
    lab.validator
        .check(&pixel.shader)
        .context("validate pixel")?;
    let stages = [&vertex, &pixel];
    let (root, views) = host::build_root(&lab.api, &stages)?;
    let element = |name, format, offset| D3D12_INPUT_ELEMENT_DESC {
        SemanticName: name,
        Format: format,
        AlignedByteOffset: offset,
        ..Default::default()
    };
    let elements = [
        element(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0),
        element(s!("COLOR"), DXGI_FORMAT_R32G32B32A32_FLOAT, 8),
    ];
    let mut formats = stream::targets(DXGI_FORMAT_R32G32B32A32_FLOAT);
    formats.NumRenderTargets = 3;
    formats.RTFormats[1] = DXGI_FORMAT_R32G32B32A32_FLOAT;
    formats.RTFormats[2] = DXGI_FORMAT_R32_UINT;
    let state = Stream::default()
        .with(INPUT_LAYOUT, gpu::input_layout(&elements))
        .with(TOPOLOGY, D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE)
        .with(DEPTH_STENCIL1, stream::no_depth())
        .with(
            RASTERIZER,
            D3D12_RASTERIZER_DESC {
                CullMode: D3D12_CULL_MODE_NONE,
                ..stream::default_rasterizer()
            },
        )
        .with(TARGETS, formats);
    let factory = lab.api.factory(&lab.gpu.device, None)?;
    let request = GraphicsRequest::new(&root, &vertex.shader, &pixel.shader, &state.words);
    let outcome = factory.graphics(&request);
    ensure!(
        outcome.code == S_OK,
        "pipeline {:#010x} {:?}",
        outcome.code,
        outcome.diagnostic
    );
    let pipeline = outcome.pipeline.context("null pipeline")?;
    let (state, root) = (pipeline.state()?, pipeline.root()?);

    let gpu = &mut lab.gpu;
    let pixels: Vec<u8> = (0..SIDE * SIDE)
        .flat_map(|index| texel(index % SIDE, index / SIDE))
        .collect();
    let texture = gpu.texture(SIDE, SIDE, &pixels)?;
    let mut block = [0.0_f32; 64];
    block[8] = 1.0;
    let block = gpu.upload(&block)?;
    let buffer = gpu.upload(&vertices())?;
    let resources = gpu.heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 16, true)?;
    let samplers = gpu.heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, 8, true)?;
    let targets = gpu.heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 3, false)?;
    let views_of = [
        DXGI_FORMAT_R32G32B32A32_FLOAT,
        DXGI_FORMAT_R32G32B32A32_FLOAT,
        DXGI_FORMAT_R32_UINT,
    ];
    let images = views_of
        .iter()
        .map(|&format| {
            gpu.committed(
                D3D12_HEAP_TYPE_DEFAULT,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    Width: SIZE.into(),
                    Height: SIZE,
                    DepthOrArraySize: 1,
                    MipLevels: 1,
                    Format: format,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                    ..Default::default()
                },
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                None,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let bytes = PITCH * SIZE as usize;
    let readback = gpu.committed(
        D3D12_HEAP_TYPE_READBACK,
        &gpu::buffer_desc(bytes as u64 * 3, D3D12_RESOURCE_FLAG_NONE),
        D3D12_RESOURCE_STATE_COPY_DEST,
        None,
    )?;
    unsafe {
        gpu.device
            .CreateShaderResourceView(&texture, None, resources.cpu(RESOURCE_TABLE + 1));
        gpu.device.CreateSampler(
            &D3D12_SAMPLER_DESC {
                Filter: D3D12_FILTER_MIN_MAG_MIP_POINT,
                AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                MaxLOD: D3D12_FLOAT32_MAX,
                ..Default::default()
            },
            samplers.cpu(SAMPLER_TABLE),
        );
        for (index, image) in (0..).zip(&images) {
            gpu.device
                .CreateRenderTargetView(image, None, targets.cpu(index));
        }
    }
    let arguments = [
        Argument::Constants(CONSTANTS.to_vec()),
        Argument::View(unsafe { block.GetGPUVirtualAddress() }),
        Argument::Table(RESOURCE_TABLE * 32),
        Argument::Table(SAMPLER_TABLE * 16),
        Argument::Constants(TINT.map(f32::to_bits).to_vec()),
    ];
    let bindings = Bindings::new(&stages, &views, &arguments, |_| {
        anyhow::bail!("unexpected program view")
    })?;
    gpu.submit(|list| unsafe {
        list.SetDescriptorHeaps(&[Some(resources.heap.clone()), Some(samplers.heap.clone())]);
        list.SetGraphicsRootSignature(&root);
        list.SetPipelineState(&state);
        bindings.graphics(list);
        for index in 0..3 {
            let color = if index == 1 { [7.0; 4] } else { [0.0; 4] };
            list.ClearRenderTargetView(targets.cpu(index), &color, None);
        }
        list.OMSetRenderTargets(3, Some(&targets.cpu(0)), true, None);
        list.RSSetViewports(&[D3D12_VIEWPORT {
            Width: SIZE as f32,
            Height: SIZE as f32,
            MaxDepth: 1.0,
            ..Default::default()
        }]);
        list.RSSetScissorRects(&[RECT {
            left: 0,
            top: 0,
            right: SIZE as i32,
            bottom: SIZE as i32,
        }]);
        list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        list.IASetVertexBuffers(
            0,
            Some(&[D3D12_VERTEX_BUFFER_VIEW {
                BufferLocation: buffer.GetGPUVirtualAddress(),
                SizeInBytes: 6 * 24,
                StrideInBytes: 24,
            }]),
        );
        list.DrawInstanced(6, 2, 0, 0);
        for (index, (image, format)) in (0..).zip(images.iter().zip(views_of)) {
            list.ResourceBarrier(&[gpu::transition(
                image,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: index * bytes as u64,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: format,
                    Width: SIZE,
                    Height: SIZE,
                    Depth: 1,
                    RowPitch: PITCH as u32,
                },
            };
            list.CopyTextureRegion(
                &location(&readback, Some(footprint)),
                0,
                0,
                0,
                &location(image, None),
                None,
            );
        }
        Ok(())
    })?;
    let mut data = vec![0_u32; bytes / 4 * 3];
    unsafe {
        let mut mapped = std::ptr::null_mut();
        readback.Map(0, None, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(mapped.cast(), data.as_mut_ptr(), data.len());
        readback.Unmap(0, Some(&D3D12_RANGE::default()));
    }
    let word = |image: usize, x: usize, y: usize, column: usize, channels: usize| {
        data[(image * bytes + y * PITCH) / 4 + x * channels + column]
    };
    let positions = || (0..SIZE as usize).flat_map(|y| (0..SIZE as usize).map(move |x| (x, y)));
    let colors = |image| {
        positions()
            .map(|(x, y)| {
                std::array::from_fn(|column| f32::from_bits(word(image, x, y, column, 4)))
            })
            .collect()
    };
    Ok(Frame {
        color: colors(0),
        untouched: colors(1),
        counter: positions().map(|(x, y)| word(2, x, y, 0, 1)).collect(),
    })
}

pub fn run(lab: &mut Lab) -> Result<()> {
    for wave in [WaveSize::Wave32, WaveSize::Wave64] {
        let containers = stages(lab, wave)?;
        let frame = draw(lab, &containers).with_context(|| format!("{wave:?}"))?;
        for index in 0..SIZE * SIZE {
            let (x, y) = (index % SIZE, index / SIZE);
            let instance = x / 4;
            let u = ((x % 4) as f32 + 0.5) / 4.0;
            let v = (y as f32 + 0.5) / 8.0;
            let front = u > v;
            let texel = texel(x % 4, y / 2).map(|channel| f32::from(channel) / 255.0);
            let want = [
                texel[0] + u * TINT[0],
                texel[1] + v * TINT[1],
                texel[2] + f32::from_bits(CONSTANTS[0]),
                texel[3] + instance as f32,
            ];
            let at = index as usize;
            let near = want
                .iter()
                .zip(frame.color[at])
                .all(|(want, found)| (want - found).abs() < 2e-3);
            ensure!(
                near,
                "{wave:?} color {x},{y}: {:?}, expected {want:?}",
                frame.color[at]
            );
            ensure!(
                frame.untouched[at] == [7.0; 4],
                "{wave:?} undeclared target {x},{y}: {:?}",
                frame.untouched[at]
            );
            let id = instance * 16 + if front { 0 } else { 3 } + CONSTANTS[1];
            let want = id | u32::from(front) << 8 | x << 16 | y << 24;
            ensure!(
                frame.counter[at] == want,
                "{wave:?} counter {x},{y}: {:#x}, expected {want:#x}",
                frame.counter[at]
            );
        }
    }
    Ok(())
}
