use std::{mem::ManuallyDrop, ptr};

use anyhow::{Context, Result, bail, ensure};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        Graphics::{
            Direct3D::{D3D_FEATURE_LEVEL_12_0, Fxc::D3DCompile, ID3DBlob},
            Direct3D12::*,
            Dxgi::{
                Common::{DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32_UINT, DXGI_SAMPLE_DESC},
                CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory6,
            },
        },
        Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::{Interface, Owned, PCSTR},
};

use super::api::AdapterIdentity;

const WAIT_MS: u32 = 5_000;
pub const TARGET: u32 = 64;

pub struct Gpu {
    pub device: ID3D12Device,
    pub queue: ID3D12CommandQueue,
    pub name: String,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: Owned<HANDLE>,
    value: u64,
}

pub fn blob_bytes(blob: &ID3DBlob) -> Vec<u8> {
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    }
    .to_vec()
}

pub fn compile(source: &str, entry: &str, target: &str) -> Result<Vec<u8>> {
    let entry = format!("{entry}\0");
    let target = format!("{target}\0");
    let mut code = None;
    let mut errors = None;
    let compiled = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr()),
            PCSTR(target.as_ptr()),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(error) = compiled {
        let message = errors.map(|blob| String::from_utf8_lossy(&blob_bytes(&blob)).into_owned());
        bail!("compile {entry}: {error} {message:?}");
    }
    Ok(blob_bytes(&code.context("empty shader")?))
}

pub fn serialize(desc: &D3D12_ROOT_SIGNATURE_DESC1) -> Result<Vec<u8>> {
    let versioned = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 { Desc_1_1: *desc },
    };
    let mut blob = None;
    let mut errors = None;
    unsafe { D3D12SerializeVersionedRootSignature(&versioned, &mut blob, Some(&mut errors)) }
        .with_context(|| {
            errors
                .as_ref()
                .map(|blob| String::from_utf8_lossy(&blob_bytes(blob)).into_owned())
                .unwrap_or_default()
        })?;
    Ok(blob_bytes(&blob.context("empty root signature")?))
}

pub fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    let mut digest = [0; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut digest) };
    ensure!(status.is_ok(), "SHA-256 {:#x}", status.0);
    Ok(digest)
}

pub fn heap_properties(kind: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES {
    D3D12_HEAP_PROPERTIES {
        Type: kind,
        ..Default::default()
    }
}

pub fn buffer_desc(bytes: u64, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    }
}

pub fn transition(
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

fn location(
    resource: &ID3D12Resource,
    footprint: Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
) -> D3D12_TEXTURE_COPY_LOCATION {
    let borrowed = || unsafe { std::mem::transmute_copy(resource) };
    match footprint {
        Some(layout) => D3D12_TEXTURE_COPY_LOCATION {
            pResource: borrowed(),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                PlacedFootprint: layout,
            },
        },
        None => D3D12_TEXTURE_COPY_LOCATION {
            pResource: borrowed(),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: 0,
            },
        },
    }
}

pub struct Heap {
    pub heap: ID3D12DescriptorHeap,
    stride: usize,
}

impl Heap {
    pub fn cpu(&self, index: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        let start = unsafe { self.heap.GetCPUDescriptorHandleForHeapStart() };
        D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: start.ptr + index as usize * self.stride,
        }
    }

    pub fn gpu(&self, index: u32) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        let start = unsafe { self.heap.GetGPUDescriptorHandleForHeapStart() };
        D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: start.ptr + u64::from(index) * self.stride as u64,
        }
    }
}

