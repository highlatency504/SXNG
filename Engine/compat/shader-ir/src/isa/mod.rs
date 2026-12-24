macro_rules! opcodes {
    ($table:ident, $encoding:ident; $(
        $code:literal $name:ident ($($dst:ident)*) <- ($($src:ident)*) $(: $($flag:ident)+)?;
    )+) => {
        $(pub const $name: Opcode = Opcode { encoding: Encoding::$encoding, code: $code };)+
        pub(super) static $table: &[Row] = ordered(&[$(Row {
            code: $code,
            name: stringify!($name),
            destinations: &[$($dst),*],
            sources: &[$($src),*],
            traits: Traits::NONE$($(.with(Traits::$flag))+)?,
        }),+]);
    };
}

macro_rules! images {
    ($($code:literal $name:ident: $($flag:ident)+;)+) => {
        $(pub const $name: Opcode = Opcode { encoding: Encoding::Mimg, code: $code };)+
        pub(super) static MIMG: &[Row] = ordered(&[$(Row {
            code: $code,
            name: stringify!($name),
            destinations: &[],
            sources: &[],
            traits: Traits::NONE$(.with(Traits::$flag))+,
        }),+]);
    };
}

mod memory;
mod scalar;
mod vector;

pub mod op {
    pub use super::memory::*;
    pub use super::scalar::*;
    pub use super::vector::*;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Encoding {
    Sop1,
    Sop2,
    Sopk,
    Sopc,
    Sopp,
    Smem,
    Vop1,
    Vop2,
    Vopc,
    Vop3,
    Vop3p,
    Vintrp,
    Ds,
    Mubuf,
    Mtbuf,
    Mimg,
    Flat,
    Global,
    Scratch,
    Exp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Opcode {
    pub encoding: Encoding,
    pub code: u16,
}

impl Opcode {
    pub fn name(self) -> &'static str {
        match row(self.encoding, self.code) {
            Some(row) => row.name,
            None if self == EXPORT => "EXPORT",
            None => "UNKNOWN",
        }
    }
}

pub const EXPORT: Opcode = Opcode {
    encoding: Encoding::Exp,
    code: 0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Bits,
    Unsigned,
    Signed,
    Float,
    Mask,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Type {
    pub kind: Kind,
    pub bits: u8,
    pub lanes: u8,
}

impl Type {
    pub const fn new(kind: Kind, bits: u8, lanes: u8) -> Self {
        Self { kind, bits, lanes }
    }

    pub const fn registers(self) -> u8 {
        (self.bits as u16 * self.lanes as u16).div_ceil(32) as u8
    }
}

macro_rules! types {
    ($($name:ident = $kind:ident $bits:literal x $lanes:literal;)+) => {
        impl Type {
            $(pub const $name: Self = Self::new(Kind::$kind, $bits, $lanes);)+
        }
        $(const $name: Slot = Slot::Typed(Type::$name);)+
    };
}

types! {
    B16 = Bits 16 x 1;
    B32 = Bits 32 x 1;
    B64 = Bits 64 x 1;
    B96 = Bits 32 x 3;
    B128 = Bits 32 x 4;
    B256 = Bits 32 x 8;
    B512 = Bits 32 x 16;
    I8 = Signed 8 x 1;
    I16 = Signed 16 x 1;
    I24 = Signed 24 x 1;
    I32 = Signed 32 x 1;
    I64 = Signed 64 x 1;
    U16 = Unsigned 16 x 1;
    U24 = Unsigned 24 x 1;
    U32 = Unsigned 32 x 1;
    U64 = Unsigned 64 x 1;
    F16 = Float 16 x 1;
    F32 = Float 32 x 1;
    F64 = Float 64 x 1;
    V2B16 = Bits 16 x 2;
    V3B16 = Bits 16 x 3;
    V4B16 = Bits 16 x 4;
    V2B32 = Bits 32 x 2;
    V2B64 = Bits 64 x 2;
    V2F16 = Float 16 x 2;
    V2F32 = Float 32 x 2;
    V2F64 = Float 64 x 2;
    V2I16 = Signed 16 x 2;
    V2U16 = Unsigned 16 x 2;
    V2U8 = Unsigned 8 x 2;
    V4I8 = Signed 8 x 4;
    V4U8 = Unsigned 8 x 4;
    V4U16 = Unsigned 16 x 4;
    V4U32 = Unsigned 32 x 4;
    V8I4 = Signed 4 x 8;
    V8U4 = Unsigned 4 x 8;
    V8U8 = Unsigned 8 x 8;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Typed(Type),
    Mask,
    Mixed,
    Literal,
    Parameter,
    Hardware,
}

const MASK: Slot = Slot::Mask;
const MIXED: Slot = Slot::Mixed;
const LITERAL: Slot = Slot::Literal;
const PARAMETER: Slot = Slot::Parameter;
const HARDWARE: Slot = Slot::Hardware;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Traits(u64);

macro_rules! traits {
    ($($name:ident = $bit:literal,)+) => {
        impl Traits {
            $(pub const $name: Self = Self(1 << $bit);)+
        }
    };
}

traits! {
    SCC_IN = 0,
    SCC_OUT = 1,
    VCC_IN = 2,
    EXEC_IN = 3,
    EXEC_OUT = 4,
    M0_IN = 5,
    DST_IN = 6,
    LOAD = 7,
    STORE = 8,
    ATOMIC = 9,
    CONTROL = 10,
    SCALAR_DST = 11,
    SWAP = 12,
    PAIR = 13,
    HIGH = 14,
    FORMAT = 15,
    UNADDRESSED = 16,
    SAMPLE = 17,
    GATHER = 18,
    QUERY = 19,
    RESINFO = 20,
    BVH = 21,
    WIDE = 22,
    MIP = 23,
    RAW = 24,
    OFFSET = 26,
    BIAS = 27,
    COMPARE = 28,
    DERIVATIVES = 29,
    HALF_DERIVATIVES = 30,
    LEVEL = 31,
    ZERO_LEVEL = 32,
    CLAMP = 33,
    SATURATE = 34,
}

impl Traits {
    pub const NONE: Self = Self(0);

    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn any(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }
}

#[derive(Debug)]
pub(crate) struct Row {
    pub(crate) code: u16,
    pub(crate) name: &'static str,
    pub(crate) destinations: &'static [Slot],
    pub(crate) sources: &'static [Slot],
    pub(crate) traits: Traits,
}

const fn ordered(rows: &'static [Row]) -> &'static [Row] {
    let mut index = 1;
    while index < rows.len() {
        assert!(rows[index - 1].code < rows[index].code);
        index += 1;
    }
    rows
}

pub(crate) fn row(encoding: Encoding, code: u16) -> Option<&'static Row> {
    let rows = match encoding {
        Encoding::Sop1 => scalar::SOP1,
        Encoding::Sop2 => scalar::SOP2,
        Encoding::Sopk => scalar::SOPK,
        Encoding::Sopc => scalar::SOPC,
        Encoding::Sopp => scalar::SOPP,
        Encoding::Smem => scalar::SMEM,
        Encoding::Vop1 => vector::VOP1,
        Encoding::Vop2 => vector::VOP2,
        Encoding::Vopc => vector::VOPC,
        Encoding::Vop3 => vector::VOP3,
        Encoding::Vop3p => vector::VOP3P,
        Encoding::Vintrp => vector::VINTRP,
        Encoding::Ds => memory::DS,
        Encoding::Mubuf => memory::MUBUF,
        Encoding::Mtbuf => memory::MTBUF,
        Encoding::Mimg => memory::MIMG,
        Encoding::Flat => memory::FLAT,
        Encoding::Global => memory::GLOBAL,
        Encoding::Scratch => memory::SCRATCH,
        Encoding::Exp => return None,
    };
    rows.binary_search_by_key(&code, |row| row.code)
        .ok()
        .map(|index| &rows[index])
}

pub fn opcodes(encoding: Encoding) -> impl Iterator<Item = Opcode> {
    (0..=0x3ff)
        .filter(move |&code| row(encoding, code).is_some())
        .map(move |code| Opcode { encoding, code })
}
