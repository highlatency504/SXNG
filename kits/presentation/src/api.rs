use std::{ffi::c_void, path::Path, ptr};

use anyhow::{Context, Result, ensure};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE, HWND},
        Graphics::Direct3D12::{
            D3D12_RESOURCE_STATES, ID3D12CommandQueue, ID3D12Device, ID3D12Resource,
        },
        System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW},
    },
    core::{HSTRING, Interface, PCSTR},
};

pub const S_OK: i32 = 0;
pub const S_FALSE: i32 = 1;
pub const CAPTURE: u32 = 1;

pub const RESIZED: u32 = 1;
pub const MINIMIZED: u32 = 2;
pub const RESTORED: u32 = 3;
pub const CLOSE_REQUESTED: u32 = 4;

pub const PRESENTED: u32 = 0;
pub const SKIPPED: u32 = 1;

pub const PHASE_CONFIG: u32 = 1;
pub const PHASE_SOURCE: u32 = 6;
pub const PHASE_DEVICE: u32 = 13;
pub const PHASE_CAPTURE: u32 = 15;

#[repr(C)]
pub struct WindowDesc {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub flags: u32,
    pub title: *const u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowEvent {
    pub kind: u32,
    pub width: u32,
    pub height: u32,
    pub reserved: u32,
    pub sequence: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PresenterDesc {
    pub version: u32,
    pub format: u32,
    pub buffer_count: u32,
    pub sync_interval: u32,
    pub flags: u32,
    pub clear: [f32; 4],
}

#[repr(C)]
pub struct PresentRequest {
    pub version: u32,
    pub source_state: u32,
    pub flags: u32,
    pub reserved: u32,
    pub capture: *mut u8,
    pub capture_capacity: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PresentResult {
    pub status: u32,
    pub width: u32,
    pub height: u32,
    pub copied_width: u32,
    pub copied_height: u32,
    pub capture_pitch: u32,
    pub frame: u64,
    pub fence: u64,
    pub resized: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Diagnostic {
    pub phase: u32,
    pub hresult: i32,
    pub removed_reason: i32,
    pub lost: u32,
    pub frame: u64,
}

const _: () = assert!(size_of::<WindowDesc>() == 24);
const _: () = assert!(size_of::<WindowEvent>() == 24);
const _: () = assert!(size_of::<PresenterDesc>() == 36);
const _: () = assert!(size_of::<PresentRequest>() == 32);
const _: () = assert!(size_of::<PresentResult>() == 48);
const _: () = assert!(size_of::<Diagnostic>() == 24);

type Raw = *mut c_void;
type WindowCreate = unsafe extern "system" fn(*const WindowDesc, *mut Raw, *mut Diagnostic) -> i32;
type WindowHandle = unsafe extern "system" fn(Raw, *mut Raw) -> i32;
type WindowPoll = unsafe extern "system" fn(Raw, *mut WindowEvent) -> i32;
type Destroy = unsafe extern "system" fn(Raw) -> i32;
type PresenterCreate = unsafe extern "system" fn(
    Raw,
    Raw,
    Raw,
    *const PresenterDesc,
    *mut Raw,
    *mut Diagnostic,
) -> i32;
type Present =
    unsafe extern "system" fn(Raw, Raw, *const PresentRequest, *mut PresentResult) -> i32;
type ReadDiagnostic = unsafe extern "system" fn(Raw, *mut Diagnostic) -> i32;

pub struct Api {
    module: HMODULE,
    window_create: WindowCreate,
    window_handle: WindowHandle,
    window_poll: WindowPoll,
    window_destroy: Destroy,
    presenter_create: PresenterCreate,
    present: Present,
    wait_idle: Destroy,
    diagnostic: ReadDiagnostic,
    presenter_destroy: Destroy,
}

unsafe fn symbol<T>(module: HMODULE, name: &[u8]) -> Result<T> {
    let address = unsafe { GetProcAddress(module, PCSTR(name.as_ptr())) };
    let address = address.with_context(|| {
        format!(
            "missing export {}",
            String::from_utf8_lossy(&name[..name.len() - 1])
        )
    })?;
    Ok(unsafe { std::mem::transmute_copy(&address) })
}

impl Api {
    pub fn load(directory: &Path) -> Result<Self> {
        let path = directory.join("sxng_presentation.dll");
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
                    window_create: symbol(module, b"SxngWindowCreate\0")?,
                    window_handle: symbol(module, b"SxngWindowHandle\0")?,
                    window_poll: symbol(module, b"SxngWindowPollEvent\0")?,
                    window_destroy: symbol(module, b"SxngWindowDestroy\0")?,
                    presenter_create: symbol(module, b"SxngPresenterCreate\0")?,
                    present: symbol(module, b"SxngPresenterPresent\0")?,
                    wait_idle: symbol(module, b"SxngPresenterWaitIdle\0")?,
                    diagnostic: symbol(module, b"SxngPresenterDiagnostic\0")?,
                    presenter_destroy: symbol(module, b"SxngPresenterDestroy\0")?,
                })
            })()
        };
        if loaded.is_err() {
            let _ = unsafe { FreeLibrary(module) };
        }
        loaded
    }

    pub fn create_window(&self, desc: &WindowDesc) -> (i32, Raw, Diagnostic) {
        let mut raw = ptr::null_mut();
        let mut diagnostic = Diagnostic::default();
        let code = unsafe { (self.window_create)(desc, &mut raw, &mut diagnostic) };
        (code, raw, diagnostic)
    }

    pub fn window(&self, width: u32, height: u32) -> Result<Window<'_>> {
        let title: Vec<u16> = "SXNG presentation lab".encode_utf16().chain([0]).collect();
        let desc = WindowDesc {
            version: 1,
            width,
            height,
            flags: 0,
            title: title.as_ptr(),
        };
        let (code, raw, diagnostic) = self.create_window(&desc);
        ensure!(
            code == S_OK && !raw.is_null(),
            "window create {code:#010x} {diagnostic:?}"
        );
        let mut hwnd = ptr::null_mut();
        let code = unsafe { (self.window_handle)(raw, &mut hwnd) };
        ensure!(
            code == S_OK && !hwnd.is_null(),
            "window handle {code:#010x}"
        );
        Ok(Window {
            api: self,
            raw,
            hwnd: HWND(hwnd),
        })
    }

    pub fn create_presenter(
        &self,
        window: &Window,
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        desc: &PresenterDesc,
    ) -> (i32, Option<Presenter<'_>>, Diagnostic) {
        let mut raw = ptr::null_mut();
        let mut diagnostic = Diagnostic::default();
        let code = unsafe {
            (self.presenter_create)(
                window.raw,
                device.as_raw(),
                queue.as_raw(),
                desc,
                &mut raw,
                &mut diagnostic,
            )
        };
        let presenter = (!raw.is_null()).then_some(Presenter { api: self, raw });
        (code, presenter, diagnostic)
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        let _ = unsafe { FreeLibrary(self.module) };
    }
}

