use crate::error::{Error, ErrorKind, Location};
use miniz_oxide::inflate::decompress_to_vec_zlib_with_limit;
use shader_ir::{Container, FourCc, WaveSize};

const INDEX_AT: usize = 0x18;
const INDEX_MAGIC: [u8; 4] = *b"XDAT";
const INDEX_ENTRY: usize = 12;
const MAXIMUM_ENTRIES: u32 = 64;
const NATIVE_ENTRY: u32 = 0x0d;
const BLOCK_MAGIC: [u8; 4] = *b"XBCH";
const BLOCK_VERSION: u32 = 3;
const BLOCK_HEADER: usize = 24;
const PAYLOAD_MAGIC: [u8; 4] = *b"FSSM";
const PAYLOAD_VERSION: u32 = 0x101;
const PAYLOAD_HEADER: usize = 16;
const MAXIMUM_PAYLOAD: u64 = 16 << 20;
const GRAPHICS_STAGES: u64 = 6;
const ABSENT: u64 = 0xdead_beef_dead_beef;
const RECORD_BYTES: usize = 0x54;
const TABLE_ENTRY: usize = 20;
const MAXIMUM_TABLE: u32 = 256;
const MAXIMUM_ELEMENTS: u32 = 32;
const MAXIMUM_PATCH_WORDS: u32 = 10;
const COLOR_TARGETS: usize = 8;
const PATCH_FORMATS: usize = 10;
const FULL_FORMAT: usize = 9;
const NO_PATCH: u32 = u32::MAX;

