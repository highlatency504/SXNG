use std::{
    ffi::c_void,
    ptr::{self, NonNull},
    sync::Mutex,
};

use sxng_command_state::QueueId;
use windows::{
    Win32::Graphics::Direct3D12::{ID3D12CommandQueue, ID3D12Device, ID3D12Resource},
    core::Interface,
};
use windows_sys::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER};

#[repr(C)]
pub(super) struct GuestPlane {
    _token: u64,
    count: u32,
    resources: *const *const c_void,
    source: *const c_void,
    placement: *const c_void,
    color_space: u32,
    _rest: [u32; 7],
}

impl GuestPlane {
    pub(super) unsafe fn resource(&self) -> Result<*const c_void, i32> {
        if self.count == 0 {
            return Err(E_INVALIDARG);
        }
        if self.resources.is_null() || !self.resources.is_aligned() {
            return Err(E_POINTER);
        }
        if self.count != 1
            || !self.source.is_null()
            || !self.placement.is_null()
            || self.color_space != 0
        {
            return Err(E_NOTIMPL);
        }
        let resource = unsafe { self.resources.read() };
        if resource.is_null() {
            return Err(E_INVALIDARG);
        }
        Ok(resource)
    }
}

#[repr(C)]
struct WindowDesc {
    version: u32,
    width: u32,
    height: u32,
    flags: u32,
    title: *const u16,
}

#[repr(C)]
struct PresenterDesc {
    version: u32,
    format: u32,
    buffers: u32,
    interval: u32,
    flags: u32,
    clear: [f32; 4],
}

#[repr(C)]
struct PresentRequest {
    version: u32,
    source_state: u32,
    flags: u32,
    reserved: u32,
    capture: *mut u8,
    capacity: usize,
}

const ABI_VERSION: u32 = 1;
const SIZE_FROM_SOURCE: u32 = 4;

const _: () = {
    assert!(size_of::<GuestPlane>() == 72);
    assert!(std::mem::offset_of!(GuestPlane, resources) == 16);
    assert!(std::mem::offset_of!(GuestPlane, color_space) == 40);
    assert!(size_of::<WindowDesc>() == 24);
    assert!(size_of::<PresenterDesc>() == 36);
    assert!(size_of::<PresentRequest>() == 32);
};

#[link(name = "sxng_presentation", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngWindowCreate(
        desc: *const WindowDesc,
        out: *mut *mut c_void,
        diagnostic: *mut c_void,
    ) -> i32;
    fn SxngWindowDestroy(window: *mut c_void) -> i32;
    fn SxngPresenterCreate(
        window: *mut c_void,
        device: *mut c_void,
        queue: *mut c_void,
        desc: *const PresenterDesc,
        out: *mut *mut c_void,
        diagnostic: *mut c_void,
    ) -> i32;
    fn SxngPresenterPresent(
        presenter: *mut c_void,
        source: *mut c_void,
        request: *const PresentRequest,
        result: *mut c_void,
    ) -> i32;
    fn SxngPresenterDestroy(presenter: *mut c_void) -> i32;
}

#[derive(Default)]
pub(super) struct Presentation(Mutex<Option<Surface>>);

impl Presentation {
    pub(super) fn present(
        &self,
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        id: QueueId,
        source: &ID3D12Resource,
    ) -> i32 {
        self.present_surface(device, queue, id, source)
            .unwrap_or_else(|code| code)
    }

    fn present_surface(
        &self,
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        id: QueueId,
        source: &ID3D12Resource,
    ) -> Result<i32, i32> {
        let mut current = self.0.lock().map_err(|_| E_FAIL)?;
        if current.is_none() {
            *current = Some(Surface::new(source)?);
        }
        let presenter = current
            .as_mut()
            .ok_or(E_FAIL)?
            .presenter_for(device, queue, id)?;
        let request = PresentRequest {
            version: ABI_VERSION,
            source_state: 0,
            flags: 0,
            reserved: 0,
            capture: ptr::null_mut(),
            capacity: 0,
        };
        Ok(unsafe {
            SxngPresenterPresent(
                presenter.as_ptr(),
                source.as_raw(),
                &request,
                ptr::null_mut(),
            )
        })
    }
}

struct Surface {
    window: NonNull<c_void>,
    presenter: Option<(QueueId, NonNull<c_void>)>,
}

unsafe impl Send for Surface {}

impl Surface {
    fn new(source: &ID3D12Resource) -> Result<Self, i32> {
        let source = unsafe { source.GetDesc() };
        let desc = WindowDesc {
            version: ABI_VERSION,
            width: u32::try_from(source.Width).map_err(|_| E_INVALIDARG)?,
            height: source.Height,
            flags: 0,
            title: ptr::null(),
        };
        let mut window = ptr::null_mut();
        let result = unsafe { SxngWindowCreate(&desc, &mut window, ptr::null_mut()) };
        if result < 0 {
            return Err(result);
        }
        Ok(Self {
            window: NonNull::new(window).ok_or(E_FAIL)?,
            presenter: None,
        })
    }

    fn presenter_for(
        &mut self,
        device: &ID3D12Device,
        queue: &ID3D12CommandQueue,
        id: QueueId,
    ) -> Result<NonNull<c_void>, i32> {
        if let Some((owner, presenter)) = self.presenter {
            if owner == id {
                return Ok(presenter);
            }
            self.release_presenter()?;
        }
        let desc = PresenterDesc {
            version: ABI_VERSION,
            format: 0,
            buffers: 3,
            interval: 1,
            flags: SIZE_FROM_SOURCE,
            clear: [0.0, 0.0, 0.0, 1.0],
        };
        let mut presenter = ptr::null_mut();
        let result = unsafe {
            SxngPresenterCreate(
                self.window.as_ptr(),
                device.as_raw(),
                queue.as_raw(),
                &desc,
                &mut presenter,
                ptr::null_mut(),
            )
        };
        if result < 0 {
            return Err(result);
        }
        let presenter = NonNull::new(presenter).ok_or(E_FAIL)?;
        self.presenter = Some((id, presenter));
        Ok(presenter)
    }

    fn release_presenter(&mut self) -> Result<(), i32> {
        if let Some((_, presenter)) = self.presenter {
            let result = unsafe { SxngPresenterDestroy(presenter.as_ptr()) };
            if result < 0 {
                return Err(result);
            }
            self.presenter = None;
        }
        Ok(())
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        if self.release_presenter().is_ok() {
            unsafe { SxngWindowDestroy(self.window.as_ptr()) };
        }
    }
}
