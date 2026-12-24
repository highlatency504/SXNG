use super::Lowerer;
use super::emit::Built;
use super::flow::{CHANNELS, OUTPUTS, VECTORS};
use super::memory::component_type;
use crate::environment::{BarycentricMode, Packing, first_column};
use crate::error::ErrorKind;
use shader_compiler::shader::{
    Binary, Component, Conversion, Interpolation, Operation, Semantic, Stage, Type, Value,
};
use shader_ir::instruction::{
    Attributes, ExportTarget, Half, Instruction, InterpolationParameter, Select, Value as Register,
};
use shader_ir::isa::op;

const MARKER: u32 = 0x7fc5_a5a0;

const fn interpolation(mode: BarycentricMode) -> Interpolation {
    match mode {
        BarycentricMode::Center => Interpolation::Linear,
        BarycentricMode::Centroid => Interpolation::LinearCentroid,
        BarycentricMode::Sample => Interpolation::LinearSample,
        BarycentricMode::LinearCenter => Interpolation::LinearNoPerspective,
        BarycentricMode::LinearCentroid => Interpolation::LinearNoPerspectiveCentroid,
        BarycentricMode::LinearSample => Interpolation::LinearNoPerspectiveSample,
    }
}

impl Lowerer<'_> {
    pub(super) fn barycentric(&mut self, mode: BarycentricMode, second: bool) -> Value {
        let marker = self.e.word(MARKER | (mode as u32) << 1 | u32::from(second));
        self.barycentrics.insert(marker, (mode, second));
        marker
    }

    pub(super) fn interpolate(&mut self, instruction: &Instruction) -> Built<()> {
        let attribute = instruction.sources[0];
        let Register::Attribute { index, channel } = attribute.value else {
            return Self::unsupported(instruction);
        };
        if !self.is_pixel() || attribute.modifiers.select == Select::Half(Half::High) {
            return Err(ErrorKind::UnsupportedInterpolation);
        }
        let source = instruction.sources[1].value;
        let second = match instruction.opcode {
            op::V_INTERP_MOV_F32 => {
                if source != Register::Parameter(InterpolationParameter::P0) {
                    return Err(ErrorKind::UnsupportedInterpolation);
                }
                let value = self.attribute(index, channel, Interpolation::Constant)?;
                return self.finish(instruction, value);
            }
            op::V_INTERP_P2_F32 | op::V_INTERP_P2_F16 => true,
            _ => false,
        };
        let Register::Vector(register) = source else {
            return Err(ErrorKind::UnsupportedInterpolation);
        };
        let known = self.values[VECTORS + usize::from(register)]
            .and_then(|value| self.barycentrics.get(&value));
        let mode = match known {
            Some(&(mode, found)) if found == second => mode,
            _ => return Err(ErrorKind::UnsupportedInterpolation),
        };
        let value = self.attribute(index, channel, interpolation(mode))?;
        let value = if instruction.opcode == op::V_INTERP_P2_F16 {
            self.e
                .convert(Conversion::FloatTruncate, value, Type::F16)?
        } else {
            value
        };
        self.finish(instruction, value)
    }

    fn attribute(&mut self, index: u8, channel: u8, expected: Interpolation) -> Built {
        let missing = ErrorKind::MissingInput {
            attribute: index,
            channel,
        };
        let element = self
            .environment
            .inputs
            .iter()
            .position(|input| input.attribute == Some(index))
            .ok_or(missing)?;
        let input = &self.environment.inputs[element].element;
        let column = channel
            .checked_sub(first_column(input))
            .filter(|&column| column < input.columns)
            .ok_or(missing)?;
        if input.interpolation != expected {
            return Err(ErrorKind::UnsupportedInterpolation);
        }
        let value = self.e.value(Operation::LoadInput {
            element: element as u32,
            column,
        })?;
        match self.e.ty(value)? {
            Type::F16 => self.e.convert(Conversion::FloatExtend, value, Type::F32),
            _ => self.e.cast(value, Type::F32),
        }
    }

    pub(super) fn export(&mut self, instruction: &Instruction) -> Built<()> {
        let Attributes::Export {
            target,
            mask,
            compressed,
            done,
            valid_mask,
        } = instruction.attributes
        else {
            return Self::unsupported(instruction);
        };
        let exec = self.exec();
        let ignored = target == ExportTarget::Null
            || target == ExportTarget::Primitive && self.environment.stage == Stage::Vertex;
        if !ignored && mask != 0 {
            let mut found = false;
            for index in 0..self.environment.outputs.len() {
                let output = &self.environment.outputs[index];
                if output.slot.target() != target {
                    continue;
                }
                found = true;
                let first = output.first_channel();
                let (component, columns, packing) = (
                    output.element.component,
                    output.element.columns,
                    output.packing,
                );
                let stencil = output.element.semantic == Semantic::StencilReference;
                for column in 0..columns {
                    let channel = first + column;
                    if mask >> channel & 1 == 0 {
                        continue;
                    }
                    let mut value = if compressed {
                        self.unpacked(instruction, channel, packing, component)?
                    } else {
                        self.exported(instruction, channel, component)?
                    };
                    if stencil {
                        value = self.e.with(Binary::And, value, 0xff)?;
                    }
                    let slot = OUTPUTS + index * CHANNELS + usize::from(column);
                    let merged = match self.values[slot] {
                        Some(old) => self.e.select(exec, value, old)?,
                        None => value,
                    };
                    self.values[slot] = Some(merged);
                }
            }
            if !found {
                return Err(ErrorKind::MissingOutput(target));
            }
        }
        if done && valid_mask && self.is_pixel() && !self.e.is(exec, true) {
            let inactive = self.e.not(exec)?;
            self.e.effect(Operation::Discard(inactive))?;
        }
        Ok(())
    }

    fn exported(&mut self, instruction: &Instruction, channel: u8, component: Component) -> Built {
        let word = self.word(&instruction.sources[usize::from(channel)], 0)?;
        if component != Component::Float16 {
            return Ok(word);
        }
        let value = self.e.cast(word, Type::F32)?;
        let half = self
            .e
            .convert(Conversion::FloatTruncate, value, Type::F16)?;
        let bits = self.e.cast(half, Type::I16)?;
        self.e.extend(bits, Type::I32, false)
    }

    fn unpacked(
        &mut self,
        instruction: &Instruction,
        channel: u8,
        packing: Packing,
        component: Component,
    ) -> Built {
        let word = self.word(&instruction.sources[usize::from(channel / 2)], 0)?;
        let half = self.e.half(word, channel % 2 == 1)?;
        let value = match packing {
            Packing::Unsigned | Packing::Signed => {
                return self.e.extend(half, Type::I32, packing == Packing::Signed);
            }
            Packing::Float if component == Component::Float16 => {
                return self.e.extend(half, Type::I32, false);
            }
            Packing::Float => {
                let value = self.e.cast(half, Type::F16)?;
                self.e.convert(Conversion::FloatExtend, value, Type::F32)?
            }
            Packing::UnsignedNormalized => {
                let word = self.e.extend(half, Type::I32, false)?;
                let value = self
                    .e
                    .convert(Conversion::UnsignedToFloat, word, Type::F32)?;
                let scale = self.e.float(65535.0);
                self.e.binary(Binary::Divide, value, scale)?
            }
            Packing::SignedNormalized => {
                let word = self.e.extend(half, Type::I32, true)?;
                let value = self.e.convert(Conversion::SignedToFloat, word, Type::F32)?;
                let scale = self.e.float(32767.0);
                let value = self.e.binary(Binary::Divide, value, scale)?;
                let low = self.e.float(-1.0);
                self.e.binary(Binary::Maximum, value, low)?
            }
        };
        self.e.cast(value, Type::I32)
    }

    pub(super) fn write_outputs(&mut self) -> Built<()> {
        for index in 0..self.environment.outputs.len() {
            let element = &self.environment.outputs[index].element;
            let ty = component_type(element.component);
            for column in 0..element.columns {
                let slot = OUTPUTS + index * CHANNELS + usize::from(column);
                let word = match self.values[slot] {
                    Some(word) => word,
                    None => self.e.word(0),
                };
                let value = if ty == Type::F16 {
                    let bits = self.e.truncate(word, Type::I16)?;
                    self.e.cast(bits, ty)?
                } else {
                    self.e.cast(word, ty)?
                };
                self.e.effect(Operation::StoreOutput {
                    element: index as u32,
                    column,
                    value,
                })?;
            }
        }
        Ok(())
    }
}
