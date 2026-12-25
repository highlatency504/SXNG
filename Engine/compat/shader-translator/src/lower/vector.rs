use super::Lowerer;
use super::emit::Built;
use super::flow::VECTORS;
use super::register::{Content, host};
use crate::error::ErrorKind;
use shader_compiler::shader::{
    Binary, Conversion, FloatComparison, IntegerComparison, Operation, Type, Unary, Value,
};
use shader_ir::instruction::{Instruction, Value as Register};
use shader_ir::isa::{Kind, Traits, op};
use shader_ir::{Encoding, Opcode};

const F32_MANTISSA: u64 = 0x007f_ffff;
const F32_SIGN: u64 = 0x8000_0000;

fn float_unary(opcode: Opcode) -> Option<Unary> {
    Some(match opcode {
        op::V_FRACT_F32 | op::V_FRACT_F16 => Unary::Fraction,
        op::V_TRUNC_F32 | op::V_TRUNC_F16 => Unary::RoundZero,
        op::V_CEIL_F32 | op::V_CEIL_F16 => Unary::RoundUp,
        op::V_RNDNE_F32 | op::V_RNDNE_F16 => Unary::RoundEven,
        op::V_FLOOR_F32 | op::V_FLOOR_F16 => Unary::RoundDown,
        op::V_EXP_F32 | op::V_EXP_F16 => Unary::Exponential,
        op::V_LOG_F32 | op::V_LOG_F16 => Unary::Logarithm,
        op::V_SQRT_F32 | op::V_SQRT_F16 => Unary::SquareRoot,
        op::V_RSQ_F32 | op::V_RSQ_F16 => Unary::ReciprocalSquareRoot,
        _ => return None,
    })
}

fn binary(opcode: Opcode) -> Option<(Binary, bool)> {
    Some(match opcode {
        op::V_ADD_F32
        | op::V_ADD_F16
        | op::V_ADD_F64
        | op::V_PK_ADD_F16
        | op::V_ADD_NC_U32
        | op::V_ADD_NC_I32
        | op::V_ADD_NC_U16
        | op::V_ADD_NC_I16
        | op::V_PK_ADD_I16
        | op::V_PK_ADD_U16 => (Binary::Add, false),
        op::V_SUB_F32
        | op::V_SUB_F16
        | op::V_SUB_NC_U32
        | op::V_SUB_NC_I32
        | op::V_SUB_NC_U16
        | op::V_SUB_NC_I16
        | op::V_PK_SUB_I16
        | op::V_PK_SUB_U16 => (Binary::Subtract, false),
        op::V_SUBREV_F32 | op::V_SUBREV_F16 | op::V_SUBREV_NC_U32 => (Binary::Subtract, true),
        op::V_MUL_F32
        | op::V_MUL_F16
        | op::V_MUL_F64
        | op::V_PK_MUL_F16
        | op::V_MUL_I32_I24
        | op::V_MUL_U32_U24
        | op::V_MUL_LO_U32
        | op::V_MUL_LO_U16
        | op::V_PK_MUL_LO_U16 => (Binary::Multiply, false),
        op::V_MIN_F32 | op::V_MIN_F16 | op::V_MIN_F64 | op::V_PK_MIN_F16 => {
            (Binary::Minimum, false)
        }
        op::V_MAX_F32 | op::V_MAX_F16 | op::V_MAX_F64 | op::V_PK_MAX_F16 => {
            (Binary::Maximum, false)
        }
        op::V_MIN_I32 | op::V_MIN_I16 | op::V_PK_MIN_I16 => (Binary::SignedMinimum, false),
        op::V_MAX_I32 | op::V_MAX_I16 | op::V_PK_MAX_I16 => (Binary::SignedMaximum, false),
        op::V_MIN_U32 | op::V_MIN_U16 | op::V_PK_MIN_U16 => (Binary::UnsignedMinimum, false),
        op::V_MAX_U32 | op::V_MAX_U16 | op::V_PK_MAX_U16 => (Binary::UnsignedMaximum, false),
        op::V_AND_B32 => (Binary::And, false),
        op::V_OR_B32 => (Binary::Or, false),
        op::V_XOR_B32 => (Binary::Xor, false),
        op::V_LSHLREV_B32 | op::V_LSHLREV_B64 | op::V_LSHLREV_B16 | op::V_PK_LSHLREV_B16 => {
            (Binary::ShiftLeft, true)
        }
        op::V_LSHRREV_B32 | op::V_LSHRREV_B64 | op::V_LSHRREV_B16 | op::V_PK_LSHRREV_B16 => {
            (Binary::ShiftRight, true)
        }
        op::V_ASHRREV_I32 | op::V_ASHRREV_I64 | op::V_ASHRREV_I16 | op::V_PK_ASHRREV_I16 => {
            (Binary::SignedShiftRight, true)
        }
        _ => return None,
    })
}

fn extremes(opcode: Opcode) -> Option<(Binary, Binary)> {
    let name = opcode.name();
    if !name.starts_with("V_MIN3") && !name.starts_with("V_MAX3") && !name.starts_with("V_MED3") {
        return None;
    }
    let (minimum, maximum) = match name.as_bytes()[7] {
        b'F' => (Binary::Minimum, Binary::Maximum),
        b'I' => (Binary::SignedMinimum, Binary::SignedMaximum),
        _ => (Binary::UnsignedMinimum, Binary::UnsignedMaximum),
    };
    Some((minimum, maximum))
}

const fn is_shift(operation: Binary) -> bool {
    matches!(
        operation,
        Binary::ShiftLeft | Binary::ShiftRight | Binary::SignedShiftRight
    )
}

enum Relation<T> {
    Always(bool),
    Compare(T),
}

