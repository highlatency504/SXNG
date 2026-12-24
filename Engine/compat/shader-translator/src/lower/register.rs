use super::Lowerer;
use super::emit::Built;
use super::flow::{EXEC, SCC, VECTORS};
use super::forms::{Form, constant_words, scalar_index};
use crate::error::ErrorKind;
use shader_compiler::shader::{
    Binary, Builtin, IntegerComparison, Operation, QuadDirection, Type, Unary, Value,
};
use shader_ir::instruction::{
    Half, Instruction, LaneShuffle, Lanes, Operand, OutputScale, Select, UnusedBits,
    Value as Register, WaveSize,
};
use shader_ir::isa::Kind;

#[derive(Clone, Copy, Debug)]
pub(super) struct Content {
    pub(super) form: Form,
    pub(super) value: Option<Value>,
}

impl Content {
    pub(super) const fn word(value: Value) -> Self {
        Self {
            form: Form::Word,
            value: Some(value),
        }
    }
}

pub(super) const fn host(ty: shader_ir::Type) -> Type {
    match (ty.kind, ty.bits) {
        (Kind::Float, 16) => Type::F16,
        (Kind::Float, 64) => Type::F64,
        (Kind::Float, _) => Type::F32,
        (_, 16) => Type::I16,
        (_, 64) => Type::I64,
        _ => Type::I32,
    }
}

