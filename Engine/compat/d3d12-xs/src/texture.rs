use windows::Win32::Graphics::{
    Direct3D12::*,
    Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC},
};
use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL};

use super::device::Device;

const UNORDERED: i32 = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0;
const RENDER_TARGET: i32 = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET.0;
const DEPTH_STENCIL: i32 = D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0;
const DENY_SHADER_RESOURCE: i32 = D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE.0;
pub(super) const GUEST_TEXTURE_PLACEMENT_HINTS: i32 = 0x0030_0000;
const ADDRESSED_GUEST_FLAGS: i32 = GUEST_TEXTURE_PLACEMENT_HINTS | 0x04c0_0000;
const SUPPORTED_FLAGS: [i32; 6] = [
    0,
    UNORDERED,
    RENDER_TARGET,
    RENDER_TARGET | UNORDERED,
    DEPTH_STENCIL,
    DEPTH_STENCIL | DENY_SHADER_RESOURCE,
];
const INITIAL_STATES: [i32; 13] = [
    0, 0x4, 0x8, 0x10, 0x20, 0x40, 0x80, 0xc0, 0x400, 0x800, 0xac3, 0x1000, 0x2000,
];

pub(super) fn state_for_layout(layout: D3D12_BARRIER_LAYOUT) -> Option<D3D12_RESOURCE_STATES> {
    Some(match layout {
        D3D12_BARRIER_LAYOUT_COMMON => D3D12_RESOURCE_STATE_COMMON,
        D3D12_BARRIER_LAYOUT_GENERIC_READ => D3D12_RESOURCE_STATE_GENERIC_READ,
        D3D12_BARRIER_LAYOUT_RENDER_TARGET => D3D12_RESOURCE_STATE_RENDER_TARGET,
        D3D12_BARRIER_LAYOUT_UNORDERED_ACCESS => D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_WRITE => D3D12_RESOURCE_STATE_DEPTH_WRITE,
        D3D12_BARRIER_LAYOUT_DEPTH_STENCIL_READ => D3D12_RESOURCE_STATE_DEPTH_READ,
        D3D12_BARRIER_LAYOUT_SHADER_RESOURCE => D3D12_RESOURCE_STATE_ALL_SHADER_RESOURCE,
        D3D12_BARRIER_LAYOUT_COPY_SOURCE => D3D12_RESOURCE_STATE_COPY_SOURCE,
        D3D12_BARRIER_LAYOUT_COPY_DEST => D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_BARRIER_LAYOUT_RESOLVE_SOURCE => D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
        D3D12_BARRIER_LAYOUT_RESOLVE_DEST => D3D12_RESOURCE_STATE_RESOLVE_DEST,
        _ => return None,
    })
}

pub(super) fn state_allowed(flags: D3D12_RESOURCE_FLAGS, state: i32) -> bool {
    let flags = flags.0;
    match state {
        0 | 0x400 | 0x800 => true,
        0x40 | 0x80 | 0xc0 => flags & DENY_SHADER_RESOURCE == 0,
        0xac3 => flags & (DENY_SHADER_RESOURCE | DEPTH_STENCIL) == 0,
        0x8 => flags & UNORDERED != 0,
        0x4 => flags & RENDER_TARGET != 0,
        0x10 | 0x20 => flags & DEPTH_STENCIL != 0,
        0x1000 | 0x2000 => flags & DEPTH_STENCIL == 0,
        _ => false,
    }
}

pub(super) fn is_depth(desc: &D3D12_RESOURCE_DESC) -> bool {
    desc.Flags.0 & DEPTH_STENCIL != 0
}

pub(super) fn addressed_native_desc(mut desc: D3D12_RESOURCE_DESC) -> D3D12_RESOURCE_DESC {
    desc.Alignment = 0;
    desc.Layout = D3D12_TEXTURE_LAYOUT_UNKNOWN;
    desc.Flags.0 &= !ADDRESSED_GUEST_FLAGS;
    desc
}