const fn float_relation(index: u16) -> Relation<FloatComparison> {
    use FloatComparison::{
        Ordered, OrderedEqual, OrderedGreater, OrderedGreaterEqual, OrderedLess, OrderedLessEqual,
        OrderedNotEqual, Unordered, UnorderedEqual, UnorderedGreater, UnorderedGreaterEqual,
        UnorderedLess, UnorderedLessEqual, UnorderedNotEqual,
    };
    Relation::Compare(match index {
        1 => OrderedLess,
        2 => OrderedEqual,
        3 => OrderedLessEqual,
        4 => OrderedGreater,
        5 => OrderedNotEqual,
        6 => OrderedGreaterEqual,
        7 => Ordered,
        8 => Unordered,
        9 => UnorderedLess,
        10 => UnorderedEqual,
        11 => UnorderedLessEqual,
        12 => UnorderedGreater,
        13 => UnorderedNotEqual,
        14 => UnorderedGreaterEqual,
        _ => return Relation::Always(index == 15),
    })
}

const fn integer_relation(index: u16, signed: bool) -> Relation<IntegerComparison> {
    use IntegerComparison::{
        Equal, NotEqual, SignedGreater, SignedGreaterEqual, SignedLess, SignedLessEqual,
        UnsignedGreater, UnsignedGreaterEqual, UnsignedLess, UnsignedLessEqual,
    };
    Relation::Compare(match (index, signed) {
        (1, true) => SignedLess,
        (1, false) => UnsignedLess,
        (2, _) => Equal,
        (3, true) => SignedLessEqual,
        (3, false) => UnsignedLessEqual,
        (4, true) => SignedGreater,
        (4, false) => UnsignedGreater,
        (5, _) => NotEqual,
        (6, true) => SignedGreaterEqual,
        (6, false) => UnsignedGreaterEqual,
        _ => return Relation::Always(index == 7),
    })
}

