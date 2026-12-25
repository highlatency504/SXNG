use std::{ffi::c_void, ops::Range, ptr, ptr::NonNull, sync::Mutex};

use windows::Win32::Graphics::{
    Direct3D12::*,
    Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC},
};
use windows_sys::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, S_OK};

use super::{allocation, device::Device, resource, texture, upload};

pub(super) const TAG: u32 = u32::from_le_bytes(*b"tSRV");
const PLACEMENT_FLAGS: i32 = 0x0030_0000;
const CUBE_FACES: u16 = 6;

#[link(name = "xg_xs", kind = "raw-dylib")]
unsafe extern "system" {
    fn XGCreateTextureComputer(desc: *const D3D12_RESOURCE_DESC, out: *mut *mut Computer) -> i32;
}

#[repr(C)]
struct Computer {
    table: &'static ComputerVtable,
}

#[repr(C)]
struct ComputerVtable {
    retain: usize,
    release: unsafe extern "system" fn(*mut Computer) -> u32,
    query_and_copy_slots: [usize; 7],
    untile: unsafe extern "system" fn(
        *const Computer,
        *mut u8,
        u32,
        u32,
        u32,
        *const u8,
        u32,
        u32,
    ) -> i32,
}

struct Layout(NonNull<Computer>);

unsafe impl Send for Layout {}
unsafe impl Sync for Layout {}

impl Layout {
    fn new(desc: &D3D12_RESOURCE_DESC) -> Result<Self, i32> {
        let mut object = ptr::null_mut();
        let result = unsafe { XGCreateTextureComputer(desc, &mut object) };
        if result != S_OK {
            return Err(result);
        }
        NonNull::new(object).map(Self).ok_or(E_FAIL)
    }

    unsafe fn untile(
        &self,
        source: &[u8],
        target: *mut u8,
        subresource: u32,
        pitch: u32,
        slice_pitch: u32,
    ) -> i32 {
        let table = unsafe { self.0.as_ref() }.table;
        unsafe {
            (table.untile)(
                self.0.as_ptr(),
                target,
                0,
                subresource,
                0,
                source.as_ptr(),
                pitch,
                slice_pitch,
            )
        }
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        let table = unsafe { self.0.as_ref() }.table;
        unsafe { (table.release)(self.0.as_ptr()) };
    }
}

#[derive(Clone, Copy)]
enum Shape {
    Line,
    Plane,
    Volume,
    Cube,
    Array { first: u16, count: u16, cube: bool },
}

fn pack(low: u16, high: u16) -> u32 {
    u32::from(low) | (u32::from(high) << 16)
}

pub(super) struct View {
    address: usize,
    width: u16,
    height: u16,
    depth_or_array: u16,
    shape: Shape,
    format: DXGI_FORMAT,
    layout: D3D12_TEXTURE_LAYOUT,
    mapping: u32,
    mips: u8,
    first_mip: u8,
    view_mips: u8,
}

