use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::{
    Win32::System::{Diagnostics::Debug::RaiseException, SystemServices::EXCEPTION_NONCONTINUABLE},
    core::GUID,
};

pub(super) const IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const PAGEABLE: GUID = GUID::from_u128(0x63ee58fb_1268_4835_86da_f008ce62f0d6);
pub(super) const DEVICE_CHILD: GUID = GUID::from_u128(0x905db94b_a00c_4140_9df5_2b64ca9ea357);
pub(super) const OBJECT: GUID = GUID::from_u128(0xc4fec28f_7966_4e95_9f94_f431cb56c3b8);
pub(super) const DEVICE: usize = 0;
pub(super) const QUEUE: usize = 1;
pub(super) const FENCE: usize = 2;
pub(super) const ALLOCATOR: usize = 3;
pub(super) const COMMAND_LIST: usize = 4;
pub(super) const RESOURCE: usize = 5;
pub(super) const DESCRIPTOR_HEAP: usize = 6;
pub(super) const BVH: usize = 8;
pub(super) const QUERY_HEAP: usize = 9;
pub(super) const COMMAND_SIGNATURE: usize = 10;
const UNSUPPORTED_SLOT_EXCEPTION: u32 = 0xe053_5801;

#[repr(transparent)]
pub(super) struct Vtable<const N: usize>(pub [*const (); N]);

unsafe impl<const N: usize> Sync for Vtable<N> {}

#[repr(C)]
pub(super) struct Header<const N: usize> {
    vtable: &'static Vtable<N>,
    bits: u32,
    references: AtomicU32,
}

impl<const N: usize> Header<N> {
    pub(super) const fn new(vtable: &'static Vtable<N>) -> Self {
        Self {
            vtable,
            bits: 0,
            references: AtomicU32::new(1),
        }
    }

    pub(super) fn retain(&self) -> u32 {
        self.references
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
                count.checked_add(1)
            })
            .map_or(u32::MAX, |previous| previous + 1)
    }

    pub(super) fn release(&self) -> u32 {
        self.references.fetch_sub(1, Ordering::AcqRel) - 1
    }
}

const _: () = {
    assert!(std::mem::offset_of!(Header<1>, vtable) == 0);
    assert!(std::mem::offset_of!(Header<1>, references) == 0xc);
    assert!(size_of::<Header<1>>() == 0x10);
};

pub(super) fn same_interface(actual: &GUID, expected: &GUID) -> bool {
    actual.data1 == expected.data1
        && actual.data2 == expected.data2
        && actual.data3 == expected.data3
        && actual.data4 == expected.data4
}

pub(super) fn pageable_interface(iid: &GUID, concrete: GUID) -> bool {
    [concrete, PAGEABLE, DEVICE_CHILD, OBJECT, IUNKNOWN]
        .iter()
        .any(|supported| same_interface(iid, supported))
}

pub(super) extern "system" fn unsupported_slot<const OBJECT: usize, const SLOT: usize>() -> ! {
    let arguments = [SLOT, OBJECT];
    unsafe {
        RaiseException(
            UNSUPPORTED_SLOT_EXCEPTION,
            EXCEPTION_NONCONTINUABLE,
            arguments.len() as u32,
            arguments.as_ptr(),
        );
    }
    std::process::abort()
}

macro_rules! unsupported_slots {
    ($object:ident; $($slot:literal),+ $(,)?) => {
        [$($crate::object::unsupported_slot::<$object, $slot> as *const ()),+]
    };
}

pub(super) use unsupported_slots;
