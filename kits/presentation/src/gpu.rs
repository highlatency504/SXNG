use std::{mem::ManuallyDrop, ptr};

use anyhow::{Context, Result, bail, ensure};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0},
        Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_12_0,
            Direct3D12::*,
            Dxgi::{
                Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC},
                CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory6,
            },
        },
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::{IUnknown, Interface, Owned},
};

const WAIT_MS: u32 = 5_000;

pub struct Gpu {
    pub device: ID3D12Device5,
    pub queue: ID3D12CommandQueue,
    pub name: String,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: Owned<HANDLE>,
    value: u64,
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
            let desc = adapter.GetDesc1().context("adapter description")?;
            let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            ensure!(software == warp, "adapter type mismatch");
            let end = desc
                .Description
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..end]);
            let mut device: Option<ID3D12Device5> = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device)
                .with_context(|| format!("D3D12 FL12_0 device on {name}"))?;
            let device = device.context("null device")?;
            let queue = Self::queue_on(&device, D3D12_COMMAND_LIST_TYPE_DIRECT)?;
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

    pub fn base(&self) -> ID3D12Device {
        self.device.clone().into()
    }

    pub fn queue_on(
        device: &ID3D12Device5,
        kind: D3D12_COMMAND_LIST_TYPE,
    ) -> Result<ID3D12CommandQueue> {
        let desc = D3D12_COMMAND_QUEUE_DESC {
            Type: kind,
            ..Default::default()
        };
        Ok(unsafe { device.CreateCommandQueue(&desc) }?)
    }

    pub fn texture(
        &mut self,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        bytes_per_pixel: u32,
        pixels: &[u8],
        state: D3D12_RESOURCE_STATES,
    ) -> Result<ID3D12Resource> {
        ensure!(
            pixels.len() == (width * height * bytes_per_pixel) as usize,
            "pixel length"
        );
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: u64::from(width),
            Height: height,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            ..Default::default()
        };
        let texture =
            self.committed(D3D12_HEAP_TYPE_DEFAULT, &desc, D3D12_RESOURCE_STATE_COMMON)?;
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
        let upload_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: total,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            ..Default::default()
        };
        let upload = self.committed(
            D3D12_HEAP_TYPE_UPLOAD,
            &upload_desc,
            D3D12_RESOURCE_STATE_GENERIC_READ,
        )?;
        unsafe {
            let mut data = ptr::null_mut();
            upload.Map(0, None, Some(&mut data))?;
            let pitch = (width * bytes_per_pixel) as usize;
            for (row, line) in pixels.chunks_exact(pitch).enumerate() {
                let target = data
                    .cast::<u8>()
                    .add(layout.Offset as usize + row * layout.Footprint.RowPitch as usize);
                ptr::copy_nonoverlapping(line.as_ptr(), target, pitch);
            }
            upload.Unmap(0, None);
        }
        self.record(|list| unsafe {
            let destination = location(&texture, None);
            let source = location(&upload, Some(layout));
            list.CopyTextureRegion(&destination, 0, 0, 0, &source, None);
            if state != D3D12_RESOURCE_STATE_COPY_DEST {
                list.ResourceBarrier(&[transition(
                    &texture,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    state,
                )]);
            }
        })?;
        Ok(texture)
    }

    fn committed(
        &self,
        heap: D3D12_HEAP_TYPE,
        desc: &D3D12_RESOURCE_DESC,
        state: D3D12_RESOURCE_STATES,
    ) -> Result<ID3D12Resource> {
        let properties = D3D12_HEAP_PROPERTIES {
            Type: heap,
            ..Default::default()
        };
        let mut resource = None;
        unsafe {
            self.device.CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                desc,
                state,
                None,
                &mut resource,
            )
        }?;
        resource.context("null resource")
    }

    fn record(&mut self, commands: impl FnOnce(&ID3D12GraphicsCommandList)) -> Result<()> {
        unsafe {
            self.allocator.Reset()?;
            self.list
                .Reset(&self.allocator, None::<&ID3D12PipelineState>)?;
            commands(&self.list);
            self.list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.value += 1;
            self.queue.Signal(&self.fence, self.value)?;
            if self.fence.GetCompletedValue() < self.value {
                self.fence.SetEventOnCompletion(self.value, *self.event)?;
                if WaitForSingleObject(*self.event, WAIT_MS) != WAIT_OBJECT_0 {
                    bail!("upload fence timeout");
                }
            }
            ensure!(
                self.fence.GetCompletedValue() != u64::MAX,
                "device removed during upload"
            );
        }
        Ok(())
    }
}

pub fn references(resource: &ID3D12Resource) -> Result<u32> {
    let unknown: IUnknown = resource.cast()?;
    let raw = unknown.as_raw();
    let vtable = unknown.vtable();
    unsafe { (vtable.AddRef)(raw) };
    let count = unsafe { (vtable.Release)(raw) };
    Ok(count - 1)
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

fn transition(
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
