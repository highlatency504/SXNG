use std::{ffi::c_void, os::windows::ffi::OsStringExt, path::PathBuf, ptr, slice};

use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOINTERFACE, E_POINTER, ERROR_INSUFFICIENT_BUFFER, S_OK},
        Graphics::Direct3D12::ID3D12Device,
    },
    core::{IUnknown, Interface},
};

use super::{
    diagnostic::{Diagnostic, Failure, Phase},
    identity::AdapterIdentity,
    interface::{self, InterfaceDesc},
    pipeline::{Binding, CreateResult, Factory, GRAPHICS, Pipeline, Stage},
    stream::{GraphicsState, MAX_STREAM},
};

const FACTORY_TAG: u64 = u64::from_le_bytes(*b"SXNGPLF1");
const PIPELINE_TAG: u64 = u64::from_le_bytes(*b"SXNGPLO1");
const VERSION: u32 = 1;
const CONSOLE_NUMBERING: u32 = 1;
const MAX_PATH_UNITS: usize = 1024;
const MAX_CODE: usize = 64 << 20;
const MAX_BINDINGS: u32 = 64;

#[repr(C)]
pub struct FactoryDesc {
    version: u32,
    flags: u32,
    cache_directory: *const u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Blob {
    data: *const u8,
    size: usize,
}

#[repr(C)]
pub struct GraphicsRequest {
    version: u32,
    flags: u32,
    root_signature: Blob,
    vs: Blob,
    ps: Blob,
    ds: Blob,
    hs: Blob,
    gs: Blob,
    amplification: Blob,
    mesh: Blob,
    stream: Blob,
}

#[repr(C)]
pub struct ComputeRequest {
    version: u32,
    flags: u32,
    root_signature: Blob,
    cs: Blob,
}

const _: () = assert!(size_of::<FactoryDesc>() == 16);
const _: () = assert!(size_of::<Blob>() == 16);
const _: () = assert!(size_of::<GraphicsRequest>() == 152);
const _: () = assert!(size_of::<ComputeRequest>() == 40);

#[repr(C)]
pub struct FactoryObject {
    tag: u64,
    factory: Factory,
}

#[repr(C)]
pub struct PipelineObject {
    tag: u64,
    pipeline: Pipeline,
}

unsafe fn tagged<'a, T>(object: *const T, tag: u64) -> Option<&'a T> {
    if object.is_null() || !object.is_aligned() || unsafe { object.cast::<u64>().read() } != tag {
        return None;
    }
    Some(unsafe { &*object })
}

unsafe fn begin(diagnostic: *mut Diagnostic) -> Result<(), i32> {
    if diagnostic.is_null() {
        return Ok(());
    }
    if !diagnostic.is_aligned() {
        return Err(E_POINTER.0);
    }
    unsafe { diagnostic.write(Diagnostic::default()) };
    Ok(())
}

unsafe fn report(diagnostic: *mut Diagnostic, failure: Failure) -> i32 {
    if !diagnostic.is_null() {
        unsafe { diagnostic.write(failure.diagnostic()) };
    }
    failure.code.0
}

unsafe fn bytes<'a>(blob: Blob, limit: usize) -> Result<&'a [u8], Failure> {
    match (blob.data.is_null(), blob.size) {
        (true, 0) => Ok(&[]),
        (false, size) if size > 0 && size <= limit => {
            Ok(unsafe { slice::from_raw_parts(blob.data, size) })
        }
        _ => Err(Failure::invalid(Phase::Config)),
    }
}

unsafe fn output<T>(out: *mut *mut T) -> Result<(), i32> {
    if out.is_null() || !out.is_aligned() {
        return Err(E_POINTER.0);
    }
    unsafe { out.write(ptr::null_mut()) };
    Ok(())
}

unsafe fn directory(text: *const u16) -> Result<Option<PathBuf>, Failure> {
    if text.is_null() {
        return Ok(None);
    }
    if !text.is_aligned() {
        return Err(Failure::invalid(Phase::Config));
    }
    let mut units = Vec::new();
    loop {
        let unit = unsafe { text.add(units.len()).read() };
        if unit == 0 {
            break;
        }
        if units.len() == MAX_PATH_UNITS {
            return Err(Failure::invalid(Phase::Config));
        }
        units.push(unit);
    }
    if units.is_empty() {
        return Err(Failure::invalid(Phase::Config));
    }
    Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(&units))))
}

