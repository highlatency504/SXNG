use std::ptr;

use windows::{
    Win32::{
        Foundation::E_INVALIDARG,
        Graphics::{Direct3D::ID3DBlob, Direct3D12::*},
    },
    core::HRESULT,
};

use super::diagnostic::{Failure, Phase};

pub const INTERFACE_VERSION: u32 = 1;
pub const RESOURCE_HEAP: u32 = 1;
pub const SAMPLER_HEAP: u32 = 2;
pub const INPUT_LAYOUT: u32 = 4;
pub const USER_DATA_SPACE: u32 = 1000;
pub const VIEW_SPACE: u32 = 1001;
pub const SAMPLER_SPACE: u32 = 1002;
pub const MAX_USER_DATA: u32 = 64;
pub const MAX_STAGE_SAMPLERS: u32 = 256;
pub const MAX_VIEWS: u32 = 64;
const ROOT_BUDGET: u32 = 64;

pub const VIEW_CBV: u32 = 1;
pub const VIEW_SRV: u32 = 2;
pub const VIEW_UAV: u32 = 3;
pub const VIEW_SRV_TABLE: u32 = 4;
pub const VIEW_UAV_TABLE: u32 = 5;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StageInterface {
    pub stage: u32,
    pub user_data: u32,
    pub sampler_count: u32,
    pub reserved: u32,
    pub samplers: *const D3D12_STATIC_SAMPLER_DESC,
}

pub struct Stage<'a> {
    pub kind: u32,
    pub user_data: u32,
    pub samplers: &'a [D3D12_STATIC_SAMPLER_DESC],
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct RootView {
    pub kind: u32,
    pub register: u32,
}

#[repr(C)]
pub struct InterfaceDesc {
    pub version: u32,
    pub flags: u32,
    pub stage_count: u32,
    pub view_count: u32,
    pub stages: *const StageInterface,
    pub views: *const RootView,
}

const _: () = assert!(size_of::<StageInterface>() == 24);
const _: () = assert!(size_of::<RootView>() == 8);
const _: () = assert!(size_of::<InterfaceDesc>() == 32);

fn visibility(stage: u32) -> Option<D3D12_SHADER_VISIBILITY> {
    Some(match stage {
        1 => D3D12_SHADER_VISIBILITY_VERTEX,
        2 => D3D12_SHADER_VISIBILITY_PIXEL,
        3 => D3D12_SHADER_VISIBILITY_DOMAIN,
        4 => D3D12_SHADER_VISIBILITY_HULL,
        5 => D3D12_SHADER_VISIBILITY_GEOMETRY,
        6 => D3D12_SHADER_VISIBILITY_ALL,
        24 => D3D12_SHADER_VISIBILITY_AMPLIFICATION,
        25 => D3D12_SHADER_VISIBILITY_MESH,
        _ => return None,
    })
}

const VOLATILE_RANGE: D3D12_DESCRIPTOR_RANGE_FLAGS = D3D12_DESCRIPTOR_RANGE_FLAGS(
    D3D12_DESCRIPTOR_RANGE_FLAG_DESCRIPTORS_VOLATILE.0
        | D3D12_DESCRIPTOR_RANGE_FLAG_DATA_VOLATILE.0,
);

pub unsafe fn build(desc: &InterfaceDesc) -> Result<Vec<u8>, Failure> {
    let invalid = Failure::invalid(Phase::Config);
    if desc.version != INTERFACE_VERSION
        || desc.flags & !(RESOURCE_HEAP | SAMPLER_HEAP | INPUT_LAYOUT) != 0
        || !(1..=7).contains(&desc.stage_count)
        || desc.view_count > MAX_VIEWS
        || desc.stages.is_null()
        || !desc.stages.is_aligned()
        || desc.view_count != 0 && (desc.views.is_null() || !desc.views.is_aligned())
    {
        return Err(invalid);
    }
    let raw = unsafe { std::slice::from_raw_parts(desc.stages, desc.stage_count as usize) };
    let views = if desc.view_count == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(desc.views, desc.view_count as usize) }
    };
    let mut stages = Vec::with_capacity(raw.len());
    for (index, stage) in raw.iter().enumerate() {
        if stage.reserved != 0
            || stage.sampler_count > MAX_STAGE_SAMPLERS
            || stage.sampler_count != 0
                && (stage.samplers.is_null() || !stage.samplers.is_aligned())
        {
            return Err(invalid
                .at_parameter(index, None)
                .at_subobject(stage.stage, usize::MAX));
        }
        let samplers = if stage.sampler_count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(stage.samplers, stage.sampler_count as usize) }
        };
        stages.push(Stage {
            kind: stage.stage,
            user_data: stage.user_data,
            samplers,
        });
    }
    build_root(desc.flags, &stages, views)
}

