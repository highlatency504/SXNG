use super::Lowerer;
use super::emit::Built;
use super::forms::{Form, RESOURCE_BYTES, SAMPLER_BYTES, scalar_index};
use super::register::Content;
use crate::environment::{Region, RootKind, View};
use crate::error::ErrorKind;
use crate::interface::{RootView, VIEW_SPACE};
use shader_compiler::shader::{
    Access, AtomicOperation, AtomicTarget, Binary, Binding, BufferLayout, Component, Conversion,
    IntegerComparison, Operation, Resource, ResourceAccess, ResourceKind, Texel, Type, Value,
};
use shader_ir::instruction::{
    Attributes, Coherence, Half, Instruction, Operand, Role, Select, ShareOffset, Value as Register,
};
use shader_ir::isa::Traits;

const CONSTANT_ROWS: u32 = 4096;
const CONSTANT_STRIDE: u64 = 16;

#[derive(Clone, Copy, Debug)]
enum Layout {
    Constant,
    Raw,
    Structured { stride: u32 },
    Typed(Component),
}

#[derive(Clone, Copy, Debug)]
struct Buffer {
    access: ResourceAccess,
    layout: Layout,
    base: Option<Value>,
    stride: u32,
    writable: bool,
}

#[derive(Clone, Copy, Debug)]
struct Address {
    index: Option<Value>,
    offset: Value,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Update {
    Native(AtomicOperation),
    Subtract,
    SubtractFrom,
    Compare,
    Increment,
    Decrement,
    Masked,
    Float(Binary),
}

pub(super) fn update(name: &str) -> Option<Update> {
    let operation = match name.split_once("ATOMIC_") {
        Some((_, operation)) => operation,
        None => name.strip_prefix("DS_")?,
    };
    if operation.ends_with("64") || operation.ends_with("X2") {
        return None;
    }
    let kind = operation.rsplit('_').next()?;
    Some(match (operation.split('_').next()?, kind) {
        ("ADD", "F32") => Update::Float(Binary::Add),
        ("ADD", _) => Update::Native(AtomicOperation::Add),
        ("SUB", _) => Update::Subtract,
        ("RSUB", _) => Update::SubtractFrom,
        ("INC", _) => Update::Increment,
        ("DEC", _) => Update::Decrement,
        ("MIN", "F32") | ("FMIN", _) => Update::Float(Binary::Minimum),
        ("MAX", "F32") | ("FMAX", _) => Update::Float(Binary::Maximum),
        ("MIN", "I32") | ("SMIN", _) => Update::Native(AtomicOperation::SignedMinimum),
        ("MAX", "I32") | ("SMAX", _) => Update::Native(AtomicOperation::SignedMaximum),
        ("MIN" | "UMIN", _) => Update::Native(AtomicOperation::UnsignedMinimum),
        ("MAX" | "UMAX", _) => Update::Native(AtomicOperation::UnsignedMaximum),
        ("AND", _) => Update::Native(AtomicOperation::And),
        ("OR", _) => Update::Native(AtomicOperation::Or),
        ("XOR", _) => Update::Native(AtomicOperation::Xor),
        ("SWAP" | "WRXCHG", _) => Update::Native(AtomicOperation::Exchange),
        ("CMPSWAP", _) | ("CMPST", "B32") => Update::Compare,
        ("MSKOR", _) => Update::Masked,
        _ => return None,
    })
}

fn narrow(name: &str) -> Option<(u32, bool)> {
    let has = |parts: &[&str]| parts.iter().any(|part| name.contains(part));
    if has(&["SBYTE", "_I8"]) {
        Some((8, true))
    } else if has(&["_UBYTE", "_BYTE", "_U8", "_B8"]) {
        Some((8, false))
    } else if has(&["SSHORT", "_I16"]) {
        Some((16, true))
    } else if has(&["_USHORT", "_SHORT", "_U16", "_B16"]) {
        Some((16, false))
    } else {
        None
    }
}

const fn dword_format(format: u8) -> Option<(usize, bool)> {
    Some(match format {
        20 | 21 => (1, false),
        22 => (1, true),
        62 | 63 => (2, false),
        64 => (2, true),
        72 | 73 => (3, false),
        74 => (3, true),
        75 | 76 => (4, false),
        77 => (4, true),
        _ => return None,
    })
}

pub(super) fn role(instruction: &Instruction, role: Role) -> Option<&Operand> {
    instruction
        .sources
        .iter()
        .find(|operand| operand.role == role)
}

impl Lowerer<'_> {
    pub(super) fn heap(&mut self, kind: ResourceKind, offset: Value) -> Built<ResourceAccess> {
        let resource = self.resource(Resource {
            kind,
            binding: Binding::Heap,
        });
        let bytes = if matches!(kind, ResourceKind::Sampler { .. }) {
            self.interface.sampler_heap = true;
            SAMPLER_BYTES
        } else {
            self.interface.resource_heap = true;
            RESOURCE_BYTES
        };
        let index = self
            .e
            .with(Binary::ShiftRight, offset, bytes.trailing_zeros().into())?;
        Ok(ResourceAccess {
            resource,
            index,
            non_uniform: false,
        })
    }

