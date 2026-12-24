mod image;
mod memory;
mod operand;
mod scalar;
mod vector;

use crate::error::{Error, ErrorKind, Section};
use crate::instruction::{Attributes, Instruction, Lanes, Operands, Output, WaveSize};
use crate::isa::{self, Encoding, Opcode, Row, Traits};

const fn bits(word: u32, first: u32, count: u32) -> u32 {
    word >> first & ((1 << count) - 1)
}

const fn bit(word: u32, at: u32) -> bool {
    word >> at & 1 != 0
}

pub(crate) struct Decoder<'a> {
    code: &'a [u8],
    wave: WaveSize,
    at: usize,
    words: usize,
    literal: Option<u32>,
}

impl<'a> Decoder<'a> {
    pub(crate) fn decode(code: &'a [u8], at: usize, wave: WaveSize) -> Result<Instruction, Error> {
        let mut decoder = Self {
            code,
            wave,
            at,
            words: 1,
            literal: None,
        };
        let word = decoder.word(0)?;
        match word >> 26 {
            0..=0x1f => match bits(word, 25, 6) {
                0x3f => decoder.vop1(word),
                0x3e => decoder.vopc(word),
                _ => decoder.vop2(word),
            },
            0x20..=0x2f => match bits(word, 23, 7) {
                0x7d => decoder.sop1(word),
                0x7e => decoder.sopc(word),
                0x7f => decoder.sopp(word),
                0x60..=0x7c => decoder.sopk(word),
                _ => decoder.sop2(word),
            },
            0x32 => decoder.vintrp(word),
            0x33 => decoder.vop3p(word),
            0x35 => decoder.vop3(word),
            0x36 => decoder.share(word),
            0x37 => decoder.flat(word),
            0x38 => decoder.untyped_buffer(word),
            0x3a => decoder.typed_buffer(word),
            0x3c => decoder.image(word),
            0x3d => decoder.scalar_memory(word),
            0x3e => decoder.export(word),
            _ => Err(decoder.error(ErrorKind::UnknownEncoding(word))),
        }
    }

    fn error(&self, kind: ErrorKind) -> Error {
        Error::new(Section::Program, self.at * 4, kind)
    }

    fn word(&self, index: usize) -> Result<u32, Error> {
        let start = (self.at + index) * 4;
        match self.code.get(start..start + 4) {
            Some(word) => Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]])),
            None => Err(self.error(ErrorKind::Truncated {
                needed: (index + 1) * 4,
                available: self.code.len().saturating_sub(self.at * 4),
            })),
        }
    }

    fn next(&mut self) -> Result<u32, Error> {
        let word = self.word(self.words)?;
        self.words += 1;
        Ok(word)
    }

    fn literal(&mut self) -> Result<u32, Error> {
        if let Some(literal) = self.literal {
            return Ok(literal);
        }
        let literal = self.next()?;
        self.literal = Some(literal);
        Ok(literal)
    }

    fn row(&self, encoding: Encoding, code: u32) -> Result<&'static Row, Error> {
        let code = code as u16;
        isa::row(encoding, code)
            .ok_or_else(|| self.error(ErrorKind::UnsupportedInstruction { encoding, code }))
    }

    fn reserved(&self, clear: bool) -> Result<(), Error> {
        if clear {
            Ok(())
        } else {
            Err(self.error(ErrorKind::ReservedBits))
        }
    }

    fn supported(&self, available: bool) -> Result<(), Error> {
        if available {
            Ok(())
        } else {
            Err(self.error(ErrorKind::UnsupportedModifier))
        }
    }

    fn start(&self, encoding: Encoding, table: Encoding, row: &Row) -> Instruction {
        Instruction {
            offset: (self.at * 4) as u32,
            size: 0,
            encoding,
            opcode: Opcode {
                encoding: table,
                code: row.code,
            },
            traits: row.traits,
            destinations: Operands::new(),
            sources: Operands::new(),
            output: Output::default(),
            lanes: Lanes::Own,
            attributes: Attributes::None,
        }
    }

    fn finish(&self, mut instruction: Instruction) -> Result<Instruction, Error> {
        instruction.size = (self.words * 4) as u8;
        Ok(instruction)
    }

    fn unsupported(&self, row: &Row, encoding: Encoding) -> Error {
        self.error(ErrorKind::UnsupportedInstruction {
            encoding,
            code: row.code,
        })
    }
}

const fn is_control(traits: Traits) -> bool {
    traits.has(Traits::CONTROL)
}
