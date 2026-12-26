use super::{Decoder, bit, bits};
use crate::error::{Error, ErrorKind};
use crate::instruction::{
    Attributes, Half, Instruction, InterpolationParameter, LaneShuffle, Lanes, Modifiers, Operand,
    OutputScale, Select, UnusedBits, Value,
};
use crate::isa::{Encoding, Kind, Opcode, Row, Slot, Traits, Type, op};

const VOP2_BASE: u32 = 256;
const VOP1_BASE: u32 = 384;
const VINTRP_BASE: u32 = 512;

enum First {
    Plain(u32),
    Group { word: u32, fetch_inactive: bool },
    SubWord(u32),
    Row(u32),
}

const fn accepts_sign(opcode: Opcode, ty: Type) -> bool {
    matches!(ty.kind, Kind::Float)
        || opcode.code == op::V_CNDMASK_B32.code
            && matches!(opcode.encoding, Encoding::Vop2)
            && matches!(ty.kind, Kind::Bits)
}

const fn accumulates(opcode: Opcode) -> bool {
    matches!(
        opcode,
        op::V_FMAC_F32
            | op::V_FMAC_F16
            | op::V_FMAC_LEGACY_F32
            | op::V_PK_FMAC_F16
            | op::V_DOT2C_F32_F16
            | op::V_DOT4C_I32_I8
    )
}

const fn reads_lanes(opcode: Opcode) -> bool {
    matches!(
        opcode,
        op::V_READFIRSTLANE_B32
            | op::V_READLANE_B32
            | op::V_MOVRELS_B32
            | op::V_MOVRELSD_B32
            | op::V_MOVRELSD_2_B32
            | op::V_PERMLANE16_B32
            | op::V_PERMLANEX16_B32
    )
}

const fn exchanges_lanes(opcode: Opcode) -> bool {
    matches!(
        opcode,
        op::V_READLANE_B32 | op::V_WRITELANE_B32 | op::V_PERMLANE16_B32 | op::V_PERMLANEX16_B32
    )
}

fn extends(row: &Row, encoding: Encoding) -> bool {
    let wide = |slot: &Slot| matches!(slot, Slot::Typed(ty) if ty.registers() > 1);
    !row.sources.is_empty()
        && !row.sources.contains(&Slot::Literal)
        && !row.sources.iter().any(wide)
        && (encoding == Encoding::Vopc || !row.destinations.iter().any(wide))
        && !row.traits.any(Traits::SCALAR_DST.with(Traits::SWAP))
}

const fn scale(code: u32) -> OutputScale {
    match code {
        1 => OutputScale::Two,
        2 => OutputScale::Four,
        3 => OutputScale::Half,
        _ => OutputScale::One,
    }
}