impl Lowerer<'_> {
    pub(super) fn vector_operation(&mut self, instruction: &Instruction) -> Built<()> {
        let opcode = instruction.opcode;
        if opcode.encoding == Encoding::Vopc {
            return self.compare(instruction);
        }
        if instruction.destinations.len() == 2 {
            return self.vector_pair(instruction);
        }
        if instruction
            .destinations
            .first()
            .is_some_and(|operand| operand.ty.lanes == 2 && operand.ty.bits == 16)
        {
            return self.vector_packed(instruction);
        }
        let float = instruction
            .destinations
            .first()
            .is_some_and(|operand| operand.ty.kind == Kind::Float);
        if instruction.output.clamp && !float {
            return self.saturated(instruction);
        }
        match opcode {
            op::V_READFIRSTLANE_B32 => {
                let value = self.raw(instruction, 0, 0)?;
                let value = self.first_lane(value)?;
                self.set_scalar(instruction.destinations[0].value, &[Content::word(value)])
            }
            op::V_READLANE_B32 => {
                let Register::Vector(register) = instruction.sources[0].value else {
                    return Self::unsupported(instruction);
                };
                let value = self.merged(register)?;
                let lane = self.lane_operand(instruction)?;
                self.observed = true;
                let value = self.e.value(Operation::ReadLane { value, lane })?;
                self.set_scalar(instruction.destinations[0].value, &[Content::word(value)])
            }
            op::V_WRITELANE_B32 => self.write_lane(instruction),
            op::V_INTERP_P1LL_F16 | op::V_INTERP_P1LV_F16 | op::V_INTERP_P2_F16 => {
                self.interpolate(instruction)
            }
            _ => {
                let value = match instruction.sources.len() {
                    1 => self.vector_unary(instruction)?,
                    2 => self.vector_binary(instruction)?,
                    3 => self.vector_ternary(instruction)?,
                    _ => return Self::unsupported(instruction),
                };
                self.finish(instruction, value)
            }
        }
    }

    fn lane_operand(&mut self, instruction: &Instruction) -> Built {
        let lane = self.word(&instruction.sources[1], 0)?;
        let last = self.program.wave().lanes() - 1;
        self.e.with(Binary::And, lane, last.into())
    }

    pub(super) fn first_lane(&mut self, value: Value) -> Built {
        if self.e.known(value).is_some() {
            return Ok(value);
        }
        let exec = self.exec();
        if self.e.is(exec, true) {
            return self.e.value(Operation::ReadFirstLane(value));
        }
        let words: [Value; 4] = self.e.values(Operation::Ballot(exec))?;
        let mut lane = self.e.word(0);
        for (index, &word) in words.iter().enumerate().rev() {
            let first = self.e.unary(Unary::TrailingZeros, word)?;
            let first = self.e.with(Binary::Add, first, index as u64 * 32)?;
            let set = self.e.nonzero(word)?;
            lane = self.e.select(set, first, lane)?;
        }
        self.e.value(Operation::ReadLane { value, lane })
    }

    fn write_lane(&mut self, instruction: &Instruction) -> Built<()> {
        let Register::Vector(register) = instruction.destinations[0].value else {
            return Self::unsupported(instruction);
        };
        let value = self.word(&instruction.sources[0], 0)?;
        let target = self.lane_operand(instruction)?;
        let lane = self.lane()?;
        let old = self.merged(register)?;
        let here = self.e.integers(IntegerComparison::Equal, lane, target)?;
        let merged = self.e.select(here, value, old)?;
        self.values[VECTORS + usize::from(register)] = Some(merged);
        self.fresh[usize::from(register)] = None;
        Ok(())
    }

    fn compare(&mut self, instruction: &Instruction) -> Built<()> {
        let code = instruction.opcode.code;
        let ty = instruction.sources[0].ty;
        let classifies = instruction.sources[1].ty.kind != ty.kind;
        let a = self.source(instruction, 0)?;
        let b = self.source(instruction, 1)?;
        let value = if classifies {
            self.classify(a, b)?
        } else if ty.kind == Kind::Float {
            let index = if ty.bits == 16 {
                code & 7 | (code & 0x20) >> 2
            } else {
                code & 15
            };
            match float_relation(index) {
                Relation::Always(value) => self.e.bit(value),
                Relation::Compare(comparison) => self.e.floats(comparison, a, b)?,
            }
        } else {
            match integer_relation(code & 7, ty.kind == Kind::Signed) {
                Relation::Always(value) => self.e.bit(value),
                Relation::Compare(comparison) => self.e.integers(comparison, a, b)?,
            }
        };
        let exec = self.exec();
        let value = self.e.and(value, exec)?;
        self.set_mask(instruction.destinations[0].value, value)
    }

    fn classify(&mut self, value: Value, classes: Value) -> Built {
        let (word, rest, mantissa, exponent) = match self.e.ty(value)? {
            Type::F16 => {
                let half = self.e.cast(value, Type::I16)?;
                let word = self.e.extend(half, Type::I32, false)?;
                (self.e.with(Binary::ShiftLeft, word, 16)?, None, 10, 5)
            }
            Type::F64 => {
                let [low, high] = self.e.split_double(value)?;
                (high, Some(low), 20, 11)
            }
            _ => (self.e.cast(value, Type::I32)?, None, 23, 8),
        };
        let at = 31 - exponent;
        let field = self.e.field(word, at, exponent, false)?;
        let mut fraction = self.e.field(word, at - mantissa, mantissa, false)?;
        let quiet = self.e.field(word, at - 1, 1, false)?;
        if let Some(rest) = rest {
            fraction = self.e.or(fraction, rest)?;
        }
        let negative = self.e.against(IntegerComparison::SignedLess, word, 0)?;
        let special = self
            .e
            .against(IntegerComparison::Equal, field, (1 << exponent) - 1)?;
        let empty = self.e.against(IntegerComparison::Equal, field, 0)?;
        let zero = self.e.against(IntegerComparison::Equal, fraction, 0)?;
        let signed = |lowerer: &mut Self, minus: u32, plus: u32| {
            let minus = lowerer.e.word(1 << minus);
            let plus = lowerer.e.word(1 << plus);
            lowerer.e.select(negative, minus, plus)
        };
        let infinite = signed(self, 2, 9)?;
        let normal = signed(self, 3, 8)?;
        let small = signed(self, 4, 7)?;
        let nothing = signed(self, 5, 6)?;
        let quiet = self.e.with(Binary::Add, quiet, 1)?;
        let special_class = self.e.select(zero, infinite, quiet)?;
        let empty_class = self.e.select(zero, nothing, small)?;
        let class = self.e.select(empty, empty_class, normal)?;
        let class = self.e.select(special, special_class, class)?;
        let found = self.e.and(class, classes)?;
        self.e.nonzero(found)
    }

    fn accumulator(&mut self, instruction: &Instruction) -> Built {
        let destination = instruction.destinations[0];
        let word = self.word(&destination, 0)?;
        match host(destination.ty) {
            Type::F16 => {
                let half = self.e.half(word, false)?;
                self.e.cast(half, Type::F16)
            }
            ty => self.e.cast(word, ty),
        }
    }

    pub(super) fn reciprocal(&mut self, value: Value) -> Built {
        let ty = self.e.ty(value)?;
        let one = self.e.number(ty, 1.0);
        self.e.binary(Binary::Divide, one, value)
    }

    fn vector_unary(&mut self, instruction: &Instruction) -> Built {
        let a = self.source(instruction, 0)?;
        let opcode = instruction.opcode;
        if let Some(operation) = float_unary(opcode) {
            return self.e.unary(operation, a);
        }
        match opcode {
            op::V_MOV_B32 => Ok(a),
            op::V_NOT_B32 => self.e.not(a),
            op::V_BFREV_B32 => self.e.unary(Unary::ReverseBits, a),
            op::V_FFBH_U32 => self.e.unary(Unary::LeadingZeros, a),
            op::V_FFBL_B32 => self.e.unary(Unary::TrailingZeros, a),
            op::V_FFBH_I32 => self.e.unary(Unary::LeadingSignBits, a),
            op::V_RCP_F32 | op::V_RCP_IFLAG_F32 | op::V_RCP_F16 | op::V_RCP_F64 => {
                self.reciprocal(a)
            }
            op::V_SIN_F32 | op::V_COS_F32 | op::V_SIN_F16 | op::V_COS_F16 => {
                let ty = self.e.ty(a)?;
                let turn = self.e.number(ty, std::f64::consts::TAU);
                let angle = self.e.multiply(a, turn)?;
                let sine = matches!(opcode, op::V_SIN_F32 | op::V_SIN_F16);
                self.e
                    .unary(if sine { Unary::Sine } else { Unary::Cosine }, angle)
            }
            op::V_CVT_F32_I32 | op::V_CVT_F64_I32 | op::V_CVT_F16_I16 => {
                let ty = host(instruction.destinations[0].ty);
                self.e.convert(Conversion::SignedToFloat, a, ty)
            }
            op::V_CVT_F32_U32 | op::V_CVT_F64_U32 | op::V_CVT_F16_U16 => {
                let ty = host(instruction.destinations[0].ty);
                self.e.convert(Conversion::UnsignedToFloat, a, ty)
            }
            op::V_CVT_F16_F32 => self.e.convert(Conversion::FloatTruncate, a, Type::F16),
            op::V_CVT_F32_F64 => self.e.convert(Conversion::FloatTruncate, a, Type::F32),
            op::V_CVT_F32_F16 => self.e.convert(Conversion::FloatExtend, a, Type::F32),
            op::V_CVT_F64_F32 => self.e.convert(Conversion::FloatExtend, a, Type::F64),
            op::V_CVT_I32_F32 | op::V_CVT_I32_F64 => self.integer_of(a, true, 32),
            op::V_CVT_U32_F32 | op::V_CVT_U32_F64 => self.integer_of(a, false, 32),
            op::V_CVT_I16_F16 | op::V_CVT_U16_F16 => {
                let wide = self.e.convert(Conversion::FloatExtend, a, Type::F32)?;
                let word = self.integer_of(wide, opcode == op::V_CVT_I16_F16, 16)?;
                self.e.truncate(word, Type::I16)
            }
            op::V_CVT_FLR_I32_F32 => {
                let floor = self.e.unary(Unary::RoundDown, a)?;
                self.integer_of(floor, true, 32)
            }
            op::V_CVT_RPI_I32_F32 => {
                let half = self.e.float(0.5);
                let raised = self.e.add(a, half)?;
                let floor = self.e.unary(Unary::RoundDown, raised)?;
                self.integer_of(floor, true, 32)
            }
            op::V_CVT_OFF_F32_I4 => {
                let field = self.e.field(a, 0, 4, true)?;
                let value = self
                    .e
                    .convert(Conversion::SignedToFloat, field, Type::F32)?;
                let scale = self.e.float(1.0 / 16.0);
                self.e.multiply(value, scale)
            }
            op::V_CVT_F32_UBYTE0
            | op::V_CVT_F32_UBYTE1
            | op::V_CVT_F32_UBYTE2
            | op::V_CVT_F32_UBYTE3 => {
                let at = u32::from(opcode.code - op::V_CVT_F32_UBYTE0.code) * 8;
                let field = self.e.field(a, at, 8, false)?;
                self.e
                    .convert(Conversion::UnsignedToFloat, field, Type::F32)
            }
            op::V_FREXP_EXP_I32_F32 | op::V_FREXP_MANT_F32 => {
                self.split_exponent(a, opcode == op::V_FREXP_MANT_F32)
            }
            _ => Self::unsupported(instruction),
        }
    }

    fn split_exponent(&mut self, value: Value, mantissa: bool) -> Built {
        let bits = self.e.cast(value, Type::I32)?;
        let magnitude = self.e.with(Binary::And, bits, !F32_SIGN)?;
        let smallest = self.e.word(0x0080_0000);
        let small = self
            .e
            .integers(IntegerComparison::UnsignedLess, magnitude, smallest)?;
        let raise = self.e.float(16_777_216.0);
        let raised = self.e.multiply(value, raise)?;
        let raised = self.e.cast(raised, Type::I32)?;
        let scaled = self.e.select(small, raised, bits)?;
        let zero = self.e.against(IntegerComparison::Equal, magnitude, 0)?;
        let special = self.e.against(
            IntegerComparison::UnsignedGreaterEqual,
            magnitude,
            0x7f80_0000,
        )?;
        let unchanged = self.e.or(zero, special)?;
        if mantissa {
            let kept = self.e.with(Binary::And, scaled, F32_MANTISSA | F32_SIGN)?;
            let half = self.e.with(Binary::Or, kept, 0x3f00_0000)?;
            let result = self.e.select(unchanged, bits, half)?;
            return self.e.cast(result, Type::F32);
        }
        let exponent = self.e.field(scaled, 23, 8, false)?;
        let low = self.e.word(126 + 24);
        let high = self.e.word(126);
        let bias = self.e.select(small, low, high)?;
        let exponent = self.e.subtract(exponent, bias)?;
        let none = self.e.word(0);
        self.e.select(unchanged, none, exponent)
    }

    pub(super) fn integer_of(&mut self, value: Value, signed: bool, bits: u32) -> Built {
        let ty = self.e.ty(value)?;
        let (low, limit) = if signed {
            (
                -(2.0_f64.powi(bits as i32 - 1)),
                2.0_f64.powi(bits as i32 - 1),
            )
        } else {
            (0.0, 2.0_f64.powi(bits as i32))
        };
        let exact = ty == Type::F64 || bits < 24;
        let highest = if exact {
            limit - 1.0
        } else {
            limit - limit / 16_777_216.0
        };
        let low = self.e.number(ty, low);
        let high = self.e.number(ty, highest);
        let clamped = self.e.binary(Binary::Maximum, value, low)?;
        let clamped = self.e.binary(Binary::Minimum, clamped, high)?;
        let conversion = if signed {
            Conversion::FloatToSigned
        } else {
            Conversion::FloatToUnsigned
        };
        let mut result = self.e.convert(conversion, clamped, Type::I32)?;
        if !exact {
            let limit = self.e.number(ty, limit);
            let over = self
                .e
                .floats(FloatComparison::OrderedGreaterEqual, value, limit)?;
            let largest = self.e.word(if signed { i32::MAX as u32 } else { u32::MAX });
            result = self.e.select(over, largest, result)?;
        }
        if signed {
            let unordered = self.e.floats(FloatComparison::Unordered, value, value)?;
            let zero = self.e.word(0);
            result = self.e.select(unordered, zero, result)?;
        }
        Ok(result)
    }

    fn vector_binary(&mut self, instruction: &Instruction) -> Built {
        let opcode = instruction.opcode;
        let a = self.source(instruction, 0)?;
        let b = self.source(instruction, 1)?;
        if let Some((operation, reversed)) = binary(opcode) {
            let (a, b) = if reversed { (b, a) } else { (a, b) };
            return if is_shift(operation) && self.e.ty(a)? != self.e.ty(b)? {
                self.wide_shift(operation, a, b)
            } else {
                self.e.binary(operation, a, b)
            };
        }
        match opcode {
            op::V_XNOR_B32 => {
                let value = self.e.xor(a, b)?;
                self.e.not(value)
            }
            op::V_MUL_HI_U32 | op::V_MUL_HI_U32_U24 => {
                self.product(false, a, b).map(|[high, _]| high)
            }
            op::V_MUL_HI_I32 | op::V_MUL_HI_I32_I24 => {
                self.product(true, a, b).map(|[high, _]| high)
            }
            op::V_MUL_LEGACY_F32 => self.legacy_product(a, b, None),
            op::V_FMAC_LEGACY_F32 => {
                let c = self.accumulator(instruction)?;
                self.legacy_product(a, b, Some(c))
            }
            op::V_FMAC_F32 | op::V_FMAC_F16 => {
                let c = self.accumulator(instruction)?;
                self.e.fused(a, b, c)
            }
            op::V_LDEXP_F32 => self.scale_exponent(a, b),
            op::V_LDEXP_F16 => {
                let wide = self.e.convert(Conversion::FloatExtend, a, Type::F32)?;
                let exponent = self.e.extend(b, Type::I32, true)?;
                let value = self.scale_exponent(wide, exponent)?;
                self.e.convert(Conversion::FloatTruncate, value, Type::F16)
            }
            op::V_BFM_B32 => self.bit_mask(a, b),
            op::V_BCNT_U32_B32 => {
                let count = self.e.unary(Unary::CountBits, a)?;
                self.e.add(count, b)
            }
            op::V_MBCNT_LO_U32_B32 | op::V_MBCNT_HI_U32_B32 => {
                let below = self.lanes_below(opcode == op::V_MBCNT_HI_U32_B32)?;
                let bits = self.e.and(a, below)?;
                let count = self.e.unary(Unary::CountBits, bits)?;
                self.e.add(count, b)
            }
            _ => Self::unsupported(instruction),
        }
    }

    fn lanes_below(&mut self, high: bool) -> Built {
        let lane = self.lane()?;
        let one = self.e.word(1);
        let bit = self.e.binary(Binary::ShiftLeft, one, lane)?;
        let partial = self.e.with(Binary::Subtract, bit, 1)?;
        let lower = self.e.against(IntegerComparison::UnsignedLess, lane, 32)?;
        if high {
            let none = self.e.word(0);
            self.e.select(lower, none, partial)
        } else {
            let all = self.e.word(u32::MAX);
            self.e.select(lower, partial, all)
        }
    }

    fn legacy_product(&mut self, a: Value, b: Value, c: Option<Value>) -> Built {
        let zero = self.e.float(0.0);
        let first = self.e.floats(FloatComparison::OrderedEqual, a, zero)?;
        let second = self.e.floats(FloatComparison::OrderedEqual, b, zero)?;
        let none = self.e.or(first, second)?;
        match c {
            Some(c) => {
                let value = self.e.fused(a, b, c)?;
                let kept = self.e.add(c, zero)?;
                self.e.select(none, kept, value)
            }
            None => {
                let value = self.e.multiply(a, b)?;
                self.e.select(none, zero, value)
            }
        }
    }

    fn scale_exponent(&mut self, value: Value, exponent: Value) -> Built {
        let mut result = value;
        let mut left = exponent;
        for _ in 0..3 {
            let low = self.e.word(-126_i32 as u32);
            let high = self.e.word(127);
            let part = self.e.binary(Binary::SignedMaximum, left, low)?;
            let part = self.e.binary(Binary::SignedMinimum, part, high)?;
            left = self.e.subtract(left, part)?;
            let biased = self.e.with(Binary::Add, part, 127)?;
            let bits = self.e.with(Binary::ShiftLeft, biased, 23)?;
            let factor = self.e.cast(bits, Type::F32)?;
            result = self.e.multiply(result, factor)?;
        }
        Ok(result)
    }

    fn vector_ternary(&mut self, instruction: &Instruction) -> Built {
        let opcode = instruction.opcode;
        if opcode == op::V_CNDMASK_B32 {
            let no = self.source(instruction, 0)?;
            let yes = self.source(instruction, 1)?;
            let condition = self.active_mask(&instruction.sources[2])?;
            return self.e.select(condition, yes, no);
        }
        let a = self.source(instruction, 0)?;
        let b = self.source(instruction, 1)?;
        let c = self.source(instruction, 2)?;
        if let Some((minimum, maximum)) = extremes(opcode) {
            return self.extreme(opcode, (minimum, maximum), [a, b, c]);
        }
        match opcode {
            op::V_FMA_F32
            | op::V_FMA_F16
            | op::V_FMA_F64
            | op::V_FMAMK_F32
            | op::V_FMAAK_F32
            | op::V_FMAMK_F16
            | op::V_FMAAK_F16
            | op::V_DIV_FMAS_F32
            | op::V_DIV_FMAS_F64 => self.e.fused(a, b, c),
            op::V_FMA_LEGACY_F32 => self.legacy_product(a, b, Some(c)),
            op::V_DIV_FIXUP_F32 | op::V_DIV_FIXUP_F16 | op::V_DIV_FIXUP_F64 => {
                self.e.binary(Binary::Divide, c, b)
            }
            op::V_MAD_I32_I24 | op::V_MAD_U32_U24 | op::V_MAD_U16 | op::V_MAD_I16 => {
                let value = self.e.multiply(a, b)?;
                self.e.add(value, c)
            }
            op::V_MAD_U32_U16 | op::V_MAD_I32_I16 => {
                let signed = opcode == op::V_MAD_I32_I16;
                let a = self.e.extend(a, Type::I32, signed)?;
                let b = self.e.extend(b, Type::I32, signed)?;
                let value = self.e.multiply(a, b)?;
                self.e.add(value, c)
            }
            op::V_BFE_U32 | op::V_BFE_I32 => self.field_of(a, b, c, opcode == op::V_BFE_I32),
            op::V_BFI_B32 => {
                let chosen = self.e.and(a, b)?;
                let rest = self.e.not(a)?;
                let rest = self.e.and(rest, c)?;
                self.e.or(chosen, rest)
            }
            op::V_ALIGNBIT_B32 | op::V_ALIGNBYTE_B32 => {
                let amount = if opcode == op::V_ALIGNBIT_B32 {
                    self.e.with(Binary::And, c, 31)?
                } else {
                    let bytes = self.e.with(Binary::And, c, 3)?;
                    self.e.with(Binary::ShiftLeft, bytes, 3)?
                };
                let pair = self.e.wide([b, a])?;
                let shifted = self.wide_shift(Binary::ShiftRight, pair, amount)?;
                self.e.truncate(shifted, Type::I32)
            }
            op::V_XOR3_B32 => {
                let value = self.e.xor(a, b)?;
                self.e.xor(value, c)
            }
            op::V_OR3_B32 => {
                let value = self.e.or(a, b)?;
                self.e.or(value, c)
            }
            op::V_AND_OR_B32 => {
                let value = self.e.and(a, b)?;
                self.e.or(value, c)
            }
            op::V_ADD3_U32 => {
                let value = self.e.add(a, b)?;
                self.e.add(value, c)
            }
            op::V_XAD_U32 => {
                let value = self.e.xor(a, b)?;
                self.e.add(value, c)
            }
            op::V_LSHL_ADD_U32 => {
                let value = self.e.binary(Binary::ShiftLeft, a, b)?;
                self.e.add(value, c)
            }
            op::V_LSHL_OR_B32 => {
                let value = self.e.binary(Binary::ShiftLeft, a, b)?;
                self.e.or(value, c)
            }
            op::V_ADD_LSHL_U32 => {
                let value = self.e.add(a, b)?;
                self.e.binary(Binary::ShiftLeft, value, c)
            }
            op::V_SAD_U32 => {
                let high = self.e.binary(Binary::UnsignedMaximum, a, b)?;
                let low = self.e.binary(Binary::UnsignedMinimum, a, b)?;
                let difference = self.e.subtract(high, low)?;
                self.e.add(difference, c)
            }
            op::V_CVT_PK_U8_F32 => {
                let value = self.integer_of(a, false, 8)?;
                let index = self.e.with(Binary::And, b, 3)?;
                let offset = self.e.with(Binary::ShiftLeft, index, 3)?;
                let width = self.e.word(8);
                self.e.value(Operation::InsertBits {
                    width,
                    offset,
                    value,
                    base: c,
                })
            }
            op::V_PERM_B32 => self.permute_bytes(instruction, [a, b], c),
            op::V_CUBEID_F32 | op::V_CUBESC_F32 | op::V_CUBETC_F32 | op::V_CUBEMA_F32 => {
                self.cube(opcode, [a, b, c])
            }
            op::V_FMA_MIX_F32 | op::V_FMA_MIXLO_F16 | op::V_FMA_MIXHI_F16 => {
                let mut values = [a, b, c];
                for value in &mut values {
                    *value = self.e.convert(Conversion::FloatExtend, *value, Type::F32)?;
                }
                let [a, b, c] = values;
                let value = self.e.fused(a, b, c)?;
                if opcode == op::V_FMA_MIX_F32 {
                    Ok(value)
                } else {
                    self.e.convert(Conversion::FloatTruncate, value, Type::F16)
                }
            }
            _ => Self::unsupported(instruction),
        }
    }

    fn extreme(
        &mut self,
        opcode: Opcode,
        (minimum, maximum): (Binary, Binary),
        [a, b, c]: [Value; 3],
    ) -> Built {
        let name = opcode.name();
        if name.starts_with("V_MIN3") || name.starts_with("V_MAX3") {
            let operation = if name.starts_with("V_MIN3") {
                minimum
            } else {
                maximum
            };
            let value = self.e.binary(operation, a, b)?;
            return self.e.binary(operation, value, c);
        }
        let low = self.e.binary(minimum, a, b)?;
        let high = self.e.binary(maximum, a, b)?;
        let upper = self.e.binary(minimum, high, c)?;
        let median = self.e.binary(maximum, low, upper)?;
        if minimum != Binary::Minimum {
            return Ok(median);
        }
        let mut unordered = self.e.bit(false);
        for value in [a, b, c] {
            if self.e.known(value).is_none() {
                let test = self.e.floats(FloatComparison::Unordered, value, value)?;
                unordered = self.e.or(unordered, test)?;
            }
        }
        let least = self.e.binary(minimum, low, c)?;
        self.e.select(unordered, least, median)
    }

    fn permute_bytes(
        &mut self,
        instruction: &Instruction,
        [high, low]: [Value; 2],
        control: Value,
    ) -> Built {
        let Some(control) = self.e.known(control) else {
            return Self::unsupported(instruction);
        };
        let mut result = self.e.word(0);
        for byte in 0..4 {
            let selector = (control >> (byte * 8)) as u32 & 0xff;
            let word = if selector & 7 < 4 { low } else { high };
            let bits = match selector {
                0..=7 => self.e.field(word, selector % 4 * 8, 8, false)?,
                8..=11 => {
                    let word = if selector < 10 { low } else { high };
                    let at = if selector.is_multiple_of(2) { 15 } else { 31 };
                    let sign = self.e.field(word, at, 1, true)?;
                    self.e.with(Binary::And, sign, 0xff)?
                }
                12 => self.e.word(0),
                _ => self.e.word(0xff),
            };
            let placed = self.e.with(Binary::ShiftLeft, bits, byte * 8)?;
            result = self.e.or(result, placed)?;
        }
        Ok(result)
    }

    fn cube(&mut self, opcode: Opcode, [x, y, z]: [Value; 3]) -> Built {
        let zero = self.e.float(0.0);
        let mut magnitudes = [x, y, z];
        for value in &mut magnitudes {
            *value = self.e.unary(Unary::Absolute, *value)?;
        }
        let [ax, ay, az] = magnitudes;
        let at_least = FloatComparison::OrderedGreaterEqual;
        let over_x = self.e.floats(at_least, az, ax)?;
        let over_y = self.e.floats(at_least, az, ay)?;
        let z_major = self.e.and(over_x, over_y)?;
        let y_major = self.e.floats(at_least, ay, ax)?;
        let [on_x, on_y, on_z] = match opcode {
            op::V_CUBEMA_F32 => {
                let two = self.e.float(2.0);
                [
                    self.e.multiply(x, two)?,
                    self.e.multiply(y, two)?,
                    self.e.multiply(z, two)?,
                ]
            }
            op::V_CUBEID_F32 => {
                let mut faces = [x; 3];
                for (index, value) in [x, y, z].into_iter().enumerate() {
                    let negative = self.e.floats(FloatComparison::OrderedLess, value, zero)?;
                    let minus = self.e.float(index as f32 * 2.0 + 1.0);
                    let plus = self.e.float(index as f32 * 2.0);
                    faces[index] = self.e.select(negative, minus, plus)?;
                }
                faces
            }
            _ => {
                let signed = |lowerer: &mut Self, axis: Value, minus: Value, plus: Value| {
                    let negative = lowerer.e.floats(FloatComparison::OrderedLess, axis, zero)?;
                    lowerer.e.select(negative, minus, plus)
                };
                let minus_x = self.e.unary(Unary::Negate, x)?;
                let minus_y = self.e.unary(Unary::Negate, y)?;
                let minus_z = self.e.unary(Unary::Negate, z)?;
                if opcode == op::V_CUBESC_F32 {
                    [
                        signed(self, x, z, minus_z)?,
                        x,
                        signed(self, z, minus_x, x)?,
                    ]
                } else {
                    [minus_y, signed(self, y, minus_z, z)?, minus_y]
                }
            }
        };
        let value = self.e.select(y_major, on_y, on_x)?;
        self.e.select(z_major, on_z, value)
    }

    fn saturated(&mut self, instruction: &Instruction) -> Built<()> {
        let Some((operation @ (Binary::Add | Binary::Subtract), reversed)) =
            binary(instruction.opcode)
        else {
            return Err(ErrorKind::UnsupportedModifier);
        };
        let a = self.source(instruction, 0)?;
        let b = self.source(instruction, 1)?;
        let (a, b) = if reversed { (b, a) } else { (a, b) };
        let ty = self.e.ty(a)?;
        let value = self.e.binary(operation, a, b)?;
        let add = operation == Binary::Add;
        let result = if instruction.destinations[0].ty.kind == Kind::Signed {
            let first = self.e.xor(a, value)?;
            let other = if add { value } else { a };
            let second = self.e.xor(b, other)?;
            let both = self.e.and(first, second)?;
            let over = self.e.against(IntegerComparison::SignedLess, both, 0)?;
            let sign = self
                .e
                .with(Binary::SignedShiftRight, a, (ty.bits() - 1).into())?;
            let limit = self
                .e
                .with(Binary::Xor, sign, u64::MAX >> (65 - ty.bits()))?;
            self.e.select(over, limit, value)?
        } else {
            let wrapped = if add {
                self.e.integers(IntegerComparison::UnsignedLess, value, a)?
            } else {
                self.e.integers(IntegerComparison::UnsignedLess, a, b)?
            };
            let limit = self
                .e
                .builder()
                .constant(ty, if add { u64::MAX } else { 0 });
            self.e.select(wrapped, limit, value)?
        };
        self.store(instruction, 0, result)
    }

    fn vector_pair(&mut self, instruction: &Instruction) -> Built<()> {
        let opcode = instruction.opcode;
        if opcode == op::V_SWAP_B32 {
            let first = self.word(&instruction.sources[0], 0)?;
            let second = self.word(&instruction.sources[1], 0)?;
            let targets = [
                (instruction.destinations[0].value, first),
                (instruction.destinations[1].value, second),
            ];
            for (target, value) in targets {
                let Register::Vector(register) = target else {
                    return Self::unsupported(instruction);
                };
                self.set_vector(register, value)?;
            }
            return Ok(());
        }
        if instruction.traits.has(Traits::SWAP) {
            return Self::unsupported(instruction);
        }
        let a = self.source(instruction, 0)?;
        let (value, carry) = match opcode {
            op::V_DIV_SCALE_F32 | op::V_DIV_SCALE_F64 => (a, self.e.bit(false)),
            op::V_ADD_CO_U32 | op::V_ADD_CO_CI_U32 => {
                let b = self.source(instruction, 1)?;
                let carry = self.carry_input(instruction)?;
                self.add_carry(a, b, carry)?
            }
            op::V_SUB_CO_U32
            | op::V_SUB_CO_CI_U32
            | op::V_SUBREV_CO_U32
            | op::V_SUBREV_CO_CI_U32 => {
                let b = self.source(instruction, 1)?;
                let borrow = self.carry_input(instruction)?;
                if matches!(opcode, op::V_SUB_CO_U32 | op::V_SUB_CO_CI_U32) {
                    self.subtract_borrow(a, b, borrow)?
                } else {
                    self.subtract_borrow(b, a, borrow)?
                }
            }
            op::V_MAD_U64_U32 | op::V_MAD_I64_I32 => {
                let b = self.source(instruction, 1)?;
                let [low, high] = [
                    self.word(&instruction.sources[2], 0)?,
                    self.word(&instruction.sources[2], 1)?,
                ];
                let signed = opcode == op::V_MAD_I64_I32;
                let [product_high, product_low] = self.product(signed, a, b)?;
                let (low, carry) = self.add_carry(product_low, low, None)?;
                let (high, carry) = self.add_carry(product_high, high, Some(carry))?;
                (self.e.wide([low, high])?, carry)
            }
            _ => return Self::unsupported(instruction),
        };
        if instruction.output.clamp {
            return Err(ErrorKind::UnsupportedModifier);
        }
        let exec = self.exec();
        let carry = self.e.and(carry, exec)?;
        self.store(instruction, 0, value)?;
        self.set_mask(instruction.destinations[1].value, carry)
    }

    fn carry_input(&mut self, instruction: &Instruction) -> Built<Option<Value>> {
        match instruction.sources.get(2) {
            Some(operand) => self.active_mask(operand).map(Some),
            None => Ok(None),
        }
    }

    fn vector_packed(&mut self, instruction: &Instruction) -> Built<()> {
        let opcode = instruction.opcode;
        let float = instruction.destinations[0].ty.kind == Kind::Float;
        let halves = match opcode {
            op::V_PACK_B32_F16 => [self.source(instruction, 0)?, self.source(instruction, 1)?],
            op::V_CVT_PKRTZ_F16_F32 => {
                let a = self.source(instruction, 0)?;
                let b = self.source(instruction, 1)?;
                [self.truncate_half(a)?, self.truncate_half(b)?]
            }
            op::V_CVT_PKNORM_I16_F32
            | op::V_CVT_PKNORM_U16_F32
            | op::V_CVT_PKNORM_I16_F16
            | op::V_CVT_PKNORM_U16_F16 => {
                let signed = matches!(opcode, op::V_CVT_PKNORM_I16_F32 | op::V_CVT_PKNORM_I16_F16);
                let a = self.source(instruction, 0)?;
                let b = self.source(instruction, 1)?;
                [self.normalize(a, signed)?, self.normalize(b, signed)?]
            }
            op::V_CVT_PK_U16_U32 | op::V_CVT_PK_I16_I32 => {
                let a = self.source(instruction, 0)?;
                let b = self.source(instruction, 1)?;
                let signed = opcode == op::V_CVT_PK_I16_I32;
                [self.narrow(a, signed)?, self.narrow(b, signed)?]
            }
            _ => {
                if instruction.output.clamp && !float {
                    return Err(ErrorKind::UnsupportedModifier);
                }
                let mut sources = Vec::with_capacity(3);
                for index in 0..instruction.sources.len() {
                    sources.push(self.packed(instruction, index)?);
                }
                if opcode == op::V_PK_FMAC_F16 {
                    let word = self.word(&instruction.destinations[0], 0)?;
                    let low = self.e.half(word, false)?;
                    let high = self.e.half(word, true)?;
                    sources.push([self.e.cast(low, Type::F16)?, self.e.cast(high, Type::F16)?]);
                }
                let mut halves = sources[0];
                for (half, result) in halves.iter_mut().enumerate() {
                    let values: Vec<Value> = sources.iter().map(|source| source[half]).collect();
                    *result = self.packed_half(instruction, &values)?;
                }
                halves
            }
        };
        let mut results = halves;
        if instruction.output.clamp && float {
            for half in &mut results {
                *half = self.e.unary(Unary::Saturate, *half)?;
            }
        }
        let word = self.e.pack(results)?;
        self.store(instruction, 0, word)
    }

    fn packed_half(&mut self, instruction: &Instruction, values: &[Value]) -> Built {
        match (binary(instruction.opcode), values) {
            (Some((operation, false)), &[a, b]) => self.e.binary(operation, a, b),
            (Some((operation, true)), &[a, b]) => self.e.binary(operation, b, a),
            (None, &[a, b, c]) => match instruction.opcode {
                op::V_PK_FMA_F16 | op::V_PK_FMAC_F16 => self.e.fused(a, b, c),
                op::V_PK_MAD_I16 | op::V_PK_MAD_U16 => {
                    let value = self.e.multiply(a, b)?;
                    self.e.add(value, c)
                }
                _ => Self::unsupported(instruction),
            },
            _ => Self::unsupported(instruction),
        }
    }

    fn truncate_half(&mut self, value: Value) -> Built {
        let half = self
            .e
            .convert(Conversion::FloatTruncate, value, Type::F16)?;
        let back = self.e.convert(Conversion::FloatExtend, half, Type::F32)?;
        let found = self.e.unary(Unary::Absolute, back)?;
        let wanted = self.e.unary(Unary::Absolute, value)?;
        let over = self
            .e
            .floats(FloatComparison::OrderedGreater, found, wanted)?;
        let bits = self.e.cast(half, Type::I16)?;
        let lower = self.e.with(Binary::Subtract, bits, 1)?;
        self.e.select(over, lower, bits)
    }

    fn normalize(&mut self, value: Value, signed: bool) -> Built {
        let value = if self.e.ty(value)? == Type::F16 {
            self.e.convert(Conversion::FloatExtend, value, Type::F32)?
        } else {
            value
        };
        let low = self.e.float(if signed { -1.0 } else { 0.0 });
        let high = self.e.float(1.0);
        let clamped = self.e.binary(Binary::Maximum, value, low)?;
        let clamped = self.e.binary(Binary::Minimum, clamped, high)?;
        let factor = self.e.float(if signed { 32767.0 } else { 65535.0 });
        let scaled = self.e.multiply(clamped, factor)?;
        let rounded = self.e.unary(Unary::RoundEven, scaled)?;
        let mut word = self.integer_of(rounded, true, 32)?;
        if signed {
            let unordered = self.e.floats(FloatComparison::Unordered, value, value)?;
            let zero = self.e.word(0);
            word = self.e.select(unordered, zero, word)?;
        }
        self.e.truncate(word, Type::I16)
    }

    fn narrow(&mut self, value: Value, signed: bool) -> Built {
        let value = if signed {
            let low = self.e.word(i32::from(i16::MIN) as u32);
            let high = self.e.word(i16::MAX as u32);
            let value = self.e.binary(Binary::SignedMaximum, value, low)?;
            self.e.binary(Binary::SignedMinimum, value, high)?
        } else {
            let high = self.e.word(u16::MAX.into());
            self.e.binary(Binary::UnsignedMinimum, value, high)?
        };
        self.e.truncate(value, Type::I16)
    }
}
