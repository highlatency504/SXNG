use crate::isa::{Encoding, Kind, Opcode, Traits, Type};
use std::ops::Deref;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WaveSize {
    Wave32,
    Wave64,
}

impl WaveSize {
    pub const fn lanes(self) -> u32 {
        match self {
            Self::Wave32 => 32,
            Self::Wave64 => 64,
        }
    }

    pub(crate) const fn mask(self) -> Type {
        Type::new(Kind::Mask, self.lanes() as u8, 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineFloat {
    Half,
    MinusHalf,
    One,
    MinusOne,
    Two,
    MinusTwo,
    Four,
    MinusFour,
    ReciprocalTwoPi,
}

impl InlineFloat {
    const fn bits(self, width: u8) -> u64 {
        let (half, single, double) = match self {
            Self::Half => (0x3800, 0x3f00_0000, 0x3fe0_0000_0000_0000),
            Self::MinusHalf => (0xb800, 0xbf00_0000, 0xbfe0_0000_0000_0000),
            Self::One => (0x3c00, 0x3f80_0000, 0x3ff0_0000_0000_0000),
            Self::MinusOne => (0xbc00, 0xbf80_0000, 0xbff0_0000_0000_0000),
            Self::Two => (0x4000, 0x4000_0000, 0x4000_0000_0000_0000),
            Self::MinusTwo => (0xc000, 0xc000_0000, 0xc000_0000_0000_0000),
            Self::Four => (0x4400, 0x4080_0000, 0x4010_0000_0000_0000),
            Self::MinusFour => (0xc400, 0xc080_0000, 0xc010_0000_0000_0000),
            Self::ReciprocalTwoPi => (0x3118, 0x3e22_f983, 0x3fc4_5f30_6dc9_c882),
        };
        match width {
            16 => half,
            64 => double,
            _ => single,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterpolationParameter {
    P10,
    P20,
    P0,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Value {
    #[default]
    Undefined,
    Scalar(u8),
    Vector(u8),
    Trap(u8),
    Vcc,
    VccHigh,
    Exec,
    ExecHigh,
    M0,
    Null,
    Scc,
    VccZero,
    ExecZero,
    SharedBase,
    SharedLimit,
    PrivateBase,
    PrivateLimit,
    OrderedWaveId,
    LocalDataShare,
    Integer(i32),
    Float(InlineFloat),
    Literal(u32),
    Parameter(InterpolationParameter),
    Attribute {
        index: u8,
        channel: u8,
    },
    HardwareRegister {
        id: u8,
        offset: u8,
        bits: u8,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    Value,
    Data,
    Address,
    Offset,
    Resource,
    Sampler,
    Status,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Half {
    #[default]
    Low,
    High,
}

impl Half {
    pub(crate) const fn from_bit(high: bool) -> Self {
        if high { Self::High } else { Self::Low }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Select {
    #[default]
    Full,
    Byte(u8),
    Half(Half),
    Packed {
        low: Half,
        high: Half,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub negate: bool,
    pub negate_high: bool,
    pub absolute: bool,
    pub sign_extend: bool,
    pub select: Select,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operand {
    pub value: Value,
    pub ty: Type,
    pub role: Role,
    pub modifiers: Modifiers,
}

impl Operand {
    pub(crate) const UNDEFINED: Self = Self::new(Value::Undefined, Type::B32);

    pub(crate) const fn new(value: Value, ty: Type) -> Self {
        Self {
            value,
            ty,
            role: Role::Value,
            modifiers: Modifiers {
                negate: false,
                negate_high: false,
                absolute: false,
                sign_extend: false,
                select: Select::Full,
            },
        }
    }

    pub(crate) const fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    pub fn constant(&self) -> Option<u64> {
        if self.ty.lanes != 1 {
            return None;
        }
        let bits = match self.value {
            Value::Integer(value) => i64::from(value) as u64,
            Value::Float(value) => value.bits(self.ty.bits),
            Value::Literal(value) => match (self.ty.kind, self.ty.bits) {
                (Kind::Float, 64) => u64::from(value) << 32,
                (Kind::Signed, 64) => i64::from(value as i32) as u64,
                _ => u64::from(value),
            },
            _ => return None,
        };
        Some(match self.ty.bits {
            64 => bits,
            width => bits & ((1 << width) - 1),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operands<const N: usize> {
    items: [Operand; N],
    len: u8,
}

impl<const N: usize> Operands<N> {
    pub(crate) const fn new() -> Self {
        Self {
            items: [Operand::UNDEFINED; N],
            len: 0,
        }
    }

    pub(crate) fn push(&mut self, operand: Operand) {
        self.items[usize::from(self.len)] = operand;
        self.len += 1;
    }

    pub(crate) fn as_mut(&mut self) -> &mut [Operand] {
        &mut self.items[..usize::from(self.len)]
    }
}

impl<const N: usize> Deref for Operands<N> {
    type Target = [Operand];

    fn deref(&self) -> &[Operand] {
        &self.items[..usize::from(self.len)]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OutputScale {
    #[default]
    One,
    Two,
    Four,
    Half,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnusedBits {
    #[default]
    Unspecified,
    Zero,
    SignExtend,
    Preserve,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub clamp: bool,
    pub scale: OutputScale,
    pub unused: UnusedBits,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneShuffle {
    Quad([u8; 4]),
    ShiftLeft(u8),
    ShiftRight(u8),
    RotateRight(u8),
    MirrorRow,
    MirrorHalfRow,
    Share(u8),
    Exchange(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lanes {
    #[default]
    Own,
    Row {
        shuffle: LaneShuffle,
        fetch_inactive: bool,
        bound_control: bool,
        bank_mask: u8,
        row_mask: u8,
    },
    Group {
        lanes: [u8; 8],
        fetch_inactive: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Coherence {
    pub global: bool,
    pub device: bool,
    pub system: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareOffset {
    Single(u16),
    Pair([u32; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dimension {
    D1,
    D2,
    D3,
    Cube,
    D1Array,
    D2Array,
    D2Multisample,
    D2MultisampleArray,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageComponent {
    PackedOffsets,
    Bias,
    Reference,
    GradientX(u8),
    GradientY(u8),
    X,
    Y,
    Z,
    Slice,
    Face,
    Fragment,
    Level,
    Clamp,
    NodeLow,
    NodeHigh,
    RayExtent,
    RayOrigin(u8),
    RayDirection(u8),
    RayInverseDirection(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageAddress {
    pub component: ImageComponent,
    pub ty: Type,
    pub register: u8,
    pub half: Half,
}

pub(crate) const MAX_IMAGE_COMPONENTS: usize = 13;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ImageAddresses {
    items: [ImageAddress; MAX_IMAGE_COMPONENTS],
    len: u8,
}

impl ImageAddresses {
    pub(crate) const fn new() -> Self {
        Self {
            items: [ImageAddress {
                component: ImageComponent::X,
                ty: Type::B32,
                register: 0,
                half: Half::Low,
            }; MAX_IMAGE_COMPONENTS],
            len: 0,
        }
    }

    pub(crate) fn push(&mut self, address: ImageAddress) {
        self.items[usize::from(self.len)] = address;
        self.len += 1;
    }

    pub(crate) fn as_mut(&mut self) -> &mut [ImageAddress] {
        &mut self.items[..usize::from(self.len)]
    }
}

impl Deref for ImageAddresses {
    type Target = [ImageAddress];

    fn deref(&self) -> &[ImageAddress] {
        &self.items[..usize::from(self.len)]
    }
}

impl std::fmt::Debug for ImageAddresses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    pub dimension: Dimension,
    pub mask: u8,
    pub unnormalized: bool,
    pub coherence: Coherence,
    pub short_resource: bool,
    pub residency_status: bool,
    pub level_warning: bool,
    pub half_data: bool,
    pub half_address: bool,
    pub addresses: ImageAddresses,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportTarget {
    Color(u8),
    Depth,
    Null,
    Position(u8),
    Primitive,
    Parameter(u8),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attributes {
    #[default]
    None,
    Immediate(u16),
    Permute {
        fetch_inactive: bool,
        bound_control: bool,
    },
    ScalarMemory {
        offset: i32,
        coherence: Coherence,
    },
    Share {
        offset: ShareOffset,
        global: bool,
    },
    Buffer {
        offset: u16,
        indexed: bool,
        offset_register: bool,
        format: Option<u8>,
        residency_status: bool,
        coherence: Coherence,
    },
    Memory {
        offset: i16,
        coherence: Coherence,
    },
    Image(Image),
    Export {
        target: ExportTarget,
        mask: u8,
        compressed: bool,
        done: bool,
        valid_mask: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub offset: u32,
    pub size: u8,
    pub encoding: Encoding,
    pub opcode: Opcode,
    pub traits: Traits,
    pub destinations: Operands<2>,
    pub sources: Operands<4>,
    pub output: Output,
    pub lanes: Lanes,
    pub attributes: Attributes,
}
