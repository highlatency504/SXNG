use std::{ffi::c_void, ptr, slice, sync::Arc};

use windows::Win32::{
    Foundation::RECT,
    Graphics::{
        Direct3D::D3D_PRIMITIVE_TOPOLOGY,
        Direct3D12::{
            D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_INDEX_BUFFER_VIEW,
            D3D12_VIEWPORT,
        },
    },
};

use super::{
    super::{
        descriptor::{self, RENDER_TARGETS},
        object::{COMMAND_LIST, unsupported_slot},
        views,
        writeback::ShaderCall,
    },
    List, Recording,
    indirect::{self, IndexBuffer},
};

#[derive(Default)]
pub(super) struct Raster {
    topology: bool,
    viewports: u32,
    scissors: u32,
    pub(super) index: Option<Arc<IndexBuffer>>,
}

impl Raster {
    pub(super) fn ready(&self, mesh: bool) -> bool {
        (mesh || self.topology) && self.viewports != 0 && self.viewports == self.scissors
    }
}

impl List {
    fn record_graphics(&self, set: impl FnOnce(&mut Recording) -> Option<()>) -> bool {
        self.guest.kind == D3D12_COMMAND_LIST_TYPE_DIRECT && self.record_shader_state(set)
    }
}

pub(super) unsafe fn input<'a, T>(count: u32, data: *const T, limit: u32) -> Option<&'a [T]> {
    if count > limit || (count != 0 && (data.is_null() || !data.is_aligned())) {
        return None;
    }
    Some(if count == 0 {
        &[]
    } else {
        unsafe { slice::from_raw_parts(data, count as usize) }
    })
}

pub(super) unsafe extern "system" fn topology(this: *const List, topology: i32) {
    let list = unsafe { &*this };
    if !matches!(topology, 1..=5 | 10..=13 | 33..=64)
        || !list.record_graphics(|recording| {
            unsafe {
                list.host
                    .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(topology))
            };
            recording.raster.topology = true;
            Some(())
        })
    {
        unsupported_slot::<COMMAND_LIST, 20>()
    }
}

pub(super) unsafe extern "system" fn viewports(
    this: *const List,
    count: u32,
    data: *const D3D12_VIEWPORT,
) {
    let list = unsafe { &*this };
    if !list.record_graphics(|recording| {
        let viewports = unsafe { input(count, data, 16) }?;
        if viewports.iter().any(|view| {
            ![view.TopLeftX, view.TopLeftY, view.Width, view.Height]
                .iter()
                .all(|value| value.is_finite())
                || view.Width < 0.0
                || view.Height < 0.0
                || !(0.0..=1.0).contains(&view.MinDepth)
                || !(view.MinDepth..=1.0).contains(&view.MaxDepth)
        }) {
            return None;
        }
        unsafe { list.host.RSSetViewports(viewports) };
        recording.raster.viewports = count;
        Some(())
    }) {
        unsupported_slot::<COMMAND_LIST, 21>()
    }
}

pub(super) unsafe extern "system" fn scissors(this: *const List, count: u32, data: *const RECT) {
    let list = unsafe { &*this };
    if !list.record_graphics(|recording| {
        let scissors = unsafe { input(count, data, 16) }?;
        if scissors
            .iter()
            .any(|rect| rect.left > rect.right || rect.top > rect.bottom)
        {
            return None;
        }
        unsafe { list.host.RSSetScissorRects(scissors) };
        recording.raster.scissors = count;
        Some(())
    }) {
        unsupported_slot::<COMMAND_LIST, 22>()
    }
}

pub(super) unsafe extern "system" fn blend_factor(this: *const List, factor: *const [f32; 4]) {
    let list = unsafe { &*this };
    if !factor.is_aligned()
        || !list.record_graphics(|_| {
            let factor = unsafe { factor.as_ref() };
            if factor.is_some_and(|values| values.iter().any(|value| !value.is_finite())) {
                return None;
            }
            unsafe { list.host.OMSetBlendFactor(factor) };
            Some(())
        })
    {
        unsupported_slot::<COMMAND_LIST, 23>()
    }
}

pub(super) unsafe extern "system" fn stencil_ref(this: *const List, reference: u32) {
    let list = unsafe { &*this };
    if !list.record_graphics(|_| {
        unsafe { list.host.OMSetStencilRef(reference) };
        Some(())
    }) {
        unsupported_slot::<COMMAND_LIST, 24>()
    }
}

