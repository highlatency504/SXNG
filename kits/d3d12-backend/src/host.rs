mod compute;

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::Foundation::{HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{self, Common::DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, Owned};

const DEADLINE_MS: u32 = 5000;
const DIRECT: D3D12_COMMAND_LIST_TYPE = D3D12_COMMAND_LIST_TYPE_DIRECT;

#[derive(Clone, Copy)]
pub enum Adapter {
    Hardware,
    Warp,
}

pub struct Sample {
    pub elapsed: Duration,
    pub completed: u64,
}

pub struct Session {
    name: String,
    capacity: usize,
    upload: ID3D12Resource,
    readback: ID3D12Resource,
    commands: Commands,
}

impl Session {
    pub fn open(selection: Adapter, words: usize) -> Result<Self> {
        let bytes = words
            .checked_mul(size_of::<u32>())
            .context("buffer length overflow")?;
        ensure!(bytes != 0, "empty buffer");
        let (device, name) = open_device(selection)?;
        let upload = buffer(&device, bytes, D3D12_HEAP_TYPE_UPLOAD).context("upload heap")?;
        let readback = buffer(&device, bytes, D3D12_HEAP_TYPE_READBACK).context("readback heap")?;
        let commands = Commands::new(device)?;
        Ok(Self {
            name,
            capacity: words,
            upload,
            readback,
            commands,
        })
    }

    pub fn adapter_name(&self) -> &str {
        &self.name
    }

    pub fn copy(&mut self, input: &[u32], output: &mut [u32]) -> Result<Sample> {
        let bytes = self.stage(input, output)?;
        let sample = self.commands.submit(|list| unsafe {
            list.CopyBufferRegion(&self.readback, 0, &self.upload, 0, bytes);
        })?;
        read(&self.readback, output)?;
        Ok(sample)
    }

    fn stage(&self, input: &[u32], output: &mut [u32]) -> Result<u64> {
        ensure!(!self.commands.failed, "session closed after submit failure");
        ensure!(
            !input.is_empty() && input.len() <= self.capacity,
            "copy outside buffer"
        );
        ensure!(input.len() == output.len(), "copy length mismatch");
        write(&self.upload, input)?;
        Ok(size_of_val(input) as u64)
    }

    pub fn probe_timeout(&self) -> Result<()> {
        let fence = Completion::new(&self.commands.device)?;
        unsafe {
            fence
                .fence
                .SetEventOnCompletion(1, *fence.event)
                .context("timeout probe arm")?;
            let first = fence.wait(0);
            fence.fence.Signal(1).context("timeout probe release")?;
            ensure!(!first?, "unsignaled fence did not time out");
            ensure!(
                fence.wait(DEADLINE_MS)? && fence.completed()? == 1,
                "timeout probe recovery"
            );
        }
        Ok(())
    }
}

fn open_device(selection: Adapter) -> Result<(ID3D12Device5, String)> {
    unsafe {
        let factory: Dxgi::IDXGIFactory6 =
            Dxgi::CreateDXGIFactory2(Default::default()).context("DXGI factory")?;
        let adapter: Dxgi::IDXGIAdapter1 = match selection {
            Adapter::Hardware => {
                factory.EnumAdapterByGpuPreference(0, Dxgi::DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            }
            Adapter::Warp => factory.EnumWarpAdapter(),
        }
        .context("DXGI adapter")?;
        let desc = adapter.GetDesc1().context("DXGI adapter description")?;
        let software = desc.Flags & Dxgi::DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
        ensure!(
            software == matches!(selection, Adapter::Warp),
            "adapter type mismatch"
        );
        let end = desc
            .Description
            .iter()
            .position(|&x| x == 0)
            .unwrap_or(desc.Description.len());
        let name = String::from_utf16_lossy(&desc.Description[..end]);
        let mut device = None;
        D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device)
            .with_context(|| format!("D3D12 FL12_0 device on {name}"))?;
        Ok((device.context("null D3D12 device")?, name))
    }
}

fn buffer(device: &ID3D12Device, bytes: usize, heap: D3D12_HEAP_TYPE) -> Result<ID3D12Resource> {
    let properties = D3D12_HEAP_PROPERTIES {
        Type: heap,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
        ..Default::default()
    };
    let (state, flags) = match heap {
        D3D12_HEAP_TYPE_UPLOAD => (D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_FLAG_NONE),
        D3D12_HEAP_TYPE_READBACK => (D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_FLAG_NONE),
        D3D12_HEAP_TYPE_DEFAULT => (
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ),
        _ => bail!("unsupported heap"),
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes as u64,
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
    let mut resource = None;
    unsafe {
        device
            .CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                state,
                None,
                &mut resource,
            )
            .context("create buffer")?;
    }
    resource.context("null D3D12 resource")
}

fn write(upload: &ID3D12Resource, input: &[u32]) -> Result<()> {
    let range = D3D12_RANGE {
        Begin: 0,
        End: size_of_val(input),
    };
    let mut ptr = std::ptr::null_mut();
    unsafe {
        upload
            .Map(0, Some(&D3D12_RANGE::default()), Some(&mut ptr))
            .context("map upload")?;
        if ptr.is_null() {
            upload.Unmap(0, Some(&D3D12_RANGE::default()));
            bail!("null upload map");
        }
        std::ptr::copy_nonoverlapping(input.as_ptr().cast::<u8>(), ptr.cast(), range.End);
        upload.Unmap(0, Some(&range));
    }
    Ok(())
}

fn read(readback: &ID3D12Resource, output: &mut [u32]) -> Result<()> {
    let range = D3D12_RANGE {
        Begin: 0,
        End: size_of_val(output),
    };
    let mut ptr = std::ptr::null_mut();
    unsafe {
        readback
            .Map(0, Some(&range), Some(&mut ptr))
            .context("map readback")?;
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(ptr.cast::<u8>(), output.as_mut_ptr().cast(), range.End);
        }
        readback.Unmap(0, Some(&D3D12_RANGE::default()));
    }
    ensure!(!ptr.is_null(), "null readback map");
    Ok(())
}

