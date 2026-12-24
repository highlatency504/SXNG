#![cfg(all(windows, target_arch = "x86_64"))]

mod allocation;
mod allocator;
mod command_list;
mod compute;
mod descriptor;
mod device;
mod fence;
mod frame;
mod object;
mod presentation;
mod queue;
mod resource;
mod samplers;
mod submission;
mod texture;
mod upload;
mod views;
mod writeback;

use std::{ffi::c_void, ptr, sync::OnceLock};

use windows_sys::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL, E_POINTER, FreeLibrary},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::GUID,
};

#[link(name = "xmem", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngConfigureGraphicsAddressSpace(lowest: *mut u64, highest: *mut u64) -> i32;
}

#[repr(C)]
struct VirtualMemoryConfig {
    flags: u32,
    table_pages: u32,
    preserved_bytes: u32,
    lowest_address: u64,
    highest_address: u64,
}

#[repr(C)]
struct RootSignatureDesc {
    parameter_count: u32,
    parameters: *const c_void,
    sampler_count: u32,
    samplers: *const c_void,
    flags: u32,
}

#[repr(C)]
struct VersionedRootSignature {
    version: u32,
    desc: RootSignatureDesc,
}

const _: () = assert!(size_of::<VirtualMemoryConfig>() == 32);
const _: () = assert!(size_of::<VersionedRootSignature>() == 48);
const DESKTOP_FLAGS: u32 = 0xfff;

type Serialize = unsafe extern "system" fn(
    *const VersionedRootSignature,
    *mut *mut c_void,
    *mut *mut c_void,
) -> i32;

type Deserialize =
    unsafe extern "system" fn(*const c_void, usize, *const c_void, *mut *mut c_void) -> i32;
type RawSymbol = unsafe extern "system" fn() -> isize;

struct HostExports {
    create_device: device::HostCreate,
    serialize: Serialize,
    deserialize: Deserialize,
}

fn host_exports() -> Option<&'static HostExports> {
    static EXPORTS: OnceLock<Option<HostExports>> = OnceLock::new();
    EXPORTS
        .get_or_init(|| {
            let name: Vec<u16> = "d3d12.dll".encode_utf16().chain([0]).collect();
            let library = unsafe {
                LoadLibraryExW(name.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32)
            };
            if library.is_null() {
                return None;
            }
            let serialize = unsafe {
                GetProcAddress(
                    library,
                    c"D3D12SerializeVersionedRootSignature".as_ptr().cast(),
                )
            };
            let deserialize = unsafe {
                GetProcAddress(
                    library,
                    c"D3D12CreateRootSignatureDeserializer".as_ptr().cast(),
                )
            };
            let create_device =
                unsafe { GetProcAddress(library, c"D3D12CreateDevice".as_ptr().cast()) };
            match (serialize, deserialize, create_device) {
                (Some(serialize), Some(deserialize), Some(create_device)) => Some(HostExports {
                    create_device: unsafe {
                        std::mem::transmute::<RawSymbol, device::HostCreate>(create_device)
                    },
                    serialize: unsafe { std::mem::transmute::<RawSymbol, Serialize>(serialize) },
                    deserialize: unsafe {
                        std::mem::transmute::<RawSymbol, Deserialize>(deserialize)
                    },
                }),
                _ => {
                    unsafe { FreeLibrary(library) };
                    None
                }
            }
        })
        .as_ref()
}

#[unsafe(export_name = "D3D12ConfigureVirtualMemoryX")]
unsafe extern "system" fn virtual_memory(config: *mut VirtualMemoryConfig) -> i32 {
    let Some(config) = (unsafe { config.as_mut() }) else {
        return E_INVALIDARG;
    };
    if config.flags != 0 || !matches!(config.table_pages, 0 | 4) || config.preserved_bytes != 0 {
        return E_NOTIMPL;
    }
    unsafe {
        SxngConfigureGraphicsAddressSpace(&mut config.lowest_address, &mut config.highest_address)
    }
}

#[unsafe(export_name = "D3D12SerializeVersionedRootSignature")]
unsafe extern "system" fn serialize(
    desc: *const VersionedRootSignature,
    blob: *mut *mut c_void,
    error: *mut *mut c_void,
) -> i32 {
    if blob.is_null() {
        return E_POINTER;
    }
    if blob == error {
        return E_INVALIDARG;
    }
    unsafe { blob.write(ptr::null_mut()) };
    if !error.is_null() {
        unsafe { error.write(ptr::null_mut()) };
    }
    let Some(root) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    if !matches!(root.version, 1 | 2) || root.desc.flags & !DESKTOP_FLAGS != 0 {
        return E_NOTIMPL;
    }
    let Some(host) = host_exports() else {
        return E_NOTIMPL;
    };
    unsafe { (host.serialize)(desc, blob, error) }
}

#[unsafe(export_name = "D3D12CreateRootSignatureDeserializer")]
unsafe extern "system" fn deserialize(
    blob: *const c_void,
    size: usize,
    iid: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if blob.is_null() || size == 0 || iid.is_null() {
        return E_INVALIDARG;
    }
    let Some(host) = host_exports() else {
        return E_NOTIMPL;
    };
    unsafe { (host.deserialize)(blob, size, iid, out) }
}

#[unsafe(export_name = "D3D12XboxCreateDevice")]
unsafe extern "system" fn xbox_device(
    _: *const c_void,
    parameters: *const u32,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { device::create(parameters, iid, out) }
}
