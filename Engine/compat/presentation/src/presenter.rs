use std::{
    mem::{ManuallyDrop, transmute_copy},
    ptr,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{
            E_INVALIDARG, E_UNEXPECTED, ERROR_INSUFFICIENT_BUFFER, GetLastError, HANDLE, HWND,
            S_OK, WAIT_OBJECT_0, WAIT_TIMEOUT,
        },
        Graphics::{
            Direct3D12::*,
            Dxgi::{
                Common::{DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT, DXGI_SAMPLE_DESC},
                CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_ERROR_UNSUPPORTED,
                DXGI_FEATURE_PRESENT_ALLOW_TEARING, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT,
                DXGI_PRESENT_ALLOW_TEARING, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
                DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING,
                DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, DXGI_SWAP_EFFECT_FLIP_DISCARD,
                DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIFactory4, IDXGIFactory5, IDXGISwapChain3,
            },
        },
        System::Threading::{CreateEventW, WaitForSingleObject},
    },
    core::{BOOL, HRESULT, IUnknown, Interface, Owned},
};

use super::{
    diagnostic::{Diagnostic, Failure, Phase, device_loss},
    window::{Attachment, MAX_EXTENT},
};

pub const DESC_VERSION: u32 = 1;
pub const MIN_BUFFERS: u32 = 2;
pub const MAX_BUFFERS: u32 = 16;
pub const MAX_SYNC_INTERVAL: u32 = 4;
pub const ALLOW_TEARING: u32 = 1;
pub const PREFER_TEARING: u32 = 2;
pub const SIZE_FROM_SOURCE: u32 = 4;
const PRESENTER_FLAGS: u32 = ALLOW_TEARING | PREFER_TEARING | SIZE_FROM_SOURCE;
const FOLLOW_SOURCE: u32 = 0;
pub const CAPTURE: u32 = 1;

const WAIT_LIMIT: Duration = Duration::from_millis(5_000);
const LATENCY_LIMIT_MS: u32 = 1_000;
const OCCLUDED: HRESULT = HRESULT(0x087A_0001);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PresenterDesc {
    pub version: u32,
    pub format: u32,
    pub buffer_count: u32,
    pub sync_interval: u32,
    pub flags: u32,
    pub clear: [f32; 4],
}

const _: () = assert!(size_of::<PresenterDesc>() == 36);

#[repr(u32)]
#[derive(Clone, Copy)]
pub enum Status {
    Presented = 0,
    Skipped = 1,
    Occluded = 2,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PresentResult {
    pub status: u32,
    pub width: u32,
    pub height: u32,
    pub copied_width: u32,
    pub copied_height: u32,
    pub capture_pitch: u32,
    pub frame: u64,
    pub fence: u64,
    pub resized: u32,
    pub reserved: u32,
}

const _: () = assert!(size_of::<PresentResult>() == 48);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Rgba8,
    Bgra8,
    Rgb10a2,
    Rgba16,
}

#[derive(Clone, Copy)]
struct Layout {
    family: Family,
    bytes_per_pixel: u32,
    format: DXGI_FORMAT,
}

fn layout(format: DXGI_FORMAT) -> Option<Layout> {
    let (family, bytes_per_pixel, swap) = match format.0 {
        27..=32 => (Family::Rgba8, 4, 28),
        87 | 90 | 91 => (Family::Bgra8, 4, 87),
        23..=25 => (Family::Rgb10a2, 4, 24),
        9..=14 => (Family::Rgba16, 8, 10),
        _ => return None,
    };
    Some(Layout {
        family,
        bytes_per_pixel,
        format: DXGI_FORMAT(swap),
    })
}

fn swap_format(format: u32) -> bool {
    matches!(format, FOLLOW_SOURCE | 10 | 24 | 28 | 87)
}

struct Slot {
    allocator: ID3D12CommandAllocator,
    fence: u64,
    source: Option<ID3D12Resource>,
}

struct Readback {
    buffer: ID3D12Resource,
    size: u64,
}

