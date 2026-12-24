use anyhow::{Context, Result, bail, ensure};
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{self, Common::DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, Owned};

const DEADLINE_MS: u32 = 10_000;
const DIRECT: D3D12_COMMAND_LIST_TYPE = D3D12_COMMAND_LIST_TYPE_DIRECT;

pub struct Gpu {
    pub device: ID3D12Device5,
    pub name: String,
    pub list: ID3D12GraphicsCommandList4,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    fence: ID3D12Fence,
    value: u64,
    event: Owned<HANDLE>,
}

impl Gpu {
    pub fn open(warp: bool) -> Result<Self> {
        unsafe {
            let factory: Dxgi::IDXGIFactory6 =
                Dxgi::CreateDXGIFactory2(Default::default()).context("DXGI factory")?;
            let adapter: Dxgi::IDXGIAdapter1 = if warp {
                factory.EnumWarpAdapter()
            } else {
                factory.EnumAdapterByGpuPreference(0, Dxgi::DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            }
            .context("DXGI adapter")?;
            let desc = adapter.GetDesc1().context("adapter description")?;
            let software = desc.Flags & Dxgi::DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            ensure!(software == warp, "adapter type does not match the request");
            let end = desc
                .Description
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..end]);
            let mut device: Option<ID3D12Device5> = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device)
                .with_context(|| format!("D3D12 device on {name}"))?;
            let device = device.context("null device")?;
            let queue: ID3D12CommandQueue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: DIRECT,
                    ..Default::default()
                })
                .context("queue")?;
            let allocator: ID3D12CommandAllocator =
                device.CreateCommandAllocator(DIRECT).context("allocator")?;
            let list: ID3D12GraphicsCommandList4 = device
                .CreateCommandList(0, DIRECT, &allocator, None)
                .context("command list")?;
            let fence: ID3D12Fence = device
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .context("fence")?;
            let event = Owned::new(CreateEventW(None, false, false, None).context("event")?);
            Ok(Self {
                device,
                name,
                list,
                queue,
                allocator,
                fence,
                value: 0,
                event,
            })
        }
    }

    pub fn buffer(&self, heap: D3D12_HEAP_TYPE, size: u64) -> Result<ID3D12Resource> {
        let (state, flags) = match heap {
            D3D12_HEAP_TYPE_UPLOAD => (D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_FLAG_NONE),
            D3D12_HEAP_TYPE_READBACK => (D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_FLAG_NONE),
            D3D12_HEAP_TYPE_DEFAULT => (
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            ),
            _ => bail!("unsupported heap"),
        };
        let properties = D3D12_HEAP_PROPERTIES {
            Type: heap,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: size,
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
        };
        let mut resource: Option<ID3D12Resource> = None;
        unsafe {
            self.device.CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                state,
                None,
                &mut resource,
            )
        }
        .context("buffer")?;
        resource.context("null buffer")
    }

    pub fn submit(&mut self) -> Result<u64> {
        unsafe {
            self.list.Close().context("close")?;
            self.queue.ExecuteCommandLists(&[Some(self.list.cast()?)]);
            self.value += 1;
            self.queue
                .Signal(&self.fence, self.value)
                .context("signal")?;
        }
        Ok(self.value)
    }

    pub fn wait(&mut self, value: u64) -> Result<()> {
        unsafe {
            if self.fence.GetCompletedValue() < value {
                self.fence
                    .SetEventOnCompletion(value, *self.event)
                    .context("fence event")?;
                ensure!(
                    WaitForSingleObject(*self.event, DEADLINE_MS) == WAIT_OBJECT_0,
                    "fence {value} timed out"
                );
            }
            ensure!(self.fence.GetCompletedValue() != u64::MAX, "device removed");
            self.allocator.Reset().context("allocator reset")?;
            self.list
                .Reset(&self.allocator, None)
                .context("list reset")?;
        }
        Ok(())
    }

    pub fn run(&mut self) -> Result<()> {
        let value = self.submit()?;
        self.wait(value)
    }
}

pub fn address(resource: &ID3D12Resource) -> u64 {
    unsafe { resource.GetGPUVirtualAddress() }
}

pub fn write(resource: &ID3D12Resource, offset: usize, bytes: &[u8]) -> Result<()> {
    let mut data = std::ptr::null_mut();
    unsafe {
        resource
            .Map(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }), Some(&mut data))
            .context("map")?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast::<u8>().add(offset), bytes.len());
        resource.Unmap(
            0,
            Some(&D3D12_RANGE {
                Begin: offset,
                End: offset + bytes.len(),
            }),
        );
    }
    Ok(())
}

pub fn read(resource: &ID3D12Resource, length: usize) -> Result<Vec<u8>> {
    let mut data = std::ptr::null_mut();
    let mut bytes = vec![0; length];
    unsafe {
        resource
            .Map(
                0,
                Some(&D3D12_RANGE {
                    Begin: 0,
                    End: length,
                }),
                Some(&mut data),
            )
            .context("map")?;
        std::ptr::copy_nonoverlapping(data.cast::<u8>(), bytes.as_mut_ptr(), length);
        resource.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
    }
    Ok(bytes)
}

pub fn transition(
    list: &ID3D12GraphicsCommandList4,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(resource.clone())),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    unsafe {
        list.ResourceBarrier(std::slice::from_ref(&barrier));
        let transition = ManuallyDrop::into_inner(barrier.Anonymous.Transition);
        drop(ManuallyDrop::into_inner(transition.pResource));
    }
}
