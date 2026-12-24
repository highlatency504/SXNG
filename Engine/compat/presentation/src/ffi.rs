use std::{
    ffi::c_void,
    ptr, slice,
    sync::{Mutex, MutexGuard},
};

use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOINTERFACE, E_POINTER, S_FALSE, S_OK},
        Graphics::Direct3D12::{
            D3D12_RESOURCE_STATES, ID3D12CommandQueue, ID3D12Device, ID3D12Resource,
        },
    },
    core::{IUnknown, Interface},
};

use super::{
    diagnostic::{Diagnostic, Failure, Phase},
    presenter::{CAPTURE, PresentResult, Presenter, PresenterDesc},
    window::{DEFAULT_HEIGHT, DEFAULT_WIDTH, MAX_EXTENT, Options, Window, WindowEvent},
};

const WINDOW_TAG: u64 = u64::from_le_bytes(*b"SXNGWIN1");
const PRESENTER_TAG: u64 = u64::from_le_bytes(*b"SXNGPRE1");
const WINDOW_VERSION: u32 = 1;
const REQUEST_VERSION: u32 = 1;
const WINDOW_HIDDEN: u32 = 1;
const MAX_TITLE: usize = 256;

#[repr(C)]
pub struct WindowDesc {
    version: u32,
    width: u32,
    height: u32,
    flags: u32,
    title: *const u16,
}

const _: () = assert!(size_of::<WindowDesc>() == 24);

#[repr(C)]
pub struct PresentRequest {
    version: u32,
    source_state: u32,
    flags: u32,
    reserved: u32,
    capture: *mut u8,
    capture_capacity: usize,
}

const _: () = assert!(size_of::<PresentRequest>() == 32);

#[repr(C)]
pub struct WindowObject {
    tag: u64,
    window: Window,
}

#[repr(C)]
pub struct PresenterObject {
    tag: u64,
    presenter: Mutex<Presenter>,
}

impl PresenterObject {
    fn lock(&self) -> MutexGuard<'_, Presenter> {
        self.presenter
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }
}

unsafe fn tagged<'a, T>(object: *const T, tag: u64) -> Option<&'a T> {
    if object.is_null() || !object.is_aligned() || unsafe { object.cast::<u64>().read() } != tag {
        return None;
    }
    Some(unsafe { &*object })
}

unsafe fn report(diagnostic: *mut Diagnostic, failure: Failure) -> i32 {
    if !diagnostic.is_null() && diagnostic.is_aligned() {
        unsafe { diagnostic.write(failure.diagnostic(0)) };
    }
    failure.code.0
}

unsafe fn clear_diagnostic(diagnostic: *mut Diagnostic) -> Result<(), i32> {
    if diagnostic.is_null() {
        return Ok(());
    }
    if !diagnostic.is_aligned() {
        return Err(E_POINTER.0);
    }
    unsafe { diagnostic.write(Diagnostic::default()) };
    Ok(())
}

unsafe fn title(text: *const u16) -> Result<Vec<u16>, ()> {
    if text.is_null() {
        return Ok(Vec::new());
    }
    if !text.is_aligned() {
        return Err(());
    }
    let mut title = Vec::new();
    for index in 0..=MAX_TITLE {
        let unit = unsafe { text.add(index).read() };
        title.push(unit);
        if unit == 0 {
            return Ok(title);
        }
    }
    Err(())
}

unsafe fn borrowed<T: Interface>(object: *mut c_void) -> Option<T> {
    unsafe { IUnknown::from_raw_borrowed(&object) }.and_then(|unknown| unknown.cast().ok())
}

