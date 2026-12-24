use miniz_oxide::deflate::compress_to_vec_zlib;

const RECORD: usize = 0x54;
const RECORDS: usize = 0x80;
const ABSENT: u64 = 0xdead_beef_dead_beef;
const PATCH_WORDS: usize = 10;
const PATCH_FORMATS: usize = 10;

pub const COMPUTE: usize = 0x60;
pub const VERTEX: usize = 0x28;
pub const PIXEL: usize = 0x30;
pub const MESH: usize = 0x48;

pub const CONSTANTS: u8 = 0;
pub const VIEW: u8 = 1;
pub const TABLE: u8 = 3;
pub const STATIC_SAMPLER: u8 = 4;
pub const RESOURCE_HEAP: u8 = 5;

pub const READ: u8 = 0;
pub const SAMPLER: u8 = 1;
pub const CONSTANT: u8 = 2;
pub const WRITE: u8 = 3;

#[derive(Clone, Copy)]
pub struct Parameter {
    pub kind: u8,
    pub index: u8,
    pub first: u8,
    pub words: u32,
    pub offset: u32,
}

#[derive(Clone, Copy)]
pub struct Resource {
    pub class: u8,
    pub kind: u8,
    pub index: u8,
    pub first: u8,
    pub offset: u32,
    pub register: u32,
    pub stride: u32,
}

#[derive(Clone)]
pub struct Patch {
    pub at: u32,
    pub code: Vec<u32>,
}

#[derive(Clone)]
pub enum State {
    Compute {
        resources: u32,
        group: [u32; 3],
    },
    Vertex {
        inputs: Vec<[u8; 5]>,
        outputs: Vec<[u8; 6]>,
    },
    Pixel {
        inputs: Vec<[u8; 8]>,
        enabled: u32,
        color_mask: u32,
        patches: Vec<Patch>,
    },
    Merged,
}

#[derive(Clone)]
pub struct Native {
    pub slot: usize,
    pub wave32: bool,
    pub parameters: Vec<Parameter>,
    pub resources: Vec<Resource>,
    pub state: State,
    pub code: Vec<u8>,
}

fn put(data: &mut Vec<u8>, at: usize, bytes: &[u8]) {
    data.resize(data.len().max(at + bytes.len()), 0);
    data[at..at + bytes.len()].copy_from_slice(bytes);
}

fn word(data: &mut Vec<u8>, at: usize, value: u32) {
    put(data, at, &value.to_le_bytes());
}

fn long(data: &mut Vec<u8>, at: usize, value: usize) {
    put(data, at, &(value as u64).to_le_bytes());
}

fn append(data: &mut Vec<u8>, bytes: &[u8]) -> usize {
    data.resize(data.len().next_multiple_of(16), 0);
    let at = data.len();
    data.extend(bytes);
    at
}

fn table(rows: impl Iterator<Item = [u8; 20]>) -> Vec<u8> {
    rows.flatten().collect()
}

pub fn payload(programs: &[Native]) -> Vec<u8> {
    let mut data = Vec::new();
    long(&mut data, 0, 6);
    for slot in (8..RECORDS).step_by(8) {
        put(&mut data, slot, &ABSENT.to_le_bytes());
    }
    for program in programs {
        let start = append(&mut data, &[]);
        long(&mut data, program.slot, start);
        state(&mut data, start + RECORD, &program.state);
        let code = append(&mut data, &program.code);
        let parameters = table(program.parameters.iter().map(|parameter| {
            let mut row = [0; 20];
            row[0] = parameter.kind;
            row[4..8].copy_from_slice(&(parameter.offset / 4).to_le_bytes());
            row[8..12].copy_from_slice(&parameter.words.to_le_bytes());
            row[16] = parameter.first;
            row[17] = parameter.index;
            row
        }));
        let resources = table(program.resources.iter().map(|resource| {
            let mut row = [0; 20];
            row[0] = resource.class;
            row[1] = resource.kind;
            row[4..8].copy_from_slice(&(resource.offset / 4).to_le_bytes());
            row[8..12].copy_from_slice(&resource.register.to_le_bytes());
            row[12..16].copy_from_slice(&resource.stride.to_le_bytes());
            row[16] = 4;
            row[17] = resource.first;
            row[18] = resource.index;
            row
        }));
        let (first, second) = (
            append(&mut data, &parameters),
            append(&mut data, &resources),
        );
        long(&mut data, start, code);
        long(&mut data, start + 0x08, program.code.len());
        word(&mut data, start + 0x14, u32::from(program.wave32) << 5);
        long(&mut data, start + 0x28, first);
        long(&mut data, start + 0x30, second);
        word(&mut data, start + 0x38, program.parameters.len() as u32);
        word(&mut data, start + 0x3c, program.resources.len() as u32);
        word(&mut data, start + 0x50, 64 | 96 << 20);
    }
    data
}

