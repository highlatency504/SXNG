use anyhow::{Context, Result, ensure};
use shader_ir::{FourCc, WaveSize};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use crate::Lab;
use crate::api::S_OK;
use crate::fixture::{self, Pipeline};
use crate::gpu::{self, Gpu, Heap};
use crate::host::{self, Argument, Bindings, Stage, UNSIGNED_REGISTER};
use crate::native::{self, Native, Parameter, Resource, State};

const GROUPS: [u32; 2] = [2, 2];
const THREADS: usize = 16;
const ROWS: usize = THREADS * 4;
const DESCRIPTOR: u32 = 32;
const SAMPLER: u32 = 16;
const READ_TABLE: u32 = 8;
const WRITE_TABLE: u32 = 20;
const SAMPLER_TABLE: u32 = 2;
const HEAP: u32 = 32;
const CONSTANTS: [u32; 3] = [0x1020_3040, 0x77, 0x0bad_cafe];
const DATA: [u32; 4] = [0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444];
const SIDE: u32 = 4;

pub const TABLES: &str = "
s_lshl1_add_u32 s16, s14, s13
s_lshl_b32 s16, s16, 4
v_lshlrev_b32 v3, 3, v1
v_add_nc_u32 v3, v3, v0
v_add_nc_u32 v3, s16, v3
s_mov_b32 s20, s4
s_and_b32 s21, s5, 0xffff
s_or_b32 s21, s21, 0x100000
s_mov_b32 s22, 0x1000
s_mov_b32 s23, 0x4dfac
s_buffer_load_dwordx4 s[24:27], s[20:23], 0x10
s_mov_b32 s28, s6
s_pack_ll_b32_b16 s29, s7, 16
s_mov_b32 s30, -1
s_mov_b32 s31, 0x4dfac
buffer_load_dwordx4 v[4:7], v3, s[28:31], 0 idxen
s_mov_b32 s20, s10
s_mov_b32 s21, 0
s_load_dwordx4 s[32:35], s[20:21], 0x0
s_load_dwordx8 s[36:43], s[20:21], 0x20
s_load_dwordx4 s[44:47], s[20:21], 0x40
s_load_dwordx4 s[48:51], s[20:21], 0x60
s_load_dwordx4 s[52:55], s[20:21], 0x80
s_mov_b32 s22, s11
s_mov_b32 s23, 0
s_load_dwordx4 s[56:59], s[22:23], 0x10
s_mov_b32 s60, s12
s_mov_b32 s61, 0
s_load_dwordx4 s[64:67], s[60:61], 0x0
s_load_dwordx4 s[68:71], s[60:61], 0x20
s_buffer_load_dword s72, s[48:51], 0x8
buffer_load_dwordx4 v[8:11], v3, s[32:35], 0 idxen
v_lshlrev_b32 v20, 2, v3
buffer_load_dword v12, v20, s[44:47], 0 offen offset:4
buffer_load_format_x v13, v3, s[52:55], 0 idxen
v_and_b32 v18, 3, v3
v_bfe_u32 v19, v3, 2, 2
v_cvt_f32_u32 v18, v18
v_cvt_f32_u32 v19, v19
v_add_f32 v18, 0.5, v18
v_add_f32 v19, 0.5, v19
v_mul_f32 v18, 0.25, v18
v_mul_f32 v19, 0.25, v19
image_sample_lz v[14:17], v[18:19], s[36:43], s[56:59] dmask:0xf dim:SQ_RSRC_IMG_2D
v_xor_b32 v4, v4, v9
v_add_nc_u32 v5, s0, v5
v_add_nc_u32 v6, s25, v6
v_xor_b32 v7, v7, v12
v_add_nc_u32 v13, s72, v13
v_mad_u32_u24 v21, v3, 3, s14
v_add_nc_u32 v21, s2, v21
s_mov_b32 s76, s8
s_and_b32 s77, s9, 0xffff
s_mov_b32 s78, -1
s_mov_b32 s79, 0x4dfac
v_lshlrev_b32 v20, 4, v3
buffer_store_dwordx4 v[4:7], v20, s[76:79], 0 offen
buffer_store_dwordx4 v[13:16], v3, s[64:67], 0 idxen
buffer_store_format_x v21, v3, s[68:71], 0 idxen
";

const PROGRAM: &str = "
s_getpc_b64 s[14:15]
s_add_u32 s14, s14, 56
s_addc_u32 s15, s15, 0
s_load_dwordx4 s[20:23], s[14:15], 0x0
s_and_b32 s3, s3, 0xffff
v_mov_b32 v4, s20
v_mov_b32 v5, s21
v_mov_b32 v6, s22
v_mov_b32 v7, s23
v_lshlrev_b32 v3, 4, v0
global_store_dwordx4 v3, v[4:7], s[2:3]
s_endpgm
.long 0x11111111, 0x22222222, 0x33333333, 0x44444444
";

