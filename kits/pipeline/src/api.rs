use std::{ffi::c_void, path::Path, ptr};

use anyhow::{Context, Result, bail};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        Graphics::Direct3D12::{ID3D12Device, ID3D12PipelineState, ID3D12RootSignature},
        System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW},
    },
    core::{HSTRING, Interface, PCSTR},
};

pub const S_OK: i32 = 0;

pub const PHASE_CONFIG: u32 = 1;
pub const PHASE_STREAM: u32 = 2;
pub const PHASE_STATE: u32 = 3;
pub const PHASE_ROOT: u32 = 4;
pub const PHASE_SHADER: u32 = 5;
pub const PHASE_CREATE: u32 = 6;
pub const PHASE_BINDING: u32 = 8;

pub const CACHE_DISABLED: u32 = 0;
pub const CACHE_HIT: u32 = 1;
pub const CACHE_STORED: u32 = 2;
pub const CACHE_REJECTED: u32 = 3;
pub const CACHE_DAMAGED: u32 = 4;

pub const BIND_TABLE: u32 = 1;
pub const BIND_CONSTANTS: u32 = 2;
pub const BIND_VIEW: u32 = 3;

pub const NONE: u32 = u32::MAX;

#[repr(C)]
pub struct FactoryDesc {
    pub version: u32,
    pub flags: u32,
    pub cache_directory: *const u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Blob {
    pub data: *const u8,
    pub size: usize,
}

impl Blob {
    pub const EMPTY: Self = Self {
        data: ptr::null(),
        size: 0,
    };

