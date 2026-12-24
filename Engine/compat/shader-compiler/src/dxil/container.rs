use super::features::Features;
use super::signature::{self, Usage};
use super::{DXIL_VERSION, ENTRY_NAME, SHADER_MODEL, digest};
use crate::options::Options;
use crate::shader::{
    Access, BufferLayout, Builtin, Element, Operation, Resource, ResourceClass, ResourceKind,
    Semantic, Shader, Stage,
};

const DIGEST_AT: usize = 4;
const DIGESTED_AT: usize = 20;
const SIZE_AT: usize = 24;
const PART_HEADER: usize = 8;
const UNALLOCATED: u32 = u32::MAX;
const RUNTIME_SIZE: u32 = 52;
const BINDING_SIZE: u32 = 24;
const ELEMENT_SIZE: u32 = 16;
const SIGNATURE_ELEMENT_SIZE: usize = 32;
const BITCODE_OFFSET: u32 = 16;
const PROGRAM_HEADER: usize = 24;

trait Put {
    fn put(&mut self, value: u32);
    fn pad(&mut self);
}

impl Put for Vec<u8> {
    fn put(&mut self, value: u32) {
        self.extend(value.to_le_bytes());
    }

    fn pad(&mut self) {
        self.resize(self.len().next_multiple_of(4), 0);
    }
}

pub(super) fn write(
    shader: &Shader,
    options: &Options,
    features: &Features,
    usage: &Usage,
    bitcode: &[u8],
) -> Vec<u8> {
    let parts = [
        (*b"SFI0", features.container_flags().to_le_bytes().to_vec()),
        (*b"ISG1", elements(&shader.inputs, &usage.inputs, true)),
        (*b"OSG1", elements(&shader.outputs, &usage.outputs, false)),
        (*b"PSV0", runtime(shader, options)),
        (*b"DXIL", program(shader.stage, bitcode)),
    ];
    let mut out = b"DXBC".to_vec();
    out.extend([0; 16]);
    out.extend([1, 0, 0, 0]);
    out.put(0);
    out.put(parts.len() as u32);
    let mut at = out.len() + parts.len() * 4;
    for (_, data) in &parts {
        out.put(at as u32);
        at += PART_HEADER + data.len();
    }
    for (name, data) in &parts {
        out.extend(name);
        out.put(data.len() as u32);
        out.extend(data);
    }
    let size = out.len() as u32;
    out[SIZE_AT..SIZE_AT + 4].copy_from_slice(&size.to_le_bytes());
    let digest = digest::container(&out[DIGESTED_AT..]);
    out[DIGEST_AT..DIGESTED_AT].copy_from_slice(&digest);
    out
}

const fn stage_code(stage: Stage) -> u32 {
    match stage {
        Stage::Pixel { .. } => 0,
        Stage::Vertex => 1,
        Stage::Compute { .. } => 5,
    }
}

fn program(stage: Stage, bitcode: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROGRAM_HEADER + bitcode.len());
    out.put(stage_code(stage) << 16 | SHADER_MODEL.0 << 4 | SHADER_MODEL.1);
    out.put(((PROGRAM_HEADER + bitcode.len()) / 4) as u32);
    out.extend(b"DXIL");
    out.put(DXIL_VERSION.0 << 8 | DXIL_VERSION.1);
    out.put(BITCODE_OFFSET);
    out.put(bitcode.len() as u32);
    out.extend(bitcode);
    out
}

fn name(element: &Element) -> &str {
    element.semantic.system_name().unwrap_or(&element.name)
}

fn elements(elements: &[Element], usage: &[u8], input: bool) -> Vec<u8> {
    let mut sorted: Vec<_> = elements.iter().zip(usage).collect();
    sorted.sort_by_key(|(element, _)| {
        element
            .register
            .map_or((u8::MAX, 0), |register| (register.row, register.column))
    });
    let mut out = Vec::new();
    out.put(elements.len() as u32);
    out.put(PART_HEADER as u32);
    let table = PART_HEADER + elements.len() * SIGNATURE_ELEMENT_SIZE;
    let mut names: Vec<u8> = Vec::new();
    let mut offsets: Vec<(&str, usize)> = Vec::new();
    for (element, used) in sorted {
        let name = name(element);
        let offset = match offsets.iter().find(|(known, _)| *known == name) {
            Some(&(_, offset)) => offset,
            None => {
                let offset = table + names.len();
                names.extend(name.bytes().chain([0]));
                offsets.push((name, offset));
                offset
            }
        };
        let column = element.register.map_or(0, |register| register.column);
        let used = used << column;
        out.put(0);
        out.put(offset as u32);
        out.put(element.index);
        out.put(element.semantic.system_value());
        out.put(element.component.register_code().into());
        out.put(
            element
                .register
                .map_or(UNALLOCATED, |register| register.row.into()),
        );
        out.push(((1 << element.columns) - 1) << column);
        out.push(if input { used } else { !used & 0xf });
        out.extend([0; 2]);
        out.put(0);
    }
    out.extend(names);
    out.pad();
    out
}

