use crate::bytes::Reader;
use crate::container::Part;
use crate::enumeration::enumeration;
use crate::error::{Error, ErrorKind};
use crate::signature::ComponentType;

const RUNTIME_SIZES: [usize; 4] = [24, 36, 48, 52];
const BINDING_SIZES: [usize; 2] = [16, 24];
const ELEMENT_SIZE: usize = 16;

enumeration!(Stage {
    Pixel = 0,
    Vertex = 1,
    Geometry = 2,
    Hull = 3,
    Domain = 4,
    Compute = 5,
    Library = 6,
    RayGeneration = 7,
    Intersection = 8,
    AnyHit = 9,
    ClosestHit = 10,
    Miss = 11,
    Callable = 12,
    Mesh = 13,
    Amplification = 14,
    Node = 15,
});

enumeration!(BindingClass {
    Sampler = 1,
    ConstantBuffer = 2,
    TypedRead = 3,
    RawRead = 4,
    StructuredRead = 5,
    TypedWrite = 6,
    RawWrite = 7,
    StructuredWrite = 8,
    StructuredWriteWithCounter = 9,
});

enumeration!(BindingShape {
    Unspecified = 0,
    Texture1D = 1,
    Texture2D = 2,
    Texture2DMultisample = 3,
    Texture3D = 4,
    TextureCube = 5,
    Texture1DArray = 6,
    Texture2DArray = 7,
    Texture2DMultisampleArray = 8,
    TextureCubeArray = 9,
    TypedBuffer = 10,
    RawBuffer = 11,
    StructuredBuffer = 12,
    ConstantBuffer = 13,
    Sampler = 14,
    TextureBuffer = 15,
    AccelerationStructure = 16,
    FeedbackTexture2D = 17,
    FeedbackTexture2DArray = 18,
});

