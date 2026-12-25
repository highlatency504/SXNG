use std::{ffi::c_void, ptr, sync::OnceLock};

use windows::{
    Win32::Graphics::{
        Direct3D::{D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_12_0},
        Direct3D12::{
            D3D12_FEATURE, D3D12_FEATURE_ARCHITECTURE, D3D12_FEATURE_D3D12_OPTIONS,
            D3D12_FEATURE_D3D12_OPTIONS2, D3D12_FEATURE_D3D12_OPTIONS12,
            D3D12_FEATURE_DATA_D3D12_OPTIONS2, D3D12_FEATURE_DATA_D3D12_OPTIONS12,
            D3D12_FEATURE_DATA_FEATURE_LEVELS, D3D12_FEATURE_FEATURE_LEVELS,
            D3D12_FEATURE_FORMAT_SUPPORT, D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS,
            D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE, D3D12_HEAP_TYPE_CUSTOM,
            D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_READBACK, D3D12_HEAP_TYPE_UPLOAD,
            ID3D12Device,
        },
        Dxgi::{
            CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            IDXGIAdapter1, IDXGIFactory6,
        },
    },
    core::{GUID as WindowsGuid, Interface, PCWSTR},
};
use windows_sys::{
    Win32::Foundation::{
        E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, LUID, S_FALSE, S_OK,
    },
    core::GUID,
};

use super::{
    allocator, command_list, compute, descriptor, fence, frame,
    object::{DEVICE, Header, IUNKNOWN, Vtable, same_interface, unsupported_slots},
    page_pool, queue, resource, samplers, submission, views,
};

const XBOX_DEVICE11: GUID = GUID::from_u128(0x5405c344_d457_444e_b4dd_2366e45aee39);
const XBOX_DEVICE: GUID = GUID::from_u128(0x189819f1_1db6_4b57_be54_1821339b85f7);
const INTERFACE_VERSION: u32 = 0x0002_0004;
const MORE_THAN_ONE_NODE: i32 = 0x887a_0004_u32 as i32;

pub(super) type HostCreate = unsafe extern "system" fn(
    *mut c_void,
    D3D_FEATURE_LEVEL,
    *const WindowsGuid,
    *mut *mut c_void,
) -> i32;
type Output = *mut *mut c_void;

#[repr(C)]
struct GuestHeader {
    object: Header<160>,
    null_constant_buffer: u64,
    out_of_line: [u32; 16],
}

#[repr(C)]
pub(super) struct Device {
    guest: GuestHeader,
    pub(super) host: ID3D12Device,
    enhanced_barriers: OnceLock<bool>,
    depth_bounds: OnceLock<bool>,
    pub(super) shading_rate: OnceLock<command_list::shading_rate::Capabilities>,
    pub(super) pipeline_factory: OnceLock<Result<sxng_pipeline::Factory, i32>>,
    pub(super) frame_clock: frame::FrameClock,
    pub(super) display_budget: super::display_budget::Pool,
    pub(super) page_pools: page_pool::Pools,
    pub(super) presentation: super::presentation::Presentation,
    pub(super) descriptors: descriptor::DescriptorHeaps,
    pub(super) views: views::ViewBook,
    pub(super) samplers: samplers::SamplerBook,
    pub(super) commands: submission::Commands,
    pub(super) bvh: OnceLock<super::bvh::Raytracing>,
}

impl Device {
    pub(super) fn supports_depth_bounds(&self) -> bool {
        *self.depth_bounds.get_or_init(|| {
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS2::default();
            let result = unsafe {
                self.host.CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS2,
                    (&raw mut options).cast(),
                    size_of_val(&options) as u32,
                )
            };
            result.is_ok() && options.DepthBoundsTestSupported.as_bool()
        })
    }

    pub(super) fn supports_enhanced_barriers(&self) -> bool {
        *self.enhanced_barriers.get_or_init(|| {
            let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS12::default();
            let result = unsafe {
                self.host.CheckFeatureSupport(
                    D3D12_FEATURE_D3D12_OPTIONS12,
                    (&raw mut options).cast(),
                    size_of_val(&options) as u32,
                )
            };
            result.is_ok() && options.EnhancedBarriersSupported.as_bool()
        })
    }
}