pub(super) unsafe extern "system" fn set_root(this: *const List, object: *const c_void) {
    let list = unsafe { &*this };
    if !list.record_graphics(|recording| unsafe {
        recording
            .graphics_bindings
            .root(list.parent.as_ptr(), object)
    }) {
        unsupported_slot::<COMMAND_LIST, 34>()
    }
}

pub(super) unsafe extern "system" fn set_table(this: *const List, slot: u32, start: usize) {
    let list = unsafe { &*this };
    if !list.record_graphics(|recording| {
        recording
            .graphics_bindings
            .table(&recording.heaps, slot, start)
    }) {
        unsupported_slot::<COMMAND_LIST, 36>()
    }
}

pub(super) unsafe extern "system" fn targets(
    this: *const List,
    count: u32,
    handles: *const usize,
    contiguous: i32,
    depth: *const usize,
) {
    let list = unsafe { &*this };
    if !list.record_graphics(|recording| {
        if count > 8 || !depth.is_aligned() {
            return None;
        }
        let device = unsafe { &*list.parent.as_ptr() };
        let stride = descriptor::increment_size(list.parent.as_ptr(), RENDER_TARGETS) as usize;
        let contiguous = contiguous != 0;
        let list_size = if contiguous && count > 0 { 1 } else { count };
        let inputs = unsafe { input(list_size, handles, 8) }?;
        let mut targets = Vec::with_capacity(count as usize);
        for index in 0..count as usize {
            let handle = if contiguous {
                inputs[0].checked_add(index * stride)?
            } else {
                inputs[index]
            };
            targets.push(views::host_target(device, handle, false)?);
        }
        let depth = match unsafe { depth.as_ref() } {
            Some(&handle) => Some(views::host_target(device, handle, true)?),
            None => None,
        };
        let mut resources = [D3D12_CPU_DESCRIPTOR_HANDLE::default(); 8];
        recording
            .targets
            .try_reserve(targets.len() + usize::from(depth.is_some()))
            .ok()?;
        for (index, target) in targets.iter().enumerate() {
            recording.allocator.hold_upload(&target.resource).ok()?;
            resources[index] = target.handle;
        }
        if let Some(target) = depth.as_ref() {
            recording.allocator.hold_upload(&target.resource).ok()?;
        }
        unsafe {
            list.host.OMSetRenderTargets(
                count,
                (count != 0).then_some(resources.as_ptr()),
                false,
                depth.as_ref().map(|target| ptr::from_ref(&target.handle)),
            )
        };
        recording
            .targets
            .extend(targets.into_iter().chain(depth).map(|target| target.heap));
        Some(())
    }) {
        unsupported_slot::<COMMAND_LIST, 50>()
    }
}

pub(super) unsafe extern "system" fn instanced(
    this: *const List,
    vertices: u32,
    instances: u32,
    first_vertex: u32,
    first_instance: u32,
) {
    let list = unsafe { &*this };
    if list.guest.kind != D3D12_COMMAND_LIST_TYPE_DIRECT
        || list
            .record_work(
                ShaderCall::Draw,
                vertices != 0 && instances != 0,
                indirect::Operands::default(),
                |host| unsafe {
                    host.DrawInstanced(vertices, instances, first_vertex, first_instance)
                },
            )
            .is_none()
    {
        unsupported_slot::<COMMAND_LIST, 12>()
    }
}

pub(super) unsafe extern "system" fn index_buffer(
    this: *const List,
    view: *const D3D12_INDEX_BUFFER_VIEW,
) {
    let list = unsafe { &*this };
    if !view.is_aligned()
        || !list.record_graphics(|recording| {
            recording.raster.index = if view.is_null() {
                None
            } else {
                let device = unsafe { &*list.parent.as_ptr() };
                Some(IndexBuffer::acquire(device, unsafe { view.read() })?)
            };
            Some(())
        })
    {
        unsupported_slot::<COMMAND_LIST, 47>();
    }
}

pub(super) unsafe extern "system" fn indexed(
    this: *const List,
    indices: u32,
    instances: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
) {
    let list = unsafe { &*this };
    if list.guest.kind != D3D12_COMMAND_LIST_TYPE_DIRECT
        || list
            .record_work(
                ShaderCall::Indexed(Some((first_index, indices))),
                indices != 0 && instances != 0,
                indirect::Operands::default(),
                |host| unsafe {
                    host.DrawIndexedInstanced(
                        indices,
                        instances,
                        first_index,
                        base_vertex,
                        first_instance,
                    )
                },
            )
            .is_none()
    {
        unsupported_slot::<COMMAND_LIST, 13>();
    }
}