impl View {
    pub(super) unsafe fn from_guest(declaration: *const u32, words: *const u32) -> Option<Self> {
        let declaration = unsafe { declaration.cast::<D3D12_RESOURCE_DESC>().read_unaligned() };
        if declaration.Alignment != 0
            || declaration.MipLevels == 0
            || declaration.SampleDesc.Count != 1
            || declaration.SampleDesc.Quality != 0
            || declaration.Flags.0 & !PLACEMENT_FLAGS != 0
        {
            return None;
        }
        let words = unsafe { words.cast::<[u32; 12]>().read() };
        if words[0] != declaration.Format.0 as u32 {
            return None;
        }
        let view = D3D12_SRV_DIMENSION(words[1] as i32);
        let shape = match (declaration.Dimension, view) {
            (D3D12_RESOURCE_DIMENSION_TEXTURE1D, D3D12_SRV_DIMENSION_TEXTURE1D)
                if declaration.Height == 1
                    && declaration.DepthOrArraySize == 1
                    && words[6] == 0 =>
            {
                Shape::Line
            }
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_SRV_DIMENSION_TEXTURE2D)
                if declaration.DepthOrArraySize == 1 && words[6..8] == [0, 0] =>
            {
                Shape::Plane
            }
            (D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_SRV_DIMENSION_TEXTURE3D)
                if declaration.DepthOrArraySize != 0 && words[6] == 0 =>
            {
                Shape::Volume
            }
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_SRV_DIMENSION_TEXTURECUBE)
                if declaration.DepthOrArraySize == CUBE_FACES
                    && declaration.Width == u64::from(declaration.Height)
                    && words[6] == 0 =>
            {
                Shape::Cube
            }
            (
                D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                D3D12_SRV_DIMENSION_TEXTURE2DARRAY | D3D12_SRV_DIMENSION_TEXTURECUBEARRAY,
            ) if words[8..10] == [0, 0] => {
                let cube = view == D3D12_SRV_DIMENSION_TEXTURECUBEARRAY;
                let count = u16::try_from(words[7]).ok()?;
                Shape::Array {
                    first: words[6].try_into().ok()?,
                    count: if cube {
                        count.checked_mul(CUBE_FACES)?
                    } else {
                        count
                    },
                    cube,
                }
            }
            _ => return None,
        };
        u16::try_from(declaration.Format.0).ok()?;
        u16::try_from(declaration.Layout.0).ok()?;
        let mips = u8::try_from(declaration.MipLevels).ok()?;
        let first_mip = u8::try_from(words[4]).ok()?;
        let available = mips.checked_sub(first_mip)?;
        let view_mips = if words[5] == u32::MAX {
            available
        } else {
            u8::try_from(words[5]).ok()?
        };
        if view_mips == 0 || view_mips > available {
            return None;
        }
        Some(Self {
            address: (u64::from(words[10]) | u64::from(words[11]) << 32) as usize,
            width: declaration.Width.try_into().ok()?,
            height: declaration.Height.try_into().ok()?,
            depth_or_array: declaration.DepthOrArraySize,
            shape,
            format: declaration.Format,
            layout: declaration.Layout,
            mapping: words[2],
            mips,
            first_mip,
            view_mips,
        })
    }

    pub(super) fn from_record(words: [u32; 8]) -> Option<Self> {
        let [kind, mips] = ((words[5] >> 16) as u16).to_le_bytes();
        let [mapping_low, mapping_high, first_mip, view_mips] = words[6].to_le_bytes();
        let shape = match kind {
            0 => Shape::Plane,
            1 => Shape::Volume,
            2 => Shape::Cube,
            3 | 4 => Shape::Array {
                first: words[7] as u16,
                count: (words[7] >> 16) as u16,
                cube: kind == 4,
            },
            5 => Shape::Line,
            _ => return None,
        };
        if view_mips == 0 || first_mip.checked_add(view_mips)? > mips {
            return None;
        }
        Some(Self {
            address: (u64::from(words[1]) | u64::from(words[2]) << 32) as usize,
            width: words[3] as u16,
            height: (words[3] >> 16) as u16,
            depth_or_array: words[4] as u16,
            shape,
            format: DXGI_FORMAT(i32::from(words[5] as u16)),
            layout: D3D12_TEXTURE_LAYOUT((words[4] >> 16) as i32),
            mapping: u32::from(u16::from_le_bytes([mapping_low, mapping_high])),
            mips,
            first_mip,
            view_mips,
        })
    }

    pub(super) fn record(&self) -> [u32; 8] {
        let (shape, layers) = match self.shape {
            Shape::Line => (5, 0),
            Shape::Plane => (0, 0),
            Shape::Volume => (1, 0),
            Shape::Cube => (2, 0),
            Shape::Array { first, count, cube } => (3 + u8::from(cube), pack(first, count)),
        };
        [
            TAG,
            self.address as u32,
            (self.address as u64 >> 32) as u32,
            pack(self.width, self.height),
            pack(self.depth_or_array, self.layout.0 as u16),
            pack(self.format.0 as u16, u16::from_le_bytes([shape, self.mips])),
            pack(
                self.mapping as u16,
                u16::from_le_bytes([self.first_mip, self.view_mips]),
            ),
            layers,
        ]
    }

    fn desc(&self, layout: D3D12_TEXTURE_LAYOUT) -> D3D12_RESOURCE_DESC {
        let dimension = match self.shape {
            Shape::Line => D3D12_RESOURCE_DIMENSION_TEXTURE1D,
            Shape::Plane | Shape::Cube | Shape::Array { .. } => D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Shape::Volume => D3D12_RESOURCE_DIMENSION_TEXTURE3D,
        };
        D3D12_RESOURCE_DESC {
            Dimension: dimension,
            Width: u64::from(self.width),
            Height: u32::from(self.height),
            DepthOrArraySize: self.depth_or_array,
            MipLevels: u16::from(self.mips),
            Format: self.format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: layout,
            ..Default::default()
        }
    }

    pub(super) fn source(&self, device: &Device) -> Option<Range<usize>> {
        let required = match self.shape {
            Shape::Line if self.height == 1 && self.depth_or_array == 1 => {
                D3D12_FORMAT_SUPPORT1_TEXTURE1D
            }
            Shape::Plane if self.depth_or_array == 1 => D3D12_FORMAT_SUPPORT1_TEXTURE2D,
            Shape::Volume
                if u32::from(self.width.max(self.height).max(self.depth_or_array))
                    <= D3D12_REQ_TEXTURE3D_U_V_OR_W_DIMENSION =>
            {
                D3D12_FORMAT_SUPPORT1_TEXTURE3D
            }
            Shape::Cube if self.depth_or_array == CUBE_FACES && self.width == self.height => {
                D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_TEXTURECUBE
            }
            Shape::Array { first, count, cube }
                if count != 0
                    && u32::from(self.depth_or_array)
                        <= D3D12_REQ_TEXTURE2D_ARRAY_AXIS_DIMENSION
                    && u32::from(first) + u32::from(count) <= u32::from(self.depth_or_array) =>
            {
                if cube {
                    if self.width != self.height || !count.is_multiple_of(CUBE_FACES) {
                        return None;
                    }
                    D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_TEXTURECUBE
                } else {
                    D3D12_FORMAT_SUPPORT1_TEXTURE2D
                }
            }
            _ => return None,
        };
        if self.address == 0
            || !super::views::valid_mapping(self.mapping)
            || texture::view_format(self.format, self.format) != Some(self.format)
            || !texture::supports(
                device,
                self.format,
                required | D3D12_FORMAT_SUPPORT1_SHADER_LOAD,
            )
        {
            return None;
        }
        let layout = allocation::texture_storage(&self.desc(self.layout))?;
        let bytes = usize::try_from(layout.SizeInBytes).ok()?;
        let end = self.address.checked_add(bytes)?;
        (self.address.is_multiple_of(layout.Alignment as usize)
            && resource::graphics_readable_range(self.address, bytes))
        .then_some(self.address..end)
    }

    pub(super) fn prepare(
        &self,
        device: &Device,
        destination: D3D12_CPU_DESCRIPTOR_HANDLE,
        state: D3D12_RESOURCE_STATES,
    ) -> Result<Read, i32> {
        let range = self.source(device).ok_or(E_INVALIDARG)?;
        let declaration = self.desc(self.layout);
        let mut native_desc = self.desc(D3D12_TEXTURE_LAYOUT_UNKNOWN);
        let first_layer = match self.shape {
            Shape::Array { first, count, .. } => {
                native_desc.DepthOrArraySize = count;
                first
            }
            _ => 0,
        };
        let first_mip = u32::from(self.first_mip);
        native_desc.Width = native_desc.Width.checked_shr(first_mip).unwrap_or(0).max(1);
        native_desc.Height = native_desc
            .Height
            .checked_shr(first_mip)
            .unwrap_or(0)
            .max(1);
        if matches!(self.shape, Shape::Volume) {
            native_desc.DepthOrArraySize = native_desc
                .DepthOrArraySize
                .checked_shr(first_mip)
                .unwrap_or(0)
                .max(1);
        }
        native_desc.MipLevels = u16::from(self.view_mips);
        let heap = resource::heap_properties(D3D12_HEAP_TYPE_DEFAULT);
        texture::validate(device, heap.Type, &native_desc, state.0, None)?;
        let read = Read::new(
            device,
            range,
            &declaration,
            &native_desc,
            state,
            first_layer,
            self.first_mip,
        )?;
        let mip_levels = u32::from(self.view_mips);
        let (dimension, data) = match self.shape {
            Shape::Line => (
                D3D12_SRV_DIMENSION_TEXTURE1D,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture1D: D3D12_TEX1D_SRV {
                        MipLevels: mip_levels,
                        ..Default::default()
                    },
                },
            ),
            Shape::Plane => (
                D3D12_SRV_DIMENSION_TEXTURE2D,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MipLevels: mip_levels,
                        ..Default::default()
                    },
                },
            ),
            Shape::Volume => (
                D3D12_SRV_DIMENSION_TEXTURE3D,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture3D: D3D12_TEX3D_SRV {
                        MipLevels: mip_levels,
                        ..Default::default()
                    },
                },
            ),
            Shape::Cube => (
                D3D12_SRV_DIMENSION_TEXTURECUBE,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    TextureCube: D3D12_TEXCUBE_SRV {
                        MipLevels: mip_levels,
                        ..Default::default()
                    },
                },
            ),
            Shape::Array {
                count, cube: false, ..
            } => (
                D3D12_SRV_DIMENSION_TEXTURE2DARRAY,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2DArray: D3D12_TEX2D_ARRAY_SRV {
                        MipLevels: mip_levels,
                        ArraySize: u32::from(count),
                        ..Default::default()
                    },
                },
            ),
            Shape::Array {
                count, cube: true, ..
            } => (
                D3D12_SRV_DIMENSION_TEXTURECUBEARRAY,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    TextureCubeArray: D3D12_TEXCUBE_ARRAY_SRV {
                        MipLevels: mip_levels,
                        NumCubes: u32::from(count / CUBE_FACES),
                        ..Default::default()
                    },
                },
            ),
        };
        let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: self.format,
            ViewDimension: dimension,
            Shader4ComponentMapping: self.mapping,
            Anonymous: data,
        };
        unsafe {
            device
                .host
                .CreateShaderResourceView(&read.native, Some(&desc), destination)
        };
        Ok(read)
    }
}

