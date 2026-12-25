use sxng_raytracing::{Error, build::Build, host};

pub const TOP: u32 = 0;
pub const BOTTOM: u32 = 1;
pub const ARRAY: u32 = 0;
pub const POINTERS: u32 = 1;
pub const TRIANGLES: u32 = 0;
pub const BOXES: u32 = 1;

pub const INPUTS_SIZE: usize = 24;
pub const GEOMETRY_SIZE: usize = 56;

#[repr(align(8))]
struct Aligned([u8; INPUTS_SIZE]);

#[derive(Clone, Copy)]
pub struct Inputs {
    pub kind: u32,
    pub flags: u32,
    pub count: u32,
    pub layout: u32,
    pub descs: u64,
}

impl Inputs {
    pub fn bytes(&self) -> [u8; INPUTS_SIZE] {
        let mut bytes = [0; INPUTS_SIZE];
        put32(&mut bytes, 0, self.kind);
        put32(&mut bytes, 4, self.flags);
        put32(&mut bytes, 8, self.count);
        put32(&mut bytes, 12, self.layout);
        put64(&mut bytes, 16, self.descs);
        bytes
    }

    pub fn read(&self) -> Result<Build, Error> {
        let bytes = Aligned(self.bytes());
        unsafe { host::read_inputs(bytes.0.as_ptr().cast()) }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TriangleFields {
    pub flags: u32,
    pub transform: u64,
    pub index_format: u32,
    pub vertex_format: u32,
    pub index_count: u32,
    pub vertex_count: u32,
    pub indices: u64,
    pub vertices: u64,
    pub stride: u64,
}

pub fn triangles(fields: TriangleFields) -> [u8; GEOMETRY_SIZE] {
    let mut bytes = [0; GEOMETRY_SIZE];
    put32(&mut bytes, 0, TRIANGLES);
    put32(&mut bytes, 4, fields.flags);
    put64(&mut bytes, 8, fields.transform);
    put32(&mut bytes, 16, fields.index_format);
    put32(&mut bytes, 20, fields.vertex_format);
    put32(&mut bytes, 24, fields.index_count);
    put32(&mut bytes, 28, fields.vertex_count);
    put64(&mut bytes, 32, fields.indices);
    put64(&mut bytes, 40, fields.vertices);
    put64(&mut bytes, 48, fields.stride);
    bytes
}

pub fn boxes(flags: u32, count: u64, address: u64, stride: u64) -> [u8; GEOMETRY_SIZE] {
    let mut bytes = [0xcc; GEOMETRY_SIZE];
    put32(&mut bytes, 0, BOXES);
    put32(&mut bytes, 4, flags);
    put64(&mut bytes, 8, count);
    put64(&mut bytes, 16, address);
    put64(&mut bytes, 24, stride);
    bytes
}

pub fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

pub fn words(desc: &[u8; GEOMETRY_SIZE]) -> Vec<u64> {
    let (words, _) = desc.as_chunks::<8>();
    words.iter().copied().map(u64::from_le_bytes).collect()
}

pub fn bottom(descs: &[[u8; GEOMETRY_SIZE]], flags: u32) -> Result<Build, Error> {
    let words: Vec<u64> = descs.iter().flat_map(words).collect();
    Inputs {
        kind: BOTTOM,
        flags,
        count: descs.len() as u32,
        layout: ARRAY,
        descs: words.as_ptr() as u64,
    }
    .read()
}
