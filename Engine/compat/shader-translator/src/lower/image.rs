use super::Lowerer;
use super::emit::Built;
use super::memory::{component_type, role, update};
use crate::environment::{DescriptorRange, Region, View};
use crate::error::ErrorKind;
use crate::interface::{SAMPLER_SPACE, StaticSampler};
use shader_compiler::shader::{
    Access, AtomicTarget, Binary, Binding, Component, Conversion, Dimension, IntegerComparison,
    Operation, Resource, ResourceAccess, ResourceKind, Sampling, Texel, Type, Unary, Value,
};
use shader_ir::instruction::{
    Attributes, Dimension as GuestDimension, Half, Image, ImageComponent, Instruction, Role,
};
use shader_ir::isa::{Kind, Traits};

const CUBE_FACES: u64 = 6;

struct Texture {
    access: ResourceAccess,
    dimension: Dimension,
    component: Component,
    writable: bool,
}

const fn dimension(image: &Image, sampled: bool, view: View) -> Dimension {
    match image.dimension {
        GuestDimension::D1 => Dimension::D1,
        GuestDimension::D2 => Dimension::D2,
        GuestDimension::D3 => Dimension::D3,
        GuestDimension::Cube if !sampled => Dimension::D2Array,
        GuestDimension::Cube => match view {
            View::TypedCubeArray(_) => Dimension::CubeArray,
            _ => Dimension::Cube,
        },
        GuestDimension::D1Array => Dimension::D1Array,
        GuestDimension::D2Array => Dimension::D2Array,
        GuestDimension::D2Multisample => Dimension::D2Multisample,
        GuestDimension::D2MultisampleArray => Dimension::D2MultisampleArray,
    }
}

