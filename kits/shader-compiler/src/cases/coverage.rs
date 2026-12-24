use anyhow::{Context, Result};
use shader_compiler::Options;
use shader_compiler::shader::{
    Access, AtomicOperation, AtomicTarget, Barrier, Builtin, Component, Conversion, Dimension,
    Element, Interpolation, Operation, Register, Resource, ResourceId, ResourceKind, Sampling,
    Semantic, Stage, Terminator, Texel, Type, Unary, Value,
};
use shader_compiler::{Builder, compile};

use crate::Lab;
use crate::kernel::{Built, Kernel, access, bindings, word_of};

const DIMENSIONS: [Dimension; 9] = [
    Dimension::D1,
    Dimension::D2,
    Dimension::D2Multisample,
    Dimension::D3,
    Dimension::Cube,
    Dimension::D1Array,
    Dimension::D2Array,
    Dimension::D2MultisampleArray,
    Dimension::CubeArray,
];

const COMPONENTS: [Component; 4] = [
    Component::Float32,
    Component::Float16,
    Component::Signed32,
    Component::Unsigned32,
];

const fn ty(component: Component) -> Type {
    match component {
        Component::Float16 => Type::F16,
        Component::Float32 => Type::F32,
        Component::Signed32 | Component::Unsigned32 => Type::I32,
    }
}

struct Surface {
    b: Builder,
    registers: [u32; 3],
    results: Vec<Value>,
}

impl Surface {
    fn new(stage: Stage) -> Self {
        Self {
            b: Builder::new(stage),
            registers: [0, 1, 0],
            results: Vec::new(),
        }
    }

    fn texture(
        &mut self,
        dimension: Dimension,
        component: Component,
        access: Access,
    ) -> ResourceId {
        let class = usize::from(access != Access::Read);
        let register = self.registers[class];
        self.registers[class] += 1;
        self.b.resource(Resource {
            kind: ResourceKind::Texture {
                dimension,
                texel: Texel {
                    component,
                    count: if access == Access::Read { 4 } else { 1 },
                },
                access,
            },
            space: 2,
            register,
            count: Some(1),
        })
    }

    fn sampler(&mut self, comparison: bool) -> ResourceId {
        self.registers[2] += 1;
        self.b.resource(Resource {
            kind: ResourceKind::Sampler { comparison },
            space: 2,
            register: self.registers[2],
            count: Some(1),
        })
    }

    fn keep(&mut self, operation: Operation) -> Built<()> {
        let values = self.b.emit(operation)?;
        self.results.extend(values);
        Ok(())
    }

    fn sample(
        &mut self,
        (texture, sampler): (ResourceId, ResourceId),
        dimension: Dimension,
        sampling: Sampling,
        ty: Type,
    ) -> Built<()> {
        let half = self.b.float(0.5);
        let one = self.b.integer(1);
        let gathers = matches!(
            sampling,
            Sampling::Gather { .. } | Sampling::GatherCompare { .. }
        );
        let offsets = vec![one; dimension.offsets().into()];
        for offsets in [Vec::new(), offsets] {
            if gathers && dimension.is_cube() && !offsets.is_empty() {
                continue;
            }
            let operation = Operation::Sample {
                texture: access(&mut self.b, texture),
                sampler: access(&mut self.b, sampler),
                coordinates: vec![half; dimension.coordinates().into()],
                offsets,
                sampling: sampling.clone(),
                ty,
            };
            self.keep(operation)?;
        }
        Ok(())
    }

    fn textures(&mut self, implicit: bool) -> Built<()> {
        let plain = self.sampler(false);
        let comparison = self.sampler(true);
        let half = self.b.float(0.5);
        let one = self.b.float(1.0);
        let zero = self.b.integer(0);
        for dimension in DIMENSIONS {
            for component in COMPONENTS {
                let texture = self.texture(dimension, component, Access::Read);
                let sampled = access(&mut self.b, texture);
                let ty = ty(component);
                if !dimension.is_cube() {
                    self.keep(Operation::LoadTexture {
                        texture: sampled,
                        coordinates: vec![zero; dimension.coordinates().into()],
                        level: Some(zero),
                        ty,
                    })?;
                }
                self.keep(Operation::TextureSize {
                    texture: sampled,
                    level: (!dimension.is_multisample()).then_some(zero),
                })?;
                if dimension.is_multisample() {
                    continue;
                }
                let planar = dimension.gradients() == 2 || dimension.is_cube();
                if planar {
                    for component in 0..4 {
                        let sampling = Sampling::Gather { component };
                        self.sample((texture, plain), dimension, sampling, ty)?;
                    }
                }
                if !ty.is_float() {
                    continue;
                }
                let gradient = vec![half; dimension.gradients().into()];
                let mut modes = vec![
                    Sampling::Level(half),
                    Sampling::Gradient {
                        x: gradient.clone(),
                        y: gradient,
                        clamp: Some(one),
                    },
                ];
                if implicit {
                    for clamp in [None, Some(one)] {
                        modes.push(Sampling::Implicit { clamp });
                        modes.push(Sampling::Bias { bias: half, clamp });
                    }
                }
                for sampling in modes {
                    self.sample((texture, plain), dimension, sampling, ty)?;
                }
                if dimension == Dimension::D3 || component != Component::Float32 {
                    continue;
                }
                let mut modes = vec![Sampling::CompareLevelZero { reference: half }];
                if planar {
                    modes.push(Sampling::GatherCompare { reference: half });
                }
                if implicit {
                    for clamp in [None, Some(one)] {
                        modes.push(Sampling::Compare {
                            reference: half,
                            clamp,
                        });
                    }
                }
                for sampling in modes {
                    self.sample((texture, comparison), dimension, sampling, ty)?;
                }
            }
        }
        self.storage()
    }

