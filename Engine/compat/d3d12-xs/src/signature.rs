use std::{ffi::c_void, ptr};

use windows::{
    Win32::Graphics::Direct3D12::{
        D3D12_COMMAND_SIGNATURE_DESC, D3D12_DISPATCH_ARGUMENTS, D3D12_DISPATCH_MESH_ARGUMENTS,
        D3D12_DRAW_ARGUMENTS, D3D12_DRAW_INDEXED_ARGUMENTS, D3D12_INDIRECT_ARGUMENT_DESC,
        D3D12_INDIRECT_ARGUMENT_TYPE, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH,
        D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW,
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED, ID3D12CommandSignature, ID3D12RootSignature,
    },
    core::PCWSTR,
};
use windows_sys::{
    Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, S_OK},
    core::GUID,
};

use super::{
    device::{Device, DeviceRef},
    object::{COMMAND_SIGNATURE, Header, Vtable, pageable_interface, unsupported_slots},
};

const XBOX_DISPATCH_SINGLE: D3D12_INDIRECT_ARGUMENT_TYPE = D3D12_INDIRECT_ARGUMENT_TYPE(105);
const SIGNATURE_IID: GUID = GUID::from_u128(0xc36a797c_ec80_4f0a_8985_a7b2475082d1);

#[repr(C)]
pub(super) struct Signature {
    object: Header<8>,
    pub(super) native: ID3D12CommandSignature,
    pub(super) kind: D3D12_INDIRECT_ARGUMENT_TYPE,
    stride: u32,
    parent: DeviceRef,
}

const _: () = {
    assert!(std::mem::offset_of!(Signature, object) == 0);
    assert!(size_of::<D3D12_COMMAND_SIGNATURE_DESC>() == 24);
    assert!(size_of::<D3D12_INDIRECT_ARGUMENT_DESC>() == 16);
};

static VTABLE: Vtable<8> = {
    let mut slots = unsupported_slots![COMMAND_SIGNATURE; 0, 1, 2, 3, 4, 5, 6, 7];
    slots[0] = query as *const ();
    slots[1] = retain as *const ();
    slots[2] = release as *const ();
    slots[6] = set_name as *const ();
    slots[7] = get_device as *const ();
    Vtable(slots)
};

pub(super) unsafe extern "system" fn create(
    parent: *mut Device,
    desc: *const D3D12_COMMAND_SIGNATURE_DESC,
    root: *const c_void,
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
    let desc = unsafe { &*desc };
    if desc.NumArgumentDescs == 0
        || desc.pArgumentDescs.is_null()
        || !desc.pArgumentDescs.is_aligned()
        || desc.NodeMask > 1
        || !desc.ByteStride.is_multiple_of(4)
    {
        return E_INVALIDARG;
    }
    if desc.NumArgumentDescs != 1 || !root.is_null() {
        return E_NOTIMPL;
    }

    let words = desc.pArgumentDescs.cast::<u32>();
    let kind = match D3D12_INDIRECT_ARGUMENT_TYPE(unsafe { words.read() } as i32) {
        XBOX_DISPATCH_SINGLE if unsafe { words.add(1).read() } == 0 => {
            D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH
        }
        kind => kind,
    };
    let minimum = match kind {
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW => size_of::<D3D12_DRAW_ARGUMENTS>(),
        D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED => size_of::<D3D12_DRAW_INDEXED_ARGUMENTS>(),
        D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH => size_of::<D3D12_DISPATCH_ARGUMENTS>(),
        D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH_MESH => size_of::<D3D12_DISPATCH_MESH_ARGUMENTS>(),
        _ => return E_NOTIMPL,
    };
    if (desc.ByteStride as usize) < minimum {
        return E_INVALIDARG;
    }
    let argument = D3D12_INDIRECT_ARGUMENT_DESC {
        Type: kind,
        ..Default::default()
    };
    let host_desc = D3D12_COMMAND_SIGNATURE_DESC {
        ByteStride: desc.ByteStride,
        NumArgumentDescs: 1,
        pArgumentDescs: &argument,
        NodeMask: desc.NodeMask,
    };
    let mut native = None;
    if let Err(error) = unsafe {
        (*parent)
            .host
            .CreateCommandSignature(&host_desc, None::<&ID3D12RootSignature>, &mut native)
    } {
        return error.code().0;
    }
    let Some(native) = native else {
        return E_FAIL;
    };
    let signature = Box::new(Signature {
        object: Header::new(&VTABLE),
        native,
        kind,
        stride: desc.ByteStride,
        parent: unsafe { DeviceRef::retain(parent) },
    });
    unsafe { out.write(Box::into_raw(signature).cast()) };
    S_OK
}

impl Signature {
    pub(super) unsafe fn acquire<'a>(
        object: *const c_void,
        parent: *mut Device,
    ) -> Option<&'a Self> {
        let table = object.cast::<*const Vtable<8>>();
        if table.is_null() || !table.is_aligned() || unsafe { table.read() } != &raw const VTABLE {
            return None;
        }
        let signature = unsafe { &*object.cast::<Self>() };
        (signature.parent.as_ptr() == parent).then_some(signature)
    }

    pub(super) fn span(&self, count: u32) -> u64 {
        u64::from(count) * u64::from(self.stride)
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
    if !pageable_interface(unsafe { &*iid }, SIGNATURE_IID) {
        return E_NOINTERFACE;
    }
    S_OK
}

unsafe extern "system" fn query(
    this: *mut Signature,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    let result = unsafe { validate_interface(iid, out) };
    if result == S_OK {
        unsafe {
            retain(this);
            out.write(this.cast());
        }
    }
    result
}

unsafe extern "system" fn retain(this: *const Signature) -> u32 {
    unsafe { (*this).object.retain() }
}

unsafe extern "system" fn release(this: *mut Signature) -> u32 {
    let remaining = unsafe { (*this).object.release() };
    if remaining == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    remaining
}

unsafe extern "system" fn set_name(this: *const Signature, name: *const u16) -> i32 {
    if name.is_null() {
        return E_INVALIDARG;
    }
    unsafe { (*this).native.SetName(PCWSTR(name)) }.map_or_else(|error| error.code().0, |()| S_OK)
}

unsafe extern "system" fn get_device(
    this: *const Signature,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> i32 {
    unsafe { (*this).parent.query(iid, out) }
}