fn publish<T>(out: *mut *mut T, value: T) {
    unsafe { out.write(Box::into_raw(Box::new(value))) };
}

#[unsafe(export_name = "SxngPipelineFactoryCreate")]
unsafe extern "system" fn factory_create(
    device: *mut c_void,
    desc: *const FactoryDesc,
    out: *mut *mut FactoryObject,
    diagnostic: *mut Diagnostic,
) -> i32 {
    if let Err(code) = unsafe { output(out) }.and_then(|()| unsafe { begin(diagnostic) }) {
        return code;
    }
    let invalid = Failure::invalid(Phase::Config);
    if !desc.is_aligned() {
        return unsafe { report(diagnostic, invalid) };
    }
    let cache = match unsafe { desc.as_ref() } {
        None => None,
        Some(desc) if desc.version == VERSION && desc.flags == 0 => {
            match unsafe { directory(desc.cache_directory) } {
                Ok(cache) => cache,
                Err(failure) => return unsafe { report(diagnostic, failure) },
            }
        }
        Some(_) => return unsafe { report(diagnostic, invalid) },
    };
    let Some(device) = (unsafe { IUnknown::from_raw_borrowed(&device) })
        .and_then(|unknown| unknown.cast::<ID3D12Device>().ok())
    else {
        return unsafe { report(diagnostic, Failure::new(Phase::Config, E_NOINTERFACE)) };
    };
    match Factory::new(&device, cache) {
        Ok(factory) => {
            publish(
                out,
                FactoryObject {
                    tag: FACTORY_TAG,
                    factory,
                },
            );
            S_OK.0
        }
        Err(failure) => unsafe { report(diagnostic, failure) },
    }
}

#[unsafe(export_name = "SxngPipelineFactoryAdapter")]
unsafe extern "system" fn factory_adapter(
    factory: *const FactoryObject,
    out: *mut AdapterIdentity,
) -> i32 {
    if out.is_null() || !out.is_aligned() {
        return E_POINTER.0;
    }
    let Some(factory) = (unsafe { tagged(factory, FACTORY_TAG) }) else {
        return E_INVALIDARG.0;
    };
    unsafe { out.write(factory.factory.adapter) };
    S_OK.0
}

#[unsafe(export_name = "SxngPipelineFactoryDestroy")]
unsafe extern "system" fn factory_destroy(factory: *mut FactoryObject) -> i32 {
    if unsafe { tagged(factory, FACTORY_TAG) }.is_none() {
        return E_INVALIDARG.0;
    }
    unsafe { (*factory).tag = 0 };
    drop(unsafe { Box::from_raw(factory) });
    S_OK.0
}

struct Graphics<'a> {
    root: &'a [u8],
    stages: Vec<Stage<'a>>,
    state: GraphicsState,
}

unsafe fn graphics<'a>(request: *const GraphicsRequest) -> Result<Graphics<'a>, Failure> {
    let invalid = Failure::invalid(Phase::Config);
    let request = unsafe { request.as_ref() }
        .filter(|_| request.is_aligned())
        .ok_or(invalid)?;
    if request.version != VERSION || request.flags & !CONSOLE_NUMBERING != 0 {
        return Err(invalid);
    }
    let root = unsafe { bytes(request.root_signature, MAX_CODE) }?;
    if root.is_empty() {
        return Err(Failure::invalid(Phase::RootSignature));
    }
    let mut stages = Vec::new();
    for (kind, blob) in [
        (1, request.vs),
        (4, request.hs),
        (3, request.ds),
        (5, request.gs),
        (24, request.amplification),
        (25, request.mesh),
        (2, request.ps),
    ] {
        let code = unsafe { bytes(blob, MAX_CODE) }?;
        if !code.is_empty() {
            stages.push(Stage { kind, code });
        }
    }
    let stream = unsafe { bytes(request.stream, MAX_STREAM) }?;
    if !stream.as_ptr().cast::<u64>().is_aligned() {
        return Err(Failure::invalid(Phase::Stream));
    }
    let state = unsafe { GraphicsState::parse(stream, request.flags & CONSOLE_NUMBERING != 0) }?;
    Factory::graphics_stages(&stages)?;
    Ok(Graphics {
        root,
        stages,
        state,
    })
}

