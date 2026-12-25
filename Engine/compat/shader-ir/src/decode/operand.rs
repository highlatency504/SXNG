use super::Decoder;
use crate::error::{Error, ErrorKind};
use crate::instruction::{InlineFloat, Operand, Value};
use crate::isa::{Slot, Type};

const SCALAR_REGISTERS: u16 = 106;
const TRAP_REGISTERS: u16 = 16;
const TRAP_BASE: u16 = 108;
const LITERAL: u16 = 255;
const LOCAL_DATA_SHARE: u16 = 254;
pub(super) const VECTOR_BASE: u16 = 256;
pub(super) const NULL: u32 = 125;

impl Decoder<'_> {
    pub(super) fn invalid(&self, code: u32) -> Error {
        self.error(ErrorKind::InvalidOperand(code))
    }

    pub(super) fn typed(&self, slot: Slot) -> Type {
        match slot {
            Slot::Typed(ty) => ty,
            Slot::Mask => self.wave.mask(),
            Slot::Mixed => Type::F32,
            Slot::Literal | Slot::Parameter | Slot::Hardware => Type::B32,
        }
    }

    pub(super) fn vector(&self, index: u32, ty: Type) -> Result<Operand, Error> {
        if index + u32::from(ty.registers()) > 256 {
            return Err(self.invalid(index + u32::from(VECTOR_BASE)));
        }
        Ok(Operand::new(Value::Vector(index as u8), ty))
    }

    pub(super) fn scalar_register(&self, code: u32, ty: Type) -> Result<Operand, Error> {
        if code > 127 {
            return Err(self.invalid(code));
        }
        self.register(code as u16, ty)
    }

    fn register(&self, code: u16, ty: Type) -> Result<Operand, Error> {
        let count = u16::from(ty.registers());
        let alignment = count.min(4).next_power_of_two();
        let bank = |index: u16, size: u16| index.is_multiple_of(alignment) && index + count <= size;
        let value = match code {
            0..SCALAR_REGISTERS if bank(code, SCALAR_REGISTERS) => Value::Scalar(code as u8),
            106 if count <= 2 => Value::Vcc,
            107 if count == 1 => Value::VccHigh,
            TRAP_BASE..=123 if bank(code - TRAP_BASE, TRAP_REGISTERS) => {
                Value::Trap((code - TRAP_BASE) as u8)
            }
            124 if count == 1 => Value::M0,
            125 if count <= 2 => Value::Null,
            126 if count <= 2 => Value::Exec,
            127 if count == 1 => Value::ExecHigh,
            _ => return Err(self.invalid(code.into())),
        };
        Ok(Operand::new(value, ty))
    }

    pub(super) fn scalar_source(&mut self, code: u32, ty: Type) -> Result<Operand, Error> {
        let code = code as u16;
        let value = match code {
            0..=127 => return self.register(code, ty),
            128..=192 => Value::Integer(i32::from(code) - 128),
            193..=208 => Value::Integer(192 - i32::from(code)),
            235 => Value::SharedBase,
            236 => Value::SharedLimit,
            237 => Value::PrivateBase,
            238 => Value::PrivateLimit,
            239 => Value::OrderedWaveId,
            240 => Value::Float(InlineFloat::Half),
            241 => Value::Float(InlineFloat::MinusHalf),
            242 => Value::Float(InlineFloat::One),
            243 => Value::Float(InlineFloat::MinusOne),
            244 => Value::Float(InlineFloat::Two),
            245 => Value::Float(InlineFloat::MinusTwo),
            246 => Value::Float(InlineFloat::Four),
            247 => Value::Float(InlineFloat::MinusFour),
            248 => Value::Float(InlineFloat::ReciprocalTwoPi),
            251 => Value::VccZero,
            252 => Value::ExecZero,
            253 => Value::Scc,
            LITERAL => Value::Literal(self.literal()?),
            _ => return Err(self.invalid(code.into())),
        };
        Ok(Operand::new(value, ty))
    }

    pub(super) fn source(&mut self, code: u32, ty: Type, first: bool) -> Result<Operand, Error> {
        match code as u16 {
            VECTOR_BASE.. => self.vector(code - u32::from(VECTOR_BASE), ty),
            LOCAL_DATA_SHARE if first && ty.registers() == 1 => {
                Ok(Operand::new(Value::LocalDataShare, ty))
            }
            _ => self.scalar_source(code, ty),
        }
    }
}
