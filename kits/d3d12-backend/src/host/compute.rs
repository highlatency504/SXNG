use std::mem::ManuallyDrop;

use super::*;
use crate::shader::Kernel;

impl Session {
    pub fn dispatch(
        &mut self,
        kernel: &Kernel,
        input: &[u32],
        output: &mut [u32],
    ) -> Result<Sample> {
        let groups = input.len() / Kernel::WIDTH;
        ensure!(
            input.len().is_multiple_of(Kernel::WIDTH)
                && (1..=D3D12_CS_DISPATCH_MAX_THREAD_GROUPS_PER_DIMENSION as usize)
                    .contains(&groups),
            "invalid compute group count"
        );
        let bytes = self.stage(input, output)?;
        let device = &self.commands.device;
        let storage =
            buffer(device, bytes as usize, D3D12_HEAP_TYPE_DEFAULT).context("compute UAV")?;
        let code = kernel.bytecode();
        let root: ID3D12RootSignature =
            unsafe { device.CreateRootSignature(0, code) }.context("compute root signature")?;
        let pipeline: ID3D12PipelineState = unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: code.as_ptr().cast(),
                    BytecodeLength: code.len(),
                },
                ..Default::default()
            })
        }
        .context("compute pipeline")?;
        let sample = self.commands.submit(|list| unsafe {
            list.CopyBufferRegion(&storage, 0, &self.upload, 0, bytes);
            transition(
                list,
                &storage,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            list.SetPipelineState(&pipeline);
            list.SetComputeRootSignature(&root);
            list.SetComputeRootUnorderedAccessView(0, storage.GetGPUVirtualAddress());
            list.Dispatch(groups as u32, 1, 1);
            transition(
                list,
                &storage,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_COPY_SOURCE,
            );
            list.CopyBufferRegion(&self.readback, 0, &storage, 0, bytes);
        })?;
        read(&self.readback, output)?;
        Ok(sample)
    }
}

fn transition(
    list: &ID3D12GraphicsCommandList,
    buffer: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    let mut barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: ManuallyDrop::new(Some(buffer.clone())),
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    unsafe {
        list.ResourceBarrier(std::slice::from_ref(&barrier));
        let transition = &mut barrier.Anonymous.Transition;
        ManuallyDrop::drop(&mut transition.pResource);
    }
}