unsafe fn finish(
    created: Result<Pipeline, Failure>,
    out: *mut *mut PipelineObject,
    result: *mut CreateResult,
    diagnostic: *mut Diagnostic,
) -> i32 {
    match created {
        Ok(pipeline) => {
            if !result.is_null() {
                unsafe { result.write(pipeline.result) };
            }
            publish(
                out,
                PipelineObject {
                    tag: PIPELINE_TAG,
                    pipeline,
                },
            );
            S_OK.0
        }
        Err(failure) => unsafe { report(diagnostic, failure) },
    }
}

unsafe fn prepare(
    out: *mut *mut PipelineObject,
    result: *mut CreateResult,
    diagnostic: *mut Diagnostic,
) -> Result<(), i32> {
    unsafe { output(out) }?;
    unsafe { begin(diagnostic) }?;
    if !result.is_null() {
        if !result.is_aligned() {
            return Err(E_POINTER.0);
        }
        unsafe { result.write(CreateResult::default()) };
    }
    Ok(())
}

#[unsafe(export_name = "SxngPipelineIdentifyGraphics")]
unsafe extern "system" fn identify_graphics(
    factory: *const FactoryObject,
    request: *const GraphicsRequest,
    result: *mut CreateResult,
    diagnostic: *mut Diagnostic,
) -> i32 {
    if result.is_null() || !result.is_aligned() {
        return E_POINTER.0;
    }
    unsafe { result.write(CreateResult::default()) };
    if let Err(code) = unsafe { begin(diagnostic) } {
        return code;
    }
    let Some(factory) = (unsafe { tagged(factory, FACTORY_TAG) }) else {
        return unsafe { report(diagnostic, Failure::invalid(Phase::Config)) };
    };
    let identified = unsafe { graphics(request) }.and_then(|graphics| {
        factory
            .factory
            .identify(graphics.root, &graphics.stages, Some(&graphics.state))
    });
    match identified {
        Ok((identity, content)) => {
            unsafe {
                result.write(CreateResult {
                    identity,
                    content,
                    cache: 0,
                    kind: GRAPHICS,
                })
            };
            S_OK.0
        }
        Err(failure) => unsafe { report(diagnostic, failure) },
    }
}

#[unsafe(export_name = "SxngPipelineCreateGraphics")]
unsafe extern "system" fn create_graphics(
    factory: *const FactoryObject,
    request: *const GraphicsRequest,
    out: *mut *mut PipelineObject,
    result: *mut CreateResult,
    diagnostic: *mut Diagnostic,
) -> i32 {
    if let Err(code) = unsafe { prepare(out, result, diagnostic) } {
        return code;
    }
    let Some(factory) = (unsafe { tagged(factory, FACTORY_TAG) }) else {
        return unsafe { report(diagnostic, Failure::invalid(Phase::Config)) };
    };
    let created = unsafe { graphics(request) }.and_then(|graphics| {
        factory
            .factory
            .create_graphics(graphics.root, &graphics.stages, &graphics.state)
    });
    unsafe { finish(created, out, result, diagnostic) }
}

#[unsafe(export_name = "SxngPipelineCreateCompute")]
unsafe extern "system" fn create_compute(
    factory: *const FactoryObject,
    request: *const ComputeRequest,
    out: *mut *mut PipelineObject,
    result: *mut CreateResult,
    diagnostic: *mut Diagnostic,
) -> i32 {
    if let Err(code) = unsafe { prepare(out, result, diagnostic) } {
        return code;
    }
    let Some(factory) = (unsafe { tagged(factory, FACTORY_TAG) }) else {
        return unsafe { report(diagnostic, Failure::invalid(Phase::Config)) };
    };
    let created = (|| {
        let invalid = Failure::invalid(Phase::Config);
        let request = unsafe { request.as_ref() }
            .filter(|_| request.is_aligned())
            .ok_or(invalid)?;
        if request.version != VERSION || request.flags != 0 {
            return Err(invalid);
        }
        let root = unsafe { bytes(request.root_signature, MAX_CODE) }?;
        if root.is_empty() {
            return Err(Failure::invalid(Phase::RootSignature));
        }
        let code = unsafe { bytes(request.cs, MAX_CODE) }?;
        let stage = Stage { kind: 6, code };
        factory.factory.create_compute(root, &stage)
    })();
    unsafe { finish(created, out, result, diagnostic) }
}