fn state(data: &mut Vec<u8>, at: usize, state: &State) {
    match state {
        State::Compute { resources, group } => {
            for (index, value) in [*resources].iter().chain(group).enumerate() {
                word(data, at + 0x24 + index * 4, *value);
            }
        }
        State::Vertex { inputs, outputs } => {
            put(data, at + 0x24, inputs.as_flattened());
            word(data, at + 0xc4, inputs.len() as u32);
            put(data, at + 0xc8, outputs.as_flattened());
            word(data, at + 0x188, outputs.len() as u32);
        }
        State::Pixel {
            inputs,
            enabled,
            color_mask,
            patches,
        } => {
            put(data, at + 0x24, inputs.as_flattened());
            word(data, at + 0x124, inputs.len() as u32);
            word(data, at + 0x134, *enabled);
            word(data, at + 0x138, 0);
            word(data, at + 0x13c, *color_mask);
            let size = patches.first().map_or(0, |patch| patch.code.len());
            word(data, at + 0x148, size as u32);
            for target in 0..8 {
                let start = at + 0x14c + target * (4 + PATCH_FORMATS * PATCH_WORDS * 4);
                let slot = |format: usize| start + 4 + format * PATCH_WORDS * 4;
                word(
                    data,
                    start,
                    patches.get(target).map_or(u32::MAX, |patch| patch.at),
                );
                for format in 0..PATCH_FORMATS {
                    for index in 0..PATCH_WORDS {
                        word(data, slot(format) + index * 4, u32::MAX);
                    }
                }
                for (index, value) in patches
                    .get(target)
                    .iter()
                    .flat_map(|patch| &patch.code)
                    .enumerate()
                {
                    word(data, slot(PATCH_FORMATS - 1) + index * 4, *value);
                }
            }
        }
        State::Merged => word(data, at + 0x24, 0),
    }
}

pub fn block(payload: &[u8]) -> Vec<u8> {
    let mut plain = b"FSSM".to_vec();
    word(&mut plain, 4, 0x101);
    long(&mut plain, 8, payload.len());
    plain.extend(payload);
    let packed = compress_to_vec_zlib(&plain, 6);
    let mut block = b"XBCH".to_vec();
    word(&mut block, 4, 3);
    long(&mut block, 8, packed.len());
    long(&mut block, 16, plain.len());
    block.extend(packed);
    block
}

pub fn part(blocks: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut data = vec![0; 0x18];
    data.extend(b"XDAT");
    word(&mut data, 0x1c, blocks.len() as u32);
    word(&mut data, 0x20, 0x24);
    let mut at = 0x24 + blocks.len() * 12;
    for (index, (kind, block)) in blocks.iter().enumerate() {
        for (field, value) in [*kind, at as u32, block.len() as u32]
            .into_iter()
            .enumerate()
        {
            word(&mut data, 0x24 + index * 12 + field * 4, value);
        }
        at += block.len();
    }
    for (_, block) in blocks {
        data.extend(block);
    }
    data
}
