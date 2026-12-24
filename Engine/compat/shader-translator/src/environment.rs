use crate::VERSION;
use crate::error::{Error, ErrorKind};
use shader_compiler::shader::{Axis, Component, Element, Semantic, Stage};
use shader_ir::instruction::ExportTarget;

pub const MAXIMUM_USER_DATA: u32 = 64;
const SCALAR_REGISTERS: usize = 106;
const VECTOR_REGISTERS: usize = 256;
const MAXIMUM_SHARED_BYTES: u32 = 32768;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScalarInput {
    Constant(u32),
    UserData(u32),
    PointerLow { region: u16, user_data: Option<u32> },
    PointerHigh { region: u16 },
    GroupId(Axis),
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BarycentricMode {
    Center,
    Centroid,
    Sample,
    LinearCenter,
    LinearCentroid,
    LinearSample,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VectorInput {
    Constant(u32),
    GroupThreadId(Axis),
    Input { index: u32, column: u8 },
    BarycentricI(BarycentricMode),
    BarycentricJ(BarycentricMode),
    SampleIndex,
    SampleCoverage,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RootKind {
    Constant,
    Read,
    Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Constant,
    Raw,
    Structured { stride: u32 },
    Typed(Component),
    TypedCubeArray(Component),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DescriptorRange {
    pub first: u32,
    pub count: Option<u32>,
    pub view: View,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Region {
    Memory { kind: RootKind, register: u32 },
    Resources(Vec<DescriptorRange>),
    Samplers,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Input {
    pub element: Element,
    pub attribute: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Color(u8),
    Depth,
    Position(u8),
    Parameter(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Packing {
    #[default]
    Float,
    Unsigned,
    Signed,
    UnsignedNormalized,
    SignedNormalized,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Output {
    pub element: Element,
    pub slot: Slot,
    pub packing: Packing,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Environment {
    pub stage: Stage,
    pub scalars: Vec<Option<ScalarInput>>,
    pub vectors: Vec<Option<VectorInput>>,
    pub regions: Vec<Region>,
    pub program: Option<u16>,
    pub inputs: Vec<Input>,
    pub outputs: Vec<Output>,
    pub shared_bytes: u32,
}

impl Environment {
    pub const fn new(stage: Stage) -> Self {
        Self {
            stage,
            scalars: Vec::new(),
            vectors: Vec::new(),
            regions: Vec::new(),
            program: None,
            inputs: Vec::new(),
            outputs: Vec::new(),
            shared_bytes: 0,
        }
    }

    pub fn cache_fields(&self) -> [(&'static str, String); 2] {
        [
            ("translator", VERSION.to_string()),
            ("environment", format!("{self:?}")),
        ]
    }

    pub(crate) fn verify(&self) -> Result<(), Error> {
        let user = |word: u32| word < MAXIMUM_USER_DATA;
        let region = |index: u16| usize::from(index) < self.regions.len();
        let scalars = self.scalars.iter().flatten().all(|input| match *input {
            ScalarInput::UserData(word) => user(word),
            ScalarInput::PointerLow {
                region: index,
                user_data,
            } => region(index) && user_data.is_none_or(user),
            ScalarInput::PointerHigh { region: index } => region(index),
            ScalarInput::Constant(_) | ScalarInput::GroupId(_) | ScalarInput::Unavailable => true,
        });
        let vectors = self.vectors.iter().flatten().all(|input| match *input {
            VectorInput::Input { index, column } => self
                .inputs
                .get(index as usize)
                .is_some_and(|input| column < input.element.columns),
            _ => true,
        });
        let memory = |region: &Region| match *region {
            Region::Memory { kind, register } => Some((kind, register)),
            _ => None,
        };
        let distinct = self.regions.iter().enumerate().all(|(index, region)| {
            memory(region).is_none_or(|key| {
                !self.regions[..index]
                    .iter()
                    .any(|other| memory(other) == Some(key))
            })
        });
        let attributes = self.inputs.iter().enumerate().all(|(index, input)| {
            input.attribute.is_none_or(|attribute| {
                !self.inputs[..index].iter().any(|other| {
                    other.attribute == Some(attribute)
                        && (0..4).any(|channel| input.covers(channel) && other.covers(channel))
                })
            })
        });
        let program = self.program.is_none_or(|index| {
            self.regions
                .get(usize::from(index))
                .is_some_and(|region| memory(region).is_some())
        });
        let valid = scalars
            && program
            && attributes
            && vectors
            && distinct
            && self.scalars.len() <= SCALAR_REGISTERS
            && self.vectors.len() <= VECTOR_REGISTERS
            && self.shared_bytes <= MAXIMUM_SHARED_BYTES;
        if valid {
            Ok(())
        } else {
            Err(Error {
                offset: None,
                kind: ErrorKind::InvalidEnvironment,
            })
        }
    }
}

pub(crate) fn first_column(element: &Element) -> u8 {
    element.register.map_or(0, |register| register.column)
}

impl Input {
    pub(crate) fn covers(&self, channel: u8) -> bool {
        let first = first_column(&self.element);
        (first..first + self.element.columns).contains(&channel)
    }
}

impl Slot {
    pub(crate) const fn target(self) -> ExportTarget {
        match self {
            Self::Color(index) => ExportTarget::Color(index),
            Self::Depth => ExportTarget::Depth,
            Self::Position(index) => ExportTarget::Position(index),
            Self::Parameter(index) => ExportTarget::Parameter(index),
        }
    }
}

impl Output {
    pub(crate) fn first_channel(&self) -> u8 {
        match (self.slot, self.element.semantic) {
            (Slot::Depth, Semantic::StencilReference) => 1,
            (Slot::Depth, Semantic::Coverage) => 2,
            (Slot::Depth, _) => 0,
            _ => first_column(&self.element),
        }
    }
}