pub(super) struct DeviceRef(*mut Device);

impl DeviceRef {
    pub(super) unsafe fn acquire(device: *mut Device) -> Option<Self> {
        let vtable = device.cast::<*const Vtable<160>>();
        if vtable.is_null() || !vtable.is_aligned() || unsafe { vtable.read() } != &raw const VTABLE
        {
            return None;
        }
        Some(unsafe { Self::retain(device) })
    }

    pub(super) unsafe fn retain(device: *mut Device) -> Self {
        unsafe { retain(device) };
        Self(device)
    }

    pub(super) fn as_ptr(&self) -> *mut Device {
        self.0
    }

    pub(super) unsafe fn query(&self, iid: *const GUID, out: Output) -> i32 {
        if !out.is_aligned() || !iid.is_aligned() {
            return E_POINTER;
        }
        unsafe { query(self.0, iid, out) }
    }
}

impl Drop for DeviceRef {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

const _: () = {
    assert!(std::mem::offset_of!(GuestHeader, object) == 0);
    assert!(std::mem::offset_of!(GuestHeader, null_constant_buffer) == 0x10);
    assert!(std::mem::offset_of!(GuestHeader, out_of_line) == 0x18);
    assert!(size_of::<GuestHeader>() == 0x58);
    assert!(std::mem::offset_of!(Device, host) == 0x58);
    assert!(size_of::<D3D12_HEAP_PROPERTIES>() == 20);
    assert!(align_of::<D3D12_HEAP_PROPERTIES>() == 4);
};

static VTABLE: Vtable<160> = {
    let mut slots = unsupported_slots![DEVICE;
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47,
        48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70,
        71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93,
        94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112,
        113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130,
        131, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141, 142, 143, 144, 145, 146, 147, 148,
        149, 150, 151, 152, 153, 154, 155, 156, 157, 158, 159,
    ];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[6] = set_name as *const ();
    slots[7] = node_count as *const ();
    slots[8] = queue::create as *const ();
    slots[9] = allocator::create as *const ();
    slots[10] = super::graphics::create_pipeline as *const ();
    slots[11] = compute::create_pipeline as *const ();
    slots[13] = check_feature as *const ();
    slots[14] = descriptor::create_heap as *const ();
    slots[15] = descriptor::increment_size as *const ();
    slots[16] = compute::create_root as *const ();
    slots[17] = views::create_cbv as *const ();
    slots[18] = views::create_srv as *const ();
    slots[70] = views::create_placed_srv as *const ();
    slots[19] = views::create_uav as *const ();
    slots[20] = views::create_rtv as *const ();
    slots[21] = views::create_dsv as *const ();
    slots[22] = samplers::create as *const ();
    slots[23] = descriptor::copy_ranges as *const ();
    slots[24] = descriptor::copy_simple as *const ();
    slots[25] = super::allocation::resource_info as *const ();
    slots[26] = custom_heap_properties as *const ();
    slots[27] = resource::create_committed as *const ();
    slots[36] = fence::create as *const ();
    slots[38] = resource::copyable_footprints as *const ();
    slots[39] = super::query_heap::create as *const ();
    slots[41] = super::signature::create as *const ();
    slots[37] = removed_reason as *const ();
    slots[43] = adapter_luid as *const ();
    slots[48] = queue::create_x as *const ();
    slots[57] = compute::precompiled_unavailable as *const ();
    slots[61] = samplers::create_x as *const ();
    slots[62] = compute::create_pipeline_x as *const ();
    slots[67] = compute::precompiled_unavailable as *const ();
    slots[73] = command_list::create_x as *const ();
    slots[74] = page_pool::register as *const ();
    slots[75] = page_pool::unregister as *const ();
    slots[78] = frame::set_interval as *const ();
    slots[79] = frame::schedule as *const ();
    slots[80] = frame::wait as *const ();
    slots[81] = frame::statistics as *const ();
    slots[86] = super::graphics::create_stream as *const ();
    slots[108] = super::allocation::resource_info2 as *const ();
    slots[127] = resource::create_committed3 as *const ();
    slots[133] = resource::create_at_address as *const ();
    Vtable(slots)
};

fn device_interface(iid: &GUID) -> bool {
    same_interface(iid, &XBOX_DEVICE11) || same_interface(iid, &XBOX_DEVICE)
}

fn hardware_adapter() -> Result<IDXGIAdapter1, i32> {
    let factory: IDXGIFactory6 =
        unsafe { CreateDXGIFactory2(Default::default()) }.map_err(|error| error.code().0)?;
    for index in 0.. {
        let candidate: IDXGIAdapter1 = unsafe {
            factory.EnumAdapterByGpuPreference(index, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
        }
        .map_err(|error| error.code().0)?;
        let description = unsafe { candidate.GetDesc1() }.map_err(|error| error.code().0)?;
        if description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
            return Ok(candidate);
        }
    }
    unreachable!()
}

pub(super) unsafe fn create(parameters: *const u32, iid: *const GUID, out: Output) -> i32 {
    if !out.is_null() {
        unsafe { out.write(ptr::null_mut()) };
    }
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if parameters.is_null() {
        return E_INVALIDARG;
    }
    if !device_interface(iid) {
        return E_NOINTERFACE;
    }
    if unsafe { parameters.read_unaligned() } != INTERFACE_VERSION {
        return E_NOTIMPL;
    }
    let Some(exports) = super::host_exports() else {
        return E_NOTIMPL;
    };
    let adapter = match hardware_adapter() {
        Ok(adapter) => adapter,
        Err(error) => return error,
    };
    let mut native = ptr::null_mut();
    let host_output = if out.is_null() {
        ptr::null_mut()
    } else {
        &mut native
    };
    let result = unsafe {
        (exports.create_device)(
            adapter.as_raw(),
            D3D_FEATURE_LEVEL_12_0,
            &ID3D12Device::IID,
            host_output,
        )
    };
    if result < 0 {
        return result;
    }
    if out.is_null() {
        return S_FALSE;
    }
    if native.is_null() {
        return E_FAIL;
    }
    let host = unsafe { ID3D12Device::from_raw(native) };
    if unsafe { host.GetNodeCount() } != 1 {
        return MORE_THAN_ONE_NODE;
    }
    let mut out_of_line = [0; 16];
    out_of_line[0] = 1;
    let commands = match submission::Commands::new(&host) {
        Ok(commands) => commands,
        Err(error) => return error,
    };
    let device = Box::new(Device {
        guest: GuestHeader {
            object: Header::new(&VTABLE),
            null_constant_buffer: 0,
            out_of_line,
        },
        host,
        enhanced_barriers: OnceLock::new(),
        depth_bounds: OnceLock::new(),
        shading_rate: OnceLock::new(),
        pipeline_factory: OnceLock::new(),
        frame_clock: frame::FrameClock::default(),
        display_budget: super::display_budget::Pool::default(),
        page_pools: page_pool::Pools::default(),
        presentation: super::presentation::Presentation::default(),
        descriptors: descriptor::DescriptorHeaps::default(),
        views: views::ViewBook::default(),
        samplers: samplers::SamplerBook::default(),
        commands,
        bvh: OnceLock::new(),
    });
    unsafe { out.write(Box::into_raw(device).cast()) };
    S_OK
}

pub(super) unsafe extern "system" fn query(
    this: *mut Device,
    iid: *const GUID,
    out: Output,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    let Some(iid) = (unsafe { iid.as_ref() }) else {
        return E_INVALIDARG;
    };
    if !device_interface(iid) && !same_interface(iid, &IUNKNOWN) {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast());
    }
    S_OK
}

