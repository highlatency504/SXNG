use std::{ffi::c_void, ptr};

use windows::{
    Win32::Graphics::Direct3D12::{
        D3D12_COMMAND_LIST_TYPE, D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_COMMAND_LIST_TYPE_DIRECT,
        D3D12_QUERY_HEAP_DESC, D3D12_QUERY_HEAP_TYPE_OCCLUSION, D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
        D3D12_QUERY_TYPE, D3D12_QUERY_TYPE_BINARY_OCCLUSION, D3D12_QUERY_TYPE_OCCLUSION,
        D3D12_QUERY_TYPE_TIMESTAMP, ID3D12QueryHeap,
    },
    core::PCWSTR,
};
use windows_sys::{
    Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, S_OK},
    core::GUID,
};

use super::{
    device::{Device, DeviceRef},
    object::{Header, QUERY_HEAP, Vtable, pageable_interface, unsupported_slots},
};

const QUERY_HEAP_IID: GUID = GUID::from_u128(0x0d9658ae_ed45_469e_a61d_970ec583cab4);

#[repr(C)]
pub(super) struct Heap {
    object: Header<8>,
    pub(super) native: ID3D12QueryHeap,
    desc: D3D12_QUERY_HEAP_DESC,
    parent: DeviceRef,
}

const _: () = {
    assert!(std::mem::offset_of!(Heap, object) == 0);
    assert!(size_of::<D3D12_QUERY_HEAP_DESC>() == 12);
    assert!(align_of::<D3D12_QUERY_HEAP_DESC>() == 4);
};

static VTABLE: Vtable<8> = {
    let mut slots = unsupported_slots![QUERY_HEAP; 0, 1, 2, 3, 4, 5, 6, 7];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[6] = set_name as *const ();
    slots[7] = get_device as *const ();
    Vtable(slots)
};

pub(super) unsafe extern "system" fn create(
    parent: *mut Device,
    desc: *const D3D12_QUERY_HEAP_DESC,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_interface(iid, out) };
    if result != S_OK {
        return result;
    }
    if desc.is_null() || !desc.is_aligned() {
        return E_INVALIDARG;
    }
    let desc = unsafe { desc.read() };
    if desc.Count == 0 || desc.NodeMask > 1 {
        return E_INVALIDARG;
    }
    if !matches!(
        desc.Type,
        D3D12_QUERY_HEAP_TYPE_OCCLUSION | D3D12_QUERY_HEAP_TYPE_TIMESTAMP
    ) {
        return E_NOTIMPL;
    }

    let mut native = None;
    if let Err(error) = unsafe { (*parent).host.CreateQueryHeap(&desc, &mut native) } {
        return error.code().0;
    }
    let Some(native) = native else {
        return E_FAIL;
    };
    let heap = Box::new(Heap {
        object: Header::new(&VTABLE),
        native,
        desc,
        parent: unsafe { DeviceRef::retain(parent) },
    });
    unsafe { out.write(Box::into_raw(heap).cast()) };
    S_OK
}

impl Heap {
    pub(super) unsafe fn acquire<'a>(
        object: *const c_void,
        parent: *mut Device,
        list: D3D12_COMMAND_LIST_TYPE,
        kind: D3D12_QUERY_TYPE,
        start: u32,
        count: u32,
    ) -> Option<&'a Self> {
        let table = object.cast::<*const Vtable<8>>();
        if table.is_null() || !table.is_aligned() || unsafe { table.read() } != &raw const VTABLE {
            return None;
        }
        let heap = unsafe { &*object.cast::<Self>() };
        let end = start.checked_add(count)?;
        if heap.parent.as_ptr() != parent || end > heap.desc.Count {
            return None;
        }
        match kind {
            D3D12_QUERY_TYPE_OCCLUSION | D3D12_QUERY_TYPE_BINARY_OCCLUSION
                if list == D3D12_COMMAND_LIST_TYPE_DIRECT
                    && heap.desc.Type == D3D12_QUERY_HEAP_TYPE_OCCLUSION =>
            {
                Some(heap)
            }
            D3D12_QUERY_TYPE_TIMESTAMP
                if matches!(
                    list,
                    D3D12_COMMAND_LIST_TYPE_DIRECT | D3D12_COMMAND_LIST_TYPE_COMPUTE
                ) && heap.desc.Type == D3D12_QUERY_HEAP_TYPE_TIMESTAMP =>
            {
                Some(heap)
            }
            _ => None,
        }
    }
}

unsafe fn validate_interface(iid: *const GUID, out: *mut *mut c_void) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER;
    }
    unsafe { out.write(ptr::null_mut()) };
    if iid.is_null() || !iid.is_aligned() {
        return E_INVALIDARG;
    }
    if !pageable_interface(unsafe { &*iid }, QUERY_HEAP_IID) {
        return E_NOINTERFACE;
    }
    S_OK
}

unsafe extern "system" fn query(this: *mut Heap, iid: *const GUID, out: *mut *mut c_void) -> i32 {
    let result = unsafe { validate_interface(iid, out) };
    if result == S_OK {
        unsafe {
            retain(this);
            out.write(this.cast());
        }
    }
    result
}

unsafe extern "system" fn retain(this: *const Heap) -> u32 {
    unsafe { (*this).object.retain() }
}

unsafe extern "system" fn release(this: *mut Heap) -> u32 {
    let remaining = unsafe { (*this).object.release() };
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn set_name(this: *const Heap, name: *const u16) -> i32 {
    if name.is_null() {
        return E_INVALIDARG;
    }
    unsafe { (*this).native.SetName(PCWSTR(name)) }.map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn get_device(
    this: *const Heap,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { (*this).parent.query(iid, out) }
}