impl Lowerer<'_> {
    pub(super) fn lane(&mut self) -> Built {
        self.observed = true;
        self.e.value(Operation::Builtin(Builtin::LaneIndex))
    }

    fn below_32(&mut self) -> Built {
        let lane = self.lane()?;
        self.e.against(IntegerComparison::UnsignedLess, lane, 32)
    }

    pub(super) fn exec(&mut self) -> Value {
        match (self.forms.exec, self.values[EXEC]) {
            (
                Form::Splat {
                    known: Some(known), ..
                },
                _,
            ) => self.e.bit(known),
            (_, Some(value)) => value,
            (_, None) => self.e.bit(false),
        }
    }

    pub(super) fn condition(&mut self) -> Value {
        match self.values[SCC] {
            Some(value) => value,
            None => self.e.bit(false),
        }
    }

    pub(super) fn set_condition(&mut self, value: Value) {
        self.values[SCC] = Some(value);
    }

    fn register(&self, index: usize) -> Content {
        Content {
            form: self.forms.registers[index],
            value: self.values[index],
        }
    }

    pub(super) fn content(&mut self, operand: &Operand, word: u8) -> Built<Content> {
        if let Some(index) = scalar_index(operand.value) {
            return Ok(self.register(index + usize::from(word)));
        }
        let form = self.forms.operand(operand, word);
        match operand.value {
            Register::Exec | Register::ExecHigh => Ok(Content {
                form,
                value: Some(self.exec()),
            }),
            Register::Null => Ok(Content { form, value: None }),
            _ => {
                let value = self.word(operand, word)?;
                Ok(Content {
                    form,
                    value: Some(value),
                })
            }
        }
    }

    fn opaque(content: Content) -> ErrorKind {
        match content.form {
            Form::PointerLow(_) | Form::PointerHigh { .. } | Form::Descriptor { .. } => {
                ErrorKind::OpaqueRegister
            }
            _ => ErrorKind::UnresolvedRegister,
        }
    }

    pub(super) fn as_word(&mut self, content: Content) -> Built {
        let Content { form, value } = content;
        match (form, value) {
            (
                Form::Splat {
                    known: Some(known), ..
                },
                _,
            ) => Ok(self.e.word(if known { u32::MAX } else { 0 })),
            (Form::Undefined, _) => Ok(self.e.word(0)),
            (Form::Splat { .. }, Some(value)) => {
                let ones = self.e.word(u32::MAX);
                let zero = self.e.word(0);
                self.e.select(value, ones, zero)
            }
            (Form::Low | Form::High { .. }, Some(value)) => {
                self.observed = true;
                let words: [Value; 4] = self.e.values(Operation::Ballot(value))?;
                Ok(words[usize::from(form != Form::Low)])
            }
            (Form::Word, Some(value)) => Ok(value),
            _ => Err(Self::opaque(content)),
        }
    }

    fn lane_bit(&mut self, word: Value) -> Built {
        let lane = self.lane()?;
        let shifted = self.e.binary(Binary::ShiftRight, word, lane)?;
        let bit = self.e.with(Binary::And, shifted, 1)?;
        self.e.nonzero(bit)
    }

    pub(super) fn as_lane(&mut self, content: Content, high: bool) -> Built {
        match (content.form, content.value) {
            (
                Form::Splat {
                    known: Some(known), ..
                },
                _,
            ) => Ok(self.e.bit(known)),
            (Form::Undefined, _) => Ok(self.e.bit(false)),
            (Form::Splat { .. }, Some(value)) => Ok(value),
            (Form::Low, Some(value)) if !high => Ok(value),
            (Form::High { .. }, Some(value)) if high => Ok(value),
            _ => {
                let word = self.as_word(content)?;
                self.lane_bit(word)
            }
        }
    }

    pub(super) fn coerce(&mut self, content: Content, form: Form) -> Built<Option<Value>> {
        let incompatible = Err(ErrorKind::UnresolvedRegister);
        match form {
            Form::Undefined | Form::Opaque | Form::PointerHigh { .. } => Ok(None),
            Form::Splat { known: Some(_), .. } => Ok(None),
            Form::Splat { .. } if content.form.is_lane() || content.form == Form::Undefined => {
                self.as_lane(content, false).map(Some)
            }
            Form::Low => self.as_lane(content, false).map(Some),
            Form::High { .. } => self.as_lane(content, true).map(Some),
            Form::Word => self.as_word(content).map(Some),
            Form::PointerLow(_) | Form::Descriptor { .. } => match content.form {
                Form::Undefined => Ok(Some(self.e.word(0))),
                _ if content.form == form => Ok(content.value),
                _ => incompatible,
            },
            Form::Splat { .. } => incompatible,
        }
    }

    pub(super) fn set_exec(&mut self, contents: &[Content], target: Register) -> Built<()> {
        if matches!(self.next.exec, Form::Splat { known: Some(_), .. }) {
            self.values[EXEC] = None;
            return Ok(());
        }
        let wide = self.program.wave() == WaveSize::Wave64;
        let high = target == Register::ExecHigh;
        if !wide && high {
            return Err(ErrorKind::UnsupportedOperand(target));
        }
        let value = match *contents {
            [low, tied] if wide && !tied.form.is_tied() => {
                let low = self.as_lane(low, false)?;
                let high = self.as_lane(tied, true)?;
                let below = self.below_32()?;
                self.e.select(below, low, high)?
            }
            [single] if wide => {
                let new = self.as_lane(single, high)?;
                let old = self.exec();
                let below = self.below_32()?;
                if high {
                    self.e.select(below, old, new)?
                } else {
                    self.e.select(below, new, old)?
                }
            }
            [low, ..] => self.as_lane(low, false)?,
            [] => return Ok(()),
        };
        self.values[EXEC] = Some(value);
        Ok(())
    }

    pub(super) fn set_scalar(&mut self, target: Register, contents: &[Content]) -> Built<()> {
        match target {
            Register::Exec | Register::ExecHigh => self.set_exec(contents, target),
            Register::Null => Ok(()),
            _ => {
                let first = scalar_index(target).ok_or(ErrorKind::UnsupportedOperand(target))?;
                for (word, &content) in contents.iter().enumerate() {
                    let form = self.next.registers[first + word];
                    self.values[first + word] = self.coerce(content, form)?;
                }
                Ok(())
            }
        }
    }

    pub(super) fn set_mask(&mut self, target: Register, value: Value) -> Built<()> {
        let low = Content {
            form: Form::Low,
            value: Some(value),
        };
        let high = Content {
            form: Form::High { tied: true },
            value: Some(value),
        };
        match self.program.wave() {
            WaveSize::Wave32 => self.set_scalar(target, &[low]),
            WaveSize::Wave64 => self.set_scalar(target, &[low, high]),
        }
    }

    pub(super) fn mask(&mut self, operand: &Operand) -> Built {
        let low = self.content(operand, 0)?;
        let low_value = self.as_lane(low, false);
        if operand.ty.registers() == 1 {
            return low_value;
        }
        let high = self.content(operand, 1)?;
        if high.form.is_tied() {
            return low_value;
        }
        let low = low_value?;
        let high = self.as_lane(high, true)?;
        let below = self.below_32()?;
        self.e.select(below, low, high)
    }

    pub(super) fn active_mask(&mut self, operand: &Operand) -> Built {
        let mask = self.mask(operand)?;
        let exec = self.exec();
        Ok(self.e.implied(mask, exec))
    }

    pub(super) fn vector(&mut self, index: u8) -> Built {
        if let Some((exec, value)) = self.fresh[usize::from(index)]
            && exec == self.exec()
        {
            return Ok(value);
        }
        self.merged(index)
    }

    pub(super) fn merged(&mut self, index: u8) -> Built {
        let value = match self.values[VECTORS + usize::from(index)] {
            Some(value) => value,
            None => self.e.word(0),
        };
        if self.is_barycentric(value) {
            return Err(ErrorKind::UnsupportedInterpolation);
        }
        Ok(value)
    }

    pub(super) fn set_vector(&mut self, index: u8, value: Value) -> Built<()> {
        let word = self.e.cast(value, Type::I32)?;
        let exec = self.exec();
        let slot = VECTORS + usize::from(index);
        let merged = match self.values[slot] {
            Some(old) if !self.is_barycentric(old) => self.e.select(exec, word, old)?,
            _ => word,
        };
        self.values[slot] = Some(merged);
        self.fresh[usize::from(index)] = Some((exec, word));
        Ok(())
    }

    pub(super) fn word(&mut self, operand: &Operand, word: u8) -> Built {
        if let Register::Vector(index) = operand.value {
            return self.vector(index + word);
        }
        if let Some(index) = scalar_index(operand.value) {
            let content = self.register(index + usize::from(word));
            return self.as_word(content);
        }
        if let Some(words) = constant_words(operand) {
            return Ok(self.e.word(words[usize::from(word)]));
        }
        match operand.value {
            Register::Null => Ok(self.e.word(0)),
            Register::Exec | Register::ExecHigh => {
                let content = self.content(operand, word)?;
                self.as_word(content)
            }
            Register::Scc => {
                let condition = self.condition();
                self.flag(condition)
            }
            Register::ExecZero => {
                let exec = self.exec();
                let any = self.e.any(exec)?;
                let none = self.e.not(any)?;
                self.flag(none)
            }
            Register::Integer(value) => {
                let shift = u32::from(word) * 32;
                Ok(self.e.word((i64::from(value) >> shift) as u32))
            }
            Register::Literal(value) => Ok(self.e.word(if word == 0 { value } else { 0 })),
            Register::Float(_) => {
                let single = Operand {
                    ty: shader_ir::Type::new(operand.ty.kind, operand.ty.bits.min(32), 1),
                    ..*operand
                };
                let bits = single.constant().unwrap_or(0) as u32;
                Ok(self.e.word(if word == 0 { bits } else { 0 }))
            }
            value => Err(ErrorKind::UnsupportedOperand(value)),
        }
    }

    pub(super) fn flag(&mut self, condition: Value) -> Built {
        let one = self.e.word(1);
        let zero = self.e.word(0);
        self.e.select(condition, one, zero)
    }

    fn quad(&mut self, value: Value, lanes: [u8; 4]) -> Built {
        if lanes.iter().all(|&lane| lane == lanes[0]) {
            let lane = self.e.word(lanes[0].into());
            return self.e.value(Operation::ReadQuadLane { value, lane });
        }
        let mut result = value;
        for (delta, direction) in [
            (1, QuadDirection::Horizontal),
            (2, QuadDirection::Vertical),
            (3, QuadDirection::Diagonal),
        ] {
            let chosen = (0..4)
                .filter(|&lane| lanes[lane as usize] ^ lane == delta)
                .fold(0_u32, |bits, lane| bits | 1 << lane);
            if chosen == 0 {
                continue;
            }
            let swapped = self.e.value(Operation::SwapQuad(direction, value))?;
            if chosen == 0xf {
                return Ok(swapped);
            }
            let lane = self.e.value(Operation::Builtin(Builtin::LaneIndex))?;
            let position = self.e.with(Binary::And, lane, 3)?;
            let bits = self.e.word(chosen);
            let shifted = self.e.binary(Binary::ShiftRight, bits, position)?;
            let bit = self.e.with(Binary::And, shifted, 1)?;
            let taken = self.e.nonzero(bit)?;
            result = self.e.select(taken, swapped, result)?;
        }
        Ok(result)
    }

    pub(super) fn shuffle(&mut self, instruction: &Instruction, value: Value) -> Built {
        match quad_lanes(instruction.lanes)? {
            Some(lanes) => self.quad(value, lanes),
            None => Ok(value),
        }
    }

    pub(super) fn shuffled_exec(&mut self, instruction: &Instruction) -> Built<Option<Value>> {
        let fetched = matches!(
            instruction.lanes,
            Lanes::Own
                | Lanes::Row {
                    fetch_inactive: true,
                    ..
                }
                | Lanes::Group {
                    fetch_inactive: true,
                    ..
                }
        );
        let exec = self.exec();
        if fetched || self.e.is(exec, true) {
            return Ok(None);
        }
        let flag = self.flag(exec)?;
        let source = self.shuffle(instruction, flag)?;
        self.e.nonzero(source).map(Some)
    }

    pub(super) fn raw(&mut self, instruction: &Instruction, index: usize, word: u8) -> Built {
        let operand = &instruction.sources[index];
        let value = match operand.value {
            Register::Vector(register) if index == 0 && instruction.lanes != Lanes::Own => {
                self.merged(register + word)?
            }
            _ => return self.word(operand, word),
        };
        let shuffled = self.shuffle(instruction, value)?;
        match (instruction.lanes, self.shuffled_exec(instruction)?) {
            (
                Lanes::Row {
                    bound_control: true,
                    ..
                },
                Some(active),
            ) => {
                let zero = self.e.word(0);
                self.e.select(active, shuffled, zero)
            }
            _ => Ok(shuffled),
        }
    }

    fn signs(&mut self, value: Value, absolute: bool, negate: bool) -> Built {
        let value = if absolute {
            self.e.unary(Unary::Absolute, value)?
        } else {
            value
        };
        if negate {
            self.e.unary(Unary::Negate, value)
        } else {
            Ok(value)
        }
    }

    fn selected(&mut self, word: Value, select: Select, sign: bool) -> Built {
        match select {
            Select::Byte(byte) => self.e.field(word, u32::from(byte) * 8, 8, sign),
            Select::Half(half) => self.e.field(word, half_shift(half), 16, sign),
            _ => Ok(word),
        }
    }

    pub(super) fn source(&mut self, instruction: &Instruction, index: usize) -> Built {
        let operand = instruction.sources[index];
        let modifiers = operand.modifiers;
        let ty = host(operand.ty);
        let value = match operand.ty.bits {
            64 => {
                let words = [
                    self.raw(instruction, index, 0)?,
                    self.raw(instruction, index, 1)?,
                ];
                if ty == Type::F64 {
                    self.e.double(words)?
                } else {
                    self.e.wide(words)?
                }
            }
            16 => {
                let word = self.raw(instruction, index, 0)?;
                let half = match modifiers.select {
                    Select::Byte(_) => {
                        let field = self.selected(word, modifiers.select, modifiers.sign_extend)?;
                        self.e.truncate(field, Type::I16)?
                    }
                    Select::Half(Half::High) => self.e.half(word, true)?,
                    _ => self.e.half(word, false)?,
                };
                self.e.cast(half, ty)?
            }
            bits => {
                let word = self.raw(instruction, index, 0)?;
                let word = self.selected(word, modifiers.select, modifiers.sign_extend)?;
                let word = if bits < 32 {
                    let sign = operand.ty.kind == Kind::Signed;
                    self.e.field(word, 0, bits.into(), sign)?
                } else {
                    word
                };
                self.e.cast(word, ty)?
            }
        };
        if !modifiers.absolute && !modifiers.negate {
            return Ok(value);
        }
        if ty.is_float() {
            return self.signs(value, modifiers.absolute, modifiers.negate);
        }
        let float = self.e.cast(value, Type::F32)?;
        let float = self.signs(float, modifiers.absolute, modifiers.negate)?;
        self.e.cast(float, ty)
    }

    pub(super) fn packed(&mut self, instruction: &Instruction, index: usize) -> Built<[Value; 2]> {
        let operand = instruction.sources[index];
        let word = self.raw(instruction, index, 0)?;
        let (low, high) = match operand.modifiers.select {
            Select::Packed { low, high } => (low, high),
            _ => (Half::Low, Half::High),
        };
        let mut halves = [word; 2];
        let negate = [operand.modifiers.negate, operand.modifiers.negate_high];
        for (index, half) in [low, high].into_iter().enumerate() {
            let bits = self.e.half(word, half == Half::High)?;
            let value = self.e.cast(bits, host(operand.ty))?;
            halves[index] = self.signs(value, false, negate[index])?;
        }
        Ok(halves)
    }

    fn modified(&mut self, instruction: &Instruction, value: Value) -> Built {
        let ty = self.e.ty(value)?;
        let factor = match instruction.output.scale {
            OutputScale::One => None,
            OutputScale::Two => Some(2.0),
            OutputScale::Four => Some(4.0),
            OutputScale::Half => Some(0.5),
        };
        let value = match factor {
            Some(factor) => {
                let factor = self.e.number(ty, factor);
                self.e.multiply(value, factor)?
            }
            None => value,
        };
        if instruction.output.clamp && ty.is_float() {
            self.e.unary(Unary::Saturate, value)
        } else {
            Ok(value)
        }
    }

    fn insert(&mut self, old: Value, value: Value, select: Select, unused: UnusedBits) -> Built {
        let (at, width) = match select {
            Select::Byte(byte) => (u32::from(byte) * 8, 8),
            Select::Half(half) => (half_shift(half), 16),
            _ => return Ok(value),
        };
        match unused {
            UnusedBits::Preserve => {
                let [width, offset] = [width, at].map(|value| self.e.word(value));
                self.e.value(Operation::InsertBits {
                    width,
                    offset,
                    value,
                    base: old,
                })
            }
            UnusedBits::SignExtend => {
                let signed = self.e.field(value, 0, width, true)?;
                self.e.with(Binary::ShiftLeft, signed, at.into())
            }
            UnusedBits::Zero | UnusedBits::Unspecified => {
                let bits = self.e.field(value, 0, width, false)?;
                self.e.with(Binary::ShiftLeft, bits, at.into())
            }
        }
    }

    pub(super) fn finish(&mut self, instruction: &Instruction, value: Value) -> Built<()> {
        let value = self.modified(instruction, value)?;
        self.store(instruction, 0, value)
    }

    pub(super) fn store(
        &mut self,
        instruction: &Instruction,
        index: usize,
        value: Value,
    ) -> Built<()> {
        let destination = instruction.destinations[index];
        let Register::Vector(register) = destination.value else {
            let word = self.e.cast(value, Type::I32)?;
            return self.set_scalar(destination.value, &[Content::word(word)]);
        };
        let ty = self.e.ty(value)?;
        let words = match ty.bits() {
            64 => {
                let words = if ty == Type::F64 {
                    self.e.split_double(value)?
                } else {
                    self.e.split(value)?
                };
                words.to_vec()
            }
            16 => {
                let half = self.e.cast(value, Type::I16)?;
                let select = destination.modifiers.select;
                let unused = instruction.output.unused;
                if unused != UnusedBits::Unspecified && select != Select::Full {
                    let word = self.e.extend(half, Type::I32, false)?;
                    let old = self.vector(register)?;
                    vec![self.insert(old, word, select, unused)?]
                } else if unused == UnusedBits::Zero {
                    vec![self.e.extend(half, Type::I32, false)?]
                } else {
                    let old = self.vector(register)?;
                    let high = select == Select::Half(Half::High);
                    let other = self.e.half(old, !high)?;
                    vec![
                        self.e
                            .pack(if high { [other, half] } else { [half, other] })?,
                    ]
                }
            }
            _ => {
                let word = self.e.cast(value, Type::I32)?;
                let select = destination.modifiers.select;
                if select == Select::Full {
                    vec![word]
                } else {
                    let old = self.vector(register)?;
                    vec![self.insert(old, word, select, instruction.output.unused)?]
                }
            }
        };
        self.set_vectors(instruction, register, &words)
    }

    fn set_vectors(
        &mut self,
        instruction: &Instruction,
        register: u8,
        words: &[Value],
    ) -> Built<()> {
        let kept = match instruction.lanes {
            Lanes::Own
            | Lanes::Row {
                bound_control: true,
                ..
            } => None,
            _ => self.shuffled_exec(instruction)?,
        };
        for (index, &word) in words.iter().enumerate() {
            let index = register + index as u8;
            let word = match kept {
                Some(active) => {
                    let old = self.vector(index)?;
                    self.e.select(active, word, old)?
                }
                None => word,
            };
            self.set_vector(index, word)?;
        }
        Ok(())
    }
}

const fn half_shift(half: Half) -> u32 {
    match half {
        Half::Low => 0,
        Half::High => 16,
    }
}

fn quad_lanes(lanes: Lanes) -> Built<Option<[u8; 4]>> {
    match lanes {
        Lanes::Own => Ok(None),
        Lanes::Row {
            shuffle: LaneShuffle::Quad(lanes),
            bank_mask: 0xf,
            row_mask: 0xf,
            ..
        } => Ok(Some(lanes)),
        Lanes::Group { lanes, .. } => {
            let quad = [lanes[0], lanes[1], lanes[2], lanes[3]];
            let repeats = (0..4).all(|lane| quad[lane] < 4 && lanes[lane + 4] == quad[lane] + 4);
            if repeats {
                Ok(Some(quad))
            } else {
                Err(ErrorKind::UnsupportedLanes)
            }
        }
        Lanes::Row { .. } => Err(ErrorKind::UnsupportedLanes),
    }
}
