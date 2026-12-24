mod analysis;
mod builder;
mod interface;
mod operation;
mod rules;

pub(crate) use analysis::Analysis;
pub use builder::Builder;
pub use interface::{
    Access, Binding, BufferLayout, Component, Dimension, Element, Interpolation, Register,
    Resource, ResourceKind, Semantic, Stage, Texel,
};
pub(crate) use interface::{Range as BindingRange, ResourceClass};
pub use operation::{
    AtomicOperation, AtomicTarget, Axis, Barrier, Binary, Builtin, Conversion, FloatClass,
    FloatComparison, IntegerComparison, Operation, QuadDirection, Reduction, ResourceAccess,
    Sampling, Scan, Ternary, Unary,
};

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Bool,
    I16,
    I32,
    I64,
    F16,
    F32,
    F64,
}

impl Type {
    pub const fn bits(self) -> u32 {
        match self {
            Self::Bool => 1,
            Self::I16 | Self::F16 => 16,
            Self::I32 | Self::F32 => 32,
            Self::I64 | Self::F64 => 64,
        }
    }

    pub const fn is_float(self) -> bool {
        matches!(self, Self::F16 | Self::F32 | Self::F64)
    }

    pub const fn is_integer(self) -> bool {
        matches!(self, Self::I16 | Self::I32 | Self::I64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Value(pub(crate) u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ResourceId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Definition {
    Constant(u64),
    Computed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValueInfo {
    pub ty: Type,
    pub definition: Definition,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub operation: Operation,
    pub results: Range<u32>,
}

impl Instruction {
    pub fn results(&self) -> impl Iterator<Item = Value> + use<> {
        self.results.clone().map(Value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phi {
    pub result: Value,
    pub incoming: Vec<(BlockId, Value)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminator {
    Return,
    Jump(BlockId),
    Branch {
        condition: Value,
        taken: BlockId,
        otherwise: BlockId,
    },
}

impl Terminator {
    pub fn successors(self) -> impl Iterator<Item = BlockId> {
        let (first, second) = match self {
            Self::Return => (None, None),
            Self::Jump(target) => (Some(target), None),
            Self::Branch {
                taken, otherwise, ..
            } => (Some(taken), (taken != otherwise).then_some(otherwise)),
        };
        first.into_iter().chain(second)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Block {
    pub phis: Vec<Phi>,
    pub instructions: Vec<Instruction>,
    pub terminator: Option<Terminator>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shader {
    pub stage: Stage,
    pub inputs: Vec<Element>,
    pub outputs: Vec<Element>,
    pub resources: Vec<Resource>,
    pub shared_words: u32,
    pub values: Vec<ValueInfo>,
    pub blocks: Vec<Block>,
}

impl Shader {
    pub const ENTRY: BlockId = BlockId(0);

    pub fn ty(&self, value: Value) -> Type {
        self.values[value.0 as usize].ty
    }
}
