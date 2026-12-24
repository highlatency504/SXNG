use super::emit::Built;
use super::forms::{Bitwise, Form, Logic, bitwise, exec};
use super::register::Content;
use super::{Lowerer, immediate};
use crate::error::ErrorKind;
use shader_compiler::shader::{
    Barrier, Binary, IntegerComparison, Operation, QuadDirection, Stage, Ternary, Type, Unary,
    Value,
};
use shader_ir::instruction::{Instruction, Operand, Value as Register, WaveSize};
use shader_ir::isa::{Kind, Traits, op};

const MODE_REGISTER: u8 = 1;
const MODE_ROUND_BITS: u8 = 4;
const MODE_DENORMAL_BITS: u8 = 4;
const ALLOCATE_GEOMETRY: u16 = 9;

pub(super) fn vcc(ty: shader_ir::Type) -> Vec<(Operand, u8)> {
    let operand = Operand {
        value: Register::Vcc,
        ty,
        role: Default::default(),
        modifiers: Default::default(),
    };
    (0..ty.registers()).map(|word| (operand, word)).collect()
}

fn comparison(opcode: shader_ir::Opcode) -> Option<IntegerComparison> {
    use IntegerComparison::{
        Equal, NotEqual, SignedGreater, SignedGreaterEqual, SignedLess, SignedLessEqual,
        UnsignedGreater, UnsignedGreaterEqual, UnsignedLess, UnsignedLessEqual,
    };
    Some(match opcode {
        op::S_CMP_EQ_I32
        | op::S_CMP_EQ_U32
        | op::S_CMP_EQ_U64
        | op::S_CMPK_EQ_I32
        | op::S_CMPK_EQ_U32 => Equal,
        op::S_CMP_LG_I32
        | op::S_CMP_LG_U32
        | op::S_CMP_LG_U64
        | op::S_CMPK_LG_I32
        | op::S_CMPK_LG_U32 => NotEqual,
        op::S_CMP_GT_I32 | op::S_CMPK_GT_I32 => SignedGreater,
        op::S_CMP_GE_I32 | op::S_CMPK_GE_I32 => SignedGreaterEqual,
        op::S_CMP_LT_I32 | op::S_CMPK_LT_I32 => SignedLess,
        op::S_CMP_LE_I32 | op::S_CMPK_LE_I32 => SignedLessEqual,
        op::S_CMP_GT_U32 | op::S_CMPK_GT_U32 => UnsignedGreater,
        op::S_CMP_GE_U32 | op::S_CMPK_GE_U32 => UnsignedGreaterEqual,
        op::S_CMP_LT_U32 | op::S_CMPK_LT_U32 => UnsignedLess,
        op::S_CMP_LE_U32 | op::S_CMPK_LE_U32 => UnsignedLessEqual,
        _ => return None,
    })
}

