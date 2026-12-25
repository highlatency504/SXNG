use crate::Runner;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Adapter {
    pub name: String,
    pub dedicated_memory_bytes: u64,
    pub driver_version: Option<String>,
    pub feature_level: Option<&'static str>,
    pub software: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerInfo {
    pub available: bool,
    pub path: PathBuf,
    pub modified_at: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub windows: Option<String>,
    pub processor: Option<String>,
    pub logical_processors: usize,
    pub memory_bytes: Option<u64>,
    pub memory_available_bytes: Option<u64>,
    pub storage_free_bytes: Option<u64>,
    pub storage_total_bytes: Option<u64>,
    pub adapters: Vec<Adapter>,
    pub runner: RunnerInfo,
    pub data_directory: PathBuf,
}

pub(crate) fn volume(root: &Path) -> Option<(u64, u64)> {
    root.ancestors()
        .find(|path| path.is_dir())
        .and_then(host::storage)
}

pub fn system_info(root: &Path, runner: &Runner) -> SystemInfo {
    let memory = host::memory();
    let storage = volume(root);
    SystemInfo {
        windows: host::windows(),
        processor: host::processor(),
        logical_processors: std::thread::available_parallelism().map_or(0, usize::from),
        memory_bytes: memory.map(|(total, _)| total),
        memory_available_bytes: memory.map(|(_, available)| available),
        storage_free_bytes: storage.map(|(free, _)| free),
        storage_total_bytes: storage.map(|(_, total)| total),
        adapters: host::adapters(),
        runner: RunnerInfo {
            available: runner.available(),
            path: runner.executable().to_path_buf(),
            modified_at: runner
                .executable()
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .map(|time| chrono::DateTime::<chrono::Utc>::from(time).to_rfc3339()),
        },
        data_directory: root.to_path_buf(),
    }
}

#[cfg(windows)]
mod host {
    use super::Adapter;
    use std::ffi::c_void;
    use std::path::Path;
    use windows::Win32::Graphics::Direct3D::{
        D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_12_0, D3D_FEATURE_LEVEL_12_1,
        D3D_FEATURE_LEVEL_12_2,
    };
    use windows::Win32::Graphics::Direct3D12::{D3D12CreateDevice, ID3D12Device};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
        IDXGIAdapter1, IDXGIDevice, IDXGIFactory6,
    };
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::core::{HSTRING, Interface, PCWSTR, w};

    const MAX_ADAPTERS: u32 = 16;
    const LEVELS: [(D3D_FEATURE_LEVEL, &str); 4] = [
        (D3D_FEATURE_LEVEL_12_2, "12_2"),
        (D3D_FEATURE_LEVEL_12_1, "12_1"),
        (D3D_FEATURE_LEVEL_12_0, "12_0"),
        (D3D_FEATURE_LEVEL_11_0, "11_0"),
    ];

    fn registry_text(key: PCWSTR, value: PCWSTR) -> Option<String> {
        let mut buffer = [0u16; 256];
        let mut size = u32::try_from(size_of_val(&buffer)).ok()?;
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                value,
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast::<c_void>()),
                Some(&raw mut size),
            )
        }
        .ok()
        .ok()?;
        let end = buffer.iter().position(|unit| *unit == 0)?;
        let text = String::from_utf16_lossy(&buffer[..end]).trim().to_owned();
        (!text.is_empty()).then_some(text)
    }

    fn registry_number(key: PCWSTR, value: PCWSTR) -> Option<u32> {
        let mut number = 0u32;
        let mut size = u32::try_from(size_of::<u32>()).ok()?;
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                value,
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut number).cast::<c_void>()),
                Some(&raw mut size),
            )
        }
        .ok()
        .ok()?;
        Some(number)
    }

    pub fn windows() -> Option<String> {
        let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let build = registry_text(key, w!("CurrentBuildNumber"))?;
        let family = if build.parse::<u32>().ok()? >= 22000 {
            "Windows 11"
        } else {
            "Windows 10"
        };
        let release = registry_text(key, w!("DisplayVersion"))
            .map(|release| format!(" {release}"))
            .unwrap_or_default();
        let revision = registry_number(key, w!("UBR"))
            .map(|revision| format!(".{revision}"))
            .unwrap_or_default();
        Some(format!("{family}{release} ({build}{revision})"))
    }

    pub fn processor() -> Option<String> {
        registry_text(
            w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"),
            w!("ProcessorNameString"),
        )
    }

    pub fn memory() -> Option<(u64, u64)> {
        let mut status = MEMORYSTATUSEX {
            dwLength: u32::try_from(size_of::<MEMORYSTATUSEX>()).ok()?,
            ..Default::default()
        };
        unsafe { GlobalMemoryStatusEx(&raw mut status) }.ok()?;
        Some((status.ullTotalPhys, status.ullAvailPhys))
    }

    pub fn storage(path: &Path) -> Option<(u64, u64)> {
        let mut free = 0u64;
        let mut total = 0u64;
        unsafe {
            GetDiskFreeSpaceExW(
                &HSTRING::from(path.as_os_str()),
                Some(&raw mut free),
                Some(&raw mut total),
                None,
            )
        }
        .ok()?;
        Some((free, total))
    }

    fn feature_level(adapter: &IDXGIAdapter1) -> Option<&'static str> {
        LEVELS.into_iter().find_map(|(level, name)| {
            unsafe {
                D3D12CreateDevice(adapter, level, std::ptr::null_mut::<Option<ID3D12Device>>())
            }
            .is_ok()
            .then_some(name)
        })
    }

    fn driver_version(adapter: &IDXGIAdapter1) -> Option<String> {
        let version = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok()?;
        let part = |shift: u32| (version >> shift) & 0xffff;
        Some(format!(
            "{}.{}.{}.{}",
            part(48),
            part(32),
            part(16),
            part(0)
        ))
    }

    pub fn adapters() -> Vec<Adapter> {
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory6>() }) else {
            return Vec::new();
        };
        (0..MAX_ADAPTERS)
            .map_while(|index| {
                unsafe {
                    factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                        index,
                        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                    )
                }
                .ok()
            })
            .filter_map(|adapter| {
                let description = unsafe { adapter.GetDesc1() }.ok()?;
                let length = description
                    .Description
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(description.Description.len());
                Some(Adapter {
                    name: String::from_utf16_lossy(&description.Description[..length])
                        .trim()
                        .to_owned(),
                    dedicated_memory_bytes: description.DedicatedVideoMemory as u64,
                    driver_version: driver_version(&adapter),
                    feature_level: feature_level(&adapter),
                    software: description.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
                })
            })
            .collect()
    }
}

#[cfg(not(windows))]
mod host {
    use super::Adapter;
    use std::path::Path;

    pub fn windows() -> Option<String> {
        None
    }
    pub fn processor() -> Option<String> {
        None
    }
    pub fn memory() -> Option<(u64, u64)> {
        None
    }
    pub fn storage(_: &Path) -> Option<(u64, u64)> {
        None
    }
    pub fn adapters() -> Vec<Adapter> {
        Vec::new()
    }
}
