mod assets;
mod draw;

use std::fmt;
use std::mem::ManuallyDrop;

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::{D3D_FEATURE_LEVEL_12_0, ID3DBlob};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::{self, Common::DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{Interface, Owned};

use shader_translator::interface::{SAMPLER_SPACE, USER_DATA_SPACE, VIEW_SPACE};

use assets::Assets;
pub use assets::{
    CONSTANT_INPUT, RAW_INPUT, RAW_OUTPUT, STRIDE, STRUCTURED_INPUT, STRUCTURED_OUTPUT,
    TYPED_OUTPUT, shadow, texel,
};
pub use draw::{Draw, Frame, SIZE};

const DEADLINE_MS: u32 = 10_000;
const CONSTANT_BYTES: usize = 256;
const USER_DATA: usize = 5;

#[derive(Clone, Copy)]
pub enum Adapter {
    Hardware,
    Warp,
}

#[derive(Clone, Copy, Default)]
pub struct Capabilities {
    pub shader_model: i32,
    pub lanes: [u32; 2],
    pub native_half: bool,
    pub wide_integers: bool,
    pub doubles: bool,
}

impl fmt::Display for Capabilities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "shader model {:x}, lanes {}-{}, 16-bit {}, 64-bit integers {}, doubles {}",
            self.shader_model,
            self.lanes[0],
            self.lanes[1],
            self.native_half,
            self.wide_integers,
            self.doubles
        )
    }
}

#[derive(Clone, Copy, Default)]
pub struct Dispatch<'a> {
    pub shader: &'a [u8],
    pub constants: &'a [u32],
    pub input: &'a [u32],
    pub output: usize,
    pub groups: u32,
}

pub struct Device {
    pub adapter: Adapter,
    pub name: String,
    pub capabilities: Capabilities,
    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence: ID3D12Fence,
    event: Owned<HANDLE>,
    submitted: u64,
    root: ID3D12RootSignature,
    assets: Assets,
}

