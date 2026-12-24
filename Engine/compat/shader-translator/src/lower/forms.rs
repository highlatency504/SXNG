use crate::environment::{Environment, Region, ScalarInput};
use shader_ir::instruction::{Attributes, Instruction, Operand, Value, WaveSize};
use shader_ir::isa::{Kind, Opcode, Traits, op};

pub(super) const VCC: usize = 106;
pub(super) const M0: usize = 108;
pub(super) const SCALARS: usize = 109;

pub(super) const RESOURCE_BYTES: u32 = 32;
pub(super) const SAMPLER_BYTES: u32 = 16;
const ADDRESS_HIGH: u32 = 0xffff;
const MAXIMUM_STRIDE: u16 = 0x3fff;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Form {
    #[default]
    Undefined,
    Splat {
        known: Option<bool>,
        tied: bool,
    },
    Low,
    High {
        tied: bool,
    },
    Word,
    PointerLow(u16),
    PointerHigh {
        region: u16,
        stride: u16,
    },
    Descriptor {
        region: u16,
        range: u16,
        word: u8,
    },
    Opaque,
}

impl Form {
    pub(super) const fn known(value: bool) -> Self {
        Self::Splat {
            known: Some(value),
            tied: false,
        }
    }

    pub(super) const fn constant(word: u32) -> Self {
        match word {
            0 => Self::known(false),
            u32::MAX => Self::known(true),
            _ => Self::Word,
        }
    }

    pub(super) const fn is_lane(self) -> bool {
        matches!(self, Self::Splat { .. } | Self::Low | Self::High { .. })
    }

    pub(super) const fn is_tied(self) -> bool {
        matches!(
            self,
            Self::Undefined | Self::Splat { tied: true, .. } | Self::High { tied: true }
        )
    }

    pub(super) const fn tie(self, tied: bool) -> Self {
        match self {
            Self::Splat { known, .. } => Self::Splat { known, tied },
            Self::High { .. } => Self::High { tied },
            other => other,
        }
    }

    fn invert(self) -> Self {
        match self {
            Self::Splat { known, tied } => Self::Splat {
                known: known.map(|known| !known),
                tied,
            },
            other => other,
        }
    }