pub fn input() -> Vec<u32> {
    (0..ROWS as u32 * 4)
        .map(|index| (index + 5).wrapping_mul(0x9e37_79b9) ^ index << 9)
        .collect()
}

fn texel(x: u32, y: u32) -> [u8; 4] {
    [
        x as u8 * 60,
        y as u8 * 70,
        (x + y) as u8 * 30,
        255 - x as u8,
    ]
}

fn parameter(kind: u8, index: u8, first: u8, words: u32, offset: u32) -> Parameter {
    Parameter {
        kind,
        index,
        first,
        words,
        offset,
    }
}

pub fn tables(code: Vec<u8>, wave32: bool) -> Native {
    let view = |class, index, first| Resource {
        class,
        kind: native::VIEW,
        index,
        first,
        offset: 0,
        register: index.into(),
        stride: 16,
    };
    let entry = |class, index, first, slot: u32, register, stride| Resource {
        class,
        kind: native::TABLE,
        index,
        first,
        offset: slot * DESCRIPTOR,
        register,
        stride,
    };
    Native {
        slot: native::COMPUTE,
        wave32,
        parameters: vec![
            parameter(native::CONSTANTS, 0, 0, 3, 0),
            parameter(native::VIEW, 1, 4, 2, 0),
            parameter(native::VIEW, 2, 6, 2, 0),
            parameter(native::VIEW, 3, 8, 2, 0),
            parameter(native::TABLE, 4, 10, 1, 0),
            parameter(native::TABLE, 5, 11, 1, 0),
            parameter(
                native::TABLE,
                4,
                12,
                1,
                (WRITE_TABLE - READ_TABLE) * DESCRIPTOR,
            ),
        ],
        resources: vec![
            view(native::CONSTANT, 1, 4),
            view(native::READ, 2, 6),
            view(native::WRITE, 3, 8),
            entry(native::READ, 4, 10, 0, 10, 16),
            entry(native::READ, 4, 10, 1, 11, 0),
            entry(native::READ, 4, 10, 2, 12, 0),
            entry(native::CONSTANT, 4, 10, 3, 13, 0),
            entry(native::READ, 4, 10, 4, UNSIGNED_REGISTER, 0),
            Resource {
                offset: SAMPLER,
                ..entry(native::SAMPLER, 5, 11, 0, 1, 0)
            },
            entry(native::WRITE, 4, 12, WRITE_TABLE - READ_TABLE, 15, 16),
            entry(
                native::WRITE,
                4,
                12,
                WRITE_TABLE - READ_TABLE + 1,
                UNSIGNED_REGISTER,
                0,
            ),
        ],
        state: State::Compute {
            resources: 13 << 1 | 0b1011 << 7 | 1 << 11,
            group: [8, 2, 1],
        },
        code,
    }
}

pub fn container(programs: &[Native], group: [u32; 3]) -> Vec<u8> {
    let mut pipeline = Pipeline::new(3, 5);
    pipeline.group = group;
    let binding = |class, register: u32, shape| [class, 0, register, register, shape, 0];
    pipeline.bindings = vec![
        binding(1, 1, 14),
        binding(2, 1, 13),
        binding(2, 13, 13),
        binding(5, 2, 12),
        binding(5, 10, 12),
        binding(3, 11, 2),
        binding(4, 12, 11),
        binding(3, UNSIGNED_REGISTER, 10),
        binding(7, 3, 11),
        binding(8, 15, 12),
        binding(6, UNSIGNED_REGISTER, 10),
    ];
    fixture::container(&[
        (FourCc::INPUT_SIGNATURE, fixture::signature(&[])),
        (FourCc::OUTPUT_SIGNATURE, fixture::signature(&[])),
        (FourCc::PIPELINE_STATE, pipeline.encode()),
        (
            FourCc::BYTECODE,
            native::part(&[
                (7, vec![0; 20]),
                (0x0d, native::block(&native::payload(programs))),
            ]),
        ),
    ])
}

struct Scene {
    resources: Heap,
    samplers: Heap,
    texture: ID3D12Resource,
    outputs: [ID3D12Resource; 3],
    arguments: Vec<Argument>,
    _uploads: [ID3D12Resource; 2],
}

fn address(resource: &ID3D12Resource) -> u64 {
    unsafe { resource.GetGPUVirtualAddress() }
}

