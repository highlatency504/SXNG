#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    Compute { thread_group: [u32; 3] },
    Vertex,
    Pixel { early_depth_stencil: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Component {
    Float16,
    Float32,
    Signed32,
    Unsigned32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Texel {
    pub component: Component,
    pub count: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BufferLayout {
    Raw,
    Structured { stride: u32 },
    Typed(Texel),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
    Read,
    Write { coherent: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dimension {
    D1,
    D2,
    D2Multisample,
    D3,
    Cube,
    D1Array,
    D2Array,
    D2MultisampleArray,
    CubeArray,
}

impl Dimension {
    pub const fn coordinates(self) -> u8 {
        match self {
            Self::D1 => 1,
            Self::D2 | Self::D2Multisample | Self::D1Array => 2,
            Self::D3 | Self::Cube | Self::D2Array | Self::D2MultisampleArray => 3,
            Self::CubeArray => 4,
        }
    }

    pub const fn extents(self) -> u8 {
        match self {
            Self::Cube => 2,
            Self::CubeArray => 3,
            _ => self.coordinates(),
        }
    }

    pub const fn gradients(self) -> u8 {
        match self {
            Self::D1 | Self::D1Array => 1,
            Self::D3 | Self::Cube | Self::CubeArray => 3,
            _ => 2,
        }
    }

    pub const fn offsets(self) -> u8 {
        match self {
            Self::Cube | Self::CubeArray => 0,
            _ => self.gradients(),
        }
    }

    pub const fn is_multisample(self) -> bool {
        matches!(self, Self::D2Multisample | Self::D2MultisampleArray)
    }

    pub const fn is_cube(self) -> bool {
        matches!(self, Self::Cube | Self::CubeArray)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    ConstantBuffer {
        rows: u32,
    },
    Sampler {
        comparison: bool,
    },
    Buffer {
        layout: BufferLayout,
        access: Access,
    },
    Texture {
        dimension: Dimension,
        texel: Texel,
        access: Access,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Binding {
    Range {
        space: u32,
        register: u32,
        count: Option<u32>,
    },
    Heap,
}

impl Binding {
    pub const fn slot(space: u32, register: u32) -> Self {
        Self::Range {
            space,
            register,
            count: Some(1),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Resource {
    pub kind: ResourceKind,
    pub binding: Binding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Range {
    pub(crate) kind: ResourceKind,
    pub(crate) space: u32,
    pub(crate) first: u32,
    pub(crate) last: u32,
    pub(crate) count: Option<u32>,
}

impl Resource {
    pub(crate) fn range(&self) -> Option<Range> {
        match self.binding {
            Binding::Range {
                space,
                register,
                count,
            } => Some(Range {
                kind: self.kind,
                space,
                first: register,
                last: count.map_or(u32::MAX, |count| register + (count - 1)),
                count,
            }),
            Binding::Heap => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Semantic {
    Arbitrary,
    VertexId,
    InstanceId,
    Position,
    RenderTargetArrayIndex,
    ViewportArrayIndex,
    ClipDistance,
    CullDistance,
    PrimitiveId,
    IsFrontFace,
    Target,
    Depth,
    DepthLessEqual,
    DepthGreaterEqual,
    StencilReference,
    Coverage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Interpolation {
    #[default]
    Undefined,
    Constant,
    Linear,
    LinearCentroid,
    LinearNoPerspective,
    LinearNoPerspectiveCentroid,
    LinearSample,
    LinearNoPerspectiveSample,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Register {
    pub row: u8,
    pub column: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Element {
    pub name: String,
    pub index: u32,
    pub semantic: Semantic,
    pub component: Component,
    pub columns: u8,
    pub register: Option<Register>,
    pub interpolation: Interpolation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ResourceClass {
    ShaderResource = 0,
    UnorderedAccess = 1,
    ConstantBuffer = 2,
    Sampler = 3,
}

impl ResourceKind {
    pub(crate) const fn class(self) -> ResourceClass {
        match self {
            Self::ConstantBuffer { .. } => ResourceClass::ConstantBuffer,
            Self::Sampler { .. } => ResourceClass::Sampler,
            Self::Buffer { access, .. } | Self::Texture { access, .. } => match access {
                Access::Read => ResourceClass::ShaderResource,
                Access::Write { .. } => ResourceClass::UnorderedAccess,
            },
        }
    }
}