pub fn build_root(
    flags: u32,
    stages: &[Stage<'_>],
    views: &[RootView],
) -> Result<Vec<u8>, Failure> {
    let invalid = Failure::invalid(Phase::Config);
    if flags & !(RESOURCE_HEAP | SAMPLER_HEAP | INPUT_LAYOUT) != 0
        || !(1..=7).contains(&stages.len())
        || views.len() > MAX_VIEWS as usize
    {
        return Err(invalid);
    }
    let mut views = views.to_vec();
    let parameter = |index: usize| Failure::invalid(Phase::Config).at_parameter(index, None);
    for (index, stage) in stages.iter().enumerate() {
        let duplicate = stages[..index].iter().any(|other| other.kind == stage.kind);
        let compute_mixed = stage.kind == 6 && stages.len() != 1;
        if visibility(stage.kind).is_none()
            || duplicate
            || compute_mixed
            || stage.user_data > MAX_USER_DATA
            || stage.samplers.len() > MAX_STAGE_SAMPLERS as usize
        {
            return Err(parameter(index).at_subobject(stage.kind, usize::MAX));
        }
    }
    views.sort_unstable();
    views.dedup();
    if let Some(position) = views
        .iter()
        .position(|view| !(VIEW_CBV..=VIEW_UAV_TABLE).contains(&view.kind))
    {
        return Err(parameter(stages.len() + position));
    }

    let mut cost = 0;
    let mut parameters = Vec::with_capacity(stages.len() + views.len());
    for stage in stages {
        cost += stage.user_data.max(1);
        parameters.push(D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 0,
                    RegisterSpace: USER_DATA_SPACE,
                    Num32BitValues: stage.user_data.max(1),
                },
            },
            ShaderVisibility: visibility(stage.kind).unwrap_or(D3D12_SHADER_VISIBILITY_ALL),
        });
    }
    let ranges: Vec<D3D12_DESCRIPTOR_RANGE1> = views
        .iter()
        .map(|view| D3D12_DESCRIPTOR_RANGE1 {
            RangeType: if view.kind == VIEW_UAV_TABLE {
                D3D12_DESCRIPTOR_RANGE_TYPE_UAV
            } else {
                D3D12_DESCRIPTOR_RANGE_TYPE_SRV
            },
            NumDescriptors: 1,
            BaseShaderRegister: view.register,
            RegisterSpace: VIEW_SPACE,
            Flags: VOLATILE_RANGE,
            OffsetInDescriptorsFromTableStart: 0,
        })
        .collect();
    for (view, range) in views.iter().zip(&ranges) {
        let (kind, words) = match view.kind {
            VIEW_SRV => (D3D12_ROOT_PARAMETER_TYPE_SRV, 2),
            VIEW_UAV => (D3D12_ROOT_PARAMETER_TYPE_UAV, 2),
            VIEW_SRV_TABLE | VIEW_UAV_TABLE => (D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE, 1),
            _ => (D3D12_ROOT_PARAMETER_TYPE_CBV, 2),
        };
        cost += words;
        let anonymous = if kind == D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE {
            D3D12_ROOT_PARAMETER1_0 {
                DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE1 {
                    NumDescriptorRanges: 1,
                    pDescriptorRanges: range,
                },
            }
        } else {
            D3D12_ROOT_PARAMETER1_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR1 {
                    ShaderRegister: view.register,
                    RegisterSpace: VIEW_SPACE,
                    Flags: D3D12_ROOT_DESCRIPTOR_FLAG_DATA_VOLATILE,
                },
            }
        };
        parameters.push(D3D12_ROOT_PARAMETER1 {
            ParameterType: kind,
            Anonymous: anonymous,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        });
    }
    if cost > ROOT_BUDGET {
        return Err(Failure::invalid(Phase::RootSignature).at_parameter(parameters.len() - 1, None));
    }

    let mut samplers = Vec::new();
    for stage in stages {
        for (register, sampler) in stage.samplers.iter().enumerate() {
            samplers.push(D3D12_STATIC_SAMPLER_DESC {
                ShaderRegister: register as u32,
                RegisterSpace: SAMPLER_SPACE,
                ShaderVisibility: visibility(stage.kind).unwrap_or(D3D12_SHADER_VISIBILITY_ALL),
                ..*sampler
            });
        }
    }

    let mut native_flags = D3D12_ROOT_SIGNATURE_FLAG_NONE;
    if flags & INPUT_LAYOUT != 0 {
        native_flags |= D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT;
    }
    if flags & RESOURCE_HEAP != 0 {
        native_flags |= D3D12_ROOT_SIGNATURE_FLAG_CBV_SRV_UAV_HEAP_DIRECTLY_INDEXED;
    }
    if flags & SAMPLER_HEAP != 0 {
        native_flags |= D3D12_ROOT_SIGNATURE_FLAG_SAMPLER_HEAP_DIRECTLY_INDEXED;
    }
    let versioned = D3D12_VERSIONED_ROOT_SIGNATURE_DESC {
        Version: D3D_ROOT_SIGNATURE_VERSION_1_1,
        Anonymous: D3D12_VERSIONED_ROOT_SIGNATURE_DESC_0 {
            Desc_1_1: D3D12_ROOT_SIGNATURE_DESC1 {
                NumParameters: parameters.len() as u32,
                pParameters: parameters.as_ptr(),
                NumStaticSamplers: samplers.len() as u32,
                pStaticSamplers: if samplers.is_empty() {
                    ptr::null()
                } else {
                    samplers.as_ptr()
                },
                Flags: native_flags,
            },
        },
    };
    let mut blob: Option<ID3DBlob> = None;
    let serialized = unsafe {
        super::native::serialize_versioned(&versioned, (&raw mut blob).cast(), ptr::null_mut())
    };
    let failure = |code: HRESULT| Failure::new(Phase::RootSignature, code);
    serialized.ok().map_err(|error| failure(error.code()))?;
    let blob = blob.ok_or_else(|| failure(E_INVALIDARG))?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    Ok(bytes.to_vec())
}
