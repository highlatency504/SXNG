use anyhow::{Context, Result, ensure};
use shader_compiler::shader::{
    Binary, Binding, Component, Conversion, Dimension, Element, IntegerComparison, Interpolation,
    Operation, Register, Resource, ResourceKind, Sampling, Semantic, Stage, Terminator, Texel,
    Type, Unary, Value,
};
use shader_compiler::{Builder, Options};

use crate::Lab;
use crate::gpu::{Draw, Frame, SIZE};
use crate::kernel::{Built, access, bindings};

struct Interface {
    row: u8,
    elements: Vec<Element>,
}

impl Interface {
    const fn new() -> Self {
        Self {
            row: 0,
            elements: Vec::new(),
        }
    }

    fn element(
        mut self,
        semantic: Semantic,
        name: &str,
        component: Component,
        columns: u8,
        interpolation: Interpolation,
    ) -> Self {
        let allocated = !matches!(semantic, Semantic::Depth);
        self.elements.push(Element {
            name: name.to_owned(),
            index: 0,
            semantic,
            component,
            columns,
            register: allocated.then_some(Register {
                row: self.row,
                column: 0,
            }),
            interpolation,
        });
        self.row += u8::from(allocated);
        self
    }
}

pub fn varyings() -> Vec<Element> {
    Interface::new()
        .element(
            Semantic::Position,
            "",
            Component::Float32,
            4,
            Interpolation::LinearNoPerspective,
        )
        .element(
            Semantic::Arbitrary,
            "COORD",
            Component::Float32,
            2,
            Interpolation::Linear,
        )
        .element(
            Semantic::Arbitrary,
            "LAYER",
            Component::Unsigned32,
            1,
            Interpolation::Constant,
        )
        .elements
}

fn store(b: &mut Builder, element: u32, values: &[Value]) -> Built<()> {
    for (column, &value) in values.iter().enumerate() {
        b.emit(Operation::StoreOutput {
            element,
            column: column as u8,
            value,
        })?;
    }
    Ok(())
}

fn input(b: &mut Builder, element: u32, column: u8) -> Built {
    b.value(Operation::LoadInput { element, column })
}

fn vertex() -> Built<Vec<u8>> {
    let mut b = Builder::new(Stage::Vertex);
    let (_, _, constants) = bindings(&mut b);
    for element in Interface::new()
        .element(
            Semantic::VertexId,
            "",
            Component::Unsigned32,
            1,
            Interpolation::Undefined,
        )
        .element(
            Semantic::InstanceId,
            "",
            Component::Unsigned32,
            1,
            Interpolation::Undefined,
        )
        .elements
    {
        b.input(element);
    }
    for element in varyings() {
        b.output(element);
    }
    let vertex = input(&mut b, 0, 0)?;
    let instance = input(&mut b, 1, 0)?;
    let (one, two) = (b.integer(1), b.integer(2));
    let shifted = b.binary(Binary::ShiftLeft, vertex, one)?;
    let x = b.binary(Binary::And, shifted, two)?;
    let y = b.binary(Binary::And, vertex, two)?;
    let x = b.convert(Conversion::UnsignedToFloat, x, Type::F32)?;
    let y = b.convert(Conversion::UnsignedToFloat, y, Type::F32)?;
    let scale = b.float(2.0);
    let minus = b.float(-1.0);
    let left = b.binary(Binary::Multiply, x, scale)?;
    let left = b.binary(Binary::Add, left, minus)?;
    let top = b.binary(Binary::Multiply, y, scale)?;
    let top = b.binary(Binary::Subtract, scale, top)?;
    let top = b.binary(Binary::Add, top, minus)?;
    let buffer = access(&mut b, constants);
    let depths = b.values::<4>(Operation::LoadConstants {
        buffer,
        row: instance,
        ty: Type::F32,
    })?;
    let unit = b.float(1.0);
    store(&mut b, 0, &[left, top, depths[0], unit])?;
    store(&mut b, 1, &[x, y])?;
    store(&mut b, 2, &[instance])?;
    b.terminate(Terminator::Return);
    shader_compiler::compile(&b.finish(), &Options::default())
}

fn pixel(
    early_depth_stencil: bool,
    outputs: Vec<Element>,
    body: impl FnOnce(&mut Builder) -> Built<()>,
) -> Built<Vec<u8>> {
    let mut b = Builder::new(Stage::Pixel {
        early_depth_stencil,
    });
    for element in varyings() {
        b.input(element);
    }
    for element in outputs {
        b.output(element);
    }
    body(&mut b)?;
    b.terminate(Terminator::Return);
    shader_compiler::compile(&b.finish(), &Options::default())
}