impl Gpu {
    pub fn open(warp: bool) -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory6 =
                CreateDXGIFactory2(Default::default()).context("DXGI factory")?;
            let adapter: IDXGIAdapter1 = if warp {
                factory.EnumWarpAdapter()
            } else {
                factory.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            }
            .context("DXGI adapter")?;
            let desc = adapter.GetDesc1()?;
            ensure!(
                (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0) == warp,
                "adapter type mismatch"
            );
            let end = desc
                .Description
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..end]);
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device)
                .with_context(|| format!("D3D12 device on {name}"))?;
            let device = device.context("null device")?;
            let queue: ID3D12CommandQueue =
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })?;
            let allocator: ID3D12CommandAllocator =
                device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)?;
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &allocator,
                None::<&ID3D12PipelineState>,
            )?;
            list.Close()?;
            let fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
            let event = Owned::new(CreateEventW(None, false, false, None)?);
            Ok(Self {
                device,
                queue,
                name,
                allocator,
                list,
                fence,
                event,
                value: 0,
            })
        }
    }

    pub fn adapter_identity(&self) -> Result<AdapterIdentity> {
        unsafe {
            let luid = self.device.GetAdapterLuid();
            let factory: IDXGIFactory6 = CreateDXGIFactory2(Default::default())?;
            let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(luid)?;
            let desc = adapter.GetDesc1()?;
            let driver = adapter.CheckInterfaceSupport(&IDXGIDevice::IID)?;
            Ok(AdapterIdentity {
                vendor: desc.VendorId,
                device: desc.DeviceId,
                subsystem: desc.SubSysId,
                revision: desc.Revision,
                driver: driver as u64,
                luid: (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart),
            })
        }
    }

    pub fn committed(
        &self,
        kind: D3D12_HEAP_TYPE,
        desc: &D3D12_RESOURCE_DESC,
        state: D3D12_RESOURCE_STATES,
        clear: Option<&D3D12_CLEAR_VALUE>,
    ) -> Result<ID3D12Resource> {
        let mut resource = None;
        unsafe {
            self.device.CreateCommittedResource(
                &heap_properties(kind),
                D3D12_HEAP_FLAG_NONE,
                desc,
                state,
                clear.map(|clear| clear as *const _),
                &mut resource,
            )
        }?;
        resource.context("null resource")
    }

    pub fn upload<T: Copy>(&self, data: &[T]) -> Result<ID3D12Resource> {
        let bytes = size_of_val(data) as u64;
        let buffer = self.committed(
            D3D12_HEAP_TYPE_UPLOAD,
            &buffer_desc(bytes.next_multiple_of(256), D3D12_RESOURCE_FLAG_NONE),
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
        )?;
        unsafe {
            let mut mapped = ptr::null_mut();
            buffer.Map(0, None, Some(&mut mapped))?;
            ptr::copy_nonoverlapping(
                data.as_ptr().cast::<u8>(),
                mapped.cast::<u8>(),
                bytes as usize,
            );
            buffer.Unmap(0, None);
        }
        Ok(buffer)
    }

    pub fn heap(
        &self,
        kind: D3D12_DESCRIPTOR_HEAP_TYPE,
        count: u32,
        visible: bool,
    ) -> Result<Heap> {
        let heap: ID3D12DescriptorHeap = unsafe {
            self.device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: kind,
                    NumDescriptors: count,
                    Flags: if visible {
                        D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE
                    } else {
                        D3D12_DESCRIPTOR_HEAP_FLAG_NONE
                    },
                    NodeMask: 0,
                })
        }?;
        let stride = unsafe { self.device.GetDescriptorHandleIncrementSize(kind) } as usize;
        Ok(Heap { heap, stride })
    }

    pub fn submit(
        &mut self,
        record: impl FnOnce(&ID3D12GraphicsCommandList) -> Result<()>,
    ) -> Result<()> {
        unsafe {
            self.allocator.Reset()?;
            self.list
                .Reset(&self.allocator, None::<&ID3D12PipelineState>)?;
            record(&self.list)?;
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.value += 1;
            self.queue.Signal(&self.fence, self.value)?;
            if self.fence.GetCompletedValue() < self.value {
                self.fence.SetEventOnCompletion(self.value, *self.event)?;
                ensure!(
                    WaitForSingleObject(*self.event, WAIT_MS) == WAIT_OBJECT_0,
                    "fence timeout"
                );
            }
            ensure!(self.fence.GetCompletedValue() != u64::MAX, "device removed");
        }
        Ok(())
    }

    pub fn texture(&mut self, width: u32, height: u32, pixels: &[u8]) -> Result<ID3D12Resource> {
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(width),
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        let texture = self.committed(
            D3D12_HEAP_TYPE_DEFAULT,
            &desc,
            D3D12_RESOURCE_STATE_COMMON,
            None,
        )?;
        let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut total = 0;
        unsafe {
            self.device.GetCopyableFootprints(
                &desc,
                0,
                1,
                0,
                Some(&mut layout),
                None,
                None,
                Some(&mut total),
            )
        };
        let staging = self.committed(
            D3D12_HEAP_TYPE_UPLOAD,
            &buffer_desc(total, D3D12_RESOURCE_FLAG_NONE),
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
        )?;
        unsafe {
            let mut mapped = ptr::null_mut();
            staging.Map(0, None, Some(&mut mapped))?;
            let pitch = (width * 4) as usize;
            for (row, line) in pixels.chunks_exact(pitch).enumerate() {
                let target = mapped
                    .cast::<u8>()
                    .add(layout.Offset as usize + row * layout.Footprint.RowPitch as usize);
                ptr::copy_nonoverlapping(line.as_ptr(), target, pitch);
            }
            staging.Unmap(0, None);
        }
        self.submit(|list| unsafe {
            list.CopyTextureRegion(
                &location(&texture, None),
                0,
                0,
                0,
                &location(&staging, Some(layout)),
                None,
            );
            list.ResourceBarrier(&[transition(
                &texture,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
            )]);
            Ok(())
        })?;
        Ok(texture)
    }

    pub fn dispatch(
        &mut self,
        pipeline: &ID3D12PipelineState,
        root: &ID3D12RootSignature,
        constants: [u32; 2],
        input: &[u32],
        table: u32,
        root_view: u64,
    ) -> Result<Vec<u32>> {
        let count = input.len() as u32;
        let bytes = u64::from(count) * 4;
        let source = self.upload(input)?;
        let target = self.committed(
            D3D12_HEAP_TYPE_DEFAULT,
            &buffer_desc(bytes, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS),
            D3D12_RESOURCE_STATE_COMMON,
            None,
        )?;
        let readback = self.committed(
            D3D12_HEAP_TYPE_READBACK,
            &buffer_desc(bytes, D3D12_RESOURCE_FLAG_NONE),
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
        )?;
        let heap = self.heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 16, true)?;
        unsafe {
            let srv = D3D12_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R32_UINT,
                ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_SRV {
                        FirstElement: 0,
                        NumElements: count,
                        ..Default::default()
                    },
                },
            };
            self.device
                .CreateShaderResourceView(&source, Some(&srv), heap.cpu(table));
            let uav = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_R32_UINT,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV {
                        FirstElement: 0,
                        NumElements: count,
                        ..Default::default()
                    },
                },
            };
            self.device.CreateUnorderedAccessView(
                &target,
                None::<&ID3D12Resource>,
                Some(&uav),
                heap.cpu(table + 1),
            );
        }
        self.submit(|list| unsafe {
            list.SetDescriptorHeaps(&[Some(heap.heap.clone())]);
            list.SetComputeRootSignature(root);
            list.SetPipelineState(pipeline);
            list.SetComputeRoot32BitConstants(0, 2, constants.as_ptr().cast(), 0);
            list.SetComputeRootDescriptorTable(1, heap.gpu(table));
            list.SetComputeRootConstantBufferView(2, root_view);
            list.ResourceBarrier(&[transition(
                &target,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            )]);
            list.Dispatch(count / 64, 1, 1);
            list.ResourceBarrier(&[transition(
                &target,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            list.CopyBufferRegion(&readback, 0, &target, 0, bytes);
            Ok(())
        })?;
        let mut output = vec![0u32; count as usize];
        unsafe {
            let mut mapped = ptr::null_mut();
            readback.Map(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: bytes as usize,
                }),
                Some(&mut mapped),
            )?;
            ptr::copy_nonoverlapping(mapped.cast::<u32>(), output.as_mut_ptr(), count as usize);
            readback.Unmap(0, Some(&D3D12_RANGE::default()));
        }
        Ok(output)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        pipeline: &ID3D12PipelineState,
        root: &ID3D12RootSignature,
        texture: &ID3D12Resource,
        vertices: &ID3D12Resource,
        stride: u32,
        clear: [f32; 4],
        table: u32,
        bind: impl Fn(&ID3D12GraphicsCommandList, D3D12_GPU_DESCRIPTOR_HANDLE),
    ) -> Result<Vec<u8>> {
        let target_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(TARGET),
            Height: TARGET,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let target = self.committed(
            D3D12_HEAP_TYPE_DEFAULT,
            &target_desc,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            None,
        )?;
        let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut total = 0;
        unsafe {
            self.device.GetCopyableFootprints(
                &target_desc,
                0,
                1,
                0,
                Some(&mut layout),
                None,
                None,
                Some(&mut total),
            )
        };
        let readback = self.committed(
            D3D12_HEAP_TYPE_READBACK,
            &buffer_desc(total, D3D12_RESOURCE_FLAG_NONE),
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
        )?;
        let views = self.heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 16, true)?;
        let targets = self.heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, false)?;
        unsafe {
            self.device
                .CreateShaderResourceView(texture, None, views.cpu(table));
            self.device
                .CreateRenderTargetView(&target, None, targets.cpu(0));
        }
        let vertex_bytes = unsafe { vertices.GetDesc() }.Width as u32;
        self.submit(|list| unsafe {
            list.ClearRenderTargetView(targets.cpu(0), &clear, None);
            list.SetDescriptorHeaps(&[Some(views.heap.clone())]);
            list.SetGraphicsRootSignature(root);
            list.SetPipelineState(pipeline);
            bind(list, views.gpu(table));
            list.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            );
            list.IASetVertexBuffers(
                0,
                Some(&[D3D12_VERTEX_BUFFER_VIEW {
                    BufferLocation: vertices.GetGPUVirtualAddress(),
                    SizeInBytes: vertex_bytes,
                    StrideInBytes: stride,
                }]),
            );
            list.RSSetViewports(&[D3D12_VIEWPORT {
                Width: TARGET as f32,
                Height: TARGET as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: TARGET as i32,
                bottom: TARGET as i32,
            }]);
            let handle = targets.cpu(0);
            list.OMSetRenderTargets(1, Some(&handle), false, None);
            list.DrawInstanced(6, 1, 0, 0);
            list.ResourceBarrier(&[transition(
                &target,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            list.CopyTextureRegion(
                &location(&readback, Some(layout)),
                0,
                0,
                0,
                &location(&target, None),
                None,
            );
            Ok(())
        })?;
        let mut pixels = vec![0u8; (TARGET * TARGET * 4) as usize];
        unsafe {
            let mut mapped = ptr::null_mut();
            readback.Map(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: total as usize,
                }),
                Some(&mut mapped),
            )?;
            for (row, line) in pixels
                .as_chunks_mut::<{ (TARGET * 4) as usize }>()
                .0
                .iter_mut()
                .enumerate()
            {
                let source = mapped
                    .cast::<u8>()
                    .add(layout.Offset as usize + row * layout.Footprint.RowPitch as usize);
                ptr::copy_nonoverlapping(source, line.as_mut_ptr(), line.len());
            }
            readback.Unmap(0, Some(&D3D12_RANGE::default()));
        }
        Ok(pixels)
    }
}

