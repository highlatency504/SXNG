use super::{Decoder, bit, bits};
use crate::error::{Error, ErrorKind};
use crate::instruction::{
    Attributes, Coherence, ExportTarget, Half, Instruction, Operand, Operands, Role, Select,
    ShareOffset, Value,
};
use crate::isa::{EXPORT, Encoding, Row, Traits, Type};

const STRIDE_64: u32 = 64;
const DISABLED_SCALAR: [u32; 2] = [125, 127];

impl Decoder<'_> {
    pub(super) fn share(&mut self, word: u32) -> Result<Instruction, Error> {
        let second = self.next()?;
        self.reserved(!bit(word, 16))?;
        let row = self.row(Encoding::Ds, bits(word, 18, 8))?;
        let mut out = self.start(Encoding::Ds, Encoding::Ds, row);
        let global = bit(word, 17);
        for &slot in row.destinations {
            let operand = self.vector(bits(second, 24, 8), self.typed(slot))?;
            out.destinations.push(half(operand.role(Role::Data), row));
        }
        let addressed = !row.traits.has(Traits::UNADDRESSED);
        let fields = [0, 8, 16];
        let first = usize::from(!addressed);
        for (index, (&slot, &at)) in row.sources.iter().zip(&fields[first..]).enumerate() {
            let operand = self.vector(bits(second, at, 8), self.typed(slot))?;
            out.sources.push(if addressed && index == 0 {
                operand.role(Role::Address)
            } else {
                half(operand.role(Role::Data), row)
            });
        }
        if global {
            self.supported(!row.name.contains("PERMUTE"))?;
            out.traits = out.traits.with(Traits::M0_IN);
        }
        let offsets = [bits(word, 0, 8), bits(word, 8, 8)];
        let offset = if row.traits.has(Traits::PAIR) {
            let element = row.sources.get(1).map_or_else(
                || self.typed(row.destinations[0]).registers() / 2,
                |&slot| self.typed(slot).registers(),
            );
            let stride = if row.traits.has(Traits::WIDE) {
                STRIDE_64
            } else {
                1
            };
            ShareOffset::Pair(offsets.map(|offset| offset * u32::from(element) * 4 * stride))
        } else {
            ShareOffset::Single(word as u16)
        };
        out.attributes = Attributes::Share { offset, global };
        self.finish(out)
    }

    fn payload(
        &self,
        row: &Row,
        source: u32,
        destination: u32,
        returned: bool,
        status: bool,
        out: &mut Instruction,
    ) -> Result<(), Error> {
        for &slot in row.sources {
            let operand = self.vector(source, self.typed(slot))?;
            out.sources.push(half(operand.role(Role::Data), row));
        }
        if !row.traits.has(Traits::ATOMIC) || returned {
            for &slot in row.destinations {
                let ty = self.typed(slot);
                let operand = self.vector(destination, ty)?;
                out.destinations.push(half(operand.role(Role::Data), row));
                if status {
                    let register = destination + u32::from(ty.registers());
                    out.destinations
                        .push(self.vector(register, Type::B32)?.role(Role::Status));
                }
            }
        }
        Ok(())
    }

    pub(super) fn untyped_buffer(&mut self, word: u32) -> Result<Instruction, Error> {
        let second = self.next()?;
        let row = self.row(Encoding::Mubuf, bits(word, 18, 8))?;
        self.reserved(!bit(word, 17) && !bit(second, 21))?;
        if row.sources.is_empty() && row.destinations.is_empty() {
            return self.finish(self.start(Encoding::Mubuf, Encoding::Mubuf, row));
        }
        self.supported(!bit(word, 16))?;
        self.buffer(word, second, row, Encoding::Mubuf, None)
    }

    pub(super) fn typed_buffer(&mut self, word: u32) -> Result<Instruction, Error> {
        let second = self.next()?;
        let code = bits(word, 16, 3) | bits(second, 21, 1) << 3;
        let row = self.row(Encoding::Mtbuf, code)?;
        let format = bits(word, 19, 7) as u8;
        self.buffer(word, second, row, Encoding::Mtbuf, Some(format))
    }

    fn buffer(
        &mut self,
        word: u32,
        second: u32,
        row: &'static Row,
        encoding: Encoding,
        format: Option<u8>,
    ) -> Result<Instruction, Error> {
        let mut out = self.start(encoding, encoding, row);
        let coherence = Coherence {
            global: bit(word, 14),
            device: bit(word, 15),
            system: bit(second, 22),
        };
        let status = bit(second, 23);
        let data = bits(second, 8, 8);
        self.supported(!status || row.traits.has(Traits::LOAD))?;
        self.payload(row, data, data, coherence.global, status, &mut out)?;
        let (offset_register, indexed) = (bit(word, 12), bit(word, 13));
        let ty = match (indexed, offset_register) {
            (true, true) => Some(Type::V2B32),
            (true, false) | (false, true) => Some(Type::U32),
            (false, false) => None,
        };
        if let Some(ty) = ty {
            out.sources
                .push(self.vector(bits(second, 0, 8), ty)?.role(Role::Address));
        }
        out.sources.push(self.resource(bits(second, 16, 5), 4)?);
        out.sources.push(
            self.scalar_source(bits(second, 24, 8), Type::U32)?
                .role(Role::Offset),
        );
        if self.literal.is_some() {
            return Err(self.invalid(bits(second, 24, 8)));
        }
        out.attributes = Attributes::Buffer {
            offset: bits(word, 0, 12) as u16,
            indexed,
            offset_register,
            format,
            residency_status: status,
            coherence,
        };
        self.finish(out)
    }

    pub(super) fn resource(&self, field: u32, registers: u8) -> Result<Operand, Error> {
        let ty = if registers == 8 {
            Type::B256
        } else {
            Type::B128
        };
        Ok(self.scalar_register(field << 2, ty)?.role(Role::Resource))
    }

    pub(super) fn flat(&mut self, word: u32) -> Result<Instruction, Error> {
        let second = self.next()?;
        let encoding = match bits(word, 14, 2) {
            0 => Encoding::Flat,
            1 => Encoding::Scratch,
            2 => Encoding::Global,
            _ => return Err(self.error(ErrorKind::UnknownEncoding(word))),
        };
        let row = self.row(encoding, bits(word, 18, 7))?;
        self.reserved(!bit(word, 25) && !bit(second, 23))?;
        self.supported(!bit(word, 13))?;
        let mut out = self.start(encoding, encoding, row);
        let coherence = Coherence {
            global: bit(word, 16),
            device: bit(word, 12),
            system: bit(word, 17),
        };
        self.payload(
            row,
            bits(second, 8, 8),
            bits(second, 24, 8),
            coherence.global,
            false,
            &mut out,
        )?;

        let vector = bits(second, 0, 8);
        let scalar = bits(second, 16, 7);
        let scalar = (!DISABLED_SCALAR.contains(&scalar)).then_some(scalar);
        let addressed = !row.traits.has(Traits::UNADDRESSED);
        let mut address = |operand: Operand| out.sources.push(operand.role(Role::Address));
        match (encoding, scalar) {
            (Encoding::Flat, Some(code)) => return Err(self.invalid(code)),
            (Encoding::Flat, None) => address(self.vector(vector, Type::U64)?),
            (Encoding::Global, None) if addressed => address(self.vector(vector, Type::U64)?),
            (Encoding::Global, None) => {}
            (Encoding::Global, Some(code)) => {
                address(self.scalar_register(code, Type::U64)?);
                if addressed {
                    let offset = self.vector(vector, Type::U32)?;
                    out.sources.push(offset.role(Role::Offset));
                }
            }
            (_, Some(code)) => address(self.scalar_register(code, Type::U32)?),
            (_, None) => address(self.vector(vector, Type::U32)?),
        }
        let offset = if encoding == Encoding::Flat {
            bits(word, 0, 11) as i16
        } else {
            (bits(word, 0, 12) << 4) as i16 >> 4
        };
        out.attributes = Attributes::Memory { offset, coherence };
        self.finish(out)
    }

    pub(super) fn export(&mut self, word: u32) -> Result<Instruction, Error> {
        let second = self.next()?;
        self.reserved(bits(word, 13, 13) == 0)?;
        let code = bits(word, 4, 6);
        let target = match code {
            0..=7 => ExportTarget::Color(code as u8),
            8 => ExportTarget::Depth,
            9 => ExportTarget::Null,
            12..=15 => ExportTarget::Position(code as u8 - 12),
            20 => ExportTarget::Primitive,
            32..=63 => ExportTarget::Parameter(code as u8 - 32),
            _ => return Err(self.invalid(code)),
        };
        let mask = bits(word, 0, 4) as u8;
        let compressed = bit(word, 10);
        let mut out = Instruction {
            offset: (self.at * 4) as u32,
            size: 0,
            encoding: Encoding::Exp,
            opcode: EXPORT,
            traits: Traits::NONE,
            destinations: Operands::new(),
            sources: Operands::new(),
            output: Default::default(),
            lanes: Default::default(),
            attributes: Attributes::Export {
                target,
                mask,
                compressed,
                done: bit(word, 11),
                valid_mask: bit(word, 12),
            },
        };
        let (count, ty) = if compressed {
            self.reserved(matches!(mask, 0 | 3 | 12 | 15))?;
            (2, Type::V2B16)
        } else {
            (4, Type::B32)
        };
        for index in 0..count {
            let enabled = if compressed {
                mask >> (index * 2) & 3 != 0
            } else {
                mask >> index & 1 != 0
            };
            let operand = if enabled {
                self.vector(bits(second, index * 8, 8), ty)?
            } else {
                Operand::new(Value::Undefined, ty)
            };
            out.sources.push(operand.role(Role::Data));
        }
        self.finish(out)
    }
}

fn half(mut operand: Operand, row: &Row) -> Operand {
    if row.traits.has(Traits::HIGH) {
        operand.modifiers.select = Select::Half(Half::High);
    }
    operand
}