#[unsafe(export_name = "SxngWindowCreate")]
unsafe extern "system" fn window_create(
    desc: *const WindowDesc,
    out: *mut *mut WindowObject,
    diagnostic: *mut Diagnostic,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER.0;
    }
    unsafe { out.write(ptr::null_mut()) };
    if let Err(code) = unsafe { clear_diagnostic(diagnostic) } {
        return code;
    }
    let invalid = Failure::new(Phase::Config, E_INVALIDARG);
    let Some(desc) = (unsafe { desc.as_ref() }).filter(|_| desc.is_aligned()) else {
        return unsafe { report(diagnostic, invalid) };
    };
    if desc.version != WINDOW_VERSION
        || desc.flags & !WINDOW_HIDDEN != 0
        || desc.width > MAX_EXTENT
        || desc.height > MAX_EXTENT
    {
        return unsafe { report(diagnostic, invalid) };
    }
    let Ok(title) = (unsafe { title(desc.title) }) else {
        return unsafe { report(diagnostic, invalid) };
    };
    let options = Options {
        width: if desc.width == 0 {
            DEFAULT_WIDTH
        } else {
            desc.width
        },
        height: if desc.height == 0 {
            DEFAULT_HEIGHT
        } else {
            desc.height
        },
        visible: desc.flags & WINDOW_HIDDEN == 0,
        title,
    };
    match Window::create(options) {
        Ok(window) => {
            let object = Box::new(WindowObject {
                tag: WINDOW_TAG,
                window,
            });
            unsafe { out.write(Box::into_raw(object)) };
            S_OK.0
        }
        Err(failure) => unsafe { report(diagnostic, failure) },
    }
}

#[unsafe(export_name = "SxngWindowHandle")]
unsafe extern "system" fn window_handle(window: *const WindowObject, out: *mut *mut c_void) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER.0;
    }
    unsafe { out.write(ptr::null_mut()) };
    let Some(window) = (unsafe { tagged(window, WINDOW_TAG) }) else {
        return E_INVALIDARG.0;
    };
    unsafe { out.write(window.window.hwnd().0) };
    S_OK.0
}

#[unsafe(export_name = "SxngWindowPollEvent")]
unsafe extern "system" fn window_poll(window: *const WindowObject, out: *mut WindowEvent) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER.0;
    }
    unsafe { out.write(WindowEvent::default()) };
    let Some(window) = (unsafe { tagged(window, WINDOW_TAG) }) else {
        return E_INVALIDARG.0;
    };
    match window.window.shared().poll() {
        Some(event) => {
            unsafe { out.write(event) };
            S_OK.0
        }
        None => S_FALSE.0,
    }
}

#[unsafe(export_name = "SxngWindowDestroy")]
unsafe extern "system" fn window_destroy(window: *mut WindowObject) -> i32 {
    if unsafe { tagged(window, WINDOW_TAG) }.is_none() {
        return E_INVALIDARG.0;
    }
    let object = unsafe { &mut *window };
    if let Err(failure) = object.window.close() {
        return failure.code.0;
    }
    object.tag = 0;
    drop(unsafe { Box::from_raw(window) });
    S_OK.0
}

#[unsafe(export_name = "SxngPresenterCreate")]
unsafe extern "system" fn presenter_create(
    window: *const WindowObject,
    device: *mut c_void,
    queue: *mut c_void,
    desc: *const PresenterDesc,
    out: *mut *mut PresenterObject,
    diagnostic: *mut Diagnostic,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER.0;
    }
    unsafe { out.write(ptr::null_mut()) };
    if let Err(code) = unsafe { clear_diagnostic(diagnostic) } {
        return code;
    }
    let invalid = Failure::new(Phase::Config, E_INVALIDARG);
    let Some(window) = (unsafe { tagged(window, WINDOW_TAG) }) else {
        return unsafe { report(diagnostic, invalid) };
    };
    let Some(desc) = (unsafe { desc.as_ref() }).filter(|_| desc.is_aligned()) else {
        return unsafe { report(diagnostic, invalid) };
    };
    let device = unsafe { borrowed::<ID3D12Device>(device) };
    let queue = unsafe { borrowed::<ID3D12CommandQueue>(queue) };
    let (Some(device), Some(queue)) = (device, queue) else {
        return unsafe { report(diagnostic, Failure::new(Phase::Config, E_NOINTERFACE)) };
    };
    let attachment = window.window.attach();
    match Presenter::create(attachment, window.window.hwnd(), device, queue, desc) {
        Ok(presenter) => {
            let object = Box::new(PresenterObject {
                tag: PRESENTER_TAG,
                presenter: Mutex::new(presenter),
            });
            unsafe { out.write(Box::into_raw(object)) };
            S_OK.0
        }
        Err(failure) => unsafe { report(diagnostic, failure) },
    }
}