    pub fn of(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            Self::EMPTY
        } else {
            Self {
                data: bytes.as_ptr(),
                size: bytes.len(),
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GraphicsRequest {
    pub version: u32,
    pub flags: u32,
    pub root_signature: Blob,
    pub vs: Blob,
    pub ps: Blob,
    pub ds: Blob,
    pub hs: Blob,
    pub gs: Blob,
    pub amplification: Blob,
    pub mesh: Blob,
    pub stream: Blob,
}

impl GraphicsRequest {
    pub fn new(root: &[u8], vs: &[u8], ps: &[u8], stream: &[u64]) -> Self {
        Self {
            version: 1,
            flags: 0,
            root_signature: Blob::of(root),
            vs: Blob::of(vs),
            ps: Blob::of(ps),
            ds: Blob::EMPTY,
            hs: Blob::EMPTY,
            gs: Blob::EMPTY,
            amplification: Blob::EMPTY,
            mesh: Blob::EMPTY,
            stream: Blob {
                data: stream.as_ptr().cast(),
                size: size_of_val(stream),
            },
        }
    }
}

#[repr(C)]
pub struct ComputeRequest {
    pub version: u32,
    pub flags: u32,
    pub root_signature: Blob,
    pub cs: Blob,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CreateResult {
    pub identity: [u8; 32],
    pub content: [u8; 32],
    pub cache: u32,
    pub kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Diagnostic {
    pub phase: u32,
    pub hresult: i32,
    pub subobject: u32,
    pub offset: u32,
    pub parameter: u32,
    pub range: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AdapterIdentity {
    pub vendor: u32,
    pub device: u32,
    pub subsystem: u32,
    pub revision: u32,
    pub driver: u64,
    pub luid: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Binding {
    pub parameter: u32,
    pub kind: u32,
    pub first: u32,
    pub reserved: u32,
    pub address: u64,
}

impl Binding {
    pub fn new(parameter: u32, kind: u32, first: u32, address: u64) -> Self {
        Self {
            parameter,
            kind,
            first,
            reserved: 0,
            address,
        }
    }
}

const _: () = assert!(size_of::<FactoryDesc>() == 16);
const _: () = assert!(size_of::<GraphicsRequest>() == 152);
const _: () = assert!(size_of::<ComputeRequest>() == 40);
const _: () = assert!(size_of::<CreateResult>() == 72);
const _: () = assert!(size_of::<Diagnostic>() == 24);
const _: () = assert!(size_of::<AdapterIdentity>() == 32);
const _: () = assert!(size_of::<Binding>() == 24);

type Raw = *mut c_void;
type FactoryCreate =
    unsafe extern "system" fn(Raw, *const FactoryDesc, *mut Raw, *mut Diagnostic) -> i32;
type FactoryAdapter = unsafe extern "system" fn(Raw, *mut AdapterIdentity) -> i32;
type Destroy = unsafe extern "system" fn(Raw) -> i32;
type Identify = unsafe extern "system" fn(
    Raw,
    *const GraphicsRequest,
    *mut CreateResult,
    *mut Diagnostic,
) -> i32;
type CreateGraphics = unsafe extern "system" fn(
    Raw,
    *const GraphicsRequest,
    *mut Raw,
    *mut CreateResult,
    *mut Diagnostic,
) -> i32;
type CreateCompute = unsafe extern "system" fn(
    Raw,
    *const ComputeRequest,
    *mut Raw,
    *mut CreateResult,
    *mut Diagnostic,
) -> i32;
type Lend = unsafe extern "system" fn(Raw, *mut Raw) -> i32;
type Check = unsafe extern "system" fn(Raw, *const Binding, u32, u32, u32, *mut Diagnostic) -> i32;
type BuildRoot = unsafe extern "system" fn(
    *const InterfaceDesc,
    *mut u8,
    usize,
    *mut usize,
    *mut Diagnostic,
) -> i32;

pub const CONSOLE_NUMBERING: u32 = 1;
pub const RESOURCE_HEAP: u32 = 1;
pub const SAMPLER_HEAP: u32 = 2;
pub const INPUT_LAYOUT: u32 = 4;
pub const VIEW_CBV: u32 = 1;
pub const VIEW_SRV_TABLE: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StageInterface {
    pub stage: u32,
    pub user_data: u32,
    pub sampler_count: u32,
    pub reserved: u32,
    pub samplers: *const windows::Win32::Graphics::Direct3D12::D3D12_STATIC_SAMPLER_DESC,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RootView {
    pub kind: u32,
    pub register: u32,
}

#[repr(C)]
pub struct InterfaceDesc {
    pub version: u32,
    pub flags: u32,
    pub stage_count: u32,
    pub view_count: u32,
    pub stages: *const StageInterface,
    pub views: *const RootView,
}

const _: () = assert!(size_of::<StageInterface>() == 24);
const _: () = assert!(size_of::<RootView>() == 8);
const _: () = assert!(size_of::<InterfaceDesc>() == 32);

pub struct Api {
    module: HMODULE,
    factory_create: FactoryCreate,
    factory_adapter: FactoryAdapter,
    factory_destroy: Destroy,
    identify: Identify,
    create_graphics: CreateGraphics,
    create_compute: CreateCompute,
    state: Lend,
    root: Lend,
    check: Check,
    destroy: Destroy,
    build_root: BuildRoot,
}

unsafe fn symbol<T>(module: HMODULE, name: &str) -> Result<T> {
    let text = format!("{name}\0");
    let address = unsafe { GetProcAddress(module, PCSTR(text.as_ptr())) }
        .with_context(|| format!("missing export {name}"))?;
    Ok(unsafe { std::mem::transmute_copy(&address) })
}

impl Api {
    pub fn load(directory: &Path) -> Result<Self> {
        let path = directory.join("sxng_pipeline.dll");
        let module = unsafe {
            LoadLibraryExW(
                &HSTRING::from(path.as_os_str()),
                None,
                LOAD_WITH_ALTERED_SEARCH_PATH,
            )
        }
        .with_context(|| format!("load {}", path.display()))?;
        let loaded = unsafe {
            (|| {
                Ok::<_, anyhow::Error>(Self {
                    module,
                    factory_create: symbol(module, "SxngPipelineFactoryCreate")?,
                    factory_adapter: symbol(module, "SxngPipelineFactoryAdapter")?,
                    factory_destroy: symbol(module, "SxngPipelineFactoryDestroy")?,
                    identify: symbol(module, "SxngPipelineIdentifyGraphics")?,
                    create_graphics: symbol(module, "SxngPipelineCreateGraphics")?,
                    create_compute: symbol(module, "SxngPipelineCreateCompute")?,
                    state: symbol(module, "SxngPipelineState")?,
                    root: symbol(module, "SxngPipelineRootSignature")?,
                    check: symbol(module, "SxngPipelineCheckBindings")?,
                    destroy: symbol(module, "SxngPipelineDestroy")?,
                    build_root: symbol(module, "SxngPipelineBuildRootSignature")?,
                })
            })()
        };
        if loaded.is_err() {
            let _ = unsafe { FreeLibrary(module) };
        }
        loaded
    }

    pub fn build_root(
        &self,
        desc: &InterfaceDesc,
        capacity: usize,
    ) -> (i32, Vec<u8>, usize, Diagnostic) {
        let mut buffer = vec![0u8; capacity];
        let mut size = 0;
        let mut diagnostic = Diagnostic::default();
        let pointer = if capacity == 0 {
            ptr::null_mut()
        } else {
            buffer.as_mut_ptr()
        };
        let code =
            unsafe { (self.build_root)(desc, pointer, capacity, &mut size, &mut diagnostic) };
        buffer.truncate(size.min(capacity));
        (code, buffer, size, diagnostic)
    }

    pub fn factory(&self, device: &ID3D12Device, cache: Option<&Path>) -> Result<Factory<'_>> {
        let wide: Option<Vec<u16>> = cache.map(|path| {
            path.as_os_str()
                .to_string_lossy()
                .encode_utf16()
                .chain([0])
                .collect()
        });
        let desc = FactoryDesc {
            version: 1,
            flags: 0,
            cache_directory: wide.as_ref().map_or(ptr::null(), |wide| wide.as_ptr()),
        };
        let mut raw = ptr::null_mut();
        let mut diagnostic = Diagnostic::default();
        let code =
            unsafe { (self.factory_create)(device.as_raw(), &desc, &mut raw, &mut diagnostic) };
        if code != S_OK || raw.is_null() {
            bail!("factory create {code:#010x} {diagnostic:?}");
        }
        Ok(Factory { api: self, raw })
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        let _ = unsafe { FreeLibrary(self.module) };
    }
}

pub struct Factory<'a> {
    api: &'a Api,
    raw: Raw,
}

pub struct Outcome<'a> {
    pub code: i32,
    pub pipeline: Option<Pipeline<'a>>,
    pub result: CreateResult,
    pub diagnostic: Diagnostic,
}

impl<'a> Factory<'a> {
    pub fn adapter(&self) -> AdapterIdentity {
        let mut identity = AdapterIdentity::default();
        unsafe { (self.api.factory_adapter)(self.raw, &mut identity) };
        identity
    }

    pub fn identify(&self, request: &GraphicsRequest) -> (i32, CreateResult, Diagnostic) {
        let mut result = CreateResult::default();
        let mut diagnostic = Diagnostic::default();
        let code = unsafe { (self.api.identify)(self.raw, request, &mut result, &mut diagnostic) };
        (code, result, diagnostic)
    }

    fn wrap(
        &self,
        code: i32,
        raw: Raw,
        result: CreateResult,
        diagnostic: Diagnostic,
    ) -> Outcome<'a> {
        Outcome {
            code,
            pipeline: (!raw.is_null()).then_some(Pipeline { api: self.api, raw }),
            result,
            diagnostic,
        }
    }

    pub fn graphics(&self, request: &GraphicsRequest) -> Outcome<'a> {
        let mut raw = ptr::null_mut();
        let mut result = CreateResult::default();
        let mut diagnostic = Diagnostic::default();
        let code = unsafe {
            (self.api.create_graphics)(self.raw, request, &mut raw, &mut result, &mut diagnostic)
        };
        self.wrap(code, raw, result, diagnostic)
    }

    pub fn compute(&self, root: &[u8], code: &[u8]) -> Outcome<'a> {
        let request = ComputeRequest {
            version: 1,
            flags: 0,
            root_signature: Blob::of(root),
            cs: Blob::of(code),
        };
        let mut raw = ptr::null_mut();
        let mut result = CreateResult::default();
        let mut diagnostic = Diagnostic::default();
        let code = unsafe {
            (self.api.create_compute)(self.raw, &request, &mut raw, &mut result, &mut diagnostic)
        };
        self.wrap(code, raw, result, diagnostic)
    }
}

impl Drop for Factory<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.factory_destroy)(self.raw) };
    }
}