pub struct Window<'a> {
    api: &'a Api,
    raw: Raw,
    pub hwnd: HWND,
}

impl Window<'_> {
    pub fn poll(&self) -> Option<WindowEvent> {
        let mut event = WindowEvent::default();
        let code = unsafe { (self.api.window_poll)(self.raw, &mut event) };
        (code == S_OK).then_some(event)
    }

    pub fn destroy(&mut self) -> i32 {
        if self.raw.is_null() {
            return S_OK;
        }
        let code = unsafe { (self.api.window_destroy)(self.raw) };
        if code == S_OK {
            self.raw = ptr::null_mut();
        }
        code
    }
}

impl Drop for Window<'_> {
    fn drop(&mut self) {
        self.destroy();
    }
}

pub struct Presenter<'a> {
    api: &'a Api,
    raw: Raw,
}

impl Presenter<'_> {
    pub fn present_raw(&self, source: Raw, request: &PresentRequest) -> (i32, PresentResult) {
        let mut result = PresentResult::default();
        let code = unsafe { (self.api.present)(self.raw, source, request, &mut result) };
        (code, result)
    }

    pub fn present(
        &self,
        source: &ID3D12Resource,
        state: D3D12_RESOURCE_STATES,
        capture: Option<&mut [u8]>,
    ) -> (i32, PresentResult) {
        let (pointer, capacity) = match capture {
            Some(buffer) => (buffer.as_mut_ptr(), buffer.len()),
            None => (ptr::null_mut(), 0),
        };
        let request = PresentRequest {
            version: 1,
            source_state: state.0 as u32,
            flags: if pointer.is_null() { 0 } else { CAPTURE },
            reserved: 0,
            capture: pointer,
            capture_capacity: capacity,
        };
        self.present_raw(source.as_raw(), &request)
    }

    pub fn wait_idle(&self) -> i32 {
        unsafe { (self.api.wait_idle)(self.raw) }
    }

    pub fn diagnostic(&self) -> Diagnostic {
        let mut diagnostic = Diagnostic::default();
        unsafe { (self.api.diagnostic)(self.raw, &mut diagnostic) };
        diagnostic
    }

    pub fn destroy(&mut self) -> i32 {
        if self.raw.is_null() {
            return S_OK;
        }
        let code = unsafe { (self.api.presenter_destroy)(self.raw) };
        if code == S_OK {
            self.raw = ptr::null_mut();
        }
        code
    }
}

impl Drop for Presenter<'_> {
    fn drop(&mut self) {
        self.destroy();
    }
}