fn scene(gpu: &mut Gpu, input: &[u32]) -> Result<Scene> {
    let source = gpu.upload(input)?;
    let block: Vec<u32> = (0..64).map(|index| index * 0x0101_0101).collect();
    let block = gpu.upload(&block)?;
    let pixels: Vec<u8> = (0..SIDE * SIDE)
        .flat_map(|index| texel(index % SIDE, index / SIDE))
        .collect();
    let texture = gpu.texture(SIDE, SIDE, &pixels)?;
    let output = || {
        gpu.committed(
            D3D12_HEAP_TYPE_DEFAULT,
            &gpu::buffer_desc(ROWS as u64 * 16, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),
            D3D12_RESOURCE_STATE_COMMON,
            None,
        )
    };
    let outputs = [output()?, output()?, output()?];
    let resources = gpu.heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, HEAP, true)?;
    let samplers = gpu.heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, 8, true)?;
    let read = |slot, format, count, stride, flags| {
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_SRV {
                    NumElements: count,
                    StructureByteStride: stride,
                    Flags: flags,
                    ..Default::default()
                },
            },
        };
        let handle = resources.cpu(READ_TABLE + slot);
        unsafe {
            gpu.device
                .CreateShaderResourceView(&source, Some(&desc), handle);
        }
    };
    let words = ROWS as u32 * 4;
    read(
        0,
        DXGI_FORMAT_UNKNOWN,
        ROWS as u32,
        16,
        D3D12_BUFFER_SRV_FLAG_NONE,
    );
    read(
        2,
        DXGI_FORMAT_R32_TYPELESS,
        words,
        0,
        D3D12_BUFFER_SRV_FLAG_RAW,
    );
    read(
        4,
        DXGI_FORMAT_R32_UINT,
        words,
        0,
        D3D12_BUFFER_SRV_FLAG_NONE,
    );
    let write = |slot, resource: &ID3D12Resource, format, count, stride| {
        let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: format,
            ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D12_BUFFER_UAV {
                    NumElements: count,
                    StructureByteStride: stride,
                    ..Default::default()
                },
            },
        };
        let handle = resources.cpu(WRITE_TABLE + slot);
        unsafe {
            gpu.device
                .CreateUnorderedAccessView(resource, None, Some(&desc), handle);
        }
    };
    write(0, &outputs[1], DXGI_FORMAT_UNKNOWN, ROWS as u32, 16);
    write(1, &outputs[2], DXGI_FORMAT_R32_UINT, words, 0);
    let sampler = D3D12_SAMPLER_DESC {
        Filter: D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        MaxLOD: D3D12_FLOAT32_MAX,
        ..Default::default()
    };
    unsafe {
        gpu.device
            .CreateShaderResourceView(&texture, None, resources.cpu(READ_TABLE + 1));
        gpu.device.CreateConstantBufferView(
            Some(&D3D12_CONSTANT_BUFFER_VIEW_DESC {
                BufferLocation: address(&block),
                SizeInBytes: 256,
            }),
            resources.cpu(READ_TABLE + 3),
        );
        gpu.device
            .CreateSampler(&sampler, samplers.cpu(SAMPLER_TABLE + 1));
    }
    let arguments = vec![
        Argument::Constants(CONSTANTS.to_vec()),
        Argument::View(address(&block)),
        Argument::View(address(&source)),
        Argument::View(address(&outputs[0])),
        Argument::Table(READ_TABLE * DESCRIPTOR),
        Argument::Table(SAMPLER_TABLE * SAMPLER),
    ];
    Ok(Scene {
        resources,
        samplers,
        texture,
        outputs,
        arguments,
        _uploads: [source, block],
    })
}

