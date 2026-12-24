use std::{ffi::c_void, sync::Arc};

use windows::Win32::Graphics::{
    Direct3D12::{
        D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_INDEX_BUFFER_VIEW,
        D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH,
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAGS, ID3D12CommandSignature,
        ID3D12GraphicsCommandList, ID3D12Resource,
    },
    Dxgi::Common::{DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R32_UINT},
};

use super::{COMMAND_LIST, List, resource, unsupported_slot};

pub(super) const EXECUTE_SLOT: usize = 61;
use crate::{
    device::Device,
    resource::Backing,
    signature::Signature,
    upload::AddressRead,
    writeback::{BufferRead, ShaderCall, ShadowUse},
};

struct InputBuffer {
    native: ID3D12Resource,
    offset: u64,
    staging: Option<AddressRead>,
    shadow: Option<ShadowUse>,
}

impl InputBuffer {
    fn guest(
        device: &Device,
        backing: Backing,
        flags: D3D12_RESOURCE_FLAGS,
        offset: u64,
        bytes: u64,
        read: BufferRead,
    ) -> Option<Self> {
        match backing {
            Backing::Committed(native) => Some(Self {
                native,
                offset,
                staging: None,
                shadow: None,
            }),
            Backing::Address(mapping) => {
                let shadow = match mapping.existing_shadow().ok()? {
                    Some(shadow) => Some(shadow),
                    None if flags.contains(D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
                        && device.supports_enhanced_barriers() =>
                    {
                        Some(mapping.shadow(device).ok()?)
                    }
                    None => None,
                };
                if let Some(shadow) = shadow {
                    let usage = ShadowUse::buffer(shadow, offset, bytes, read)?;
                    return Some(Self {
                        native: usage.shadow.native.clone(),
                        offset,
                        staging: None,
                        shadow: Some(usage),
                    });
                }
                let address = mapping.base().checked_add(usize::try_from(offset).ok()?)?;
                Self::stage(device, address as u64, bytes)
            }
        }
    }

    fn stage(device: &Device, address: u64, bytes: u64) -> Option<Self> {
        let address = usize::try_from(address).ok()?;
        let bytes = usize::try_from(bytes).ok()?;
        if !resource::graphics_readable_range(address, bytes) {
            return None;
        }
        let staging = AddressRead::new(device, address, bytes).ok()?;
        Some(Self {
            native: staging.resource.clone(),
            offset: 0,
            staging: Some(staging),
            shadow: None,
        })
    }
}

pub(super) struct IndexBuffer {
    buffer: InputBuffer,
    view: D3D12_INDEX_BUFFER_VIEW,
}

impl IndexBuffer {
    pub(super) fn acquire(device: &Device, mut view: D3D12_INDEX_BUFFER_VIEW) -> Option<Arc<Self>> {
        let size = match view.Format {
            DXGI_FORMAT_R16_UINT => 2,
            DXGI_FORMAT_R32_UINT => 4,
            _ => return None,
        };
        let address = view.BufferLocation;
        let bytes = u64::from(view.SizeInBytes);
        if address == 0
            || bytes == 0
            || !address.is_multiple_of(size)
            || !bytes.is_multiple_of(size)
        {
            return None;
        }
        let buffer = match device.views.input_at(address, bytes) {
            Some((backing, flags, offset)) => {
                InputBuffer::guest(device, backing, flags, offset, bytes, BufferRead::Index)?
            }
            None => InputBuffer::stage(device, address, bytes)?,
        };
        view.BufferLocation =
            unsafe { buffer.native.GetGPUVirtualAddress() }.checked_add(buffer.offset)?;
        Some(Arc::new(Self { buffer, view }))
    }