    pub(super) fn descriptor(&mut self, operand: &Operand) -> Built<Option<(u16, u16, Value)>> {
        let Some(first) = scalar_index(operand.value) else {
            return Ok(None);
        };
        let Form::Descriptor {
            region,
            range,
            word: 0,
        } = self.forms.registers[first]
        else {
            return Ok(None);
        };
        for word in 1..operand.ty.registers() {
            let expected = Form::Descriptor {
                region,
                range,
                word,
            };
            if self.forms.registers[first + usize::from(word)] != expected {
                return Ok(None);
            }
        }
        let offset = self.values[first].ok_or(ErrorKind::UnresolvedDescriptor)?;
        Ok(Some((region, range, offset)))
    }

    fn root(&mut self, region: u16, base: Value, stride: u32) -> Built<Buffer> {
        let Region::Memory { kind, register } = self.environment.regions[usize::from(region)]
        else {
            return Err(ErrorKind::UnresolvedDescriptor);
        };
        let view = RootView { kind, register };
        if !self.interface.views.contains(&view) {
            self.interface.views.push(view);
        }
        let (kind, layout) = match kind {
            RootKind::Constant => (
                ResourceKind::ConstantBuffer {
                    rows: CONSTANT_ROWS,
                },
                Layout::Constant,
            ),
            RootKind::Read => (
                ResourceKind::Buffer {
                    layout: BufferLayout::Raw,
                    access: Access::Read,
                },
                Layout::Raw,
            ),
            RootKind::Write => (
                ResourceKind::Buffer {
                    layout: BufferLayout::Raw,
                    access: Access::Write { coherent: false },
                },
                Layout::Raw,
            ),
        };
        let resource = self.resource(Resource {
            kind,
            binding: Binding::slot(VIEW_SPACE, register),
        });
        let index = self.e.word(0);
        Ok(Buffer {
            access: ResourceAccess {
                resource,
                index,
                non_uniform: false,
            },
            layout,
            base: Some(base),
            stride,
            writable: view.kind == RootKind::Write,
        })
    }

    fn pointer(&mut self, operand: &Operand) -> Built<Buffer> {
        let Some(first) = scalar_index(operand.value) else {
            return Err(ErrorKind::UnresolvedDescriptor);
        };
        let forms = &self.forms.registers;
        match (forms[first], forms[first + 1], self.values[first]) {
            (
                Form::PointerLow(low),
                Form::PointerHigh {
                    region: high,
                    stride,
                },
                Some(base),
            ) if low == high && (stride == 0 || operand.role == Role::Resource) => {
                self.root(low, base, stride.into())
            }
            _ => Err(ErrorKind::UnresolvedDescriptor),
        }
    }

