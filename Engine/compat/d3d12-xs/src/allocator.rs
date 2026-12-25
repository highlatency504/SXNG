use std::{
    ffi::c_void,
    ptr,
    sync::{Arc, Mutex},
};

use sxng_command_state::AllocatorId;
use windows::{
    Win32::Graphics::Direct3D12::{
        D3D12_COMMAND_LIST_TYPE, D3D12_COMMAND_LIST_TYPE_BUNDLE, D3D12_COMMAND_LIST_TYPE_COMPUTE,
        D3D12_COMMAND_LIST_TYPE_COPY, D3D12_COMMAND_LIST_TYPE_DIRECT, ID3D12CommandAllocator,
        ID3D12Resource,
    },
    core::PCWSTR,
};
use windows_sys::{
    Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_OUTOFMEMORY, E_POINTER, S_OK},
    core::GUID,
};

use super::{
    compute::ShaderWork,
    device::{Device, DeviceRef},
    object::{ALLOCATOR, Header, Vtable, pageable_interface, unsupported_slots},
    submission,
};

const ALLOCATOR_IID: GUID = GUID::from_u128(0x6102dee4_af59_4b09_b999_b44d73f09b24);

#[repr(C)]
struct Allocator {
    object: Header<24>,
    kind: D3D12_COMMAND_LIST_TYPE,
    host: ID3D12CommandAllocator,
    resources: Arc<Mutex<Resources>>,
    parent: DeviceRef,
    id: Option<AllocatorId>,
}

#[derive(Default)]
struct Resources {
    uploads: Vec<ID3D12Resource>,
    shader_work: Vec<Arc<ShaderWork>>,
    bvh_inactive: Vec<sxng_raytracing::host::Inactive>,
}

pub(super) struct AllocatorRef(*mut Allocator);

pub(super) struct RetainedAllocator {
    _host: ID3D12CommandAllocator,
    _resources: Arc<Mutex<Resources>>,
}

impl Drop for Allocator {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            unsafe { &*self.parent.as_ptr() }
                .commands
                .retired_allocator(id);
        }
    }
}

impl AllocatorRef {
    pub(super) unsafe fn acquire(
        object: *mut c_void,
        parent: *mut Device,
        kind: D3D12_COMMAND_LIST_TYPE,
    ) -> Option<Self> {
        let table = object.cast::<*const Vtable<24>>();
        if table.is_null() || !table.is_aligned() || unsafe { table.read() } != &raw const VTABLE {
            return None;
        }
        let allocator = object.cast::<Allocator>();
        let entry = unsafe { &*allocator };
        if entry.parent.as_ptr() != parent || entry.kind != kind {
            return None;
        }
        entry.object.retain();
        Some(Self(allocator))
    }

    pub(super) fn host(&self) -> &ID3D12CommandAllocator {
        unsafe { &(*self.0).host }
    }

    pub(super) fn id(&self) -> Option<AllocatorId> {
        unsafe { (*self.0).id }
    }

    pub(super) fn snapshot(&self) -> RetainedAllocator {
        let allocator = unsafe { &*self.0 };
        RetainedAllocator {
            _host: allocator.host.clone(),
            _resources: allocator.resources.clone(),
        }
    }

    pub(super) fn hold_upload(&self, upload: &ID3D12Resource) -> Result<(), i32> {
        let mut resources = unsafe { &(*self.0).resources }.lock().map_err(|_| E_FAIL)?;
        resources
            .uploads
            .try_reserve(1)
            .map_err(|_| E_OUTOFMEMORY)?;
        resources.uploads.push(upload.clone());
        Ok(())
    }

    pub(super) fn hold_inactive(
        &self,
        inactive: sxng_raytracing::host::Inactive,
    ) -> Result<(), i32> {
        let mut resources = unsafe { &(*self.0).resources }.lock().map_err(|_| E_FAIL)?;
        resources
            .bvh_inactive
            .try_reserve(1)
            .map_err(|_| E_OUTOFMEMORY)?;
        resources.bvh_inactive.push(inactive);
        Ok(())
    }

    pub(super) fn hold_shader_work(&self, work: Arc<ShaderWork>) -> Result<(), i32> {
        let mut resources = unsafe { &(*self.0).resources }.lock().map_err(|_| E_FAIL)?;
        resources
            .shader_work
            .try_reserve(1)
            .map_err(|_| E_OUTOFMEMORY)?;
        resources.shader_work.push(work);
        Ok(())
    }
}