impl Device {
    pub fn open(selection: Adapter) -> Result<Self> {
        unsafe {
            let factory: Dxgi::IDXGIFactory6 =
                Dxgi::CreateDXGIFactory2(Default::default()).context("DXGI factory")?;
            let adapter: Dxgi::IDXGIAdapter1 = match selection {
                Adapter::Hardware => factory
                    .EnumAdapterByGpuPreference(0, Dxgi::DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE),
                Adapter::Warp => factory.EnumWarpAdapter(),
            }
            .context("DXGI adapter")?;
            let description = adapter.GetDesc1().context("adapter description")?;
            let software = description.Flags & Dxgi::DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            ensure!(
                software == matches!(selection, Adapter::Warp),
                "adapter type mismatch"
            );
            let name = String::from_utf16_lossy(&description.Description);
            let mut device = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device)
                .context("D3D12 device")?;
            let device: ID3D12Device = device.context("null D3D12 device")?;
            let capabilities = capabilities(&device)?;
            let direct = D3D12_COMMAND_LIST_TYPE_DIRECT;
            let queue = device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: direct,
                    ..Default::default()
                })
                .context("queue")?;
            let allocator: ID3D12CommandAllocator =
                device.CreateCommandAllocator(direct).context("allocator")?;
            let list: ID3D12GraphicsCommandList = device
                .CreateCommandList(0, direct, &allocator, None)
                .context("command list")?;
            list.Close().context("close command list")?;
            let fence = device
                .CreateFence(0, D3D12_FENCE_FLAG_NONE)
                .context("fence")?;
            let event = Owned::new(CreateEventW(None, false, false, None).context("event")?);
            let root = root_signature(&device)?;
            let assets = Assets::new(&device)?;
            let mut device = Self {
                adapter: selection,
                name: name.trim_end_matches('\0').to_owned(),
                capabilities,
                device,
                queue,
                allocator,
                list,
                fence,
                event,
                submitted: 0,
                root,
                assets,
            };
            device.submit(|this, list| this.assets.upload(list))?;
            Ok(device)
        }
    }

    pub fn dispatch(&mut self, dispatch: &Dispatch) -> Result<Vec<u32>> {
        let pipeline: ID3D12PipelineState = unsafe {
            self.device
                .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: borrow(&self.root),
                    CS: bytecode(dispatch.shader),
                    ..Default::default()
                })
        }
        .context("compute pipeline")?;
        let buffers = self.buffers(dispatch.constants, dispatch.input, dispatch.output)?;
        self.assets.bind(
            &self.device,
            &buffers,
            dispatch.input.len(),
            dispatch.output,
        );
        self.submit(|this, list| unsafe {
            list.SetPipelineState(&pipeline);
            list.SetDescriptorHeaps(&this.assets.heaps());
            list.SetComputeRootSignature(&this.root);
            list.SetComputeRootDescriptorTable(3, this.assets.table());
            list.SetComputeRootConstantBufferView(0, buffers.constants.GetGPUVirtualAddress());
            list.SetComputeRootShaderResourceView(1, buffers.input.GetGPUVirtualAddress());
            list.SetComputeRootUnorderedAccessView(2, buffers.output.GetGPUVirtualAddress());
            list.SetComputeRoot32BitConstants(
                4,
                USER_DATA as u32,
                buffers.user_data.as_ptr().cast(),
                0,
            );
            list.SetComputeRootConstantBufferView(5, buffers.input.GetGPUVirtualAddress());
            list.SetComputeRootShaderResourceView(6, buffers.input.GetGPUVirtualAddress());
            list.SetComputeRootUnorderedAccessView(7, buffers.output.GetGPUVirtualAddress());
            list.Dispatch(dispatch.groups, 1, 1);
            buffers.collect(list);
        })?;
        read(&buffers.readback, dispatch.output)
    }

    fn buffers(&self, constants: &[u32], input: &[u32], output: usize) -> Result<Buffers> {
        let mut padded = constants.to_vec();
        padded.resize(CONSTANT_BYTES / 4, 0);
        let user_data = std::array::from_fn(|index| padded[index]);
        let mut source = input.to_vec();
        source.resize(input.len().max(CONSTANT_BYTES / 4), 0);
        let bytes = output.max(4) * 4;
        let device = &self.device;
        Ok(Buffers {
            constants: upload(device, &padded)?,
            user_data,
            input: upload(device, &source)?,
            output: buffer(device, bytes, D3D12_HEAP_TYPE_DEFAULT)?,
            readback: buffer(device, bytes, D3D12_HEAP_TYPE_READBACK)?,
        })
    }

    fn submit(&mut self, record: impl FnOnce(&Self, &ID3D12GraphicsCommandList)) -> Result<()> {
        self.submitted += 1;
        unsafe {
            self.allocator.Reset().context("reset allocator")?;
            self.list
                .Reset(&self.allocator, None)
                .context("reset command list")?;
            record(self, &self.list);
            self.list.Close().context("record command list")?;
            self.queue
                .ExecuteCommandLists(&[Some(self.list.cast().context("command list")?)]);
            let target = self.submitted;
            self.queue
                .Signal(&self.fence, target)
                .context("signal fence")?;
            if self.fence.GetCompletedValue() < target {
                self.fence
                    .SetEventOnCompletion(target, *self.event)
                    .context("arm fence")?;
                ensure!(
                    WaitForSingleObject(*self.event, DEADLINE_MS) == WAIT_OBJECT_0,
                    "GPU deadline exceeded"
                );
            }
            if self.fence.GetCompletedValue() == u64::MAX {
                bail!(
                    "device removed: {:?}",
                    self.device.GetDeviceRemovedReason().err()
                );
            }
        }
        Ok(())
    }
}

fn buffer(device: &ID3D12Device, bytes: usize, heap: D3D12_HEAP_TYPE) -> Result<ID3D12Resource> {
    let (state, flags) = match heap {
        D3D12_HEAP_TYPE_UPLOAD => (D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_FLAG_NONE),
        D3D12_HEAP_TYPE_READBACK => (D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_FLAG_NONE),
        _ => (
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ),
    };
    let description = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: SINGLE_SAMPLE,
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    committed(device, heap, &description, state, None)
}