fn runtime(shader: &Shader, options: &Options) -> Vec<u8> {
    let mut out = Vec::new();
    out.put(RUNTIME_SIZE);
    out.extend(stage_state(shader));
    let lanes = options
        .wave_size
        .map_or([0, u32::MAX], |size| [size.lanes(); 2]);
    lanes.into_iter().for_each(|limit| out.put(limit));
    out.push(stage_code(shader.stage) as u8);
    out.extend([0; 3]);
    let inputs = signature::vectors(&shader.inputs);
    let outputs = signature::vectors(&shader.outputs);
    out.extend([
        shader.inputs.len() as u8,
        shader.outputs.len() as u8,
        0,
        inputs as u8,
        outputs as u8,
        0,
        0,
        0,
    ]);
    let threads = match shader.stage {
        Stage::Compute { thread_group } => thread_group,
        _ => [0; 3],
    };
    threads.into_iter().for_each(|size| out.put(size));
    let tables = Tables::new(shader);
    out.put(tables.entry);
    bindings(&mut out, &shader.resources);
    tables.write(&mut out);
    if inputs > 0 && outputs > 0 {
        let mut mask = signature::mask(&shader.outputs);
        mask.resize(outputs.div_ceil(8) as usize, 0);
        let used = signature::scalars(&shader.inputs);
        for scalar in 0..inputs * 4 {
            for &word in &mask {
                out.put(if scalar < used { word } else { 0 });
            }
        }
    }
    out
}

fn stage_state(shader: &Shader) -> [u8; 16] {
    let mut state = [0; 16];
    match shader.stage {
        Stage::Vertex => {
            state[0] = shader
                .outputs
                .iter()
                .any(|element| element.semantic == Semantic::Position)
                .into();
        }
        Stage::Pixel { .. } => {
            state[0] = shader
                .outputs
                .iter()
                .any(|element| {
                    matches!(
                        element.semantic,
                        Semantic::Depth | Semantic::DepthLessEqual | Semantic::DepthGreaterEqual
                    )
                })
                .into();
            let samples = shader.blocks.iter().any(|block| {
                block.instructions.iter().any(|instruction| {
                    matches!(
                        instruction.operation,
                        Operation::Builtin(Builtin::SampleIndex)
                    )
                })
            }) || shader.inputs.iter().any(|element| {
                matches!(
                    element.interpolation,
                    crate::shader::Interpolation::LinearSample
                        | crate::shader::Interpolation::LinearNoPerspectiveSample
                )
            });
            state[1] = samples.into();
        }
        Stage::Compute { .. } => {}
    }
    state
}

const fn binding_code(kind: ResourceKind) -> u32 {
    match kind {
        ResourceKind::Sampler { .. } => 1,
        ResourceKind::ConstantBuffer { .. } => 2,
        ResourceKind::Buffer { layout, access } => {
            let base = match access {
                Access::Read => 3,
                Access::Write { .. } => 6,
            };
            base + match layout {
                BufferLayout::Typed(_) => 0,
                BufferLayout::Raw => 1,
                BufferLayout::Structured { .. } => 2,
            }
        }
        ResourceKind::Texture { access, .. } => match access {
            Access::Read => 3,
            Access::Write { .. } => 6,
        },
    }
}

fn bindings(out: &mut Vec<u8>, resources: &[Resource]) {
    out.put(resources.len() as u32);
    if resources.is_empty() {
        return;
    }
    out.put(BINDING_SIZE);
    for class in [
        ResourceClass::ConstantBuffer,
        ResourceClass::Sampler,
        ResourceClass::ShaderResource,
        ResourceClass::UnorderedAccess,
    ] {
        for resource in resources
            .iter()
            .filter(|resource| resource.kind.class() == class)
        {
            out.put(binding_code(resource.kind));
            out.put(resource.space);
            out.put(resource.register);
            out.put(
                resource
                    .count
                    .map_or(u32::MAX, |count| resource.register + (count - 1)),
            );
            out.put(resource.kind.shape());
            out.put(0);
        }
    }
}

struct Tables {
    names: Vec<u8>,
    entry: u32,
    indices: Vec<u32>,
    records: Vec<u8>,
}

impl Tables {
    fn new(shader: &Shader) -> Self {
        let mut tables = Self {
            names: vec![0],
            entry: 0,
            indices: Vec::new(),
            records: Vec::new(),
        };
        for element in shader.inputs.iter().chain(&shader.outputs) {
            tables.element(element);
        }
        tables.entry = tables.name(ENTRY_NAME);
        tables.names.pad();
        tables
    }

    fn name(&mut self, name: &str) -> u32 {
        let mut key = name.as_bytes().to_vec();
        key.push(0);
        let at = find(&self.names, &key).unwrap_or_else(|| {
            self.names.extend(&key);
            self.names.len() - key.len()
        });
        at as u32
    }

    fn index(&mut self, index: u32) -> u32 {
        let found = self.indices.iter().position(|&known| known == index);
        let at = found.unwrap_or_else(|| {
            self.indices.push(index);
            self.indices.len() - 1
        });
        at as u32
    }

    fn element(&mut self, element: &Element) {
        let name = if element.semantic == Semantic::Arbitrary {
            self.name(&element.name)
        } else {
            0
        };
        let index = self.index(element.index);
        let (row, column) = element
            .register
            .map_or((0, 0), |register| (register.row, register.column));
        self.records.put(name);
        self.records.put(index);
        self.records.extend([
            1,
            row,
            element.columns | column << 4 | u8::from(element.register.is_some()) << 6,
            element.semantic.code(),
            element.component.register_code(),
            element.interpolation.code(),
            0,
            0,
        ]);
    }

    fn write(self, out: &mut Vec<u8>) {
        out.put(self.names.len() as u32);
        out.extend(self.names);
        out.put(self.indices.len() as u32);
        self.indices.into_iter().for_each(|index| out.put(index));
        if !self.records.is_empty() {
            out.put(ELEMENT_SIZE);
            out.extend(self.records);
        }
    }
}

fn find(names: &[u8], key: &[u8]) -> Option<usize> {
    (0..names.len()).find(|&at| (at == 0 || names[at - 1] == 0) && names[at..].starts_with(key))
}
