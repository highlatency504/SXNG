use super::ENTRY_NAME;
use super::calls::{Argument, Call};
use super::codes::record;
use super::features::Features;
use super::interface::resource_properties;
use super::module::{
    ConstantRecord, Effects, Field, Module, Operand, SharedMemory, TypeId, TypeRecord,
};
use crate::options::{Denormals, Options};
use crate::shader::{
    Analysis, AtomicOperation, AtomicTarget, Axis, Barrier, Binary, Block, BufferLayout, Builtin,
    Definition, Instruction, Operation, Reduction, Resource, ResourceAccess, ResourceKind,
    Sampling, Shader, Terminator, Ternary, Type, Unary, Value,
};
use std::collections::HashMap;

const SHARED_SPACE: u32 = 3;
const WORD_ALIGNMENT: u64 = 3;
const LEVEL_COUNT: usize = 3;
const SEQUENTIAL: u64 = 6;
const CROSS_THREAD: u64 = 1;

pub(super) fn emit(
    shader: &Shader,
    analysis: &Analysis,
    options: &Options,
    features: &Features,
) -> Module {
    let mut module = Module {
        native_half: features.native_half,
        ..Module::default()
    };
    let void = module.ty(TypeRecord::Void);
    module.function(ENTRY_NAME.to_owned(), void, Vec::new(), Effects::Writes);
    if options.denormals != Denormals::Any {
        module
            .entry_attributes
            .push(("fp32-denorm-mode", options.denormals.name()));
    }
    if features.shared_memory {
        let word = module.integer_type(32);
        let ty = module.ty(TypeRecord::Array {
            length: shader.shared_words.into(),
            element: word,
        });
        let initial = module.undefined(ty);
        module.shared = Some(SharedMemory { ty, initial });
    }
    module.body.blocks = analysis.order().len() as u32;
    let mut emitter = Emitter {
        shader,
        analysis,
        module,
        values: vec![None; shader.values.len()],
        handles: HashMap::new(),
        pinned: 0,
        incoming: Vec::new(),
    };
    emitter.run();
    emitter.module
}

struct Emitter<'a> {
    shader: &'a Shader,
    analysis: &'a Analysis,
    module: Module,
    values: Vec<Option<Operand>>,
    handles: HashMap<ResourceAccess, (u32, Operand)>,
    pinned: u32,
    incoming: Vec<(usize, Value)>,
}

fn axis(axis: Axis) -> u32 {
    match axis {
        Axis::X => 0,
        Axis::Y => 1,
        Axis::Z => 2,
    }
}