pub(super) unsafe extern "system" fn retain(this: *const Device) -> u32 {
    unsafe { (*this).guest.object.retain() }
}

pub(super) unsafe extern "system" fn release(this: *mut Device) -> u32 {
    let remaining = unsafe { (*this).guest.object.release() };
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn set_name(this: *const Device, name: *const u16) -> i32 {
    if name.is_null() {
        return E_INVALIDARG;
    }
    let host = &unsafe { &*this }.host;
    unsafe { host.SetName(PCWSTR(name)) }.map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn node_count(this: *const Device) -> u32 {
    unsafe { (*this).host.GetNodeCount() }
}

unsafe extern "system" fn removed_reason(this: *const Device) -> i32 {
    unsafe { (*this).host.GetDeviceRemovedReason() }.map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn adapter_luid(this: *const Device) -> LUID {
    let native = unsafe { (*this).host.GetAdapterLuid() };
    LUID {
        LowPart: native.LowPart,
        HighPart: native.HighPart,
    }
}

unsafe extern "system" fn custom_heap_properties(
    out: *mut D3D12_HEAP_PROPERTIES,
    this: *const Device,
    node_mask: u32,
    kind: i32,
) -> *mut D3D12_HEAP_PROPERTIES {
    if out.is_null() || !out.is_aligned() {
        return ptr::null_mut();
    }
    let node_mask = u32::from(node_mask <= 1);
    let kind = D3D12_HEAP_TYPE(kind);
    let properties = if node_mask != 0
        && matches!(
            kind,
            D3D12_HEAP_TYPE_DEFAULT | D3D12_HEAP_TYPE_UPLOAD | D3D12_HEAP_TYPE_READBACK
        ) {
        unsafe { (*this).host.GetCustomHeapProperties(node_mask, kind) }
    } else {
        D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CreationNodeMask: node_mask,
            VisibleNodeMask: node_mask,
            ..Default::default()
        }
    };
    unsafe { out.write(properties) };
    out
}

unsafe extern "system" fn check_feature(
    this: *const Device,
    kind: i32,
    data: *mut c_void,
    size: u32,
) -> i32 {
    let feature = D3D12_FEATURE(kind);
    let expected = match feature {
        D3D12_FEATURE_D3D12_OPTIONS => 64,
        D3D12_FEATURE_ARCHITECTURE | D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS => 16,
        D3D12_FEATURE_FEATURE_LEVELS => size_of::<D3D12_FEATURE_DATA_FEATURE_LEVELS>() as u32,
        D3D12_FEATURE_FORMAT_SUPPORT => 12,
        _ => return E_NOTIMPL,
    };
    if data.is_null() || size != expected || !data.cast::<u32>().is_aligned() {
        return E_INVALIDARG;
    }
    if feature == D3D12_FEATURE_FEATURE_LEVELS {
        let request = data.cast::<D3D12_FEATURE_DATA_FEATURE_LEVELS>();
        if !request.is_aligned() {
            return E_INVALIDARG;
        }
        let request = unsafe { &*request };
        if !(1..=16).contains(&request.NumFeatureLevels)
            || request.pFeatureLevelsRequested.is_null()
            || !request.pFeatureLevelsRequested.is_aligned()
        {
            return E_INVALIDARG;
        }
    }
    let host = &unsafe { &*this }.host;
    if feature == D3D12_FEATURE_D3D12_OPTIONS {
        let mut desktop = [0_u32; 15];
        let answer = unsafe {
            host.CheckFeatureSupport(
                feature,
                desktop.as_mut_ptr().cast(),
                size_of_val(&desktop) as u32,
            )
        };
        if let Err(error) = answer {
            return error.code().0;
        }
        let mut xbox = [0_u32; 16];
        xbox[..11].copy_from_slice(&desktop[..11]);
        xbox[12..].copy_from_slice(&desktop[11..]);
        unsafe { data.cast::<[u32; 16]>().write(xbox) };
        return S_OK;
    }
    unsafe { host.CheckFeatureSupport(feature, data, size) }
        .map_or_else(|error| error.code().0, |()| S_OK)
}
