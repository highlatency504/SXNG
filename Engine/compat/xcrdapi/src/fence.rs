use std::{ffi::c_void, ptr::NonNull};

const RETAIN_SLOT: usize = 1;
const RELEASE_SLOT: usize = 2;
const SIGNAL_SLOT: usize = 10;

type Reference = unsafe extern "system" fn(*mut c_void) -> u32;
type Signal = unsafe extern "system" fn(*mut c_void, u64) -> i32;

pub(super) struct Fence(NonNull<c_void>);

unsafe impl Send for Fence {}

impl Fence {
    pub(super) unsafe fn retain(object: *mut c_void) -> Option<Self> {
        let fence = Self(NonNull::new(object)?);
        let retain: Reference = unsafe { std::mem::transmute(fence.method(RETAIN_SLOT)) };
        unsafe { retain(object) };
        Some(fence)
    }

    pub(super) fn signal(&self, value: u64) -> i32 {
        let signal: Signal = unsafe { std::mem::transmute(self.method(SIGNAL_SLOT)) };
        unsafe { signal(self.0.as_ptr(), value) }
    }

    pub(super) fn address(&self) -> usize {
        self.0.as_ptr().addr()
    }

    unsafe fn method(&self, slot: usize) -> *const c_void {
        unsafe {
            (*self.0.as_ptr().cast::<*const *const c_void>())
                .add(slot)
                .read()
        }
    }
}

impl Drop for Fence {
    fn drop(&mut self) {
        let release: Reference = unsafe { std::mem::transmute(self.method(RELEASE_SLOT)) };
        unsafe { release(self.0.as_ptr()) };
    }
}