impl Emitter<'_> {
    fn run(&mut self) {
        for (position, &id) in self.analysis.order().iter().enumerate() {
            self.pinned = position as u32;
            let block = &self.shader.blocks[id.0 as usize];
            self.phis(block);
            if position == 0 {
                self.constant_handles();
            }
            for instruction in &block.instructions {
                if self.analysis.is_needed(instruction) {
                    self.instruction(instruction);
                }
            }
            if let Some(terminator) = block.terminator {
                self.terminator(terminator);
            }
        }
        for (field, value) in std::mem::take(&mut self.incoming) {
            self.module.body.fields[field] = Field::Signed(self.operand(value));
        }
    }

    fn phis(&mut self, block: &Block) {
        for phi in &block.phis {
            if !self.analysis.is_live(phi.result) {
                continue;
            }
            let ty = self.module.scalar(self.shader.ty(phi.result));
            let mut fields = vec![Field::Literal(ty.0.into())];
            let start = self.module.body.fields.len();
            for &(from, value) in &phi.incoming {
                if let Some(position) = self.analysis.position(from) {
                    self.incoming.push((start + fields.len(), value));
                    fields.push(Field::Literal(0));
                    fields.push(Field::Literal(position.into()));
                }
            }
            let result = self.module.body.define(record::PHI, fields);
            self.values[phi.result.0 as usize] = Some(result);
        }
    }

    fn constant_handles(&mut self) {
        let shader = self.shader;
        let mut accesses = Vec::new();
        for operation in self.analysis.operations(shader) {
            operation.resources(|access| accesses.push(access));
        }
        for access in accesses {
            if self.is_constant(access.index) {
                self.handle(access);
            }
        }
    }

    fn is_constant(&self, value: Value) -> bool {
        matches!(
            self.shader.values[value.0 as usize].definition,
            Definition::Constant(_)
        )
    }

    fn terminator(&mut self, terminator: Terminator) {
        let position = |block| {
            Field::Literal(
                self.analysis
                    .position(block)
                    .map_or(0, |position| position.into()),
            )
        };
        let (code, fields) = match terminator {
            Terminator::Return => (record::RETURN, Vec::new()),
            Terminator::Jump(target) => (record::BRANCH, vec![position(target)]),
            Terminator::Branch {
                taken, otherwise, ..
            } if taken == otherwise => (record::BRANCH, vec![position(taken)]),
            Terminator::Branch {
                condition,
                taken,
                otherwise,
            } => {
                let (taken, otherwise) = (position(taken), position(otherwise));
                let condition = Field::Relative(self.operand(condition));
                (record::BRANCH, vec![taken, otherwise, condition])
            }
        };
        self.module.body.push(code, fields);
    }

    fn operand(&mut self, value: Value) -> Operand {
        if let Some(operand) = self.values[value.0 as usize] {
            return operand;
        }
        let operand = self.module.literal(self.shader.values[value.0 as usize]);
        self.values[value.0 as usize] = Some(operand);
        operand
    }

    fn argument(&mut self, value: Value) -> Argument {
        Argument {
            operand: self.operand(value),
            ty: self.module.scalar(self.shader.ty(value)),
        }
    }

    fn arguments(&mut self, values: &[Value], length: usize, ty: Type) -> Vec<Argument> {
        let mut arguments: Vec<Argument> =
            values.iter().map(|&value| self.argument(value)).collect();
        while arguments.len() < length {
            arguments.push(self.module.undefined_argument(ty));
        }
        arguments
    }

    fn optional(&mut self, value: Option<Value>, ty: Type) -> Argument {
        match value {
            Some(value) => self.argument(value),
            None => self.module.undefined_argument(ty),
        }
    }

    fn word(&mut self, value: u32) -> Argument {
        self.module.number_argument(32, value)
    }

    fn byte(&mut self, value: u32) -> Argument {
        self.module.number_argument(8, value)
    }

    fn resource(&self, access: ResourceAccess) -> Resource {
        self.shader.resources[access.resource.0 as usize]
    }

    fn handle(&mut self, access: ResourceAccess) -> Argument {
        let ty = self.module.handle();
        let everywhere = self.is_constant(access.index);
        if let Some(&(position, operand)) = self.handles.get(&access)
            && (everywhere || position == self.pinned)
        {
            return Argument { operand, ty };
        }
        let resource = self.resource(access);
        let non_uniform = self.module.number_argument(1, access.non_uniform.into());
        let word = self.module.integer_type(32);
        let handle = match resource.range() {
            Some(range) => {
                let byte = self.module.integer_type(8);
                let binding_type = self
                    .module
                    .structure("dx.types.ResBind", vec![word, word, word, byte]);
                let fields = vec![
                    self.module.integer(32, range.first.into()),
                    self.module.integer(32, range.last.into()),
                    self.module.integer(32, range.space.into()),
                    self.module.integer(8, range.kind.class() as i64),
                ];
                let binding = Argument {
                    operand: self.aggregate(binding_type, fields),
                    ty: binding_type,
                };
                let index = self.register(access.index, range.first);
                self.module.call(
                    &Call {
                        code: 217,
                        class: "createHandleFromBinding",
                        overload: None,
                        effects: Effects::Pure,
                        arguments: &[binding, index, non_uniform],
                    },
                    ty,
                )
            }
            None => {
                let sampler = matches!(resource.kind, ResourceKind::Sampler { .. });
                let index = self.argument(access.index);
                let sampler = self.module.number_argument(1, sampler.into());
                self.module.call(
                    &Call {
                        code: 218,
                        class: "createHandleFromHeap",
                        overload: None,
                        effects: Effects::Pure,
                        arguments: &[index, sampler, non_uniform],
                    },
                    ty,
                )
            }
        };
        let property_type = self
            .module
            .structure("dx.types.ResourceProperties", vec![word, word]);
        let fields = resource_properties(resource.kind)
            .map(|value| self.module.integer(32, value.into()))
            .to_vec();
        let properties = Argument {
            operand: self.aggregate(property_type, fields),
            ty: property_type,
        };
        let operand = self.module.call(
            &Call {
                code: 216,
                class: "annotateHandle",
                overload: None,
                effects: Effects::Pure,
                arguments: &[
                    Argument {
                        operand: handle,
                        ty,
                    },
                    properties,
                ],
            },
            ty,
        );
        self.handles.insert(access, (self.pinned, operand));
        Argument { operand, ty }
    }

    fn aggregate(&mut self, ty: TypeId, fields: Vec<super::module::ConstantId>) -> Operand {
        let zero = fields.iter().all(|id| {
            matches!(
                self.module.constants.items()[id.0 as usize].1,
                ConstantRecord::Integer(0)
            )
        });
        let record = if zero {
            ConstantRecord::Null
        } else {
            ConstantRecord::Aggregate(fields)
        };
        Operand::Constant(self.module.constant(ty, record))
    }

    fn register(&mut self, index: Value, base: u32) -> Argument {
        if let Definition::Constant(offset) = self.shader.values[index.0 as usize].definition {
            return self.word(base.wrapping_add(offset as u32));
        }
        let index = self.argument(index);
        if base == 0 {
            return index;
        }
        let base = self.word(base);
        let operand = self.binary(0, index.operand, base.operand);
        Argument {
            operand,
            ty: index.ty,
        }
    }

    fn binary(&mut self, code: u64, left: Operand, right: Operand) -> Operand {
        self.module.body.define(
            record::BINARY,
            [
                Field::Relative(left),
                Field::Relative(right),
                Field::Literal(code),
            ],
        )
    }

    fn compare(&mut self, code: u64, [left, right]: [Value; 2]) -> Operand {
        let fields = [
            Field::Relative(self.operand(left)),
            Field::Relative(self.operand(right)),
            Field::Literal(code),
        ];
        self.module.body.define(record::COMPARE, fields)
    }

    fn scalar_call(
        &mut self,
        (code, class): (u32, &'static str),
        overload: Option<Type>,
        effects: Effects,
        arguments: &[Argument],
        result: Type,
    ) -> Operand {
        let result = self.module.scalar(result);
        self.module.call(
            &Call {
                code,
                class,
                overload,
                effects,
                arguments,
            },
            result,
        )
    }

    fn unpack(&mut self, instruction: &Instruction, aggregate: Operand) {
        let extents = match &instruction.operation {
            Operation::TextureSize { texture, .. } => match self.resource(*texture).kind {
                ResourceKind::Texture { dimension, .. } => dimension.extents().into(),
                _ => usize::MAX,
            },
            _ => usize::MAX,
        };
        for (index, result) in instruction.results().enumerate() {
            let index = if index < extents { index } else { LEVEL_COUNT };
            if self.analysis.is_live(result) {
                let operand = self.extract(aggregate, index as u64);
                self.values[result.0 as usize] = Some(operand);
            }
        }
    }

    fn extract(&mut self, aggregate: Operand, index: u64) -> Operand {
        self.module.body.define(
            record::EXTRACT,
            [Field::Relative(aggregate), Field::Literal(index)],
        )
    }

    fn instruction(&mut self, instruction: &Instruction) {
        if let Some(aggregate) = self.aggregate_result(&instruction.operation) {
            self.unpack(instruction, aggregate);
        } else if let Some(operand) = self.scalar_result(&instruction.operation) {
            let result = instruction.results.start;
            if !instruction.results.is_empty() {
                self.values[result as usize] = Some(operand);
            }
        } else {
            self.effect(&instruction.operation);
        }
    }

    fn aggregate_result(&mut self, operation: &Operation) -> Option<Operand> {
        let (code, class, overload, effects, arguments, result) = match operation {
            Operation::WideMultiply { signed, operands } => {
                let arguments = self.arguments(operands, 2, Type::I32);
                let word = self.module.integer_type(32);
                let result = self.module.structure("dx.types.twoi32", vec![word, word]);
                let code = if *signed { 41 } else { 42 };
                (
                    code,
                    "binaryWithTwoOuts",
                    Some(Type::I32),
                    Effects::Pure,
                    arguments,
                    result,
                )
            }
            Operation::SplitDouble(value) => {
                let arguments = vec![self.argument(*value)];
                let word = self.module.integer_type(32);
                let result = self
                    .module
                    .structure("dx.types.splitdouble", vec![word, word]);
                (
                    102,
                    "splitDouble",
                    Some(Type::F64),
                    Effects::Pure,
                    arguments,
                    result,
                )
            }
            Operation::AddCarry(operands) | Operation::SubtractBorrow(operands) => {
                let arguments = self.arguments(operands, 2, Type::I32);
                let word = self.module.integer_type(32);
                let bit = self.module.integer_type(1);
                let result = self.module.structure("dx.types.i32c", vec![word, bit]);
                let code = if matches!(operation, Operation::AddCarry(_)) {
                    44
                } else {
                    45
                };
                (
                    code,
                    "binaryWithCarryOrBorrow",
                    Some(Type::I32),
                    Effects::Pure,
                    arguments,
                    result,
                )
            }
            Operation::LoadConstants { buffer, row, ty } => {
                let arguments = vec![self.handle(*buffer), self.argument(*row)];
                let result = self.module.constants_return(*ty);
                (
                    59,
                    "cbufferLoadLegacy",
                    Some(*ty),
                    Effects::Reads,
                    arguments,
                    result,
                )
            }
            Operation::LoadBuffer {
                buffer,
                address,
                ty,
                count,
            } => {
                let mut arguments = vec![self.handle(*buffer)];
                arguments.extend(self.arguments(address, 2, Type::I32));
                let result = self.module.resource_return(*ty);
                let typed = matches!(
                    self.resource(*buffer).kind,
                    ResourceKind::Buffer {
                        layout: BufferLayout::Typed(_),
                        ..
                    }
                );
                let (code, class) = if typed {
                    (68, "bufferLoad")
                } else {
                    arguments.push(self.byte((1 << count) - 1));
                    arguments.push(self.word((ty.bits() / 8).min(4)));
                    (139, "rawBufferLoad")
                };
                (code, class, Some(*ty), Effects::Reads, arguments, result)
            }
            Operation::LoadTexture {
                texture,
                coordinates,
                level,
                ty,
            } => {
                let mut arguments = vec![self.handle(*texture)];
                arguments.push(self.optional(*level, Type::I32));
                arguments.extend(self.arguments(coordinates, 6, Type::I32));
                let result = self.module.resource_return(*ty);
                (
                    66,
                    "textureLoad",
                    Some(*ty),
                    Effects::Reads,
                    arguments,
                    result,
                )
            }
            Operation::Sample {
                texture,
                sampler,
                coordinates,
                offsets,
                sampling,
                ty,
            } => {
                let (code, class, arguments) =
                    self.sample([*texture, *sampler], coordinates, offsets, sampling);
                let result = self.module.resource_return(*ty);
                (code, class, Some(*ty), Effects::Reads, arguments, result)
            }
            Operation::TextureSize { texture, level } => {
                let arguments = vec![self.handle(*texture), self.optional(*level, Type::I32)];
                let word = self.module.integer_type(32);
                let result = self.module.structure("dx.types.Dimensions", vec![word; 4]);
                (72, "getDimensions", None, Effects::Reads, arguments, result)
            }
            Operation::Ballot(value) => {
                let arguments = vec![self.argument(*value)];
                let word = self.module.integer_type(32);
                let result = self.module.structure("dx.types.fouri32", vec![word; 4]);
                (
                    116,
                    "waveActiveBallot",
                    None,
                    Effects::Writes,
                    arguments,
                    result,
                )
            }
            _ => return None,
        };
        Some(self.module.call(
            &Call {
                code,
                class,
                overload,
                effects,
                arguments: &arguments,
            },
            result,
        ))
    }

    fn sample(
        &mut self,
        [texture, sampler]: [ResourceAccess; 2],
        coordinates: &[Value],
        offsets: &[Value],
        sampling: &Sampling,
    ) -> (u32, &'static str, Vec<Argument>) {
        let dimension = match self.resource(texture).kind {
            ResourceKind::Texture { dimension, .. } => dimension,
            _ => return (0, "", Vec::new()),
        };
        let gathers = matches!(
            sampling,
            Sampling::Gather { .. } | Sampling::GatherCompare { .. }
        );
        let mut arguments = vec![self.handle(texture), self.handle(sampler)];
        arguments.extend(self.arguments(coordinates, 4, Type::F32));
        let slots = if gathers { 2 } else { 3 };
        if offsets.is_empty() {
            let zeros = usize::from(dimension.offsets());
            for slot in 0..slots {
                arguments.push(if slot < zeros {
                    self.word(0)
                } else {
                    self.module.undefined_argument(Type::I32)
                });
            }
        } else {
            arguments.extend(self.arguments(offsets, slots, Type::I32));
        }
        let (code, class) = match sampling {
            Sampling::Implicit { clamp } => {
                arguments.push(self.optional(*clamp, Type::F32));
                (60, "sample")
            }
            Sampling::Bias { bias, clamp } => {
                arguments.push(self.argument(*bias));
                arguments.push(self.optional(*clamp, Type::F32));
                (61, "sampleBias")
            }
            Sampling::Level(level) => {
                arguments.push(self.argument(*level));
                (62, "sampleLevel")
            }
            Sampling::Gradient { x, y, clamp } => {
                arguments.extend(self.arguments(x, 3, Type::F32));
                arguments.extend(self.arguments(y, 3, Type::F32));
                arguments.push(self.optional(*clamp, Type::F32));
                (63, "sampleGrad")
            }
            Sampling::Compare { reference, clamp } => {
                arguments.push(self.argument(*reference));
                arguments.push(self.optional(*clamp, Type::F32));
                (64, "sampleCmp")
            }
            Sampling::CompareLevelZero { reference } => {
                arguments.push(self.argument(*reference));
                (65, "sampleCmpLevelZero")
            }
            Sampling::Gather { component } => {
                arguments.push(self.word((*component).into()));
                (73, "textureGather")
            }
            Sampling::GatherCompare { reference } => {
                arguments.push(self.word(0));
                arguments.push(self.argument(*reference));
                (74, "textureGatherCmp")
            }
        };
        (code, class, arguments)
    }

    fn scalar_result(&mut self, operation: &Operation) -> Option<Operand> {
        Some(match operation {
            Operation::Unary(operation, value) => self.unary(*operation, *value),
            Operation::Binary(operation, values) => self.arithmetic(*operation, *values),
            Operation::Ternary(operation, values) => {
                let ty = self.shader.ty(values[0]);
                let code = match operation {
                    Ternary::MultiplyAdd if ty == Type::F64 => 47,
                    Ternary::MultiplyAdd if ty.is_float() => 46,
                    Ternary::MultiplyAdd => 49,
                    Ternary::SignedExtract => 51,
                    Ternary::UnsignedExtract => 52,
                };
                let arguments = self.arguments(values, 3, ty);
                self.scalar_call((code, "tertiary"), Some(ty), Effects::Pure, &arguments, ty)
            }
            Operation::InsertBits {
                width,
                offset,
                value,
                base,
            } => {
                let arguments = self.arguments(&[*width, *offset, *value, *base], 4, Type::I32);
                self.scalar_call(
                    (53, "quaternary"),
                    Some(Type::I32),
                    Effects::Pure,
                    &arguments,
                    Type::I32,
                )
            }
            Operation::CompareInteger(comparison, values) => {
                self.compare(comparison.code(), *values)
            }
            Operation::CompareFloat(comparison, values) => self.compare(comparison.code(), *values),
            Operation::JoinDouble(words) => {
                let arguments = words.map(|word| self.argument(word));
                self.scalar_call(
                    (101, "makeDouble"),
                    Some(Type::F64),
                    Effects::Pure,
                    &arguments,
                    Type::F64,
                )
            }
            Operation::Classify(class, value) => {
                let ty = self.shader.ty(*value);
                let arguments = [self.argument(*value)];
                self.scalar_call(
                    (class.code(), "isSpecialFloat"),
                    Some(ty),
                    Effects::Pure,
                    &arguments,
                    Type::Bool,
                )
            }
            Operation::Select { condition, yes, no } => {
                let fields = [*yes, *no, *condition].map(|v| Field::Relative(self.operand(v)));
                self.module.body.define(record::SELECT, fields)
            }
            Operation::Convert(conversion, value, to) => {
                let ty = self.module.scalar(*to);
                let fields = [
                    Field::Relative(self.operand(*value)),
                    Field::Literal(ty.0.into()),
                    Field::Literal(conversion.code()),
                ];
                self.module.body.define(record::CAST, fields)
            }
            Operation::Builtin(builtin) => self.builtin(*builtin),
            Operation::LoadInput { element, column } => {
                let ty = self.shader.inputs[*element as usize].component.ty();
                let arguments = [
                    self.word(*element),
                    self.word(0),
                    self.byte((*column).into()),
                    self.module.undefined_argument(Type::I32),
                ];
                self.scalar_call((4, "loadInput"), Some(ty), Effects::Pure, &arguments, ty)
            }
            Operation::LoadShared(address) => {
                let pointer = self.pointer(*address);
                let word = self.module.integer_type(32);
                self.module.body.define(
                    record::LOAD,
                    [
                        Field::Relative(pointer),
                        Field::Literal(word.0.into()),
                        Field::Literal(WORD_ALIGNMENT),
                        Field::Literal(0),
                    ],
                )
            }
            Operation::Atomic {
                operation,
                target,
                value,
            } => self.atomic(*operation, target, *value),
            Operation::CompareExchange {
                target,
                expected,
                value,
            } => self.compare_exchange(target, *expected, *value),
            _ => return self.wave(operation),
        })
    }

    fn wave(&mut self, operation: &Operation) -> Option<Operand> {
        let (code, class, value, extra, effects) = match operation {
            Operation::IsFirstLane => {
                return Some(self.scalar_call(
                    (110, "waveIsFirstLane"),
                    None,
                    Effects::Writes,
                    &[],
                    Type::Bool,
                ));
            }
            Operation::AnyLane(value) => (113, "waveAnyTrue", value, Vec::new(), Type::Bool),
            Operation::AllLanes(value) => (114, "waveAllTrue", value, Vec::new(), Type::Bool),
            Operation::CountLanes(value) => (135, "waveAllOp", value, Vec::new(), Type::I32),
            Operation::CountPreviousLanes(value) => {
                (136, "wavePrefixOp", value, Vec::new(), Type::I32)
            }
            Operation::ReadLane { value, lane } => {
                let lane = self.argument(*lane);
                (
                    117,
                    "waveReadLaneAt",
                    value,
                    vec![lane],
                    self.shader.ty(*value),
                )
            }
            Operation::ReadFirstLane(value) => (
                118,
                "waveReadLaneFirst",
                value,
                Vec::new(),
                self.shader.ty(*value),
            ),
            Operation::ReadQuadLane { value, lane } => {
                let lane = self.argument(*lane);
                (
                    122,
                    "quadReadLaneAt",
                    value,
                    vec![lane],
                    self.shader.ty(*value),
                )
            }
            Operation::SwapQuad(direction, value) => {
                let direction = self.byte(direction.code());
                (
                    123,
                    "quadOp",
                    value,
                    vec![direction],
                    self.shader.ty(*value),
                )
            }
            Operation::Scan(scan, value) => {
                let ty = self.shader.ty(*value);
                let extra = vec![self.byte(scan.code()), self.byte((!ty.is_float()).into())];
                (121, "wavePrefixOp", value, extra, ty)
            }
            Operation::Reduce(reduction, value) => {
                let ty = self.shader.ty(*value);
                let integral = !ty.is_float();
                let (bitwise, code, unsigned) = match reduction {
                    Reduction::Sum => (false, 0, integral),
                    Reduction::Product => (false, 1, integral),
                    Reduction::Minimum => (false, 2, false),
                    Reduction::Maximum => (false, 3, false),
                    Reduction::UnsignedMinimum => (false, 2, true),
                    Reduction::UnsignedMaximum => (false, 3, true),
                    Reduction::And => (true, 0, false),
                    Reduction::Or => (true, 1, false),
                    Reduction::Xor => (true, 2, false),
                };
                if bitwise {
                    (120, "waveActiveBit", value, vec![self.byte(code)], ty)
                } else {
                    let extra = vec![self.byte(code), self.byte(unsigned.into())];
                    (119, "waveActiveOp", value, extra, ty)
                }
            }
            _ => return None,
        };
        let ty = self.shader.ty(*value);
        let overload = (ty != Type::Bool || effects == Type::Bool && code > 114).then_some(ty);
        let mut arguments = vec![self.argument(*value)];
        arguments.extend(extra);
        Some(self.scalar_call(
            (code, class),
            overload,
            Effects::Writes,
            &arguments,
            effects,
        ))
    }

    fn unary(&mut self, operation: Unary, value: Value) -> Operand {
        let ty = self.shader.ty(value);
        let argument = self.argument(value);
        if let Some(call) = operation.call() {
            let result = if call.1 == "unaryBits" { Type::I32 } else { ty };
            return self.scalar_call(call, Some(ty), Effects::Pure, &[argument], result);
        }
        let zero = if ty.is_float() {
            ConstantRecord::Float(1 << (ty.bits() - 1))
        } else {
            ConstantRecord::Integer(0)
        };
        let zero = Operand::Constant(self.module.constant(argument.ty, zero));
        self.binary(1, zero, argument.operand)
    }

    fn arithmetic(&mut self, operation: Binary, values: [Value; 2]) -> Operand {
        let ty = self.shader.ty(values[0]);
        let instruction = match operation {
            Binary::Add => 0,
            Binary::Subtract => 1,
            Binary::Multiply => 2,
            Binary::UnsignedDivide => 3,
            Binary::Divide => 4,
            Binary::UnsignedRemainder => 5,
            Binary::ShiftLeft => 7,
            Binary::ShiftRight => 8,
            Binary::SignedShiftRight => 9,
            Binary::And => 10,
            Binary::Or => 11,
            Binary::Xor => 12,
            _ => {
                let code = match operation {
                    Binary::Maximum => 35,
                    Binary::Minimum => 36,
                    Binary::SignedMaximum => 37,
                    Binary::SignedMinimum => 38,
                    Binary::UnsignedMaximum => 39,
                    _ => 40,
                };
                let arguments = self.arguments(&values, 2, ty);
                return self.scalar_call((code, "binary"), Some(ty), Effects::Pure, &arguments, ty);
            }
        };
        let left = self.operand(values[0]);
        let right = if matches!(
            operation,
            Binary::ShiftLeft | Binary::ShiftRight | Binary::SignedShiftRight
        ) {
            self.shift_amount(values[1])
        } else {
            self.operand(values[1])
        };
        self.binary(instruction, left, right)
    }

    fn shift_amount(&mut self, value: Value) -> Operand {
        let bits = self.shader.ty(value).bits();
        let mask = bits - 1;
        if let Definition::Constant(amount) = self.shader.values[value.0 as usize].definition {
            let amount = amount as u32 & mask;
            return Operand::Constant(self.module.integer(bits, amount.into()));
        }
        let amount = self.operand(value);
        let mask = Operand::Constant(self.module.integer(bits, mask.into()));
        self.binary(10, amount, mask)
    }

    fn builtin(&mut self, builtin: Builtin) -> Operand {
        let word = Some(Type::I32);
        let (code, class, axis, overload, effects) = match builtin {
            Builtin::ThreadId(id) => (93, "threadId", Some(axis(id)), word, Effects::Pure),
            Builtin::GroupId(id) => (94, "groupId", Some(axis(id)), word, Effects::Pure),
            Builtin::GroupThreadId(id) => {
                (95, "threadIdInGroup", Some(axis(id)), word, Effects::Pure)
            }
            Builtin::GroupIndex => (96, "flattenedThreadIdInGroup", None, word, Effects::Pure),
            Builtin::SampleIndex => (90, "sampleIndex", None, word, Effects::Pure),
            Builtin::SampleCoverage => (91, "coverage", None, word, Effects::Pure),
            Builtin::LaneIndex => (111, "waveGetLaneIndex", None, None, Effects::Reads),
            Builtin::LaneCount => (112, "waveGetLaneCount", None, None, Effects::Pure),
        };
        let arguments: Vec<Argument> = axis.map(|axis| self.word(axis)).into_iter().collect();
        self.scalar_call((code, class), overload, effects, &arguments, Type::I32)
    }

    fn pointer(&mut self, address: Value) -> Operand {
        let address = self.operand(address);
        let zero = Operand::Constant(self.module.integer(32, 0));
        let array = self.module.shared.as_ref().map_or(0, |shared| shared.ty.0);
        let word = self.module.integer_type(32);
        self.module.pointer(word, SHARED_SPACE);
        self.module.body.define(
            record::POINTER,
            [
                Field::Literal(0),
                Field::Literal(array.into()),
                Field::Relative(Operand::Shared),
                Field::Relative(zero),
                Field::Relative(address),
            ],
        )
    }

    fn atomic(
        &mut self,
        operation: AtomicOperation,
        target: &AtomicTarget,
        value: Value,
    ) -> Operand {
        match target {
            AtomicTarget::Shared(address) => {
                let pointer = self.pointer(*address);
                let value = self.operand(value);
                self.module.body.define(
                    record::ATOMIC,
                    [
                        Field::Relative(pointer),
                        Field::Relative(value),
                        Field::Literal(operation.shared_code()),
                        Field::Literal(0),
                        Field::Literal(SEQUENTIAL),
                        Field::Literal(CROSS_THREAD),
                    ],
                )
            }
            AtomicTarget::Resource { access, address } => {
                let mut arguments =
                    vec![self.handle(*access), self.word(operation.resource_code())];
                arguments.extend(self.arguments(address, 3, Type::I32));
                arguments.push(self.argument(value));
                self.scalar_call(
                    (78, "atomicBinOp"),
                    Some(Type::I32),
                    Effects::Writes,
                    &arguments,
                    Type::I32,
                )
            }
        }
    }

    fn compare_exchange(
        &mut self,
        target: &AtomicTarget,
        expected: Value,
        value: Value,
    ) -> Operand {
        match target {
            AtomicTarget::Shared(address) => {
                let pointer = self.pointer(*address);
                let (expected, value) = (self.operand(expected), self.operand(value));
                let pair = self.module.body.define(
                    record::COMPARE_EXCHANGE,
                    [
                        Field::Relative(pointer),
                        Field::Relative(expected),
                        Field::Relative(value),
                        Field::Literal(0),
                        Field::Literal(SEQUENTIAL),
                        Field::Literal(CROSS_THREAD),
                        Field::Literal(SEQUENTIAL),
                        Field::Literal(0),
                    ],
                );
                self.extract(pair, 0)
            }
            AtomicTarget::Resource { access, address } => {
                let mut arguments = vec![self.handle(*access)];
                arguments.extend(self.arguments(address, 3, Type::I32));
                arguments.push(self.argument(expected));
                arguments.push(self.argument(value));
                self.scalar_call(
                    (79, "atomicCompareExchange"),
                    Some(Type::I32),
                    Effects::Writes,
                    &arguments,
                    Type::I32,
                )
            }
        }
    }

    fn effect(&mut self, operation: &Operation) {
        let (code, class, overload, effects, arguments) = match operation {
            Operation::StoreOutput {
                element,
                column,
                value,
            } => {
                let ty = self.shader.ty(*value);
                let arguments = vec![
                    self.word(*element),
                    self.word(0),
                    self.byte((*column).into()),
                    self.argument(*value),
                ];
                (5, "storeOutput", Some(ty), Effects::Writes, arguments)
            }
            Operation::StoreBuffer {
                buffer,
                address,
                values,
            } => {
                let ty = self.shader.ty(values[0]);
                let mut arguments = vec![self.handle(*buffer)];
                arguments.extend(self.arguments(address, 2, Type::I32));
                arguments.extend(self.arguments(values, 4, ty));
                arguments.push(self.byte((1 << values.len()) - 1));
                let typed = matches!(
                    self.resource(*buffer).kind,
                    ResourceKind::Buffer {
                        layout: BufferLayout::Typed(_),
                        ..
                    }
                );
                let (code, class) = if typed {
                    (69, "bufferStore")
                } else {
                    arguments.push(self.word((ty.bits() / 8).min(4)));
                    (140, "rawBufferStore")
                };
                (code, class, Some(ty), Effects::Writes, arguments)
            }
            Operation::StoreTexture {
                texture,
                coordinates,
                values,
            } => {
                let ty = self.shader.ty(values[0]);
                let mut arguments = vec![self.handle(*texture)];
                arguments.extend(self.arguments(coordinates, 3, Type::I32));
                arguments.extend(self.arguments(values, 4, ty));
                arguments.push(self.byte(0xf));
                (67, "textureStore", Some(ty), Effects::Writes, arguments)
            }
            Operation::StoreShared { address, value } => {
                let pointer = self.pointer(*address);
                let value = self.operand(*value);
                self.module.body.push(
                    record::STORE,
                    [
                        Field::Relative(pointer),
                        Field::Relative(value),
                        Field::Literal(WORD_ALIGNMENT),
                        Field::Literal(0),
                    ],
                );
                return;
            }
            Operation::Barrier(barrier) => {
                if *barrier == Barrier::default() {
                    return;
                }
                let arguments = vec![self.word(mode(*barrier))];
                (80, "barrier", None, Effects::Synchronizes, arguments)
            }
            Operation::Discard(condition) => {
                let arguments = vec![self.argument(*condition)];
                (82, "discard", None, Effects::Writes, arguments)
            }
            _ => return,
        };
        self.module.call_void(&Call {
            code,
            class,
            overload,
            effects,
            arguments: &arguments,
        });
    }
}

const fn mode(barrier: Barrier) -> u32 {
    let resources = match (barrier.global_resources, barrier.group_resources) {
        (true, _) => 2,
        (false, true) => 4,
        (false, false) => 0,
    };
    let shared = if barrier.shared_memory || resources == 0 {
        8
    } else {
        0
    };
    barrier.synchronize_group as u32 | resources | shared
}