unsafe fn lend(object: &impl Interface, out: *mut *mut c_void) -> i32 {
    unsafe { out.write(object.clone().into_raw()) };
    S_OK.0
}

#[unsafe(export_name = "SxngPipelineState")]
unsafe extern "system" fn pipeline_state(
    pipeline: *const PipelineObject,
    out: *mut *mut c_void,
) -> i32 {
    if let Err(code) = unsafe { output(out) } {
        return code;
    }
    match unsafe { tagged(pipeline, PIPELINE_TAG) } {
        Some(object) => unsafe { lend(&object.pipeline.state, out) },
        None => E_INVALIDARG.0,
    }
}

#[unsafe(export_name = "SxngPipelineRootSignature")]
unsafe extern "system" fn pipeline_root(
    pipeline: *const PipelineObject,
    out: *mut *mut c_void,
) -> i32 {
    if let Err(code) = unsafe { output(out) } {
        return code;
    }
    match unsafe { tagged(pipeline, PIPELINE_TAG) } {
        Some(object) => unsafe { lend(&object.pipeline.root, out) },
        None => E_INVALIDARG.0,
    }
}

#[unsafe(export_name = "SxngPipelineCheckBindings")]
unsafe extern "system" fn check_bindings(
    pipeline: *const PipelineObject,
    bindings: *const Binding,
    count: u32,
    resources: u32,
    samplers: u32,
    diagnostic: *mut Diagnostic,
) -> i32 {
    if let Err(code) = unsafe { begin(diagnostic) } {
        return code;
    }
    let Some(object) = (unsafe { tagged(pipeline, PIPELINE_TAG) }) else {
        return unsafe { report(diagnostic, Failure::invalid(Phase::Config)) };
    };
    let list = match (bindings.is_null(), count) {
        (_, 0) => &[][..],
        (false, count) if count <= MAX_BINDINGS && bindings.is_aligned() => unsafe {
            slice::from_raw_parts(bindings, count as usize)
        },
        _ => return unsafe { report(diagnostic, Failure::invalid(Phase::Config)) },
    };
    match object.pipeline.check(list, resources, samplers) {
        Ok(()) => S_OK.0,
        Err(failure) => unsafe { report(diagnostic, failure) },
    }
}

#[unsafe(export_name = "SxngPipelineDestroy")]
unsafe extern "system" fn pipeline_destroy(pipeline: *mut PipelineObject) -> i32 {
    if unsafe { tagged(pipeline, PIPELINE_TAG) }.is_none() {
        return E_INVALIDARG.0;
    }
    unsafe { (*pipeline).tag = 0 };
    drop(unsafe { Box::from_raw(pipeline) });
    S_OK.0
}

#[unsafe(export_name = "SxngPipelineBuildRootSignature")]
unsafe extern "system" fn build_root_signature(
    desc: *const InterfaceDesc,
    buffer: *mut u8,
    capacity: usize,
    size: *mut usize,
    diagnostic: *mut Diagnostic,
) -> i32 {
    if size.is_null() || !size.is_aligned() {
        return E_POINTER.0;
    }
    unsafe { size.write(0) };
    if let Err(code) = unsafe { begin(diagnostic) } {
        return code;
    }
    let Some(desc) = (unsafe { desc.as_ref() }).filter(|_| desc.is_aligned()) else {
        return unsafe { report(diagnostic, Failure::invalid(Phase::Config)) };
    };
    match unsafe { interface::build(desc) } {
        Ok(bytes) => {
            unsafe { size.write(bytes.len()) };
            if buffer.is_null() || capacity < bytes.len() {
                return ERROR_INSUFFICIENT_BUFFER.to_hresult().0;
            }
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len()) };
            S_OK.0
        }
        Err(failure) => unsafe { report(diagnostic, failure) },
    }
}
