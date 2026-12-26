use std::{ffi::c_void, slice};

use sxng_pipeline::{
    Factory, GraphicsState, MAX_STREAM, PipelineStream, RECTANGLE_TOPOLOGY, Stage,
};
use windows::Win32::Graphics::Direct3D12::*;
use windows_sys::{
    Win32::Foundation::{E_INVALIDARG, E_NOTIMPL},
    core::GUID,
};

use super::{
    compute::{self, Output, PipelineKind},
    device::Device,
    guest_program::{self, MAX_SHADER_BYTES},
    rectangles,
};

const _: () = assert!(size_of::<D3D12_GRAPHICS_PIPELINE_STATE_DESC>() == 656);

pub(super) struct QuadCoverage {
    active_samples: u64,
    native_mask: u64,
}

impl QuadCoverage {
    fn for_pipeline(state: &GraphicsState) -> Option<Self> {
        const REPEAT_FOR_FOUR_PIXELS: u64 = 0x0001_0001_0001_0001;
        if !(1..=16).contains(&state.samples.Count) {
            return None;
        }
        let active = (1_u64 << state.samples.Count) - 1;
        Some(Self {
            active_samples: active * REPEAT_FOR_FOUR_PIXELS,
            native_mask: (u64::from(state.sample_mask) & active) * REPEAT_FOR_FOUR_PIXELS,
        })
    }

    pub(super) fn matches(&self, guest_mask: u64) -> bool {
        guest_mask & self.active_samples == self.native_mask
    }
}

pub(super) unsafe extern "system" fn create_pipeline(
    parent: *mut Device,
    desc: *const D3D12_GRAPHICS_PIPELINE_STATE_DESC,
    iid: *const GUID,
    out: Output,
) -> i32 {
    if let Err(hr) = unsafe { compute::validate(iid, out, false) } {
        return hr;
    }
    if desc.is_null() || !desc.is_aligned() {
        return E_INVALIDARG;
    }
    let desc = unsafe { &*desc };
    if desc.CachedPSO.CachedBlobSizeInBytes != 0 {
        return E_NOTIMPL;
    }
    let root = unsafe {
        (&raw const desc.pRootSignature)
            .cast::<*const c_void>()
            .read()
    };
    if root.is_null() {
        return E_INVALIDARG;
    }
    let state = match unsafe { GraphicsState::from_legacy(desc) } {
        Ok(state) => state,
        Err(failure) => return failure.code.0,
    };
    let stages = [
        (1, desc.VS),
        (2, desc.PS),
        (3, desc.DS),
        (4, desc.HS),
        (5, desc.GS),
    ];
    unsafe { create_graphics(parent, root, &state, &stages, out) }
}

pub(super) unsafe extern "system" fn create_stream(
    parent: *mut Device,
    desc: *const D3D12_PIPELINE_STATE_STREAM_DESC,
    iid: *const GUID,
    out: Output,
) -> i32 {
    if let Err(hr) = unsafe { compute::validate(iid, out, false) } {
        return hr;
    }
    if desc.is_null() || !desc.is_aligned() {
        return E_INVALIDARG;
    }
    let desc = unsafe { &*desc };
    let bytes = desc.pPipelineStateSubobjectStream.cast::<u8>();
    if bytes.is_null()
        || !bytes.cast::<u64>().is_aligned()
        || desc.SizeInBytes == 0
        || desc.SizeInBytes > MAX_STREAM
    {
        return E_INVALIDARG;
    }
    let stream = unsafe { slice::from_raw_parts(bytes, desc.SizeInBytes) };
    let decoded = match unsafe { PipelineStream::decode(stream, true) } {
        Ok(decoded) => decoded,
        Err(failure) => return failure.code.0,
    };
    if let Some((_, shader)) = decoded.shaders.iter().find(|(kind, _)| *kind == 6) {
        if decoded.graphics_only_state || decoded.shaders.len() != 1 {
            return E_INVALIDARG;
        }
        let Some(root) = (unsafe { compute::root_layout(parent, decoded.root) }) else {
            return E_INVALIDARG;
        };
        unsafe { compute::create_compute(parent, root, *shader, out) }
    } else {
        unsafe { create_graphics(parent, decoded.root, &decoded.state, &decoded.shaders, out) }
    }
}

unsafe fn create_graphics(
    parent: *mut Device,
    root: *const c_void,
    state: &GraphicsState,
    shaders: &[(u32, D3D12_SHADER_BYTECODE)],
    out: Output,
) -> i32 {
    let Some(root) = (unsafe { compute::root_layout(parent, root) }) else {
        return E_INVALIDARG;
    };
    let mut stages = Vec::with_capacity(shaders.len());
    let mut translated = Vec::new();
    for (kind, shader) in shaders {
        if shader.BytecodeLength == 0 && shader.pShaderBytecode.is_null() {
            continue;
        }
        if !(4..=MAX_SHADER_BYTES).contains(&shader.BytecodeLength)
            || shader.pShaderBytecode.is_null()
        {
            return E_INVALIDARG;
        }
        let code =
            unsafe { slice::from_raw_parts(shader.pShaderBytecode.cast(), shader.BytecodeLength) };
        match guest_program::translate(code, *kind) {
            Ok(Some(stage)) => translated.push(stage),
            Ok(None) => (),
            Err(error) => return error,
        }
        stages.push(Stage { kind: *kind, code });
    }
    let device = unsafe { &*parent };
    let guest = if translated.is_empty() {
        if root.declares_direct_heaps() {
            return E_NOTIMPL;
        }
        None
    } else {
        if translated.len() != stages.len() {
            return E_NOTIMPL;
        }
        let plan = match guest_program::Plan::build(device, &mut translated, true) {
            Ok(plan) => plan,
            Err(error) => return error,
        };
        for (stage, native) in stages.iter_mut().zip(&translated) {
            stage.code = &native.code;
        }
        Some(plan)
    };
    let factory = device
        .pipeline_factory
        .get_or_init(|| Factory::new(&device.host, None).map_err(|failure| failure.code.0));
    let factory = match factory {
        Ok(factory) => factory,
        Err(error) => return *error,
    };
    let geometry;
    let kind = if state.topology == RECTANGLE_TOPOLOGY {
        geometry = match rectangles::compile(&stages) {
            Ok(code) => code,
            Err(error) => return error,
        };
        stages.push(Stage {
            kind: 5,
            code: &geometry,
        });
        PipelineKind::Rectangles
    } else if stages
        .iter()
        .any(|stage| stage.kind == D3D12_PIPELINE_STATE_SUBOBJECT_TYPE_MS.0 as u32)
    {
        PipelineKind::Mesh
    } else {
        PipelineKind::Graphics
    };
    let (serialized, host) = guest
        .as_ref()
        .map_or((root.serialized.as_ref(), &root.host), |guest| {
            (guest.serialized.as_slice(), &guest.root)
        });
    match factory.create_graphics_with_root(serialized, host, &stages, state) {
        Ok(program) => unsafe {
            compute::publish_pipeline(
                parent,
                program.state,
                root,
                guest,
                kind,
                QuadCoverage::for_pipeline(state),
                out,
            )
        },
        Err(failure) => failure.code.0,
    }
}
