use anyhow::{Context, Result, ensure};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::{Buffers, SINGLE_SAMPLE, borrow, committed, transition};

pub const READABLE: u32 = 11;
pub const WRITABLE: u32 = 3;

const BUFFER_VIEWS: u32 = 5;
const TYPED_INPUT: u32 = 6;
pub const TYPED_OUTPUT: u32 = READABLE + 1;
pub const STRUCTURED_INPUT: u32 = READABLE + WRITABLE;
pub const STRUCTURED_OUTPUT: u32 = STRUCTURED_INPUT + 1;
pub const RAW_INPUT: u32 = STRUCTURED_INPUT + 2;
pub const RAW_OUTPUT: u32 = STRUCTURED_INPUT + 3;
pub const CONSTANT_INPUT: u32 = STRUCTURED_INPUT + 4;
pub const STRIDE: u32 = 16;
const HEAP_FILTERS: [D3D12_FILTER; 2] = [
    D3D12_FILTER_MIN_MAG_MIP_POINT,
    D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT,
];

pub struct Assets {
    heap: ID3D12DescriptorHeap,
    samplers: ID3D12DescriptorHeap,
    step: usize,
    sampled: Vec<Texture>,
    writable: Vec<ID3D12Resource>,
}

struct Texture {
    shape: Shape,
    texture: ID3D12Resource,
    staging: ID3D12Resource,
    layouts: Vec<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
}

#[derive(Clone, Copy)]
struct Shape {
    id: u32,
    dimension: D3D12_RESOURCE_DIMENSION,
    view: D3D12_SRV_DIMENSION,
    format: DXGI_FORMAT,
    size: [u32; 2],
    depth: u16,
    levels: u16,
}

pub fn texel(id: u32, level: u32, slice: u32, y: u32, x: u32) -> [f32; 4] {
    [id, level * 16 + slice, y, x].map(|value| value as f32)
}

pub fn shadow(y: u32, x: u32) -> f32 {
    (y * 4 + x) as f32 / 16.0
}

const fn shape(
    id: u32,
    dimension: D3D12_RESOURCE_DIMENSION,
    view: D3D12_SRV_DIMENSION,
    size: [u32; 2],
    depth: u16,
) -> Shape {
    Shape {
        id,
        dimension,
        view,
        format: DXGI_FORMAT_R32G32B32A32_FLOAT,
        size,
        depth,
        levels: 1,
    }
}

const PLANE: D3D12_RESOURCE_DIMENSION = D3D12_RESOURCE_DIMENSION_TEXTURE2D;

const SHAPES: [Shape; 10] = [
    Shape {
        levels: 2,
        ..shape(1, PLANE, D3D12_SRV_DIMENSION_TEXTURE2D, [4, 4], 1)
    },
    shape(2, PLANE, D3D12_SRV_DIMENSION_TEXTURE2DARRAY, [2, 2], 3),
    shape(
        3,
        D3D12_RESOURCE_DIMENSION_TEXTURE3D,
        D3D12_SRV_DIMENSION_TEXTURE3D,
        [2, 2],
        2,
    ),
    shape(4, PLANE, D3D12_SRV_DIMENSION_TEXTURECUBE, [2, 2], 6),
    shape(
        5,
        D3D12_RESOURCE_DIMENSION_TEXTURE1D,
        D3D12_SRV_DIMENSION_TEXTURE1D,
        [4, 1],
        1,
    ),
    Shape {
        format: DXGI_FORMAT_R32_FLOAT,
        ..shape(6, PLANE, D3D12_SRV_DIMENSION_TEXTURE2D, [4, 4], 1)
    },
    shape(8, PLANE, D3D12_SRV_DIMENSION_TEXTURE2D, [2, 2], 1),
    shape(9, PLANE, D3D12_SRV_DIMENSION_TEXTURE2D, [2, 2], 1),
    shape(10, PLANE, D3D12_SRV_DIMENSION_TEXTURE2D, [2, 2], 1),
    shape(11, PLANE, D3D12_SRV_DIMENSION_TEXTURE2D, [2, 2], 1),
];