impl Lowerer<'_> {
    fn image_range(&mut self, instruction: &Instruction) -> Built<(DescriptorRange, Value)> {
        let operand = *role(instruction, Role::Resource).ok_or(ErrorKind::UnresolvedDescriptor)?;
        let Some((region, range, offset)) = self.descriptor(&operand)? else {
            return Err(ErrorKind::UnresolvedDescriptor);
        };
        match &self.environment.regions[usize::from(region)] {
            Region::Resources(ranges) => Ok((ranges[usize::from(range)], offset)),
            _ => Err(ErrorKind::UnresolvedDescriptor),
        }
    }

    fn texture(
        &mut self,
        instruction: &Instruction,
        image: &Image,
        atomic: bool,
    ) -> Built<Texture> {
        let (range, offset) = self.image_range(instruction)?;
        let (View::Typed(component) | View::TypedCubeArray(component)) = range.view else {
            return Err(ErrorKind::UnsupportedView);
        };
        let traits = instruction.traits;
        let resinfo = traits.has(Traits::RESINFO);
        let sampled = traits.any(Traits::SAMPLE.with(Traits::GATHER)) || resinfo;
        let mut dimension = dimension(image, sampled, range.view);
        if range.writable && dimension.is_cube() {
            dimension = Dimension::D2Array;
        }
        let access = if range.writable {
            Access::Write {
                coherent: image.coherence.global && !atomic || image.coherence.device,
            }
        } else {
            Access::Read
        };
        let kind = ResourceKind::Texture {
            dimension,
            texel: Texel {
                component,
                count: if atomic { 1 } else { 4 },
            },
            access,
        };
        Ok(Texture {
            access: self.heap(kind, offset)?,
            dimension,
            component,
            writable: range.writable,
        })
    }

    fn address(&mut self, image: &Image, component: ImageComponent) -> Built<Option<Value>> {
        let Some(address) = image
            .addresses
            .iter()
            .find(|address| address.component == component)
        else {
            return Ok(None);
        };
        let word = self.vector(address.register)?;
        let float = address.ty.kind == Kind::Float;
        if address.ty.bits == 32 {
            let ty = if float { Type::F32 } else { Type::I32 };
            return self.e.cast(word, ty).map(Some);
        }
        let half = self.e.half(word, address.half == Half::High)?;
        if float {
            let value = self.e.cast(half, Type::F16)?;
            self.e
                .convert(Conversion::FloatExtend, value, Type::F32)
                .map(Some)
        } else {
            self.e.extend(half, Type::I32, false).map(Some)
        }
    }

    fn addresses(&mut self, image: &Image, components: &[ImageComponent]) -> Built<Vec<Value>> {
        let mut values = Vec::with_capacity(components.len());
        for &component in components {
            values.extend(self.address(image, component)?);
        }
        Ok(values)
    }

    fn texel_position(&mut self, image: &Image) -> Built<Vec<Value>> {
        use ImageComponent::{Face, Slice, X, Y, Z};
        self.addresses(image, &[X, Y, Z, Face, Slice])
    }

    pub(super) fn image(&mut self, instruction: &Instruction) -> Built<()> {
        let Attributes::Image(image) = instruction.attributes else {
            return Self::unsupported(instruction);
        };
        let traits = instruction.traits;
        let sampled = traits.any(Traits::SAMPLE.with(Traits::GATHER));
        if traits.any(Traits::RAW.with(Traits::BVH).with(Traits::QUERY))
            || image.short_resource
            || image.unnormalized && sampled
        {
            return Self::unsupported(instruction);
        }
        if sampled {
            return self.sample(instruction, &image);
        }
        let atomic = traits.has(Traits::ATOMIC);
        let texture = self.texture(instruction, &image, atomic)?;
        if traits.has(Traits::RESINFO) {
            return self.dimensions(instruction, &image, &texture);
        }
        let coordinates = self.texel_position(&image)?;
        if traits.has(Traits::LOAD) {
            let level = if texture.writable {
                self.require_top_level(&image)?;
                None
            } else if texture.dimension.is_multisample() {
                self.address(&image, ImageComponent::Fragment)?
            } else {
                match self.address(&image, ImageComponent::Level)? {
                    Some(level) => Some(level),
                    None => Some(self.e.word(0)),
                }
            };
            let values = self.e.run(Operation::LoadTexture {
                texture: texture.access,
                coordinates,
                level,
                ty: component_type(texture.component),
            })?;
            return self.write_masked(instruction, &image, &values);
        }
        if !texture.writable {
            return Err(ErrorKind::UnsupportedView);
        }
        self.require_top_level(&image)?;
        let exec = self.exec();
        if atomic {
            let Some(update) = update(instruction.opcode.name()) else {
                return Self::unsupported(instruction);
            };
            let data = self.data_words(instruction)?;
            let guard = self.e.open(exec)?;
            let target = AtomicTarget::Resource {
                access: texture.access,
                address: coordinates,
            };
            let old = self.atomic(target, update, &data, false)?;
            let results = self.e.close(guard, vec![old])?;
            return self.write_components(instruction, &results, false);
        }
        let packed = self.stored_components(instruction, component_type(texture.component))?;
        let zero = self
            .e
            .builder()
            .constant(component_type(texture.component), 0);
        let mut values = [zero; 4];
        let enabled = (0..4).filter(|channel| image.mask >> channel & 1 != 0);
        for (channel, value) in enabled.zip(packed) {
            values[channel] = value;
        }
        let guard = self.e.open(exec)?;
        self.e.effect(Operation::StoreTexture {
            texture: texture.access,
            coordinates,
            values,
        })?;
        self.e.close(guard, Vec::new())?;
        Ok(())
    }

    fn require_top_level(&mut self, image: &Image) -> Built<()> {
        match self.address(image, ImageComponent::Level)? {
            Some(level) if self.e.known(level) != Some(0) => Err(ErrorKind::UnsupportedAddress),
            _ => Ok(()),
        }
    }

    fn write_masked(
        &mut self,
        instruction: &Instruction,
        image: &Image,
        values: &[Value],
    ) -> Built<()> {
        let enabled: Vec<Value> = values
            .iter()
            .enumerate()
            .filter(|(channel, _)| image.mask >> channel & 1 != 0)
            .map(|(_, &value)| value)
            .collect();
        if instruction.destinations.is_empty() {
            return Ok(());
        }
        self.write_components(instruction, &enabled, image.half_data)
    }

    fn dimensions(
        &mut self,
        instruction: &Instruction,
        image: &Image,
        texture: &Texture,
    ) -> Built<()> {
        let level = if texture.writable || texture.dimension.is_multisample() {
            None
        } else {
            self.address(image, ImageComponent::Level)?
        };
        let found = self.e.run(Operation::TextureSize {
            texture: texture.access,
            level,
        })?;
        let one = self.e.word(1);
        let mut values = [one; 4];
        let extents = usize::from(texture.dimension.extents());
        match texture.dimension {
            Dimension::D1Array => {
                values[0] = found[0];
                values[2] = found[1];
            }
            _ => values[..extents].copy_from_slice(&found[..extents]),
        }
        match texture.dimension {
            Dimension::Cube => values[2] = self.e.word(CUBE_FACES as u32),
            Dimension::CubeArray => {
                values[2] = self.e.with(Binary::Multiply, values[2], CUBE_FACES)?;
            }
            _ => {}
        }
        if level.is_some() {
            values[3] = found[extents];
        }
        self.write_masked(instruction, image, &values)
    }

    fn sampler(&mut self, instruction: &Instruction, comparison: bool) -> Built<ResourceAccess> {
        let operand = *role(instruction, Role::Sampler).ok_or(ErrorKind::UnresolvedDescriptor)?;
        let kind = ResourceKind::Sampler { comparison };
        if let Some((region, _, offset)) = self.descriptor(&operand)? {
            return match self.environment.regions[usize::from(region)] {
                Region::Samplers => self.heap(kind, offset),
                _ => Err(ErrorKind::UnresolvedDescriptor),
            };
        }
        let mut words = [0; 4];
        for (index, slot) in words.iter_mut().enumerate() {
            let value = self
                .word(&operand, index as u8)
                .map_err(|_| ErrorKind::UnresolvedDescriptor)?;
            *slot = self.e.known(value).ok_or(ErrorKind::UnresolvedDescriptor)? as u32;
        }
        let sampler = StaticSampler { words, comparison };
        let samplers = &mut self.interface.samplers;
        let register = match samplers.iter().position(|known| *known == sampler) {
            Some(index) => index,
            None => {
                samplers.push(sampler);
                samplers.len() - 1
            }
        };
        let resource = self.resource(Resource {
            kind,
            binding: Binding::slot(SAMPLER_SPACE, register as u32),
        });
        let index = self.e.word(0);
        Ok(ResourceAccess {
            resource,
            index,
            non_uniform: false,
        })
    }

    fn sample(&mut self, instruction: &Instruction, image: &Image) -> Built<()> {
        use ImageComponent::{Bias, Clamp, Level, PackedOffsets, Reference, Slice, X, Y, Z};
        let traits = instruction.traits;
        let compares = traits.has(Traits::COMPARE);
        let gathers = traits.has(Traits::GATHER);
        let texture = self.texture(instruction, image, false)?;
        if texture.writable {
            return Err(ErrorKind::UnsupportedView);
        }
        let sampler = self.sampler(instruction, compares)?;
        let coordinates = if texture.dimension.is_cube() {
            self.cube_direction(image, texture.dimension)?
        } else {
            self.addresses(image, &[X, Y, Z, Slice])?
        };
        let mut offsets = Vec::new();
        if let Some(packed) = self.address(image, PackedOffsets)? {
            for axis in 0..u32::from(texture.dimension.offsets()) {
                let offset = self.e.field(packed, axis * 8, 6, true)?;
                if self.e.known(offset).is_none() && !gathers {
                    return Err(ErrorKind::UnsupportedAddress);
                }
                offsets.push(offset);
            }
        }
        let reference = self.address(image, Reference)?;
        let bias = self.address(image, Bias)?;
        let clamp = self.address(image, Clamp)?;
        let mut level = self.address(image, Level)?;
        if traits.has(Traits::ZERO_LEVEL) {
            level = Some(self.e.float(0.0));
        }
        let top = level.is_none_or(|level| self.e.known(level) == Some(0));
        let gradients = traits.has(Traits::DERIVATIVES);
        let sampling = match (reference, level, bias) {
            _ if gathers && (bias.is_some() || clamp.is_some() || !top) => {
                return Self::unsupported(instruction);
            }
            (Some(reference), ..) if gathers => Sampling::GatherCompare { reference },
            _ if gathers => Sampling::Gather {
                component: image.mask.trailing_zeros() as u8,
            },
            (Some(_), _, Some(_)) => return Self::unsupported(instruction),
            (Some(_), ..) if gradients || !top => return Self::unsupported(instruction),
            (Some(reference), Some(_), _) => Sampling::CompareLevelZero { reference },
            (Some(reference), None, _) => Sampling::Compare { reference, clamp },
            _ if gradients => {
                if texture.dimension.is_cube() {
                    return Self::unsupported(instruction);
                }
                let axes = 0..texture.dimension.gradients();
                let x: Vec<_> = axes.clone().map(ImageComponent::GradientX).collect();
                let y: Vec<_> = axes.map(ImageComponent::GradientY).collect();
                Sampling::Gradient {
                    x: self.addresses(image, &x)?,
                    y: self.addresses(image, &y)?,
                    clamp,
                }
            }
            (None, Some(level), _) => Sampling::Level(level),
            (None, None, Some(bias)) => Sampling::Bias { bias, clamp },
            (None, None, None) => Sampling::Implicit { clamp },
        };
        let values = self.e.run(Operation::Sample {
            texture: texture.access,
            sampler,
            coordinates,
            offsets,
            sampling,
            ty: component_type(texture.component),
        })?;
        if gathers {
            return self.write_components(instruction, &values, image.half_data);
        }
        let values = if compares {
            let zero = self.e.float(0.0);
            let one = self.e.float(1.0);
            vec![values[0], zero, zero, one]
        } else {
            values
        };
        self.write_masked(instruction, image, &values)
    }

    fn cube_direction(&mut self, image: &Image, dimension: Dimension) -> Built<Vec<Value>> {
        use ImageComponent::{Face, X, Y};
        let position = self.addresses(image, &[X, Y, Face])?;
        let &[x, y, face] = position.as_slice() else {
            return Err(ErrorKind::UnsupportedAddress);
        };
        let two = self.e.float(2.0);
        let center = self.e.float(-3.0);
        let s = self.e.fused(x, two, center)?;
        let t = self.e.fused(y, two, center)?;
        let minus_s = self.e.unary(Unary::Negate, s)?;
        let minus_t = self.e.unary(Unary::Negate, t)?;
        let rounded = self.e.unary(Unary::RoundEven, face)?;
        let index = self
            .e
            .convert(Conversion::FloatToSigned, rounded, Type::I32)?;
        let face = self.e.with(Binary::And, index, 7)?;
        let negative = self.e.with(Binary::And, face, 1)?;
        let negative = self.e.nonzero(negative)?;
        let major = self.e.with(Binary::ShiftRight, face, 1)?;
        let minus_one = self.e.float(-1.0);
        let one = self.e.float(1.0);
        let side = self.e.select(negative, minus_one, one)?;
        let on_x = self.e.against(IntegerComparison::Equal, major, 0)?;
        let on_y = self.e.against(IntegerComparison::Equal, major, 1)?;
        let on_z = self.e.against(IntegerComparison::Equal, major, 2)?;
        let last = self.e.and(on_z, negative)?;
        let across = self.e.select(last, minus_s, s)?;
        let direction_x = self.e.select(on_x, side, across)?;
        let direction_y = self.e.select(on_y, side, minus_t)?;
        let sideways = self.e.select(negative, s, minus_s)?;
        let vertical = self.e.select(negative, minus_t, t)?;
        let depth = self.e.select(on_x, sideways, vertical)?;
        let direction_z = self.e.select(on_z, side, depth)?;
        let mut direction = vec![direction_x, direction_y, direction_z];
        if dimension == Dimension::CubeArray {
            let slice = self.e.with(Binary::SignedShiftRight, index, 3)?;
            direction.push(
                self.e
                    .convert(Conversion::SignedToFloat, slice, Type::F32)?,
            );
        }
        Ok(direction)
    }
}