pub(super) fn copy_desc(desc: D3D12_RESOURCE_DESC) -> D3D12_RESOURCE_DESC {
    if matches!(
        desc.Dimension,
        D3D12_RESOURCE_DIMENSION_TEXTURE2D | D3D12_RESOURCE_DIMENSION_TEXTURE3D
    ) && desc.Flags.0 & ADDRESSED_GUEST_FLAGS != 0
    {
        addressed_native_desc(desc)
    } else {
        desc
    }
}

pub(super) fn validate(
    device: &Device,
    heap: D3D12_HEAP_TYPE,
    desc: &D3D12_RESOURCE_DESC,
    state: i32,
    clear: Option<&D3D12_CLEAR_VALUE>,
) -> Result<(), i32> {
    if heap != D3D12_HEAP_TYPE_DEFAULT
        || !SUPPORTED_FLAGS.contains(&desc.Flags.0)
        || desc.Layout != D3D12_TEXTURE_LAYOUT_UNKNOWN
        || !matches!(desc.SampleDesc.Count, 1 | 2 | 4 | 8)
        || desc.SampleDesc.Quality != 0
        || !INITIAL_STATES.contains(&state)
        || plane_count(device, desc.Format) != Some(planes(desc))
        || (planes(desc) == 2 && !is_depth(desc))
    {
        return Err(E_NOTIMPL);
    }
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D {
        let limit = D3D12_REQ_TEXTURE3D_U_V_OR_W_DIMENSION;
        let largest = desc
            .Width
            .max(u64::from(desc.Height))
            .max(u64::from(desc.DepthOrArraySize));
        let max_mips = u64::BITS - largest.leading_zeros();
        if largest > u64::from(limit)
            || u32::from(desc.MipLevels) > max_mips
            || desc.SampleDesc.Count != 1
            || is_depth(desc)
        {
            return Err(E_INVALIDARG);
        }
    }
    if desc.Width == 0
        || desc.Width > u64::from(D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION)
        || desc.Height == 0
        || desc.Height > D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION
        || desc.DepthOrArraySize == 0
        || (desc.SampleDesc.Count > 1
            && (desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
                || desc.MipLevels != 1
                || desc.Flags.0 & UNORDERED != 0
                || desc.Flags.0 & (RENDER_TARGET | DEPTH_STENCIL) == 0))
        || !state_allowed(desc.Flags, state)
        || clear.is_some_and(|clear| !valid_clear(desc, clear))
    {
        return Err(E_INVALIDARG);
    }
    Ok(())
}