pub struct Presenter {
    slots: Vec<Slot>,
    list: ID3D12GraphicsCommandList,
    readback: Option<Readback>,
    buffers: Vec<ID3D12Resource>,
    rtv: ID3D12DescriptorHeap,
    swap_chain: IDXGISwapChain3,
    latency: Owned<HANDLE>,
    fence: ID3D12Fence,
    event: Owned<HANDLE>,
    queue: ID3D12CommandQueue,
    device: ID3D12Device,
    attachment: Attachment,
    rtv_stride: usize,
    layout: Layout,
    follow_source: bool,
    size_from_source: bool,
    swap_flags: DXGI_SWAP_CHAIN_FLAG,
    present_flags: DXGI_PRESENT,
    sync_interval: u32,
    clear: [f32; 4],
    width: u32,
    height: u32,
    submitted: u64,
    frame: u64,
    lost: Option<Failure>,
    last: Option<Failure>,
}

fn same_object(first: &impl Interface, second: &impl Interface) -> bool {
    match (first.cast::<IUnknown>(), second.cast::<IUnknown>()) {
        (Ok(first), Ok(second)) => first.as_raw() == second.as_raw(),
        _ => false,
    }
}

fn removed_reason(device: &ID3D12Device) -> HRESULT {
    match unsafe { device.GetDeviceRemovedReason() } {
        Ok(()) => S_OK,
        Err(error) => error.code(),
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
                pResource: unsafe { transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    }
}

fn subresource(resource: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { transmute_copy(resource) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: 0,
        },
    }
}

fn copies_directly(state: D3D12_RESOURCE_STATES) -> bool {
    state == D3D12_RESOURCE_STATE_COMMON
        || state & D3D12_RESOURCE_STATE_COPY_SOURCE == D3D12_RESOURCE_STATE_COPY_SOURCE
}