    fn view(&mut self, operand: &Operand, coherence: Coherence, atomic: bool) -> Built<Buffer> {
        let Some((region, range, offset)) = self.descriptor(operand)? else {
            return self.pointer(operand);
        };
        let Region::Resources(ranges) = &self.environment.regions[usize::from(region)] else {
            return Err(ErrorKind::UnresolvedDescriptor);
        };
        let range = ranges[usize::from(range)];
        let access = if range.writable {
            Access::Write {
                coherent: coherence.global || coherence.device,
            }
        } else {
            Access::Read
        };
        let buffer = |layout| ResourceKind::Buffer { layout, access };
        let (kind, layout) = match range.view {
            View::Constant => (
                ResourceKind::ConstantBuffer {
                    rows: CONSTANT_ROWS,
                },
                Layout::Constant,
            ),
            View::Raw => (buffer(BufferLayout::Raw), Layout::Raw),
            View::Structured { stride } => (
                buffer(BufferLayout::Structured { stride }),
                Layout::Structured { stride },
            ),
            View::Typed(component) => (
                buffer(BufferLayout::Typed(Texel {
                    component,
                    count: if atomic { 1 } else { 4 },
                })),
                Layout::Typed(component),
            ),
            View::TypedCubeArray(_) => return Err(ErrorKind::UnsupportedView),
        };
        Ok(Buffer {
            access: self.heap(kind, offset)?,
            layout,
            base: None,
            stride: 0,
            writable: range.writable,
        })
    }

    fn constant_word(&mut self, access: ResourceAccess, offset: Value) -> Built {
        let row = self.e.with(Binary::ShiftRight, offset, 4)?;
        let values: [Value; 4] = self.e.values(Operation::LoadConstants {
            buffer: access,
            row,
            ty: Type::I32,
        })?;
        let column = self.e.field(offset, 2, 2, false)?;
        let mut result = values[3];
        for index in (0..3).rev() {
            let here = self
                .e
                .against(IntegerComparison::Equal, column, index as u64)?;
            result = self.e.select(here, values[index], result)?;
        }
        Ok(result)
    }

    fn place(&mut self, buffer: &Buffer, address: Address, extra: u32) -> Built<Vec<Value>> {
        let offset = self.e.with(Binary::Add, address.offset, extra.into())?;
        let offset = match buffer.base {
            Some(base) => self.e.add(base, offset)?,
            None => offset,
        };
        match (buffer.layout, address.index) {
            (Layout::Constant, Some(index)) => {
                let start = self.e.with(Binary::Multiply, index, CONSTANT_STRIDE)?;
                Ok(vec![self.e.add(start, offset)?])
            }
            (Layout::Constant | Layout::Raw, None) => Ok(vec![offset]),
            (Layout::Structured { .. }, Some(index)) => Ok(vec![index, offset]),
            (Layout::Structured { stride }, None) => Ok(vec![
                self.e.with(Binary::UnsignedDivide, offset, stride.into())?,
                self.e
                    .with(Binary::UnsignedRemainder, offset, stride.into())?,
            ]),
            (Layout::Raw, Some(index)) if buffer.stride > 0 => {
                let start = self.e.with(Binary::Multiply, index, buffer.stride.into())?;
                Ok(vec![self.e.add(start, offset)?])
            }
            (Layout::Raw, Some(_)) => Err(ErrorKind::UnsupportedAddress),
            (Layout::Typed(_), Some(index)) if self.e.known(offset) == Some(0) => Ok(vec![index]),
            (Layout::Typed(_), _) => Err(ErrorKind::UnsupportedAddress),
        }
    }

    fn load_words(&mut self, buffer: &Buffer, address: Address, count: usize) -> Built<Vec<Value>> {
        let mut words = Vec::with_capacity(count);
        while words.len() < count {
            let place = self.place(buffer, address, words.len() as u32 * 4)?;
            if let Layout::Constant = buffer.layout {
                words.push(self.constant_word(buffer.access, place[0])?);
                continue;
            }
            words.extend(self.e.run(Operation::LoadBuffer {
                buffer: buffer.access,
                address: place,
                ty: Type::I32,
                count: (count - words.len()).min(4) as u8,
            })?);
        }
        Ok(words)
    }