fn dispatch(
    lab: &mut Lab,
    stage: &Stage,
    scene: &Scene,
    arguments: &[Argument],
    groups: [u32; 2],
) -> Result<Vec<Vec<u32>>> {
    lab.validator.check(&stage.shader).context("validate")?;
    let (root, views) = host::build_root(&lab.api, &[stage])?;
    let factory = lab.api.factory(&lab.gpu.device, None)?;
    let outcome = factory.compute(&root, &stage.shader);
    ensure!(
        outcome.code == S_OK,
        "pipeline {:#010x} {:?}",
        outcome.code,
        outcome.diagnostic
    );
    let pipeline = outcome.pipeline.context("null pipeline")?;
    let (state, root) = (pipeline.state()?, pipeline.root()?);
    let code = lab.gpu.upload(&stage.native.code)?;
    let bindings = Bindings::new(&[stage], &views, arguments, |_| Ok(address(&code)))?;
    let bytes = ROWS as u64 * 16;
    let readback = lab.gpu.committed(
        D3D12_HEAP_TYPE_READBACK,
        &gpu::buffer_desc(bytes * 3, D3D12_RESOURCE_FLAG_NONE),
        D3D12_RESOURCE_STATE_COPY_DEST,
        None,
    )?;
    lab.gpu.submit(|list| unsafe {
        list.SetDescriptorHeaps(&[
            Some(scene.resources.heap.clone()),
            Some(scene.samplers.heap.clone()),
        ]);
        list.SetComputeRootSignature(&root);
        list.SetPipelineState(&state);
        bindings.compute(list);
        let access = D3D12_RESOURCE_STATE_UNORDERED_ACCESS;
        let shared = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
        let compute = D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        list.ResourceBarrier(&[gpu::transition(&scene.texture, shared, compute)]);
        for output in &scene.outputs {
            list.ResourceBarrier(&[gpu::transition(output, D3D12_RESOURCE_STATE_COMMON, access)]);
        }
        list.Dispatch(groups[0], groups[1], 1);
        for (index, output) in (0..).zip(&scene.outputs) {
            let copy = D3D12_RESOURCE_STATE_COPY_SOURCE;
            list.ResourceBarrier(&[gpu::transition(output, access, copy)]);
            list.CopyBufferRegion(&readback, index * bytes, output, 0, bytes);
        }
        list.ResourceBarrier(&[gpu::transition(&scene.texture, compute, shared)]);
        Ok(())
    })?;
    let mut words = vec![0_u32; ROWS * 4 * 3];
    unsafe {
        let mut mapped = std::ptr::null_mut();
        readback.Map(0, None, Some(&mut mapped))?;
        std::ptr::copy_nonoverlapping(mapped.cast(), words.as_mut_ptr(), words.len());
        readback.Unmap(0, Some(&D3D12_RANGE::default()));
    }
    Ok(words.chunks(ROWS * 4).map(<[u32]>::to_vec).collect())
}

fn expected(input: &[u32]) -> [Vec<u32>; 3] {
    let block = |index: u32| index * 0x0101_0101;
    let mut want = [vec![], vec![], vec![0; ROWS * 4]];
    for row in 0..ROWS {
        let values = &input[row * 4..][..4];
        want[0].extend([
            values[0] ^ values[1],
            values[1].wrapping_add(CONSTANTS[0]),
            values[2].wrapping_add(block(5)),
            values[3] ^ input[row + 1],
        ]);
        let [r, g, b, _] = texel(row as u32 % 4, row as u32 / 4 % 4)
            .map(|channel| (f32::from(channel) / 255.0).to_bits());
        want[1].extend([input[row].wrapping_add(block(2)), r, g, b]);
        want[2][row] = (row as u32 * 3 + row as u32 / 32).wrapping_add(CONSTANTS[2]);
    }
    want
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let input = input();
    let want = expected(&input);
    let mut scene = scene(&mut lab.gpu, &input)?;
    for wave in [WaveSize::Wave32, WaveSize::Wave64] {
        let codes = lab.assembler.encode(&[TABLES, PROGRAM], wave)?;
        let wave32 = wave == WaveSize::Wave32;
        let native = tables(codes[0].clone(), wave32);
        let stages = host::translate(&container(&[native], [8, 2, 1]))?;
        ensure!(stages.len() == 1, "{} programs", stages.len());
        let found = dispatch(lab, &stages[0], &scene, &scene.arguments, GROUPS)?;
        for (output, (want, found)) in want.iter().zip(&found).enumerate() {
            for (index, (&want, &found)) in want.iter().zip(found).enumerate() {
                let near = output == 1
                    && index % 4 != 0
                    && (f32::from_bits(want) - f32::from_bits(found)).abs() < 1e-3;
                ensure!(
                    want == found || near,
                    "{wave:?} output {output} word {index}: {found:#x}, expected {want:#x}"
                );
            }
        }

        let mut native = tables(codes[1].clone(), wave32);
        native.parameters = vec![parameter(native::VIEW, 3, 2, 2, 0)];
        native.resources = vec![Resource {
            first: 2,
            ..native.resources[2]
        }];
        native.state = State::Compute {
            resources: 4 << 1,
            group: [8, 1, 1],
        };
        let stages = host::translate(&container(&[native], [8, 1, 1]))?;
        scene.outputs.swap(0, 1);
        let mut arguments = scene.arguments.clone();
        arguments[3] = Argument::View(address(&scene.outputs[0]));
        let found = dispatch(lab, &stages[0], &scene, &arguments, [1, 1])?;
        scene.outputs.swap(0, 1);
        ensure!(
            found[0][..32].chunks(4).all(|row| row == DATA),
            "{wave:?} program data {:x?}",
            &found[0][..32]
        );
    }
    Ok(())
}
