use super::features::Features;
use super::module::{MetadataId, MetadataRecord, Module, Operand, TypeId, TypeRecord};
use super::signature::{self, Usage};
use super::{DXIL_VERSION, ENTRY_NAME, SHADER_MODEL, VALIDATOR_VERSION};
use crate::options::Options;
use crate::shader::{
    Access, BindingRange, BufferLayout, Component, Element, Resource, ResourceClass, ResourceKind,
    Shader, Stage, Texel,
};

const RAW_BUFFER: u32 = 11;
const TYPED_BUFFER: u32 = 10;
const STRUCTURED_BUFFER: u32 = 12;
const CONSTANT_BUFFER: u32 = 13;
const SAMPLER: u32 = 14;

const UNORDERED_ACCESS: u32 = 1 << 12;
const COHERENT: u32 = 1 << 14;
const COMPARISON: u32 = 1 << 15;
const STRIDE_ALIGNMENT_AT: u32 = 8;
const MAXIMUM_ALIGNMENT: u32 = 15;

const FLAGS_TAG: i64 = 0;
const THREAD_GROUP_TAG: i64 = 4;
const WAVE_SIZE_TAG: i64 = 11;
const TEXEL_TAG: i64 = 0;
const STRIDE_TAG: i64 = 1;
const USAGE_TAG: i64 = 3;

impl ResourceKind {
    pub(super) const fn shape(self) -> u32 {
        match self {
            Self::ConstantBuffer { .. } => CONSTANT_BUFFER,
            Self::Sampler { .. } => SAMPLER,
            Self::Buffer { layout, .. } => match layout {
                BufferLayout::Raw => RAW_BUFFER,
                BufferLayout::Structured { .. } => STRUCTURED_BUFFER,
                BufferLayout::Typed(_) => TYPED_BUFFER,
            },
            Self::Texture { dimension, .. } => dimension.code(),
        }
    }
}

const fn access_flags(access: Access) -> u32 {
    match access {
        Access::Read => 0,
        Access::Write { coherent: false } => UNORDERED_ACCESS,
        Access::Write { coherent: true } => UNORDERED_ACCESS | COHERENT,
    }
}

fn texel_code(texel: Texel) -> u32 {
    u32::from(texel.component.code()) | u32::from(texel.count) << 8
}

pub(super) fn resource_properties(kind: ResourceKind) -> [u32; 2] {
    let shape = kind.shape();
    match kind {
        ResourceKind::ConstantBuffer { rows } => [shape, rows * 16],
        ResourceKind::Sampler { comparison: true } => [shape | COMPARISON, 0],
        ResourceKind::Sampler { comparison: false } => [shape, 0],
        ResourceKind::Buffer { layout, access } => {
            let flags = shape | access_flags(access);
            match layout {
                BufferLayout::Raw => [flags, 0],
                BufferLayout::Structured { stride } => {
                    let alignment = stride.trailing_zeros().min(MAXIMUM_ALIGNMENT);
                    [flags | alignment << STRIDE_ALIGNMENT_AT, stride]
                }
                BufferLayout::Typed(texel) => [flags, texel_code(texel)],
            }
        }
        ResourceKind::Texture { texel, access, .. } => {
            [shape | access_flags(access), texel_code(texel)]
        }
    }
}

pub(super) fn describe(
    module: &mut Module,
    shader: &Shader,
    options: &Options,
    features: &Features,
    usage: &Usage,
) {
    let version = |(major, minor): (u32, u32)| [i64::from(major), i64::from(minor)];
    let dxil = module.numbers(&version(DXIL_VERSION));
    let validator = module.numbers(&version(VALIDATOR_VERSION));
    let stage = module.text(stage_name(shader.stage));
    let model = version(SHADER_MODEL).map(|value| Some(module.number(32, value)));
    let model = module.node([Some(stage)].into_iter().chain(model));
    module.named.push(("dx.version", vec![dxil]));
    module.named.push(("dx.valver", vec![validator]));
    module.named.push(("dx.shaderModel", vec![model]));

    let resources = resources(module, shader);
    if let Some(resources) = resources {
        module.named.push(("dx.resources", vec![resources]));
    }
    let signatures = match shader.stage {
        Stage::Compute { .. } => None,
        _ => {
            dependencies(module, shader);
            let inputs = elements(module, &shader.inputs, &usage.inputs);
            let outputs = elements(module, &shader.outputs, &usage.outputs);
            Some(module.node([inputs, outputs, None]))
        }
    };
    let properties = properties(module, shader, options, features);
    let entry = entry(module);
    let name = module.text(ENTRY_NAME);
    let entry = module.node([Some(entry), Some(name), signatures, resources, properties]);
    module.named.push(("dx.entryPoints", vec![entry]));
}

const fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Compute { .. } => "cs",
        Stage::Vertex => "vs",
        Stage::Pixel { .. } => "ps",
    }
}

fn entry(module: &mut Module) -> MetadataId {
    let (function, ty) = {
        let void = module.ty(TypeRecord::Void);
        module.function(
            ENTRY_NAME.to_owned(),
            void,
            Vec::new(),
            super::module::Effects::Writes,
        )
    };
    let pointer = module.pointer(ty, 0);
    module.describe(MetadataRecord::Value(pointer, Operand::Function(function)))
}

fn properties(
    module: &mut Module,
    shader: &Shader,
    options: &Options,
    features: &Features,
) -> Option<MetadataId> {
    let mut items = Vec::new();
    let flags = features.module_flags();
    if flags != 0 {
        items.push(module.number(32, FLAGS_TAG));
        items.push(module.number(64, flags as i64));
    }
    if let Stage::Compute { thread_group } = shader.stage {
        items.push(module.number(32, THREAD_GROUP_TAG));
        items.push(module.numbers(&thread_group.map(i64::from)));
        if let Some(size) = options.wave_size {
            items.push(module.number(32, WAVE_SIZE_TAG));
            items.push(module.numbers(&[size.lanes().into()]));
        }
    }
    (!items.is_empty()).then(|| module.node(items.into_iter().map(Some)))
}

fn dependencies(module: &mut Module, shader: &Shader) {
    let inputs = signature::scalars(&shader.inputs);
    let outputs = signature::scalars(&shader.outputs);
    let mut words = vec![inputs, outputs];
    if outputs > 0 {
        let mask = signature::mask(&shader.outputs);
        for _ in 0..inputs {
            words.extend(&mask);
        }
    }
    let word = module.integer_type(32);
    let ty = module.ty(TypeRecord::Array {
        length: words.len() as u64,
        element: word,
    });
    let items = words
        .into_iter()
        .map(|value| module.integer(32, value.into()))
        .collect();
    let state = module.constant(ty, super::module::ConstantRecord::Aggregate(items));
    let state = module.describe(MetadataRecord::Value(ty, Operand::Constant(state)));
    let state = module.node([Some(state)]);
    module.named.push(("dx.viewIdState", vec![state]));
}

fn elements(module: &mut Module, elements: &[Element], usage: &[u8]) -> Option<MetadataId> {
    let nodes: Vec<_> = elements
        .iter()
        .zip(usage)
        .enumerate()
        .map(|(index, (element, &used))| Some(self::element(module, index, element, used)))
        .collect();
    (!nodes.is_empty()).then(|| module.node(nodes))
}

fn element(module: &mut Module, index: usize, element: &Element, used: u8) -> MetadataId {
    let name = element.semantic.system_name().unwrap_or(&element.name);
    let (row, column) = element.register.map_or((-1, -1), |register| {
        (i64::from(register.row), i64::from(register.column))
    });
    let items = [
        module.number(32, index as i64),
        module.text(name),
        module.number(8, element.component.code().into()),
        module.number(8, element.semantic.code().into()),
        module.numbers(&[element.index.into()]),
        module.number(8, element.interpolation.code().into()),
        module.number(32, 1),
        module.number(8, element.columns.into()),
        module.number(32, row),
        module.number(8, column),
    ];
    let extended = (used != 0).then(|| module.numbers(&[USAGE_TAG, used.into()]));
    module.node(items.into_iter().map(Some).chain([extended]))
}

fn resources(module: &mut Module, shader: &Shader) -> Option<MetadataId> {
    let ranges: Vec<_> = shader
        .resources
        .iter()
        .filter_map(Resource::range)
        .collect();
    if ranges.is_empty() {
        return None;
    }
    let groups = [
        ResourceClass::ShaderResource,
        ResourceClass::UnorderedAccess,
        ResourceClass::ConstantBuffer,
        ResourceClass::Sampler,
    ]
    .map(|class| {
        let nodes: Vec<_> = ranges
            .iter()
            .filter(|range| range.kind.class() == class)
            .enumerate()
            .map(|(index, range)| Some(resource(module, index, range)))
            .collect();
        (!nodes.is_empty()).then(|| module.node(nodes))
    });
    Some(module.node(groups))
}

