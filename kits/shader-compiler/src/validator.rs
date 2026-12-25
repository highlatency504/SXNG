use std::path::Path;

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Dxc::{
    CLSID_DxcUtils, CLSID_DxcValidator, DXC_CP_ACP, DxcCreateInstanceProc,
    DxcValidatorFlags_Default, IDxcBlobEncoding, IDxcUtils, IDxcValidator,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW,
};
use windows::core::{GUID, HSTRING, Interface, s};

pub struct Validator {
    utils: IDxcUtils,
    validator: IDxcValidator,
}

impl Validator {
    pub fn open(directory: &Path) -> Result<Self> {
        Ok(Self {
            utils: create(&directory.join("dxcompiler.dll"), &CLSID_DxcUtils)?,
            validator: create(&directory.join("dxil.dll"), &CLSID_DxcValidator)?,
        })
    }

    pub fn check(&self, container: &[u8]) -> Result<()> {
        unsafe {
            let blob = self
                .utils
                .CreateBlobFromPinned(
                    container.as_ptr().cast(),
                    container.len() as u32,
                    DXC_CP_ACP,
                )
                .context("wrap container")?;
            let outcome = self
                .validator
                .Validate(&blob, DxcValidatorFlags_Default)
                .context("run validator")?;
            if outcome.GetStatus().context("validator status")?.is_ok() {
                return Ok(());
            }
            let errors: IDxcBlobEncoding = outcome.GetErrorBuffer().context("validator errors")?;
            let bytes = std::slice::from_raw_parts(
                errors.GetBufferPointer().cast::<u8>(),
                errors.GetBufferSize(),
            );
            let text = String::from_utf8_lossy(bytes);
            bail!("{}", text.trim_end_matches(['\0', '\n']))
        }
    }
}

fn create<T: Interface>(library: &Path, class: &GUID) -> Result<T> {
    let name = HSTRING::from(library);
    unsafe {
        let module: HMODULE = LoadLibraryExW(&name, None, LOAD_WITH_ALTERED_SEARCH_PATH)
            .with_context(|| format!("load {}", library.display()))?;
        let address = GetProcAddress(module, s!("DxcCreateInstance"))
            .with_context(|| format!("DxcCreateInstance in {}", library.display()))?;
        let entry: DxcCreateInstanceProc = std::mem::transmute(address);
        let entry = entry.context("null DxcCreateInstance")?;
        let mut instance = None::<T>;
        entry(class, &T::IID, (&raw mut instance).cast())
            .ok()
            .with_context(|| format!("create instance from {}", library.display()))?;
        instance.context("null instance")
    }
}
