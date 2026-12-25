use std::{ffi::c_void, ops::Range, ptr};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_TYPE_UPLOAD, D3D12_RANGE, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ID3D12Device,
    ID3D12Resource,
};
use windows_sys::Win32::Foundation::{E_FAIL, S_OK};

use super::{device::Device, resource};

#[link(name = "xmem", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngReadGraphicsRange(address: usize, bytes: usize, out: *mut c_void) -> i32;
}

#[derive(Clone)]
pub(super) struct AddressRead {
    pub resource: ID3D12Resource,
    address: usize,
    bytes: usize,
}

impl AddressRead {
    pub(super) fn new(device: &Device, address: usize, bytes: usize) -> Result<Self, i32> {
        Self::new_on(&device.host, address, bytes)
    }

    pub(super) fn new_on(device: &ID3D12Device, address: usize, bytes: usize) -> Result<Self, i32> {
        let resource = upload_buffer(device, bytes as u64)?;
        Ok(Self {
            resource,
            address,
            bytes,
        })
    }

    pub(super) fn range(&self) -> Range<usize> {
        self.address..self.address + self.bytes
    }

    pub(super) fn refresh(&self) -> Result<(), i32> {
        let mut mapped = ptr::null_mut();
        let empty = D3D12_RANGE::default();
        unsafe { self.resource.Map(0, Some(&empty), Some(&mut mapped)) }
            .map_err(|error| error.code().0)?;
        let status = if mapped.is_null() {
            E_FAIL
        } else {
            unsafe { SxngReadGraphicsRange(self.address, self.bytes, mapped) }
        };
        let written = D3D12_RANGE {
            Begin: 0,
            End: if mapped.is_null() { 0 } else { self.bytes },
        };
        unsafe { self.resource.Unmap(0, Some(&written)) };
        if status == S_OK { Ok(()) } else { Err(status) }
    }
}

pub(super) fn read_graphics(address: usize, target: &mut [u8]) -> Result<(), i32> {
    let status =
        unsafe { SxngReadGraphicsRange(address, target.len(), target.as_mut_ptr().cast()) };
    if status == S_OK { Ok(()) } else { Err(status) }
}

pub(super) fn upload_buffer(device: &ID3D12Device, bytes: u64) -> Result<ID3D12Resource, i32> {
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: bytes,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let heap = resource::heap_properties(D3D12_HEAP_TYPE_UPLOAD);
    resource::committed_on(
        device,
        &heap,
        &desc,
        D3D12_RESOURCE_STATE_GENERIC_READ,
        None,
    )
}

pub(super) fn upload_data(device: &Device, data: &[u8]) -> Result<ID3D12Resource, i32> {
    let buffer = upload_buffer(&device.host, data.len() as u64)?;
    let mut mapped = ptr::null_mut();
    let empty = D3D12_RANGE::default();
    unsafe { buffer.Map(0, Some(&empty), Some(&mut mapped)) }.map_err(|error| error.code().0)?;
    if mapped.is_null() {
        unsafe { buffer.Unmap(0, Some(&empty)) };
        return Err(E_FAIL);
    }
    unsafe {
        ptr::copy_nonoverlapping(data.as_ptr(), mapped.cast(), data.len());
        buffer.Unmap(
            0,
            Some(&D3D12_RANGE {
                Begin: 0,
                End: data.len(),
            }),
        );
    }
    Ok(buffer)
}
