use crate::shader::{
    AtomicOperation, Component, Conversion, Dimension, FloatClass, FloatComparison,
    IntegerComparison, Interpolation, QuadDirection, Scan, Semantic, Unary,
};

pub(super) mod record {
    pub(in super::super) const BINARY: u32 = 2;
    pub(in super::super) const CAST: u32 = 3;
    pub(in super::super) const RETURN: u32 = 10;
    pub(in super::super) const BRANCH: u32 = 11;
    pub(in super::super) const PHI: u32 = 16;
    pub(in super::super) const LOAD: u32 = 20;
    pub(in super::super) const EXTRACT: u32 = 26;
    pub(in super::super) const COMPARE: u32 = 28;
    pub(in super::super) const SELECT: u32 = 29;
    pub(in super::super) const CALL: u32 = 34;
    pub(in super::super) const ATOMIC: u32 = 38;
    pub(in super::super) const POINTER: u32 = 43;
    pub(in super::super) const STORE: u32 = 44;
    pub(in super::super) const COMPARE_EXCHANGE: u32 = 46;
}

impl Unary {
    pub(super) const fn call(self) -> Option<(u32, &'static str)> {
        Some(match self {
            Self::Negate => return None,
            Self::Absolute => (6, "unary"),
            Self::Saturate => (7, "unary"),
            Self::Cosine => (12, "unary"),
            Self::Sine => (13, "unary"),
            Self::Exponential => (21, "unary"),
            Self::Fraction => (22, "unary"),
            Self::Logarithm => (23, "unary"),
            Self::SquareRoot => (24, "unary"),
            Self::ReciprocalSquareRoot => (25, "unary"),
            Self::RoundEven => (26, "unary"),
            Self::RoundDown => (27, "unary"),
            Self::RoundUp => (28, "unary"),
            Self::RoundZero => (29, "unary"),
            Self::ReverseBits => (30, "unary"),
            Self::CountBits => (31, "unaryBits"),
            Self::TrailingZeros => (32, "unaryBits"),
            Self::LeadingZeros => (33, "unaryBits"),
            Self::LeadingSignBits => (34, "unaryBits"),
            Self::DerivativeCoarseX => (83, "unary"),
            Self::DerivativeCoarseY => (84, "unary"),
            Self::DerivativeFineX => (85, "unary"),
            Self::DerivativeFineY => (86, "unary"),
        })
    }
}

impl IntegerComparison {
    pub(super) const fn code(self) -> u64 {
        match self {
            Self::Equal => 32,
            Self::NotEqual => 33,
            Self::UnsignedGreater => 34,
            Self::UnsignedGreaterEqual => 35,
            Self::UnsignedLess => 36,
            Self::UnsignedLessEqual => 37,
            Self::SignedGreater => 38,
            Self::SignedGreaterEqual => 39,
            Self::SignedLess => 40,
            Self::SignedLessEqual => 41,
        }
    }
}

impl FloatComparison {
    pub(super) const fn code(self) -> u64 {
        match self {
            Self::OrderedEqual => 1,
            Self::OrderedGreater => 2,
            Self::OrderedGreaterEqual => 3,
            Self::OrderedLess => 4,
            Self::OrderedLessEqual => 5,
            Self::OrderedNotEqual => 6,
            Self::Ordered => 7,
            Self::Unordered => 8,
            Self::UnorderedEqual => 9,
            Self::UnorderedGreater => 10,
            Self::UnorderedGreaterEqual => 11,
            Self::UnorderedLess => 12,
            Self::UnorderedLessEqual => 13,
            Self::UnorderedNotEqual => 14,
        }
    }
}

impl Conversion {
    pub(super) const fn code(self) -> u64 {
        match self {
            Self::Truncate => 0,
            Self::ZeroExtend => 1,
            Self::SignExtend => 2,
            Self::FloatToUnsigned => 3,
            Self::FloatToSigned => 4,
            Self::UnsignedToFloat => 5,
            Self::SignedToFloat => 6,
            Self::FloatTruncate => 7,
            Self::FloatExtend => 8,
            Self::Bitcast => 11,
        }
    }
}

impl FloatClass {
    pub(super) const fn code(self) -> u32 {
        match self {
            Self::NotANumber => 8,
            Self::Infinite => 9,
            Self::Finite => 10,
            Self::Normal => 11,
        }
    }
}

impl AtomicOperation {
    pub(super) const fn resource_code(self) -> u32 {
        match self {
            Self::Add => 0,
            Self::And => 1,
            Self::Or => 2,
            Self::Xor => 3,
            Self::SignedMinimum => 4,
            Self::SignedMaximum => 5,
            Self::UnsignedMinimum => 6,
            Self::UnsignedMaximum => 7,
            Self::Exchange => 8,
        }
    }