#[unsafe(export_name = "SxngPresenterPresent")]
unsafe extern "system" fn presenter_present(
    presenter: *const PresenterObject,
    source: *mut c_void,
    request: *const PresentRequest,
    result: *mut PresentResult,
) -> i32 {
    if !result.is_null() {
        if !result.is_aligned() {
            return E_POINTER.0;
        }
        unsafe { result.write(PresentResult::default()) };
    }
    let Some(object) = (unsafe { tagged(presenter, PRESENTER_TAG) }) else {
        return E_INVALIDARG.0;
    };
    let mut presenter = object.lock();
    let invalid = Failure::new(Phase::Config, E_INVALIDARG);
    let Some(request) = (unsafe { request.as_ref() }).filter(|_| request.is_aligned()) else {
        return presenter.reject(invalid);
    };
    let capturing = request.flags & CAPTURE != 0;
    if request.version != REQUEST_VERSION
        || request.flags & !CAPTURE != 0
        || request.reserved != 0
        || capturing && (request.capture.is_null() || request.capture_capacity == 0)
        || request.capture_capacity > isize::MAX as usize
    {
        return presenter.reject(invalid);
    }
    let Some(source) = (unsafe { borrowed::<ID3D12Resource>(source) }) else {
        return presenter.reject(Failure::new(Phase::Source, E_NOINTERFACE));
    };
    let capture = capturing
        .then(|| unsafe { slice::from_raw_parts_mut(request.capture, request.capture_capacity) });
    let state = D3D12_RESOURCE_STATES(request.source_state as i32);
    match presenter.present(&source, state, capture) {
        Ok(outcome) => {
            if !result.is_null() {
                unsafe { result.write(outcome) };
            }
            if outcome.status == 0 {
                S_OK.0
            } else {
                S_FALSE.0
            }
        }
        Err(failure) => failure.code.0,
    }
}

#[unsafe(export_name = "SxngPresenterWaitIdle")]
unsafe extern "system" fn presenter_wait_idle(presenter: *const PresenterObject) -> i32 {
    let Some(object) = (unsafe { tagged(presenter, PRESENTER_TAG) }) else {
        return E_INVALIDARG.0;
    };
    match object.lock().wait_idle() {
        Ok(()) => S_OK.0,
        Err(failure) => failure.code.0,
    }
}

#[unsafe(export_name = "SxngPresenterDiagnostic")]
unsafe extern "system" fn presenter_diagnostic(
    presenter: *const PresenterObject,
    out: *mut Diagnostic,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER.0;
    }
    unsafe { out.write(Diagnostic::default()) };
    let Some(object) = (unsafe { tagged(presenter, PRESENTER_TAG) }) else {
        return E_INVALIDARG.0;
    };
    unsafe { out.write(object.lock().diagnostic()) };
    S_OK.0
}

#[unsafe(export_name = "SxngPresenterDestroy")]
unsafe extern "system" fn presenter_destroy(presenter: *mut PresenterObject) -> i32 {
    if unsafe { tagged(presenter, PRESENTER_TAG) }.is_none() {
        return E_INVALIDARG.0;
    }
    let object = unsafe { &mut *presenter };
    if let Err(failure) = object.lock().wait_idle() {
        return failure.code.0;
    }
    object.tag = 0;
    drop(unsafe { Box::from_raw(presenter) });
    S_OK.0
}
