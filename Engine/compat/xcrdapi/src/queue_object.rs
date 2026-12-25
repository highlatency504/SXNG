use std::{
    ffi::c_void,
    ptr,
    sync::{Arc, atomic::AtomicU32},
};

use windows_sys::{
    Win32::Foundation::{
        E_INVALIDARG, E_NOINTERFACE, ERROR_INVALID_HANDLE, HANDLE, S_OK, SetLastError,
    },
    core::GUID,
};

use super::{
    abi::{
        AUTO_SUBMIT_DISABLED, ErrorRecord, MAX_QUEUE_CAPACITY, MIN_QUEUE_CAPACITY, QueueDesc,
        QueueDesc1, QueueInfo, QueueInfo1, Request, SOURCE_FILE, SOURCE_MEMORY,
    },
    event::Event,
    factory::Registration,
    fence::Fence,
    metrics::Priority,
    object::{
        IUNKNOWN, Out, Reserved, add_reference, from_win32, prepare_output, remove_reference,
        same_interface, unsupported,
    },
    queue::{Entry, QueueCore, Read},
    request::ReadRequest,
    status_array,
};

#[repr(C)]
struct Queue {
    vtable: &'static Vtable,
    references: AtomicU32,
    interface: GUID,
    desc: QueueDesc1,
    core: Arc<QueueCore>,
    registration: Registration,
}

#[repr(C)]
struct Vtable {
    query: unsafe extern "system" fn(*const Queue, *const GUID, Out) -> i32,
    retain: unsafe extern "system" fn(*const Queue) -> u32,
    release: unsafe extern "system" fn(*mut Queue) -> u32,
    enqueue_request: unsafe extern "system" fn(*const Queue, *const Request),
    enqueue_status: unsafe extern "system" fn(*const Queue, *mut c_void, u32),
    enqueue_signal: unsafe extern "system" fn(*const Queue, *mut c_void, u64),
    submit: unsafe extern "system" fn(*const Queue),
    cancel: unsafe extern "system" fn(*const Queue, u64, u64),
    close: unsafe extern "system" fn(*const Queue),
    error_event: unsafe extern "system" fn(*const Queue) -> HANDLE,
    retrieve_error: unsafe extern "system" fn(*const Queue, *mut ErrorRecord),
    info: unsafe extern "system" fn(*const Queue, *mut QueueInfo),
    enqueue_event: unsafe extern "system" fn(*const Queue, HANDLE),
    info1: unsafe extern "system" fn(*const Queue, *mut QueueInfo1),
    reserved: [Reserved; 2],
}

const _: () = {
    assert!(std::mem::offset_of!(Queue, vtable) == 0);
    assert!(std::mem::offset_of!(Vtable, enqueue_request) == 0x18);
    assert!(std::mem::offset_of!(Vtable, info) == 0x58);
    assert!(std::mem::offset_of!(Vtable, info1) == 0x68);
    assert!(size_of::<Vtable>() == 0x80);
};

static VTABLE: Vtable = Vtable {
    query,
    retain,
    release,
    enqueue_request,
    enqueue_status,
    enqueue_signal,
    submit,
    cancel,
    close,
    error_event,
    retrieve_error,
    info,
    enqueue_event,
    info1,
    reserved: [unsupported; 2],
};

pub(super) unsafe fn create(desc: *const QueueDesc, iid: *const GUID, out: Out) -> i32 {
    let interface = match unsafe { prepare_output(iid, out) } {
        Ok(interface) => interface,
        Err(error) => return error,
    };
    if desc.is_null() || !desc.is_aligned() {
        return E_INVALIDARG;
    }
    let desc = QueueDesc1 {
        base: unsafe { desc.read() },
        options: 0,
    };
    unsafe { create_object(desc, interface, out) }
}

pub(super) unsafe fn create1(desc: *const QueueDesc1, iid: *const GUID, out: Out) -> i32 {
    let interface = match unsafe { prepare_output(iid, out) } {
        Ok(interface) => interface,
        Err(error) => return error,
    };
    if desc.is_null() || !desc.is_aligned() {
        return E_INVALIDARG;
    }
    unsafe { create_object(desc.read(), interface, out) }
}

