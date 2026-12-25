use crate::{
    Error,
    build::{
        Boxes, Build, Geometry, Level, MAX_GEOMETRIES, SCRATCH_ALIGNMENT, STRUCTURE_ALIGNMENT,
        Shape, Strided, Triangles,
    },
    capability::{Feature, Prebuild, Support, Tier},
};
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::{Direct3D12::*, Dxgi::Common::*};

pub fn support(device: &ID3D12Device5) -> Support {
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
    let queried = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS5,
            (&raw mut options).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>() as u32,
        )
    };
    let tier = queried
        .map(|()| Tier::from_host(options.RaytracingTier.0))
        .unwrap_or(Tier::None);
    Support { tier }
}

fn strided(value: Strided) -> D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
    D3D12_GPU_VIRTUAL_ADDRESS_AND_STRIDE {
        StartAddress: value.address,
        StrideInBytes: value.stride,
    }
}

fn geometry_desc(geometry: &Geometry) -> D3D12_RAYTRACING_GEOMETRY_DESC {
    let flags = D3D12_RAYTRACING_GEOMETRY_FLAGS(geometry.flags as i32);
    match geometry.shape {
        Shape::Triangles(triangles) => D3D12_RAYTRACING_GEOMETRY_DESC {
            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES,
            Flags: flags,
            Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                Triangles: D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC {
                    Transform3x4: triangles.transform,
                    IndexFormat: DXGI_FORMAT(triangles.index_format as i32),
                    VertexFormat: DXGI_FORMAT(triangles.vertex_format as i32),
                    IndexCount: triangles.index_count,
                    VertexCount: triangles.vertex_count,
                    IndexBuffer: triangles.indices,
                    VertexBuffer: strided(triangles.vertices),
                },
            },
        },
        Shape::Boxes(boxes) => D3D12_RAYTRACING_GEOMETRY_DESC {
            Type: D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS,
            Flags: flags,
            Anonymous: D3D12_RAYTRACING_GEOMETRY_DESC_0 {
                AABBs: D3D12_RAYTRACING_GEOMETRY_AABBS_DESC {
                    AABBCount: boxes.count,
                    AABBs: strided(boxes.boxes),
                },
            },
        },
    }
}

struct Inputs {
    _geometries: Vec<D3D12_RAYTRACING_GEOMETRY_DESC>,
    inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
}

fn inputs(build: &Build) -> Inputs {
    let flags = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_BUILD_FLAGS(build.flags as i32);
    match &build.level {
        Level::Bottom(geometries) => {
            let descs: Vec<_> = geometries.iter().map(geometry_desc).collect();
            let inputs = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL,
                Flags: flags,
                NumDescs: descs.len() as u32,
                DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                    pGeometryDescs: descs.as_ptr(),
                },
            };
            Inputs {
                _geometries: descs,
                inputs,
            }
        }
        Level::Top { count, instances } => Inputs {
            _geometries: Vec::new(),
            inputs: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS {
                Type: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL,
                Flags: flags,
                NumDescs: *count,
                DescsLayout: D3D12_ELEMENTS_LAYOUT_ARRAY,
                Anonymous: D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS_0 {
                    InstanceDescs: *instances,
                },
            },
        },
    }
}

pub fn prebuild(
    device: &ID3D12Device5,
    support: &Support,
    build: &Build,
) -> Result<Prebuild, Error> {
    if !support.allows(Feature::Structures) {
        return Ok(Prebuild::NONE);
    }
    build.validate_layout(support)?;
    let inputs = inputs(&build.with_placeholders());
    let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe { device.GetRaytracingAccelerationStructurePrebuildInfo(&inputs.inputs, &mut info) };
    Ok(Prebuild {
        result: info.ResultDataMaxSizeInBytes,
        scratch: info.ScratchDataSizeInBytes,
        update_scratch: info.UpdateScratchDataSizeInBytes,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub destination: u64,
    pub source: u64,
    pub scratch: u64,
}

fn uav_barrier() -> D3D12_RESOURCE_BARRIER {
    D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: ManuallyDrop::new(None),
            }),
        },
    }
}

