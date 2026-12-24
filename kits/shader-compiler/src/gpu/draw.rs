use anyhow::{Context, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;

use super::assets::description;
use super::{
    Device, SINGLE_SAMPLE, USER_DATA, borrow, buffer, bytecode, committed, read, transition,
};

pub const SIZE: u32 = 8;
const PITCH: u32 = 256;
const COLOR: DXGI_FORMAT = DXGI_FORMAT_R32G32B32A32_FLOAT;
const COUNTER: DXGI_FORMAT = DXGI_FORMAT_R32_UINT;

#[derive(Clone, Copy, Default)]
pub struct Draw<'a> {
    pub vertex: &'a [u8],
    pub pixel: &'a [u8],
    pub constants: &'a [u32],
    pub input: &'a [u32],
    pub output: usize,
    pub vertices: u32,
    pub instances: u32,
}

pub struct Frame {
    pub color: Vec<[f32; 4]>,
    pub counter: Vec<u32>,
    pub output: Vec<u32>,
}

impl Device {
    pub fn draw(&mut self, draw: &Draw) -> Result<Frame> {
        let pipeline = self.pipeline(draw)?;
        let buffers = self.buffers(draw.constants, draw.input, draw.output)?;
        self.assets
            .bind(&self.device, &buffers, draw.input.len(), draw.output);
        let device = &self.device;
        let target = |format, flags| {
            let description = D3D12_RESOURCE_DESC {
                Flags: flags,
                ..description(
                    D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                    format,
                    [SIZE, SIZE],
                    1,
                    1,
                )
            };
            let depth = format == DXGI_FORMAT_D32_FLOAT;
            let clear = D3D12_CLEAR_VALUE {
                Format: format,
                Anonymous: if depth {
                    D3D12_CLEAR_VALUE_0 {
                        DepthStencil: D3D12_DEPTH_STENCIL_VALUE {
                            Depth: 1.0,
                            Stencil: 0,
                        },
                    }
                } else {
                    D3D12_CLEAR_VALUE_0 { Color: [0.0; 4] }
                },
            };
            let state = if depth {
                D3D12_RESOURCE_STATE_DEPTH_WRITE
            } else {
                D3D12_RESOURCE_STATE_RENDER_TARGET
            };
            committed(
                device,
                D3D12_HEAP_TYPE_DEFAULT,
                &description,
                state,
                Some(&clear),
            )
        };
        let color = target(COLOR, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)?;
        let counter = target(COUNTER, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET)?;
        let depth = target(
            DXGI_FORMAT_D32_FLOAT,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
        )?;
        let heap = |ty, count| unsafe {
            device
                .CreateDescriptorHeap::<ID3D12DescriptorHeap>(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: ty,
                    NumDescriptors: count,
                    ..Default::default()
                })
                .context("target heap")
        };
        let targets = heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 2)?;
        let depths = heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 1)?;
        let (first, second, depth_view) = unsafe {
            let step = device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
            let first = targets.GetCPUDescriptorHandleForHeapStart();
            let second = D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: first.ptr + step as usize,
            };
            let depth_view = depths.GetCPUDescriptorHandleForHeapStart();
            device.CreateRenderTargetView(&color, None, first);
            device.CreateRenderTargetView(&counter, None, second);
            device.CreateDepthStencilView(&depth, None, depth_view);
            (first, second, depth_view)
        };
        let bytes = (PITCH * SIZE) as usize;
        let color_back = buffer(device, bytes, D3D12_HEAP_TYPE_READBACK)?;
        let counter_back = buffer(device, bytes, D3D12_HEAP_TYPE_READBACK)?;

        self.submit(|this, list| unsafe {
            list.SetPipelineState(&pipeline);
            list.SetDescriptorHeaps(&this.assets.heaps());
            list.SetGraphicsRootSignature(&this.root);
            list.SetGraphicsRootDescriptorTable(3, this.assets.table());
            list.SetGraphicsRootConstantBufferView(0, buffers.constants.GetGPUVirtualAddress());
            list.SetGraphicsRootShaderResourceView(1, buffers.input.GetGPUVirtualAddress());
            list.SetGraphicsRootUnorderedAccessView(2, buffers.output.GetGPUVirtualAddress());
            list.SetGraphicsRoot32BitConstants(
                4,
                USER_DATA as u32,
                buffers.user_data.as_ptr().cast(),
                0,
            );
            list.SetGraphicsRootConstantBufferView(5, buffers.input.GetGPUVirtualAddress());
            list.SetGraphicsRootShaderResourceView(6, buffers.input.GetGPUVirtualAddress());
            list.SetGraphicsRootUnorderedAccessView(7, buffers.output.GetGPUVirtualAddress());
            list.ClearRenderTargetView(first, &[0.0; 4], None);
            list.ClearRenderTargetView(second, &[0.0; 4], None);
            list.ClearDepthStencilView(depth_view, D3D12_CLEAR_FLAG_DEPTH, 1.0, 0, None);
            let handles = [first, second];
            list.OMSetRenderTargets(2, Some(handles.as_ptr()), false, Some(&depth_view));
            let size = SIZE as f32;
            list.RSSetViewports(&[D3D12_VIEWPORT {
                Width: size,
                Height: size,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[RECT {
                right: SIZE as i32,
                bottom: SIZE as i32,
                ..Default::default()
            }]);
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            list.DrawInstanced(draw.vertices, draw.instances, 0, 0);
            buffers.collect(list);
            for (source, target, format) in [
                (&color, &color_back, COLOR),
                (&counter, &counter_back, COUNTER),
            ] {
                transition(
                    list,
                    source,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                );
                copy(list, source, target, format);
            }
        })?;

        let color = rows(&read(&color_back, bytes / 4)?, 4)
            .as_chunks()
            .0
            .iter()
            .map(|texel| texel.map(f32::from_bits))
            .collect();
        Ok(Frame {
            color,
            counter: rows(&read(&counter_back, bytes / 4)?, 1),
            output: read(&buffers.readback, draw.output)?,
        })
    }

    fn pipeline(&self, draw: &Draw) -> Result<ID3D12PipelineState> {
        let mut description = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: borrow(&self.root),
            VS: bytecode(draw.vertex),
            PS: bytecode(draw.pixel),
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                DepthEnable: true.into(),
                DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                DepthFunc: D3D12_COMPARISON_FUNC_LESS_EQUAL,
                ..Default::default()
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 2,
            DSVFormat: DXGI_FORMAT_D32_FLOAT,
            SampleDesc: SINGLE_SAMPLE,
            ..Default::default()
        };
        description.RTVFormats[0] = COLOR;
        description.RTVFormats[1] = COUNTER;
        for target in &mut description.BlendState.RenderTarget[..2] {
            target.RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        }
        unsafe { self.device.CreateGraphicsPipelineState(&description) }
            .context("graphics pipeline")
    }
}

fn copy(
    list: &ID3D12GraphicsCommandList,
    source: &ID3D12Resource,
    target: &ID3D12Resource,
    format: DXGI_FORMAT,
) {
    let from = D3D12_TEXTURE_COPY_LOCATION {
        pResource: borrow(source),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: 0,
        },
    };
    let to = D3D12_TEXTURE_COPY_LOCATION {
        pResource: borrow(target),
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: 0,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    Format: format,
                    Width: SIZE,
                    Height: SIZE,
                    Depth: 1,
                    RowPitch: PITCH,
                },
            },
        },
    };
    unsafe { list.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
}

fn rows(words: &[u32], channels: usize) -> Vec<u32> {
    words
        .chunks(PITCH as usize / 4)
        .flat_map(|row| &row[..SIZE as usize * channels])
        .copied()
        .collect()
}
