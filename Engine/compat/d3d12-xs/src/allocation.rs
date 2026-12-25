use std::{ffi::c_void, ptr};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT, D3D12_RESOURCE_ALLOCATION_INFO,
    D3D12_RESOURCE_ALLOCATION_INFO1, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DESC1,
    D3D12_RESOURCE_DIMENSION_BUFFER, D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT,
};
use windows_sys::Win32::Foundation::S_OK;

use super::{device::Device, resource::base_descriptor};

const BUFFER_ALIGNMENT: u64 = D3D12_DEFAULT_RESOURCE_PLACEMENT_ALIGNMENT as u64;
const SMALL_ALIGNMENT: u64 = D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT as u64;
const INVALID: D3D12_RESOURCE_ALLOCATION_INFO = D3D12_RESOURCE_ALLOCATION_INFO {
    SizeInBytes: u64::MAX,
    Alignment: 0,
};

const _: () = {
    assert!(size_of::<D3D12_RESOURCE_DESC>() == 56);
    assert!(size_of::<D3D12_RESOURCE_DESC1>() == 64);
    assert!(size_of::<D3D12_RESOURCE_ALLOCATION_INFO>() == 16);
    assert!(size_of::<D3D12_RESOURCE_ALLOCATION_INFO1>() == 24);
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
        place(descs, |_| {}).unwrap_or(INVALID)
    };
    unsafe { out.write(result) };
    out
}

pub(super) unsafe extern "system" fn resource_info2(
    total: *mut D3D12_RESOURCE_ALLOCATION_INFO,
    _: *const Device,
    node_mask: u32,
    count: u32,
    descs: *const D3D12_RESOURCE_DESC1,
    details: *mut D3D12_RESOURCE_ALLOCATION_INFO1,
) -> *mut D3D12_RESOURCE_ALLOCATION_INFO {
    if total.is_null() || !total.is_aligned() {
        return total;
    }
    let mut entries = Vec::new();
    let wants_details = !details.is_null() && count != 0;
    let valid = node_mask <= 1
        && (count == 0 || !descs.is_null())
        && (!wants_details
            || (details.is_aligned() && entries.try_reserve_exact(count as usize).is_ok()));
    let result = if valid {
        let descs = (0..count).map(|index| {
            let desc = unsafe { descs.add(index as usize).read_unaligned() };
            base_descriptor(&desc)
        });
        place(descs, |item| {
            if wants_details {
                entries.push(item);
            }
        })
    } else {
        None
    };
    if result.is_some() && wants_details {
        unsafe { ptr::copy_nonoverlapping(entries.as_ptr(), details, entries.len()) };
    }
    unsafe { total.write(result.unwrap_or(INVALID)) };
    total
}

fn place(
    descs: impl Iterator<Item = D3D12_RESOURCE_DESC>,
    mut report: impl FnMut(D3D12_RESOURCE_ALLOCATION_INFO1),
) -> Option<D3D12_RESOURCE_ALLOCATION_INFO> {
    let mut total = D3D12_RESOURCE_ALLOCATION_INFO::default();
    for desc in descs {
        let item = footprint(&desc)?;
        let offset = total.SizeInBytes.checked_next_multiple_of(item.Alignment)?;
        total.SizeInBytes = offset.checked_add(item.SizeInBytes)?;
        let group_alignment = if desc.Alignment == SMALL_ALIGNMENT {
            item.Alignment
        } else {
            item.Alignment.max(BUFFER_ALIGNMENT)
        };
        total.Alignment = total.Alignment.max(group_alignment);
        report(D3D12_RESOURCE_ALLOCATION_INFO1 {
            Offset: offset,
            Alignment: item.Alignment,
            SizeInBytes: item.SizeInBytes,
        });
    }
    if total.Alignment == 0 {
        total.Alignment = BUFFER_ALIGNMENT;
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
