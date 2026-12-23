use std::{ffi::c_void, ptr, slice};

use windows::{
    Win32::Graphics::Direct3D12::{
        D3D12_COMMAND_LIST_TYPE, D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_COPY,
        D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_FLAGS,
        D3D12_COMMAND_QUEUE_PRIORITY_NORMAL, ID3D12CommandQueue,
    },
    core::{Interface, PCWSTR},
};
use windows_sys::{
    Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_POINTER, S_OK},
    core::GUID,
};

use super::{
    command_list,
    device::{Device, DeviceRef},
    fence,
    object::{Header, QUEUE, Vtable, pageable_interface, unsupported_slot, unsupported_slots},
};

const COMMAND_QUEUE: GUID = GUID::from_u128(0x0ec870a6_5d7e_4c22_8cfc_5baae07616ed);

#[repr(C)]
pub(super) struct QueueDescX {
    kind: D3D12_COMMAND_LIST_TYPE,
    flags: D3D12_COMMAND_QUEUE_FLAGS,
    _engine_or_pipe: u32,
    _queue_index: u32,
}

#[repr(C)]
struct Queue {
    object: Header<38>,
    kind: i32,
    desc: D3D12_COMMAND_QUEUE_DESC,
    host: ID3D12CommandQueue,
    parent: DeviceRef,
}

const _: () = {
    assert!(std::mem::offset_of!(Queue, object) == 0);
    assert!(std::mem::offset_of!(Queue, kind) == 0x10);
    assert!(std::mem::offset_of!(Queue, desc) == 0x14);
    assert!(size_of::<D3D12_COMMAND_QUEUE_DESC>() == 16);
    assert!(align_of::<D3D12_COMMAND_QUEUE_DESC>() == 4);
    assert!(size_of::<QueueDescX>() == 16);
    assert!(align_of::<QueueDescX>() == 4);
    assert!(std::mem::offset_of!(QueueDescX, flags) == 4);
};

static VTABLE: Vtable<38> = {
    let mut slots = unsupported_slots![QUEUE;
        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37,
    ];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[6] = set_name as *const ();
    slots[7] = get_device as *const ();
    slots[10] = execute as *const ();
    slots[16] = signal as *const ();
    slots[17] = wait as *const ();
    slots[18] = timestamp_frequency as *const ();
    slots[28] = get_desc as *const ();
    slots[35] = execute_x as *const ();
    Vtable(slots)
};

pub(super) unsafe extern "system" fn create(
    parent: *mut Device,
    desc: *const D3D12_COMMAND_QUEUE_DESC,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { create_with(parent, desc, iid, out, |desc| desc) }
}

pub(super) unsafe extern "system" fn create_x(
    parent: *mut Device,
    desc: *const QueueDescX,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe {
        create_with(parent, desc, iid, out, |xbox| D3D12_COMMAND_QUEUE_DESC {
            Type: xbox.kind,
            Priority: D3D12_COMMAND_QUEUE_PRIORITY_NORMAL.0,
            Flags: xbox.flags,
            NodeMask: 1,
        })
    }
}

unsafe fn create_with<Desc>(
    parent: *mut Device,
    desc: *const Desc,
    iid: *const GUID,
    out: *mut *mut c_void,
    translate: impl FnOnce(Desc) -> D3D12_COMMAND_QUEUE_DESC,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if desc.is_null() || !desc.is_aligned() || iid.is_null() || !iid.is_aligned() {
        return E_INVALIDARG;
    }
    if !pageable_interface(unsafe { &*iid }, COMMAND_QUEUE) {
        return E_NOINTERFACE;
    }
    let desc = translate(unsafe { desc.read() });
    if desc.NodeMask > 1
        || !matches!(
            desc.Type,
            D3D12_COMMAND_LIST_TYPE_DIRECT
                | D3D12_COMMAND_LIST_TYPE_COMPUTE
                | D3D12_COMMAND_LIST_TYPE_COPY
        )
    {
        return E_INVALIDARG;
    }
    let host: ID3D12CommandQueue = match unsafe { (*parent).host.CreateCommandQueue(&desc) } {
        Ok(host) => host,
        Err(error) => return error.code().0,
    };
    let queue = Box::new(Queue {
        object: Header::new(&VTABLE),
        kind: desc.Type.0,
        desc,
        host,
        parent: unsafe { DeviceRef::retain(parent) },
    });
    unsafe { out.write(Box::into_raw(queue).cast()) };
    S_OK
}

