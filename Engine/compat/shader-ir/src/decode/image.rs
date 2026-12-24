use super::{Decoder, bit, bits};
use crate::error::Error;
use crate::instruction::{
    Attributes, Coherence, Dimension, Half, Image, ImageAddress, ImageAddresses, ImageComponent,
    Instruction, Role,
};
use crate::isa::{Encoding, Kind, Row, Traits, Type};

const DIMENSIONS: [Dimension; 8] = [
    Dimension::D1,
    Dimension::D2,
    Dimension::D3,
    Dimension::Cube,
    Dimension::D1Array,
    Dimension::D2Array,
    Dimension::D2Multisample,
    Dimension::D2MultisampleArray,
];

const RAY_CONTROLS: u32 = 0x203_bfb8;
const RAY_CONTROLS_SET: u32 = 0x9f00;

const SAMPLED: Traits = Traits::SAMPLE.with(Traits::GATHER).with(Traits::QUERY);

impl Dimension {
    const fn coordinates(self) -> &'static [ImageComponent] {
        use ImageComponent::{Face, Fragment, Slice, X, Y, Z};
        match self {
            Self::D1 => &[X],
            Self::D2 => &[X, Y],
            Self::D3 => &[X, Y, Z],
            Self::Cube => &[X, Y, Face],
            Self::D1Array => &[X, Slice],
            Self::D2Array => &[X, Y, Slice],
            Self::D2Multisample => &[X, Y, Fragment],
            Self::D2MultisampleArray => &[X, Y, Slice, Fragment],
        }
    }

    const fn gradients(self) -> u8 {
        match self {
            Self::D1 | Self::D1Array => 1,
            Self::D3 => 3,
            _ => 2,
        }
    }
}

struct Layout {
    addresses: ImageAddresses,
    word: u8,
    half: Half,
}

impl Layout {
    const fn new() -> Self {
        Self {
            addresses: ImageAddresses::new(),
            word: 0,
            half: Half::Low,
        }
    }

    fn place(&mut self, component: ImageComponent, ty: Type) {
        if ty.bits == 32 {
            self.align();
        }
        self.addresses.push(ImageAddress {
            component,
            ty,
            register: self.word,
            half: self.half,
        });
        self.half = match (ty.bits, self.half) {
            (16, Half::Low) => Half::High,
            _ => Half::Low,
        };
        self.word += u8::from(self.half == Half::Low);
    }

    fn align(&mut self) {
        if self.half == Half::High {
            self.half = Half::Low;
            self.word += 1;
        }
    }
}

const fn narrow(kind: Kind, half: bool) -> Type {
    Type::new(kind, if half { 16 } else { 32 }, 1)
}

fn image_layout(traits: Traits, dimension: Dimension, half: bool) -> Layout {
    let sampled = traits.any(SAMPLED);
    let coordinate = narrow(if sampled { Kind::Float } else { Kind::Unsigned }, half);
    let mut layout = Layout::new();
    if traits.has(Traits::OFFSET) {
        layout.place(ImageComponent::PackedOffsets, Type::U32);
    }
    if traits.has(Traits::BIAS) {
        layout.place(ImageComponent::Bias, narrow(Kind::Float, half));
        layout.align();
    }
    if sampled && traits.has(Traits::COMPARE) {
        layout.place(ImageComponent::Reference, Type::F32);
    }
    if traits.has(Traits::DERIVATIVES) {
        let ty = narrow(Kind::Float, traits.has(Traits::HALF_DERIVATIVES));
        for gradient in [ImageComponent::GradientX, ImageComponent::GradientY] {
            for axis in 0..dimension.gradients() {
                layout.place(gradient(axis), ty);
            }
            layout.align();
        }
    }
    if !traits.has(Traits::RESINFO) {
        for &component in dimension.coordinates() {
            layout.place(component, coordinate);
        }
    }
    if traits.any(Traits::LEVEL.with(Traits::MIP)) {
        layout.place(ImageComponent::Level, coordinate);
    }
    if traits.has(Traits::CLAMP) {
        layout.place(ImageComponent::Clamp, coordinate);
    }
    layout.align();
    layout
}

fn ray_layout(traits: Traits, half: bool) -> Layout {
    let mut layout = Layout::new();
    layout.place(ImageComponent::NodeLow, Type::U32);
    if traits.has(Traits::WIDE) {
        layout.place(ImageComponent::NodeHigh, Type::U32);
    }
    layout.place(ImageComponent::RayExtent, Type::F32);
    for axis in 0..3 {
        layout.place(ImageComponent::RayOrigin(axis), Type::F32);
    }
    let ty = narrow(Kind::Float, half);
    for component in [
        ImageComponent::RayDirection,
        ImageComponent::RayInverseDirection,
    ] {
        for axis in 0..3 {
            layout.place(component(axis), ty);
        }
    }
    layout
}