pub fn input_layout(elements: &[D3D12_INPUT_ELEMENT_DESC]) -> D3D12_INPUT_LAYOUT_DESC {
    D3D12_INPUT_LAYOUT_DESC {
        pInputElementDescs: elements.as_ptr(),
        NumElements: elements.len() as u32,
    }
}

pub struct RootLayout {
    pub flags: u32,
    pub parameters: Vec<(i32, u32, u32, u32, i32)>,
    pub samplers: Vec<(u32, u32, i32)>,
}

pub fn describe_root(blob: &[u8]) -> Result<RootLayout> {
    let mut raw = ptr::null_mut();
    unsafe {
        D3D12CreateVersionedRootSignatureDeserializer(
            blob.as_ptr().cast(),
            blob.len(),
            &ID3D12VersionedRootSignatureDeserializer::IID,
            &mut raw,
        )
    }?;
    let deserializer = unsafe { ID3D12VersionedRootSignatureDeserializer::from_raw(raw) };
    let desc =
        unsafe { deserializer.GetRootSignatureDescAtVersion(D3D_ROOT_SIGNATURE_VERSION_1_1) }?;
    let desc = unsafe { (*desc).Anonymous.Desc_1_1 };
    let parameters =
        unsafe { std::slice::from_raw_parts(desc.pParameters, desc.NumParameters as usize) };
    let parameters = parameters
        .iter()
        .map(|parameter| unsafe {
            let (register, space, count) = match parameter.ParameterType {
                D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS => {
                    let constants = parameter.Anonymous.Constants;
                    (
                        constants.ShaderRegister,
                        constants.RegisterSpace,
                        constants.Num32BitValues,
                    )
                }
                D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE => {
                    let table = parameter.Anonymous.DescriptorTable;
                    let range = *table.pDescriptorRanges;
                    (
                        range.BaseShaderRegister,
                        range.RegisterSpace,
                        range.NumDescriptors,
                    )
                }
                _ => {
                    let view = parameter.Anonymous.Descriptor;
                    (view.ShaderRegister, view.RegisterSpace, 1)
                }
            };
            (
                parameter.ParameterType.0,
                register,
                space,
                count,
                parameter.ShaderVisibility.0,
            )
        })
        .collect();
    let samplers = if desc.NumStaticSamplers == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(desc.pStaticSamplers, desc.NumStaticSamplers as usize) }
            .iter()
            .map(|sampler| {
                (
                    sampler.ShaderRegister,
                    sampler.RegisterSpace,
                    sampler.ShaderVisibility.0,
                )
            })
            .collect()
    };
    Ok(RootLayout {
        flags: desc.Flags.0 as u32,
        parameters,
        samplers,
    })
}

