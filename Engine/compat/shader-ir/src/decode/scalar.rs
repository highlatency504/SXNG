use super::operand::NULL;
use super::{Decoder, bit, bits, is_control};
use crate::error::{Error, ErrorKind};
use crate::instruction::{Attributes, Coherence, Instruction, Operand, Role, Value};
use crate::isa::{Encoding, Opcode, Row, Slot, Type, op};

impl Decoder<'_> {
    pub(super) fn sop1(&mut self, word: u32) -> Result<Instruction, Error> {
        let row = self.row(Encoding::Sop1, bits(word, 8, 8))?;
        self.structured(row, Encoding::Sop1)?;
        let mut out = self.start(Encoding::Sop1, Encoding::Sop1, row);
        for &slot in row.destinations {
            out.destinations
                .push(self.scalar_register(bits(word, 16, 7), self.typed(slot))?);
        }
        let relative = matches!(out.opcode, op::S_MOVRELS_B32 | op::S_MOVRELS_B64);
        for &slot in row.sources {
            let (code, ty) = (bits(word, 0, 8), self.typed(slot));
            out.sources.push(if relative {
                self.scalar_register(code, ty)?
            } else {
                self.scalar_source(code, ty)?
            });
        }
        self.finish(out)
    }

    pub(super) fn sop2(&mut self, word: u32) -> Result<Instruction, Error> {
        let row = self.row(Encoding::Sop2, bits(word, 23, 7))?;
        let mut out = self.start(Encoding::Sop2, Encoding::Sop2, row);
        for &slot in row.destinations {
            out.destinations
                .push(self.scalar_register(bits(word, 16, 7), self.typed(slot))?);
        }
        self.scalar_pair(word, row, &mut out)?;
        self.finish(out)
    }

    pub(super) fn sopc(&mut self, word: u32) -> Result<Instruction, Error> {
        let row = self.row(Encoding::Sopc, bits(word, 16, 7))?;
        let mut out = self.start(Encoding::Sopc, Encoding::Sopc, row);
        self.scalar_pair(word, row, &mut out)?;
        self.finish(out)
    }

    fn scalar_pair(&mut self, word: u32, row: &Row, out: &mut Instruction) -> Result<(), Error> {
        for (&slot, first) in row.sources.iter().zip([0, 8]) {
            out.sources
                .push(self.scalar_source(bits(word, first, 8), self.typed(slot))?);
        }
        Ok(())
    }

    pub(super) fn sopk(&mut self, word: u32) -> Result<Instruction, Error> {
        let row = self.row(Encoding::Sopk, bits(word, 23, 5))?;
        self.structured(row, Encoding::Sopk)?;
        let mut out = self.start(Encoding::Sopk, Encoding::Sopk, row);
        let register = bits(word, 16, 7);
        let immediate = word as u16;
        for &slot in row.destinations {
            out.destinations
                .push(self.scalar_register(register, self.typed(slot))?);
        }
        for &slot in row.sources {
            let operand = match slot {
                Slot::Typed(Type::I16) => {
                    Operand::new(Value::Integer((immediate as i16).into()), Type::I16)
                }
                Slot::Typed(Type::U16) => Operand::new(Value::Integer(immediate.into()), Type::U16),
                Slot::Hardware => Operand::new(
                    Value::HardwareRegister {
                        id: bits(word, 0, 6) as u8,
                        offset: bits(word, 6, 5) as u8,
                        bits: bits(word, 11, 5) as u8 + 1,
                    },
                    Type::B32,
                ),
                Slot::Literal => Operand::new(Value::Literal(self.literal()?), Type::B32),
                _ => self.scalar_register(register, self.typed(slot))?,
            };
            out.sources.push(operand);
        }
        self.finish(out)
    }

    pub(super) fn sopp(&mut self, word: u32) -> Result<Instruction, Error> {
        let row = self.row(Encoding::Sopp, bits(word, 16, 7))?;
        if row.code == op::S_CODE_END.code {
            return Err(self.unsupported(row, Encoding::Sopp));
        }
        let mut out = self.start(Encoding::Sopp, Encoding::Sopp, row);
        out.attributes = Attributes::Immediate(word as u16);
        self.finish(out)
    }

    fn structured(&self, row: &Row, encoding: Encoding) -> Result<(), Error> {
        if is_control(row.traits) {
            return Err(self.error(ErrorKind::UnsupportedControlFlow(Opcode {
                encoding,
                code: row.code,
            })));
        }
        Ok(())
    }

    pub(super) fn scalar_memory(&mut self, word: u32) -> Result<Instruction, Error> {
        let second = self.next()?;
        let row = self.row(Encoding::Smem, bits(word, 18, 8))?;
        self.reserved(!bit(word, 13) && !bit(word, 15) && bits(second, 21, 4) == 0)?;
        let mut out = self.start(Encoding::Smem, Encoding::Smem, row);
        for &slot in row.destinations {
            let operand = self.scalar_register(bits(word, 6, 7), self.typed(slot))?;
            if matches!(operand.value, Value::M0 | Value::Exec | Value::ExecHigh) {
                return Err(self.invalid(bits(word, 6, 7)));
            }
            out.destinations.push(operand.role(Role::Data));
        }
        let offset = (second << 11) as i32 >> 11;
        for &slot in row.sources {
            let ty = self.typed(slot);
            let role = if ty == Type::B128 {
                if offset < 0 {
                    return Err(self.invalid(bits(second, 0, 21)));
                }
                Role::Resource
            } else {
                Role::Address
            };
            out.sources
                .push(self.scalar_register(bits(word, 0, 6) << 1, ty)?.role(role));
            let register = bits(second, 25, 7);
            if register != NULL {
                out.sources.push(
                    self.scalar_register(register, Type::U32)?
                        .role(Role::Offset),
                );
            }
        }
        if !row.sources.is_empty() {
            out.attributes = Attributes::ScalarMemory {
                offset,
                coherence: Coherence {
                    global: bit(word, 16),
                    device: bit(word, 14),
                    system: false,
                },
            };
        }
        self.finish(out)
    }
}
