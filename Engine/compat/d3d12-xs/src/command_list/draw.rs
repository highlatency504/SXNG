use std::{ffi::c_void, ptr, slice, sync::Arc};

use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct3D::D3D_PRIMITIVE_TOPOLOGY,
            Direct3D12::{
                D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_CPU_DESCRIPTOR_HANDLE,
                D3D12_INDEX_BUFFER_VIEW, D3D12_VIEWPORT, ID3D12GraphicsCommandList,
                ID3D12GraphicsCommandList1,
            },
        },
    },
    core::Interface,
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
    inputs::VertexStreams,
    shading_rate,
};

pub(super) const DEPTH_BOUNDS_SLOT: usize = 70;
pub(super) const DEPTH_ORDER_SLOT: usize = 75;
pub(super) const QUAD_MASK_SLOT: usize = 142;
const RECTANGLE_LIST: i32 = 17;
const DEFAULT_DEPTH_BOUNDS: [f32; 2] = [0.0, 1.0];

#[derive(Clone, Copy)]
enum Topology {
    Native(D3D_PRIMITIVE_TOPOLOGY),
    Rectangles,
}

impl Topology {
    fn host(self) -> D3D_PRIMITIVE_TOPOLOGY {
        match self {
            Self::Native(value) => value,
            Self::Rectangles => {
                windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Raster {
    topology: Option<Topology>,
    viewports: Vec<D3D12_VIEWPORT>,
    scissors: Vec<RECT>,
    blend: Option<[f32; 4]>,
    stencil: u32,
    depth_bounds: Option<[f32; 2]>,
    targets: Targets,
    pub(super) index: Option<Arc<IndexBuffer>>,
    pub(super) vertices: Option<Arc<VertexStreams>>,
    pub(super) shading_rate: Option<shading_rate::Rate>,
}

#[derive(Default)]
struct Targets {
    handles: [D3D12_CPU_DESCRIPTOR_HANDLE; 8],
    depth: Option<D3D12_CPU_DESCRIPTOR_HANDLE>,
    count: u32,
}

impl Targets {
    fn bind(&self, native: &ID3D12GraphicsCommandList) {
        unsafe {
            native.OMSetRenderTargets(
                self.count,
                (self.count != 0).then_some(self.handles.as_ptr()),
                false,
                self.depth.as_ref().map(ptr::from_ref),
            )
        };
    }
}

impl Raster {
    pub(super) fn uses_rectangles(&self) -> bool {
        matches!(self.topology, Some(Topology::Rectangles))
    }

    pub(super) fn ready(&self, mesh: bool) -> bool {
        (mesh || self.topology.is_some())
            && !self.viewports.is_empty()
            && self.viewports.len() == self.scissors.len()
    }

    pub(super) fn restore(&self, native: &ID3D12GraphicsCommandList) -> windows::core::Result<()> {
        if let Some(rate) = self.shading_rate {
            rate.bind(native)?;
        }
        if let Some(bounds) = self.depth_bounds {
            bind_depth_bounds(native, bounds)?;
        }
        unsafe {
            if let Some(topology) = self.topology {
                native.IASetPrimitiveTopology(topology.host());
            }
            if !self.viewports.is_empty() {
                native.RSSetViewports(&self.viewports);
            }
            if !self.scissors.is_empty() {
                native.RSSetScissorRects(&self.scissors);
            }
            if let Some(blend) = &self.blend {
                native.OMSetBlendFactor(Some(blend));
            }
            if self.stencil != 0 {
                native.OMSetStencilRef(self.stencil);
            }
        }
        if self.targets.count != 0 || self.targets.depth.is_some() {
            self.targets.bind(native);
        }
        Ok(())
    }
}

fn replace<T: Copy>(target: &mut Vec<T>, values: &[T]) -> Option<()> {
    target
        .try_reserve(values.len().saturating_sub(target.len()))
        .ok()?;
    target.clear();
    target.extend_from_slice(values);
    Some(())
}

impl List {
    pub(super) fn record_graphics(&self, set: impl FnOnce(&mut Recording) -> Option<()>) -> bool {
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
    let topology = match topology {
        1..=5 | 10..=13 | 33..=64 => Topology::Native(D3D_PRIMITIVE_TOPOLOGY(topology)),
        RECTANGLE_LIST => Topology::Rectangles,
        _ => unsupported_slot::<COMMAND_LIST, 20>(),
    };
    if !list.record_graphics(|recording| {
        recording.raster.topology = Some(topology);
        unsafe {
            recording
                .native
                .list
                .IASetPrimitiveTopology(topology.host())
        };
        Some(())
    }) {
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
        replace(&mut recording.raster.viewports, viewports)?;
        unsafe {
            recording
                .native
                .list
                .RSSetViewports(&recording.raster.viewports)
        };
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
        replace(&mut recording.raster.scissors, scissors)?;
        unsafe {
            recording
                .native
                .list
                .RSSetScissorRects(&recording.raster.scissors)
        };
        Some(())
    }) {
        unsupported_slot::<COMMAND_LIST, 22>()
    }
}

pub(super) unsafe extern "system" fn blend_factor(this: *const List, factor: *const [f32; 4]) {
    let list = unsafe { &*this };
    if !factor.is_aligned()
        || !list.record_graphics(|recording| {
            let factor = unsafe { factor.as_ref() };
            if factor.is_some_and(|values| values.iter().any(|value| !value.is_finite())) {
                return None;
            }
            recording.raster.blend = factor.copied();
            unsafe {
                recording
                    .native
                    .list
                    .OMSetBlendFactor(recording.raster.blend.as_ref())
            };
            Some(())
        })
    {
        unsupported_slot::<COMMAND_LIST, 23>()
    }
}

pub(super) unsafe extern "system" fn stencil_ref(this: *const List, reference: u32) {
    let list = unsafe { &*this };
    if !list.record_graphics(|recording| {
        recording.raster.stencil = reference;
        unsafe {
            recording
                .native
                .list
                .OMSetStencilRef(recording.raster.stencil)
        };
        Some(())
    }) {
        unsupported_slot::<COMMAND_LIST, 24>()
    }
}

pub(super) unsafe extern "system" fn depth_order(this: *const List, mode: u32) {
    let list = unsafe { &*this };
    if mode != 0 || !list.record_graphics(|_| Some(())) {
        unsupported_slot::<COMMAND_LIST, DEPTH_ORDER_SLOT>();
    }
}

fn bind_depth_bounds(
    list: &ID3D12GraphicsCommandList,
    [minimum, maximum]: [f32; 2],
) -> windows::core::Result<()> {
    let list = list.cast::<ID3D12GraphicsCommandList1>()?;
    unsafe { list.OMSetDepthBounds(minimum, maximum) };
    Ok(())
}

pub(super) unsafe extern "system" fn depth_bounds(this: *const List, minimum: f32, maximum: f32) {
    let list = unsafe { &*this };
    let bounds = [minimum, maximum].map(|value| if value.is_nan() { 0.0 } else { value });
    if !list.record_graphics(|recording| {
        let current = &mut recording.raster.depth_bounds;
        if current.unwrap_or(DEFAULT_DEPTH_BOUNDS) != bounds {
            if !unsafe { &*list.parent.as_ptr() }.supports_depth_bounds() {
                return None;
            }
            bind_depth_bounds(&recording.native.list, bounds).ok()?;
            *current = (bounds != DEFAULT_DEPTH_BOUNDS).then_some(bounds);
        }
        Some(())
    }) {
        unsupported_slot::<COMMAND_LIST, DEPTH_BOUNDS_SLOT>();
    }
}

pub(super) unsafe extern "system" fn quad_mask(this: *const List, mask: u64) {
    let list = unsafe { &*this };
    if !list.record_graphics(|recording| {
        let program = recording
            .program
            .as_ref()
            .filter(|program| program.kind != super::PipelineKind::Compute);
        let equivalent = match program {
            Some(program) => program
                .quad_coverage
                .as_ref()
                .is_some_and(|native| native.matches(mask)),
            None => mask == u64::MAX,
        };
        equivalent.then_some(())
    }) {
        unsupported_slot::<COMMAND_LIST, QUAD_MASK_SLOT>();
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
        recording.raster.targets = Targets {
            count,
            handles: resources,
            depth: depth.as_ref().map(|target| target.handle),
        };
        recording.raster.targets.bind(&recording.native.list);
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
