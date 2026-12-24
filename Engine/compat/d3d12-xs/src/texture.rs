use windows::Win32::Graphics::{
    Direct3D12::*,
    Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC},
};
use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL};

use super::device::Device;

const GUEST_STATES: [i32; 6] = [0, 0x8, 0x40, 0x400, 0x800, 0xac3];

pub(super) fn validate(
    device: &Device,
    heap: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: i32,
) -> Result<(), i32> {
    let writable = desc.Flags == D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
    if heap != D3D12_HEAP_TYPE_DEFAULT
        || !(writable || desc.Flags == D3D12_RESOURCE_FLAG_NONE)
        || desc.Layout != D3D12_TEXTURE_LAYOUT_UNKNOWN
        || desc.SampleDesc.Count != 1
        || desc.SampleDesc.Quality != 0
        || !GUEST_STATES.contains(&state)
        || plane_count(device, desc.Format) != Some(1)
    {
        return Err(E_NOTIMPL);
    }
    if desc.Width == 0
        || desc.Width > u64::from(D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION)
        || desc.Height == 0
        || desc.Height > D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION
        || desc.DepthOrArraySize == 0
        || (state == D3D12_RESOURCE_STATE_UNORDERED_ACCESS.0 && !writable)
    {
        return Err(E_INVALIDARG);
    }
    Ok(())
}

fn plane_count(device: &Device, format: DXGI_FORMAT) -> Option<u8> {
    let mut info = D3D12_FEATURE_DATA_FORMAT_INFO {
        Format: format,
        PlaneCount: 0,
    };
    unsafe {
        device.host.CheckFeatureSupport(
            D3D12_FEATURE_FORMAT_INFO,
            (&raw mut info).cast(),
            size_of_val(&info) as u32,
        )
    }
    .ok()?;
    Some(info.PlaneCount)
}

pub(super) fn supports(
    device: &Device,
    format: DXGI_FORMAT,
    required: D3D12_FORMAT_SUPPORT1,
) -> bool {
    let mut support = D3D12_FEATURE_DATA_FORMAT_SUPPORT {
        Format: format,
        ..Default::default()
    };
    unsafe {
        device.host.CheckFeatureSupport(
            D3D12_FEATURE_FORMAT_SUPPORT,
            (&raw mut support).cast(),
            size_of_val(&support) as u32,
        )
    }
    .is_ok()
        && support.Support1.0 & required.0 == required.0
}

const TYPELESS: [i32; 18] = [
    1, 9, 15, 23, 27, 33, 39, 48, 53, 60, 70, 73, 76, 79, 82, 90, 94, 97,
];
const DEPTH_ONLY: [i32; 2] = [40, 55];
const BLOCK_COMPRESSED: [i32; 7] = [70, 73, 76, 79, 82, 94, 97];

fn group(format: DXGI_FORMAT) -> i32 {
    match format.0 {
        2..=4 => 1,
        10..=14 => 9,
        16..=18 => 15,
        24..=25 => 23,
        28..=32 => 27,
        34..=38 => 33,
        40..=43 => 39,
        49..=52 => 48,
        54..=59 => 53,
        61..=64 => 60,
        71..=72 => 70,
        74..=75 => 73,
        77..=78 => 76,
        80..=81 => 79,
        83..=84 => 82,
        87 | 91 => 90,
        95..=96 => 94,
        98..=99 => 97,
        other => other,
    }
}

pub(super) fn view_format(resource: DXGI_FORMAT, view: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    if TYPELESS.contains(&resource.0) {
        (view != resource && group(view) == resource.0 && !DEPTH_ONLY.contains(&view.0))
            .then_some(view)
    } else {
        (view.0 == 0 || view == resource).then_some(resource)
    }
}

pub(super) fn copy_compatible(first: DXGI_FORMAT, second: DXGI_FORMAT) -> bool {
    group(first) == group(second)
}

pub(super) fn block_size(format: DXGI_FORMAT) -> u32 {
    if BLOCK_COMPRESSED.contains(&group(format)) {
        4
    } else {
        1
    }
}

pub(super) fn subresource_count(desc: &D3D12_RESOURCE_DESC) -> u32 {
    u32::from(desc.MipLevels) * u32::from(desc.DepthOrArraySize)
}

pub(super) fn extent(desc: &D3D12_RESOURCE_DESC, subresource: u32) -> Option<[u32; 2]> {
    if subresource >= subresource_count(desc) {
        return None;
    }
    let mip = subresource % u32::from(desc.MipLevels);
    let block = block_size(desc.Format);
    Some([
        (desc.Width as u32 >> mip).max(1).next_multiple_of(block),
        (desc.Height >> mip).max(1).next_multiple_of(block),
    ])
}

pub(super) fn footprint_bytes(
    device: &Device,
    footprint: &D3D12_SUBRESOURCE_FOOTPRINT,
) -> Option<u64> {
    if footprint.Width == 0
        || footprint.Height == 0
        || footprint.Width > D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION
        || footprint.Height > D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION
        || footprint.Depth != 1
        || !footprint.Width.is_multiple_of(block_size(footprint.Format))
        || !footprint
            .Height
            .is_multiple_of(block_size(footprint.Format))
        || !footprint
            .RowPitch
            .is_multiple_of(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT)
        || plane_count(device, footprint.Format) != Some(1)
    {
        return None;
    }
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: u64::from(footprint.Width),
        Height: footprint.Height,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: footprint.Format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    };
    let (mut rows, mut row_bytes, mut total) = (0, 0, 0);
    unsafe {
        device.host.GetCopyableFootprints(
            &desc,
            0,
            1,
            0,
            None,
            Some(&mut rows),
            Some(&mut row_bytes),
            Some(&mut total),
        )
    };
    if total == u64::MAX || rows == 0 || row_bytes > u64::from(footprint.RowPitch) {
        return None;
    }
    u64::from(footprint.RowPitch)
        .checked_mul(u64::from(rows - 1))?
        .checked_add(row_bytes)
}