impl Assets {
    pub fn new(device: &ID3D12Device) -> Result<Self> {
        let heap = visible_heap(
            device,
            D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
            READABLE + WRITABLE + BUFFER_VIEWS,
        )?;
        let samplers = visible_heap(
            device,
            D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
            HEAP_FILTERS.len() as u32,
        )?;
        unsafe {
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER);
            let mut slot = samplers.GetCPUDescriptorHandleForHeapStart();
            for filter in HEAP_FILTERS {
                let description = D3D12_SAMPLER_DESC {
                    Filter: filter,
                    AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                    AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                    AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
                    MaxLOD: D3D12_FLOAT32_MAX,
                    ..Default::default()
                };
                device.CreateSampler(&description, slot);
                slot.ptr += step as usize;
            }
        }
        let step = unsafe {
            device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        } as usize;
        let mut assets = Self {
            heap,
            samplers,
            step,
            sampled: Vec::new(),
            writable: Vec::new(),
        };
        for shape in SHAPES {
            let texture = Texture::new(device, shape)?;
            texture.view(device, assets.slot(shape.id - 1));
            assets.sampled.push(texture);
        }
        for (slot, dimension, depth, format) in [
            (READABLE, PLANE, 1, DXGI_FORMAT_R32_UINT),
            (
                READABLE + 2,
                D3D12_RESOURCE_DIMENSION_TEXTURE3D,
                8,
                DXGI_FORMAT_R32_FLOAT,
            ),
        ] {
            let description = D3D12_RESOURCE_DESC {
                Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
                ..description(dimension, format, [8, 8], depth, 1)
            };
            let target = committed(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                &description,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                None,
            )?;
            unsafe { device.CreateUnorderedAccessView(&target, None, None, assets.slot(slot)) };
            assets.writable.push(target);
        }
        Ok(assets)
    }

    fn slot(&self, index: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        let start = unsafe { self.heap.GetCPUDescriptorHandleForHeapStart() };
        D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: start.ptr + index as usize * self.step,
        }
    }

    pub fn heaps(&self) -> [Option<ID3D12DescriptorHeap>; 2] {
        [Some(self.heap.clone()), Some(self.samplers.clone())]
    }

    pub fn table(&self) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        unsafe { self.heap.GetGPUDescriptorHandleForHeapStart() }
    }

    pub fn upload(&self, list: &ID3D12GraphicsCommandList) {
        for texture in &self.sampled {
            texture.upload(list);
        }
    }

    pub fn bind(&self, device: &ID3D12Device, buffers: &Buffers, input: usize, output: usize) {
        let (input, output) = (input.max(4) as u32, output.max(4) as u32);
        for (slot, format, elements, stride) in [
            (TYPED_INPUT, DXGI_FORMAT_R32G32B32A32_UINT, input / 4, 0),
            (
                STRUCTURED_INPUT,
                DXGI_FORMAT_UNKNOWN,
                input * 4 / STRIDE,
                STRIDE,
            ),
            (RAW_INPUT, DXGI_FORMAT_R32_TYPELESS, input, 0),
        ] {
            let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_SRV {
                        NumElements: elements,
                        StructureByteStride: stride,
                        Flags: if slot == RAW_INPUT {
                            D3D12_BUFFER_SRV_FLAG_RAW
                        } else {
                            D3D12_BUFFER_SRV_FLAG_NONE
                        },
                        ..Default::default()
                    },
                },
            };
            unsafe {
                device.CreateShaderResourceView(&buffers.input, Some(&view), self.slot(slot));
            }
        }
        for (slot, format, elements, stride) in [
            (TYPED_OUTPUT, DXGI_FORMAT_R32_UINT, output, 0),
            (
                STRUCTURED_OUTPUT,
                DXGI_FORMAT_UNKNOWN,
                output * 4 / STRIDE,
                STRIDE,
            ),
            (RAW_OUTPUT, DXGI_FORMAT_R32_TYPELESS, output, 0),
        ] {
            let view = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: format,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV {
                        NumElements: elements,
                        StructureByteStride: stride,
                        Flags: if slot == RAW_OUTPUT {
                            D3D12_BUFFER_UAV_FLAG_RAW
                        } else {
                            D3D12_BUFFER_UAV_FLAG_NONE
                        },
                        ..Default::default()
                    },
                },
            };
            unsafe {
                device.CreateUnorderedAccessView(
                    &buffers.output,
                    None,
                    Some(&view),
                    self.slot(slot),
                );
            }
        }
        let constants = D3D12_CONSTANT_BUFFER_VIEW_DESC {
            BufferLocation: unsafe { buffers.input.GetGPUVirtualAddress() },
            SizeInBytes: super::CONSTANT_BYTES as u32,
        };
        unsafe { device.CreateConstantBufferView(Some(&constants), self.slot(CONSTANT_INPUT)) };
    }
}

