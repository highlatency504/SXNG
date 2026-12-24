use std::ffi::c_void;

use windows::Win32::Graphics::Direct3D12::{
    D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT, D3D12_RESOURCE_ALLOCATION_INFO,
    D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_BUFFER,
};
use windows_sys::Win32::Foundation::S_OK;

use super::device::Device;

const BUFFER_ALIGNMENT: u64 = D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT as u64;
const INVALID: D3D12_RESOURCE_ALLOCATION_INFO = D3D12_RESOURCE_ALLOCATION_INFO {
    SizeInBytes: u64::MAX,
    Alignment: 0,
};

const _: () = {
    assert!(size_of::<D3D12_RESOURCE_DESC>() == 56);
    assert!(size_of::<D3D12_RESOURCE_ALLOCATION_INFO>() == 16);
};

#[link(name = "xg_xs", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngTextureStorage(
        desc: *const c_void,
        allocation: *mut D3D12_RESOURCE_ALLOCATION_INFO,
    ) -> i32;
}

pub(super) unsafe extern "system" fn resource_info(
    out: *mut D3D12_RESOURCE_ALLOCATION_INFO,
    _: *const Device,
    node_mask: u32,
    count: u32,
    descs: *const D3D12_RESOURCE_DESC,
) -> *mut D3D12_RESOURCE_ALLOCATION_INFO {
    if out.is_null() || !out.is_aligned() {
        return out;
    }
    let result = if node_mask > 1 || (count != 0 && descs.is_null()) {
        INVALID
    } else {
        let descs = (0..count).map(|index| unsafe { descs.add(index as usize).read_unaligned() });
        place(descs).unwrap_or(INVALID)
    };
    unsafe { out.write(result) };
    out
}

fn place(
    descs: impl Iterator<Item = D3D12_RESOURCE_DESC>,
) -> Option<D3D12_RESOURCE_ALLOCATION_INFO> {
    let mut total = D3D12_RESOURCE_ALLOCATION_INFO {
        SizeInBytes: 0,
        Alignment: BUFFER_ALIGNMENT,
    };
    for desc in descs {
        let item = footprint(&desc)?;
        total.SizeInBytes = total
            .SizeInBytes
            .checked_next_multiple_of(item.Alignment)?
            .checked_add(item.SizeInBytes)?;
        total.Alignment = total.Alignment.max(item.Alignment);
    }
    Some(total)
}

pub(super) fn footprint(desc: &D3D12_RESOURCE_DESC) -> Option<D3D12_RESOURCE_ALLOCATION_INFO> {
    if desc.Alignment != 0 && !desc.Alignment.is_power_of_two() {
        return None;
    }
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_BUFFER {
        if desc.Width == 0 {
            return None;
        }
        return Some(D3D12_RESOURCE_ALLOCATION_INFO {
            SizeInBytes: desc.Width.checked_next_multiple_of(BUFFER_ALIGNMENT)?,
            Alignment: desc.Alignment.max(BUFFER_ALIGNMENT),
        });
    }
    let layout = texture_storage(desc)?;
    let alignment = layout.Alignment.max(desc.Alignment);
    Some(D3D12_RESOURCE_ALLOCATION_INFO {
        SizeInBytes: layout.SizeInBytes.checked_next_multiple_of(alignment)?,
        Alignment: alignment,
    })
}

pub(super) fn texture_storage(
    desc: &D3D12_RESOURCE_DESC,
) -> Option<D3D12_RESOURCE_ALLOCATION_INFO> {
    let mut layout = D3D12_RESOURCE_ALLOCATION_INFO::default();
    if unsafe { SxngTextureStorage((desc as *const D3D12_RESOURCE_DESC).cast(), &mut layout) }
        != S_OK
        || !layout.Alignment.is_power_of_two()
        || layout.SizeInBytes == 0
    {
        return None;
    }
    Some(layout)
}
