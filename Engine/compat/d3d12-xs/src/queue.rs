use std::{ffi::c_void, ptr, slice};

use sxng_command_state::QueueId;
use windows::{
    Win32::Graphics::Direct3D12::{
        D3D12_COMMAND_LIST_TYPE, D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_COPY,
        D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_FLAGS,
        D3D12_COMMAND_QUEUE_PRIORITY_NORMAL, ID3D12CommandQueue,
    },
    core::PCWSTR,
};
use windows_sys::{
    Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, S_OK},
    core::GUID,
};

use super::{
    command_list,
    device::{Device, DeviceRef},
    fence,
    object::{Header, QUEUE, Vtable, pageable_interface, unsupported_slot, unsupported_slots},
    page_pool::{MappingBatch, PageMappings},
    presentation, resource, submission,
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
    id: QueueId,
}

impl Drop for Queue {
    fn drop(&mut self) {
        unsafe { &*self.parent.as_ptr() }
            .commands
            .retired_queue(self.id);
    }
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
    slots[31] = copy_page_mappings as *const ();
    slots[32] = present_x as *const ();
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
    let id = {
        let mut commands = match unsafe { &*parent }.commands.lock() {
            Ok(commands) => commands,
            Err(error) => return error,
        };
        let Some(kind) = submission::kind(desc.Type) else {
            return E_INVALIDARG;
        };
        match commands.register_queue(&host, kind) {
            Ok(id) => id,
            Err(error) => return error,
        }
    };
    let queue = Box::new(Queue {
        object: Header::new(&VTABLE),
        kind: desc.Type.0,
        desc,
        host,
        parent: unsafe { DeviceRef::retain(parent) },
        id,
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

unsafe extern "system" fn copy_page_mappings(
    this: *const Queue,
    count: u32,
    batches: *const MappingBatch,
    pool: usize,
    pool_pages: u32,
    flags: u32,
) {
    if count == 0 {
        return;
    }
    if flags != 0 {
        unsupported_slot::<QUEUE, 31>();
    }
    let mappings = match unsafe { PageMappings::read(batches, count, pool, pool_pages) } {
        Ok(mappings) => mappings,
        Err(_) => unsupported_slot::<QUEUE, 31>(),
    };
    let queue = unsafe { &*this };
    let commands = &unsafe { &*queue.parent.as_ptr() }.commands;
    let result = commands.start_worker().and_then(|()| {
        commands
            .lock()
            .and_then(|mut runtime| runtime.map_pages(queue.id, mappings, commands.signal_event()))
    });
    commands.wake();
    if result.is_err() {
        unsupported_slot::<QUEUE, 31>();
    }
}

unsafe extern "system" fn present_x(
    this: *const Queue,
    count: u32,
    planes: *const presentation::GuestPlane,
    parameters: *const c_void,
) -> i32 {
    let queue = unsafe { &*this };
    if queue.desc.Type != D3D12_COMMAND_LIST_TYPE_DIRECT || count == 0 {
        return E_INVALIDARG;
    }
    if planes.is_null() || !planes.is_aligned() {
        return E_POINTER;
    }
    if count != 1 || !parameters.is_null() {
        return E_NOTIMPL;
    }
    let resource = match unsafe { (&*planes).resource() } {
        Ok(resource) => resource,
        Err(code) => return code,
    };
    let parent = queue.parent.as_ptr();
    let Some((source, _)) = (unsafe { resource::copy_texture(resource, parent) }) else {
        return E_INVALIDARG;
    };
    let device = unsafe { &*parent };
    if let Err(error) = device.commands.start_worker() {
        return error;
    }
    let turn = match device
        .commands
        .lock()
        .and_then(|mut runtime| runtime.begin_present(queue.id))
    {
        Ok(turn) => turn,
        Err(error) => return error,
    };
    if let Some(turn) = turn {
        device.commands.wake();
        if let Err(error) = turn.recv().unwrap_or(Err(E_FAIL)) {
            return error;
        }
    }
    let result = device
        .presentation
        .present(&device.host, &queue.host, queue.id, source);
    device.commands.finished_present(queue.id);
    result
}

unsafe extern "system" fn execute_x(
    this: *const Queue,
    count: u32,
    lists: *const *const c_void,
    _token: u64,
    flags: u32,
) {
    if !matches!(flags, 0 | 3) {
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
    let mut native = Vec::new();
    if native.try_reserve_exact(guests.len()).is_err() {
        unsupported_slot::<QUEUE, SLOT>();
    }
    for guest in guests {
        if (unsafe {
            command_list::append_for_execution(
                *guest,
                queue.parent.as_ptr(),
                queue.desc.Type,
                &mut native,
            )
        })
        .is_none()
        {
            drop(native);
            unsupported_slot::<QUEUE, SLOT>();
        }
    }
    let commands = &unsafe { &*queue.parent.as_ptr() }.commands;
    if commands.start_worker().is_err() {
        drop(native);
        unsupported_slot::<QUEUE, SLOT>();
    }
    let result = match commands.lock() {
        Ok(mut runtime) => runtime.execute(queue.id, native, commands.signal_event()),
        Err(error) => {
            drop(native);
            Err(error)
        }
    };
    commands.wake();
    if result.is_err() {
        unsupported_slot::<QUEUE, SLOT>();
    }
}

unsafe extern "system" fn signal(this: *const Queue, fence: *const c_void, value: u64) -> i32 {
    let queue = unsafe { &*this };
    let Some(fence) = (unsafe { fence::values_for(fence, &queue.parent) }) else {
        return E_INVALIDARG;
    };
    let commands = &unsafe { &*queue.parent.as_ptr() }.commands;
    if let Err(error) = commands.start_worker() {
        return error;
    }
    let result = match commands.lock() {
        Ok(mut runtime) => runtime.signal(queue.id, fence, value, commands.signal_event()),
        Err(error) => Err(error),
    };
    commands.wake();
    result.err().unwrap_or(S_OK)
}

unsafe extern "system" fn wait(this: *const Queue, fence: *const c_void, value: u64) -> i32 {
    let queue = unsafe { &*this };
    let Some(fence) = (unsafe { fence::values_for(fence, &queue.parent) }) else {
        return E_INVALIDARG;
    };
    let commands = &unsafe { &*queue.parent.as_ptr() }.commands;
    let result = commands
        .lock()
        .and_then(|mut runtime| runtime.wait(queue.id, fence, value));
    commands.wake();
    result.err().unwrap_or(S_OK)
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