fn resource(module: &mut Module, index: usize, resource: &BindingRange) -> MetadataId {
    let mut ty = resource_type(module, resource.kind);
    if resource.count != Some(1) {
        ty = module.ty(TypeRecord::Array {
            length: resource.count.unwrap_or(0).into(),
            element: ty,
        });
    }
    let pointer = module.pointer(ty, 0);
    let variable = module.undefined(pointer);
    let variable = module.describe(MetadataRecord::Value(pointer, Operand::Constant(variable)));
    let count = resource.count.map_or(-1, i64::from);
    let mut items = vec![
        module.number(32, index as i64),
        variable,
        module.text(""),
        module.number(32, resource.space.into()),
        module.number(32, resource.first.into()),
        module.number(32, count),
    ];
    let shape = i64::from(resource.kind.shape());
    let mut extended = None;
    match resource.kind {
        ResourceKind::ConstantBuffer { rows } => {
            items.push(module.number(32, i64::from(rows) * 16))
        }
        ResourceKind::Sampler { comparison } => items.push(module.number(32, comparison.into())),
        ResourceKind::Buffer { access, .. } | ResourceKind::Texture { access, .. } => {
            items.push(module.number(32, shape));
            match access {
                Access::Read => items.push(module.number(32, 0)),
                Access::Write { coherent } => {
                    for flag in [coherent, false, false] {
                        items.push(module.number(1, flag.into()));
                    }
                }
            }
            extended = match resource.kind {
                ResourceKind::Buffer {
                    layout: BufferLayout::Raw,
                    ..
                } => None,
                ResourceKind::Buffer {
                    layout: BufferLayout::Structured { stride },
                    ..
                } => Some(module.numbers(&[STRIDE_TAG, stride.into()])),
                ResourceKind::Buffer {
                    layout: BufferLayout::Typed(texel),
                    ..
                }
                | ResourceKind::Texture { texel, .. } => {
                    Some(module.numbers(&[TEXEL_TAG, texel.component.code().into()]))
                }
                _ => None,
            };
        }
    }
    module.node(items.into_iter().map(Some).chain([extended]))
}

fn resource_type(module: &mut Module, kind: ResourceKind) -> TypeId {
    let word = module.integer_type(32);
    match kind {
        ResourceKind::Sampler { comparison: false } => {
            module.structure("struct.SamplerState", vec![word])
        }
        ResourceKind::Sampler { comparison: true } => {
            module.structure("struct.SamplerComparisonState", vec![word])
        }
        ResourceKind::ConstantBuffer { rows } => {
            let row = vector(module, Component::Unsigned32, 4);
            let array = module.ty(TypeRecord::Array {
                length: rows.into(),
                element: row,
            });
            module.structure(format!("constants.{rows}"), vec![array])
        }
        ResourceKind::Buffer { layout, access } => {
            let prefix = if access == Access::Read { "" } else { "RW" };
            match layout {
                BufferLayout::Raw => {
                    module.structure(format!("struct.{prefix}ByteAddressBuffer"), vec![word])
                }
                BufferLayout::Structured { stride } => {
                    let words = module.ty(TypeRecord::Array {
                        length: u64::from(stride / 4),
                        element: word,
                    });
                    let record = module.structure(format!("struct.record.{stride}"), vec![words]);
                    module.structure(
                        format!("class.{prefix}StructuredBuffer<record.{stride}>"),
                        vec![record],
                    )
                }
                BufferLayout::Typed(texel) => typed(module, &format!("{prefix}Buffer"), texel),
            }
        }
        ResourceKind::Texture {
            dimension,
            texel,
            access,
        } => {
            let prefix = if access == Access::Read { "" } else { "RW" };
            typed(
                module,
                &format!("{prefix}Texture{}", dimension.code()),
                texel,
            )
        }
    }
}

fn vector(module: &mut Module, component: Component, length: u8) -> TypeId {
    let element = module.scalar(component.ty());
    module.ty(TypeRecord::Vector {
        length: length.into(),
        element,
    })
}

fn typed(module: &mut Module, name: &str, texel: Texel) -> TypeId {
    let field = if texel.count == 1 {
        module.scalar(texel.component.ty())
    } else {
        vector(module, texel.component, texel.count)
    };
    module.structure(
        format!(
            "class.{name}<vector<{:?}, {}> >",
            texel.component, texel.count
        ),
        vec![field],
    )
}