impl Gpu {
    pub fn mesh_tier(&self) -> i32 {
        let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
        let supported = unsafe {
            self.device.CheckFeatureSupport(
                D3D12_FEATURE_D3D12_OPTIONS7,
                (&raw mut options).cast(),
                size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS7>() as u32,
            )
        };
        if supported.is_ok() {
            options.MeshShaderTier.0
        } else {
            0
        }
    }

    pub fn render_mesh(
        &mut self,
        pipeline: &ID3D12PipelineState,
        root: &ID3D12RootSignature,
        bind: impl Fn(&ID3D12GraphicsCommandList),
    ) -> Result<Vec<u8>> {
        let target_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(TARGET),
            Height: TARGET,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
            ..Default::default()
        };
        let target = self.committed(
            D3D12_HEAP_TYPE_DEFAULT,
            &target_desc,
            D3D12_RESOURCE_STATE_RENDER_TARGET,
            None,
        )?;
        let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut total = 0;
        unsafe {
            self.device.GetCopyableFootprints(
                &target_desc,
                0,
                1,
                0,
                Some(&mut layout),
                None,
                None,
                Some(&mut total),
            )
        };
        let readback = self.committed(
            D3D12_HEAP_TYPE_READBACK,
            &buffer_desc(total, D3D12_RESOURCE_FLAG_NONE),
            D3D12_RESOURCE_STATE_COPY_DEST,
            None,
        )?;
        let targets = self.heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 1, false)?;
        unsafe {
            self.device
                .CreateRenderTargetView(&target, None, targets.cpu(0))
        };
        self.submit(|list| unsafe {
            let mesh: ID3D12GraphicsCommandList6 = list.cast()?;
            list.ClearRenderTargetView(targets.cpu(0), &[0.0; 4], None);
            list.SetGraphicsRootSignature(root);
            list.SetPipelineState(pipeline);
            bind(list);
            list.RSSetViewports(&[D3D12_VIEWPORT {
                Width: TARGET as f32,
                Height: TARGET as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT {
                left: 0,
                top: 0,
                right: TARGET as i32,
                bottom: TARGET as i32,
            }]);
            let handle = targets.cpu(0);
            list.OMSetRenderTargets(1, Some(&handle), false, None);
            mesh.DispatchMesh(1, 1, 1);
            list.ResourceBarrier(&[transition(
                &target,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            )]);
            list.CopyTextureRegion(
                &location(&readback, Some(layout)),
                0,
                0,
                0,
                &location(&target, None),
                None,
            );
            Ok(())
        })?;
        let mut pixels = vec![0u8; (TARGET * TARGET * 4) as usize];
        unsafe {
            let mut mapped = ptr::null_mut();
            readback.Map(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: total as usize,
                }),
                Some(&mut mapped),
            )?;
            for (row, line) in pixels
                .as_chunks_mut::<{ (TARGET * 4) as usize }>()
                .0
                .iter_mut()
                .enumerate()
            {
                let source = mapped
                    .cast::<u8>()
                    .add(layout.Offset as usize + row * layout.Footprint.RowPitch as usize);
                ptr::copy_nonoverlapping(source, line.as_mut_ptr(), line.len());
            }
            readback.Unmap(0, Some(&D3D12_RANGE::default()));
        }
        Ok(pixels)
    }
}