impl Presenter {
    pub fn create(
        attachment: Attachment,
        hwnd: HWND,
        device: ID3D12Device,
        queue: ID3D12CommandQueue,
        desc: &PresenterDesc,
    ) -> Result<Self, Failure> {
        let config = |code| Failure::new(Phase::Config, code);
        if desc.version != DESC_VERSION
            || !swap_format(desc.format)
            || !(MIN_BUFFERS..=MAX_BUFFERS).contains(&desc.buffer_count)
            || desc.sync_interval > MAX_SYNC_INTERVAL
            || desc.flags & !PRESENTER_FLAGS != 0
            || desc.flags & (ALLOW_TEARING | PREFER_TEARING) == ALLOW_TEARING | PREFER_TEARING
            || desc.clear.iter().any(|value| !value.is_finite())
        {
            return Err(config(E_INVALIDARG));
        }
        if unsafe { queue.GetDesc() }.Type != D3D12_COMMAND_LIST_TYPE_DIRECT {
            return Err(config(E_INVALIDARG));
        }
        let mut owner: Option<ID3D12Device> = None;
        unsafe { queue.GetDevice(&mut owner) }.map_err(|error| config(error.code()))?;
        if !owner.is_some_and(|owner| same_object(&owner, &device)) {
            return Err(config(E_INVALIDARG));
        }
        let reason = removed_reason(&device);
        if reason.is_err() {
            return Err(Failure {
                phase: Phase::Device,
                code: reason,
                removed: reason,
                lost: true,
            });
        }

        let follow_source = desc.format == FOLLOW_SOURCE;
        let initial = if follow_source { 87 } else { desc.format };
        let Some(layout) = layout(DXGI_FORMAT(initial as i32)) else {
            return Err(config(E_INVALIDARG));
        };
        let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
            .map_err(|error| Failure::new(Phase::Factory, error.code()))?;
        let supported =
            desc.flags & (ALLOW_TEARING | PREFER_TEARING) != 0 && tearing_supported(&factory);
        if desc.flags & ALLOW_TEARING != 0 && !supported {
            return Err(config(DXGI_ERROR_UNSUPPORTED));
        }
        let tearing = supported;
        let mut swap_flags = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
        let mut present_flags = DXGI_PRESENT(0);
        if tearing {
            swap_flags |= DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING;
            if desc.sync_interval == 0 {
                present_flags = DXGI_PRESENT_ALLOW_TEARING;
            }
        }

        let extent = attachment.shared().extent();
        let width = extent.width.max(1);
        let height = extent.height.max(1);
        let chain_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: layout.format,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: desc.buffer_count,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: swap_flags.0 as u32,
        };
        let swap = |error: windows::core::Error| Failure::new(Phase::SwapChain, error.code());
        let swap_chain: IDXGISwapChain3 =
            unsafe { factory.CreateSwapChainForHwnd(&queue, hwnd, &chain_desc, None, None) }
                .and_then(|chain| chain.cast())
                .map_err(swap)?;
        unsafe { factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER) }.map_err(swap)?;
        unsafe { swap_chain.SetMaximumFrameLatency(desc.buffer_count - 1) }.map_err(swap)?;
        let latency = unsafe { Owned::new(swap_chain.GetFrameLatencyWaitableObject()) };
        if latency.is_invalid() {
            return Err(Failure::new(Phase::SwapChain, E_UNEXPECTED));
        }

        let buffers = |error: windows::core::Error| Failure::new(Phase::Buffers, error.code());
        let rtv: ID3D12DescriptorHeap = unsafe {
            device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                NumDescriptors: desc.buffer_count,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                NodeMask: 0,
            })
        }
        .map_err(buffers)?;
        let rtv_stride =
            unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) }
                as usize;

        let record = |error: windows::core::Error| Failure::new(Phase::Record, error.code());
        let slots = (0..desc.buffer_count)
            .map(|_| {
                let allocator =
                    unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT) }
                        .map_err(record)?;
                Ok(Slot {
                    allocator,
                    fence: 0,
                    source: None,
                })
            })
            .collect::<Result<Vec<_>, Failure>>()?;
        let list: ID3D12GraphicsCommandList = unsafe {
            device.CreateCommandList(
                0,
                D3D12_COMMAND_LIST_TYPE_DIRECT,
                &slots[0].allocator,
                None::<&ID3D12PipelineState>,
            )
        }
        .map_err(record)?;
        unsafe { list.Close() }.map_err(record)?;

        let frame = |error: windows::core::Error| Failure::new(Phase::Frame, error.code());
        let fence: ID3D12Fence =
            unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }.map_err(frame)?;
        let event = unsafe { Owned::new(CreateEventW(None, false, false, None).map_err(frame)?) };

        let mut presenter = Self {
            slots,
            list,
            readback: None,
            buffers: Vec::new(),
            rtv,
            swap_chain,
            latency,
            fence,
            event,
            queue,
            device,
            attachment,
            rtv_stride,
            layout,
            follow_source,
            size_from_source: desc.flags & SIZE_FROM_SOURCE != 0,
            swap_flags,
            present_flags,
            sync_interval: desc.sync_interval,
            clear: desc.clear,
            width,
            height,
            submitted: 0,
            frame: 0,
            lost: None,
            last: None,
        };
        presenter.acquire()?;
        Ok(presenter)
    }

    pub fn diagnostic(&self) -> Diagnostic {
        self.last
            .map(|failure| failure.diagnostic(self.frame))
            .unwrap_or_default()
    }

    pub fn reject(&mut self, failure: Failure) -> i32 {
        self.fail(failure).code.0
    }

    fn fail(&mut self, failure: Failure) -> Failure {
        self.last = Some(failure);
        failure
    }

    fn inspect(&mut self, phase: Phase, code: HRESULT) -> Failure {
        let removed = removed_reason(&self.device);
        let lost = removed.is_err() || device_loss(code);
        let failure = Failure {
            phase,
            code,
            removed,
            lost,
        };
        if lost {
            self.lost = Some(failure);
        }
        self.fail(failure)
    }

    fn abandon(&mut self, failure: Failure) -> Failure {
        let failure = Failure {
            lost: true,
            ..failure
        };
        self.lost = Some(failure);
        self.fail(failure)
    }

    fn handle(&self, index: usize) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        let start = unsafe { self.rtv.GetCPUDescriptorHandleForHeapStart() };
        D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: start.ptr + index * self.rtv_stride,
        }
    }

    fn acquire(&mut self) -> Result<(), Failure> {
        self.buffers.clear();
        for index in 0..self.slots.len() {
            let buffer: ID3D12Resource = unsafe { self.swap_chain.GetBuffer(index as u32) }
                .map_err(|error| Failure::new(Phase::Buffers, error.code()))?;
            unsafe {
                self.device
                    .CreateRenderTargetView(&buffer, None, self.handle(index))
            };
            self.buffers.push(buffer);
        }
        Ok(())
    }

    fn wait(&mut self, value: u64, phase: Phase) -> Result<(), Failure> {
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let completed = unsafe { self.fence.GetCompletedValue() };
            if completed == u64::MAX {
                return Err(self.inspect(Phase::Device, removed_reason(&self.device)));
            }
            if completed >= value {
                return Ok(());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(self.inspect(phase, HRESULT::from_win32(WAIT_TIMEOUT.0)));
            }
            if let Err(error) = unsafe { self.fence.SetEventOnCompletion(value, *self.event) } {
                return Err(self.inspect(phase, error.code()));
            }
            let limit = remaining.as_millis().min(u128::from(u32::MAX - 1)) as u32;
            let outcome = unsafe { WaitForSingleObject(*self.event, limit) };
            if outcome != WAIT_OBJECT_0 && outcome != WAIT_TIMEOUT {
                return Err(self.inspect(phase, unsafe { GetLastError() }.to_hresult()));
            }
        }
    }

    pub fn wait_idle(&mut self) -> Result<(), Failure> {
        if self.lost.is_none() {
            self.wait(self.submitted, Phase::Idle)?;
        }
        for slot in &mut self.slots {
            slot.source = None;
        }
        Ok(())
    }

    fn resize(&mut self, width: u32, height: u32, layout: Layout) -> Result<(), Failure> {
        self.wait_idle()
            .map_err(|failure| Failure {
                phase: Phase::Resize,
                ..failure
            })
            .map_err(|failure| self.fail(failure))?;
        self.buffers.clear();
        let resized = unsafe {
            self.swap_chain
                .ResizeBuffers(0, width, height, layout.format, self.swap_flags)
        };
        if let Err(error) = resized {
            let failure = self.inspect(Phase::Resize, error.code());
            if let Err(restore) = self.acquire() {
                return Err(self.abandon(restore));
            }
            return Err(failure);
        }
        self.width = width;
        self.height = height;
        self.layout = layout;
        self.acquire().map_err(|failure| self.abandon(failure))
    }

    fn ensure_readback(&mut self, required: u64) -> Result<(), Failure> {
        if self
            .readback
            .as_ref()
            .is_some_and(|readback| readback.size >= required)
        {
            return Ok(());
        }
        self.readback = None;
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_READBACK,
            ..Default::default()
        };
        let desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Width: required,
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
        let mut buffer: Option<ID3D12Resource> = None;
        let created = unsafe {
            self.device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut buffer,
            )
        };
        match (created, buffer) {
            (Ok(()), Some(buffer)) => {
                self.readback = Some(Readback {
                    buffer,
                    size: required,
                });
                Ok(())
            }
            (Err(error), _) => Err(self.inspect(Phase::Capture, error.code())),
            (Ok(()), None) => Err(self.fail(Failure::new(Phase::Capture, E_UNEXPECTED))),
        }
    }

    fn footprint(&self) -> (D3D12_PLACED_SUBRESOURCE_FOOTPRINT, u64) {
        let desc = unsafe { self.buffers[0].GetDesc() };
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
        (layout, total)
    }

    fn validate_source(&mut self, source: &ID3D12Resource) -> Result<(u32, u32, Layout), Failure> {
        let mut owner: Option<ID3D12Device> = None;
        let owned = unsafe { source.GetDevice(&mut owner) }.is_ok()
            && owner.is_some_and(|owner| same_object(&owner, &self.device));
        let desc = unsafe { source.GetDesc() };
        let source_layout = layout(desc.Format)
            .filter(|layout| self.follow_source || layout.family == self.layout.family);
        let valid = owned
            && desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE2D
            && desc.SampleDesc.Count == 1
            && (1..=u64::from(MAX_EXTENT)).contains(&desc.Width)
            && (1..=MAX_EXTENT).contains(&desc.Height);
        match source_layout {
            Some(layout) if valid => Ok((desc.Width as u32, desc.Height, layout)),
            _ => Err(self.fail(Failure::new(Phase::Source, E_INVALIDARG))),
        }
    }

    pub fn present(
        &mut self,
        source: &ID3D12Resource,
        source_state: D3D12_RESOURCE_STATES,
        capture: Option<&mut [u8]>,
    ) -> Result<PresentResult, Failure> {
        if let Some(lost) = self.lost {
            return Err(lost);
        }
        let reason = removed_reason(&self.device);
        if reason.is_err() {
            return Err(self.inspect(Phase::Device, reason));
        }
        let (source_width, source_height, source_layout) = self.validate_source(source)?;

        let extent = self.attachment.shared().extent();
        if extent.minimized || extent.width == 0 || extent.height == 0 {
            return Ok(PresentResult {
                status: Status::Skipped as u32,
                width: self.width,
                height: self.height,
                frame: self.frame,
                fence: self.submitted,
                ..Default::default()
            });
        }
        let (width, height) = if self.size_from_source {
            (source_width, source_height)
        } else {
            (extent.width, extent.height)
        };
        let layout = if self.follow_source {
            source_layout
        } else {
            self.layout
        };
        let resized =
            (width, height, layout.format) != (self.width, self.height, self.layout.format);
        if resized {
            self.resize(width, height, layout)?;
        }

        let pitch = self.width * self.layout.bytes_per_pixel;
        let required = u64::from(pitch) * u64::from(self.height);
        if let Some(capture) = &capture
            && (capture.len() as u64) < required
        {
            let code = ERROR_INSUFFICIENT_BUFFER.to_hresult();
            return Err(self.fail(Failure::new(Phase::Capture, code)));
        }
        let footprint = match capture {
            Some(_) => {
                let (layout, total) = self.footprint();
                self.ensure_readback(total)?;
                Some(layout)
            }
            None => None,
        };

        let latency = unsafe { WaitForSingleObject(*self.latency, LATENCY_LIMIT_MS) };
        if latency != WAIT_OBJECT_0 && latency != WAIT_TIMEOUT {
            let code = unsafe { GetLastError() }.to_hresult();
            return Err(self.inspect(Phase::Frame, code));
        }
        let index = unsafe { self.swap_chain.GetCurrentBackBufferIndex() } as usize;
        if index >= self.slots.len() {
            return Err(self.abandon(Failure::new(Phase::State, E_UNEXPECTED)));
        }
        self.wait(self.slots[index].fence, Phase::Frame)?;
        self.slots[index].source = None;

        let copied_width = source_width.min(self.width);
        let copied_height = source_height.min(self.height);
        if let Err(error) = self.record(
            index,
            source,
            source_state,
            copied_width,
            copied_height,
            footprint,
        ) {
            return Err(self.inspect(Phase::Record, error.code()));
        }
        let list: ID3D12CommandList = match self.list.cast() {
            Ok(list) => list,
            Err(error) => return Err(self.inspect(Phase::Submit, error.code())),
        };
        unsafe { self.queue.ExecuteCommandLists(&[Some(list)]) };
        let presented = unsafe {
            self.swap_chain
                .Present(self.sync_interval, self.present_flags)
        };
        let fence = self.submitted + 1;
        if let Err(error) = unsafe { self.queue.Signal(&self.fence, fence) } {
            let failure = self.inspect(Phase::Submit, error.code());
            return Err(self.abandon(failure));
        }
        self.submitted = fence;
        self.slots[index].fence = fence;
        self.slots[index].source = Some(source.clone());
        if presented.is_err() {
            return Err(self.inspect(Phase::Present, presented));
        }
        self.frame += 1;

        let mut capture_pitch = 0;
        if let (Some(capture), Some(layout)) = (capture, footprint) {
            self.wait(fence, Phase::Capture)?;
            self.copy_capture(capture, &layout, pitch)?;
            capture_pitch = pitch;
        }
        Ok(PresentResult {
            status: if presented == OCCLUDED {
                Status::Occluded
            } else {
                Status::Presented
            } as u32,
            width: self.width,
            height: self.height,
            copied_width,
            copied_height,
            capture_pitch,
            frame: self.frame,
            fence,
            resized: u32::from(resized),
            reserved: 0,
        })
    }

    fn record(
        &self,
        index: usize,
        source: &ID3D12Resource,
        source_state: D3D12_RESOURCE_STATES,
        width: u32,
        height: u32,
        footprint: Option<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
    ) -> windows::core::Result<()> {
        let slot = &self.slots[index];
        let target = &self.buffers[index];
        let list = &self.list;
        let transition_source = !copies_directly(source_state);
        unsafe {
            slot.allocator.Reset()?;
            list.Reset(&slot.allocator, None::<&ID3D12PipelineState>)?;
            list.ResourceBarrier(&[transition(
                target,
                D3D12_RESOURCE_STATE_PRESENT,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
            )]);
            list.ClearRenderTargetView(self.handle(index), &self.clear, None);
            let mut barriers = vec![transition(
                target,
                D3D12_RESOURCE_STATE_RENDER_TARGET,
                D3D12_RESOURCE_STATE_COPY_DEST,
            )];
            if transition_source {
                barriers.push(transition(
                    source,
                    source_state,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                ));
            }
            list.ResourceBarrier(&barriers);
            let region = D3D12_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: width,
                bottom: height,
                back: 1,
            };
            list.CopyTextureRegion(
                &subresource(target),
                0,
                0,
                0,
                &subresource(source),
                Some(&region),
            );
            let mut barriers = Vec::with_capacity(2);
            if transition_source {
                barriers.push(transition(
                    source,
                    D3D12_RESOURCE_STATE_COPY_SOURCE,
                    source_state,
                ));
            }
            match (footprint, &self.readback) {
                (Some(layout), Some(readback)) => {
                    barriers.push(transition(
                        target,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    ));
                    list.ResourceBarrier(&barriers);
                    let destination = D3D12_TEXTURE_COPY_LOCATION {
                        pResource: transmute_copy(&readback.buffer),
                        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                            PlacedFootprint: layout,
                        },
                    };
                    list.CopyTextureRegion(&destination, 0, 0, 0, &subresource(target), None);
                    list.ResourceBarrier(&[transition(
                        target,
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                        D3D12_RESOURCE_STATE_PRESENT,
                    )]);
                }
                _ => {
                    barriers.push(transition(
                        target,
                        D3D12_RESOURCE_STATE_COPY_DEST,
                        D3D12_RESOURCE_STATE_PRESENT,
                    ));
                    list.ResourceBarrier(&barriers);
                }
            }
            list.Close()
        }
    }

    fn copy_capture(
        &mut self,
        capture: &mut [u8],
        layout: &D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
        pitch: u32,
    ) -> Result<(), Failure> {
        let Some(readback) = &self.readback else {
            return Err(self.fail(Failure::new(Phase::Capture, E_UNEXPECTED)));
        };
        let range = D3D12_RANGE {
            Begin: 0,
            End: readback.size as usize,
        };
        let mut data = ptr::null_mut();
        if let Err(error) = unsafe { readback.buffer.Map(0, Some(&range), Some(&mut data)) } {
            return Err(self.inspect(Phase::Capture, error.code()));
        }
        let base = data.cast::<u8>().wrapping_add(layout.Offset as usize);
        let row_pitch = layout.Footprint.RowPitch as usize;
        let pitch = pitch as usize;
        for (row, destination) in capture
            .chunks_exact_mut(pitch)
            .take(self.height as usize)
            .enumerate()
        {
            let source = base.wrapping_add(row * row_pitch);
            unsafe { ptr::copy_nonoverlapping(source, destination.as_mut_ptr(), pitch) };
        }
        let written = D3D12_RANGE { Begin: 0, End: 0 };
        unsafe { readback.buffer.Unmap(0, Some(&written)) };
        Ok(())
    }
}

fn tearing_supported(factory: &IDXGIFactory4) -> bool {
    let Ok(factory) = factory.cast::<IDXGIFactory5>() else {
        return false;
    };
    let mut allowed = BOOL(0);
    unsafe {
        factory.CheckFeatureSupport(
            DXGI_FEATURE_PRESENT_ALLOW_TEARING,
            (&raw mut allowed).cast(),
            size_of::<BOOL>() as u32,
        )
    }
    .is_ok()
        && allowed.as_bool()
}

impl Drop for Presenter {
    fn drop(&mut self) {
        let _ = self.wait_idle();
    }
}