pub fn targets() -> Vec<Element> {
    let mut elements = Interface::new()
        .element(
            Semantic::Target,
            "",
            Component::Float32,
            4,
            Interpolation::Undefined,
        )
        .element(
            Semantic::Target,
            "",
            Component::Unsigned32,
            1,
            Interpolation::Undefined,
        )
        .elements;
    elements[1].index = 1;
    elements
}

pub fn depth_target() -> Element {
    Element {
        name: String::new(),
        index: 0,
        semantic: Semantic::Depth,
        component: Component::Float32,
        columns: 1,
        register: None,
        interpolation: Interpolation::Undefined,
    }
}

pub struct Scene<'a> {
    pub name: &'a str,
    pub vertex: Vec<u8>,
    pub pixel: Vec<u8>,
    pub depths: [f32; 2],
    pub output: usize,
}

impl Scene<'_> {
    pub fn draw(&self, lab: &mut Lab) -> Result<Option<Frame>> {
        let constants = [self.depths[0].to_bits(), 0, 0, 0, self.depths[1].to_bits()];
        lab.draw(
            self.name,
            &Draw {
                vertex: &self.vertex,
                pixel: &self.pixel,
                constants: &constants,
                input: &[],
                output: self.output,
                vertices: 3,
                instances: 2,
            },
        )
    }
}

pub fn expect(
    name: &str,
    frame: &Frame,
    color: impl Fn(u32, u32) -> [f32; 4],
    counter: impl Fn(u32, u32) -> u32,
) -> Result<()> {
    for y in 0..SIZE {
        for x in 0..SIZE {
            let index = (y * SIZE + x) as usize;
            let (found, expected) = (frame.color[index], color(x, y));
            ensure!(
                found
                    .iter()
                    .zip(expected)
                    .all(|(found, expected)| (found - expected).abs() < 1.0e-4),
                "{name}: pixel {x},{y} is {found:?}, expected {expected:?}"
            );
            let (found, expected) = (frame.counter[index], counter(x, y));
            ensure!(
                found == expected,
                "{name}: counter {x},{y} is {found}, expected {expected}"
            );
        }
    }
    Ok(())
}

pub fn center(value: u32) -> f32 {
    (value as f32 + 0.5) / SIZE as f32
}

fn interpolation(lab: &mut Lab) -> Result<()> {
    let pixel = pixel(true, targets(), |b| {
        let x = input(b, 1, 0)?;
        let y = input(b, 1, 1)?;
        let depth = input(b, 0, 2)?;
        let column = input(b, 0, 0)?;
        let slope = b.unary(Unary::DerivativeCoarseX, column)?;
        store(b, 0, &[x, y, depth, slope])?;
        let layer = input(b, 2, 0)?;
        let one = b.integer(1);
        let counter = b.binary(Binary::Add, layer, one)?;
        store(b, 1, &[counter])
    })
    .context("compile interpolation")?;
    let scene = Scene {
        name: "interpolation",
        vertex: vertex().context("compile vertex")?,
        pixel,
        depths: [0.25, 0.75],
        output: 4,
    };
    let Some(frame) = scene.draw(lab)? else {
        return Ok(());
    };
    expect(
        scene.name,
        &frame,
        |x, y| [center(x), center(y), 0.25, 1.0],
        |_, _| 1,
    )
}

fn discard(lab: &mut Lab) -> Result<()> {
    let pixel = pixel(false, targets(), |b| {
        let x = input(b, 0, 0)?;
        let y = input(b, 0, 1)?;
        let x = b.convert(Conversion::FloatToUnsigned, x, Type::I32)?;
        let y = b.convert(Conversion::FloatToUnsigned, y, Type::I32)?;
        let layer = input(b, 2, 0)?;
        let one = b.integer(1);
        let sum = b.binary(Binary::Add, x, y)?;
        let bit = b.binary(Binary::And, sum, one)?;
        let hidden = b.compare_integer(IntegerComparison::Equal, bit, layer)?;
        b.emit(Operation::Discard(hidden))?;
        let color = b.convert(Conversion::UnsignedToFloat, layer, Type::F32)?;
        let unit = b.float(1.0);
        store(b, 0, &[color, unit, color, unit])?;
        let counter = b.binary(Binary::Add, layer, one)?;
        store(b, 1, &[counter])
    })
    .context("compile discard")?;
    let scene = Scene {
        name: "discard",
        vertex: vertex().context("compile vertex")?,
        pixel,
        depths: [0.25, 0.75],
        output: 4,
    };
    let Some(frame) = scene.draw(lab)? else {
        return Ok(());
    };
    let visible = |x, y| 1 - (x + y) % 2;
    expect(
        scene.name,
        &frame,
        |x, y| {
            let layer = visible(x, y) as f32;
            [layer, 1.0, layer, 1.0]
        },
        |x, y| visible(x, y) + 1,
    )
}