fn valid_clear(desc: &D3D12_RESOURCE_DESC, clear: &D3D12_CLEAR_VALUE) -> bool {
    if TYPELESS.contains(&clear.Format.0) || !copy_compatible(clear.Format, desc.Format) {
        return false;
    }
    if is_depth(desc) {
        let depth = unsafe { clear.Anonymous.DepthStencil }.Depth;
        depth_view(clear.Format) && (0.0..=1.0).contains(&depth)
    } else {
        desc.Flags.0 & RENDER_TARGET != 0
            && unsafe { clear.Anonymous.Color }
                .iter()
                .all(|value| !value.is_nan())
    }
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

const TYPELESS: [i32; 22] = [
    1, 5, 9, 15, 19, 23, 27, 33, 39, 44, 48, 53, 60, 70, 73, 76, 79, 82, 90, 92, 94, 97,
];
const DEPTH_ONLY: [i32; 2] = [40, 55];
const DEPTH_WITH_STENCIL: [i32; 2] = [20, 45];
const STENCIL_GROUPS: [i32; 2] = [19, 44];
const BLOCK_COMPRESSED: [i32; 7] = [70, 73, 76, 79, 82, 94, 97];

fn group(format: DXGI_FORMAT) -> i32 {
    match format.0 {
        2..=4 => 1,
        6..=8 => 5,
        10..=14 => 9,
        16..=18 => 15,
        20..=22 => 19,
        24..=25 => 23,
        28..=32 => 27,
        34..=38 => 33,
        40..=43 => 39,
        45..=47 => 44,
        49..=52 => 48,
        54..=59 => 53,
        61..=64 => 60,
        71..=72 => 70,
        74..=75 => 73,
        77..=78 => 76,
        80..=81 => 79,
        83..=84 => 82,
        87 | 91 => 90,
        88 | 93 => 92,
        95..=96 => 94,
        98..=99 => 97,
        other => other,
    }
}

pub(super) fn view_format(resource: DXGI_FORMAT, view: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    if TYPELESS.contains(&resource.0) {
        (view != resource && group(view) == resource.0 && !depth_view(view)).then_some(view)
    } else {
        (!depth_view(resource) && (view.0 == 0 || view == resource)).then_some(resource)
    }
}

pub(super) fn depth_format(resource: DXGI_FORMAT, view: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    if TYPELESS.contains(&resource.0) {
        (depth_view(view) && group(view) == resource.0).then_some(view)
    } else {
        (depth_view(resource) && (view.0 == 0 || view == resource)).then_some(resource)
    }
}

fn depth_view(format: DXGI_FORMAT) -> bool {
    DEPTH_ONLY.contains(&format.0) || DEPTH_WITH_STENCIL.contains(&format.0)
}

pub(super) fn has_stencil(format: DXGI_FORMAT) -> bool {
    STENCIL_GROUPS.contains(&group(format))
}

pub(super) fn planes(desc: &D3D12_RESOURCE_DESC) -> u8 {
    if has_stencil(desc.Format) { 2 } else { 1 }
}

pub(super) fn copy_format(
    device: &Device,
    desc: &D3D12_RESOURCE_DESC,
    subresource: u32,
) -> Option<DXGI_FORMAT> {
    if planes(desc) == 1 {
        return Some(desc.Format);
    }
    let mut layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
    let mut total = 0;
    unsafe {
        device.host.GetCopyableFootprints(
            &copy_desc(*desc),
            subresource,
            1,
            0,
            Some(&mut layout),
            None,
            None,
            Some(&mut total),
        )
    };
    (total != u64::MAX).then_some(layout.Footprint.Format)
}

pub(super) fn copy_compatible(first: DXGI_FORMAT, second: DXGI_FORMAT) -> bool {
    group(first) == group(second)
}

pub(super) fn block_extent(format: DXGI_FORMAT) -> [u32; 2] {
    if BLOCK_COMPRESSED.contains(&group(format)) {
        [4, 4]
    } else if matches!(format.0, 68 | 69 | 107..=109) {
        [2, 1]
    } else if format.0 == 66 {
        [8, 1]
    } else {
        [1, 1]
    }
}

pub(super) fn array_layers(desc: &D3D12_RESOURCE_DESC) -> u32 {
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D {
        1
    } else {
        u32::from(desc.DepthOrArraySize)
    }
}

pub(super) fn subresource_count(desc: &D3D12_RESOURCE_DESC) -> u32 {
    u32::from(desc.MipLevels) * array_layers(desc) * u32::from(planes(desc))
}

pub(super) fn extent(desc: &D3D12_RESOURCE_DESC, subresource: u32) -> Option<[u32; 2]> {
    if desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D
        || subresource >= subresource_count(desc)
    {
        return None;
    }
    let mip = subresource % u32::from(desc.MipLevels);
    let block = block_extent(desc.Format);
    Some([
        (desc.Width as u32 >> mip).max(1).next_multiple_of(block[0]),
        (desc.Height >> mip).max(1).next_multiple_of(block[1]),
    ])
}

pub(super) fn footprint_bytes(
    device: &Device,
    footprint: &D3D12_SUBRESOURCE_FOOTPRINT,
) -> Option<u64> {
    let block = block_extent(footprint.Format);
    if footprint.Width == 0
        || footprint.Height == 0
        || footprint.Width > D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION
        || footprint.Height > D3D12_REQ_TEXTURE2D_U_OR_V_DIMENSION
        || footprint.Depth != 1
        || !footprint.Width.is_multiple_of(block[0])
        || !footprint.Height.is_multiple_of(block[1])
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