fn visible_heap(
    device: &ID3D12Device,
    ty: D3D12_DESCRIPTOR_HEAP_TYPE,
    count: u32,
) -> Result<ID3D12DescriptorHeap> {
    unsafe {
        device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
            Type: ty,
            NumDescriptors: count,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            ..Default::default()
        })
    }
    .context("descriptor heap")
}

pub fn description(
    dimension: D3D12_RESOURCE_DIMENSION,
    format: DXGI_FORMAT,
    [width, height]: [u32; 2],
    depth: u16,
    levels: u16,
) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: dimension,
        Width: width.into(),
        Height: height,
        DepthOrArraySize: depth,
        MipLevels: levels,
        Format: format,
        SampleDesc: SINGLE_SAMPLE,
        ..Default::default()
    }
}

impl Texture {
    fn new(device: &ID3D12Device, shape: Shape) -> Result<Self> {
        let description = description(
            shape.dimension,
            shape.format,
            shape.size,
            shape.depth,
            shape.levels,
        );
        let volume = shape.dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
        let slices = if volume { 1 } else { u32::from(shape.depth) };
        let count = slices * u32::from(shape.levels);
        let mut layouts = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); count as usize];
        let mut total = 0;
        unsafe {
            device.GetCopyableFootprints(
                &description,
                0,
                count,
                0,
                Some(layouts.as_mut_ptr()),
                None,
                None,
                Some(&mut total),
            );
        }
        let mut words = vec![0_u32; total as usize / 4];
        for (index, layout) in layouts.iter().enumerate() {
            let footprint = layout.Footprint;
            let level = index as u32 % u32::from(shape.levels);
            for z in 0..footprint.Depth {
                let slice = if volume {
                    z
                } else {
                    index as u32 / u32::from(shape.levels)
                };
                for y in 0..footprint.Height {
                    let row = layout.Offset as usize / 4
                        + ((z * footprint.Height + y) * footprint.RowPitch) as usize / 4;
                    for x in 0..footprint.Width {
                        if shape.format == DXGI_FORMAT_R32_FLOAT {
                            words[row + x as usize] = shadow(y, x).to_bits();
                            continue;
                        }
                        let at = row + x as usize * 4;
                        for (word, value) in words[at..at + 4]
                            .iter_mut()
                            .zip(texel(shape.id, level, slice, y, x))
                        {
                            *word = value.to_bits();
                        }
                    }
                }
            }
        }
        ensure!(count > 0, "empty texture");
        Ok(Self {
            shape,
            texture: committed(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                &description,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
            )?,
            staging: super::upload(device, &words)?,
            layouts,
        })
    }

    fn view(&self, device: &ID3D12Device, slot: D3D12_CPU_DESCRIPTOR_HANDLE) {
        let levels = self.shape.levels.into();
        let anonymous = match self.shape.view {
            D3D12_SRV_DIMENSION_TEXTURE1D => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture1D: D3D12_TEX1D_SRV {
                    MipLevels: levels,
                    ..Default::default()
                },
            },
            D3D12_SRV_DIMENSION_TEXTURE2DARRAY => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                    MipLevels: levels,
                    ArraySize: self.shape.depth.into(),
                    ..Default::default()
                },
            },
            D3D12_SRV_DIMENSION_TEXTURE3D => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture3D: D3D12_TEX3D_SRV {
                    MipLevels: levels,
                    ..Default::default()
                },
            },
            D3D12_SRV_DIMENSION_TEXTURECUBE => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                TextureCube: D3D12_TEXCUBE_SRV {
                    MipLevels: levels,
                    ..Default::default()
                },
            },
            _ => D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_SRV {
                    MipLevels: levels,
                    ..Default::default()
                },
            },
        };
        let view = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: self.shape.format,
            ViewDimension: self.shape.view,
            Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            Anonymous: anonymous,
        };
        unsafe { device.CreateShaderResourceView(&self.texture, Some(&view), slot) };
    }

    fn upload(&self, list: &ID3D12GraphicsCommandList) {
        for (index, layout) in self.layouts.iter().enumerate() {
            let target = D3D12_TEXTURE_COPY_LOCATION {
                pResource: borrow(&self.texture),
                Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    SubresourceIndex: index as u32,
                },
            };
            let source = D3D12_TEXTURE_COPY_LOCATION {
                pResource: borrow(&self.staging),
                Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                    PlacedFootprint: *layout,
                },
            };
            unsafe { list.CopyTextureRegion(&target, 0, 0, 0, &source, None) };
        }
        transition(
            list,
            &self.texture,
            D3D12_RESOURCE_STATE_COPY_DEST,
            D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE,
        );
    }
}