pub fn record_build(
    list: &ID3D12GraphicsCommandList4,
    support: &Support,
    build: &Build,
    target: Target,
) -> Result<(), Error> {
    build.validate(support)?;
    if target.destination == 0 || target.scratch == 0 {
        return Err(Error::Invalid("destination or scratch address"));
    }
    if !target.destination.is_multiple_of(STRUCTURE_ALIGNMENT) {
        return Err(Error::Misaligned {
            field: "structure",
            alignment: STRUCTURE_ALIGNMENT,
        });
    }
    if !target.scratch.is_multiple_of(SCRATCH_ALIGNMENT) {
        return Err(Error::Misaligned {
            field: "scratch",
            alignment: SCRATCH_ALIGNMENT,
        });
    }
    if build.is_update() == (target.source == 0) {
        return Err(Error::Invalid(
            "source structure, which an update requires and a build does not take",
        ));
    }
    let inputs = inputs(build);
    let desc = D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_DESC {
        DestAccelerationStructureData: target.destination,
        Inputs: inputs.inputs,
        SourceAccelerationStructureData: target.source,
        ScratchAccelerationStructureData: target.scratch,
    };
    unsafe {
        list.BuildRaytracingAccelerationStructure(&desc, None);
        list.ResourceBarrier(&[uav_barrier()]);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copy {
    Clone,
    Compact,
}

pub fn record_copy(
    list: &ID3D12GraphicsCommandList4,
    support: &Support,
    destination: u64,
    source: u64,
    mode: Copy,
) -> Result<(), Error> {
    support.require(Feature::Structures)?;
    if !destination.is_multiple_of(STRUCTURE_ALIGNMENT)
        || !source.is_multiple_of(STRUCTURE_ALIGNMENT)
    {
        return Err(Error::Misaligned {
            field: "structure",
            alignment: STRUCTURE_ALIGNMENT,
        });
    }
    let mode = match mode {
        Copy::Clone => D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_CLONE,
        Copy::Compact => D3D12_RAYTRACING_ACCELERATION_STRUCTURE_COPY_MODE_COMPACT,
    };
    unsafe {
        list.CopyRaytracingAccelerationStructure(destination, source, mode);
        list.ResourceBarrier(&[uav_barrier()]);
    }
    Ok(())
}

fn committed(
    device: &ID3D12Device5,
    heap: D3D12_HEAP_TYPE,
    size: u64,
    flags: D3D12_RESOURCE_FLAGS,
    state: D3D12_RESOURCE_STATES,
) -> Result<(ID3D12Resource, u64), Error> {
    if size == 0 {
        return Err(Error::Invalid("buffer size"));
    }
    let heap = D3D12_HEAP_PROPERTIES {
        Type: heap,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: size,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: flags,
        ..Default::default()
    };
    let mut buffer: Option<ID3D12Resource> = None;
    unsafe {
        device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut buffer)
    }
    .map_err(|error| Error::Host(error.code().0))?;
    let buffer = buffer.ok_or(Error::Invalid("buffer"))?;
    let address = unsafe { buffer.GetGPUVirtualAddress() };
    Ok((buffer, address))
}

pub const POSTBUILD_ALIGNMENT: u64 = 8;

pub fn record_compacted_sizes(
    list: &ID3D12GraphicsCommandList4,
    support: &Support,
    destination: u64,
    sources: &[u64],
) -> Result<(), Error> {
    support.require(Feature::Structures)?;
    if sources.is_empty() || destination == 0 {
        return Err(Error::Invalid("postbuild destination or sources"));
    }
    if !destination.is_multiple_of(POSTBUILD_ALIGNMENT) {
        return Err(Error::Misaligned {
            field: "postbuild destination",
            alignment: POSTBUILD_ALIGNMENT,
        });
    }
    if sources
        .iter()
        .any(|source| *source == 0 || !source.is_multiple_of(STRUCTURE_ALIGNMENT))
    {
        return Err(Error::Misaligned {
            field: "structure",
            alignment: STRUCTURE_ALIGNMENT,
        });
    }
    let desc = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_DESC {
        DestBuffer: destination,
        InfoType: D3D12_RAYTRACING_ACCELERATION_STRUCTURE_POSTBUILD_INFO_COMPACTED_SIZE,
    };
    unsafe {
        list.EmitRaytracingAccelerationStructurePostbuildInfo(&desc, sources);
        list.ResourceBarrier(&[uav_barrier()]);
    }
    Ok(())
}

pub fn structure_buffer(device: &ID3D12Device5, size: u64) -> Result<(ID3D12Resource, u64), Error> {
    committed(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        size,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_RAYTRACING_ACCELERATION_STRUCTURE,
    )
}

pub struct Inactive {
    pub address: u64,
    _structure: ID3D12Resource,
    _vertices: ID3D12Resource,
    _scratch: ID3D12Resource,
}

impl Inactive {
    pub fn resource(&self) -> &ID3D12Resource {
        &self._structure
    }
}

pub fn inactive_structure(
    device: &ID3D12Device5,
    list: &ID3D12GraphicsCommandList4,
    support: &Support,
) -> Result<Inactive, Error> {
    let size = 3 * 12;
    let (vertices, vertex_address) = committed(
        device,
        D3D12_HEAP_TYPE_UPLOAD,
        size,
        D3D12_RESOURCE_FLAG_NONE,
        D3D12_RESOURCE_STATE_GENERIC_READ,
    )?;
    let degenerate = Triangles {
        transform: 0,
        index_format: crate::build::format::UNKNOWN,
        index_count: 0,
        indices: 0,
        vertex_format: crate::build::format::R32G32B32_FLOAT,
        vertex_count: 3,
        vertices: Strided {
            address: vertex_address,
            stride: 12,
        },
    };
    let build = Build {
        flags: crate::build::flags::PREFER_FAST_TRACE,
        level: Level::Bottom(vec![Geometry {
            flags: crate::build::flags::OPAQUE,
            shape: Shape::Triangles(degenerate),
        }]),
    };
    support.require(Feature::Structures)?;
    let sizes = prebuild(device, support, &build)?;
    let (structure, address) = structure_buffer(device, sizes.result.max(STRUCTURE_ALIGNMENT))?;
    let (scratch, scratch_address) = committed(
        device,
        D3D12_HEAP_TYPE_DEFAULT,
        sizes.scratch.max(SCRATCH_ALIGNMENT),
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    )?;
    let target = Target {
        destination: address,
        source: 0,
        scratch: scratch_address,
    };
    record_build(list, support, &build, target)?;
    Ok(Inactive {
        address,
        _structure: structure,
        _vertices: vertices,
        _scratch: scratch,
    })
}

fn used_stride(value: u64) -> u64 {
    value & u32::MAX as u64
}

unsafe fn read_geometry(desc: *const D3D12_RAYTRACING_GEOMETRY_DESC) -> Result<Geometry, Error> {
    if desc.is_null() || !desc.is_aligned() {
        return Err(Error::Invalid("geometry description pointer"));
    }
    let desc = unsafe { &*desc };
    let flags = desc.Flags.0 as u32;
    let shape = match desc.Type {
        D3D12_RAYTRACING_GEOMETRY_TYPE_TRIANGLES => {
            let triangles = unsafe { desc.Anonymous.Triangles };
            Shape::Triangles(Triangles {
                transform: triangles.Transform3x4,
                index_format: triangles.IndexFormat.0 as u32,
                index_count: triangles.IndexCount,
                indices: triangles.IndexBuffer,
                vertex_format: triangles.VertexFormat.0 as u32,
                vertex_count: triangles.VertexCount,
                vertices: Strided {
                    address: triangles.VertexBuffer.StartAddress,
                    stride: used_stride(triangles.VertexBuffer.StrideInBytes),
                },
            })
        }
        D3D12_RAYTRACING_GEOMETRY_TYPE_PROCEDURAL_PRIMITIVE_AABBS => {
            let boxes = unsafe { desc.Anonymous.AABBs };
            Shape::Boxes(Boxes {
                count: boxes.AABBCount,
                boxes: Strided {
                    address: boxes.AABBs.StartAddress,
                    stride: used_stride(boxes.AABBs.StrideInBytes),
                },
            })
        }
        _ => return Err(Error::Unsupported("geometry type")),
    };
    Ok(Geometry { flags, shape })
}

/// # Safety
/// `inputs` and every geometry description it names must be readable for the call.
pub unsafe fn read_inputs(
    inputs: *const D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS,
) -> Result<Build, Error> {
    if inputs.is_null() || !inputs.is_aligned() {
        return Err(Error::Invalid("build input pointer"));
    }
    let inputs = unsafe { &*inputs };
    let flags = inputs.Flags.0 as u32;
    let count = inputs.NumDescs;
    let level = match inputs.Type {
        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_TOP_LEVEL => {
            if inputs.DescsLayout != D3D12_ELEMENTS_LAYOUT_ARRAY {
                return Err(Error::Unsupported("instance description pointer arrays"));
            }
            Level::Top {
                count,
                instances: unsafe { inputs.Anonymous.InstanceDescs },
            }
        }
        D3D12_RAYTRACING_ACCELERATION_STRUCTURE_TYPE_BOTTOM_LEVEL => {
            if count as u64 > MAX_GEOMETRIES {
                return Err(Error::Limit {
                    field: "geometry count",
                    maximum: MAX_GEOMETRIES,
                });
            }
            let mut geometries = Vec::with_capacity(count as usize);
            for index in 0..count as usize {
                let desc = match inputs.DescsLayout {
                    D3D12_ELEMENTS_LAYOUT_ARRAY => {
                        let base = unsafe { inputs.Anonymous.pGeometryDescs };
                        if base.is_null() {
                            return Err(Error::Invalid("geometry description pointer"));
                        }
                        unsafe { base.add(index) }
                    }
                    D3D12_ELEMENTS_LAYOUT_ARRAY_OF_POINTERS => {
                        let base = unsafe { inputs.Anonymous.ppGeometryDescs };
                        if base.is_null() || !base.is_aligned() {
                            return Err(Error::Invalid("geometry description pointer array"));
                        }
                        unsafe { base.add(index).read() }
                    }
                    _ => return Err(Error::Invalid("description layout")),
                };
                geometries.push(unsafe { read_geometry(desc) }?);
            }
            Level::Bottom(geometries)
        }
        _ => return Err(Error::Invalid("structure type")),
    };
    Ok(Build { flags, level })
}
