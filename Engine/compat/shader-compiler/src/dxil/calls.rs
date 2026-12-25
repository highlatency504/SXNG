use super::codes::record;
use super::module::{ConstantRecord, Effects, Field, Module, Operand, TypeId, TypeRecord};
use crate::shader::{Definition, Type, ValueInfo};

const EXPLICIT_TYPE: u64 = 1 << 15;

#[derive(Clone, Copy, Debug)]
pub(super) struct Argument {
    pub(super) operand: Operand,
    pub(super) ty: TypeId,
}

pub(super) struct Call<'a> {
    pub(super) code: u32,
    pub(super) class: &'static str,
    pub(super) overload: Option<Type>,
    pub(super) effects: Effects,
    pub(super) arguments: &'a [Argument],
}

impl Type {
    pub(super) const fn overload(self) -> &'static str {
        match self {
            Self::Bool => "i1",
            Self::I16 => "i16",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::F16 => "f16",
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }
}

impl Module {
    pub(super) fn scalar(&mut self, ty: Type) -> TypeId {
        self.ty(match ty {
            Type::F16 => TypeRecord::Half,
            Type::F32 => TypeRecord::Float,
            Type::F64 => TypeRecord::Double,
            _ => TypeRecord::Integer(ty.bits()),
        })
    }

    pub(super) fn handle(&mut self) -> TypeId {
        let byte = self.integer_type(8);
        let pointer = self.pointer(byte, 0);
        self.structure("dx.types.Handle", vec![pointer])
    }

    pub(super) fn resource_return(&mut self, ty: Type) -> TypeId {
        let scalar = self.scalar(ty);
        let status = self.integer_type(32);
        self.structure(
            format!("dx.types.ResRet.{}", ty.overload()),
            vec![scalar, scalar, scalar, scalar, status],
        )
    }

    pub(super) fn constants_return(&mut self, ty: Type) -> TypeId {
        let scalar = self.scalar(ty);
        let suffix = if ty.bits() == 16 { ".8" } else { "" };
        self.structure(
            format!("dx.types.CBufRet.{}{suffix}", ty.overload()),
            vec![scalar; 128 / ty.bits() as usize],
        )
    }

    pub(super) fn literal(&mut self, info: ValueInfo) -> Operand {
        let ty = self.scalar(info.ty);
        let record = match info.definition {
            Definition::Constant(bits) if info.ty.is_float() => ConstantRecord::Float(bits),
            Definition::Constant(bits) => {
                let shift = 64 - info.ty.bits();
                ConstantRecord::Integer((bits << shift) as i64 >> shift)
            }
            _ => ConstantRecord::Undefined,
        };
        Operand::Constant(self.constant(ty, record))
    }

    pub(super) fn number_argument(&mut self, bits: u32, value: u32) -> Argument {
        Argument {
            operand: Operand::Constant(self.integer(bits, value.into())),
            ty: self.integer_type(bits),
        }
    }

    pub(super) fn undefined_argument(&mut self, ty: Type) -> Argument {
        let ty = self.scalar(ty);
        Argument {
            operand: Operand::Constant(self.undefined(ty)),
            ty,
        }
    }

    fn prepare(&mut self, call: &Call<'_>, result: TypeId) -> Vec<Field> {
        let code = self.number_argument(32, call.code);
        let mut parameters = vec![code.ty];
        parameters.extend(call.arguments.iter().map(|argument| argument.ty));
        let name = match call.overload {
            Some(ty) => format!("dx.op.{}.{}", call.class, ty.overload()),
            None => format!("dx.op.{}", call.class),
        };
        let (function, ty) = self.function(name, result, parameters, call.effects);
        let mut fields = vec![
            Field::Literal(0),
            Field::Literal(EXPLICIT_TYPE),
            Field::Literal(ty.0.into()),
            Field::Relative(Operand::Function(function)),
            Field::Relative(code.operand),
        ];
        fields.extend(
            call.arguments
                .iter()
                .map(|argument| Field::Relative(argument.operand)),
        );
        fields
    }

    pub(super) fn call(&mut self, call: &Call<'_>, result: TypeId) -> Operand {
        let fields = self.prepare(call, result);
        self.body.define(record::CALL, fields)
    }

    pub(super) fn call_void(&mut self, call: &Call<'_>) {
        let void = self.ty(TypeRecord::Void);
        let fields = self.prepare(call, void);
        self.body.push(record::CALL, fields);
    }
}
