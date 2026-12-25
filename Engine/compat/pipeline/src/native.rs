use std::{ffi::c_void, mem::transmute, sync::OnceLock};

use windows::{
    Win32::{
        Foundation::{E_NOTIMPL, FreeLibrary},
        Graphics::Direct3D12::D3D12_VERSIONED_ROOT_SIGNATURE_DESC,
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{HRESULT, s, w},
};

type Serialize = unsafe extern "system" fn(
    *const D3D12_VERSIONED_ROOT_SIGNATURE_DESC,
    *mut *mut c_void,
    *mut *mut c_void,
) -> HRESULT;

#[doc = include_str!("../../../../docs/PIPELINE-SERIALIZER-SAFETY.md")]
pub unsafe fn serialize_versioned(
    desc: *const D3D12_VERSIONED_ROOT_SIGNATURE_DESC,
    blob: *mut *mut c_void,
    error: *mut *mut c_void,
) -> HRESULT {
    static SERIALIZE: OnceLock<Option<Serialize>> = OnceLock::new();
    let function = SERIALIZE.get_or_init(|| {
        let library =
            unsafe { LoadLibraryExW(w!("d3d12.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()?;
        match unsafe { GetProcAddress(library, s!("D3D12SerializeVersionedRootSignature")) } {
            Some(symbol) => Some(unsafe {
                transmute::<unsafe extern "system" fn() -> isize, Serialize>(symbol)
            }),
            None => {
                let _ = unsafe { FreeLibrary(library) };
                None
            }
        }
    });
    let Some(function) = function else {
        return E_NOTIMPL;
    };
    unsafe { function(desc, blob, error) }
}
