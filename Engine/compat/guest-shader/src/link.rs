use crate::error::{Error, ErrorKind, Location};
use crate::native::{
    HardwareStage, NativeProgram, Parameter, ParameterKind, PixelInput, Resource, ResourceClass,
    StageState, VertexInput, VertexOutput,
};
use shader_compiler::shader::{Axis, Component, Element, Interpolation, Register, Semantic, Stage};
use shader_ir::pipeline::{Binding, BindingClass, BindingShape};
use shader_ir::signature::{ComponentType, SystemValue};
use shader_ir::{Container, FourCc, Pipeline, Signature};
use shader_translator::Environment;
use shader_translator::environment::{
    BarycentricMode, DescriptorRange, Input, MAXIMUM_USER_DATA, Output, Packing, Region, RootKind,
    ScalarInput, Slot, VectorInput, View,
};
use shader_translator::interface::RootView;

const PROGRAM_REGISTERS: u32 = 256;
const RESOURCE_BYTES: u32 = 32;
const SHARED_GRANULE: u32 = 512;
const COLOR_TARGETS: u32 = 8;
const LINEAR: u8 = 2;
const PIXEL_REGISTERS: u32 = 16;
const PIXEL_BARYCENTRICS: [BarycentricMode; 6] = [
    BarycentricMode::Sample,
    BarycentricMode::Center,
    BarycentricMode::Centroid,
    BarycentricMode::LinearSample,
    BarycentricMode::LinearCenter,
    BarycentricMode::LinearCentroid,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Constants,
    View(RootView),
    Table { offset: u32 },
    ResourceHeap,
    SamplerHeap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RootBinding {
    pub parameter: u8,
    pub first_word: u8,
    pub words: u8,
    pub source: Source,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linkage {
    pub environment: Environment,
    pub bindings: Vec<RootBinding>,
}

pub const fn program_register(stage: HardwareStage) -> u32 {
    PROGRAM_REGISTERS + stage as u32
}

pub fn link(
    container: &Container,
    program: &NativeProgram,
    typed: &dyn Fn(&Binding) -> Component,
) -> Result<Linkage, Error> {
    let pipeline = Pipeline::parse(&container.require(FourCc::PIPELINE_STATE)?)?;
    let linker = Linker {
        container,
        program,
        pipeline,
        typed,
    };
    let mut linkage = linker.root()?;
    let environment = &mut linkage.environment;
    match &program.state {
        StageState::Compute {
            resources,
            thread_group,
        } => linker.compute(environment, *resources, *thread_group)?,
        StageState::Vertex { inputs, outputs } => linker.vertex(environment, inputs, outputs)?,
        StageState::Pixel {
            inputs,
            enabled,
            control,
            color_mask,
        } => linker.pixel(environment, inputs, [*enabled, *control, *color_mask])?,
        StageState::Merged => return Err(linker.error(ErrorKind::UnsupportedStage)),
    }
    Ok(linkage)
}

struct Linker<'a> {
    container: &'a Container<'a>,
    program: &'a NativeProgram,
    pipeline: Pipeline<'a>,
    typed: &'a dyn Fn(&Binding) -> Component,
}

impl Linker<'_> {
    const fn error(&self, kind: ErrorKind) -> Error {
        Error {
            location: Location::Stage(self.program.stage),
            offset: 0,
            kind,
        }
    }

    fn root(&self) -> Result<Linkage, Error> {
        let mut environment = Environment::new(Stage::Vertex);
        environment.regions.push(Region::Memory {
            kind: RootKind::Read,
            register: program_register(self.program.stage),
        });
        environment.program = Some(0);
        let mut bindings: Vec<RootBinding> = Vec::new();
        let mut owners: Vec<Parameter> = Vec::new();
        for &parameter in &self.program.parameters {
            if parameter.kind == ParameterKind::StaticSampler && parameter.words == 0 {
                continue;
            }
            let first = usize::from(parameter.first_word);
            if parameter.kind == ParameterKind::StaticSampler {
                return Err(self.error(ErrorKind::UnsupportedParameter(parameter.kind)));
            }
            let words = occupied(&parameter);
            let end = u32::from(parameter.first_word).saturating_add(words);
            let shifted = parameter.kind == ParameterKind::Constants && parameter.table_offset > 0;
            if end > MAXIMUM_USER_DATA || parameter.words < words || shifted {
                return Err(self.error(ErrorKind::UnresolvedParameter {
                    word: parameter.first_word,
                }));
            }
            let shared = owners.iter().find(|other| {
                u32::from(other.first_word) < end
                    && u32::from(parameter.first_word)
                        < u32::from(other.first_word) + occupied(other)
            });
            if let Some(&other) = shared {
                if other.kind == ParameterKind::Table
                    && parameter.kind == ParameterKind::Table
                    && other.first_word == parameter.first_word
                    && other.index == parameter.index
                {
                    continue;
                }
                return Err(self.error(ErrorKind::ConflictingParameters {
                    first: other,
                    second: parameter,
                }));
            }
            owners.push(parameter);
            let scalars = &mut environment.scalars;
            scalars.resize(scalars.len().max(end as usize), None);
            let source = match parameter.kind {
                ParameterKind::Constants => {
                    for word in 0..words {
                        let index = u32::from(parameter.first_word) + word;
                        scalars[index as usize] = Some(ScalarInput::UserData(index));
                    }
                    Source::Constants
                }
                ParameterKind::View => {
                    let Some(view) = self.root_view(&parameter)? else {
                        owners.pop();
                        continue;
                    };
                    let region = environment.regions.len() as u16;
                    environment.regions.push(Region::Memory {
                        kind: view.kind,
                        register: view.register,
                    });
                    scalars[first] = Some(ScalarInput::PointerLow {
                        region,
                        user_data: None,
                    });
                    scalars[first + 1] = Some(ScalarInput::PointerHigh { region });
                    Source::View(view)
                }
                _ => {
                    let region = environment.regions.len() as u16;
                    environment.regions.push(self.table(&parameter)?);
                    scalars[first] = Some(ScalarInput::PointerLow {
                        region,
                        user_data: Some(parameter.first_word.into()),
                    });
                    match parameter.kind {
                        ParameterKind::ResourceHeap => Source::ResourceHeap,
                        ParameterKind::SamplerHeap => Source::SamplerHeap,
                        _ => Source::Table {
                            offset: parameter.table_offset,
                        },
                    }
                }
            };
            bindings.push(RootBinding {
                parameter: parameter.index,
                first_word: parameter.first_word,
                words: words as u8,
                source,
            });
        }
        Ok(Linkage {
            environment,
            bindings,
        })
    }

    fn used(&self, parameter: &Parameter) -> impl Iterator<Item = &Resource> {
        self.program.resources.iter().filter(move |resource| {
            resource.parameter == parameter.kind && resource.first_word == parameter.first_word
        })
    }

    fn root_view(&self, parameter: &Parameter) -> Result<Option<RootView>, Error> {
        let mut found = None;
        for resource in self.used(parameter) {
            let kind = match resource.class {
                ResourceClass::Constant => RootKind::Constant,
                ResourceClass::Read => RootKind::Read,
                ResourceClass::Write => RootKind::Write,
                ResourceClass::Sampler => {
                    return Err(self.unresolved(resource));
                }
            };
            if found.is_some_and(|found| found != kind) {
                return Err(self.unresolved(resource));
            }
            found = Some(kind);
        }
        Ok(found.map(|kind| RootView {
            kind,
            register: parameter.index.into(),
        }))
    }

    const fn unresolved(&self, resource: &Resource) -> Error {
        self.error(ErrorKind::UnresolvedResource {
            register: resource.register,
        })
    }

    fn table(&self, parameter: &Parameter) -> Result<Region, Error> {
        let samplers = parameter.kind == ParameterKind::SamplerHeap
            || self
                .used(parameter)
                .any(|resource| resource.class == ResourceClass::Sampler);
        if samplers {
            return match self
                .used(parameter)
                .find(|resource| resource.class != ResourceClass::Sampler)
            {
                Some(resource) => Err(self.unresolved(resource)),
                None => Ok(Region::Samplers),
            };
        }
        let mut ranges: Vec<DescriptorRange> = Vec::new();
        for resource in self.used(parameter) {
            let distance = resource
                .table_offset
                .checked_sub(parameter.table_offset)
                .filter(|distance| distance.is_multiple_of(RESOURCE_BYTES))
                .ok_or_else(|| self.unresolved(resource))?;
            ranges.push(DescriptorRange {
                first: distance / RESOURCE_BYTES,
                count: None,
                view: self.view(resource)?,
                writable: resource.class == ResourceClass::Write,
            });
        }
        ranges.sort_by_key(|range| range.first);
        for index in 1..ranges.len() {
            let next = ranges[index].first;
            let range = &mut ranges[index - 1];
            range.count = Some(next - range.first);
        }
        Ok(Region::Resources(ranges))
    }

    fn view(&self, resource: &Resource) -> Result<View, Error> {
        let class = |class| {
            use BindingClass::{
                ConstantBuffer, RawRead, RawWrite, Sampler, StructuredRead, StructuredWrite,
                StructuredWriteWithCounter, TypedRead, TypedWrite,
            };
            match class {
                Sampler => ResourceClass::Sampler,
                ConstantBuffer => ResourceClass::Constant,
                TypedRead | RawRead | StructuredRead => ResourceClass::Read,
                TypedWrite | RawWrite | StructuredWrite | StructuredWriteWithCounter => {
                    ResourceClass::Write
                }
            }
        };
        let mut found = None;
        for binding in &self.pipeline.bindings {
            if class(binding.class) != resource.class
                || !(binding.first..=binding.last).contains(&resource.register)
            {
                continue;
            }
            let view = match binding.shape {
                BindingShape::ConstantBuffer => View::Constant,
                BindingShape::RawBuffer => View::Raw,
                BindingShape::StructuredBuffer if resource.stride > 0 => View::Structured {
                    stride: resource.stride,
                },
                BindingShape::TextureCubeArray => View::TypedCubeArray((self.typed)(binding)),
                BindingShape::Texture1D
                | BindingShape::Texture2D
                | BindingShape::Texture2DMultisample
                | BindingShape::Texture3D
                | BindingShape::TextureCube
                | BindingShape::Texture1DArray
                | BindingShape::Texture2DArray
                | BindingShape::Texture2DMultisampleArray
                | BindingShape::TypedBuffer => View::Typed((self.typed)(binding)),
                _ => return Err(self.unresolved(resource)),
            };
            if found.is_some_and(|found| found != view) {
                return Err(self.unresolved(resource));
            }
            found = Some(view);
        }
        found.ok_or_else(|| self.unresolved(resource))
    }

    fn compute(
        &self,
        environment: &mut Environment,
        resources: u32,
        thread_group: [u32; 3],
    ) -> Result<(), Error> {
        let bit = |index: u32| resources >> index & 1 != 0;
        let user = (resources >> 1 & 0x1f) as usize;
        if bit(0) {
            return Err(self.error(ErrorKind::UnsupportedSystemRegister));
        }
        if environment.scalars.len() > user {
            return Err(self.error(ErrorKind::InvalidCount(user as u32)));
        }
        if self
            .pipeline
            .thread_group
            .is_some_and(|declared| declared != thread_group)
        {
            return Err(self.error(ErrorKind::InvalidCount(thread_group[0])));
        }
        environment.stage = Stage::Compute { thread_group };
        environment.scalars.resize(user, None);
        let axes = [Axis::X, Axis::Y, Axis::Z];
        for (index, axis) in axes.into_iter().enumerate() {
            if bit(7 + index as u32) {
                environment.scalars.push(Some(ScalarInput::GroupId(axis)));
            }
        }
        if bit(10) {
            environment.scalars.push(Some(ScalarInput::Unavailable));
        }
        let threads = (resources >> 11 & 3) as usize + 1;
        environment.vectors = axes
            .into_iter()
            .take(threads)
            .map(|axis| Some(VectorInput::GroupThreadId(axis)))
            .collect();
        environment.shared_bytes = (resources >> 15 & 0x1ff) * SHARED_GRANULE;
        Ok(())
    }

    fn elements(&self, name: FourCc) -> Result<Vec<Row>, Error> {
        let Some(part) = self.container.find(name)? else {
            return Ok(Vec::new());
        };
        let interfaces = if name == FourCc::INPUT_SIGNATURE {
            &self.pipeline.inputs
        } else {
            &self.pipeline.outputs
        };
        let mut rows = Vec::new();
        for element in Signature::parse(&part)?.elements() {
            let register = match element.register {
                Some(row) => Some(Register {
                    row: u8::try_from(row)
                        .map_err(|_| self.error(ErrorKind::MissingElement { row: u8::MAX }))?,
                    column: element.mask.trailing_zeros().min(3) as u8,
                }),
                None => None,
            };
            let interpolation = register.and_then(|register| {
                interfaces.iter().find_map(|interface| {
                    let (row, column) = interface.location?;
                    let rows = row..row.saturating_add(interface.rows.max(1));
                    let columns = column..column.saturating_add(interface.columns.max(1));
                    (rows.contains(&register.row) && columns.contains(&register.column))
                        .then_some(interface.interpolation)
                })
            });
            rows.push(Row {
                system: element.system_value,
                element: Element {
                    name: element.name.to_owned(),
                    index: element.index,
                    semantic: self.semantic(element.system_value)?,
                    component: self.component(element.component_type)?,
                    columns: element.mask.count_ones() as u8,
                    register,
                    interpolation: interpolate(interpolation.unwrap_or(LINEAR)),
                },
            });
        }
        Ok(rows)
    }

    const fn semantic(&self, value: SystemValue) -> Result<Semantic, Error> {
        Ok(match value {
            SystemValue::None => Semantic::Arbitrary,
            SystemValue::Position => Semantic::Position,
            SystemValue::VertexId => Semantic::VertexId,
            SystemValue::InstanceId => Semantic::InstanceId,
            SystemValue::IsFrontFace => Semantic::IsFrontFace,
            SystemValue::Target => Semantic::Target,
            SystemValue::Depth => Semantic::Depth,
            SystemValue::DepthLessEqual => Semantic::DepthLessEqual,
            SystemValue::DepthGreaterEqual => Semantic::DepthGreaterEqual,
            SystemValue::StencilReference => Semantic::StencilReference,
            SystemValue::Coverage => Semantic::Coverage,
            _ => return Err(self.error(ErrorKind::UnsupportedSemantic(value))),
        })
    }

    const fn component(&self, component: ComponentType) -> Result<Component, Error> {
        Ok(match component {
            ComponentType::Uint32 => Component::Unsigned32,
            ComponentType::Sint32 => Component::Signed32,
            ComponentType::Float32 => Component::Float32,
            _ => return Err(self.error(ErrorKind::UnsupportedComponent(component))),
        })
    }

    fn vertex(
        &self,
        environment: &mut Environment,
        inputs: &[VertexInput],
        outputs: &[VertexOutput],
    ) -> Result<(), Error> {
        environment.stage = Stage::Vertex;
        let rows = self.elements(FourCc::INPUT_SIGNATURE)?;
        let vectors = &mut environment.vectors;
        vectors.resize(4, Some(VectorInput::Unavailable));
        for (index, row) in rows.iter().enumerate() {
            let source = Some(VectorInput::Input {
                index: index as u32,
                column: 0,
            });
            match row.system {
                SystemValue::VertexId => vectors[0] = source,
                SystemValue::InstanceId => vectors[3] = source,
                _ => {}
            }
        }
        for input in inputs {
            let mut found = false;
            for (index, row) in rows.iter().enumerate() {
                let Some(start) = row.at(input.row) else {
                    continue;
                };
                for column in 0..row.element.columns {
                    if input.mask >> (start + column) & 1 == 0 {
                        continue;
                    }
                    found = true;
                    let target = usize::from(input.register) + usize::from(start + column);
                    vectors.resize(vectors.len().max(target + 1), None);
                    vectors[target] = Some(VectorInput::Input {
                        index: index as u32,
                        column,
                    });
                }
            }
            if !found && input.mask != 0 {
                return Err(self.error(ErrorKind::MissingElement { row: input.row }));
            }
        }
        environment.inputs = rows
            .into_iter()
            .map(|row| Input {
                element: row.element,
                attribute: None,
            })
            .collect();
        for row in self.elements(FourCc::OUTPUT_SIGNATURE)? {
            let slot = if row.system == SystemValue::Position {
                Slot::Position(0)
            } else {
                let output = outputs
                    .iter()
                    .find(|output| row.at(output.row).is_some())
                    .ok_or_else(|| {
                        self.error(ErrorKind::MissingElement {
                            row: row
                                .element
                                .register
                                .map_or(u8::MAX, |register| register.row),
                        })
                    })?;
                if output.half {
                    return Err(self.error(ErrorKind::UnsupportedPacking));
                }
                Slot::Parameter(output.parameter)
            };
            environment.outputs.push(Output {
                element: row.element,
                slot,
                packing: Packing::Float,
            });
        }
        Ok(())
    }

    fn pixel(
        &self,
        environment: &mut Environment,
        inputs: &[PixelInput],
        [enabled, control, color_mask]: [u32; 3],
    ) -> Result<(), Error> {
        environment.stage = Stage::Pixel {
            early_depth_stencil: control >> 12 & 1 != 0,
        };
        let rows = self.elements(FourCc::INPUT_SIGNATURE)?;
        let column = |system: SystemValue, column: u8| {
            rows.iter()
                .position(|row| row.system == system && column < row.element.columns)
                .map_or(VectorInput::Unavailable, |index| VectorInput::Input {
                    index: index as u32,
                    column,
                })
        };
        for bit in 0..PIXEL_REGISTERS {
            if enabled >> bit & 1 == 0 {
                continue;
            }
            let pair = |mode| {
                [
                    VectorInput::BarycentricI(mode),
                    VectorInput::BarycentricJ(mode),
                ]
            };
            let one;
            let two;
            let registers: &[VectorInput] = match bit {
                0..=2 | 4..=6 => {
                    two = pair(PIXEL_BARYCENTRICS[(bit - bit / 4) as usize]);
                    &two
                }
                3 => &[VectorInput::Unavailable; 3],
                8..=11 => {
                    one = [column(SystemValue::Position, bit as u8 - 8)];
                    &one
                }
                12 => {
                    one = [column(SystemValue::IsFrontFace, 0)];
                    &one
                }
                14 => &[VectorInput::SampleCoverage],
                _ => &[VectorInput::Unavailable],
            };
            environment
                .vectors
                .extend(registers.iter().map(|&input| Some(input)));
        }
        for row in rows {
            let entry = inputs.iter().find(|input| {
                row.at(input.row)
                    .is_some_and(|column| input.mask >> column & 1 != 0)
            });
            if entry.is_some_and(|input| input.half) {
                return Err(self.error(ErrorKind::UnsupportedPacking));
            }
            environment.inputs.push(Input {
                element: row.element,
                attribute: entry.map(|input| input.attribute),
            });
        }
        let targets: Vec<u32> = (0..COLOR_TARGETS)
            .filter(|target| color_mask >> (target * 4) & 0xf != 0)
            .collect();
        for row in self.elements(FourCc::OUTPUT_SIGNATURE)? {
            let slot = match row.system {
                SystemValue::Target => {
                    let slot = targets
                        .iter()
                        .position(|&target| target == row.element.index);
                    match slot {
                        Some(slot) => Slot::Color(slot as u8),
                        None => continue,
                    }
                }
                _ => Slot::Depth,
            };
            environment.outputs.push(Output {
                element: row.element,
                slot,
                packing: Packing::Float,
            });
        }
        Ok(())
    }
}

struct Row {
    system: SystemValue,
    element: Element,
}

impl Row {
    fn at(&self, row: u8) -> Option<u8> {
        self.element
            .register
            .filter(|register| register.row == row)
            .map(|register| register.column)
    }
}

const fn occupied(parameter: &Parameter) -> u32 {
    match parameter.kind {
        ParameterKind::Constants => parameter.words,
        ParameterKind::View => 2,
        _ => 1,
    }
}

const fn interpolate(mode: u8) -> Interpolation {
    match mode {
        1 => Interpolation::Constant,
        2 => Interpolation::Linear,
        3 => Interpolation::LinearCentroid,
        4 => Interpolation::LinearNoPerspective,
        5 => Interpolation::LinearNoPerspectiveCentroid,
        6 => Interpolation::LinearSample,
        7 => Interpolation::LinearNoPerspectiveSample,
        _ => Interpolation::Undefined,
    }
}