pub struct Pipeline<'a> {
    api: &'a Api,
    raw: Raw,
}

impl Pipeline<'_> {
    pub fn state(&self) -> Result<ID3D12PipelineState> {
        let mut raw = ptr::null_mut();
        let code = unsafe { (self.api.state)(self.raw, &mut raw) };
        if code != S_OK || raw.is_null() {
            bail!("pipeline state {code:#010x}");
        }
        Ok(unsafe { ID3D12PipelineState::from_raw(raw) })
    }

    pub fn root(&self) -> Result<ID3D12RootSignature> {
        let mut raw = ptr::null_mut();
        let code = unsafe { (self.api.root)(self.raw, &mut raw) };
        if code != S_OK || raw.is_null() {
            bail!("root signature {code:#010x}");
        }
        Ok(unsafe { ID3D12RootSignature::from_raw(raw) })
    }

    pub fn check(&self, bindings: &[Binding], resources: u32, samplers: u32) -> (i32, Diagnostic) {
        let mut diagnostic = Diagnostic::default();
        let code = unsafe {
            (self.api.check)(
                self.raw,
                bindings.as_ptr(),
                bindings.len() as u32,
                resources,
                samplers,
                &mut diagnostic,
            )
        };
        (code, diagnostic)
    }
}

impl Drop for Pipeline<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.destroy)(self.raw) };
    }
}
