mod emit;
mod export;
mod flow;
mod forms;
mod image;
mod memory;
mod register;
mod scalar;
mod vector;

use crate::Translation;
use crate::environment::{
    BarycentricMode, Environment, MAXIMUM_USER_DATA, ScalarInput, VectorInput,
};
use crate::error::{Error, ErrorKind};
use crate::interface::{Interface, USER_DATA_SPACE};
use emit::{Built, Emit};
use flow::{CHANNELS, EXEC, Flow, OUTPUTS, SCC, VECTORS};
use forms::{Form, Forms, SCALARS};
use register::Content;
use shader_compiler::shader::{
    Binding, BlockId, Builtin, Operation, Resource, ResourceAccess, ResourceId, ResourceKind,
    Shader, Stage, Terminator, Type, Value,
};
use shader_ir::instruction::{Attributes, Instruction, WaveSize};
use shader_ir::program::Condition;
use shader_ir::{Encoding, Program};
use std::collections::HashMap;

struct Incoming {
    node: usize,
    variable: usize,
    from: BlockId,
    value: Value,
}

struct Lowerer<'a> {
    program: &'a Program,
    environment: &'a Environment,
    e: Emit,
    forms: Forms,
    next: Forms,
    values: Vec<Option<Value>>,
    fresh: Vec<Option<(Value, Value)>>,
    barycentrics: HashMap<Value, (BarycentricMode, bool)>,
    resources: HashMap<Resource, ResourceId>,
    interface: Interface,
    observed: bool,
}

pub(crate) fn lower(program: &Program, environment: &Environment) -> Result<Translation, Error> {
    let flow = Flow::new(program, environment);
    let mut lowerer = Lowerer {
        program,
        environment,
        e: Emit::new(environment.stage),
        forms: Forms::initial(environment),
        next: Forms::default(),
        values: vec![None; OUTPUTS + environment.outputs.len() * CHANNELS],
        fresh: vec![None; 256],
        barycentrics: HashMap::new(),
        resources: HashMap::new(),
        interface: Interface::default(),
        observed: false,
    };
    lowerer.run(&flow)?;
    let mut interface = lowerer.interface;
    interface.views.sort_unstable();
    interface.wave_size = lowerer.observed.then(|| match program.wave() {
        WaveSize::Wave32 => shader_compiler::WaveSize::Wave32,
        WaveSize::Wave64 => shader_compiler::WaveSize::Wave64,
    });
    Ok(Translation {
        shader: lowerer.e.finish(),
        interface,
    })
}