    pub(super) fn join(self, other: Self) -> Self {
        let tied = self.is_tied() && other.is_tied();
        match (self, other) {
            (Self::Undefined, form) | (form, Self::Undefined) => form,
            (Self::Splat { known: a, .. }, Self::Splat { known: b, .. }) => Self::Splat {
                known: if a == b { a } else { None },
                tied,
            },
            (Self::Splat { .. } | Self::Low, Self::Low) | (Self::Low, Self::Splat { .. }) => {
                Self::Low
            }
            (Self::Splat { .. } | Self::High { .. }, Self::High { .. })
            | (Self::High { .. }, Self::Splat { .. }) => Self::High { tied },
            (Self::Word, form) | (form, Self::Word) if form == Self::Word || form.is_lane() => {
                Self::Word
            }
            (Self::Low, Self::High { .. }) | (Self::High { .. }, Self::Low) => Self::Word,
            (a, b) if a == b => a,
            _ => Self::Opaque,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Logic(pub(super) u8);

impl Logic {
    pub(super) const COPY: Self = Self(0b1100);
    pub(super) const NOT: Self = Self(0b0011);
    pub(super) const AND: Self = Self(0b1000);
    pub(super) const OR: Self = Self(0b1110);
    pub(super) const XOR: Self = Self(0b0110);
    pub(super) const AND_NOT: Self = Self(0b0100);
    pub(super) const OR_NOT: Self = Self(0b1101);
    pub(super) const NOT_AND: Self = Self(0b0010);
    pub(super) const NOT_OR: Self = Self(0b1011);
    pub(super) const NAND: Self = Self(0b0111);
    pub(super) const NOR: Self = Self(0b0001);
    pub(super) const XNOR: Self = Self(0b1001);

    const fn at(self, a: bool, b: bool) -> bool {
        self.0 >> ((a as u8) << 1 | b as u8) & 1 != 0
    }

    pub(super) const fn given(self, first: bool, known: bool) -> [bool; 2] {
        if first {
            [self.at(known, false), self.at(known, true)]
        } else {
            [self.at(false, known), self.at(true, known)]
        }
    }

    pub(super) fn combine(self, a: Form, b: Form) -> Form {
        let known = |form: Form| match form {
            Form::Undefined => Some(false),
            Form::Splat { known, .. } => known,
            _ => None,
        };
        let tied = a.is_tied() && b.is_tied();
        let folded = |first: bool, constant: bool, other: Form| {
            let form = match self.given(first, constant) {
                [false, true] => other,
                [true, false] => other.invert(),
                [value, _] => Form::known(value),
            };
            form.tie(tied)
        };
        match (known(a), known(b)) {
            (Some(constant), _) => folded(true, constant, b),
            (_, Some(constant)) => folded(false, constant, a),
            _ => match a.join(b) {
                Form::Word if a == Form::Word && b == Form::Word => Form::Word,
                Form::Word if a == Form::Low && b == Form::Word => Form::Low,
                Form::Word if a == Form::Word && b == Form::Low => Form::Low,
                Form::Word
                    if matches!((a, b), (Form::High { .. }, Form::Word))
                        || matches!((a, b), (Form::Word, Form::High { .. })) =>
                {
                    Form::High { tied: false }
                }
                Form::Opaque => Form::Word,
                form => form.tie(tied),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bitwise {
    Plain(Logic),
    Choice,
    SaveMask(Logic),
    ReplaceMask(Logic),
}

pub(super) const fn bitwise(opcode: Opcode) -> Option<Bitwise> {
    use Bitwise::{Choice, Plain, ReplaceMask, SaveMask};
    Some(match opcode {
        op::S_MOV_B32 | op::S_MOV_B64 | op::S_WQM_B32 | op::S_WQM_B64 => Plain(Logic::COPY),
        op::S_NOT_B32 | op::S_NOT_B64 => Plain(Logic::NOT),
        op::S_AND_B32 | op::S_AND_B64 => Plain(Logic::AND),
        op::S_OR_B32 | op::S_OR_B64 => Plain(Logic::OR),
        op::S_XOR_B32 | op::S_XOR_B64 => Plain(Logic::XOR),
        op::S_ANDN2_B32 | op::S_ANDN2_B64 => Plain(Logic::AND_NOT),
        op::S_ORN2_B32 | op::S_ORN2_B64 => Plain(Logic::OR_NOT),
        op::S_NAND_B32 | op::S_NAND_B64 => Plain(Logic::NAND),
        op::S_NOR_B32 | op::S_NOR_B64 => Plain(Logic::NOR),
        op::S_XNOR_B32 | op::S_XNOR_B64 => Plain(Logic::XNOR),
        op::S_CSELECT_B32 | op::S_CSELECT_B64 | op::S_CMOV_B32 | op::S_CMOV_B64 => Choice,
        op::S_AND_SAVEEXEC_B32 | op::S_AND_SAVEEXEC_B64 => SaveMask(Logic::AND),
        op::S_OR_SAVEEXEC_B32 | op::S_OR_SAVEEXEC_B64 => SaveMask(Logic::OR),
        op::S_XOR_SAVEEXEC_B32 | op::S_XOR_SAVEEXEC_B64 => SaveMask(Logic::XOR),
        op::S_ANDN2_SAVEEXEC_B32 | op::S_ANDN2_SAVEEXEC_B64 => SaveMask(Logic::AND_NOT),
        op::S_ORN2_SAVEEXEC_B32 | op::S_ORN2_SAVEEXEC_B64 => SaveMask(Logic::OR_NOT),
        op::S_NAND_SAVEEXEC_B32 | op::S_NAND_SAVEEXEC_B64 => SaveMask(Logic::NAND),
        op::S_NOR_SAVEEXEC_B32 | op::S_NOR_SAVEEXEC_B64 => SaveMask(Logic::NOR),
        op::S_XNOR_SAVEEXEC_B32 | op::S_XNOR_SAVEEXEC_B64 => SaveMask(Logic::XNOR),
        op::S_ANDN1_SAVEEXEC_B32 | op::S_ANDN1_SAVEEXEC_B64 => SaveMask(Logic::NOT_AND),
        op::S_ORN1_SAVEEXEC_B32 | op::S_ORN1_SAVEEXEC_B64 => SaveMask(Logic::NOT_OR),
        op::S_ANDN1_WREXEC_B32 | op::S_ANDN1_WREXEC_B64 => ReplaceMask(Logic::NOT_AND),
        op::S_ANDN2_WREXEC_B32 | op::S_ANDN2_WREXEC_B64 => ReplaceMask(Logic::AND_NOT),
        _ => return None,
    })
}

pub(super) const fn scalar_index(value: Value) -> Option<usize> {
    match value {
        Value::Scalar(index) => Some(index as usize),
        Value::Vcc => Some(VCC),
        Value::VccHigh => Some(VCC + 1),
        Value::M0 => Some(M0),
        _ => None,
    }
}

pub(super) fn constant_words(operand: &Operand) -> Option<[u32; 2]> {
    operand
        .constant()
        .map(|bits| [bits as u32, (bits >> 32) as u32])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Forms {
    pub(super) registers: [Form; SCALARS],
    pub(super) exec: Form,
}

impl Default for Forms {
    fn default() -> Self {
        Self {
            registers: [Form::Undefined; SCALARS],
            exec: Form::known(true),
        }
    }
}

impl Forms {
    pub(super) fn initial(environment: &Environment) -> Self {
        let mut forms = Self::default();
        for (index, input) in environment.scalars.iter().enumerate() {
            forms.registers[index] = match *input {
                None => Form::Undefined,
                Some(ScalarInput::Unavailable) => Form::Opaque,
                Some(ScalarInput::Constant(word)) => Form::constant(word),
                Some(ScalarInput::PointerLow { region, .. }) => Form::PointerLow(region),
                Some(ScalarInput::PointerHigh { region }) => {
                    Form::PointerHigh { region, stride: 0 }
                }
                Some(ScalarInput::UserData(_) | ScalarInput::GroupId(_)) => Form::Word,
            };
        }
        forms
    }

    pub(super) fn join(&self, other: &Self) -> Self {
        let mut forms = *self;
        forms.exec = self.exec.join(other.exec);
        for (index, form) in forms.registers.iter_mut().enumerate() {
            *form = form.join(other.registers[index]);
        }
        for index in 1..SCALARS {
            let below = forms.registers[index - 1];
            if !below.is_lane() && below != Form::Undefined {
                forms.registers[index] = forms.registers[index].tie(false);
            }
        }
        forms
    }

    pub(super) fn all_lanes(&self) -> bool {
        matches!(
            self.exec,
            Form::Splat {
                known: Some(true),
                ..
            }
        )
    }

    pub(super) fn operand(&self, operand: &Operand, word: u8) -> Form {
        if let Some(index) = scalar_index(operand.value) {
            return self.registers[index + usize::from(word)];
        }
        match operand.value {
            Value::Exec if word == 0 => self.exec,
            Value::Exec => match self.exec {
                Form::Low => Form::High { tied: true },
                form => form.tie(true),
            },
            Value::ExecHigh => match self.exec {
                Form::Low => Form::High { tied: false },
                form => form,
            },
            Value::Null => Form::known(false).tie(word == 1),
            _ => match constant_words(operand) {
                Some(words) => {
                    Form::constant(words[usize::from(word)]).tie(word == 1 && words[0] == words[1])
                }
                None => Form::Word,
            },
        }
    }

    fn set(&mut self, index: usize, form: Form) {
        self.registers[index] = form;
        if let Some(next) = self.registers.get_mut(index + 1) {
            *next = next.tie(false);
        }
    }

    fn write(&mut self, target: Value, forms: &[Form], wave: WaveSize) {
        if let Some(index) = scalar_index(target) {
            for (word, &form) in forms.iter().enumerate() {
                self.set(index + word, form.tie(word == 1 && form.is_tied()));
            }
            return;
        }
        let whole = match wave {
            WaveSize::Wave32 => target == Value::Exec,
            WaveSize::Wave64 => forms.len() == 2 && forms[1].is_tied(),
        };
        if matches!(target, Value::Exec | Value::ExecHigh) {
            self.exec = match forms[0] {
                Form::Splat { known, .. } if whole => Form::Splat { known, tied: false },
                _ => Form::Low,
            };
        }
    }

    fn mask(&mut self, target: Value, wave: WaveSize) {
        self.write(
            target,
            match wave {
                WaveSize::Wave32 => &[Form::Low],
                WaveSize::Wave64 => &[Form::Low, Form::High { tied: true }],
            },
            wave,
        );
    }

    fn logic(&self, logic: Logic, instruction: &Instruction, other: &Operand) -> [Form; 2] {
        let source = &instruction.sources[0];
        [0, 1].map(|word| {
            if word == 1 && source.ty.registers() == 1 {
                return Form::Undefined;
            }
            logic.combine(self.operand(source, word), self.operand(other, word))
        })
    }

    pub(super) fn strided(&self, instruction: &Instruction) -> Option<Form> {
        let changed = |index: usize, operand: &Operand| {
            let Form::PointerHigh { region, stride } = self.operand(operand, 0) else {
                return None;
            };
            let other = match instruction.opcode {
                op::S_BITSET1_B32 | op::S_BITSET0_B32 => 0,
                _ => 1 - index,
            };
            let [word, _] = constant_words(instruction.sources.get(other)?)?;
            let upper = (word >> 16) as u16;
            let bit = 1_u32 << (word & 31);
            let stride = match instruction.opcode {
                op::S_AND_B32 if word & ADDRESS_HIGH == ADDRESS_HIGH => stride & upper,
                op::S_OR_B32 if word & ADDRESS_HIGH == 0 => stride | upper,
                op::S_PACK_LL_B32_B16 if index == 0 => word as u16,
                op::S_BITSET1_B32 if bit > ADDRESS_HIGH => stride | (bit >> 16) as u16,
                op::S_BITSET0_B32 if bit > ADDRESS_HIGH => stride & !((bit >> 16) as u16),
                _ => return None,
            };
            (stride <= MAXIMUM_STRIDE).then_some(Form::PointerHigh { region, stride })
        };
        match instruction.opcode {
            op::S_BITSET1_B32 | op::S_BITSET0_B32 => changed(0, &instruction.destinations[0]),
            op::S_AND_B32 | op::S_OR_B32 | op::S_PACK_LL_B32_B16 => {
                (0..2).find_map(|index| changed(index, instruction.sources.get(index)?))
            }
            _ => None,
        }
    }

    pub(super) fn step(
        &self,
        instruction: &Instruction,
        environment: &Environment,
        wave: WaveSize,
    ) -> Self {
        let mut next = *self;
        let words = instruction
            .destinations
            .first()
            .map_or(0, |operand| usize::from(operand.ty.registers()));
        if let Some(form) = self.strided(instruction) {
            next.write(instruction.destinations[0].value, &[form], wave);
            return next;
        }
        if let Some(bitwise) = bitwise(instruction.opcode) {
            let target = instruction.destinations[0].value;
            let mask = exec(instruction);
            match bitwise {
                Bitwise::Plain(logic) => {
                    let other = instruction
                        .sources
                        .get(1)
                        .unwrap_or(&instruction.sources[0]);
                    let forms = self.logic(logic, instruction, other);
                    next.write(target, &forms[..words], wave);
                }
                Bitwise::Choice => {
                    let other = instruction
                        .sources
                        .get(1)
                        .unwrap_or(&instruction.destinations[0]);
                    let forms = [0, 1].map(|word| {
                        if usize::from(word) < words {
                            let first = self.operand(&instruction.sources[0], word);
                            first.join(self.operand(other, word))
                        } else {
                            Form::Undefined
                        }
                    });
                    next.write(target, &forms[..words], wave);
                }
                Bitwise::SaveMask(logic) => {
                    let forms = self.logic(logic, instruction, &mask);
                    let old = [0, 1].map(|word| self.operand(&mask, word));
                    next.write(Value::Exec, &forms[..words], wave);
                    next.write(target, &old[..words], wave);
                }
                Bitwise::ReplaceMask(logic) => {
                    let forms = self.logic(logic, instruction, &mask);
                    next.write(Value::Exec, &forms[..words], wave);
                    let new = [0, 1].map(|word| next.operand(&mask, word));
                    next.write(target, &new[..words], wave);
                }
            }
            return next;
        }
        if instruction.traits.has(Traits::EXEC_OUT) {
            next.exec = Form::Low;
            return next;
        }
        for (index, destination) in instruction.destinations.iter().enumerate() {
            if destination.ty.kind == Kind::Mask {
                next.mask(destination.value, wave);
            } else if let Some(first) = scalar_index(destination.value) {
                for word in 0..usize::from(destination.ty.registers()) {
                    let form = if index == 0 {
                        self.result(instruction, environment, word)
                    } else {
                        Form::Word
                    };
                    next.set(first + word, form);
                }
            } else if matches!(destination.value, Value::Exec | Value::ExecHigh) {
                next.exec = Form::Low;
            }
        }
        next
    }

    fn result(&self, instruction: &Instruction, environment: &Environment, word: usize) -> Form {
        let source = |index: usize| self.operand(&instruction.sources[index], 0);
        match instruction.opcode {
            op::S_MOVK_I32 => constant_words(&instruction.sources[0])
                .map_or(Form::Word, |words| Form::constant(words[0] as i16 as u32)),
            op::S_CMOVK_I32 => match self.operand(&instruction.destinations[0], 0) {
                form if form.is_lane() => Form::constant(
                    constant_words(&instruction.sources[0])
                        .map_or(1, |words| words[0] as i16 as u32),
                )
                .join(form),
                _ => Form::Word,
            },
            op::S_ADD_U32 => match (source(0), source(1)) {
                (Form::PointerLow(region), _) | (_, Form::PointerLow(region)) => {
                    Form::PointerLow(region)
                }
                _ => Form::Word,
            },
            op::S_ADDC_U32 => match (source(0), source(1)) {
                (form @ Form::PointerHigh { .. }, _) | (_, form @ Form::PointerHigh { .. }) => form,
                _ => Form::Word,
            },
            op::S_GETPC_B64 => match (environment.program, word) {
                (Some(region), 0) => Form::PointerLow(region),
                (Some(region), _) => Form::PointerHigh { region, stride: 0 },
                (None, _) => Form::Opaque,
            },
            op::S_LOAD_DWORD
            | op::S_LOAD_DWORDX2
            | op::S_LOAD_DWORDX4
            | op::S_LOAD_DWORDX8
            | op::S_LOAD_DWORDX16 => {
                let Form::PointerLow(region) = source(0) else {
                    return Form::Word;
                };
                let Attributes::ScalarMemory { offset, .. } = instruction.attributes else {
                    return Form::Opaque;
                };
                loaded(environment, region, offset, word)
            }
            _ => Form::Word,
        }
    }
}

pub(super) fn exec(instruction: &Instruction) -> Operand {
    Operand {
        value: Value::Exec,
        ..instruction.sources[0]
    }
}

fn loaded(environment: &Environment, region: u16, offset: i32, word: usize) -> Form {
    let Ok(offset) = u32::try_from(offset) else {
        return Form::Opaque;
    };
    let at = offset + word as u32 * 4;
    match &environment.regions[usize::from(region)] {
        Region::Memory { .. } => Form::Word,
        Region::Samplers => Form::Descriptor {
            region,
            range: 0,
            word: (at % SAMPLER_BYTES / 4) as u8,
        },
        Region::Resources(ranges) => {
            let slot = at / RESOURCE_BYTES;
            let range = ranges.iter().position(|range| {
                slot >= range.first && range.count.is_none_or(|count| slot - range.first < count)
            });
            match range {
                Some(range) => Form::Descriptor {
                    region,
                    range: range as u16,
                    word: (at % RESOURCE_BYTES / 4) as u8,
                },
                None => Form::Opaque,
            }
        }
    }
}
