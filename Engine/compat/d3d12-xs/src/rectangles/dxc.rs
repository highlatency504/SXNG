use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::PathBuf, ptr, slice, sync::OnceLock};

use windows::{
    Win32::Graphics::Direct3D::Dxc::{
        CLSID_DxcCompiler, DXC_CP_UTF8, DxcBuffer, IDxcCompiler3, IDxcIncludeHandler, IDxcResult,
    },
    core::{GUID, HRESULT, Interface, w},
};
use windows_sys::Win32::{
    Foundation::{E_FAIL, E_NOTIMPL, FreeLibrary},
    System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    },
};

type CreateInstance =
    unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

fn compiler_export() -> Option<CreateInstance> {
    static EXPORT: OnceLock<Option<CreateInstance>> = OnceLock::new();
    *EXPORT.get_or_init(|| {
        let explicit = std::env::var_os("SXNG_DXCOMPILER_PATH").map(PathBuf::from);
        let (path, flags) = if let Some(path) = explicit {
            if !path.is_absolute() {
                return None;
            }
            (
                path.as_os_str()
                    .encode_wide()
                    .chain([0])
                    .collect::<Vec<_>>(),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        } else {
            (
                "dxcompiler.dll"
                    .encode_utf16()
                    .chain([0])
                    .collect::<Vec<_>>(),
                LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        let library = unsafe { LoadLibraryExW(path.as_ptr(), ptr::null_mut(), flags) };
        if library.is_null() {
            return None;
        }
        match unsafe { GetProcAddress(library, c"DxcCreateInstance".as_ptr().cast()) } {
            Some(export) => Some(unsafe {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, CreateInstance>(export)
            }),
            None => {
                unsafe { FreeLibrary(library) };
                None
            }
        }
    })
}

pub(super) fn compile(source: &str) -> Result<Vec<u8>, i32> {
    let create = compiler_export().ok_or(E_NOTIMPL)?;
    let mut compiler = ptr::null_mut();
    unsafe { create(&CLSID_DxcCompiler, &IDxcCompiler3::IID, &raw mut compiler) }
        .ok()
        .map_err(|error| error.code().0)?;
    if compiler.is_null() {
        return Err(E_FAIL);
    }
    let compiler = unsafe { IDxcCompiler3::from_raw(compiler) };
    let input = DxcBuffer {
        Ptr: source.as_ptr().cast(),
        Size: source.len(),
        Encoding: DXC_CP_UTF8.0,
    };
    let args = [w!("-E"), w!("main"), w!("-T"), w!("gs_6_0")];
    let result: IDxcResult =
        unsafe { compiler.Compile(&input, Some(&args), None::<&IDxcIncludeHandler>) }
            .map_err(|error| error.code().0)?;
    unsafe { result.GetStatus() }
        .and_then(|status| status.ok())
        .map_err(|error| error.code().0)?;
    let binary = unsafe { result.GetResult() }.map_err(|error| error.code().0)?;
    Ok(
        unsafe { slice::from_raw_parts(binary.GetBufferPointer().cast(), binary.GetBufferSize()) }
            .to_vec(),
    )
}
