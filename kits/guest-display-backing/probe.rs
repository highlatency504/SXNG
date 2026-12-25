use std::{
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

const S_OK: i32 = 0;
const E_OUTOFMEMORY: i32 = 0x8007_000e_u32 as i32;
const FOOTPRINT: usize = 0x01fe_0000;
const CAPACITY: u64 = 64 << 20;
const DISPLAY: u32 = 8;
const ATTRIBUTES: u64 = (128 << 16) | (2 << 14) | (16 << 24) | (1 << 29);

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const DEVICE: Guid = Guid(
    0x5405c344,
    0xd457,
    0x444e,
    [0xb4, 0xdd, 0x23, 0x66, 0xe4, 0x5a, 0xee, 0x39],
);
const RESOURCE: Guid = Guid(
    0x696442be,
    0xa72e,
    0x4059,
    [0xbc, 0x79, 0x5b, 0x5c, 0x98, 0x04, 0x0f, 0xad],
);

#[repr(C)]
struct Hooks {
    allocate: extern "system" fn(usize, u64) -> *mut c_void,
    free: extern "system" fn(*mut c_void, u64),
}

#[repr(C, align(8))]
struct Description([u32; 16]);

#[unsafe(no_mangle)]
static __XMemAllocationHooks__: Hooks = Hooks { allocate, free };

#[repr(C)]
struct VirtualConfig {
    flags: u32,
    table_pages: u32,
    preserved_bytes: u32,
    lowest: u64,
    highest: u64,
}

static POOL_BASE: AtomicUsize = AtomicUsize::new(0);
static FAIL: AtomicBool = AtomicBool::new(false);
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static FREED: AtomicUsize = AtomicUsize::new(0);
static LAST_ADDRESS: AtomicUsize = AtomicUsize::new(0);
static BAD_ATTRIBUTES: AtomicBool = AtomicBool::new(false);

#[link(name = "xmem", kind = "raw-dylib")]
unsafe extern "system" {
    fn XMemAllocDefault(bytes: usize, attributes: u64) -> *mut c_void;
    fn XMemFreeDefault(address: *mut c_void, attributes: u64);
    fn SxngValidateGraphicsReadRange(address: usize, bytes: usize) -> i32;
}

#[link(name = "d3d12_xs", kind = "raw-dylib")]
unsafe extern "system" {
    fn D3D12ConfigureVirtualMemoryX(config: *mut VirtualConfig) -> i32;
    fn D3D12XboxCreateDevice(
        adapter: *const c_void,
        version: *const u32,
        iid: *const Guid,
        output: *mut *mut c_void,
    ) -> i32;
    fn SxngConfigureDisplayBudget(device: *mut c_void, bytes: u64) -> i32;
    fn SxngGetDisplayBudget(device: *mut c_void, out: *mut [u64; 2]) -> i32;
}

extern "system" fn allocate(bytes: usize, attributes: u64) -> *mut c_void {
    if bytes != FOOTPRINT || attributes != ATTRIBUTES {
        BAD_ATTRIBUTES.store(true, SeqCst);
        return ptr::null_mut();
    }
    if FAIL.load(SeqCst) {
        return ptr::null_mut();
    }
    let index = ALLOCATED.fetch_add(1, SeqCst);
    let at = POOL_BASE.load(SeqCst) + index * FOOTPRINT;
    if index >= 2 {
        BAD_ATTRIBUTES.store(true, SeqCst);
        return ptr::null_mut();
    }
    LAST_ADDRESS.store(at, SeqCst);
    ptr::with_exposed_provenance_mut(at)
}

extern "system" fn free(address: *mut c_void, attributes: u64) {
    let base = POOL_BASE.load(SeqCst);
    if attributes != ATTRIBUTES || ![base, base + FOOTPRINT].contains(&address.addr()) {
        BAD_ATTRIBUTES.store(true, SeqCst);
    }
    FREED.fetch_add(1, SeqCst);
}

unsafe fn method(value: *mut c_void, slot: usize) -> *const () {
    let vtable = unsafe { value.cast::<*const *const ()>().read() };
    unsafe { vtable.add(slot).read() }
}

unsafe fn release(value: *mut c_void) -> u32 {
    let release = unsafe {
        std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u32>(method(
            value, 2,
        ))
    };
    unsafe { release(value) }
}

unsafe fn display(device: *mut c_void) -> (i32, *mut c_void) {
    type Create = unsafe extern "system" fn(
        *mut c_void,
        *const u32,
        u32,
        *const Description,
        u32,
        *const c_void,
        *const c_void,
        u32,
        *const u32,
        *const Guid,
        *mut *mut c_void,
    ) -> i32;
    let create = unsafe { std::mem::transmute::<*const (), Create>(method(device, 127)) };
    let heap = [1, 0, 0, 1, 1];
    let desc = Description([
        3,
        0,
        0,
        0,
        3840,
        0,
        2160,
        0x0001_0001,
        28,
        1,
        0,
        0,
        0x300005,
        0,
        0,
        0,
    ]);
    let mut surface = ptr::dangling_mut();
    let result = unsafe {
        create(
            device,
            heap.as_ptr(),
            DISPLAY,
            &desc,
            0,
            ptr::null(),
            ptr::null(),
            0,
            ptr::null(),
            &RESOURCE,
            &mut surface,
        )
    };
    (result, surface)
}

fn main() {
    let mut config = VirtualConfig {
        flags: 0,
        table_pages: 4,
        preserved_bytes: 0,
        lowest: 0,
        highest: 0,
    };
    assert_eq!(unsafe { D3D12ConfigureVirtualMemoryX(&mut config) }, S_OK);
    let capacity = CAPACITY as usize;
    let base = unsafe { XMemAllocDefault(capacity, ATTRIBUTES) };
    assert!(!base.is_null());
    assert!(base.addr().is_multiple_of(2 << 20));
    assert!(base.addr() + capacity <= 1 << 40);
    assert_eq!(
        unsafe { SxngValidateGraphicsReadRange(base.addr(), capacity) },
        S_OK
    );
    POOL_BASE.store(base.addr(), SeqCst);
    let mut device = ptr::null_mut();
    assert_eq!(
        unsafe { D3D12XboxCreateDevice(ptr::null(), &0x0002_0004, &DEVICE, &mut device) },
        S_OK
    );
    assert_eq!(
        unsafe { SxngConfigureDisplayBudget(device, CAPACITY) },
        S_OK
    );
    let mut addresses = Vec::new();
    let mut displays = Vec::new();
    for _ in 0..2 {
        let (status, surface) = unsafe { display(device) };
        assert_eq!(status, S_OK, "display status {status:#x}");
        let query = unsafe {
            std::mem::transmute::<*const (), unsafe extern "system" fn(*mut c_void) -> u64>(method(
                surface, 11,
            ))
        };
        let address = unsafe { query(surface) } as usize;
        assert_eq!(address, LAST_ADDRESS.load(SeqCst));
        assert_ne!(address, 0);
        addresses.push(address);
        displays.push(surface);
    }
    assert_ne!(addresses[0], addresses[1]);
    let mut snapshot = [0; 2];
    assert_eq!(unsafe { SxngGetDisplayBudget(device, &mut snapshot) }, S_OK);
    assert_eq!(snapshot, [CAPACITY, 0]);
    assert_eq!(ALLOCATED.load(SeqCst), 2);

    FAIL.store(true, SeqCst);
    let (status, failed) = unsafe { display(device) };
    assert_eq!(status, E_OUTOFMEMORY);
    assert!(failed.is_null());

    for surface in displays {
        assert_eq!(unsafe { release(surface) }, 0);
    }
    assert_eq!(FREED.load(SeqCst), 2);
    assert!(!BAD_ATTRIBUTES.load(SeqCst));
    assert_eq!(unsafe { release(device) }, 0);
    unsafe { XMemFreeDefault(base, ATTRIBUTES) };
    assert_ne!(
        unsafe { SxngValidateGraphicsReadRange(base.addr(), capacity) },
        S_OK
    );
    println!(
        "Guest-owned display backing, allocation by graphics class and matching releases passed."
    );
}