    pub(super) fn count(&self) -> u32 {
        self.view.SizeInBytes
            / if self.view.Format == DXGI_FORMAT_R16_UINT {
                2
            } else {
                4
            }
    }
}

pub(super) struct Invocation {
    signature: ID3D12CommandSignature,
    maximum: u32,
    arguments: InputBuffer,
    count: Option<InputBuffer>,
}

#[derive(Default)]
pub(crate) struct Operands {
    pub(super) index: Option<Arc<IndexBuffer>>,
    pub(super) indirect: Option<Invocation>,
}

impl Operands {
    fn buffers(&self) -> impl Iterator<Item = &InputBuffer> {
        self.index.iter().map(|index| &index.buffer).chain(
            self.indirect.iter().flat_map(|invocation| {
                std::iter::once(&invocation.arguments).chain(&invocation.count)
            }),
        )
    }

    pub(crate) fn shadow_uses(&self) -> impl Iterator<Item = &ShadowUse> {
        self.buffers().filter_map(|buffer| buffer.shadow.as_ref())
    }

    pub(crate) fn address_reads(&self) -> impl Iterator<Item = &AddressRead> {
        self.buffers().filter_map(|buffer| buffer.staging.as_ref())
    }

    pub(super) fn issue(
        &self,
        host: &ID3D12GraphicsCommandList,
        direct: impl FnOnce(&ID3D12GraphicsCommandList),
    ) {
        if let Some(index) = &self.index {
            unsafe { host.IASetIndexBuffer(Some(&raw const index.view)) };
        }
        if let Some(call) = &self.indirect {
            let count = call.count.as_ref();
            unsafe {
                host.ExecuteIndirect(
                    &call.signature,
                    call.maximum,
                    &call.arguments.native,
                    call.arguments.offset,
                    count.map(|buffer| &buffer.native),
                    count.map_or(0, |buffer| buffer.offset),
                )
            };
        } else {
            direct(host);
        }
    }
}

pub(super) unsafe extern "system" fn execute(
    this: *const List,
    signature: *const c_void,
    maximum: u32,
    arguments: *const c_void,
    argument_offset: u64,
    count: *const c_void,
    count_offset: u64,
) {
    let list = unsafe { &*this };
    if unsafe {
        record(
            list,
            signature,
            maximum,
            arguments,
            argument_offset,
            count,
            count_offset,
        )
    }
    .is_none()
    {
        unsupported_slot::<COMMAND_LIST, EXECUTE_SLOT>();
    }
}

unsafe fn record(
    list: &List,
    signature: *const c_void,
    maximum: u32,
    arguments: *const c_void,
    argument_offset: u64,
    count: *const c_void,
    count_offset: u64,
) -> Option<()> {
    let parent = list.parent.as_ptr();
    let signature = unsafe { Signature::acquire(signature, parent) }?;
    let call = match signature.kind {
        D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH => ShaderCall::IndirectDispatch,
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW => ShaderCall::Draw,
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED => ShaderCall::Indexed(None),
        D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH => ShaderCall::Mesh,
        _ => return None,
    };
    let kind = list.guest.kind;
    if !(kind == D3D12_COMMAND_LIST_TYPE_DIRECT
        || kind == D3D12_COMMAND_LIST_TYPE_COMPUTE && matches!(call, ShaderCall::IndirectDispatch))
        || !argument_offset.is_multiple_of(4)
        || !count.is_null() && !count_offset.is_multiple_of(4)
    {
        return None;
    }
    let bytes = signature.span(maximum);
    let (backing, flags) =
        unsafe { resource::buffer_input(arguments, parent, argument_offset, bytes) }?;
    let counter = if count.is_null() {
        None
    } else {
        Some(unsafe { resource::buffer_input(count, parent, count_offset, 4) }?)
    };
    if maximum == 0 {
        return list.record_shader_state(|_| Some(())).then_some(());
    }

    let device = unsafe { &*parent };
    let arguments = InputBuffer::guest(
        device,
        backing,
        flags,
        argument_offset,
        bytes,
        BufferRead::Indirect,
    )?;
    let count = match counter {
        Some((backing, flags)) => Some(InputBuffer::guest(
            device,
            backing,
            flags,
            count_offset,
            4,
            BufferRead::Indirect,
        )?),
        None => None,
    };
    let operands = Operands {
        indirect: Some(Invocation {
            signature: signature.native.clone(),
            maximum,
            arguments,
            count,
        }),
        ..Default::default()
    };
    list.record_work(call, true, operands, |_| {})
}