impl Lowerer<'_> {
    fn apply(&mut self, logic: Logic, a: Value, b: Value) -> Built {
        match logic {
            Logic::COPY => Ok(a),
            Logic::NOT => self.e.not(a),
            Logic::AND => self.e.and(a, b),
            Logic::OR => self.e.or(a, b),
            Logic::XOR => self.e.xor(a, b),
            Logic::AND_NOT => {
                let b = self.e.not(b)?;
                self.e.and(a, b)
            }
            Logic::OR_NOT => {
                let b = self.e.not(b)?;
                self.e.or(a, b)
            }
            Logic::NOT_AND => self.apply(Logic::AND_NOT, b, a),
            Logic::NOT_OR => self.apply(Logic::OR_NOT, b, a),
            Logic::NAND => {
                let value = self.e.and(a, b)?;
                self.e.not(value)
            }
            Logic::NOR => {
                let value = self.e.or(a, b)?;
                self.e.not(value)
            }
            _ => {
                let value = self.e.xor(a, b)?;
                self.e.not(value)
            }
        }
    }

    fn combine(&mut self, logic: Logic, a: Content, b: Content) -> Built<Content> {
        if logic == Logic::COPY {
            return Ok(a);
        }
        let form = logic.combine(a.form, b.form);
        let value = match form {
            Form::Splat { known: Some(_), .. } => None,
            _ if form.is_lane() => {
                let high = matches!(form, Form::High { .. });
                let a = self.as_lane(a, high)?;
                let b = self.as_lane(b, high)?;
                Some(self.apply(logic, a, b)?)
            }
            _ => {
                let a = self.as_word(a)?;
                let b = self.as_word(b)?;
                Some(self.apply(logic, a, b)?)
            }
        };
        Ok(Content { form, value })
    }

    pub(super) fn any_set(&mut self, contents: &[Content]) -> Built {
        let whole = match self.program.wave() {
            WaveSize::Wave32 => contents.len() == 1,
            WaveSize::Wave64 => contents.len() == 2 && contents[1].form.is_tied(),
        };
        if whole && (contents[0].form.is_lane() || contents[0].form == Form::Undefined) {
            let value = self.as_lane(contents[0], false)?;
            return match contents[0].form {
                Form::Low => self.e.any(value),
                Form::High { .. } => {
                    let word = self.as_word(contents[0])?;
                    self.e.nonzero(word)
                }
                _ => Ok(value),
            };
        }
        let mut any = self.e.bit(false);
        for &content in contents {
            let word = self.as_word(content)?;
            let set = self.e.nonzero(word)?;
            any = self.e.or(any, set)?;
        }
        Ok(any)
    }

    fn contents(&mut self, operand: &Operand) -> Built<Vec<Content>> {
        (0..operand.ty.registers())
            .map(|word| self.content(operand, word))
            .collect()
    }

    fn logical(&mut self, instruction: &Instruction, bitwise: Bitwise) -> Built<()> {
        let target = instruction.destinations[0].value;
        let first = self.contents(&instruction.sources[0])?;
        let pairs = |a: &[Content], b: &[Content]| -> Vec<(Content, Content)> {
            a.iter().copied().zip(b.iter().copied()).collect()
        };
        match bitwise {
            Bitwise::Plain(logic) => {
                let other = instruction
                    .sources
                    .get(1)
                    .unwrap_or(&instruction.sources[0]);
                let second = self.contents(other)?;
                let mut results = pairs(&first, &second)
                    .into_iter()
                    .map(|(a, b)| self.combine(logic, a, b))
                    .collect::<Built<Vec<_>>>()?;
                if matches!(instruction.opcode, op::S_WQM_B32 | op::S_WQM_B64) {
                    results = self.whole_quads(instruction)?;
                }
                if instruction.traits.has(Traits::SCC_OUT) {
                    let any = self.any_set(&results)?;
                    self.set_condition(any);
                }
                self.set_scalar(target, &results)
            }
            Bitwise::Choice => {
                let other = instruction
                    .sources
                    .get(1)
                    .unwrap_or(&instruction.destinations[0]);
                let second = self.contents(other)?;
                let condition = self.condition();
                let results = pairs(&first, &second)
                    .into_iter()
                    .map(|(a, b)| self.choose(condition, a, b))
                    .collect::<Built<Vec<_>>>()?;
                self.set_scalar(target, &results)
            }
            Bitwise::SaveMask(logic) | Bitwise::ReplaceMask(logic) => {
                let old = self.contents(&exec(instruction))?;
                let results = pairs(&first, &old)
                    .into_iter()
                    .map(|(a, b)| self.combine(logic, a, b))
                    .collect::<Built<Vec<_>>>()?;
                let any = self.any_set(&results)?;
                self.set_condition(any);
                if matches!(bitwise, Bitwise::SaveMask(_)) {
                    self.set_scalar(target, &old)?;
                } else {
                    self.set_scalar(target, &results)?;
                }
                self.set_scalar(Register::Exec, &results)
            }
        }
    }

    fn choose(&mut self, condition: Value, a: Content, b: Content) -> Built<Content> {
        let form = a.form.join(b.form);
        let yes = self.coerce(a, form)?;
        let no = self.coerce(b, form)?;
        let value = match (yes, no) {
            (Some(yes), Some(no)) => Some(self.e.select(condition, yes, no)?),
            _ => None,
        };
        Ok(Content { form, value })
    }

    fn whole_quads(&mut self, instruction: &Instruction) -> Built<Vec<Content>> {
        let operand = &instruction.sources[0];
        let lanes = u32::from(operand.ty.registers()) * 32;
        if lanes != self.program.wave().lanes() {
            return Self::unsupported(instruction);
        }
        let mask = self.mask(operand)?;
        let value = if self.e.known(mask).is_some() || self.environment.stage == Stage::Vertex {
            mask
        } else {
            let mut bits = self.flag(mask)?;
            for direction in [QuadDirection::Horizontal, QuadDirection::Vertical] {
                let other = self.e.value(Operation::SwapQuad(direction, bits))?;
                bits = self.e.or(bits, other)?;
            }
            self.e.nonzero(bits)?
        };
        let forms = [Form::Low, Form::High { tied: true }];
        Ok(forms[..usize::from(operand.ty.registers())]
            .iter()
            .map(|&form| Content {
                form,
                value: Some(value),
            })
            .collect())
    }

    fn put(&mut self, instruction: &Instruction, value: Value) -> Built<()> {
        let target = instruction.destinations[0].value;
        if self.e.ty(value)? == Type::I64 {
            let words = self.e.split(value)?.map(Content::word);
            self.set_scalar(target, &words)
        } else {
            self.set_scalar(target, &[Content::word(value)])
        }
    }

    fn put_nonzero(&mut self, instruction: &Instruction, value: Value) -> Built<()> {
        let condition = self.e.nonzero(value)?;
        self.set_condition(condition);
        self.put(instruction, value)
    }

    pub(super) fn wide_shift(&mut self, operation: Binary, value: Value, amount: Value) -> Built {
        let ty = self.e.ty(value)?;
        let amount = match ty {
            Type::I64 => self.e.extend(amount, ty, false)?,
            Type::I16 => self.e.truncate(amount, ty)?,
            _ => amount,
        };
        self.e.binary(operation, value, amount)
    }

    pub(super) fn bit_mask(&mut self, width: Value, offset: Value) -> Built {
        let one = self.e.word(1);
        let above = self.e.binary(Binary::ShiftLeft, one, width)?;
        let bits = self.e.with(Binary::Subtract, above, 1)?;
        self.e.binary(Binary::ShiftLeft, bits, offset)
    }

    pub(super) fn add_carry(
        &mut self,
        a: Value,
        b: Value,
        carry: Option<Value>,
    ) -> Built<(Value, Value)> {
        let [sum, over] = self.e.values(Operation::AddCarry([a, b]))?;
        let Some(carry) = carry else {
            return Ok((sum, over));
        };
        let carry = self.flag(carry)?;
        let [sum, again] = self.e.values(Operation::AddCarry([sum, carry]))?;
        Ok((sum, self.e.or(over, again)?))
    }

    pub(super) fn subtract_borrow(
        &mut self,
        a: Value,
        b: Value,
        borrow: Option<Value>,
    ) -> Built<(Value, Value)> {
        let [difference, under] = self.e.values(Operation::SubtractBorrow([a, b]))?;
        let Some(borrow) = borrow else {
            return Ok((difference, under));
        };
        let borrow = self.flag(borrow)?;
        let [difference, again] = self
            .e
            .values(Operation::SubtractBorrow([difference, borrow]))?;
        Ok((difference, self.e.or(under, again)?))
    }

    fn pointer_addition(&mut self, instruction: &Instruction) -> Built<bool> {
        let forms = [0, 1].map(|index| self.forms.operand(&instruction.sources[index], 0));
        let none = self.e.bit(false);
        let target = instruction.destinations[0].value;
        for (index, form) in forms.into_iter().enumerate() {
            match (instruction.opcode, form) {
                (op::S_ADD_U32, Form::PointerLow(_)) => {
                    let base = self.content(&instruction.sources[index], 0)?;
                    let offset = self.word(&instruction.sources[1 - index], 0)?;
                    let base = base.value.ok_or(ErrorKind::UnresolvedRegister)?;
                    let value = Some(self.e.add(base, offset)?);
                    self.set_condition(none);
                    self.set_scalar(target, &[Content { form, value }])?;
                    return Ok(true);
                }
                (op::S_ADDC_U32, Form::PointerHigh { .. }) => {
                    self.set_condition(none);
                    self.set_scalar(target, &[Content { form, value: None }])?;
                    return Ok(true);
                }
                _ => {}
            }
        }
        Ok(false)
    }

    fn overflow(&mut self, a: Value, b: Value, c: Value, d: Value) -> Built {
        let left = self.e.xor(a, b)?;
        let right = self.e.xor(c, d)?;
        let both = self.e.and(left, right)?;
        self.e.against(IntegerComparison::SignedLess, both, 0)
    }

    pub(super) fn leading_zeros(&mut self, words: [Value; 2]) -> Built {
        let [low, high] = words;
        let lower = self.e.unary(Unary::LeadingZeros, low)?;
        let lower = self.e.with(Binary::Add, lower, 32)?;
        let ones = self.e.word(u32::MAX);
        let set = self.e.nonzero(low)?;
        let lower = self.e.select(set, lower, ones)?;
        let upper = self.e.unary(Unary::LeadingZeros, high)?;
        let set = self.e.nonzero(high)?;
        self.e.select(set, upper, lower)
    }

    fn trailing_zeros(&mut self, words: [Value; 2]) -> Built {
        let [low, high] = words;
        let upper = self.e.unary(Unary::TrailingZeros, high)?;
        let upper = self.e.with(Binary::Add, upper, 32)?;
        let ones = self.e.word(u32::MAX);
        let set = self.e.nonzero(high)?;
        let upper = self.e.select(set, upper, ones)?;
        let lower = self.e.unary(Unary::TrailingZeros, low)?;
        let set = self.e.nonzero(low)?;
        self.e.select(set, lower, upper)
    }

    fn extract(&mut self, value: Value, control: Value, sign: bool) -> Built {
        let ty = self.e.ty(value)?;
        let bits = ty.bits();
        let offset = self.e.with(Binary::And, control, (bits - 1).into())?;
        let width = self.e.field(control, 16, 7, false)?;
        let zero = self.e.word(0);
        let limit = self.e.word(bits);
        let room = self.e.subtract(limit, offset)?;
        let whole = self
            .e
            .integers(IntegerComparison::UnsignedGreaterEqual, width, room)?;
        let left = self.e.subtract(room, width)?;
        let left = self.e.select(whole, zero, left)?;
        let kept = self.e.add(left, offset)?;
        let shift = if sign {
            Binary::SignedShiftRight
        } else {
            Binary::ShiftRight
        };
        let raised = self.wide_shift(Binary::ShiftLeft, value, left)?;
        let lowered = self.wide_shift(shift, raised, kept)?;
        let empty = self.e.against(IntegerComparison::Equal, width, 0)?;
        let none = self.e.with(Binary::And, value, 0)?;
        self.e.select(empty, none, lowered)
    }

    fn immediate_source(&mut self, instruction: &Instruction, index: usize) -> Built {
        let operand = &instruction.sources[index];
        match (operand.ty.bits, operand.constant()) {
            (16, Some(bits)) if operand.ty.kind == Kind::Signed => {
                Ok(self.e.word(bits as i16 as u32))
            }
            (16, Some(bits)) => Ok(self.e.word(bits as u32)),
            _ => self.source(instruction, index),
        }
    }

    fn two(&mut self, instruction: &Instruction) -> Built<[Value; 2]> {
        Ok([
            self.immediate_source(instruction, 0)?,
            self.immediate_source(instruction, 1)?,
        ])
    }

    fn words(&mut self, instruction: &Instruction, index: usize) -> Built<[Value; 2]> {
        let operand = &instruction.sources[index];
        Ok([self.word(operand, 0)?, self.word(operand, 1)?])
    }

    pub(super) fn scalar(&mut self, instruction: &Instruction) -> Built<()> {
        if let Some(form) = self.forms.strided(instruction) {
            if instruction.traits.has(Traits::SCC_OUT) {
                let none = self.e.bit(false);
                self.set_condition(none);
            }
            return self.set_scalar(
                instruction.destinations[0].value,
                &[Content { form, value: None }],
            );
        }
        if let Some(bitwise) = bitwise(instruction.opcode) {
            return self.logical(instruction, bitwise);
        }
        if let Some(comparison) = comparison(instruction.opcode) {
            let [a, b] = self.two(instruction)?;
            let condition = self.e.integers(comparison, a, b)?;
            self.set_condition(condition);
            return Ok(());
        }
        match instruction.sources.len() {
            _ if instruction.opcode == op::S_WAITCNT_VSCNT => self.program_control(instruction),
            0 => self.program_control(instruction),
            1 => self.scalar_unary(instruction),
            _ => self.scalar_binary(instruction),
        }
    }

    fn program_control(&mut self, instruction: &Instruction) -> Built<()> {
        match instruction.opcode {
            op::S_BARRIER => self.e.effect(Operation::Barrier(Barrier {
                synchronize_group: true,
                shared_memory: true,
                ..Barrier::default()
            })),
            op::S_WAITCNT_VSCNT => self.e.effect(Operation::Barrier(Barrier {
                global_resources: true,
                ..Barrier::default()
            })),
            op::S_GETPC_B64 => {
                let region = self
                    .environment
                    .program
                    .ok_or(ErrorKind::UnresolvedDescriptor)?;
                let next = instruction.offset + u32::from(instruction.size);
                let low = Content {
                    form: Form::PointerLow(region),
                    value: Some(self.e.word(next)),
                };
                let high = Content {
                    form: Form::PointerHigh { region, stride: 0 },
                    value: None,
                };
                self.set_scalar(instruction.destinations[0].value, &[low, high])
            }
            op::S_ROUND_MODE if immediate(instruction) & 0xf == 0 => Ok(()),
            op::S_SENDMSG
                if self.environment.stage == Stage::Vertex
                    && immediate(instruction) & 0xf == ALLOCATE_GEOMETRY =>
            {
                Ok(())
            }
            _ => Self::unsupported(instruction),
        }
    }

    fn scalar_unary(&mut self, instruction: &Instruction) -> Built<()> {
        let opcode = instruction.opcode;
        let bits = instruction.sources[0].ty.bits;
        match opcode {
            op::S_MOVK_I32 => {
                let value = self.immediate_source(instruction, 0)?;
                let word = self.e.known(value).unwrap_or(0) as u32;
                let content = Content {
                    form: Form::constant(word),
                    value: Some(value),
                };
                self.set_scalar(instruction.destinations[0].value, &[content])
            }
            op::S_CMOVK_I32 => {
                let value = self.immediate_source(instruction, 0)?;
                let word = self.e.known(value).unwrap_or(0) as u32;
                let old = self.content(&instruction.destinations[0], 0)?;
                let condition = self.condition();
                let new = Content {
                    form: Form::constant(word),
                    value: Some(value),
                };
                let content = self.choose(condition, new, old)?;
                self.set_scalar(instruction.destinations[0].value, &[content])
            }
            op::S_BREV_B32 => {
                let value = self.word(&instruction.sources[0], 0)?;
                let value = self.e.unary(Unary::ReverseBits, value)?;
                self.put(instruction, value)
            }
            op::S_BREV_B64 => {
                let [low, high] = self.words(instruction, 0)?;
                let low = self.e.unary(Unary::ReverseBits, low)?;
                let high = self.e.unary(Unary::ReverseBits, high)?;
                let target = instruction.destinations[0].value;
                self.set_scalar(target, &[high, low].map(Content::word))
            }
            op::S_BCNT0_I32_B32
            | op::S_BCNT0_I32_B64
            | op::S_BCNT1_I32_B32
            | op::S_BCNT1_I32_B64 => {
                let mut total = self.e.word(0);
                for word in 0..bits / 32 {
                    let value = self.word(&instruction.sources[0], word)?;
                    let count = self.e.unary(Unary::CountBits, value)?;
                    total = self.e.add(total, count)?;
                }
                if matches!(opcode, op::S_BCNT0_I32_B32 | op::S_BCNT0_I32_B64) {
                    let all = self.e.word(bits.into());
                    total = self.e.subtract(all, total)?;
                }
                self.put_nonzero(instruction, total)
            }
            op::S_FF0_I32_B32 | op::S_FF1_I32_B32 | op::S_FF0_I32_B64 | op::S_FF1_I32_B64 => {
                let inverted = matches!(opcode, op::S_FF0_I32_B32 | op::S_FF0_I32_B64);
                let low = self.word(&instruction.sources[0], 0)?;
                let low = if inverted { self.e.not(low)? } else { low };
                let value = if bits == 64 {
                    let high = self.word(&instruction.sources[0], 1)?;
                    let high = if inverted { self.e.not(high)? } else { high };
                    self.trailing_zeros([low, high])?
                } else {
                    self.e.unary(Unary::TrailingZeros, low)?
                };
                self.put(instruction, value)
            }
            op::S_FLBIT_I32_B32 | op::S_FLBIT_I32 => {
                let value = self.word(&instruction.sources[0], 0)?;
                let operation = if opcode == op::S_FLBIT_I32 {
                    Unary::LeadingSignBits
                } else {
                    Unary::LeadingZeros
                };
                let value = self.e.unary(operation, value)?;
                self.put(instruction, value)
            }
            op::S_FLBIT_I32_B64 | op::S_FLBIT_I32_I64 => {
                let [mut low, mut high] = self.words(instruction, 0)?;
                if opcode == op::S_FLBIT_I32_I64 {
                    let sign = self.e.with(Binary::SignedShiftRight, high, 31)?;
                    low = self.e.xor(low, sign)?;
                    high = self.e.xor(high, sign)?;
                }
                let value = self.leading_zeros([low, high])?;
                self.put(instruction, value)
            }
            op::S_SEXT_I32_I8 | op::S_SEXT_I32_I16 => {
                let word = self.word(&instruction.sources[0], 0)?;
                let value = self.e.field(word, 0, bits.into(), true)?;
                self.put(instruction, value)
            }
            op::S_BITSET0_B32 | op::S_BITSET1_B32 | op::S_BITSET0_B64 | op::S_BITSET1_B64 => {
                self.set_bit(instruction)
            }
            op::S_ABS_I32 => {
                let value = self.word(&instruction.sources[0], 0)?;
                let zero = self.e.word(0);
                let negative = self.e.subtract(zero, value)?;
                let value = self.e.binary(Binary::SignedMaximum, value, negative)?;
                self.put_nonzero(instruction, value)
            }
            _ => Self::unsupported(instruction),
        }
    }

    fn set_bit(&mut self, instruction: &Instruction) -> Built<()> {
        let destination = instruction.destinations[0];
        let index = self.word(&instruction.sources[0], 0)?;
        let one = self.e.word(1);
        let bit = self.e.binary(Binary::ShiftLeft, one, index)?;
        let clears = matches!(instruction.opcode, op::S_BITSET0_B32 | op::S_BITSET0_B64);
        let wide = destination.ty.registers() == 2;
        let mut words = Vec::with_capacity(2);
        for word in 0..destination.ty.registers() {
            let old = self.word(&destination, word)?;
            let new = if clears {
                let kept = self.e.not(bit)?;
                self.e.and(old, kept)?
            } else {
                self.e.or(old, bit)?
            };
            let value = if wide {
                let half = self.e.field(index, 5, 1, false)?;
                let here = self
                    .e
                    .against(IntegerComparison::Equal, half, word.into())?;
                self.e.select(here, new, old)?
            } else {
                new
            };
            words.push(Content::word(value));
        }
        self.set_scalar(destination.value, &words)
    }

    fn set_mode(&mut self, instruction: &Instruction) -> Built<()> {
        let target = instruction.sources[0].value;
        let value = self.word(&instruction.sources[1], 0)?;
        let value = self.e.known(value);
        match target {
            Register::HardwareRegister {
                id: MODE_REGISTER,
                offset,
                bits,
            } if offset + bits <= MODE_ROUND_BITS + MODE_DENORMAL_BITS
                && (offset >= MODE_ROUND_BITS
                    || value.is_some_and(|value| {
                        let kept = bits.min(MODE_ROUND_BITS - offset);
                        value & ((1 << kept) - 1) == 0
                    })) =>
            {
                Ok(())
            }
            _ => Err(ErrorKind::UnsupportedOperand(target)),
        }
    }

    fn scalar_binary(&mut self, instruction: &Instruction) -> Built<()> {
        let opcode = instruction.opcode;
        if matches!(opcode, op::S_ADD_U32 | op::S_ADDC_U32) && self.pointer_addition(instruction)? {
            return Ok(());
        }
        if matches!(opcode, op::S_SETREG_B32 | op::S_SETREG_IMM32_B32) {
            return self.set_mode(instruction);
        }
        let [a, b] = self.two(instruction)?;
        match opcode {
            op::S_ADD_U32 | op::S_ADDC_U32 => {
                let carry = (opcode == op::S_ADDC_U32).then(|| self.condition());
                let (value, carry) = self.add_carry(a, b, carry)?;
                self.set_condition(carry);
                self.put(instruction, value)
            }
            op::S_SUB_U32 | op::S_SUBB_U32 => {
                let borrow = (opcode == op::S_SUBB_U32).then(|| self.condition());
                let (value, borrow) = self.subtract_borrow(a, b, borrow)?;
                self.set_condition(borrow);
                self.put(instruction, value)
            }
            op::S_ADD_I32 | op::S_ADDK_I32 => {
                let value = self.e.add(a, b)?;
                let overflow = self.overflow(a, value, b, value)?;
                self.set_condition(overflow);
                self.put(instruction, value)
            }
            op::S_SUB_I32 => {
                let value = self.e.subtract(a, b)?;
                let overflow = self.overflow(a, b, a, value)?;
                self.set_condition(overflow);
                self.put(instruction, value)
            }
            op::S_MIN_I32 | op::S_MIN_U32 | op::S_MAX_I32 | op::S_MAX_U32 => {
                let comparison = match opcode {
                    op::S_MIN_I32 => IntegerComparison::SignedLess,
                    op::S_MIN_U32 => IntegerComparison::UnsignedLess,
                    op::S_MAX_I32 => IntegerComparison::SignedGreaterEqual,
                    _ => IntegerComparison::UnsignedGreaterEqual,
                };
                let first = self.e.integers(comparison, a, b)?;
                let value = self.e.select(first, a, b)?;
                self.set_condition(first);
                self.put(instruction, value)
            }
            op::S_LSHL_B32 | op::S_LSHL_B64 => {
                let value = self.wide_shift(Binary::ShiftLeft, a, b)?;
                self.put_nonzero(instruction, value)
            }
            op::S_LSHR_B32 | op::S_LSHR_B64 => {
                let value = self.wide_shift(Binary::ShiftRight, a, b)?;
                self.put_nonzero(instruction, value)
            }
            op::S_ASHR_I32 | op::S_ASHR_I64 => {
                let value = self.wide_shift(Binary::SignedShiftRight, a, b)?;
                self.put_nonzero(instruction, value)
            }
            op::S_BFM_B32 => {
                let value = self.bit_mask(a, b)?;
                self.put(instruction, value)
            }
            op::S_BFM_B64 => {
                let one = self.e.builder().constant(Type::I64, 1);
                let above = self.wide_shift(Binary::ShiftLeft, one, a)?;
                let bits = self.e.with(Binary::Subtract, above, 1)?;
                let value = self.wide_shift(Binary::ShiftLeft, bits, b)?;
                self.put(instruction, value)
            }
            op::S_MUL_I32 | op::S_MULK_I32 => {
                let value = self.e.multiply(a, b)?;
                self.put(instruction, value)
            }
            op::S_MUL_HI_U32 | op::S_MUL_HI_I32 => {
                let signed = opcode == op::S_MUL_HI_I32;
                let [high, _] = self.product(signed, a, b)?;
                self.put(instruction, high)
            }
            op::S_BFE_U32 | op::S_BFE_U64 | op::S_BFE_I32 | op::S_BFE_I64 => {
                let signed = matches!(opcode, op::S_BFE_I32 | op::S_BFE_I64);
                let value = self.extract(a, b, signed)?;
                self.put_nonzero(instruction, value)
            }
            op::S_ABSDIFF_I32 => {
                let difference = self.e.subtract(a, b)?;
                let zero = self.e.word(0);
                let negative = self.e.subtract(zero, difference)?;
                let value = self.e.binary(Binary::SignedMaximum, difference, negative)?;
                self.put_nonzero(instruction, value)
            }
            op::S_LSHL1_ADD_U32
            | op::S_LSHL2_ADD_U32
            | op::S_LSHL3_ADD_U32
            | op::S_LSHL4_ADD_U32 => {
                let shift = u32::from(opcode.code - op::S_LSHL1_ADD_U32.code) + 1;
                let shifted = self.e.with(Binary::ShiftLeft, a, shift.into())?;
                let lost = self.e.with(Binary::ShiftRight, a, (32 - shift).into())?;
                let lost = self.e.nonzero(lost)?;
                let (value, carry) = self.add_carry(shifted, b, None)?;
                let carry = self.e.or(carry, lost)?;
                self.set_condition(carry);
                self.put(instruction, value)
            }
            op::S_PACK_LL_B32_B16 | op::S_PACK_LH_B32_B16 | op::S_PACK_HH_B32_B16 => {
                let low = self.e.half(a, opcode == op::S_PACK_HH_B32_B16)?;
                let high = self.e.half(b, opcode != op::S_PACK_LL_B32_B16)?;
                let value = self.e.pack([low, high])?;
                self.put(instruction, value)
            }
            op::S_BITCMP0_B32 | op::S_BITCMP1_B32 | op::S_BITCMP0_B64 | op::S_BITCMP1_B64 => {
                let shifted = self.wide_shift(Binary::ShiftRight, a, b)?;
                let bit = self.e.with(Binary::And, shifted, 1)?;
                let expected = matches!(opcode, op::S_BITCMP1_B32 | op::S_BITCMP1_B64);
                let condition = self
                    .e
                    .against(IntegerComparison::Equal, bit, expected.into())?;
                self.set_condition(condition);
                Ok(())
            }
            _ => Self::unsupported(instruction),
        }
    }

    pub(super) fn product(&mut self, signed: bool, a: Value, b: Value) -> Built<[Value; 2]> {
        self.e.values(Operation::WideMultiply {
            signed,
            operands: [a, b],
        })
    }

    pub(super) fn field_of(
        &mut self,
        value: Value,
        offset: Value,
        width: Value,
        sign: bool,
    ) -> Built {
        let operation = if sign {
            Ternary::SignedExtract
        } else {
            Ternary::UnsignedExtract
        };
        self.e
            .value(Operation::Ternary(operation, [width, offset, value]))
    }
}