    pub(super) fn scalar_memory(&mut self, instruction: &Instruction) -> Built<()> {
        let Attributes::ScalarMemory { offset, coherence } = instruction.attributes else {
            return Self::unsupported(instruction);
        };
        let base = instruction.sources[0];
        let mut address = self.e.word(offset as u32);
        if let Some(operand) = instruction.sources.get(1) {
            let extra = self.word(operand, 0)?;
            address = self.e.add(extra, address)?;
        }
        let target = instruction.destinations[0];
        let count = usize::from(target.ty.registers());
        if base.role == Role::Address
            && let Some(first) = scalar_index(base.value)
            && let Form::PointerLow(region) = self.forms.registers[first]
            && !matches!(
                self.environment.regions[usize::from(region)],
                Region::Memory { .. }
            )
        {
            return self.load_descriptors(instruction, first, address);
        }
        let buffer = if base.role == Role::Resource {
            self.view(&base, coherence, false)?
        } else {
            self.pointer(&base)?
        };
        let address = Address {
            index: None,
            offset: self.e.with(Binary::And, address, !3)?,
        };
        let words = self.load_words(&buffer, address, count)?;
        let contents: Vec<Content> = words.into_iter().map(Content::word).collect();
        self.set_scalar(target.value, &contents)
    }

    fn load_descriptors(
        &mut self,
        instruction: &Instruction,
        first: usize,
        address: Value,
    ) -> Built<()> {
        let base = self.values[first].ok_or(ErrorKind::UnresolvedDescriptor)?;
        let start = self.e.add(base, address)?;
        let target = instruction.destinations[0];
        let index =
            scalar_index(target.value).ok_or(ErrorKind::UnsupportedOperand(target.value))?;
        for word in 0..usize::from(target.ty.registers()) {
            let form = self.next.registers[index + word];
            let Form::Descriptor { word: part, .. } = form else {
                self.values[index + word] = None;
                continue;
            };
            let distance = (word as u32 * 4).wrapping_sub(u32::from(part) * 4);
            let slot = self.e.with(Binary::Add, start, distance.into())?;
            self.values[index + word] = Some(slot);
        }
        Ok(())
    }

    fn guarded(
        &mut self,
        condition: Value,
        body: impl FnOnce(&mut Self) -> Built<Vec<Value>>,
    ) -> Built<Vec<Value>> {
        let guard = self.e.open(condition)?;
        let values = body(self)?;
        self.e.close(guard, values)
    }

    fn write_words(&mut self, instruction: &Instruction, words: &[Value]) -> Built<()> {
        let Some(&Operand {
            value: Register::Vector(register),
            ..
        }) = instruction.destinations.first()
        else {
            return Ok(());
        };
        for (index, &word) in words.iter().enumerate() {
            self.set_vector(register + index as u8, word)?;
        }
        self.write_status(instruction)
    }

    pub(super) fn write_status(&mut self, instruction: &Instruction) -> Built<()> {
        match instruction.destinations.get(1).map(|operand| operand.value) {
            Some(Register::Vector(register)) => {
                let resident = self.e.word(0);
                self.set_vector(register, resident)
            }
            _ => Ok(()),
        }
    }

    pub(super) fn write_components(
        &mut self,
        instruction: &Instruction,
        values: &[Value],
        half: bool,
    ) -> Built<()> {
        let mut words = Vec::with_capacity(4);
        if !half {
            for &value in values {
                words.push(self.e.cast(value, Type::I32)?);
            }
            return self.write_words(instruction, &words);
        }
        let mut halves = Vec::with_capacity(4);
        for &value in values {
            halves.push(match self.e.ty(value)? {
                Type::F32 => self
                    .e
                    .convert(Conversion::FloatTruncate, value, Type::F16)?,
                Type::I32 => self.e.truncate(value, Type::I16)?,
                _ => value,
            });
        }
        if let &[single] = halves.as_slice() {
            self.store(instruction, 0, single)?;
            return self.write_status(instruction);
        }
        for pair in halves.chunks(2) {
            let high = match pair.get(1) {
                Some(&high) => high,
                None => self.e.builder().constant(Type::I16, 0),
            };
            words.push(self.e.pack([pair[0], high])?);
        }
        self.write_words(instruction, &words)
    }