const STAGES: [(HardwareStage, usize); 8] = [
    (HardwareStage::Local, 0x08),
    (HardwareStage::Hull, 0x10),
    (HardwareStage::Export, 0x18),
    (HardwareStage::Geometry, 0x20),
    (HardwareStage::Vertex, 0x28),
    (HardwareStage::Pixel, 0x30),
    (HardwareStage::Mesh, 0x48),
    (HardwareStage::Compute, 0x60),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HardwareStage {
    Local,
    Hull,
    Export,
    Geometry,
    Vertex,
    Pixel,
    Mesh,
    Compute,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParameterKind {
    Constants,
    View,
    Table,
    StaticSampler,
    ResourceHeap,
    SamplerHeap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Parameter {
    pub kind: ParameterKind,
    pub index: u8,
    pub first_word: u8,
    pub words: u32,
    pub table_offset: u32,
    pub register: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ResourceClass {
    Read,
    Sampler,
    Constant,
    Write,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Resource {
    pub class: ResourceClass,
    pub parameter: ParameterKind,
    pub index: u8,
    pub first_word: u8,
    pub table_offset: u32,
    pub register: u32,
    pub stride: u32,
    pub descriptor_words: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VertexInput {
    pub row: u8,
    pub mask: u8,
    pub register: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VertexOutput {
    pub row: u8,
    pub parameter: u8,
    pub half: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelInput {
    pub row: u8,
    pub mask: u8,
    pub attribute: u8,
    pub half: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StageState {
    Merged,
    Compute {
        resources: u32,
        thread_group: [u32; 3],
    },
    Vertex {
        inputs: Vec<VertexInput>,
        outputs: Vec<VertexOutput>,
    },
    Pixel {
        inputs: Vec<PixelInput>,
        enabled: u32,
        control: u32,
        color_mask: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeProgram {
    pub stage: HardwareStage,
    pub wave: WaveSize,
    pub vector_registers: u16,
    pub scalar_registers: u8,
    pub parameters: Vec<Parameter>,
    pub resources: Vec<Resource>,
    pub state: StageState,
    pub code: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Reader<'a> {
    data: &'a [u8],
    base: usize,
    location: Location,
}

impl<'a> Reader<'a> {
    const fn new(data: &'a [u8], location: Location) -> Self {
        Self {
            data,
            base: 0,
            location,
        }
    }

    const fn error(&self, at: usize, kind: ErrorKind) -> Error {
        Error {
            location: self.location,
            offset: self.base + at,
            kind,
        }
    }

    fn bytes(&self, at: usize, size: usize) -> Result<&'a [u8], Error> {
        at.checked_add(size)
            .and_then(|end| self.data.get(at..end))
            .ok_or_else(|| {
                self.error(
                    at,
                    ErrorKind::Truncated {
                        needed: size,
                        available: self.data.len().saturating_sub(at),
                    },
                )
            })
    }

    fn array<const N: usize>(&self, at: usize) -> Result<[u8; N], Error> {
        let mut out = [0; N];
        out.copy_from_slice(self.bytes(at, N)?);
        Ok(out)
    }

    fn u32(&self, at: usize) -> Result<u32, Error> {
        self.array(at).map(u32::from_le_bytes)
    }

    fn u64(&self, at: usize) -> Result<u64, Error> {
        self.array(at).map(u64::from_le_bytes)
    }

    fn range(&self, at: usize, start: u64, size: u64) -> Result<&'a [u8], Error> {
        let invalid = |value| self.error(at, ErrorKind::InvalidSize(value));
        let from = usize::try_from(start).map_err(|_| invalid(start))?;
        let count = usize::try_from(size).map_err(|_| invalid(size))?;
        self.bytes(from, count).map_err(|error| Error {
            offset: self.base + at,
            ..error
        })
    }

    fn magic(&self, at: usize, expected: [u8; 4]) -> Result<(), Error> {
        let found = self.array(at)?;
        if found == expected {
            Ok(())
        } else {
            Err(self.error(at, ErrorKind::InvalidMagic(u32::from_le_bytes(found))))
        }
    }

    fn version(&self, at: usize, expected: u32) -> Result<(), Error> {
        match self.u32(at)? {
            version if version == expected => Ok(()),
            version => Err(self.error(at, ErrorKind::UnsupportedVersion(version))),
        }
    }

    fn count(&self, at: usize, maximum: u32) -> Result<usize, Error> {
        match self.u32(at)? {
            count if count <= maximum => Ok(count as usize),
            count => Err(self.error(at, ErrorKind::InvalidCount(count))),
        }
    }

    fn records<const N: usize>(&self, at: usize, count: usize) -> Result<Vec<[u8; N]>, Error> {
        Ok(self.bytes(at, count * N)?.as_chunks::<N>().0.to_vec())
    }
}

pub fn programs(container: &Container) -> Result<Vec<NativeProgram>, Error> {
    let part = container.require(FourCc::BYTECODE)?;
    let index = Reader {
        base: part.offset,
        ..Reader::new(part.data, Location::Index)
    };
    if part.data.get(INDEX_AT..INDEX_AT + 4) != Some(&INDEX_MAGIC) {
        return Err(index.error(INDEX_AT, ErrorKind::MissingIndex));
    }
    let count = index.count(INDEX_AT + 4, MAXIMUM_ENTRIES)?;
    let entries = index.u32(INDEX_AT + 8)? as usize;
    let mut programs = Vec::new();
    for entry in 0..count {
        let at = entries.saturating_add(entry * INDEX_ENTRY);
        if index.u32(at)? != NATIVE_ENTRY {
            continue;
        }
        let (start, size) = (index.u32(at + 4)?, index.u32(at + 8)?);
        let block = index.range(at + 4, start.into(), size.into())?;
        let payload = unpack(&Reader {
            base: part.offset + start as usize,
            ..Reader::new(block, Location::Block)
        })?;
        stages(&payload, &mut programs)?;
    }
    if programs.is_empty() {
        return Err(index.error(INDEX_AT, ErrorKind::MissingProgram));
    }
    Ok(programs)
}

fn unpack(block: &Reader) -> Result<Vec<u8>, Error> {
    block.magic(0, BLOCK_MAGIC)?;
    block.version(4, BLOCK_VERSION)?;
    let (packed, size) = (block.u64(8)?, block.u64(16)?);
    let stream = block.range(8, BLOCK_HEADER as u64, packed)?;
    if size > MAXIMUM_PAYLOAD {
        return Err(block.error(16, ErrorKind::InvalidSize(size)));
    }
    let data = decompress_to_vec_zlib_with_limit(stream, size as usize)
        .map_err(|_| block.error(BLOCK_HEADER, ErrorKind::InvalidCompression))?;
    if data.len() as u64 != size {
        return Err(block.error(16, ErrorKind::InvalidSize(size)));
    }
    let header = Reader::new(&data, Location::Payload);
    header.magic(0, PAYLOAD_MAGIC)?;
    header.version(4, PAYLOAD_VERSION)?;
    let payload = header.range(8, PAYLOAD_HEADER as u64, header.u64(8)?)?;
    Ok(payload.to_vec())
}

fn stages(payload: &[u8], programs: &mut Vec<NativeProgram>) -> Result<(), Error> {
    let reader = Reader::new(payload, Location::Payload);
    let count = reader.u64(0)?;
    if count != GRAPHICS_STAGES {
        return Err(reader.error(0, ErrorKind::InvalidSize(count)));
    }
    for (stage, at) in STAGES {
        let start = reader.u64(at)?;
        if start == ABSENT {
            continue;
        }
        let start = usize::try_from(start)
            .ok()
            .filter(|start| start.saturating_add(RECORD_BYTES) <= payload.len())
            .ok_or_else(|| reader.error(at, ErrorKind::InvalidSize(start)))?;
        let located = Reader {
            location: Location::Stage(stage),
            ..reader
        };
        programs.push(program(stage, &located, start)?);
    }
    Ok(())
}

fn program(stage: HardwareStage, payload: &Reader, start: usize) -> Result<NativeProgram, Error> {
    let code = payload.range(start, payload.u64(start)?, payload.u64(start + 8)?)?;
    let registers = payload.u32(start + 0x50)?;
    let table = |at: usize, count: usize| -> Result<Vec<(usize, [u8; TABLE_ENTRY])>, Error> {
        let count = payload.count(start + count, MAXIMUM_TABLE)?;
        if count == 0 {
            return Ok(Vec::new());
        }
        let first = payload.u64(start + at)?;
        let size = (count * TABLE_ENTRY) as u64;
        let entries = payload.range(start + at, first, size)?;
        Ok(entries
            .as_chunks::<TABLE_ENTRY>()
            .0
            .iter()
            .enumerate()
            .map(|(index, entry)| (first as usize + index * TABLE_ENTRY, *entry))
            .collect())
    };
    let word = |entry: &[u8; TABLE_ENTRY], at: usize| {
        u32::from_le_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]])
    };
    let kind = |at: usize, code: u32| {
        Ok(match code {
            0 => ParameterKind::Constants,
            1 => ParameterKind::View,
            3 => ParameterKind::Table,
            4 => ParameterKind::StaticSampler,
            5 => ParameterKind::ResourceHeap,
            6 => ParameterKind::SamplerHeap,
            _ => return Err(payload.error(at, ErrorKind::InvalidEnumeration(code))),
        })
    };
    let parameters = table(0x28, 0x38)?
        .iter()
        .map(|(at, entry)| {
            Ok(Parameter {
                kind: kind(*at, word(entry, 0))?,
                index: entry[17],
                first_word: entry[16],
                words: word(entry, 8),
                table_offset: word(entry, 4).saturating_mul(4),
                register: word(entry, 12),
            })
        })
        .collect::<Result<_, Error>>()?;
    let resources = table(0x30, 0x3c)?
        .iter()
        .map(|(at, entry)| {
            Ok(Resource {
                class: match entry[0] {
                    0 => ResourceClass::Read,
                    1 => ResourceClass::Sampler,
                    2 => ResourceClass::Constant,
                    3 => ResourceClass::Write,
                    code => {
                        return Err(payload.error(*at, ErrorKind::InvalidEnumeration(code.into())));
                    }
                },
                parameter: kind(*at + 1, entry[1].into())?,
                index: entry[18],
                first_word: entry[17],
                table_offset: word(entry, 4).saturating_mul(4),
                register: word(entry, 8),
                stride: word(entry, 12),
                descriptor_words: entry[16],
            })
        })
        .collect::<Result<_, Error>>()?;
    let mut code = code.to_vec();
    let state = match stage {
        HardwareStage::Compute => compute(payload, start + RECORD_BYTES)?,
        HardwareStage::Vertex => vertex(payload, start + RECORD_BYTES)?,
        HardwareStage::Pixel => pixel(payload, start + RECORD_BYTES, &mut code)?,
        _ => StageState::Merged,
    };
    Ok(NativeProgram {
        stage,
        wave: if payload.u32(start + 0x14)? & 0x20 != 0 {
            WaveSize::Wave32
        } else {
            WaveSize::Wave64
        },
        vector_registers: (registers & 0x3ff) as u16,
        scalar_registers: (registers >> 20) as u8,
        parameters,
        resources,
        state,
        code,
    })
}

fn compute(payload: &Reader, at: usize) -> Result<StageState, Error> {
    Ok(StageState::Compute {
        resources: payload.u32(at + 0x24)?,
        thread_group: [
            payload.u32(at + 0x28)?,
            payload.u32(at + 0x2c)?,
            payload.u32(at + 0x30)?,
        ],
    })
}

fn vertex(payload: &Reader, at: usize) -> Result<StageState, Error> {
    let inputs = payload.count(at + 0xc4, MAXIMUM_ELEMENTS)?;
    let outputs = payload.count(at + 0x188, MAXIMUM_ELEMENTS)?;
    Ok(StageState::Vertex {
        inputs: payload
            .records::<5>(at + 0x24, inputs)?
            .iter()
            .map(|&[_, row, mask, register, _]| VertexInput {
                row,
                mask: mask & 0xf,
                register,
            })
            .collect(),
        outputs: payload
            .records::<6>(at + 0xc8, outputs)?
            .iter()
            .map(|&[_, row, parameter, _, _, flags]| VertexOutput {
                row,
                parameter,
                half: flags & 3 != 0,
            })
            .collect(),
    })
}

fn pixel(payload: &Reader, at: usize, code: &mut [u8]) -> Result<StageState, Error> {
    let inputs = payload.count(at + 0x124, MAXIMUM_ELEMENTS)?;
    let words = payload.count(at + 0x148, MAXIMUM_PATCH_WORDS)?;
    for target in 0..COLOR_TARGETS {
        let patch = at + 0x14c + target * (4 + PATCH_FORMATS * MAXIMUM_PATCH_WORDS as usize * 4);
        let start = payload.u32(patch)?;
        if start == NO_PATCH || words == 0 {
            continue;
        }
        let source = patch + 4 + FULL_FORMAT * MAXIMUM_PATCH_WORDS as usize * 4;
        let source = payload.bytes(source, words * 4)?;
        (start as usize)
            .checked_mul(4)
            .and_then(|start| code.get_mut(start..start.checked_add(words * 4)?))
            .ok_or_else(|| payload.error(patch, ErrorKind::InvalidSize(start.into())))?
            .copy_from_slice(source);
    }
    Ok(StageState::Pixel {
        inputs: payload
            .records::<8>(at + 0x24, inputs)?
            .iter()
            .map(|&[_, row, mask, attribute, _, _, _, flags]| PixelInput {
                row,
                mask: mask & 0xf,
                attribute,
                half: flags & 0x18 != 0,
            })
            .collect(),
        enabled: payload.u32(at + 0x134)?,
        control: payload.u32(at + 0x138)?,
        color_mask: payload.u32(at + 0x13c)?,
    })
}