impl Decoder<'_> {
    pub(super) fn image(&mut self, word: u32) -> Result<Instruction, Error> {
        let second = self.next()?;
        let row = self.row(Encoding::Mimg, bits(word, 18, 7) | bits(word, 0, 1) << 7)?;
        self.reserved(!bit(word, 6) && !bit(word, 14) && bits(second, 26, 4) == 0)?;
        let traits = row.traits;
        let dimension = DIMENSIONS[bits(word, 3, 3) as usize];
        let half_address = bit(second, 30);
        let rays = traits.has(Traits::BVH);
        if rays {
            self.reserved(word & RAY_CONTROLS == RAY_CONTROLS_SET)?;
            self.reserved(bits(second, 21, 5) == 0 && !bit(second, 31))?;
        } else {
            self.dimension(traits, dimension)?;
        }
        let mut layout = if rays {
            ray_layout(traits, half_address)
        } else {
            image_layout(traits, dimension, half_address)
        };
        self.place_addresses(&mut layout, bits(second, 0, 8), bits(word, 1, 2) as usize)?;

        let image = Image {
            dimension,
            mask: bits(word, 8, 4) as u8,
            unnormalized: bit(word, 12),
            coherence: Coherence {
                global: bit(word, 13),
                device: bit(word, 7),
                system: bit(word, 25),
            },
            short_resource: bit(word, 15),
            residency_status: bit(word, 16),
            level_warning: bit(word, 17),
            half_data: bit(second, 31),
            half_address,
            addresses: layout.addresses,
        };
        let mut out = self.start(Encoding::Mimg, Encoding::Mimg, row);
        self.image_data(row, bits(second, 8, 8), &image, &mut out)?;
        let registers = if image.short_resource { 4 } else { 8 };
        out.sources
            .push(self.resource(bits(second, 16, 5), registers)?);
        if traits.any(SAMPLED) {
            out.sources
                .push(self.resource(bits(second, 21, 5), 4)?.role(Role::Sampler));
        }
        out.attributes = Attributes::Image(image);
        self.finish(out)
    }

    fn dimension(&self, traits: Traits, dimension: Dimension) -> Result<(), Error> {
        let multisampled = matches!(
            dimension,
            Dimension::D2Multisample | Dimension::D2MultisampleArray
        );
        self.supported(!multisampled || !traits.any(SAMPLED.with(Traits::MIP)))
    }

    fn place_addresses(
        &mut self,
        layout: &mut Layout,
        first: u32,
        extra: usize,
    ) -> Result<(), Error> {
        let count = usize::from(layout.word);
        let mut registers = [0_u32; 16];
        registers[0] = first;
        if extra == 0 {
            for (index, register) in registers.iter_mut().enumerate() {
                *register = first + index as u32;
            }
        } else {
            for group in 0..extra {
                let word = self.next()?;
                for slot in 0..4 {
                    registers[1 + group * 4 + slot] = bits(word, slot as u32 * 8, 8);
                }
            }
            self.supported(count <= 1 + extra * 4)?;
        }
        for address in layout.addresses.as_mut() {
            let register = registers[usize::from(address.register)];
            address.register = self.vector_index(register)?;
        }
        Ok(())
    }

    fn vector_index(&self, register: u32) -> Result<u8, Error> {
        u8::try_from(register).map_err(|_| self.invalid(register + 256))
    }

    fn image_data(
        &self,
        row: &Row,
        register: u32,
        image: &Image,
        out: &mut Instruction,
    ) -> Result<(), Error> {
        let traits = row.traits;
        let enabled = image.mask.count_ones() as u8;
        if enabled == 0 || traits.has(Traits::GATHER) && enabled != 1 {
            return Err(self.invalid(image.mask.into()));
        }
        if traits.has(Traits::ATOMIC) {
            let compare = traits.has(Traits::COMPARE);
            let kind = atomic_kind(row.name);
            let ty = match (compare, image.mask) {
                (false, 1) => Type::new(kind, 32, 1),
                (false, 3) => Type::new(kind, 64, 1),
                (true, 3) => Type::new(kind, 32, 2),
                (true, 15) => Type::new(kind, 64, 2),
                _ => return Err(self.invalid(image.mask.into())),
            };
            self.supported(!image.half_data && !image.residency_status)?;
            out.sources
                .push(self.vector(register, ty)?.role(Role::Data));
            if image.coherence.global {
                let ty = Type::new(kind, ty.bits, 1);
                out.destinations
                    .push(self.vector(register, ty)?.role(Role::Data));
            }
            return Ok(());
        }
        let whole = Traits::RAW.with(Traits::RESINFO).with(Traits::QUERY);
        self.supported(!image.half_data || !traits.any(whole))?;
        let lanes = if traits.any(Traits::GATHER.with(Traits::BVH)) {
            4
        } else {
            enabled
        };
        let bits = if image.half_data { 16 } else { 32 };
        let data = self
            .vector(register, Type::new(Kind::Bits, bits, lanes))?
            .role(Role::Data);
        if traits.has(Traits::STORE) {
            self.supported(!image.residency_status && !image.level_warning)?;
            out.sources.push(data);
            return Ok(());
        }
        out.destinations.push(data);
        if image.residency_status || image.level_warning {
            let status = register + u32::from(data.ty.registers());
            out.destinations
                .push(self.vector(status, Type::B32)?.role(Role::Status));
        }
        Ok(())
    }
}

fn atomic_kind(name: &str) -> Kind {
    match name.rsplit('_').next() {
        Some("SMIN" | "SMAX") => Kind::Signed,
        Some("FMIN" | "FMAX" | "FCMPSWAP") => Kind::Float,
        Some("ADD" | "SUB" | "UMIN" | "UMAX" | "INC" | "DEC") => Kind::Unsigned,
        _ => Kind::Bits,
    }
}