    pub(super) fn data_words(&mut self, instruction: &Instruction) -> Built<Vec<Value>> {
        let mut words = Vec::with_capacity(4);
        for operand in instruction.sources.iter() {
            if operand.role != Role::Data {
                continue;
            }
            for word in 0..operand.ty.registers() {
                let value = self.word(operand, word)?;
                words.push(if operand.modifiers.select == Select::Half(Half::High) {
                    self.e.field(value, 16, 16, false)?
                } else {
                    value
                });
            }
        }
        Ok(words)
    }

    fn extract_narrow(&mut self, word: Value, offset: Value, bits: u32, signed: bool) -> Built {
        let bytes = self.e.with(Binary::And, offset, 3)?;
        let shift = self.e.with(Binary::ShiftLeft, bytes, 3)?;
        let shifted = self.e.binary(Binary::ShiftRight, word, shift)?;
        self.e.field(shifted, 0, bits, signed)
    }

    fn put_narrow(&mut self, instruction: &Instruction, value: Value) -> Built<()> {
        let value = if instruction.destinations[0].ty.bits == 16 {
            self.e.truncate(value, Type::I16)?
        } else {
            value
        };
        self.store(instruction, 0, value)
    }

    fn store_narrow(
        &mut self,
        target: AtomicTarget,
        value: Value,
        offset: Value,
        bits: u32,
    ) -> Built<()> {
        let bytes = self.e.with(Binary::And, offset, 3)?;
        let shift = self.e.with(Binary::ShiftLeft, bytes, 3)?;
        let ones = self.e.word((1 << bits) - 1);
        let mask = self.e.binary(Binary::ShiftLeft, ones, shift)?;
        let kept = self.e.not(mask)?;
        let field = self.e.and(value, ones)?;
        let placed = self.e.binary(Binary::ShiftLeft, field, shift)?;
        for (operation, value) in [(AtomicOperation::And, kept), (AtomicOperation::Or, placed)] {
            self.e.effect(Operation::Atomic {
                operation,
                target: target.clone(),
                value,
            })?;
        }
        Ok(())
    }

    pub(super) fn atomic(
        &mut self,
        target: AtomicTarget,
        update: Update,
        data: &[Value],
        shared: bool,
    ) -> Built {
        let &[value, ref rest @ ..] = data else {
            return Err(ErrorKind::UnresolvedRegister);
        };
        let second = rest.first().copied().unwrap_or(value);
        match update {
            Update::Native(operation) => self.e.value(Operation::Atomic {
                operation,
                target,
                value,
            }),
            Update::Subtract => {
                let zero = self.e.word(0);
                let value = self.e.subtract(zero, value)?;
                self.e.value(Operation::Atomic {
                    operation: AtomicOperation::Add,
                    target,
                    value,
                })
            }
            Update::Compare => {
                let (value, expected) = if shared {
                    (second, value)
                } else {
                    (value, second)
                };
                self.e.value(Operation::CompareExchange {
                    target,
                    expected,
                    value,
                })
            }
            Update::SubtractFrom => self.e.exchange(target, |e, old| e.subtract(value, old)),
            Update::Masked => self.e.exchange(target, |e, old| {
                let kept = e.not(value)?;
                let kept = e.and(old, kept)?;
                e.or(kept, second)
            }),
            Update::Increment => self.e.exchange(target, |e, old| {
                let next = e.with(Binary::Add, old, 1)?;
                let wraps = e.integers(IntegerComparison::UnsignedGreaterEqual, old, value)?;
                let zero = e.word(0);
                e.select(wraps, zero, next)
            }),
            Update::Decrement => self.e.exchange(target, |e, old| {
                let next = e.with(Binary::Subtract, old, 1)?;
                let above = e.integers(IntegerComparison::UnsignedGreater, old, value)?;
                let empty = e.against(IntegerComparison::Equal, old, 0)?;
                let wraps = e.or(above, empty)?;
                e.select(wraps, value, next)
            }),
            Update::Float(operation) => self.e.exchange(target, |e, old| {
                let old = e.cast(old, Type::F32)?;
                let value = e.cast(value, Type::F32)?;
                let result = e.binary(operation, old, value)?;
                e.cast(result, Type::I32)
            }),
        }
    }