impl Lowerer<'_> {
    fn run(&mut self, flow: &Flow) -> Result<(), Error> {
        let outside = |kind| Error { offset: None, kind };
        let declared = |element: &shader_compiler::shader::Element| element.clone();
        for input in &self.environment.inputs {
            self.e.builder().input(declared(&input.element));
        }
        for output in &self.environment.outputs {
            self.e.builder().output(declared(&output.element));
        }
        if self.environment.shared_bytes > 0 {
            let words = self.environment.shared_bytes.div_ceil(4);
            self.e.builder().shared_words(words);
        }
        let starts: Vec<BlockId> = std::iter::once(Shader::ENTRY)
            .chain((1..flow.forms.len()).map(|_| self.e.block()))
            .collect();
        let mut exits: Vec<Vec<Option<Value>>> = vec![Vec::new(); flow.forms.len()];
        let mut joins = HashMap::new();
        let mut incoming = Vec::new();
        for &node in &flow.order {
            if node == 0 {
                self.prologue(&flow.live[1]).map_err(outside)?;
                self.leave(flow, node, &mut incoming).map_err(outside)?;
                self.e.terminate(Terminator::Jump(starts[1]));
                exits[0].clone_from(&self.values);
                continue;
            }
            let block = &self.program.blocks()[node - 1];
            let located = |offset| {
                move |kind| Error {
                    offset: Some(offset),
                    kind,
                }
            };
            self.values.clone_from(&exits[flow.dominators[node]]);
            self.enter(flow, node, starts[node], &mut joins)
                .map_err(located(block.offset))?;
            for instruction in self.program.body(block) {
                self.next = self
                    .forms
                    .step(instruction, self.environment, self.program.wave());
                self.instruction(instruction)
                    .map_err(located(instruction.offset))?;
                self.forms = self.next;
            }
            let last = block.control.map_or(block.offset, |index| {
                self.program.instructions()[index].offset
            });
            let terminator = self
                .terminator(block.terminator, &starts)
                .map_err(located(last))?;
            self.leave(flow, node, &mut incoming)
                .map_err(located(last))?;
            self.e.terminate(terminator);
            exits[node].clone_from(&self.values);
        }
        for edge in incoming {
            let phi = joins[&(edge.node, edge.variable)];
            self.e
                .incoming(phi, edge.from, edge.value)
                .map_err(outside)?;
        }
        Ok(())
    }

    fn joined(flow: &Flow, node: usize, variable: usize) -> Option<Type> {
        match variable {
            SCC => Some(Type::Bool),
            EXEC => match flow.forms[node].exec {
                Form::Splat { known: Some(_), .. } => None,
                _ => Some(Type::Bool),
            },
            VECTORS.. => Some(Type::I32),
            _ => match flow.forms[node].registers[variable] {
                form if Self::shared(flow, node, variable) && form.is_tied() => None,
                Form::Splat { known: None, .. } | Form::Low | Form::High { .. } => Some(Type::Bool),
                Form::Word | Form::PointerLow(_) | Form::Descriptor { .. } => Some(Type::I32),
                _ => None,
            },
        }
    }

    fn shared(flow: &Flow, node: usize, variable: usize) -> bool {
        (1..SCALARS).contains(&variable)
            && flow.phis[node].binary_search(&(variable - 1)).is_ok()
            && Self::joined(flow, node, variable - 1) == Some(Type::Bool)
    }

    fn enter(
        &mut self,
        flow: &Flow,
        node: usize,
        start: BlockId,
        joins: &mut HashMap<(usize, usize), Value>,
    ) -> Built<()> {
        self.e.start(start)?;
        self.fresh.fill(None);
        self.forms = flow.forms[node];
        for (variable, value) in self.values.iter_mut().enumerate() {
            if !flow.live[node].has(variable) {
                *value = None;
            }
        }
        for &variable in &flow.phis[node] {
            self.values[variable] = match Self::joined(flow, node, variable) {
                Some(ty) => {
                    let phi = self.e.phi(ty);
                    joins.insert((node, variable), phi);
                    Some(phi)
                }
                None if Self::shared(flow, node, variable)
                    && self.forms.registers[variable].is_tied() =>
                {
                    self.values[variable - 1]
                }
                None => None,
            };
        }
        Ok(())
    }

    fn leave(&mut self, flow: &Flow, node: usize, incoming: &mut Vec<Incoming>) -> Built<()> {
        for &successor in &flow.successors[node] {
            for &variable in &flow.phis[successor] {
                let Some(ty) = Self::joined(flow, successor, variable) else {
                    continue;
                };
                let value = if variable < SCALARS {
                    let content = Content {
                        form: self.forms.registers[variable],
                        value: self.values[variable],
                    };
                    let form = flow.forms[successor].registers[variable];
                    self.coerce(content, form)?
                } else if variable == EXEC {
                    Some(self.exec())
                } else {
                    self.values[variable].filter(|&value| !self.is_barycentric(value))
                };
                let value = match value {
                    Some(value) => value,
                    None if ty == Type::Bool => self.e.bit(false),
                    None => self.e.word(0),
                };
                incoming.push(Incoming {
                    node: successor,
                    variable,
                    from: self.e.current(),
                    value,
                });
            }
        }
        Ok(())
    }

    fn is_barycentric(&self, value: Value) -> bool {
        self.barycentrics.contains_key(&value)
    }

    fn resource(&mut self, resource: Resource) -> ResourceId {
        if let Some(&id) = self.resources.get(&resource) {
            return id;
        }
        let id = self.e.builder().resource(resource);
        self.resources.insert(resource, id);
        id
    }

    fn user_data(&mut self, word: u32) -> Built {
        self.interface.user_data = self.interface.user_data.max(word + 1);
        let resource = self.resource(Resource {
            kind: ResourceKind::ConstantBuffer {
                rows: MAXIMUM_USER_DATA / 4,
            },
            binding: Binding::slot(USER_DATA_SPACE, 0),
        });
        let index = self.e.word(0);
        let row = self.e.word(word / 4);
        let values: [Value; 4] = self.e.values(Operation::LoadConstants {
            buffer: ResourceAccess {
                resource,
                index,
                non_uniform: false,
            },
            row,
            ty: Type::I32,
        })?;
        Ok(values[word as usize % 4])
    }

    fn prologue(&mut self, live: &flow::Set) -> Built<()> {
        for (index, input) in self.environment.scalars.iter().enumerate() {
            if !live.has(index) {
                continue;
            }
            self.values[index] = match *input {
                None | Some(ScalarInput::PointerHigh { .. }) => None,
                Some(ScalarInput::Constant(word)) => match Form::constant(word) {
                    Form::Word => Some(self.e.word(word)),
                    _ => None,
                },
                Some(ScalarInput::UserData(word)) => Some(self.user_data(word)?),
                Some(ScalarInput::PointerLow { user_data, .. }) => Some(match user_data {
                    Some(word) => self.user_data(word)?,
                    None => self.e.word(0),
                }),
                Some(ScalarInput::Unavailable) => return Err(ErrorKind::UnresolvedRegister),
                Some(ScalarInput::GroupId(axis)) => {
                    Some(self.e.value(Operation::Builtin(Builtin::GroupId(axis)))?)
                }
            };
        }
        for (index, input) in self.environment.vectors.iter().enumerate() {
            let Some(input) = *input else {
                continue;
            };
            if live.has(VECTORS + index) {
                self.values[VECTORS + index] = Some(self.vector_input(input)?);
            }
        }
        Ok(())
    }

    fn vector_input(&mut self, input: VectorInput) -> Built {
        let builtin = match input {
            VectorInput::Constant(word) => return Ok(self.e.word(word)),
            VectorInput::Input { index, column } => return self.input(index, column),
            VectorInput::BarycentricI(mode) => return Ok(self.barycentric(mode, false)),
            VectorInput::BarycentricJ(mode) => return Ok(self.barycentric(mode, true)),
            VectorInput::Unavailable => return Err(ErrorKind::UnresolvedRegister),
            VectorInput::GroupThreadId(axis) => Builtin::GroupThreadId(axis),
            VectorInput::SampleIndex => Builtin::SampleIndex,
            VectorInput::SampleCoverage => Builtin::SampleCoverage,
        };
        self.e.value(Operation::Builtin(builtin))
    }

    fn input(&mut self, element: u32, column: u8) -> Built {
        let value = self.e.value(Operation::LoadInput { element, column })?;
        match self.e.ty(value)? {
            Type::F16 => {
                let bits = self.e.cast(value, Type::I16)?;
                self.e.extend(bits, Type::I32, false)
            }
            _ => self.e.cast(value, Type::I32),
        }
    }

    fn instruction(&mut self, instruction: &Instruction) -> Built<()> {
        if flow::is_ignored(instruction) {
            return Ok(());
        }
        match instruction.encoding {
            Encoding::Sop1 | Encoding::Sop2 | Encoding::Sopk | Encoding::Sopc | Encoding::Sopp => {
                self.scalar(instruction)
            }
            Encoding::Smem => self.scalar_memory(instruction),
            Encoding::Vintrp => self.interpolate(instruction),
            Encoding::Ds => self.share(instruction),
            Encoding::Mubuf | Encoding::Mtbuf => self.buffer(instruction),
            Encoding::Global | Encoding::Flat | Encoding::Scratch => self.global(instruction),
            Encoding::Mimg => self.image(instruction),
            Encoding::Exp => self.export(instruction),
            _ => self.vector_operation(instruction),
        }
    }

    fn unsupported<T>(instruction: &Instruction) -> Built<T> {
        Err(ErrorKind::UnsupportedInstruction(instruction.opcode))
    }

    fn vcc_any(&mut self) -> Built {
        let ty = match self.program.wave() {
            WaveSize::Wave32 => shader_ir::Type::B32,
            WaveSize::Wave64 => shader_ir::Type::B64,
        };
        let contents = scalar::vcc(ty)
            .iter()
            .map(|(operand, word)| self.content(operand, *word))
            .collect::<Built<Vec<_>>>()?;
        self.any_set(&contents)
    }

    fn terminator(
        &mut self,
        terminator: shader_ir::Terminator,
        starts: &[BlockId],
    ) -> Built<Terminator> {
        let start = |id: shader_ir::BlockId| starts[id.0 as usize + 1];
        let (condition, taken, otherwise) = match terminator {
            shader_ir::Terminator::End => {
                self.write_outputs()?;
                return Ok(Terminator::Return);
            }
            shader_ir::Terminator::Jump(target) => return Ok(Terminator::Jump(start(target))),
            shader_ir::Terminator::Branch {
                taken, otherwise, ..
            } if taken == otherwise => return Ok(Terminator::Jump(start(taken))),
            shader_ir::Terminator::Branch {
                condition,
                taken,
                otherwise,
            } => (condition, start(taken), start(otherwise)),
        };
        let (value, inverted) = match condition {
            Condition::SccSet => (self.condition(), false),
            Condition::SccClear => (self.condition(), true),
            Condition::VccNonzero => (self.vcc_any()?, false),
            Condition::VccZero => (self.vcc_any()?, true),
            Condition::ExecNonzero | Condition::ExecZero => {
                let exec = self.exec();
                (self.e.any(exec)?, condition == Condition::ExecZero)
            }
            _ => (self.e.bit(false), false),
        };
        Ok(if inverted {
            Terminator::Branch {
                condition: value,
                taken: otherwise,
                otherwise: taken,
            }
        } else {
            Terminator::Branch {
                condition: value,
                taken,
                otherwise,
            }
        })
    }

    fn is_pixel(&self) -> bool {
        matches!(self.environment.stage, Stage::Pixel { .. })
    }
}

const fn immediate(instruction: &Instruction) -> u16 {
    match instruction.attributes {
        Attributes::Immediate(value) => value,
        _ => 0,
    }
}