struct Completion {
    fence: ID3D12Fence,
    event: Owned<HANDLE>,
}

impl Completion {
    fn new(device: &ID3D12Device) -> Result<Self> {
        unsafe {
            let fence = device
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .context("create fence")?;
            let event = Owned::new(CreateEventW(None, false, false, None).context("create event")?);
            Ok(Self { fence, event })
        }
    }

    fn completed(&self) -> Result<u64> {
        let value = unsafe { self.fence.GetCompletedValue() };
        ensure!(value != u64::MAX, "D3D12 device removed");
        Ok(value)
    }

    fn wait(&self, timeout_ms: u32) -> Result<bool> {
        match unsafe { WaitForSingleObject(*self.event, timeout_ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            WAIT_FAILED => Err(windows::core::Error::from_thread()).context("wait on fence"),
            other => bail!("unexpected fence wait {other:?}"),
        }
    }

    fn finish(&self, queue: &ID3D12CommandQueue, target: u64) -> Result<u64> {
        unsafe {
            queue.Signal(&self.fence, target).context("queue signal")?;
            if self.completed()? < target {
                self.fence
                    .SetEventOnCompletion(target, *self.event)
                    .context("arm fence")?;
                ensure!(
                    self.wait(DEADLINE_MS)?,
                    "timeout waiting for fence {target} after {DEADLINE_MS} ms"
                );
            }
        }
        let completed = self.completed()?;
        ensure!(completed == target, "fence {completed}, expected {target}");
        Ok(completed)
    }
}

struct Commands {
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    batch: [Option<ID3D12CommandList>; 1],
    completion: Completion,
    serial: u64,
    failed: bool,
    device: ID3D12Device5,
}

impl Commands {
    fn new(device: ID3D12Device5) -> Result<Self> {
        unsafe {
            let queue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: DIRECT,
                    ..Default::default()
                })
                .context("create direct queue")?;
            let allocator: ID3D12CommandAllocator = device
                .CreateCommandAllocator(DIRECT)
                .context("create allocator")?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, DIRECT, &allocator, None)
                .context("create list")?;
            list.Close().context("close empty list")?;
            let batch = [Some(list.cast().context("command list interface")?)];
            let completion = Completion::new(&device)?;
            Ok(Self {
                queue,
                allocator,
                list,
                batch,
                completion,
                serial: 0,
                failed: false,
                device,
            })
        }
    }

    fn submit(&mut self, record: impl FnOnce(&ID3D12GraphicsCommandList)) -> Result<Sample> {
        ensure!(
            !self.failed && self.serial < u64::MAX - 1,
            "queue unavailable"
        );
        let target = self.serial + 1;
        self.failed = true;
        let start = Instant::now();
        unsafe {
            self.allocator.Reset().context("allocator reset")?;
            self.list
                .Reset(&self.allocator, None)
                .context("list reset")?;
            record(&self.list);
            self.list.Close().context("close list")?;
            self.queue.ExecuteCommandLists(&self.batch);
        }
        let result = self.completion.finish(&self.queue, target);
        let elapsed = start.elapsed();
        match result {
            Ok(completed) => {
                self.serial = completed;
                self.failed = false;
                Ok(Sample { elapsed, completed })
            }
            Err(error) => {
                unsafe { self.device.RemoveDevice() };
                Err(error).context("retire D3D12 device after incomplete submission")
            }
        }
    }
}