    pub(super) fn buffer(&mut self, instruction: &Instruction) -> Built<()> {
        let Attributes::Buffer {
            offset,
            indexed,
            offset_register,
            format,
            coherence,
            ..
        } = instruction.attributes
        else {
            return Self::unsupported(instruction);
        };
        let resource = *role(instruction, Role::Resource).ok_or(ErrorKind::UnresolvedDescriptor)?;
        let base = *role(instruction, Role::Offset).ok_or(ErrorKind::UnsupportedAddress)?;
        let mut total = self.word(&base, 0)?;
        let mut index = None;
        if let Some(&registers) = role(instruction, Role::Address) {
            if indexed {
                index = Some(self.word(&registers, 0)?);
            }
            if offset_register {
                let register = self.word(&registers, u8::from(indexed))?;
                total = self.e.add(total, register)?;
            }
        }
        let address = Address {
            index,
            offset: self.e.with(Binary::Add, total, offset.into())?,
        };
        let buffer = self.view(&resource, coherence, instruction.traits.has(Traits::ATOMIC))?;
        if instruction.traits.has(Traits::FORMAT) {
            self.formatted(instruction, &buffer, address, format)
        } else {
            self.access(instruction, &buffer, address)
        }
    }

    pub(super) fn global(&mut self, instruction: &Instruction) -> Built<()> {
        let Attributes::Memory { offset, .. } = instruction.attributes else {
            return Self::unsupported(instruction);
        };
        let base = *role(instruction, Role::Address).ok_or(ErrorKind::UnsupportedAddress)?;
        if base.ty.registers() != 2 || matches!(base.value, Register::Vector(_)) {
            return Err(ErrorKind::UnsupportedAddress);
        }
        let buffer = self.pointer(&base)?;
        let mut total = self.e.word(i32::from(offset) as u32);
        if let Some(&register) = role(instruction, Role::Offset) {
            let register = self.word(&register, 0)?;
            total = self.e.add(register, total)?;
        }
        let address = Address {
            index: None,
            offset: total,
        };
        self.access(instruction, &buffer, address)
    }

    fn access(
        &mut self,
        instruction: &Instruction,
        buffer: &Buffer,
        address: Address,
    ) -> Built<()> {
        let traits = instruction.traits;
        let name = instruction.opcode.name();
        let exec = self.exec();
        if !buffer.writable && !traits.has(Traits::LOAD) {
            return Err(ErrorKind::UnsupportedView);
        }
        if matches!(buffer.layout, Layout::Typed(_)) && !traits.has(Traits::ATOMIC) {
            return Err(ErrorKind::UnsupportedView);
        }
        if traits.has(Traits::LOAD) {
            let count = usize::from(instruction.destinations[0].ty.registers());
            let condition = if buffer.base.is_some() {
                exec
            } else {
                self.e.bit(true)
            };
            let narrow = narrow(name);
            let words = self.guarded(condition, |lowerer| {
                let Some((bits, signed)) = narrow else {
                    return lowerer.load_words(buffer, address, count);
                };
                let aligned = lowerer.e.with(Binary::And, address.offset, !3)?;
                let whole = Address {
                    offset: aligned,
                    ..address
                };
                let word = lowerer.load_words(buffer, whole, 1)?[0];
                Ok(vec![lowerer.extract_narrow(
                    word,
                    address.offset,
                    bits,
                    signed,
                )?])
            })?;
            return if narrow.is_some() {
                self.put_narrow(instruction, words[0])
            } else {
                self.write_words(instruction, &words)
            };
        }
        let data = self.data_words(instruction)?;
        if traits.has(Traits::STORE) {
            let narrow = narrow(name);
            self.guarded(exec, |lowerer| {
                match narrow {
                    Some((bits, _)) => {
                        let aligned = lowerer.e.with(Binary::And, address.offset, !3)?;
                        let whole = Address {
                            offset: aligned,
                            ..address
                        };
                        let target = AtomicTarget::Resource {
                            access: buffer.access,
                            address: lowerer.place(buffer, whole, 0)?,
                        };
                        lowerer.store_narrow(target, data[0], address.offset, bits)?;
                    }
                    None => {
                        let address = lowerer.place(buffer, address, 0)?;
                        lowerer.e.effect(Operation::StoreBuffer {
                            buffer: buffer.access,
                            address,
                            values: data,
                        })?;
                    }
                }
                Ok(Vec::new())
            })?;
            return Ok(());
        }
        let Some(update) = update(name) else {
            return Self::unsupported(instruction);
        };
        let results = self.guarded(exec, |lowerer| {
            let target = AtomicTarget::Resource {
                access: buffer.access,
                address: lowerer.place(buffer, address, 0)?,
            };
            Ok(vec![lowerer.atomic(target, update, &data, false)?])
        })?;
        self.write_words(instruction, &results)
    }