fn upload(device: &ID3D12Device, words: &[u32]) -> Result<ID3D12Resource> {
    let buffer = buffer(device, size_of_val(words), D3D12_HEAP_TYPE_UPLOAD)?;
    let mut target = std::ptr::null_mut();
    unsafe {
        buffer
            .Map(0, Some(&D3D12_RANGE::default()), Some(&mut target))
            .context("map upload")?;
        ensure!(!target.is_null(), "null upload map");
        std::ptr::copy_nonoverlapping(words.as_ptr(), target.cast(), words.len());
        buffer.Unmap(0, None);
    }
    Ok(buffer)
}

struct Buffers {
    constants: ID3D12Resource,
    user_data: [u32; USER_DATA],
    input: ID3D12Resource,
    output: ID3D12Resource,
    readback: ID3D12Resource,
}

impl Buffers {
    fn collect(&self, list: &ID3D12GraphicsCommandList) {
        transition(
            list,
            &self.output,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        );
        unsafe { list.CopyResource(&self.readback, &self.output) };
    }
}

fn read(buffer: &ID3D12Resource, count: usize) -> Result<Vec<u32>> {
    let mut words = vec![0; count];
    let mut source = std::ptr::null_mut();
    unsafe {
        buffer
            .Map(0, None, Some(&mut source))
            .context("map readback")?;
        ensure!(!source.is_null(), "null readback map");
        std::ptr::copy_nonoverlapping(source.cast(), words.as_mut_ptr(), count);
        buffer.Unmap(0, Some(&D3D12_RANGE::default()));
    }
    Ok(words)
}

const SINGLE_SAMPLE: DXGI_SAMPLE_DESC = DXGI_SAMPLE_DESC {
    Count: 1,
    Quality: 0,
};

fn borrow<T: Interface>(object: &T) -> ManuallyDrop<Option<T>> {
    unsafe { std::mem::transmute_copy(object) }
}

fn bytecode(shader: &[u8]) -> D3D12_SHADER_BYTECODE {
    D3D12_SHADER_BYTECODE {
        pShaderBytecode: shader.as_ptr().cast(),
        BytecodeLength: shader.len(),
    }
}

fn committed(
    device: &ID3D12Device,
    heap: D3D12_HEAP_TYPE,
    description: &D3D12_RESOURCE_DESC,
    state: D3D12_RESOURCE_STATES,
    clear: Option<&D3D12_CLEAR_VALUE>,
) -> Result<ID3D12Resource> {
    let properties = D3D12_HEAP_PROPERTIES {
        Type: heap,
        ..Default::default()
    };
    let mut resource = None;
    unsafe {
        device
            .CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                description,
                state,
                clear.map(std::ptr::from_ref),
                &mut resource,
            )
            .context("committed resource")?;
    }
    resource.context("null resource")
}

fn transition(
    list: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: borrow(resource),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    unsafe { list.ResourceBarrier(&[barrier]) };
}

fn feature<T: Default>(device: &ID3D12Device, feature: D3D12_FEATURE, mut data: T) -> Result<T> {
    unsafe {
        device
            .CheckFeatureSupport(feature, (&raw mut data).cast(), size_of::<T>() as u32)
            .with_context(|| format!("{feature:?}"))?;
    }
    Ok(data)
}

fn capabilities(device: &ID3D12Device) -> Result<Capabilities> {
    let model = feature(
        device,
        D3D12_FEATURE_SHADER_MODEL,
        D3D12_FEATURE_DATA_SHADER_MODEL {
            HighestShaderModel: D3D_SHADER_MODEL_6_6,
        },
    )?;
    ensure!(
        model.HighestShaderModel.0 >= D3D_SHADER_MODEL_6_6.0,
        "shader model 6.6 is required"
    );
    let basic: D3D12_FEATURE_DATA_D3D12_OPTIONS =
        feature(device, D3D12_FEATURE_D3D12_OPTIONS, Default::default())?;
    let waves: D3D12_FEATURE_DATA_D3D12_OPTIONS1 =
        feature(device, D3D12_FEATURE_D3D12_OPTIONS1, Default::default())?;
    let half: D3D12_FEATURE_DATA_D3D12_OPTIONS4 =
        feature(device, D3D12_FEATURE_D3D12_OPTIONS4, Default::default())?;
    ensure!(waves.WaveOps.as_bool(), "wave operations are required");
    Ok(Capabilities {
        shader_model: model.HighestShaderModel.0,
        lanes: [waves.WaveLaneCountMin, waves.WaveLaneCountMax],
        native_half: half.Native16BitShaderOpsSupported.as_bool(),
        wide_integers: waves.Int64ShaderOps.as_bool(),
        doubles: basic.DoublePrecisionFloatShaderOps.as_bool(),
    })
}

