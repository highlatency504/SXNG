use std::sync::Arc;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
    D3D12_RESOURCE_FLAGS, D3D12_VERTEX_BUFFER_VIEW, ID3D12GraphicsCommandList, ID3D12Resource,
};

use super::{COMMAND_LIST, List, draw, resource, unsupported_slot};
use crate::{
    device::Device,
    resource::Backing,
    upload::AddressRead,
    writeback::{BufferRead, ShadowUse},
};

pub(super) const VERTEX_SLOT: usize = 48;

pub(super) struct InputBuffer {
    pub(super) native: ID3D12Resource,
    pub(super) offset: u64,
    pub(super) staging: Option<AddressRead>,
    pub(super) shadow: Option<ShadowUse>,
}

impl InputBuffer {
    pub(super) fn at(device: &Device, address: u64, bytes: u64, read: BufferRead) -> Option<Self> {
        match device.views.input_at(address, bytes) {
            Some((backing, flags, offset)) => {
                Self::guest(device, backing, flags, offset, bytes, read)
            }
            None => Self::stage(device, address, bytes),
        }
    }

    pub(super) fn guest(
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
            Backing::SampledTexture(_) => None,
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

    pub(super) fn gpu_address(&self) -> Option<u64> {
        unsafe { self.native.GetGPUVirtualAddress() }.checked_add(self.offset)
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

#[derive(Clone, Default)]
pub(super) struct VertexStreams {
    buffers: Vec<Option<Arc<InputBuffer>>>,
    views: Vec<D3D12_VERTEX_BUFFER_VIEW>,
}

impl VertexStreams {
    pub(super) fn buffers(&self) -> impl Iterator<Item = &InputBuffer> {
        self.buffers.iter().filter_map(Option::as_deref)
    }

    pub(super) fn bind(&self, native: &ID3D12GraphicsCommandList) {
        unsafe { native.IASetVertexBuffers(0, Some(&self.views)) };
    }

    fn set(
        current: &mut Option<Arc<Self>>,
        device: &Device,
        first: u32,
        count: u32,
        views: Option<&[D3D12_VERTEX_BUFFER_VIEW]>,
    ) -> Option<()> {
        let end = first.checked_add(count)?;
        if end > D3D12_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT {
            return None;
        }
        if count == 0 || current.is_none() && views.is_none() {
            return Some(());
        }

        let mut sources = Vec::new();
        sources.try_reserve_exact(count as usize).ok()?;
        for index in 0..count as usize {
            let mut view =
                views.map_or_else(D3D12_VERTEX_BUFFER_VIEW::default, |views| views[index]);
            let buffer = if view.BufferLocation != 0 && view.SizeInBytes != 0 {
                let buffer = InputBuffer::at(
                    device,
                    view.BufferLocation,
                    view.SizeInBytes.into(),
                    BufferRead::Vertex,
                )?;
                view.BufferLocation = buffer.gpu_address()?;
                Some(Arc::new(buffer))
            } else {
                view = Default::default();
                None
            };
            sources.push((buffer, view));
        }

        let streams = Arc::make_mut(current.get_or_insert_with(Default::default));
        let length = streams.views.len().max(end as usize);
        streams.buffers.resize_with(length, || None);
        streams.views.resize(length, Default::default());
        for (index, (buffer, view)) in (first as usize..).zip(sources) {
            streams.buffers[index] = buffer;
            streams.views[index] = view;
        }
        Some(())
    }
}

pub(super) unsafe extern "system" fn vertex_buffers(
    this: *const List,
    first: u32,
    count: u32,
    views: *const D3D12_VERTEX_BUFFER_VIEW,
) {
    let list = unsafe { &*this };
    if !list.record_graphics(|recording| {
        let views = if views.is_null() {
            None
        } else {
            Some(unsafe { draw::input(count, views, D3D12_IA_VERTEX_INPUT_RESOURCE_SLOT_COUNT) }?)
        };
        let device = unsafe { &*list.parent.as_ptr() };
        VertexStreams::set(&mut recording.raster.vertices, device, first, count, views)
    }) {
        unsupported_slot::<COMMAND_LIST, VERTEX_SLOT>();
    }
}
