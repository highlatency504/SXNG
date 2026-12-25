#![cfg(all(windows, target_arch = "x86_64"))]
#![allow(non_snake_case)]

use std::ffi::c_void;

#[link(name = "d3d12_xs", kind = "raw-dylib")]
unsafe extern "system" {
    fn SxngBvhConstruct(this: *mut c_void, device: *mut c_void) -> *mut c_void;
    fn SxngBvhDestroy(this: *mut c_void);
    fn SxngBvhSetMortonCodes(this: *mut c_void, enabled: u8);
    fn SxngBvhPrebuild(
        this: *mut c_void,
        inputs: *const c_void,
        stream: *const c_void,
        out: *mut c_void,
    );
    fn SxngBvhBuild(
        this: *mut c_void,
        list: *const c_void,
        count: u32,
        descriptions: *const c_void,
    );
    fn SxngBvhRehydrate(
        this: *mut c_void,
        list: *const c_void,
        count: u32,
        descriptions: *const c_void,
        sources: *const u64,
    ) -> i32;
    fn SxngBvhCopy(
        this: *mut c_void,
        list: *const c_void,
        destination: u64,
        source: u64,
        mode: i32,
    );
}

#[unsafe(export_name = "??0XboxBvhBuilder@@QEAA@PEAUID3D12Device11@@_N@Z")]
unsafe extern "system" fn construct(
    this: *mut c_void,
    device: *mut c_void,
    _enabled: u8,
) -> *mut c_void {
    unsafe { SxngBvhConstruct(this, device) }
}

#[unsafe(export_name = "??1XboxBvhBuilder@@QEAA@XZ")]
unsafe extern "system" fn destroy(this: *mut c_void) {
    unsafe { SxngBvhDestroy(this) }
}

#[unsafe(export_name = "?Set64BitMortonCodes@XboxBvhBuilder@@QEAAX_N@Z")]
unsafe extern "system" fn set_morton_codes(this: *mut c_void, enabled: u8) {
    unsafe { SxngBvhSetMortonCodes(this, enabled) }
}

#[unsafe(export_name = "?GetRaytracingAccelerationStructurePrebuildInfo@XboxBvhBuilder@@QEAAXPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS@@PEBUD3D12XBOX_XDXR_STREAM_DESC@@PEAUD3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO@@@Z")]
unsafe extern "system" fn prebuild(
    this: *mut c_void,
    inputs: *const c_void,
    stream: *const c_void,
    out: *mut c_void,
) {
    unsafe { SxngBvhPrebuild(this, inputs, stream, out) }
}

#[unsafe(export_name = "?BuildRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList6@@IPEBUD3D12XBOX_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_BATCHED_DESC2@@@Z")]
unsafe extern "system" fn build(
    this: *mut c_void,
    list: *const c_void,
    count: u32,
    descriptions: *const c_void,
) {
    unsafe { SxngBvhBuild(this, list, count, descriptions) }
}

#[unsafe(export_name = "?RehydrateRaytracingAccelerationStructureBatched2X@XboxBvhBuilder@@QEAAJPEAUID3D12GraphicsCommandList8@@IPEBUD3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC@@PEB_K@Z")]
unsafe extern "system" fn rehydrate(
    this: *mut c_void,
    list: *const c_void,
    count: u32,
    descriptions: *const c_void,
    sources: *const u64,
) -> i32 {
    unsafe { SxngBvhRehydrate(this, list, count, descriptions, sources) }
}

#[unsafe(export_name = "?CopyRaytracingAccelerationStructure@XboxBvhBuilder@@QEAAXPEAUID3D12GraphicsCommandList4@@_K1W4D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE@@@Z")]
unsafe extern "system" fn copy(
    this: *mut c_void,
    list: *const c_void,
    destination: u64,
    source: u64,
    mode: i32,
) {
    unsafe { SxngBvhCopy(this, list, destination, source, mode) }
}