#[derive(Clone, Copy)]
struct Footprint {
    place: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    slice_pitch: u32,
    source_subresource: u32,
}

fn footprints(
    device: &Device,
    desc: &D3D12_RESOURCE_DESC,
    count: u32,
    subresources: Subresources,
) -> Option<(Vec<Footprint>, usize)> {
    let count = usize::try_from(count).ok()?;
    if count == 0 {
        return None;
    }
    let mut places = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); count];
    let mut rows = vec![0; count];
    let mut row_bytes = vec![0; count];
    let mut bytes = 0;
    unsafe {
        device.host.GetCopyableFootprints(
            desc,
            0,
            count as u32,
            0,
            Some(places.as_mut_ptr()),
            Some(rows.as_mut_ptr()),
            Some(row_bytes.as_mut_ptr()),
            Some(&mut bytes),
        )
    };
    if bytes == u64::MAX {
        return None;
    }
    let places = places
        .into_iter()
        .zip(rows)
        .zip(row_bytes)
        .enumerate()
        .map(|(index, ((place, rows), row_bytes))| {
            let pitch = place.Footprint.RowPitch;
            let slice_pitch = pitch.checked_mul(rows)?;
            let last_slice = u64::from(place.Footprint.Depth.checked_sub(1)?);
            let last_row = u64::from(rows.checked_sub(1)?);
            let end = place
                .Offset
                .checked_add(u64::from(slice_pitch) * last_slice)?
                .checked_add(u64::from(pitch) * last_row)?
                .checked_add(row_bytes)?;
            (row_bytes != 0 && row_bytes <= u64::from(pitch) && end <= bytes).then_some(Footprint {
                place,
                slice_pitch,
                source_subresource: subresources.source_index(index as u32),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((places, bytes.try_into().ok()?))
}

pub(super) fn prepare_sampled(
    device: &Device,
    address: usize,
    declaration: D3D12_RESOURCE_DESC,
    destination: D3D12_CPU_DESCRIPTOR_HANDLE,
    view: Option<&D3D12_SHADER_RESOURCE_VIEW_DESC>,
    state: D3D12_RESOURCE_STATES,
) -> Result<Read, i32> {
    let storage = allocation::texture_storage(&declaration).ok_or(E_INVALIDARG)?;
    let bytes = usize::try_from(storage.SizeInBytes).map_err(|_| E_INVALIDARG)?;
    let end = address.checked_add(bytes).ok_or(E_INVALIDARG)?;
    let native_desc = texture::addressed_native_desc(declaration);
    let read = Read::new(
        device,
        address..end,
        &declaration,
        &native_desc,
        state,
        0,
        0,
    )?;
    unsafe {
        device
            .host
            .CreateShaderResourceView(&read.native, view.map(ptr::from_ref), destination)
    };
    Ok(read)
}

struct Subresources {
    first_layer: u32,
    first_mip: u32,
    source_mips: u32,
    view_mips: u32,
}

impl Subresources {
    fn source_index(&self, native: u32) -> u32 {
        let layer = self.first_layer + native / self.view_mips;
        let mip = self.first_mip + native % self.view_mips;
        layer * self.source_mips + mip
    }
}

pub(super) struct Read {
    range: Range<usize>,
    scratch: Mutex<Vec<u8>>,
    layout: Layout,
    footprints: Vec<Footprint>,
    bytes: usize,
    upload: ID3D12Resource,
    native: ID3D12Resource,
    state: D3D12_RESOURCE_STATES,
}

impl Read {
    fn new(
        device: &Device,
        range: Range<usize>,
        declaration: &D3D12_RESOURCE_DESC,
        native_desc: &D3D12_RESOURCE_DESC,
        state: D3D12_RESOURCE_STATES,
        first_layer: u16,
        first_mip: u8,
    ) -> Result<Self, i32> {
        let layout = Layout::new(declaration)?;
        let layers = if native_desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D {
            1
        } else {
            u32::from(native_desc.DepthOrArraySize)
        };
        let view_mips = u32::from(native_desc.MipLevels);
        let subresources = Subresources {
            first_layer: u32::from(first_layer),
            first_mip: u32::from(first_mip),
            source_mips: u32::from(declaration.MipLevels),
            view_mips,
        };
        let (footprints, bytes) = footprints(device, native_desc, layers * view_mips, subresources)
            .ok_or(E_INVALIDARG)?;
        let mut scratch = Vec::new();
        scratch
            .try_reserve_exact(range.len())
            .map_err(|_| E_OUTOFMEMORY)?;
        scratch.resize(range.len(), 0);
        let heap = resource::heap_properties(D3D12_HEAP_TYPE_DEFAULT);
        let native = resource::committed_on(&device.host, &heap, native_desc, state, None)?;
        let upload = upload::upload_buffer(&device.host, bytes as u64)?;
        Ok(Self {
            range,
            scratch: Mutex::new(scratch),
            layout,
            footprints,
            bytes,
            upload,
            native,
            state,
        })
    }

    pub(super) fn range(&self) -> Range<usize> {
        self.range.clone()
    }

    pub(super) fn refresh(&self) -> Result<(), i32> {
        let mut scratch = self.scratch.lock().map_err(|_| E_FAIL)?;
        upload::read_graphics(self.range.start, &mut scratch)?;
        let empty = D3D12_RANGE::default();
        let mut target: *mut c_void = ptr::null_mut();
        unsafe { self.upload.Map(0, Some(&empty), Some(&mut target)) }
            .map_err(|err| err.code().0)?;
        let status = NonNull::new(target).ok_or(E_FAIL).and_then(|target| {
            for footprint in &self.footprints {
                let status = unsafe {
                    self.layout.untile(
                        &scratch,
                        target
                            .cast::<u8>()
                            .as_ptr()
                            .add(footprint.place.Offset as usize),
                        footprint.source_subresource,
                        footprint.place.Footprint.RowPitch,
                        footprint.slice_pitch,
                    )
                };
                if status != S_OK {
                    return Err(status);
                }
            }
            Ok(())
        });
        let written = D3D12_RANGE {
            Begin: 0,
            End: if target.is_null() { 0 } else { self.bytes },
        };
        unsafe { self.upload.Unmap(0, Some(&written)) };
        status
    }

    pub(super) fn record_copy(&self, list: &ID3D12GraphicsCommandList) {
        super::command_list::upload_texture(
            list,
            &self.native,
            self.state,
            &self.upload,
            self.footprints.iter().map(|footprint| footprint.place),
        );
    }
}