fn depth(lab: &mut Lab) -> Result<()> {
    let mut outputs = targets();
    outputs.push(depth_target());
    let pixel = pixel(false, outputs, |b| {
        let x = input(b, 0, 0)?;
        let layer = input(b, 2, 0)?;
        let scale = b.float(1.0 / SIZE as f32);
        let near = b.binary(Binary::Multiply, x, scale)?;
        let unit = b.float(1.0);
        let far = b.binary(Binary::Subtract, unit, near)?;
        let one = b.integer(1);
        let second = b.compare_integer(IntegerComparison::Equal, layer, one)?;
        let depth = b.select(second, far, near)?;
        store(b, 0, &[depth, unit, unit, unit])?;
        store(b, 1, &[layer])?;
        store(b, 2, &[depth])
    })
    .context("compile depth")?;
    let scene = Scene {
        name: "depth-output",
        vertex: vertex().context("compile vertex")?,
        pixel,
        depths: [0.5, 0.5],
        output: 4,
    };
    let Some(frame) = scene.draw(lab)? else {
        return Ok(());
    };
    expect(
        scene.name,
        &frame,
        |x, _| [center(x).min(1.0 - center(x)), 1.0, 1.0, 1.0],
        |x, _| u32::from(center(x) > 0.5),
    )
}

fn resources(lab: &mut Lab) -> Result<()> {
    let pixel = pixel(true, targets(), |b| {
        let (_, output, _) = bindings(b);
        let texture = b.resource(Resource {
            kind: ResourceKind::Texture {
                dimension: Dimension::D2,
                texel: Texel {
                    component: Component::Float32,
                    count: 4,
                },
                access: shader_compiler::shader::Access::Read,
            },
            binding: Binding::slot(0, 1),
        });
        let sampler = b.resource(Resource {
            kind: ResourceKind::Sampler { comparison: false },
            binding: Binding::slot(0, 0),
        });
        let coordinates = vec![input(b, 1, 0)?, input(b, 1, 1)?];
        let texture = access(b, texture);
        let sampler = access(b, sampler);
        let values = b.values::<4>(Operation::Sample {
            texture,
            sampler,
            coordinates,
            offsets: Vec::new(),
            sampling: Sampling::Implicit { clamp: None },
            ty: Type::F32,
        })?;
        store(b, 0, &values)?;
        let position = [input(b, 0, 0)?, input(b, 0, 1)?];
        let [x, y] = [
            b.convert(Conversion::FloatToUnsigned, position[0], Type::I32)?,
            b.convert(Conversion::FloatToUnsigned, position[1], Type::I32)?,
        ];
        let size = b.integer(SIZE);
        let index = b.ternary(shader_compiler::shader::Ternary::MultiplyAdd, [y, size, x])?;
        let word = b.integer(4);
        let address = b.binary(Binary::Multiply, index, word)?;
        let buffer = access(b, output);
        let hundred = b.integer(100);
        let value = b.binary(Binary::Add, index, hundred)?;
        b.emit(Operation::StoreBuffer {
            buffer,
            address: vec![address],
            values: vec![value],
        })?;
        store(b, 1, &[index])
    })
    .context("compile resources")?;
    let scene = Scene {
        name: "pixel-resources",
        vertex: vertex().context("compile vertex")?,
        pixel,
        depths: [0.25, 0.75],
        output: (SIZE * SIZE) as usize,
    };
    let Some(frame) = scene.draw(lab)? else {
        return Ok(());
    };
    expect(
        scene.name,
        &frame,
        |x, y| crate::gpu::texel(1, 0, 0, y / 2, x / 2),
        |x, y| y * SIZE + x,
    )?;
    let expected: Vec<u32> = (100..100 + SIZE * SIZE).collect();
    ensure!(frame.output == expected, "pixel-resources: buffer mismatch");
    Ok(())
}

pub fn run(lab: &mut Lab) -> Result<()> {
    interpolation(lab)?;
    discard(lab)?;
    depth(lab)?;
    resources(lab)
}