unsafe extern "system" fn query(this: *mut Queue, iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() {
        return E_INVALIDARG;
    }
    if !pageable_interface(unsafe { &*iid }, COMMAND_QUEUE) {
        return E_NOINTERFACE;
    }
    unsafe {
        retain(this);
        out.write(this.cast());
    }
    S_OK
}

unsafe extern "system" fn retain(this: *const Queue) -> u32 {
    unsafe { (*this).object.retain() }
}

unsafe extern "system" fn release(this: *mut Queue) -> u32 {
    let remaining = unsafe { (*this).object.release() };
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn set_name(this: *const Queue, name: *const u16) -> i32 {
    if name.is_null() {
        return E_INVALIDARG;
    }
    unsafe { (*this).host.SetName(PCWSTR(name)) }.map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn get_device(
    this: *const Queue,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { (*this).parent.query(iid, out) }
}

unsafe extern "system" fn execute(this: *const Queue, count: u32, lists: *const *const c_void) {
    unsafe { submit::<10>(this, count, lists) };
}

unsafe extern "system" fn execute_x(
    this: *const Queue,
    count: u32,
    lists: *const *const c_void,
    token: u64,
    flags: u32,
) {
    if token != 0 || flags != 0 {
        unsupported_slot::<QUEUE, 35>();
    }
    unsafe { submit::<35>(this, count, lists) };
}

unsafe fn submit<const SLOT: usize>(this: *const Queue, count: u32, lists: *const *const c_void) {
    if count == 0 {
        return;
    }
    if lists.is_null() || !lists.is_aligned() {
        unsupported_slot::<QUEUE, SLOT>();
    }
    let queue = unsafe { &*this };
    let guests = unsafe { slice::from_raw_parts(lists, count as usize) };
    let mut inline = [ptr::null_mut(); 16];
    let mut overflow = Vec::new();
    let native = if let Some(inline) = inline.get_mut(..guests.len()) {
        inline
    } else {
        if overflow.try_reserve_exact(guests.len()).is_err() {
            unsupported_slot::<QUEUE, SLOT>();
        }
        overflow.resize(guests.len(), ptr::null_mut());
        &mut overflow[..]
    };
    for (out, guest) in native.iter_mut().zip(guests) {
        let Some(list) = (unsafe {
            command_list::native_for_execution(*guest, queue.parent.as_ptr(), queue.desc.Type)
        }) else {
            unsupported_slot::<QUEUE, SLOT>();
        };
        *out = list;
    }
    let host = &queue.host;
    unsafe { (host.vtable().ExecuteCommandLists)(host.as_raw(), count, native.as_ptr()) };
}

unsafe extern "system" fn signal(this: *const Queue, fence: *const c_void, value: u64) -> i32 {
    let queue = unsafe { &*this };
    let Some(fence) = (unsafe { fence::native_for(fence, &queue.parent) }) else {
        return E_INVALIDARG;
    };
    unsafe { queue.host.Signal(fence, value) }.map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn wait(this: *const Queue, fence: *const c_void, value: u64) -> i32 {
    let queue = unsafe { &*this };
    let Some(fence) = (unsafe { fence::native_for(fence, &queue.parent) }) else {
        return E_INVALIDARG;
    };
    unsafe { queue.host.Wait(fence, value) }.map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn timestamp_frequency(this: *const Queue, out: *mut u64) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    match unsafe { (*this).host.GetTimestampFrequency() } {
        Ok(value) => {
            unsafe { out.write(value) };
            S_OK
        }
        Err(error) => error.code().0,
    }
}

unsafe extern "system" fn get_desc(this: *const Queue, out: *mut D3D12_COMMAND_QUEUE_DESC) {
    if !out.is_null() && out.is_aligned() {
        unsafe { out.write((*this).desc) };
    }
}
