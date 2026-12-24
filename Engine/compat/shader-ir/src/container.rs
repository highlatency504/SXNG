use crate::bytes::Reader;
use crate::error::{Error, ErrorKind, Section};
use crate::pipeline::Stage;
use std::fmt;

const HEADER_SIZE: usize = 32;
const PART_HEADER_SIZE: usize = 8;
const PROGRAM_HEADER_SIZE: usize = 24;
const BITCODE_HEADER_AT: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FourCc(pub [u8; 4]);

impl FourCc {
    pub const CONTAINER: Self = Self(*b"DXBC");
    pub const INPUT_SIGNATURE: Self = Self(*b"ISG1");
    pub const OUTPUT_SIGNATURE: Self = Self(*b"OSG1");
    pub const PATCH_SIGNATURE: Self = Self(*b"PSG1");
    pub const PIPELINE_STATE: Self = Self(*b"PSV0");
    pub const FEATURES: Self = Self(*b"SFI0");
    pub const ROOT_SIGNATURE: Self = Self(*b"RTS0");
    pub const BYTECODE: Self = Self(*b"DXIL");
    pub const HASH: Self = Self(*b"HASH");
}

impl fmt::Display for FourCc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.escape_ascii())
    }
}

impl fmt::Debug for FourCc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part<'a> {
    pub name: FourCc,
    pub offset: usize,
    pub data: &'a [u8],
}

impl<'a> Part<'a> {
    pub(crate) const fn reader(&self) -> Reader<'a> {
        Reader::new(self.data, self.offset, Section::Part(self.name))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bytecode<'a> {
    pub stage: Stage,
    pub model: (u8, u8),
    pub version: u32,
    pub offset: usize,
    pub data: &'a [u8],
}

#[derive(Clone, Debug)]
pub struct Container<'a> {
    digest: [u8; 16],
    size: usize,
    parts: Vec<Part<'a>>,
}

impl<'a> Container<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, Error> {
        let whole = Reader::new(data, 0, Section::Container);
        let magic = whole.u32(0)?;
        if magic != u32::from_le_bytes(FourCc::CONTAINER.0) {
            return Err(whole.error(0, ErrorKind::InvalidMagic(magic)));
        }
        let digest = whole.array(4)?;
        let (major, minor) = (whole.u16(20)?, whole.u16(22)?);
        if (major, minor) != (1, 0) {
            return Err(whole.error(20, ErrorKind::UnsupportedVersion { major, minor }));
        }
        let size = whole.u32(24)? as usize;
        let count = whole.u32(28)? as usize;
        if size < HEADER_SIZE {
            return Err(whole.error(24, ErrorKind::InvalidSize(size)));
        }
        let reader = Reader::new(whole.bytes(0, size)?, 0, Section::Container);
        let table = reader.records(HEADER_SIZE, count, 4)?;
        let body = HEADER_SIZE + table.len();
        let mut parts = Vec::with_capacity(count);
        let mut ranges = Vec::with_capacity(count);
        for (index, entry) in table.as_chunks::<4>().0.iter().enumerate() {
            let entry_at = HEADER_SIZE + index * 4;
            let at = u32::from_le_bytes(*entry) as usize;
            if at < body {
                return Err(reader.error(entry_at, ErrorKind::OverlappingPart));
            }
            let name = FourCc(reader.array(at)?);
            let length = reader.u32(at + 4)? as usize;
            let offset = at + PART_HEADER_SIZE;
            let data = reader.bytes(offset, length)?;
            parts.push(Part { name, offset, data });
            ranges.push((at, offset + length, entry_at));
        }
        ranges.sort_unstable();
        for pair in ranges.windows(2) {
            if pair[1].0 < pair[0].1 {
                return Err(reader.error(pair[1].2, ErrorKind::OverlappingPart));
            }
        }
        Ok(Self {
            digest,
            size,
            parts,
        })
    }

    pub const fn digest(&self) -> [u8; 16] {
        self.digest
    }

    pub const fn size(&self) -> usize {
        self.size
    }

    pub fn parts(&self) -> &[Part<'a>] {
        &self.parts
    }

    pub fn find(&self, name: FourCc) -> Result<Option<Part<'a>>, Error> {
        let mut matches = self.parts.iter().filter(|part| part.name == name);
        let first = matches.next().copied();
        match matches.next() {
            Some(second) => Err(Error::new(
                Section::Container,
                second.offset - PART_HEADER_SIZE,
                ErrorKind::DuplicatePart(name),
            )),
            None => Ok(first),
        }
    }

    pub fn require(&self, name: FourCc) -> Result<Part<'a>, Error> {
        self.find(name)?.ok_or(Error::new(
            Section::Container,
            HEADER_SIZE,
            ErrorKind::MissingPart(name),
        ))
    }

    pub fn features(&self) -> Result<Option<u64>, Error> {
        self.find(FourCc::FEATURES)?
            .map(|part| part.reader().array(0).map(u64::from_le_bytes))
            .transpose()
    }

    pub fn bytecode(&self) -> Result<Option<Bytecode<'a>>, Error> {
        let Some(part) = self.find(FourCc::BYTECODE)? else {
            return Ok(None);
        };
        let reader = part.reader();
        let program = reader.u32(0)?;
        let words = reader.u32(4)? as usize;
        let size = words
            .checked_mul(4)
            .filter(|&size| size >= PROGRAM_HEADER_SIZE)
            .ok_or_else(|| reader.error(4, ErrorKind::InvalidSize(words)))?;
        let reader = Reader::new(
            reader.bytes(0, size)?,
            part.offset,
            Section::Part(part.name),
        );
        let magic = reader.u32(BITCODE_HEADER_AT)?;
        if magic != u32::from_le_bytes(FourCc::BYTECODE.0) {
            return Err(reader.error(BITCODE_HEADER_AT, ErrorKind::InvalidMagic(magic)));
        }
        let version = reader.u32(12)?;
        let relative = reader.u32(16)? as usize;
        let length = reader.u32(20)? as usize;
        if relative < PROGRAM_HEADER_SIZE - BITCODE_HEADER_AT {
            return Err(reader.error(16, ErrorKind::InvalidSize(relative)));
        }
        let at = BITCODE_HEADER_AT
            .checked_add(relative)
            .ok_or_else(|| reader.error(16, ErrorKind::InvalidSize(relative)))?;
        let data = reader.bytes(at, length)?;
        let stage = Stage::from_code(program >> 16)
            .ok_or_else(|| reader.error(2, ErrorKind::InvalidEnumeration(program >> 16)))?;
        Ok(Some(Bytecode {
            stage,
            model: ((program >> 4 & 0xf) as u8, (program & 0xf) as u8),
            version,
            offset: part.offset + at,
            data,
        }))
    }
}
