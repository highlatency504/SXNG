use crate::shader::{
    Access, Analysis, AtomicTarget, Binary, Binding, BufferLayout, Conversion, Definition, Element,
    Operation, Resource, ResourceClass, ResourceKind, Semantic, Shader, Stage, Ternary, Type,
};

const LIMITED_UNORDERED_ACCESS: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Features {
    pub(super) doubles: bool,
    pub(super) double_extensions: bool,
    pub(super) early_depth_stencil: bool,
    pub(super) raw_buffers: bool,
    pub(super) native_half: bool,
    pub(super) vertex_array_index: bool,
    pub(super) stencil_reference: bool,
    pub(super) tiled_resources: bool,
    pub(super) typed_load_formats: bool,
    pub(super) many_unordered_access: bool,
    pub(super) unordered_access_everywhere: bool,
    pub(super) waves: bool,
    pub(super) wide_integers: bool,
    pub(super) resource_heap: bool,
    pub(super) sampler_heap: bool,
    pub(super) shared_memory: bool,
}

impl Features {
    pub(super) fn new(shader: &Shader, analysis: &Analysis) -> Self {
        let mut features = Self {
            early_depth_stencil: shader.stage
                == Stage::Pixel {
                    early_depth_stencil: true,
                },
            ..Self::default()
        };
        let mut writable = 0_u32;
        for resource in shader.resources.iter().filter_map(Resource::range) {
            if resource.kind.class() == ResourceClass::UnorderedAccess {
                writable = writable.saturating_add(resource.count.unwrap_or(u32::MAX));
            }
            features.raw_buffers |= matches!(
                resource.kind,
                ResourceKind::Buffer {
                    layout: BufferLayout::Raw | BufferLayout::Structured { .. },
                    ..
                }
            );
        }
        features.many_unordered_access = writable > LIMITED_UNORDERED_ACCESS;
        features.unordered_access_everywhere = writable > 0 && shader.stage == Stage::Vertex;
        let outputs = |semantic| {
            shader
                .outputs
                .iter()
                .any(|element: &Element| element.semantic == semantic)
        };
        features.vertex_array_index = shader.stage == Stage::Vertex
            && (outputs(Semantic::RenderTargetArrayIndex) || outputs(Semantic::ViewportArrayIndex));
        features.stencil_reference = outputs(Semantic::StencilReference);
        for element in shader.inputs.iter().chain(&shader.outputs) {
            features.native_half |= element.component.ty() == Type::F16;
        }
        for operation in analysis.operations(shader) {
            features.operation(shader, operation);
        }
        features
    }

    fn ty(&mut self, ty: Type) {
        self.native_half |= matches!(ty, Type::I16 | Type::F16);
        self.wide_integers |= ty == Type::I64;
        self.doubles |= ty == Type::F64;
    }

    fn operation(&mut self, shader: &Shader, operation: &Operation) {
        operation.operands(|value| self.ty(shader.ty(value)));
        self.waves |= operation.is_wave();
        self.shared_memory |= matches!(
            operation,
            Operation::LoadShared(_)
                | Operation::StoreShared { .. }
                | Operation::Atomic {
                    target: AtomicTarget::Shared(_),
                    ..
                }
                | Operation::CompareExchange {
                    target: AtomicTarget::Shared(_),
                    ..
                }
        );
        operation.resources(|access| {
            let resource = shader.resources[access.resource.0 as usize];
            if resource.binding == Binding::Heap {
                match resource.kind {
                    ResourceKind::Sampler { .. } => self.sampler_heap = true,
                    _ => self.resource_heap = true,
                }
            }
        });
        match operation {
            Operation::Convert(conversion, value, to) => {
                self.ty(*to);
                let integral = matches!(
                    conversion,
                    Conversion::FloatToSigned
                        | Conversion::FloatToUnsigned
                        | Conversion::SignedToFloat
                        | Conversion::UnsignedToFloat
                );
                self.double_extensions |=
                    integral && (*to == Type::F64 || shader.ty(*value) == Type::F64);
            }
            Operation::Binary(Binary::Divide, [value, _]) => {
                self.double_extensions |= shader.ty(*value) == Type::F64;
            }
            Operation::Ternary(Ternary::MultiplyAdd, [value, ..]) => {
                self.double_extensions |= shader.ty(*value) == Type::F64;
            }
            Operation::JoinDouble(_) => self.ty(Type::F64),
            Operation::LoadConstants { ty, .. } => self.ty(*ty),
            Operation::LoadBuffer { buffer, ty, .. }
            | Operation::LoadTexture {
                texture: buffer,
                ty,
                ..
            } => {
                self.ty(*ty);
                self.typed_load_formats |= match shader.resources[buffer.resource.0 as usize].kind {
                    ResourceKind::Buffer {
                        layout: BufferLayout::Typed(texel),
                        access: Access::Write { .. },
                    }
                    | ResourceKind::Texture {
                        texel,
                        access: Access::Write { .. },
                        ..
                    } => texel.count != 1 || texel.component.ty().bits() != 32,
                    _ => false,
                };
            }
            Operation::Sample { ty, sampling, .. } => {
                self.ty(*ty);
                self.tiled_resources |= sampling.clamp().is_some_and(|value| {
                    shader.values[value.0 as usize].definition != Definition::Constant(0)
                });
            }
            _ => {}
        }
    }

    pub(super) fn module_flags(&self) -> u64 {
        [
            (2, self.doubles),
            (3, self.early_depth_stencil),
            (4, self.raw_buffers),
            (5, self.native_half),
            (6, self.double_extensions),
            (9, self.vertex_array_index),
            (11, self.stencil_reference),
            (12, self.tiled_resources),
            (13, self.typed_load_formats),
            (15, self.many_unordered_access),
            (16, self.unordered_access_everywhere),
            (19, self.waves),
            (20, self.wide_integers),
            (23, self.native_half),
            (30, self.resource_heap),
            (31, self.sampler_heap),
        ]
        .into_iter()
        .fold(0, |flags, (bit, set)| flags | u64::from(set) << bit)
    }

    pub(super) fn container_flags(&self) -> u64 {
        [
            (0, self.doubles),
            (2, self.unordered_access_everywhere),
            (3, self.many_unordered_access),
            (5, self.double_extensions),
            (8, self.tiled_resources),
            (9, self.stencil_reference),
            (11, self.typed_load_formats),
            (13, self.vertex_array_index),
            (14, self.waves),
            (15, self.wide_integers),
            (18, self.native_half),
            (25, self.resource_heap),
            (26, self.sampler_heap),
        ]
        .into_iter()
        .fold(0, |flags, (bit, set)| flags | u64::from(set) << bit)
    }
}