    fn storage(&mut self) -> Built<()> {
        let zero = self.b.integer(0);
        for dimension in DIMENSIONS {
            if dimension.is_cube() || dimension.is_multisample() {
                continue;
            }
            for (component, coherent) in [
                (Component::Float32, false),
                (Component::Unsigned32, true),
                (Component::Signed32, false),
            ] {
                let texture = self.texture(dimension, component, Access::Write { coherent });
                let target = access(&mut self.b, texture);
                let coordinates = vec![zero; dimension.coordinates().into()];
                let ty = ty(component);
                let value = self.b.constant(ty, 0);
                self.b.emit(Operation::StoreTexture {
                    texture: target,
                    coordinates: coordinates.clone(),
                    values: [value; 4],
                })?;
                self.keep(Operation::LoadTexture {
                    texture: target,
                    coordinates: coordinates.clone(),
                    level: None,
                    ty,
                })?;
                if ty == Type::I32 {
                    self.keep(Operation::Atomic {
                        operation: AtomicOperation::Xor,
                        target: AtomicTarget::Resource {
                            access: target,
                            address: coordinates,
                        },
                        value: zero,
                    })?;
                }
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Built<Vec<u8>> {
        let (_, output, _) = bindings(&mut self.b);
        let buffer = access(&mut self.b, output);
        for (index, value) in std::mem::take(&mut self.results).into_iter().enumerate() {
            let value = word_of(&mut self.b, value)?;
            let address = self.b.integer(index as u32 * 4);
            self.b.emit(Operation::StoreBuffer {
                buffer,
                address: vec![address],
                values: vec![value],
            })?;
        }
        self.b.terminate(Terminator::Return);
        compile(&self.b.finish(), &Options::default())
    }
}

fn surfaces(stage: Stage, implicit: bool) -> Built<Vec<u8>> {
    let mut surface = Surface::new(stage);
    surface.textures(implicit)?;
    surface.finish()
}

fn element(
    semantic: Semantic,
    component: Component,
    columns: u8,
    register: Option<(u8, u8)>,
    interpolation: Interpolation,
) -> Element {
    Element {
        name: "VALUE".to_owned(),
        index: 0,
        semantic,
        component,
        columns,
        register: register.map(|(row, column)| Register { row, column }),
        interpolation,
    }
}

fn varyings() -> Vec<Element> {
    let (real, word) = (Component::Float32, Component::Unsigned32);
    let (linear, constant) = (Interpolation::Linear, Interpolation::Constant);
    let mut elements = vec![
        element(
            Semantic::Position,
            real,
            4,
            Some((0, 0)),
            Interpolation::LinearNoPerspective,
        ),
        element(Semantic::ClipDistance, real, 3, Some((1, 0)), linear),
        element(Semantic::CullDistance, real, 1, Some((1, 3)), linear),
        element(
            Semantic::RenderTargetArrayIndex,
            word,
            1,
            Some((2, 0)),
            constant,
        ),
        element(
            Semantic::ViewportArrayIndex,
            word,
            1,
            Some((2, 1)),
            constant,
        ),
    ];
    let modes = [
        Interpolation::Linear,
        Interpolation::LinearCentroid,
        Interpolation::LinearNoPerspective,
        Interpolation::LinearNoPerspectiveCentroid,
        Interpolation::LinearSample,
        Interpolation::LinearNoPerspectiveSample,
        Interpolation::Constant,
    ];
    for (index, mode) in modes.into_iter().enumerate() {
        elements.push(Element {
            index: index as u32,
            ..element(
                Semantic::Arbitrary,
                real,
                2,
                Some((index as u8 / 2 + 3, 0)),
                mode,
            )
        });
        if index % 2 == 1 {
            let last = elements.len() - 1;
            elements[last].register = Some(Register {
                row: index as u8 / 2 + 3,
                column: 2,
            });
            elements[last].interpolation = elements[last - 1].interpolation;
        }
    }
    for (index, mode) in modes.into_iter().enumerate() {
        elements.push(Element {
            name: "MODE".to_owned(),
            index: index as u32,
            ..element(
                Semantic::Arbitrary,
                real,
                4,
                Some((index as u8 + 8, 0)),
                mode,
            )
        });
    }
    elements
}

fn store(b: &mut Builder, elements: &[Element], source: Value) -> Built<()> {
    for (index, element) in elements.iter().enumerate() {
        let value = if element.component == Component::Float32 {
            source
        } else {
            b.convert(Conversion::Bitcast, source, Type::I32)?
        };
        for column in 0..element.columns {
            b.emit(Operation::StoreOutput {
                element: index as u32,
                column,
                value,
            })?;
        }
    }
    Ok(())
}

fn vertex() -> Built<Vec<u8>> {
    let mut b = Builder::new(Stage::Vertex);
    b.input(element(
        Semantic::Arbitrary,
        Component::Float32,
        3,
        Some((0, 0)),
        Interpolation::Undefined,
    ));
    let outputs = varyings();
    for element in &outputs {
        b.output(element.clone());
    }
    let source = b.value(Operation::LoadInput {
        element: 0,
        column: 1,
    })?;
    store(&mut b, &outputs, source)?;
    b.terminate(Terminator::Return);
    compile(&b.finish(), &Options::default())
}

fn pixel(depth: Semantic) -> Built<Vec<u8>> {
    let mut b = Builder::new(Stage::Pixel {
        early_depth_stencil: false,
    });
    let mut inputs = varyings();
    let word = Component::Unsigned32;
    let constant = Interpolation::Constant;
    inputs.push(element(
        Semantic::PrimitiveId,
        word,
        1,
        Some((20, 0)),
        constant,
    ));
    inputs.push(element(
        Semantic::IsFrontFace,
        word,
        1,
        Some((20, 1)),
        constant,
    ));
    for element in &inputs {
        b.input(element.clone());
    }
    let undefined = Interpolation::Undefined;
    let mut outputs = Vec::new();
    for index in 0..8 {
        outputs.push(Element {
            index,
            ..element(
                Semantic::Target,
                Component::Float32,
                4,
                Some((index as u8, 0)),
                undefined,
            )
        });
    }
    outputs.push(element(depth, Component::Float32, 1, None, undefined));
    outputs.push(element(Semantic::Coverage, word, 1, None, undefined));
    outputs.push(element(
        Semantic::StencilReference,
        word,
        1,
        None,
        undefined,
    ));
    for element in &outputs {
        b.output(element.clone());
    }
    let mut total = b.float(0.0);
    for (index, element) in inputs.iter().enumerate() {
        let value = b.value(Operation::LoadInput {
            element: index as u32,
            column: element.columns - 1,
        })?;
        let value = if element.component == Component::Float32 {
            value
        } else {
            b.convert(Conversion::UnsignedToFloat, value, Type::F32)?
        };
        total = b.binary(shader_compiler::shader::Binary::Add, total, value)?;
    }
    for builtin in [Builtin::SampleIndex, Builtin::SampleCoverage] {
        let value = b.value(Operation::Builtin(builtin))?;
        let value = b.convert(Conversion::UnsignedToFloat, value, Type::F32)?;
        total = b.binary(shader_compiler::shader::Binary::Add, total, value)?;
    }
    for operation in [
        Unary::DerivativeCoarseX,
        Unary::DerivativeCoarseY,
        Unary::DerivativeFineX,
        Unary::DerivativeFineY,
    ] {
        total = b.unary(operation, total)?;
    }
    store(&mut b, &outputs, total)?;
    b.terminate(Terminator::Return);
    compile(&b.finish(), &Options::default())
}

fn constants() -> Built<Vec<u8>> {
    let mut kernel = Kernel::new(4)?;
    for ty in [
        Type::I16,
        Type::F16,
        Type::I32,
        Type::F32,
        Type::I64,
        Type::F64,
    ] {
        let buffer = kernel.access(kernel.constants);
        let row = kernel.number(1);
        for value in kernel
            .b
            .emit(Operation::LoadConstants { buffer, row, ty })?
        {
            kernel.write(value)?;
        }
    }
    for barrier in [
        [true, true, true, true],
        [true, false, false, true],
        [true, false, false, false],
        [false; 4],
        [false, true, false, false],
        [false, false, true, false],
        [false, false, false, true],
    ] {
        let [
            synchronize_group,
            global_resources,
            group_resources,
            shared_memory,
        ] = barrier;
        kernel.b.emit(Operation::Barrier(Barrier {
            synchronize_group,
            global_resources,
            group_resources,
            shared_memory,
        }))?;
    }
    kernel.finish(&Options::default())
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let compute = Stage::Compute {
        thread_group: [4, 4, 1],
    };
    let pixel_stage = Stage::Pixel {
        early_depth_stencil: false,
    };
    for (name, shader) in [
        ("surface-compute", surfaces(compute, true)),
        ("surface-vertex", surfaces(Stage::Vertex, false)),
        ("surface-pixel", surfaces(pixel_stage, true)),
        ("signature-vertex", vertex()),
        ("signature-depth", pixel(Semantic::Depth)),
        ("signature-depth-less", pixel(Semantic::DepthLessEqual)),
        (
            "signature-depth-greater",
            pixel(Semantic::DepthGreaterEqual),
        ),
        ("constant-types", constants()),
    ] {
        let shader = shader.with_context(|| format!("compile {name}"))?;
        lab.check(name, &shader)?;
    }
    Ok(())
}