    fn formatted(
        &mut self,
        instruction: &Instruction,
        buffer: &Buffer,
        address: Address,
        format: Option<u8>,
    ) -> Built<()> {
        let exec = self.exec();
        if !buffer.writable && !instruction.traits.has(Traits::LOAD) {
            return Err(ErrorKind::UnsupportedView);
        }
        if let Some(format) = format {
            let half = instruction.opcode.name().contains("D16");
            let Some((count, float)) = dword_format(format).filter(|_| !half) else {
                return Self::unsupported(instruction);
            };
            if instruction.traits.has(Traits::STORE) {
                let mut data = self.data_words(instruction)?;
                data.truncate(count);
                self.guarded(exec, |lowerer| {
                    let address = lowerer.place(buffer, address, 0)?;
                    lowerer.e.effect(Operation::StoreBuffer {
                        buffer: buffer.access,
                        address,
                        values: data,
                    })?;
                    Ok(Vec::new())
                })?;
                return Ok(());
            }
            let wanted = usize::from(instruction.destinations[0].ty.registers());
            let condition = if buffer.base.is_some() {
                exec
            } else {
                self.e.bit(true)
            };
            let mut words = self.guarded(condition, |lowerer| {
                lowerer.load_words(buffer, address, count.min(wanted))
            })?;
            while words.len() < wanted {
                let missing = match (words.len(), float) {
                    (3, true) => 1.0_f32.to_bits(),
                    (3, false) => 1,
                    _ => 0,
                };
                words.push(self.e.word(missing));
            }
            return self.write_words(instruction, &words);
        }
        let Layout::Typed(component) = buffer.layout else {
            return Err(ErrorKind::UnsupportedView);
        };
        let place = self.place(buffer, address, 0)?;
        let ty = component_type(component);
        if instruction.traits.has(Traits::LOAD) {
            let ty_out = instruction.destinations[0].ty;
            let count = if ty_out.bits == 16 {
                ty_out.lanes
            } else {
                ty_out.registers()
            };
            let values = self.e.run(Operation::LoadBuffer {
                buffer: buffer.access,
                address: place,
                ty,
                count: 4,
            })?;
            return self.write_components(
                instruction,
                &values[..usize::from(count)],
                ty_out.bits == 16,
            );
        }
        let values = self.stored_components(instruction, ty)?;
        self.guarded(exec, |lowerer| {
            lowerer.e.effect(Operation::StoreBuffer {
                buffer: buffer.access,
                address: place,
                values: values.to_vec(),
            })?;
            Ok(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn stored_components(
        &mut self,
        instruction: &Instruction,
        ty: Type,
    ) -> Built<[Value; 4]> {
        let data = *role(instruction, Role::Data).ok_or(ErrorKind::UnresolvedRegister)?;
        let half = data.ty.bits == 16;
        let count = if half {
            data.ty.lanes
        } else {
            data.ty.registers()
        };
        let mut values = [self.e.builder().constant(ty, 0); 4];
        for (index, slot) in values.iter_mut().enumerate().take(usize::from(count)) {
            let index = index as u8;
            if !half {
                let word = self.word(&data, index)?;
                *slot = self.e.cast(word, ty)?;
                continue;
            }
            let word = self.word(&data, index / 2)?;
            let high = index % 2 == 1 || data.modifiers.select == Select::Half(Half::High);
            let bits = self.e.half(word, high)?;
            *slot = match ty {
                Type::F32 => {
                    let value = self.e.cast(bits, Type::F16)?;
                    self.e.convert(Conversion::FloatExtend, value, ty)?
                }
                Type::I32 => self.e.extend(bits, ty, false)?,
                _ => self.e.cast(bits, ty)?,
            };
        }
        Ok(values)
    }

    fn shared_word(&mut self, address: Value, extra: u32) -> Built<(Value, Value)> {
        let bytes = self.e.with(Binary::Add, address, extra.into())?;
        let word = self.e.with(Binary::ShiftRight, bytes, 2)?;
        let words = self.environment.shared_bytes.div_ceil(4);
        let inside = self
            .e
            .against(IntegerComparison::UnsignedLess, word, words.into())?;
        let zero = self.e.word(0);
        let word = self.e.select(inside, word, zero)?;
        Ok((word, inside))
    }

    fn load_shared(&mut self, address: Value, extra: u32) -> Built {
        let (word, inside) = self.shared_word(address, extra)?;
        let value = self.e.value(Operation::LoadShared(word))?;
        let zero = self.e.word(0);
        self.e.select(inside, value, zero)
    }

    pub(super) fn share(&mut self, instruction: &Instruction) -> Built<()> {
        let Attributes::Share {
            offset,
            global: false,
        } = instruction.attributes
        else {
            return Self::unsupported(instruction);
        };
        let traits = instruction.traits;
        let class = Traits::LOAD.with(Traits::STORE).with(Traits::ATOMIC);
        let Some(&register) = role(instruction, Role::Address).filter(|_| traits.any(class)) else {
            return Self::unsupported(instruction);
        };
        let address = self.word(&register, 0)?;
        let offsets = match offset {
            ShareOffset::Single(offset) => vec![u32::from(offset)],
            ShareOffset::Pair(offsets) => offsets.to_vec(),
        };
        let exec = self.exec();
        let name = instruction.opcode.name();
        if traits.has(Traits::LOAD) {
            if let Some((bits, signed)) = narrow(name) {
                let bytes = self.e.with(Binary::Add, address, offsets[0].into())?;
                let word = self.load_shared(bytes, 0)?;
                let value = self.extract_narrow(word, bytes, bits, signed)?;
                return self.put_narrow(instruction, value);
            }
            let total = usize::from(instruction.destinations[0].ty.registers());
            let each = total / offsets.len();
            let mut words = Vec::with_capacity(total);
            for offset in offsets {
                for word in 0..each {
                    words.push(self.load_shared(address, offset + word as u32 * 4)?);
                }
            }
            return self.write_words(instruction, &words);
        }
        let data = self.data_words(instruction)?;
        if traits.has(Traits::STORE) {
            if let Some((bits, _)) = narrow(name) {
                let bytes = self.e.with(Binary::Add, address, offsets[0].into())?;
                let (word, inside) = self.shared_word(bytes, 0)?;
                let condition = self.e.and(exec, inside)?;
                self.guarded(condition, |lowerer| {
                    let target = AtomicTarget::Shared(word);
                    lowerer.store_narrow(target, data[0], bytes, bits)?;
                    Ok(Vec::new())
                })?;
                return Ok(());
            }
            let each = data.len() / offsets.len();
            for (index, &value) in data.iter().enumerate() {
                let extra = offsets[index / each] + (index % each) as u32 * 4;
                let (word, inside) = self.shared_word(address, extra)?;
                let condition = self.e.and(exec, inside)?;
                self.guarded(condition, |lowerer| {
                    lowerer.e.effect(Operation::StoreShared {
                        address: word,
                        value,
                    })?;
                    Ok(Vec::new())
                })?;
            }
            return Ok(());
        }
        let Some(update) = update(name).filter(|_| offsets.len() == 1) else {
            return Self::unsupported(instruction);
        };
        let (word, inside) = self.shared_word(address, offsets[0])?;
        let condition = self.e.and(exec, inside)?;
        let results = self.guarded(condition, |lowerer| {
            let target = AtomicTarget::Shared(word);
            Ok(vec![lowerer.atomic(target, update, &data, true)?])
        })?;
        self.write_words(instruction, &results)
    }
}

pub(super) const fn component_type(component: Component) -> Type {
    match component {
        Component::Float16 => Type::F16,
        Component::Float32 => Type::F32,
        Component::Signed32 | Component::Unsigned32 => Type::I32,
    }
}