fn root_signature(device: &ID3D12Device) -> Result<ID3D12RootSignature> {
    let view = |ty, space| D3D12_ROOT_PARAMETER {
        ParameterType: ty,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Descriptor: D3D12_ROOT_DESCRIPTOR {
                RegisterSpace: space,
                ..Default::default()
            },
        },
    };
    let range = |ty, count, offset| D3D12_DESCRIPTOR_RANGE {
        RangeType: ty,
        NumDescriptors: count,
        BaseShaderRegister: 1,
        RegisterSpace: 0,
        OffsetInDescriptorsFromTableStart: offset,
    };
    let ranges = [
        range(D3D12_DESCRIPTOR_RANGE_TYPE_SRV, assets::READABLE, 0),
        range(
            D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            assets::WRITABLE,
            assets::READABLE,
        ),
    ];
    let table = D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                NumDescriptorRanges: ranges.len() as u32,
                pDescriptorRanges: ranges.as_ptr(),
            },
        },
    };
    let user_data = D3D12_ROOT_PARAMETER {
        ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        Anonymous: D3D12_ROOT_PARAMETER_0 {
            Constants: D3D12_ROOT_CONSTANTS {
                RegisterSpace: USER_DATA_SPACE,
                Num32BitValues: USER_DATA as u32,
                ..Default::default()
            },
        },
    };
    let parameters = [
        view(D3D12_ROOT_PARAMETER_TYPE_CBV, 0),
        view(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
        view(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
        table,
        user_data,
        view(D3D12_ROOT_PARAMETER_TYPE_CBV, VIEW_SPACE),
        view(D3D12_ROOT_PARAMETER_TYPE_SRV, VIEW_SPACE),
        view(D3D12_ROOT_PARAMETER_TYPE_UAV, VIEW_SPACE),
    ];
    let sampler = |space, register, filter| D3D12_STATIC_SAMPLER_DESC {
        Filter: filter,
        AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
        ComparisonFunc: D3D12_COMPARISON_FUNC_LESS_EQUAL,
        MaxLOD: D3D12_FLOAT32_MAX,
        ShaderRegister: register,
        RegisterSpace: space,
        ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        ..Default::default()
    };
    let samplers = [
        sampler(0, 0, D3D12_FILTER_MIN_MAG_MIP_POINT),
        sampler(0, 1, D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT),
        sampler(0, 2, D3D12_FILTER_COMPARISON_MIN_MAG_MIP_POINT),
        sampler(SAMPLER_SPACE, 0, D3D12_FILTER_COMPARISON_MIN_MAG_MIP_POINT),
        sampler(SAMPLER_SPACE, 1, D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT),
    ];
    let description = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: parameters.len() as u32,
        pParameters: parameters.as_ptr(),
        NumStaticSamplers: samplers.len() as u32,
        pStaticSamplers: samplers.as_ptr(),
        Flags: D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED
            | D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED,
    };
    let mut blob: Option<ID3DBlob> = None;
    unsafe {
        D3D12SerializeRootSignature(
            &description,
            D3D_ROOT_SIGNATURE_VERSION_1_0,
            &mut blob,
            None,
        )
        .context("serialize root signature")?;
        let blob = blob.context("null root signature")?;
        let bytes =
            std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize());
        device
            .CreateRootSignature(0, bytes)
            .context("root signature")
    }
}
