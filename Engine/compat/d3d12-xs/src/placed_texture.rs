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
    Plane = 0,
    Volume = 1,
    Cube = 2,
}

pub(super) struct View {
    address: usize,
    width: u32,
    height: u16,
    depth_or_array: u16,
    shape: Shape,
    format: DXGI_FORMAT,
    layout: D3D12_TEXTURE_LAYOUT,
    mapping: u32,
}

impl View {
    pub(super) unsafe fn from_guest(declaration: *const u32, words: *const u32) -> Option<Self> {
        let declaration = unsafe { declaration.cast::<D3D12_RESOURCE_DESC>().read_unaligned() };
        if declaration.Alignment != 0
            || declaration.MipLevels != 1
            || declaration.SampleDesc.Count != 1
            || declaration.SampleDesc.Quality != 0
            || declaration.Flags.0 & !PLACEMENT_FLAGS != 0
        {
            return None;
        }
        let words = unsafe { words.cast::<[u32; 12]>().read() };
        let view = D3D12_SRV_DIMENSION(words[1] as i32);
        let shape = match (declaration.Dimension, view) {
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_SRV_DIMENSION_TEXTURE2D)
                if declaration.DepthOrArraySize == 1 && words[7] == 0 =>
            {
                Shape::Plane
            }
            (D3D12_RESOURCE_DIMENSION_TEXTURE3D, D3D12_SRV_DIMENSION_TEXTURE3D)
                if declaration.DepthOrArraySize != 0 =>
            {
                Shape::Volume
            }
            (D3D12_RESOURCE_DIMENSION_TEXTURE2D, D3D12_SRV_DIMENSION_TEXTURECUBE)
                if declaration.DepthOrArraySize == CUBE_FACES
                    && declaration.Width == u64::from(declaration.Height) =>
            {
                Shape::Cube
            }
            _ => return None,
        };
        if words[0] != declaration.Format.0 as u32 || words[4..7] != [0, 1, 0] {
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
        })
    }

    pub(super) fn from_record(words: [u32; 8]) -> Option<Self> {
        let shape = match words[6] >> 16 {
            0 => Shape::Plane,
            1 => Shape::Volume,
            2 => Shape::Cube,
            _ => return None,
        };
        Some(Self {
            address: (u64::from(words[1]) | u64::from(words[2]) << 32) as usize,
            width: words[3],
            height: words[4] as u16,
            depth_or_array: (words[4] >> 16) as u16,
            shape,
            format: DXGI_FORMAT(words[5] as i32),
            layout: D3D12_TEXTURE_LAYOUT(i32::from(words[6] as u16)),
            mapping: words[7],
        })
    }

    pub(super) fn record(&self) -> [u32; 8] {
        [
            TAG,
            self.address as u32,
            (self.address as u64 >> 32) as u32,
            self.width,
            u32::from(self.height) | (u32::from(self.depth_or_array) << 16),
            self.format.0 as u32,
            self.layout.0 as u32 | ((self.shape as u32) << 16),
            self.mapping,
        ]
    }

    fn desc(&self, layout: D3D12_TEXTURE_LAYOUT) -> D3D12_RESOURCE_DESC {
        let dimension = match self.shape {
            Shape::Plane | Shape::Cube => D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Shape::Volume => D3D12_RESOURCE_DIMENSION_TEXTURE3D,
        };
        D3D12_RESOURCE_DESC {
            Dimension: dimension,
            Width: u64::from(self.width),
            Height: u32::from(self.height),
            DepthOrArraySize: self.depth_or_array,
            MipLevels: 1,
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
            Shape::Plane if self.depth_or_array == 1 => D3D12_FORMAT_SUPPORT1_TEXTURE2D,
            Shape::Volume
                if self
                    .width
                    .max(u32::from(self.height))
                    .max(u32::from(self.depth_or_array))
                    <= D3D12_REQ_TEXTURE3D_U_V_OR_W_DIMENSION =>
            {
                D3D12_FORMAT_SUPPORT1_TEXTURE3D
            }
            Shape::Cube
                if self.depth_or_array == CUBE_FACES && self.width == u32::from(self.height) =>
            {
                D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_TEXTURECUBE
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
        let layout = Layout::new(&self.desc(self.layout))?;
        let native_desc = self.desc(D3D12_TEXTURE_LAYOUT_UNKNOWN);
        let heap = resource::heap_properties(D3D12_HEAP_TYPE_DEFAULT);
        texture::validate(device, heap.Type, &native_desc, state.0, None)?;
        let count = match self.shape {
            Shape::Plane | Shape::Volume => 1,
            Shape::Cube => usize::from(CUBE_FACES),
        };
        let mut footprints = [D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); CUBE_FACES as usize];
        let mut upload_bytes = 0;
        let mut rows = [0; CUBE_FACES as usize];
        let mut row_bytes = [0; CUBE_FACES as usize];
        unsafe {
            device.host.GetCopyableFootprints(
                &native_desc,
                0,
                count as u32,
                0,
                Some(footprints.as_mut_ptr()),
                Some(rows.as_mut_ptr()),
                Some(row_bytes.as_mut_ptr()),
                Some(&mut upload_bytes),
            )
        };
        let bytes = usize::try_from(upload_bytes).map_err(|_| E_INVALIDARG)?;
        if upload_bytes == u64::MAX || bytes == 0 {
            return Err(E_INVALIDARG);
        }
        let mut slice_pitches = [0; CUBE_FACES as usize];
        for index in 0..count {
            let footprint = footprints[index];
            let pitch = footprint.Footprint.RowPitch;
            let slice_pitch = pitch.checked_mul(rows[index]).ok_or(E_INVALIDARG)?;
            let last_slice = footprint
                .Footprint
                .Depth
                .checked_sub(1)
                .ok_or(E_INVALIDARG)?;
            let last_row = rows[index].checked_sub(1).ok_or(E_INVALIDARG)?;
            let end = footprint
                .Offset
                .checked_add(u64::from(slice_pitch) * u64::from(last_slice))
                .and_then(|offset| offset.checked_add(u64::from(pitch) * u64::from(last_row)))
                .and_then(|offset| offset.checked_add(row_bytes[index]))
                .ok_or(E_INVALIDARG)?;
            if row_bytes[index] == 0 || row_bytes[index] > u64::from(pitch) || end > upload_bytes {
                return Err(E_INVALIDARG);
            }
            slice_pitches[index] = slice_pitch;
        }
        let mut scratch = Vec::new();
        scratch
            .try_reserve_exact(range.len())
            .map_err(|_| E_OUTOFMEMORY)?;
        scratch.resize(range.len(), 0);
        let native = resource::committed_on(&device.host, &heap, &native_desc, state, None)?;
        let upload = upload::upload_buffer(&device.host, upload_bytes)?;
        let (dimension, data) = match self.shape {
            Shape::Plane => (
                D3D12_SRV_DIMENSION_TEXTURE2D,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D12_TEX2D_SRV {
                        MipLevels: 1,
                        ..Default::default()
                    },
                },
            ),
            Shape::Volume => (
                D3D12_SRV_DIMENSION_TEXTURE3D,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture3D: D3D12_TEX3D_SRV {
                        MipLevels: 1,
                        ..Default::default()
                    },
                },
            ),
            Shape::Cube => (
                D3D12_SRV_DIMENSION_TEXTURECUBE,
                D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                    TextureCube: D3D12_TEXCUBE_SRV {
                        MipLevels: 1,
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
                .CreateShaderResourceView(&native, Some(&desc), destination)
        };
        Ok(Read {
            range,
            scratch: Mutex::new(scratch),
            layout,
            footprints,
            slice_pitches,
            count,
            bytes,
            upload,
            native,
            state,
        })
    }
}

pub(super) struct Read {
    range: Range<usize>,
    scratch: Mutex<Vec<u8>>,
    layout: Layout,
    footprints: [D3D12_PLACED_SUBRESOURCE_FOOTPRINT; CUBE_FACES as usize],
    slice_pitches: [u32; CUBE_FACES as usize],
    count: usize,
    bytes: usize,
    upload: ID3D12Resource,
    native: ID3D12Resource,
    state: D3D12_RESOURCE_STATES,
}

impl Read {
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
            for (index, footprint) in self.footprints[..self.count].iter().enumerate() {
                let status = unsafe {
                    self.layout.untile(
                        &scratch,
                        target.cast::<u8>().as_ptr().add(footprint.Offset as usize),
                        index as u32,
                        footprint.Footprint.RowPitch,
                        self.slice_pitches[index],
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
            &self.footprints[..self.count],
        );
    }
}