impl Decoder<'_> {
    pub(super) fn vop1(&mut self, word: u32) -> Result<Instruction, Error> {
        let row = self.row(Encoding::Vop1, bits(word, 9, 8))?;
        self.short(word, row, Encoding::Vop1)
    }

    pub(super) fn vop2(&mut self, word: u32) -> Result<Instruction, Error> {
        let row = self.row(Encoding::Vop2, bits(word, 25, 6))?;
        self.short(word, row, Encoding::Vop2)
    }

    pub(super) fn vopc(&mut self, word: u32) -> Result<Instruction, Error> {
        let row = self.row(Encoding::Vopc, bits(word, 17, 8))?;
        self.short(word, row, Encoding::Vopc)
    }

    fn short(
        &mut self,
        word: u32,
        row: &'static Row,
        encoding: Encoding,
    ) -> Result<Instruction, Error> {
        let mut out = self.start(encoding, encoding, row);
        if row.destinations.is_empty() && row.sources.is_empty() {
            return self.finish(out);
        }
        let first = match bits(word, 0, 9) {
            233 => First::Group {
                word: self.next()?,
                fetch_inactive: false,
            },
            234 => First::Group {
                word: self.next()?,
                fetch_inactive: true,
            },
            249 => First::SubWord(self.next()?),
            250 => First::Row(self.next()?),
            code => First::Plain(code),
        };
        self.supported(match first {
            First::Plain(_) => true,
            First::SubWord(_) => extends(row, encoding) && !accumulates(out.opcode),
            First::Group { .. } | First::Row(_) => {
                extends(row, encoding)
                    && encoding != Encoding::Vopc
                    && out.opcode != op::V_FMAC_LEGACY_F32
            }
        })?;

        let register = bits(word, 17, 8);
        for &slot in row.destinations {
            let ty = self.typed(slot);
            let operand = match slot {
                Slot::Mask if row.traits.has(Traits::EXEC_OUT) => Operand::new(Value::Exec, ty),
                Slot::Mask => Operand::new(Value::Vcc, ty),
                _ if row.traits.has(Traits::SCALAR_DST) => self.scalar_register(register, ty)?,
                _ if !out.destinations.is_empty() => self.vector_only(bits(word, 0, 9), ty)?,
                _ => self.vector(register, ty)?,
            };
            out.destinations.push(operand);
        }

        let mut plain = 0;
        for &slot in row.sources {
            let ty = self.typed(slot);
            let operand = match slot {
                Slot::Mask => Operand::new(Value::Vcc, ty),
                Slot::Literal => {
                    let Slot::Typed(ty) = row.destinations[0] else {
                        return Err(self.unsupported(row, encoding));
                    };
                    Operand::new(Value::Literal(self.literal()?), ty)
                }
                _ => {
                    plain += 1;
                    match (plain, &first) {
                        (1, First::Plain(code)) => self.leading(*code, ty, out.opcode)?,
                        (1, First::Group { word, .. } | First::Row(word)) => {
                            self.vector(bits(*word, 0, 8), ty)?
                        }
                        (1, First::SubWord(word)) => {
                            self.sub_word_source(bits(*word, 0, 8), bit(*word, 23), ty)?
                        }
                        (_, _) if row.traits.has(Traits::SWAP) => self.vector(register, ty)?,
                        (_, First::SubWord(control)) => {
                            self.sub_word_source(bits(word, 9, 8), bit(*control, 31), ty)?
                        }
                        (_, _) => self.vector(bits(word, 9, 8), ty)?,
                    }
                }
            };
            out.sources.push(operand);
        }

        match first {
            First::Plain(_) => {}
            First::Group {
                word,
                fetch_inactive,
            } => {
                out.lanes = Lanes::Group {
                    lanes: std::array::from_fn(|lane| bits(word, 8 + lane as u32 * 3, 3) as u8),
                    fetch_inactive,
                };
            }
            First::Row(word) => self.row_lanes(word, &mut out)?,
            First::SubWord(word) => self.sub_word(word, row, &mut out)?,
        }
        self.finish(out)
    }

    fn output(&self, out: &mut Instruction, clamp: bool, factor: u32) -> Result<(), Error> {
        let kind = |operand: Option<&Operand>| operand.map(|operand| operand.ty.kind);
        let result = kind(out.destinations.first());
        let compares = result == Some(Kind::Mask);
        let float = result == Some(Kind::Float);
        let signals = compares
            && out
                .sources
                .iter()
                .all(|source| source.ty.kind == Kind::Float);
        let scalable =
            float && out.destinations[0].ty.lanes == 1 && out.opcode != op::V_INTERP_P2_F16;
        self.supported(factor == 0 || scalable)?;
        self.supported(!clamp || float || signals || out.traits.has(Traits::SATURATE))?;
        out.output.clamp = clamp;
        out.output.scale = scale(factor);
        Ok(())
    }

    fn leading(&mut self, code: u32, ty: Type, opcode: Opcode) -> Result<Operand, Error> {
        if opcode == op::V_WRITELANE_B32 {
            return self.scalar_source(code, ty);
        }
        let operand = self.source(code, ty, true)?;
        let register = matches!(operand.value, Value::Vector(_) | Value::LocalDataShare);
        if register || !reads_lanes(opcode) {
            Ok(operand)
        } else {
            Err(self.invalid(code))
        }
    }

    fn uniform(&mut self, code: u32, ty: Type, opcode: Opcode) -> Result<Operand, Error> {
        let operand = self.scalar_source(code, ty)?;
        let permutes = matches!(opcode, op::V_PERMLANE16_B32 | op::V_PERMLANEX16_B32);
        if permutes || !matches!(operand.value, Value::Literal(_)) {
            Ok(operand)
        } else {
            Err(self.invalid(code))
        }
    }

    fn vector_only(&self, code: u32, ty: Type) -> Result<Operand, Error> {
        match code.checked_sub(256) {
            Some(index) => self.vector(index, ty),
            None => Err(self.invalid(code)),
        }
    }

    fn sub_word_source(&mut self, code: u32, scalar: bool, ty: Type) -> Result<Operand, Error> {
        match (scalar, code) {
            (false, _) => self.vector(code, ty),
            (true, 0..=127) => self.scalar_register(code, ty),
            (true, 255) => Err(self.invalid(code)),
            (true, _) => self.scalar_source(code, ty),
        }
    }

    fn signs(
        &self,
        out: &mut Instruction,
        index: usize,
        negate: bool,
        absolute: bool,
    ) -> Result<(), Error> {
        if !negate && !absolute {
            return Ok(());
        }
        let opcode = out.opcode;
        match out.sources.as_mut().get_mut(index) {
            Some(source)
                if accepts_sign(opcode, source.ty)
                    && !matches!(source.value, Value::Parameter(_)) =>
            {
                source.modifiers.negate = negate;
                source.modifiers.absolute = absolute;
                Ok(())
            }
            _ => self.reserved(false),
        }
    }

    fn row_lanes(&self, word: u32, out: &mut Instruction) -> Result<(), Error> {
        self.reserved(bits(word, 17, 1) == 0)?;
        let control = bits(word, 8, 9);
        let count = (control & 0xf) as u8;
        let shuffle = match control {
            0..=0xff => LaneShuffle::Quad(std::array::from_fn(|lane| {
                (control >> (lane * 2) & 3) as u8
            })),
            0x101..=0x10f => LaneShuffle::ShiftLeft(count),
            0x111..=0x11f => LaneShuffle::ShiftRight(count),
            0x121..=0x12f => LaneShuffle::RotateRight(count),
            0x140 => LaneShuffle::MirrorRow,
            0x141 => LaneShuffle::MirrorHalfRow,
            0x150..=0x15f => LaneShuffle::Share(count),
            0x160..=0x16f => LaneShuffle::Exchange(count),
            _ => return self.supported(false),
        };
        out.lanes = Lanes::Row {
            shuffle,
            fetch_inactive: bit(word, 18),
            bound_control: bit(word, 19),
            bank_mask: bits(word, 24, 4) as u8,
            row_mask: bits(word, 28, 4) as u8,
        };
        self.signs(out, 0, bit(word, 20), bit(word, 21))?;
        self.signs(out, 1, bit(word, 22), bit(word, 23))
    }

    fn select(&self, code: u32) -> Result<Select, Error> {
        match code {
            0..=3 => Ok(Select::Byte(code as u8)),
            4 => Ok(Select::Half(Half::Low)),
            5 => Ok(Select::Half(Half::High)),
            6 => Ok(Select::Full),
            _ => Err(self.error(ErrorKind::ReservedBits)),
        }
    }

    fn sub_word(&mut self, word: u32, row: &Row, out: &mut Instruction) -> Result<(), Error> {
        self.reserved(!bit(word, 22) && !bit(word, 30))?;
        if out.encoding == Encoding::Vopc {
            if bit(word, 15) {
                if row.traits.has(Traits::EXEC_OUT) {
                    return Err(self.invalid(bits(word, 8, 7)));
                }
                out.destinations.as_mut()[0] =
                    self.scalar_register(bits(word, 8, 7), self.wave.mask())?;
            }
        } else {
            self.output(out, bit(word, 13), bits(word, 14, 2))?;
            if let Some(destination) = out.destinations.as_mut().first_mut() {
                destination.modifiers.select = self.select(bits(word, 8, 3))?;
                out.output.unused = match bits(word, 11, 2) {
                    0 => UnusedBits::Zero,
                    1 => UnusedBits::SignExtend,
                    2 => UnusedBits::Preserve,
                    _ => return self.reserved(false),
                };
            }
        }
        for (index, first) in [16, 24].into_iter().enumerate() {
            if index >= out.sources.len() || out.sources[index].ty.kind == Kind::Mask {
                continue;
            }
            let select = self.select(bits(word, first, 3))?;
            let sign_extend = bit(word, first + 3);
            self.reserved(!sign_extend || !accepts_sign(out.opcode, out.sources[index].ty))?;
            let modifiers = &mut out.sources.as_mut()[index].modifiers;
            modifiers.select = select;
            modifiers.sign_extend = sign_extend;
            self.signs(out, index, bit(word, first + 4), bit(word, first + 5))?;
        }
        Ok(())
    }

    pub(super) fn vop3(&mut self, word: u32) -> Result<Instruction, Error> {
        let second = self.next()?;
        let code = bits(word, 16, 10);
        let (table, code) = match code {
            0..VOP2_BASE => (Encoding::Vopc, code),
            VOP2_BASE..320 => (Encoding::Vop2, code - VOP2_BASE),
            VOP1_BASE..VINTRP_BASE => (Encoding::Vop1, code - VOP1_BASE),
            VINTRP_BASE..=514 => (Encoding::Vintrp, code - VINTRP_BASE),
            _ => (Encoding::Vop3, code),
        };
        let row = self.row(table, code)?;
        if table != Encoding::Vop3
            && (row.traits.has(Traits::SWAP)
                || row.traits.has(Traits::SCALAR_DST)
                || row.sources.contains(&Slot::Literal)
                || row.sources.iter().any(|&slot| self.typed(slot).lanes > 1)
                    && row.traits.has(Traits::DST_IN))
        {
            return Err(self.unsupported(row, table));
        }

        let mut out = self.start(Encoding::Vop3, table, row);
        let codes = [bits(second, 0, 9), bits(second, 9, 9), bits(second, 18, 9)];
        if row.destinations.is_empty() && row.sources.is_empty() {
            if codes.contains(&255) {
                self.next()?;
            }
            return self.finish(out);
        }
        let carries = table != Encoding::Vopc && row.destinations.contains(&Slot::Mask);
        for &slot in row.destinations {
            let ty = self.typed(slot);
            let operand = match slot {
                Slot::Mask if row.traits.has(Traits::EXEC_OUT) => Operand::new(Value::Exec, ty),
                Slot::Mask if carries => self.scalar_register(bits(word, 8, 7), ty)?,
                Slot::Mask => self.scalar_register(bits(word, 0, 8), ty)?,
                _ if row.traits.has(Traits::SCALAR_DST) => {
                    self.scalar_register(bits(word, 0, 8), ty)?
                }
                _ => self.vector(bits(word, 0, 8), ty)?,
            };
            out.destinations.push(operand);
        }

        let attribute = row.sources.first() == Some(&Slot::Parameter);
        for (index, &slot) in row.sources.iter().enumerate() {
            let operand = match slot {
                Slot::Parameter => {
                    let mut operand = self.attribute(bits(second, 0, 6), bits(second, 6, 2))?;
                    self.reserved(table == Encoding::Vop3 || !bit(second, 8))?;
                    if bit(second, 8) {
                        operand.modifiers.select = Select::Half(Half::High);
                    }
                    operand
                }
                Slot::Mask => {
                    let operand = self.source(codes[index], self.typed(slot), false)?;
                    if matches!(operand.value, Value::Vector(_) | Value::Literal(_)) {
                        return Err(self.invalid(codes[index]));
                    }
                    operand
                }
                _ if index == 0 => self.leading(codes[0], self.typed(slot), out.opcode)?,
                _ if index > 0 && exchanges_lanes(out.opcode) => {
                    self.uniform(codes[index], self.typed(slot), out.opcode)?
                }
                _ if index > 0 && attribute || index == 2 && out.opcode == op::V_MQSAD_U32_U8 => {
                    self.vector_only(codes[index], self.typed(slot))?
                }
                _ => self.source(codes[index], self.typed(slot), false)?,
            };
            out.sources.push(operand);
        }
        if table == Encoding::Vintrp && row.sources.len() == 1 {
            out.sources.push(self.parameter(codes[1])?);
        }

        self.output(&mut out, bit(word, 15), bits(second, 27, 2))?;
        let absolute = if carries { 0 } else { bits(word, 8, 3) };
        for index in 0..3 {
            if attribute && index == 0 {
                self.reserved(!bit(second, 29) && !bit(absolute, 0))?;
                continue;
            }
            self.signs(
                &mut out,
                index as usize,
                bit(second, 29 + index),
                bit(absolute, index),
            )?;
        }
        if !carries {
            self.half_selects(bits(word, 11, 4), table, &mut out)?;
        }
        self.finish(out)
    }

    fn half_selects(
        &self,
        select: u32,
        table: Encoding,
        out: &mut Instruction,
    ) -> Result<(), Error> {
        if matches!(out.opcode, op::V_PERMLANE16_B32 | op::V_PERMLANEX16_B32) {
            out.attributes = Attributes::Permute {
                fetch_inactive: bit(select, 0),
                bound_control: bit(select, 1),
            };
            return self.reserved(select < 4);
        }
        if select == 0 {
            return Ok(());
        }
        self.reserved(table == Encoding::Vop3)?;
        let aligns = matches!(out.opcode, op::V_ALIGNBIT_B32 | op::V_ALIGNBYTE_B32);
        for index in 0..3 {
            if !bit(select, index as u32) {
                continue;
            }
            let interpolates = out.opcode.name().starts_with("V_INTERP");
            match out.sources.as_mut().get_mut(index) {
                Some(source)
                    if !interpolates && source.ty.bits == 16 && source.ty.lanes == 1
                        || aligns && index == 2 =>
                {
                    source.modifiers.select = Select::Half(Half::High);
                }
                _ => return self.reserved(false),
            }
        }
        if bit(select, 3) {
            let destination = &mut out.destinations.as_mut()[0];
            self.reserved(destination.ty.bits == 16 && destination.ty.lanes == 1)?;
            destination.modifiers.select = Select::Half(Half::High);
        }
        Ok(())
    }

    pub(super) fn vop3p(&mut self, word: u32) -> Result<Instruction, Error> {
        let second = self.next()?;
        self.reserved(bits(word, 23, 3) == 0)?;
        let row = self.row(Encoding::Vop3p, bits(word, 16, 7))?;
        let mut out = self.start(Encoding::Vop3p, Encoding::Vop3p, row);
        for &slot in row.destinations {
            out.destinations
                .push(self.vector(bits(word, 0, 8), self.typed(slot))?);
        }
        match out.opcode {
            op::V_FMA_MIXLO_F16 => {
                out.destinations.as_mut()[0].modifiers.select = Select::Half(Half::Low);
            }
            op::V_FMA_MIXHI_F16 => {
                out.destinations.as_mut()[0].modifiers.select = Select::Half(Half::High);
            }
            _ => {}
        }
        out.output.clamp = bit(word, 15);
        let selected_high = [bit(second, 27), bit(second, 28), bit(word, 14)];
        for (index, &slot) in row.sources.iter().enumerate() {
            let at = index as u32;
            let low = bit(word, 11 + at);
            let high = selected_high[index];
            let negate = bit(second, 29 + at);
            let negate_high = bit(word, 8 + at);
            self.reserved(slot != Slot::Mixed || high || !low)?;
            let ty = match slot {
                Slot::Mixed if high => Type::F16,
                _ => self.typed(slot),
            };
            let mut operand = self.source(bits(second, 9 * at, 9), ty, index == 0)?;
            operand.modifiers = if slot == Slot::Mixed {
                Modifiers {
                    negate,
                    absolute: negate_high,
                    select: if high {
                        Select::Half(Half::from_bit(low))
                    } else {
                        Select::Full
                    },
                    ..Modifiers::default()
                }
            } else {
                let packed = ty.lanes == 2;
                self.reserved(packed || !low)?;
                self.reserved(ty.kind == Kind::Float || !negate && !negate_high)?;
                self.reserved(packed || !negate_high)?;
                Modifiers {
                    negate,
                    negate_high,
                    select: if packed {
                        Select::Packed {
                            low: Half::from_bit(low),
                            high: Half::from_bit(high),
                        }
                    } else {
                        Select::Full
                    },
                    ..Modifiers::default()
                }
            };
            out.sources.push(operand);
        }
        self.finish(out)
    }

    pub(super) fn vintrp(&mut self, word: u32) -> Result<Instruction, Error> {
        let row = self.row(Encoding::Vintrp, bits(word, 16, 2))?;
        let mut out = self.start(Encoding::Vintrp, Encoding::Vintrp, row);
        for &slot in row.destinations {
            out.destinations
                .push(self.vector(bits(word, 18, 8), self.typed(slot))?);
        }
        out.sources
            .push(self.attribute(bits(word, 10, 6), bits(word, 8, 2))?);
        out.sources.push(match row.sources.get(1) {
            Some(&slot) => self.vector(bits(word, 0, 8), self.typed(slot))?,
            None => self.parameter(bits(word, 0, 8))?,
        });
        self.finish(out)
    }

    fn attribute(&self, index: u32, channel: u32) -> Result<Operand, Error> {
        if index > 32 {
            return Err(self.invalid(index));
        }
        Ok(Operand::new(
            Value::Attribute {
                index: index as u8,
                channel: channel as u8,
            },
            Type::F32,
        ))
    }

    fn parameter(&self, code: u32) -> Result<Operand, Error> {
        let parameter = match code {
            0 => InterpolationParameter::P10,
            1 => InterpolationParameter::P20,
            2 => InterpolationParameter::P0,
            _ => return Err(self.invalid(code)),
        };
        Ok(Operand::new(Value::Parameter(parameter), Type::F32))
    }
}