impl Drop for AllocatorRef {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

const _: () = {
    assert!(std::mem::offset_of!(Allocator, object) == 0);
    assert!(std::mem::offset_of!(Allocator, kind) == 0x10);
};

static VTABLE: Vtable<24> = {
    let mut slots = unsupported_slots![ALLOCATOR;
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
    ];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[6] = set_name as *const ();
    slots[7] = get_device as *const ();
    slots[8] = reset as *const ();
    slots[9] = set_allocation_callback as *const ();
    Vtable(slots)
};

unsafe fn validate_request(iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() {
        return E_INVALIDARG;
    }
    if !pageable_interface(unsafe { &*iid }, ALLOCATOR_IID) {
        return E_NOINTERFACE;
    }
    S_OK
}

pub(super) unsafe extern "system" fn create(
    parent: *mut Device,
    kind: i32,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_request(iid, out) };
    if result != S_OK {
        return result;
    }
    let kind = D3D12_COMMAND_LIST_TYPE(kind);
    if !matches!(
        kind,
        D3D12_COMMAND_LIST_TYPE_DIRECT
            | D3D12_COMMAND_LIST_TYPE_BUNDLE
            | D3D12_COMMAND_LIST_TYPE_COMPUTE
            | D3D12_COMMAND_LIST_TYPE_COPY
    ) {
        return E_INVALIDARG;
    }
    let host: ID3D12CommandAllocator = match unsafe { (*parent).host.CreateCommandAllocator(kind) }
    {
        Ok(host) => host,
        Err(error) => return error.code().0,
    };
    let id = if let Some(kind) = submission::kind(kind) {
        let mut commands = match unsafe { &*parent }.commands.lock() {
            Ok(commands) => commands,
            Err(error) => return error,
        };
        match commands.tracker.create_allocator(kind) {
            Ok(id) => Some(id),
            Err(error) => return submission::hresult(error),
        }
    } else {
        None
    };
    let allocator = Box::new(Allocator {
        object: Header::new(&VTABLE),
        kind,
        host,
        resources: Arc::new(Mutex::new(Resources::default())),
        parent: unsafe { DeviceRef::retain(parent) },
        id,
    });
    unsafe { out.write(Box::into_raw(allocator).cast()) };
    S_OK
}

unsafe extern "system" fn query(
    this: *mut Allocator,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_request(iid, out) };
    if result != S_OK {
        return result;
    }
    unsafe {
        retain(this);
        out.write(this.cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: *const Allocator) -> u32 {
    unsafe { (*this).object.retain() }
}

unsafe extern "system" fn release(this: *mut Allocator) -> u32 {
    let remaining = unsafe { (*this).object.release() };
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn set_name(this: *const Allocator, name: *const u16) -> i32 {
    if name.is_null() {
        return E_INVALIDARG;
    }
    unsafe { (*this).host.SetName(PCWSTR(name)) }.map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn get_device(
    this: *const Allocator,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { (*this).parent.query(iid, out) }
}

unsafe extern "system" fn reset(this: *const Allocator) -> i32 {
    let allocator = unsafe { &*this };
    let device = unsafe { &*allocator.parent.as_ptr() };
    let mut commands = if let Some(id) = allocator.id {
        let commands = match device.commands.lock() {
            Ok(commands) => commands,
            Err(error) => return error,
        };
        if commands.allocator_queued(id) {
            return E_INVALIDARG;
        }
        if let Err(error) = commands.tracker.can_reset_allocator(id) {
            return submission::hresult(error);
        }
        Some(commands)
    } else {
        None
    };
    let Ok(mut resources) = allocator.resources.lock() else {
        return E_FAIL;
    };
    if let Err(error) = unsafe { allocator.host.Reset() } {
        return error.code().0;
    }
    if let (Some(commands), Some(id)) = (&mut commands, allocator.id)
        && let Err(error) = commands.tracker.reset_allocator(id)
    {
        return submission::hresult(error);
    }
    resources.uploads.clear();
    resources.shader_work.clear();
    resources.bvh_inactive.clear();
    S_OK
}

extern "system" fn set_allocation_callback(
    _this: *const Allocator,
    _callback: *const c_void,
    _context: *mut c_void,
) -> i32 {
    S_OK
}
