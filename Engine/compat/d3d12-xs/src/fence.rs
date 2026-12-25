use std::{
    ffi::c_void,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering},
    },
};

use windows::{
    Win32::{
        Foundation::HANDLE,
        Graphics::Direct3D12::{
            D3D12_FENCE_FLAG_NON_MONITORED, D3D12_FENCE_FLAG_NONE, D3D12_FENCE_FLAG_SHARED,
            D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER, D3D12_FENCE_FLAGS, ID3D12Fence,
        },
    },
    core::PCWSTR,
};
use windows_sys::{
    Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_POINTER, S_OK},
    core::GUID,
};

use super::{
    device::{Device, DeviceRef},
    object::{FENCE, Header, Vtable, pageable_interface, unsupported_slots},
};

const FENCE_IID: GUID = GUID::from_u128(0x0a753dcf_c4d8_4b91_adf6_be5a60d95a76);
const HOST_FLAGS: u32 = (D3D12_FENCE_FLAG_SHARED.0
    | D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER.0
    | D3D12_FENCE_FLAG_NON_MONITORED.0) as u32;

#[repr(C)]
struct Fence {
    object: Header<24>,
    flags: u32,
    values: Arc<FenceValues>,
    parent: DeviceRef,
}

pub(super) struct FenceValues {
    pub gpu: ID3D12Fence,
    cpu: ID3D12Fence,
    completion: AtomicU64,
    pending: AtomicUsize,
    failed: AtomicI32,
}

impl FenceValues {
    pub(super) fn status(&self) -> Result<(), i32> {
        let error = self.failed.load(Ordering::Acquire);
        if error == S_OK { Ok(()) } else { Err(error) }
    }

    pub(super) fn queued(&self) {
        self.pending.fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn retire(&self, result: Result<u64, i32>) {
        match result {
            Ok(value) if self.status().is_ok() => self.publish(value),
            Err(error) => self.fail(error),
            _ => {}
        }
        if self.pending.fetch_sub(1, Ordering::Relaxed) == 1 && self.status().is_ok() {
            self.publish(unsafe { self.gpu.GetCompletedValue() });
        }
    }

    fn publish(&self, value: u64) {
        self.completion.store(value, Ordering::Release);
        if unsafe { self.cpu.GetCompletedValue() } != value
            && let Err(error) = unsafe { self.cpu.Signal(value) }
        {
            self.fail(error.code().0);
        }
    }

    pub(super) fn fail(&self, error: i32) {
        if self
            .failed
            .compare_exchange(S_OK, error, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            self.completion.store(u64::MAX, Ordering::Release);
            let _ = unsafe { self.cpu.Signal(u64::MAX) };
        }
    }

    fn signal(&self, value: u64) -> Result<(), i32> {
        self.status()?;
        unsafe { self.gpu.Signal(value) }.map_err(|error| error.code().0)?;
        self.publish(value);
        self.status()
    }
}

const _: () = assert!(std::mem::offset_of!(Fence, object) == 0);

static VTABLE: Vtable<24> = {
    let mut slots = unsupported_slots![FENCE;
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
    ];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[6] = set_name as *const ();
    slots[7] = get_device as *const ();
    slots[8] = completed_value as *const ();
    slots[9] = set_event_on_completion as *const ();
    slots[10] = signal as *const ();
    slots[11] = creation_flags as *const ();
    slots[12] = completion_address as *const ();
    Vtable(slots)
};

pub(super) unsafe extern "system" fn create(
    parent: *mut Device,
    initial: u64,
    flags: u32,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() || flags & !HOST_FLAGS != 0 {
        return E_INVALIDARG;
    }
    if !pageable_interface(unsafe { &*iid }, FENCE_IID) {
        return E_NOINTERFACE;
    }
    let host: ID3D12Fence = match unsafe {
        (*parent)
            .host
            .CreateFence(initial, D3D12_FENCE_FLAGS(flags as i32))
    } {
        Ok(host) => host,
        Err(error) => return error.code().0,
    };
    let cpu: ID3D12Fence =
        match unsafe { (*parent).host.CreateFence(initial, D3D12_FENCE_FLAG_NONE) } {
            Ok(cpu) => cpu,
            Err(error) => return error.code().0,
        };
    let fence = Box::new(Fence {
        object: Header::new(&VTABLE),
        flags,
        values: Arc::new(FenceValues {
            gpu: host,
            cpu,
            completion: AtomicU64::new(initial),
            pending: AtomicUsize::new(0),
            failed: AtomicI32::new(S_OK),
        }),
        parent: unsafe { DeviceRef::retain(parent) },
    });
    unsafe { out.write(Box::into_raw(fence).cast()) };
    S_OK
}

pub(super) unsafe fn values_for<'a>(
    object: *const c_void,
    device: &DeviceRef,
) -> Option<&'a Arc<FenceValues>> {
    let vtable = object.cast::<*const Vtable<24>>();
    if vtable.is_null() || !vtable.is_aligned() || unsafe { vtable.read() } != &raw const VTABLE {
        return None;
    }
    let fence = unsafe { &*object.cast::<Fence>() };
    (fence.parent.as_ptr() == device.as_ptr()).then_some(&fence.values)
}

unsafe extern "system" fn query(this: *mut Fence, iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() {
        return E_INVALIDARG;
    }
    if !pageable_interface(unsafe { &*iid }, FENCE_IID) {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: *const Fence) -> u32 {
    unsafe { (*this).object.retain() }
}

unsafe extern "system" fn release(this: *mut Fence) -> u32 {
    let remaining = unsafe { (*this).object.release() };
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn set_name(this: *const Fence, name: *const u16) -> i32 {
    if name.is_null() {
        return E_INVALIDARG;
    }
    let fence = unsafe { &*this };
    unsafe { fence.values.gpu.SetName(PCWSTR(name)) }.map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn get_device(
    this: *const Fence,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { (*this).parent.query(iid, out) }
}

unsafe extern "system" fn completed_value(this: *const Fence) -> u64 {
    let fence = unsafe { &*this };
    let device = unsafe { &*fence.parent.as_ptr() };
    if device.commands.lock().is_err() || fence.values.status().is_err() {
        return u64::MAX;
    }
    unsafe { fence.values.cpu.GetCompletedValue() }
}

unsafe extern "system" fn set_event_on_completion(
    this: *const Fence,
    value: u64,
    event: HANDLE,
) -> i32 {
    let fence = unsafe { &*this };
    let device = unsafe { &*fence.parent.as_ptr() };
    if let Err(error) = device.commands.lock() {
        return error;
    }
    if let Err(error) = fence.values.status() {
        return error;
    }
    match unsafe { fence.values.cpu.SetEventOnCompletion(value, event) } {
        Ok(()) => fence.values.status().err().unwrap_or(S_OK),
        Err(error) => error.code().0,
    }
}

unsafe extern "system" fn signal(this: *const Fence, value: u64) -> i32 {
    let fence = unsafe { &*this };
    let commands = &unsafe { &*fence.parent.as_ptr() }.commands;
    let result = match commands.lock() {
        Ok(_runtime) => fence.values.signal(value),
        Err(error) => Err(error),
    };
    commands.wake();
    result.err().unwrap_or(S_OK)
}

unsafe extern "system" fn creation_flags(this: *const Fence) -> u32 {
    unsafe { (*this).flags }
}

unsafe extern "system" fn completion_address(this: *const Fence) -> u64 {
    let fence = unsafe { &*this };
    fence.values.completion.as_ptr().addr() as u64
}