enumeration!(Semantic {
    Arbitrary = 0,
    VertexId = 1,
    InstanceId = 2,
    Position = 3,
    RenderTargetArrayIndex = 4,
    ViewportArrayIndex = 5,
    ClipDistance = 6,
    CullDistance = 7,
    OutputControlPointId = 8,
    DomainLocation = 9,
    PrimitiveId = 10,
    GeometryInstanceId = 11,
    SampleIndex = 12,
    IsFrontFace = 13,
    Coverage = 14,
    InnerCoverage = 15,
    Target = 16,
    Depth = 17,
    DepthLessEqual = 18,
    DepthGreaterEqual = 19,
    StencilReference = 20,
    DispatchThreadId = 21,
    GroupId = 22,
    GroupIndex = 23,
    GroupThreadId = 24,
    TessellationFactor = 25,
    InsideTessellationFactor = 26,
    ViewId = 27,
    Barycentrics = 28,
    ShadingRate = 29,
    CullPrimitive = 30,
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageState {
    None,
    Vertex {
        position_output: bool,
    },
    Pixel {
        depth_output: bool,
        sample_frequency: bool,
    },
    Hull {
        input_control_points: u32,
        output_control_points: u32,
        domain: u32,
        output_primitive: u32,
    },
    Domain {
        input_control_points: u32,
        position_output: bool,
        domain: u32,
    },
    Geometry {
        input_primitive: u32,
        output_topology: u32,
        stream_mask: u32,
        position_output: bool,
        max_vertices: u16,
    },
    Mesh {
        shared_bytes: u32,
        view_dependent_shared_bytes: u32,
        payload_bytes: u32,
        max_vertices: u16,
        max_primitives: u16,
        output_topology: u8,
    },
    Amplification {
        payload_bytes: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub class: BindingClass,
    pub shape: BindingShape,
    pub space: u32,
    pub first: u32,
    pub last: u32,
    pub flags: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface<'a> {
    pub name: &'a str,
    pub indices: Vec<u32>,
    pub rows: u8,
    pub columns: u8,
    pub location: Option<(u8, u8)>,
    pub semantic: Semantic,
    pub component_type: ComponentType,
    pub interpolation: u8,
    pub dynamic_mask: u8,
    pub stream: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pipeline<'a> {
    pub stage: Option<Stage>,
    pub state: StageState,
    pub minimum_lanes: Option<u32>,
    pub maximum_lanes: Option<u32>,
    pub uses_view_id: bool,
    pub thread_group: Option<[u32; 3]>,
    pub entry: Option<&'a str>,
    pub bindings: Vec<Binding>,
    pub inputs: Vec<Interface<'a>>,
    pub outputs: Vec<Interface<'a>>,
    pub patch: Vec<Interface<'a>>,
}

struct Cursor<'a> {
    reader: Reader<'a>,
    at: usize,
}

impl<'a> Cursor<'a> {
    fn u32(&mut self) -> Result<u32, Error> {
        let value = self.reader.u32(self.at)?;
        self.at += 4;
        Ok(value)
    }

    fn take(&mut self, count: usize, size: usize) -> Result<(usize, &'a [u8]), Error> {
        let start = self.at;
        let data = self.reader.records(start, count, size)?;
        self.at += data.len();
        Ok((start, data))
    }

    fn record_size(&mut self, minimum: usize) -> Result<usize, Error> {
        let at = self.at;
        let size = self.u32()? as usize;
        if size < minimum || !size.is_multiple_of(4) {
            return Err(self.reader.error(at, ErrorKind::InvalidSize(size)));
        }
        Ok(size)
    }
}

struct Tables<'a> {
    strings: &'a [u8],
    indices: &'a [u8],
}

impl<'a> Pipeline<'a> {
    pub fn parse(part: &Part<'a>) -> Result<Self, Error> {
        let reader = part.reader();
        let mut cursor = Cursor { reader, at: 0 };
        let runtime_size = cursor.record_size(RUNTIME_SIZES[0])?;
        let (runtime, _) = cursor.take(1, runtime_size)?;
        let version = RUNTIME_SIZES
            .iter()
            .rposition(|&size| runtime_size >= size)
            .unwrap_or(0);

        let stage =
            if version >= 1 {
                let code = u32::from(reader.u8(runtime + 24)?);
                Some(Stage::from_code(code).ok_or_else(|| {
                    reader.error(runtime + 24, ErrorKind::InvalidEnumeration(code))
                })?)
            } else {
                None
            };
        let state = match stage {
            Some(stage) => stage_state(&reader, runtime, stage)?,
            None => StageState::None,
        };
        let (minimum, maximum) = (reader.u32(runtime + 16)?, reader.u32(runtime + 20)?);
        if minimum > maximum {
            return Err(reader.error(
                runtime + 16,
                ErrorKind::InvalidRange {
                    first: minimum,
                    last: maximum,
                },
            ));
        }

        let bindings = bindings(&mut cursor)?;
        let mut pipeline = Self {
            stage,
            state,
            minimum_lanes: (minimum != 0).then_some(minimum),
            maximum_lanes: (maximum != u32::MAX).then_some(maximum),
            uses_view_id: false,
            thread_group: None,
            entry: None,
            bindings,
            inputs: Vec::new(),
            outputs: Vec::new(),
            patch: Vec::new(),
        };
        if version == 0 {
            return Ok(pipeline);
        }

        pipeline.uses_view_id = reader.u8(runtime + 25)? != 0;
        let counts: [u8; 3] = reader.array(runtime + 28)?;
        let string_size_at = cursor.at;
        let string_size = cursor.u32()? as usize;
        let (_, strings) = cursor.take(1, string_size)?;
        if !string_size.is_multiple_of(4) || strings.last().is_some_and(|&byte| byte != 0) {
            return Err(reader.error(string_size_at, ErrorKind::InvalidString));
        }
        let index_count = cursor.u32()? as usize;
        let (_, indices) = cursor.take(index_count, 4)?;
        let tables = Tables { strings, indices };

        if counts != [0; 3] {
            let size = cursor.record_size(ELEMENT_SIZE)?;
            let groups = [
                &mut pipeline.inputs,
                &mut pipeline.outputs,
                &mut pipeline.patch,
            ];
            for (count, group) in counts.into_iter().zip(groups) {
                let (start, data) = cursor.take(usize::from(count), size)?;
                group.reserve_exact(usize::from(count));
                for at in (start..start + data.len()).step_by(size) {
                    group.push(interface(&reader, at, &tables)?);
                }
            }
        }

        if version >= 2 {
            pipeline.thread_group = Some([
                reader.u32(runtime + 36)?,
                reader.u32(runtime + 40)?,
                reader.u32(runtime + 44)?,
            ]);
        }
        if version >= 3 {
            let at = runtime + 48;
            pipeline.entry = Some(reader.string(strings, reader.u32(at)? as usize, at)?);
        }
        Ok(pipeline)
    }
}

fn stage_state(reader: &Reader<'_>, at: usize, stage: Stage) -> Result<StageState, Error> {
    let word = |offset: usize| reader.u32(at + offset);
    let half = |offset: usize| reader.u16(at + offset);
    let flag = |offset: usize| reader.u8(at + offset).map(|value| value != 0);
    Ok(match stage {
        Stage::Vertex => StageState::Vertex {
            position_output: flag(0)?,
        },
        Stage::Pixel => StageState::Pixel {
            depth_output: flag(0)?,
            sample_frequency: flag(1)?,
        },
        Stage::Hull => StageState::Hull {
            input_control_points: word(0)?,
            output_control_points: word(4)?,
            domain: word(8)?,
            output_primitive: word(12)?,
        },
        Stage::Domain => StageState::Domain {
            input_control_points: word(0)?,
            position_output: flag(4)?,
            domain: word(8)?,
        },
        Stage::Geometry => StageState::Geometry {
            input_primitive: word(0)?,
            output_topology: word(4)?,
            stream_mask: word(8)?,
            position_output: flag(12)?,
            max_vertices: half(26)?,
        },
        Stage::Mesh => StageState::Mesh {
            shared_bytes: word(0)?,
            view_dependent_shared_bytes: word(4)?,
            payload_bytes: word(8)?,
            max_vertices: half(12)?,
            max_primitives: half(14)?,
            output_topology: reader.u8(at + 27)?,
        },
        Stage::Amplification => StageState::Amplification {
            payload_bytes: word(0)?,
        },
        _ => StageState::None,
    })
}

fn bindings(cursor: &mut Cursor<'_>) -> Result<Vec<Binding>, Error> {
    let count = cursor.u32()? as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    let size = cursor.record_size(BINDING_SIZES[0])?;
    let (start, data) = cursor.take(count, size)?;
    let reader = cursor.reader;
    let mut bindings = Vec::with_capacity(count);
    for at in (start..start + data.len()).step_by(size) {
        let word = |offset: usize| reader.u32(at + offset);
        let class = word(0)?;
        let (first, last) = (word(8)?, word(12)?);
        if first > last {
            return Err(reader.error(at + 8, ErrorKind::InvalidRange { first, last }));
        }
        let (shape, flags) = if size >= BINDING_SIZES[1] {
            (word(16)?, word(20)?)
        } else {
            (0, 0)
        };
        bindings.push(Binding {
            class: BindingClass::from_code(class)
                .ok_or_else(|| reader.error(at, ErrorKind::InvalidEnumeration(class)))?,
            shape: BindingShape::from_code(shape)
                .ok_or_else(|| reader.error(at + 16, ErrorKind::InvalidEnumeration(shape)))?,
            space: word(4)?,
            first,
            last,
            flags,
        });
    }
    Ok(bindings)
}

fn interface<'a>(
    reader: &Reader<'a>,
    at: usize,
    tables: &Tables<'a>,
) -> Result<Interface<'a>, Error> {
    let name = reader.string(tables.strings, reader.u32(at)? as usize, at)?;
    let first = reader.u32(at + 4)?;
    let [
        rows,
        start_row,
        columns,
        semantic,
        component,
        interpolation,
        dynamic,
        _,
    ] = reader.array(at + 8)?;
    let indices = (first as usize)
        .checked_mul(4)
        .and_then(|start| tables.indices.get(start..start + usize::from(rows) * 4))
        .ok_or_else(|| reader.error(at + 4, ErrorKind::InvalidIndex(first)))?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
        .collect();
    let invalid = |offset: usize, code: u8| {
        reader.error(at + offset, ErrorKind::InvalidEnumeration(code.into()))
    };
    Ok(Interface {
        name,
        indices,
        rows,
        columns: columns & 0xf,
        location: (columns & 0x40 != 0).then_some((start_row, columns >> 4 & 3)),
        semantic: Semantic::from_code(semantic.into()).ok_or_else(|| invalid(11, semantic))?,
        component_type: ComponentType::from_code(component.into())
            .ok_or_else(|| invalid(12, component))?,
        interpolation,
        dynamic_mask: dynamic & 0xf,
        stream: dynamic >> 4 & 3,
    })
}
