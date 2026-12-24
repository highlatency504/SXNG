use super::{
    Access, AtomicTarget, Binary, Binding, BufferLayout, Builtin, Component, Conversion,
    Definition, Dimension, Element, Operation, Reduction, ResourceAccess, ResourceKind, Sampling,
    Shader, Stage, Ternary, Texel, Type, Unary, Value,
};
use crate::error::ErrorKind;

type Types = Result<Vec<Type>, ErrorKind>;

pub(super) fn ty(shader: &Shader, value: Value) -> Result<Type, ErrorKind> {
    shader
        .values
        .get(value.0 as usize)
        .map(|info| info.ty)
        .ok_or(ErrorKind::UnknownValue(value))
}

impl Component {
    pub(crate) const fn ty(self) -> Type {
        match self {
            Self::Float16 => Type::F16,
            Self::Float32 => Type::F32,
            Self::Signed32 | Self::Unsigned32 => Type::I32,
        }
    }
}

struct Rules<'a>(&'a Shader);

pub(super) fn results(shader: &Shader, operation: &Operation) -> Types {
    Rules(shader).results(operation)
}

fn single(ty: Type) -> Types {
    Ok(vec![ty])
}

fn support(ty: Type, supported: bool) -> Result<(), ErrorKind> {
    if supported {
        Ok(())
    } else {
        Err(ErrorKind::UnsupportedType(ty))
    }
}

fn count(expected: u8, found: usize) -> Result<(), ErrorKind> {
    if usize::from(expected) == found {
        Ok(())
    } else {
        Err(ErrorKind::OperandCount {
            expected,
            found: u8::try_from(found).unwrap_or(u8::MAX),
        })
    }
}

fn within(maximum: u8, found: usize) -> Result<(), ErrorKind> {
    if (1..=usize::from(maximum)).contains(&found) {
        Ok(())
    } else {
        count(maximum, found)
    }
}

