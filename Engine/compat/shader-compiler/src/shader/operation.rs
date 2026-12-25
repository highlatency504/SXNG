use super::{ResourceId, Type, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Unary {
    Negate,
    Absolute,
    Saturate,
    Cosine,
    Sine,
    Exponential,
    Fraction,
    Logarithm,
    SquareRoot,
    ReciprocalSquareRoot,
    RoundEven,
    RoundDown,
    RoundUp,
    RoundZero,
    DerivativeCoarseX,
    DerivativeCoarseY,
    DerivativeFineX,
    DerivativeFineY,
    ReverseBits,
    CountBits,
    TrailingZeros,
    LeadingZeros,
    LeadingSignBits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Binary {
    Add,
    Subtract,
    Multiply,
    Divide,
    Minimum,
    Maximum,
    UnsignedDivide,
    UnsignedRemainder,
    UnsignedMinimum,
    UnsignedMaximum,
    SignedMinimum,
    SignedMaximum,
    ShiftLeft,
    ShiftRight,
    SignedShiftRight,
    And,
    Or,
    Xor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ternary {
    MultiplyAdd,
    UnsignedExtract,
    SignedExtract,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum IntegerComparison {
    Equal,
    NotEqual,
    UnsignedGreater,
    UnsignedGreaterEqual,
    UnsignedLess,
    UnsignedLessEqual,
    SignedGreater,
    SignedGreaterEqual,
    SignedLess,
    SignedLessEqual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatComparison {
    OrderedEqual,
    OrderedGreater,
    OrderedGreaterEqual,
    OrderedLess,
    OrderedLessEqual,
    OrderedNotEqual,
    Ordered,
    Unordered,
    UnorderedEqual,
    UnorderedGreater,
    UnorderedGreaterEqual,
    UnorderedLess,
    UnorderedLessEqual,
    UnorderedNotEqual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Conversion {
    Truncate,
    ZeroExtend,
    SignExtend,
    FloatToUnsigned,
    FloatToSigned,
    UnsignedToFloat,
    SignedToFloat,
    FloatTruncate,
    FloatExtend,
    Bitcast,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FloatClass {
    NotANumber,
    Infinite,
    Finite,
    Normal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    X,
    Y,
    Z,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Builtin {
    ThreadId(Axis),
    GroupId(Axis),
    GroupThreadId(Axis),
    GroupIndex,
    SampleIndex,
    SampleCoverage,
    LaneIndex,
    LaneCount,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResourceAccess {
    pub resource: ResourceId,
    pub index: Value,
    pub non_uniform: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AtomicOperation {
    Add,
    And,
    Or,
    Xor,
    SignedMinimum,
    SignedMaximum,
    UnsignedMinimum,
    UnsignedMaximum,
    Exchange,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AtomicTarget {
    Resource {
        access: ResourceAccess,
        address: Vec<Value>,
    },
    Shared(Value),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Sampling {
    Implicit {
        clamp: Option<Value>,
    },
    Bias {
        bias: Value,
        clamp: Option<Value>,
    },
    Level(Value),
    Gradient {
        x: Vec<Value>,
        y: Vec<Value>,
        clamp: Option<Value>,
    },
    Compare {
        reference: Value,
        clamp: Option<Value>,
    },
    CompareLevelZero {
        reference: Value,
    },
    Gather {
        component: u8,
    },
    GatherCompare {
        reference: Value,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Barrier {
    pub synchronize_group: bool,
    pub global_resources: bool,
    pub group_resources: bool,
    pub shared_memory: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reduction {
    Sum,
    Product,
    Minimum,
    Maximum,
    UnsignedMinimum,
    UnsignedMaximum,
    And,
    Or,
    Xor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scan {
    Sum,
    Product,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuadDirection {
    Horizontal,
    Vertical,
    Diagonal,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Operation {
    Unary(Unary, Value),
    Binary(Binary, [Value; 2]),
    Ternary(Ternary, [Value; 3]),
    InsertBits {
        width: Value,
        offset: Value,
        value: Value,
        base: Value,
    },
    WideMultiply {
        signed: bool,
        operands: [Value; 2],
    },
    AddCarry([Value; 2]),
    SubtractBorrow([Value; 2]),
    JoinDouble([Value; 2]),
    SplitDouble(Value),
    CompareInteger(IntegerComparison, [Value; 2]),
    CompareFloat(FloatComparison, [Value; 2]),
    Classify(FloatClass, Value),
    Select {
        condition: Value,
        yes: Value,
        no: Value,
    },
    Convert(Conversion, Value, Type),
    Builtin(Builtin),
    LoadInput {
        element: u32,
        column: u8,
    },
    StoreOutput {
        element: u32,
        column: u8,
        value: Value,
    },
    LoadConstants {
        buffer: ResourceAccess,
        row: Value,
        ty: Type,
    },
    LoadBuffer {
        buffer: ResourceAccess,
        address: Vec<Value>,
        ty: Type,
        count: u8,
    },
    StoreBuffer {
        buffer: ResourceAccess,
        address: Vec<Value>,
        values: Vec<Value>,
    },
    LoadTexture {
        texture: ResourceAccess,
        coordinates: Vec<Value>,
        level: Option<Value>,
        ty: Type,
    },
    StoreTexture {
        texture: ResourceAccess,
        coordinates: Vec<Value>,
        values: [Value; 4],
    },
    Sample {
        texture: ResourceAccess,
        sampler: ResourceAccess,
        coordinates: Vec<Value>,
        offsets: Vec<Value>,
        sampling: Sampling,
        ty: Type,
    },
    TextureSize {
        texture: ResourceAccess,
        level: Option<Value>,
    },
    LoadShared(Value),
    StoreShared {
        address: Value,
        value: Value,
    },
    Atomic {
        operation: AtomicOperation,
        target: AtomicTarget,
        value: Value,
    },
    CompareExchange {
        target: AtomicTarget,
        expected: Value,
        value: Value,
    },
    Barrier(Barrier),
    Discard(Value),
    IsFirstLane,
    AnyLane(Value),
    AllLanes(Value),
    Ballot(Value),
    ReadLane {
        value: Value,
        lane: Value,
    },
    ReadFirstLane(Value),
    Reduce(Reduction, Value),
    Scan(Scan, Value),
    CountLanes(Value),
    CountPreviousLanes(Value),
    ReadQuadLane {
        value: Value,
        lane: Value,
    },
    SwapQuad(QuadDirection, Value),
}

impl AtomicTarget {
    fn visit(&self, visit: &mut impl FnMut(Value)) {
        match self {
            Self::Resource { access, address } => {
                visit(access.index);
                address.iter().copied().for_each(visit);
            }
            Self::Shared(address) => visit(*address),
        }
    }
}

impl Sampling {
    pub(crate) const fn clamp(&self) -> Option<Value> {
        match self {
            Self::Implicit { clamp }
            | Self::Bias { clamp, .. }
            | Self::Gradient { clamp, .. }
            | Self::Compare { clamp, .. } => *clamp,
            _ => None,
        }
    }

    fn visit(&self, visit: &mut impl FnMut(Value)) {
        match self {
            Self::Implicit { clamp } => clamp.iter().copied().for_each(visit),
            Self::Bias { bias: value, clamp }
            | Self::Compare {
                reference: value,
                clamp,
            } => std::iter::once(*value).chain(*clamp).for_each(visit),
            Self::Gradient { x, y, clamp } => {
                x.iter().chain(y).copied().chain(*clamp).for_each(visit)
            }
            Self::Level(value)
            | Self::CompareLevelZero { reference: value }
            | Self::GatherCompare { reference: value } => visit(*value),
            Self::Gather { .. } => {}
        }
    }
}

impl Operation {
    pub fn operands(&self, mut visit: impl FnMut(Value)) {
        match self {
            Self::Builtin(_) | Self::LoadInput { .. } | Self::Barrier(_) | Self::IsFirstLane => {}
            Self::Unary(_, value)
            | Self::Classify(_, value)
            | Self::SplitDouble(value)
            | Self::Convert(_, value, _)
            | Self::StoreOutput { value, .. }
            | Self::LoadShared(value)
            | Self::Discard(value)
            | Self::AnyLane(value)
            | Self::AllLanes(value)
            | Self::Ballot(value)
            | Self::ReadFirstLane(value)
            | Self::Reduce(_, value)
            | Self::Scan(_, value)
            | Self::CountLanes(value)
            | Self::CountPreviousLanes(value)
            | Self::SwapQuad(_, value) => visit(*value),
            Self::Binary(_, values)
            | Self::WideMultiply {
                operands: values, ..
            }
            | Self::AddCarry(values)
            | Self::SubtractBorrow(values)
            | Self::JoinDouble(values)
            | Self::CompareInteger(_, values)
            | Self::CompareFloat(_, values) => values.iter().copied().for_each(visit),
            Self::Ternary(_, values) => values.iter().copied().for_each(visit),
            Self::InsertBits {
                width,
                offset,
                value,
                base,
            } => [*width, *offset, *value, *base].into_iter().for_each(visit),
            Self::Select { condition, yes, no } => {
                [*condition, *yes, *no].into_iter().for_each(visit);
            }
            Self::ReadLane { value, lane } | Self::ReadQuadLane { value, lane } => {
                [*value, *lane].into_iter().for_each(visit);
            }
            Self::StoreShared { address, value } => {
                [*address, *value].into_iter().for_each(visit);
            }
            Self::LoadConstants { buffer, row, .. } => {
                [buffer.index, *row].into_iter().for_each(visit);
            }
            Self::LoadBuffer {
                buffer, address, ..
            } => {
                visit(buffer.index);
                address.iter().copied().for_each(visit);
            }
            Self::StoreBuffer {
                buffer,
                address,
                values,
            } => {
                visit(buffer.index);
                address.iter().chain(values).copied().for_each(visit);
            }
            Self::LoadTexture {
                texture,
                coordinates,
                level,
                ..
            } => {
                visit(texture.index);
                coordinates.iter().chain(level).copied().for_each(visit);
            }
            Self::StoreTexture {
                texture,
                coordinates,
                values,
            } => {
                visit(texture.index);
                coordinates.iter().chain(values).copied().for_each(visit);
            }
            Self::Sample {
                texture,
                sampler,
                coordinates,
                offsets,
                sampling,
                ..
            } => {
                visit(texture.index);
                visit(sampler.index);
                coordinates
                    .iter()
                    .chain(offsets)
                    .copied()
                    .for_each(&mut visit);
                sampling.visit(&mut visit);
            }
            Self::TextureSize { texture, level } => {
                visit(texture.index);
                level.iter().copied().for_each(visit);
            }
            Self::Atomic { target, value, .. } => {
                target.visit(&mut visit);
                visit(*value);
            }
            Self::CompareExchange {
                target,
                expected,
                value,
            } => {
                target.visit(&mut visit);
                visit(*expected);
                visit(*value);
            }
        }
    }

    pub fn resources(&self, mut visit: impl FnMut(ResourceAccess)) {
        match self {
            Self::LoadConstants { buffer, .. }
            | Self::LoadBuffer { buffer, .. }
            | Self::StoreBuffer { buffer, .. } => visit(*buffer),
            Self::LoadTexture { texture, .. }
            | Self::StoreTexture { texture, .. }
            | Self::TextureSize { texture, .. } => visit(*texture),
            Self::Sample {
                texture, sampler, ..
            } => {
                visit(*texture);
                visit(*sampler);
            }
            Self::Atomic {
                target: AtomicTarget::Resource { access, .. },
                ..
            }
            | Self::CompareExchange {
                target: AtomicTarget::Resource { access, .. },
                ..
            } => visit(*access),
            _ => {}
        }
    }

    pub const fn has_effect(&self) -> bool {
        matches!(
            self,
            Self::StoreOutput { .. }
                | Self::StoreBuffer { .. }
                | Self::StoreTexture { .. }
                | Self::StoreShared { .. }
                | Self::Atomic { .. }
                | Self::CompareExchange { .. }
                | Self::Barrier(_)
                | Self::Discard(_)
        )
    }

    pub const fn is_wave(&self) -> bool {
        matches!(
            self,
            Self::IsFirstLane
                | Self::AnyLane(_)
                | Self::AllLanes(_)
                | Self::Ballot(_)
                | Self::ReadLane { .. }
                | Self::ReadFirstLane(_)
                | Self::Reduce(..)
                | Self::Scan(..)
                | Self::CountLanes(_)
                | Self::CountPreviousLanes(_)
                | Self::ReadQuadLane { .. }
                | Self::SwapQuad(..)
                | Self::Builtin(Builtin::LaneIndex | Builtin::LaneCount)
        )
    }
}