unsafe fn create_object(desc: QueueDesc1, interface: GUID, out: Out) -> i32 {
    let Some(priority) = Priority::from_abi(desc.base.priority) else {
        return E_INVALIDARG;
    };
    let valid_source = desc.base.source_type == SOURCE_FILE
        || desc.base.source_type == SOURCE_MEMORY && priority == Priority::Realtime;
    if !valid_source
        || !(MIN_QUEUE_CAPACITY..=MAX_QUEUE_CAPACITY).contains(&desc.base.capacity)
        || desc.options & !AUTO_SUBMIT_DISABLED != 0
    {
        return E_INVALIDARG;
    }
    let registration = Registration::acquire();
    let core = match QueueCore::new(&desc, priority) {
        Ok(core) => Arc::new(core),
        Err(error) => {
            return error
                .raw_os_error()
                .map_or(E_INVALIDARG, |code| from_win32(code as u32));
        }
    };
    let object = Box::new(Queue {
        vtable: &VTABLE,
        references: AtomicU32::new(1),
        interface,
        desc,
        core,
        registration,
    });
    unsafe { out.write(Box::into_raw(object).cast()) };
    S_OK
}

unsafe extern "system" fn query(this: *const Queue, iid: *const GUID, out: Out) -> i32 {
    let requested = match unsafe { prepare_output(iid, out) } {
        Ok(requested) => requested,
        Err(error) => return error,
    };
    if !same_interface(&requested, &IUNKNOWN)
        && !same_interface(&requested, unsafe { &(*this).interface })
    {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast_mut().cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: *const Queue) -> u32 {
    add_reference(unsafe { &(*this).references })
}

unsafe extern "system" fn release(this: *mut Queue) -> u32 {
    let remaining = remove_reference(unsafe { &(*this).references });
    if remaining == 0 {
        let object = unsafe { Box::from_raw(this) };
        object.core.close();
        let Queue {
            core, registration, ..
        } = *object;
        drop(core);
        drop(registration);
    }
    remaining
}

unsafe extern "system" fn enqueue_request(this: *const Queue, request: *const Request) {
    if request.is_null() || !request.is_aligned() {
        return;
    }
    let queue = unsafe { &*this };
    let (request, verdict) =
        unsafe { ReadRequest::capture(&*request, queue.desc.base.source_type) };
    queue.core.enqueue(Entry::Read(Read::new(request, verdict)));
}

unsafe extern "system" fn enqueue_status(this: *const Queue, array: *mut c_void, index: u32) {
    unsafe { &(*this).core }.enqueue(Entry::Status {
        statuses: unsafe { status_array::statuses(array) },
        array: array.addr(),
        index,
    });
}

unsafe extern "system" fn enqueue_signal(this: *const Queue, fence: *mut c_void, value: u64) {
    unsafe { &(*this).core }.enqueue(Entry::Signal {
        fence: unsafe { Fence::retain(fence) },
        value,
    });
}

unsafe extern "system" fn submit(this: *const Queue) {
    unsafe { &(*this).core }.submit();
}

unsafe extern "system" fn cancel(this: *const Queue, mask: u64, value: u64) {
    unsafe { &(*this).core }.cancel(mask, value);
}

unsafe extern "system" fn close(this: *const Queue) {
    unsafe { &(*this).core }.close();
}

unsafe extern "system" fn error_event(this: *const Queue) -> HANDLE {
    match unsafe { &(*this).core }.errors.event() {
        Ok(handle) => handle,
        Err(error) => {
            let code = error
                .raw_os_error()
                .map_or(ERROR_INVALID_HANDLE, |value| value as u32);
            unsafe { SetLastError(code) };
            ptr::null_mut()
        }
    }
}

unsafe extern "system" fn retrieve_error(this: *const Queue, record: *mut ErrorRecord) {
    if !record.is_null() && record.is_aligned() {
        let core = unsafe { &(*this).core };
        unsafe { record.write(core.errors.retrieve()) };
    }
}

unsafe extern "system" fn info(this: *const Queue, info: *mut QueueInfo) {
    if info.is_null() || !info.is_aligned() {
        return;
    }
    let queue = unsafe { &*this };
    let occupancy = queue.core.occupancy();
    unsafe {
        info.write(QueueInfo {
            desc: queue.desc.base,
            empty_slots: occupancy.empty_slots,
            until_auto_submit: occupancy.until_auto_submit,
        });
    }
}

unsafe extern "system" fn enqueue_event(this: *const Queue, event: HANDLE) {
    let event = unsafe { Event::duplicate_from(event) }.ok();
    unsafe { &(*this).core }.enqueue(Entry::Event(event));
}

unsafe extern "system" fn info1(this: *const Queue, info: *mut QueueInfo1) {
    if info.is_null() || !info.is_aligned() {
        return;
    }
    let queue = unsafe { &*this };
    let occupancy = queue.core.occupancy();
    unsafe {
        info.write(QueueInfo1 {
            desc: queue.desc,
            empty_slots: occupancy.empty_slots,
            until_auto_submit: occupancy.until_auto_submit,
        });
    }
}