    pub(super) const fn shared_code(self) -> u64 {
        match self {
            Self::Exchange => 0,
            Self::Add => 1,
            Self::And => 3,
            Self::Or => 5,
            Self::Xor => 6,
            Self::SignedMaximum => 7,
            Self::SignedMinimum => 8,
            Self::UnsignedMaximum => 9,
            Self::UnsignedMinimum => 10,
        }
    }
}

impl Scan {
    pub(super) const fn code(self) -> u32 {
        match self {
            Self::Sum => 0,
            Self::Product => 1,
        }
    }
}

impl QuadDirection {
    pub(super) const fn code(self) -> u32 {
        match self {
            Self::Horizontal => 0,
            Self::Vertical => 1,
            Self::Diagonal => 2,
        }
    }
}

impl Dimension {
    pub(super) const fn code(self) -> u32 {
        match self {
            Self::D1 => 1,
            Self::D2 => 2,
            Self::D2Multisample => 3,
            Self::D3 => 4,
            Self::Cube => 5,
            Self::D1Array => 6,
            Self::D2Array => 7,
            Self::D2MultisampleArray => 8,
            Self::CubeArray => 9,
        }
    }
}

impl Component {
    pub(super) const fn code(self) -> u8 {
        match self {
            Self::Signed32 => 4,
            Self::Unsigned32 => 5,
            Self::Float16 => 8,
            Self::Float32 => 9,
        }
    }

    pub(super) const fn register_code(self) -> u8 {
        match self {
            Self::Unsigned32 => 1,
            Self::Signed32 => 2,
            Self::Float32 => 3,
            Self::Float16 => 6,
        }
    }
}

impl Interpolation {
    pub(super) const fn code(self) -> u8 {
        match self {
            Self::Undefined => 0,
            Self::Constant => 1,
            Self::Linear => 2,
            Self::LinearCentroid => 3,
            Self::LinearNoPerspective => 4,
            Self::LinearNoPerspectiveCentroid => 5,
            Self::LinearSample => 6,
            Self::LinearNoPerspectiveSample => 7,
        }
    }
}

impl Semantic {
    pub(super) const fn system_name(self) -> Option<&'static str> {
        Some(match self {
            Self::Arbitrary => return None,
            Self::VertexId => "SV_VertexID",
            Self::InstanceId => "SV_InstanceID",
            Self::Position => "SV_Position",
            Self::RenderTargetArrayIndex => "SV_RenderTargetArrayIndex",
            Self::ViewportArrayIndex => "SV_ViewportArrayIndex",
            Self::ClipDistance => "SV_ClipDistance",
            Self::CullDistance => "SV_CullDistance",
            Self::PrimitiveId => "SV_PrimitiveID",
            Self::IsFrontFace => "SV_IsFrontFace",
            Self::Target => "SV_Target",
            Self::Depth => "SV_Depth",
            Self::DepthLessEqual => "SV_DepthLessEqual",
            Self::DepthGreaterEqual => "SV_DepthGreaterEqual",
            Self::StencilReference => "SV_StencilRef",
            Self::Coverage => "SV_Coverage",
        })
    }

    pub(super) const fn code(self) -> u8 {
        match self {
            Self::Arbitrary => 0,
            Self::VertexId => 1,
            Self::InstanceId => 2,
            Self::Position => 3,
            Self::RenderTargetArrayIndex => 4,
            Self::ViewportArrayIndex => 5,
            Self::ClipDistance => 6,
            Self::CullDistance => 7,
            Self::PrimitiveId => 10,
            Self::IsFrontFace => 13,
            Self::Coverage => 14,
            Self::Target => 16,
            Self::Depth => 17,
            Self::DepthLessEqual => 18,
            Self::DepthGreaterEqual => 19,
            Self::StencilReference => 20,
        }
    }

    pub(super) const fn system_value(self) -> u32 {
        match self {
            Self::Arbitrary => 0,
            Self::Position => 1,
            Self::ClipDistance => 2,
            Self::CullDistance => 3,
            Self::RenderTargetArrayIndex => 4,
            Self::ViewportArrayIndex => 5,
            Self::VertexId => 6,
            Self::PrimitiveId => 7,
            Self::InstanceId => 8,
            Self::IsFrontFace => 9,
            Self::Target => 64,
            Self::Depth => 65,
            Self::Coverage => 66,
            Self::DepthGreaterEqual => 67,
            Self::DepthLessEqual => 68,
            Self::StencilReference => 69,
        }
    }
}
