use crate::{
    Error,
    capability::{Feature, Support},
};
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

const THREADS: u32 = 64;
const SOURCE: &str = r#"
#define ROOT "RootConstants(num32BitConstants = 4, b0), SRV(t0), SRV(t1), UAV(u0)"

cbuffer Rewrite : register(b0)
{
    uint count;
    uint entries;
    uint inactive_low;
    uint inactive_high;
};

StructuredBuffer<uint4> table : register(t0);
StructuredBuffer<uint4> source : register(t1);
RWStructuredBuffer<uint4> destination : register(u0);

bool less(uint2 a, uint2 b)
{
    return a.y < b.y || (a.y == b.y && a.x < b.x);
}

[RootSignature(ROOT)]
[numthreads(64, 1, 1)]
void main(uint3 thread : SV_DispatchThreadID)
{
    uint index = thread.x;
    if (index >= count)
    {
        return;
    }
    uint base = index * 4;
    destination[base] = source[base];
    destination[base + 1] = source[base + 1];
    destination[base + 2] = source[base + 2];
    uint4 tail = source[base + 3];
    uint2 guest = tail.zw;
    if (guest.x != 0 || guest.y != 0)
    {
        uint low = 0;
        uint high = entries;
        while (low < high)
        {
            uint middle = (low + high) / 2;
            if (less(table[middle].xy, guest))
            {
                low = middle + 1;
            }
            else
            {
                high = middle;
            }
        }
        if (low < entries && all(table[low].xy == guest))
        {
            tail.zw = table[low].zw;
        }
        else
        {
            tail.x &= 0x00ffffff;
            tail.zw = uint2(inactive_low, inactive_high);
        }
    }
    destination[base + 3] = tail;
}
"#;

pub struct Rewriter {
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
}

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rewrite {
    pub table: u64,
    pub entries: u32,
    pub source: u64,
    pub destination: u64,
    pub count: u32,
    pub inactive: u64,
}

impl Rewriter {
    pub fn new(device: &ID3D12Device5, support: &Support) -> Result<Self, Error> {
        support.require(Feature::Structures)?;
        let mut code: Option<ID3DBlob> = None;
        let mut errors: Option<ID3DBlob> = None;
        unsafe {
            D3DCompile(
                SOURCE.as_ptr().cast(),
                SOURCE.len(),
                s!("sxng-instance-rewrite.hlsl"),
                None,
                None,
                s!("main"),
                s!("cs_5_1"),
                0,
                0,
                &mut code,
                Some(&mut errors),
            )
        }
        .map_err(|error| Error::Host(error.code().0))?;
        let code = code.ok_or(Error::Invalid("instance rewrite shader"))?;
        let bytes = blob_bytes(&code);
        let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, bytes) }
            .map_err(|error| Error::Host(error.code().0))?;
        let desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
            pRootSignature: ManuallyDrop::new(Some(root.clone())),
            CS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: bytes.as_ptr().cast(),
                BytecodeLength: bytes.len(),
            },
            ..Default::default()
        };
        let pipeline = unsafe { device.CreateComputePipelineState(&desc) };
        drop(ManuallyDrop::into_inner(desc.pRootSignature));
        let pipeline = pipeline.map_err(|error| Error::Host(error.code().0))?;
        Ok(Self { root, pipeline })
    }

    pub fn record(&self, list: &ID3D12GraphicsCommandList4, rewrite: Rewrite) -> Result<(), Error> {
        if rewrite.count == 0 {
            return Ok(());
        }
        if rewrite.source == 0
            || rewrite.destination == 0
            || (rewrite.entries > 0 && rewrite.table == 0)
        {
            return Err(Error::Invalid("instance rewrite buffer address"));
        }
        if !rewrite.source.is_multiple_of(16) || !rewrite.destination.is_multiple_of(16) {
            return Err(Error::Misaligned {
                field: "instance descriptions",
                alignment: 16,
            });
        }
        let constants = [
            rewrite.count,
            rewrite.entries,
            rewrite.inactive as u32,
            (rewrite.inactive >> 32) as u32,
        ];
        let table = if rewrite.entries == 0 {
            rewrite.source
        } else {
            rewrite.table
        };
        unsafe {
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRoot32BitConstants(0, 4, constants.as_ptr().cast(), 0);
            list.SetComputeRootShaderResourceView(1, table);
            list.SetComputeRootShaderResourceView(2, rewrite.source);
            list.SetComputeRootUnorderedAccessView(3, rewrite.destination);
            list.Dispatch(rewrite.count.div_ceil(THREADS), 1, 1);
            list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                Anonymous: D3D12_RESOURCE_BARRIER_0 {
                    UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                        pResource: ManuallyDrop::new(None),
                    }),
                },
            }]);
        }
        Ok(())
    }
}

pub fn table_bytes(table: &[[u64; 2]]) -> Vec<u8> {
    table
        .iter()
        .flat_map(|[guest, host]| {
            [
                *guest as u32,
                (*guest >> 32) as u32,
                *host as u32,
                (*host >> 32) as u32,
            ]
            .into_iter()
            .flat_map(u32::to_le_bytes)
        })
        .collect()
}