impl Rules<'_> {
    fn ty(&self, value: Value) -> Result<Type, ErrorKind> {
        ty(self.0, value)
    }

    fn expect(&self, value: Value, expected: Type) -> Result<(), ErrorKind> {
        let found = self.ty(value)?;
        if found == expected {
            Ok(())
        } else {
            Err(ErrorKind::TypeMismatch { expected, found })
        }
    }

    fn same(&self, values: &[Value]) -> Result<Type, ErrorKind> {
        let [first, rest @ ..] = values else {
            return Err(ErrorKind::OperandCount {
                expected: 1,
                found: 0,
            });
        };
        let ty = self.ty(*first)?;
        for &value in rest {
            self.expect(value, ty)?;
        }
        Ok(ty)
    }

    fn all(&self, values: &[Value], ty: Type) -> Result<(), ErrorKind> {
        values.iter().try_for_each(|&value| self.expect(value, ty))
    }

    fn compute(&self) -> Result<(), ErrorKind> {
        match self.0.stage {
            Stage::Compute { .. } => Ok(()),
            _ => Err(ErrorKind::StageMismatch),
        }
    }

    fn pixel(&self) -> Result<(), ErrorKind> {
        match self.0.stage {
            Stage::Pixel { .. } => Ok(()),
            _ => Err(ErrorKind::StageMismatch),
        }
    }

    fn resource(&self, access: ResourceAccess) -> Result<ResourceKind, ErrorKind> {
        let resource = self
            .0
            .resources
            .get(access.resource.0 as usize)
            .ok_or(ErrorKind::UnknownResource(access.resource))?;
        self.expect(access.index, Type::I32)?;
        if let Definition::Constant(index) = self.0.values[access.index.0 as usize].definition
            && matches!(resource.binding, Binding::Range { count: Some(count), .. } if index >= count.into())
        {
            return Err(ErrorKind::InvalidBinding);
        }
        Ok(resource.kind)
    }

    fn buffer(&self, access: ResourceAccess) -> Result<(BufferLayout, Access), ErrorKind> {
        match self.resource(access)? {
            ResourceKind::Buffer { layout, access } => Ok((layout, access)),
            _ => Err(ErrorKind::ResourceMismatch(access.resource)),
        }
    }

    fn texture(&self, access: ResourceAccess) -> Result<(Dimension, Texel, Access), ErrorKind> {
        match self.resource(access)? {
            ResourceKind::Texture {
                dimension,
                texel,
                access,
            } => Ok((dimension, texel, access)),
            _ => Err(ErrorKind::ResourceMismatch(access.resource)),
        }
    }

    fn address(&self, layout: BufferLayout, address: &[Value]) -> Result<(), ErrorKind> {
        let expected = if matches!(layout, BufferLayout::Structured { .. }) {
            2
        } else {
            1
        };
        count(expected, address.len())?;
        self.all(address, Type::I32)
    }

    fn element<'e>(
        &self,
        elements: &'e [Element],
        index: u32,
        column: u8,
    ) -> Result<&'e Element, ErrorKind> {
        elements
            .get(index as usize)
            .filter(|element| column < element.columns)
            .ok_or(ErrorKind::UnknownElement(index))
    }

    fn atomic(&self, target: &AtomicTarget, values: &[Value]) -> Types {
        match target {
            AtomicTarget::Shared(address) => self.shared(*address)?,
            AtomicTarget::Resource { access, address } => {
                let mismatch = ErrorKind::ResourceMismatch(access.resource);
                let integral = |texel: Texel| texel.component.ty() == Type::I32 && texel.count == 1;
                let writable = match self.resource(*access)? {
                    ResourceKind::Buffer { layout, access } => {
                        self.address(layout, address)?;
                        let supported = match layout {
                            BufferLayout::Typed(texel) => integral(texel),
                            _ => true,
                        };
                        supported && access != Access::Read
                    }
                    ResourceKind::Texture {
                        dimension,
                        texel,
                        access,
                    } => {
                        count(dimension.coordinates(), address.len())?;
                        self.all(address, Type::I32)?;
                        integral(texel) && access != Access::Read
                    }
                    _ => false,
                };
                if !writable {
                    return Err(mismatch);
                }
            }
        }
        self.all(values, Type::I32)?;
        single(Type::I32)
    }

    fn shared(&self, address: Value) -> Result<(), ErrorKind> {
        self.compute()?;
        if self.0.shared_words == 0 {
            return Err(ErrorKind::InvalidSharedMemory);
        }
        self.expect(address, Type::I32)?;
        match self.0.values[address.0 as usize].definition {
            Definition::Constant(word) if word >= self.0.shared_words.into() => {
                Err(ErrorKind::InvalidSharedMemory)
            }
            _ => Ok(()),
        }
    }

    fn unary(&self, operation: Unary, value: Value) -> Types {
        let ty = self.ty(value)?;
        match operation {
            Unary::Negate => support(ty, ty != Type::Bool)?,
            Unary::Absolute | Unary::Saturate => support(ty, ty.is_float())?,
            Unary::ReverseBits => support(ty, ty.is_integer())?,
            Unary::CountBits
            | Unary::TrailingZeros
            | Unary::LeadingZeros
            | Unary::LeadingSignBits => {
                support(ty, ty.is_integer())?;
                return single(Type::I32);
            }
            Unary::DerivativeCoarseX
            | Unary::DerivativeCoarseY
            | Unary::DerivativeFineX
            | Unary::DerivativeFineY => {
                support(ty, matches!(ty, Type::F16 | Type::F32))?;
                if self.0.stage == Stage::Vertex {
                    return Err(ErrorKind::StageMismatch);
                }
            }
            _ => support(ty, matches!(ty, Type::F16 | Type::F32))?,
        }
        single(ty)
    }

    fn binary(&self, operation: Binary, values: &[Value]) -> Types {
        let ty = self.same(values)?;
        let supported = match operation {
            Binary::Add | Binary::Subtract | Binary::Multiply => ty != Type::Bool,
            Binary::Divide | Binary::Minimum | Binary::Maximum => ty.is_float(),
            Binary::And | Binary::Or | Binary::Xor => !ty.is_float(),
            _ => ty.is_integer(),
        };
        support(ty, supported)?;
        single(ty)
    }

    fn convert(&self, conversion: Conversion, value: Value, to: Type) -> Types {
        let from = self.ty(value)?;
        let integral = |ty: Type| !ty.is_float();
        let supported = match conversion {
            Conversion::Truncate => integral(from) && integral(to) && to.bits() < from.bits(),
            Conversion::ZeroExtend | Conversion::SignExtend => {
                integral(from) && integral(to) && to.bits() > from.bits()
            }
            Conversion::FloatToUnsigned | Conversion::FloatToSigned => {
                from.is_float() && to.is_integer()
            }
            Conversion::UnsignedToFloat | Conversion::SignedToFloat => {
                integral(from) && to.is_float()
            }
            Conversion::FloatTruncate => {
                from.is_float() && to.is_float() && to.bits() < from.bits()
            }
            Conversion::FloatExtend => from.is_float() && to.is_float() && to.bits() > from.bits(),
            Conversion::Bitcast => {
                from.bits() == to.bits() && from != to && from != Type::Bool && from.bits() < 64
            }
        };
        if supported {
            single(to)
        } else {
            Err(ErrorKind::TypeMismatch {
                expected: to,
                found: from,
            })
        }
    }

    fn sample(
        &self,
        (texture, sampler): (ResourceAccess, ResourceAccess),
        coordinates: &[Value],
        offsets: &[Value],
        sampling: &Sampling,
        ty: Type,
    ) -> Types {
        let (dimension, texel, access) = self.texture(texture)?;
        let ResourceKind::Sampler { comparison } = self.resource(sampler)? else {
            return Err(ErrorKind::ResourceMismatch(sampler.resource));
        };
        let compares = matches!(
            sampling,
            Sampling::Compare { .. }
                | Sampling::CompareLevelZero { .. }
                | Sampling::GatherCompare { .. }
        );
        if compares != comparison {
            return Err(ErrorKind::ResourceMismatch(sampler.resource));
        }
        let gathers = matches!(
            sampling,
            Sampling::Gather { .. } | Sampling::GatherCompare { .. }
        );
        if access != Access::Read
            || dimension.is_multisample()
            || (gathers && dimension.gradients() != 2 && !dimension.is_cube())
            || (compares && matches!(dimension, Dimension::D3))
            || (!gathers && !texel.component.ty().is_float())
        {
            return Err(ErrorKind::ResourceMismatch(texture.resource));
        }
        self.texel(texel, ty)?;
        count(dimension.coordinates(), coordinates.len())?;
        self.all(coordinates, Type::F32)?;
        if !offsets.is_empty() {
            count(dimension.offsets(), offsets.len())?;
            self.all(offsets, Type::I32)?;
        }
        let implicit = match sampling {
            Sampling::Implicit { clamp } => self.optional(*clamp).map(|()| true),
            Sampling::Bias { bias: value, clamp }
            | Sampling::Compare {
                reference: value,
                clamp,
            } => {
                self.expect(*value, Type::F32)?;
                self.optional(*clamp).map(|()| true)
            }
            Sampling::Gradient { x, y, clamp } => {
                count(dimension.gradients(), x.len())?;
                count(dimension.gradients(), y.len())?;
                self.all(x, Type::F32)?;
                self.all(y, Type::F32)?;
                self.optional(*clamp).map(|()| false)
            }
            Sampling::Level(value)
            | Sampling::CompareLevelZero { reference: value }
            | Sampling::GatherCompare { reference: value } => {
                self.expect(*value, Type::F32).map(|()| false)
            }
            Sampling::Gather { component } => {
                within(4, usize::from(*component) + 1).map(|()| false)
            }
        }?;
        if implicit && self.0.stage == Stage::Vertex {
            return Err(ErrorKind::StageMismatch);
        }
        Ok(vec![ty; if compares && !gathers { 1 } else { 4 }])
    }

    fn optional(&self, value: Option<Value>) -> Result<(), ErrorKind> {
        value.map_or(Ok(()), |value| self.expect(value, Type::F32))
    }

    fn texel(&self, texel: Texel, found: Type) -> Result<(), ErrorKind> {
        let expected = texel.component.ty();
        if expected == found {
            Ok(())
        } else {
            Err(ErrorKind::TypeMismatch { expected, found })
        }
    }

    fn level(
        &self,
        dimension: Dimension,
        access: Access,
        level: Option<Value>,
        texture: ResourceAccess,
        multisample_index: bool,
    ) -> Result<(), ErrorKind> {
        let expected = access == Access::Read && (multisample_index || !dimension.is_multisample());
        if level.is_some() != expected {
            return Err(ErrorKind::ResourceMismatch(texture.resource));
        }
        level.map_or(Ok(()), |level| self.expect(level, Type::I32))
    }

    fn results(&self, operation: &Operation) -> Types {
        match operation {
            Operation::Unary(operation, value) => self.unary(*operation, *value),
            Operation::Binary(operation, values) => self.binary(*operation, values),
            Operation::Ternary(operation, values) => {
                let ty = self.same(values)?;
                let supported = match operation {
                    Ternary::MultiplyAdd => ty != Type::Bool,
                    _ => matches!(ty, Type::I32 | Type::I64),
                };
                support(ty, supported)?;
                single(ty)
            }
            Operation::InsertBits {
                width,
                offset,
                value,
                base,
            } => {
                self.all(&[*width, *offset, *value, *base], Type::I32)?;
                single(Type::I32)
            }
            Operation::WideMultiply { operands, .. } => {
                self.all(operands, Type::I32)?;
                Ok(vec![Type::I32; 2])
            }
            Operation::AddCarry(values) | Operation::SubtractBorrow(values) => {
                self.all(values, Type::I32)?;
                Ok(vec![Type::I32, Type::Bool])
            }
            Operation::JoinDouble(words) => {
                self.all(words, Type::I32)?;
                single(Type::F64)
            }
            Operation::SplitDouble(value) => {
                self.expect(*value, Type::F64)?;
                Ok(vec![Type::I32; 2])
            }
            Operation::CompareInteger(_, values) => {
                let ty = self.same(values)?;
                support(ty, ty.is_integer())?;
                single(Type::Bool)
            }
            Operation::CompareFloat(_, values) => {
                let ty = self.same(values)?;
                support(ty, ty.is_float())?;
                single(Type::Bool)
            }
            Operation::Classify(_, value) => {
                let ty = self.ty(*value)?;
                support(ty, matches!(ty, Type::F16 | Type::F32))?;
                single(Type::Bool)
            }
            Operation::Select { condition, yes, no } => {
                self.expect(*condition, Type::Bool)?;
                self.same(&[*yes, *no]).map(|ty| vec![ty])
            }
            Operation::Convert(conversion, value, to) => self.convert(*conversion, *value, *to),
            Operation::Builtin(builtin) => {
                match builtin {
                    Builtin::ThreadId(_)
                    | Builtin::GroupId(_)
                    | Builtin::GroupThreadId(_)
                    | Builtin::GroupIndex => self.compute()?,
                    Builtin::SampleIndex | Builtin::SampleCoverage => self.pixel()?,
                    Builtin::LaneIndex | Builtin::LaneCount => {}
                }
                single(Type::I32)
            }
            Operation::LoadInput { element, column } => single(
                self.element(&self.0.inputs, *element, *column)?
                    .component
                    .ty(),
            ),
            Operation::StoreOutput {
                element,
                column,
                value,
            } => {
                let element = self.element(&self.0.outputs, *element, *column)?;
                self.expect(*value, element.component.ty())?;
                Ok(Vec::new())
            }
            Operation::LoadConstants { buffer, row, ty } => {
                if !matches!(self.resource(*buffer)?, ResourceKind::ConstantBuffer { .. }) {
                    return Err(ErrorKind::ResourceMismatch(buffer.resource));
                }
                self.expect(*row, Type::I32)?;
                support(*ty, *ty != Type::Bool)?;
                Ok(vec![*ty; 128 / ty.bits() as usize])
            }
            Operation::LoadBuffer {
                buffer,
                address,
                ty,
                count,
            } => {
                let (layout, _) = self.buffer(*buffer)?;
                self.address(layout, address)?;
                match layout {
                    BufferLayout::Typed(texel) => self.texel(texel, *ty)?,
                    _ => support(*ty, *ty != Type::Bool)?,
                }
                within(4, usize::from(*count))?;
                Ok(vec![*ty; usize::from(*count)])
            }
            Operation::StoreBuffer {
                buffer,
                address,
                values,
            } => {
                let (layout, access) = self.buffer(*buffer)?;
                if access == Access::Read {
                    return Err(ErrorKind::ResourceMismatch(buffer.resource));
                }
                self.address(layout, address)?;
                let ty = self.same(values)?;
                match layout {
                    BufferLayout::Typed(texel) => {
                        self.texel(texel, ty)?;
                        count(4, values.len())?;
                    }
                    _ => support(ty, ty != Type::Bool)?,
                }
                within(4, values.len())?;
                Ok(Vec::new())
            }
            Operation::LoadTexture {
                texture,
                coordinates,
                level,
                ty,
            } => {
                let (dimension, texel, access) = self.texture(*texture)?;
                self.level(dimension, access, *level, *texture, true)?;
                self.integer_coordinates(dimension, coordinates, *texture)?;
                self.texel(texel, *ty)?;
                Ok(vec![*ty; 4])
            }
            Operation::StoreTexture {
                texture,
                coordinates,
                values,
            } => {
                let (dimension, texel, access) = self.texture(*texture)?;
                if access == Access::Read || dimension.is_multisample() {
                    return Err(ErrorKind::ResourceMismatch(texture.resource));
                }
                self.integer_coordinates(dimension, coordinates, *texture)?;
                self.texel(texel, self.same(values)?)?;
                Ok(Vec::new())
            }
            Operation::Sample {
                texture,
                sampler,
                coordinates,
                offsets,
                sampling,
                ty,
            } => self.sample((*texture, *sampler), coordinates, offsets, sampling, *ty),
            Operation::TextureSize { texture, level } => {
                let (dimension, _, access) = self.texture(*texture)?;
                self.level(dimension, access, *level, *texture, false)?;
                let counted = level.is_some() || dimension.is_multisample();
                let count = usize::from(dimension.extents()) + usize::from(counted);
                Ok(vec![Type::I32; count])
            }
            Operation::LoadShared(address) => {
                self.shared(*address)?;
                single(Type::I32)
            }
            Operation::StoreShared { address, value } => {
                self.shared(*address)?;
                self.expect(*value, Type::I32)?;
                Ok(Vec::new())
            }
            Operation::Atomic { target, value, .. } => self.atomic(target, &[*value]),
            Operation::CompareExchange {
                target,
                expected,
                value,
            } => self.atomic(target, &[*expected, *value]),
            Operation::Barrier(barrier) => {
                if barrier.synchronize_group || barrier.group_resources || barrier.shared_memory {
                    self.compute()?;
                }
                Ok(Vec::new())
            }
            Operation::Discard(condition) => {
                self.pixel()?;
                self.expect(*condition, Type::Bool)?;
                Ok(Vec::new())
            }
            Operation::IsFirstLane => single(Type::Bool),
            Operation::AnyLane(value) | Operation::AllLanes(value) => {
                self.expect(*value, Type::Bool)?;
                single(Type::Bool)
            }
            Operation::Ballot(value) => {
                self.expect(*value, Type::Bool)?;
                Ok(vec![Type::I32; 4])
            }
            Operation::CountLanes(value) | Operation::CountPreviousLanes(value) => {
                self.expect(*value, Type::Bool)?;
                single(Type::I32)
            }
            Operation::ReadLane { value, lane } => {
                self.expect(*lane, Type::I32)?;
                single(self.ty(*value)?)
            }
            Operation::ReadFirstLane(value) => single(self.ty(*value)?),
            Operation::Reduce(reduction, value) => {
                let ty = self.ty(*value)?;
                let supported = match reduction {
                    Reduction::Sum
                    | Reduction::Product
                    | Reduction::Minimum
                    | Reduction::Maximum => ty != Type::Bool,
                    _ => ty.is_integer(),
                };
                support(ty, supported)?;
                single(ty)
            }
            Operation::Scan(_, value) => {
                let ty = self.ty(*value)?;
                support(ty, ty != Type::Bool)?;
                single(ty)
            }
            Operation::ReadQuadLane { value, lane } => {
                self.expect(*lane, Type::I32)?;
                self.quad(*value)
            }
            Operation::SwapQuad(_, value) => self.quad(*value),
        }
    }

    fn quad(&self, value: Value) -> Types {
        if self.0.stage == Stage::Vertex {
            return Err(ErrorKind::StageMismatch);
        }
        let ty = self.ty(value)?;
        support(ty, ty != Type::Bool)?;
        single(ty)
    }

    fn integer_coordinates(
        &self,
        dimension: Dimension,
        coordinates: &[Value],
        texture: ResourceAccess,
    ) -> Result<(), ErrorKind> {
        if dimension.is_cube() {
            return Err(ErrorKind::ResourceMismatch(texture.resource));
        }
        count(dimension.coordinates(), coordinates.len())?;
        self.all(coordinates, Type::I32)
    }
}
