use anyhow::{Context, Result, ensure};
use shader_compiler::Options;
use shader_compiler::shader::{
    Access, AtomicOperation, AtomicTarget, Binary, Binding, BufferLayout, Component, Conversion,
    Dimension, Operation, Resource, ResourceAccess, ResourceId, ResourceKind, Sampling, Texel,
    Type, Value,
};

use super::Expected;
use crate::Lab;
use crate::gpu::{Dispatch, TYPED_OUTPUT, shadow, texel};
use crate::kernel::{Built, COLUMNS, Kernel};

const COLOR: Texel = Texel {
    component: Component::Float32,
    count: 4,
};

struct Recorder {
    kernel: Kernel,
    expected: Vec<Expected>,
    point: ResourceId,
    linear: ResourceId,
    comparison: ResourceId,
}

fn sampler(kernel: &mut Kernel, register: u32, comparison: bool) -> ResourceId {
    kernel.b.resource(Resource {
        kind: ResourceKind::Sampler { comparison },
        binding: Binding::slot(0, register),
    })
}

fn image(
    kernel: &mut Kernel,
    register: u32,
    dimension: Dimension,
    texel: Texel,
    access: Access,
    count: u32,
) -> ResourceId {
    kernel.b.resource(Resource {
        kind: ResourceKind::Texture {
            dimension,
            texel,
            access,
        },
        binding: Binding::Range {
            space: 0,
            register,
            count: Some(count),
        },
    })
}

impl Recorder {
    fn new() -> Built<Self> {
        let mut kernel = Kernel::new(1)?;
        let point = sampler(&mut kernel, 0, false);
        let linear = sampler(&mut kernel, 1, false);
        let comparison = sampler(&mut kernel, 2, true);
        Ok(Self {
            kernel,
            expected: Vec::new(),
            point,
            linear,
            comparison,
        })
    }

    fn integers(&mut self, values: &[i32]) -> Vec<Value> {
        values
            .iter()
            .map(|&value| self.kernel.number(value as u32))
            .collect()
    }

    fn floats(&mut self, values: &[f32]) -> Vec<Value> {
        values
            .iter()
            .map(|&value| self.kernel.b.float(value))
            .collect()
    }

    fn check(&mut self, operation: Operation, expected: &[Expected]) -> Built<()> {
        let values = self.kernel.b.emit(operation)?;
        assert!(values.len() >= expected.len());
        for (value, &expected) in values.into_iter().zip(expected) {
            self.kernel.write(value)?;
            self.expected.push(expected);
        }
        Ok(())
    }

    fn load(
        &mut self,
        texture: ResourceId,
        coordinates: &[i32],
        level: i32,
        expected: [f32; 4],
    ) -> Built<()> {
        let operation = Operation::LoadTexture {
            texture: self.kernel.access(texture),
            coordinates: self.integers(coordinates),
            level: Some(self.kernel.number(level as u32)),
            ty: Type::F32,
        };
        self.check(operation, &expected.map(Expected::float))
    }

    fn sample(
        &mut self,
        (texture, sampler): (ResourceId, ResourceId),
        coordinates: &[f32],
        offsets: &[i32],
        sampling: Sampling,
        expected: [f32; 4],
    ) -> Built<()> {
        let operation = Operation::Sample {
            texture: self.kernel.access(texture),
            sampler: self.kernel.access(sampler),
            coordinates: self.floats(coordinates),
            offsets: self.integers(offsets),
            sampling,
            ty: Type::F32,
        };
        self.check(
            operation,
            &expected.map(|value| Expected::Near(value, 0.01)),
        )
    }

    fn run(self, lab: &mut Lab, name: &str) -> Result<()> {
        let shader = self
            .kernel
            .finish(&Options::default())
            .with_context(|| format!("compile {name}"))?;
        let Some(output) = lab.dispatch(
            name,
            &Dispatch {
                shader: &shader,
                output: COLUMNS as usize,
                groups: 1,
                ..Dispatch::default()
            },
        )?
        else {
            return Ok(());
        };
        for (index, (expected, &found)) in self.expected.iter().zip(&output).enumerate() {
            ensure!(
                expected.accepts(found),
                "{name}: value {index} is {found:#x} ({}), expected {expected:?}",
                f32::from_bits(found)
            );
        }
        Ok(())
    }
}

fn loads(lab: &mut Lab) -> Result<()> {
    let build = || {
        let mut r = Recorder::new()?;
        let k = &mut r.kernel;
        let read = Access::Read;
        let plane = image(k, 1, Dimension::D2, COLOR, read, 1);
        let array = image(k, 2, Dimension::D2Array, COLOR, read, 1);
        let volume = image(k, 3, Dimension::D3, COLOR, read, 1);
        let line = image(k, 5, Dimension::D1, COLOR, read, 1);
        r.load(plane, &[3, 1], 0, texel(1, 0, 0, 1, 3))?;
        r.load(plane, &[1, 1], 1, texel(1, 1, 0, 1, 1))?;
        r.load(plane, &[9, 9], 0, [0.0; 4])?;
        r.load(array, &[1, 0, 2], 0, texel(2, 0, 2, 0, 1))?;
        r.load(volume, &[0, 1, 1], 0, texel(3, 0, 1, 1, 0))?;
        r.load(line, &[2], 0, texel(5, 0, 0, 0, 2))?;
        for (texture, level, size) in [
            (plane, 1, [2, 2, 2].as_slice()),
            (array, 0, &[2, 2, 3, 1]),
            (volume, 0, &[2, 2, 2, 1]),
            (line, 0, &[4, 1]),
        ] {
            let operation = Operation::TextureSize {
                texture: r.kernel.access(texture),
                level: Some(r.kernel.number(level)),
            };
            let expected: Vec<_> = size.iter().copied().map(Expected::Exact).collect();
            r.check(operation, &expected)?;
        }
        Ok::<_, shader_compiler::Error>(r)
    };
    build()?.run(lab, "texture-loads")
}

fn samples(lab: &mut Lab) -> Result<()> {
    let build = || {
        let mut r = Recorder::new()?;
        let k = &mut r.kernel;
        let read = Access::Read;
        let plane = image(k, 1, Dimension::D2, COLOR, read, 1);
        let array = image(k, 2, Dimension::D2Array, COLOR, read, 1);
        let volume = image(k, 3, Dimension::D3, COLOR, read, 1);
        let cube = image(k, 4, Dimension::Cube, COLOR, read, 1);
        let line = image(k, 5, Dimension::D1, COLOR, read, 1);
        let zero = r.kernel.b.float(0.0);
        let one = r.kernel.b.float(1.0);
        let half = r.kernel.b.float(0.5);
        let level = Sampling::Level;
        let (point, linear) = (r.point, r.linear);
        r.sample(
            (plane, point),
            &[0.9, 0.4],
            &[],
            level(zero),
            texel(1, 0, 0, 1, 3),
        )?;
        r.sample(
            (plane, point),
            &[0.1, 0.4],
            &[2, -1],
            level(zero),
            texel(1, 0, 0, 0, 2),
        )?;
        r.sample(
            (plane, point),
            &[0.9, 0.1],
            &[],
            level(one),
            texel(1, 1, 0, 0, 1),
        )?;
        r.sample(
            (plane, linear),
            &[0.5, 0.25],
            &[],
            level(zero),
            [1.0, 0.0, 0.5, 1.5],
        )?;
        r.sample(
            (array, point),
            &[0.9, 0.9, 1.0],
            &[],
            level(zero),
            texel(2, 0, 1, 1, 1),
        )?;
        r.sample(
            (volume, point),
            &[0.1, 0.9, 0.9],
            &[],
            level(zero),
            texel(3, 0, 1, 1, 0),
        )?;
        r.sample(
            (cube, point),
            &[0.3, -1.0, 0.4],
            &[],
            level(zero),
            texel(4, 0, 3, 0, 1),
        )?;
        r.sample(
            (line, point),
            &[0.6],
            &[],
            level(zero),
            texel(5, 0, 0, 0, 2),
        )?;
        let gradient = Sampling::Gradient {
            x: vec![half, zero],
            y: vec![zero, half],
            clamp: None,
        };
        r.sample(
            (plane, point),
            &[0.1, 0.9],
            &[],
            gradient,
            texel(1, 1, 0, 1, 0),
        )?;
        let clamped = Sampling::Gradient {
            x: vec![half, zero],
            y: vec![zero, half],
            clamp: Some(one),
        };
        r.sample(
            (plane, point),
            &[0.1, 0.9],
            &[],
            clamped,
            texel(1, 1, 0, 1, 0),
        )?;
        r.sample(
            (plane, point),
            &[0.5, 0.5],
            &[],
            Sampling::Gather { component: 3 },
            [1.0, 2.0, 2.0, 1.0],
        )?;
        r.sample(
            (plane, point),
            &[0.5, 0.5],
            &[1, 0],
            Sampling::Gather { component: 2 },
            [2.0, 2.0, 1.0, 1.0],
        )?;
        Ok::<_, shader_compiler::Error>(r)
    };
    build()?.run(lab, "texture-samples")
}

fn comparisons(lab: &mut Lab) -> Result<()> {
    let build = || {
        let mut r = Recorder::new()?;
        let texel = Texel {
            component: Component::Float32,
            count: 1,
        };
        let depth = image(&mut r.kernel, 6, Dimension::D2, texel, Access::Read, 1);
        let comparison = r.comparison;
        for (y, x, reference) in [(1, 2, 0.3), (2, 1, 0.6), (3, 3, 0.95)] {
            let passes = f32::from(reference <= shadow(y, x));
            let coordinates = [x, y].map(|value| (value as f32 + 0.5) / 4.0);
            let operation = Operation::Sample {
                texture: r.kernel.access(depth),
                sampler: r.kernel.access(comparison),
                coordinates: r.floats(&coordinates),
                offsets: Vec::new(),
                sampling: Sampling::CompareLevelZero {
                    reference: r.kernel.b.float(reference),
                },
                ty: Type::F32,
            };
            r.check(operation, &[Expected::float(passes)])?;
        }
        let reference = r.kernel.b.float(0.45);
        let gathered =
            [(2, 1), (2, 2), (1, 2), (1, 1)].map(|(y, x)| f32::from(0.45 <= shadow(y, x)));
        r.sample(
            (depth, comparison),
            &[0.5, 0.5],
            &[],
            Sampling::GatherCompare { reference },
            gathered,
        )?;
        Ok::<_, shader_compiler::Error>(r)
    };
    build()?.run(lab, "texture-comparisons")
}

fn indexed(lab: &mut Lab) -> Result<()> {
    super::memory::execute(
        lab,
        "texture-array-index",
        |k| {
            let textures = image(k, 8, Dimension::D2, COLOR, Access::Read, 4);
            let mask = k.number(3);
            let index = k.b.binary(Binary::And, k.thread, mask)?;
            let two = k.number(2);
            for (index, non_uniform) in [(index, true), (two, false)] {
                let zero = k.number(0);
                let one = k.number(1);
                let values = k.b.emit(Operation::LoadTexture {
                    texture: ResourceAccess {
                        resource: textures,
                        index,
                        non_uniform,
                    },
                    coordinates: vec![one, zero],
                    level: Some(zero),
                    ty: Type::F32,
                })?;
                let id =
                    k.b.convert(Conversion::FloatToUnsigned, values[0], Type::I32)?;
                k.write(id)?;
            }
            Ok(())
        },
        &[],
        &[],
        |thread| vec![8 + thread % 4, 10],
    )
}

fn heap(k: &mut Kernel, kind: ResourceKind) -> ResourceId {
    k.b.resource(Resource {
        kind,
        binding: Binding::Heap,
    })
}

fn heap_resources(lab: &mut Lab) -> Result<()> {
    super::memory::execute(
        lab,
        "texture-heap-resources",
        |k| {
            let texture = heap(
                k,
                ResourceKind::Texture {
                    dimension: Dimension::D2,
                    texel: COLOR,
                    access: Access::Read,
                },
            );
            let output = heap(
                k,
                ResourceKind::Buffer {
                    layout: BufferLayout::Typed(Texel {
                        component: Component::Unsigned32,
                        count: 1,
                    }),
                    access: Access::Write { coherent: false },
                },
            );
            let (zero, mask, columns) = (k.number(0), k.number(3), k.number(COLUMNS));
            let index = k.b.binary(Binary::And, k.thread, mask)?;
            let index = k.add(index, 7)?;
            let values = k.b.emit(Operation::LoadTexture {
                texture: ResourceAccess {
                    resource: texture,
                    index,
                    non_uniform: true,
                },
                coordinates: vec![zero, zero],
                level: Some(zero),
                ty: Type::F32,
            })?;
            let id =
                k.b.convert(Conversion::FloatToUnsigned, values[0], Type::I32)?;
            let row = k.b.binary(Binary::Multiply, k.thread, columns)?;
            let slot = k.number(TYPED_OUTPUT);
            k.b.emit(Operation::StoreBuffer {
                buffer: ResourceAccess {
                    resource: output,
                    index: slot,
                    non_uniform: false,
                },
                address: vec![row],
                values: vec![id; 4],
            })?;
            Ok(())
        },
        &[],
        &[],
        |thread| vec![8 + thread % 4],
    )
}

fn heap_samplers(lab: &mut Lab) -> Result<()> {
    super::memory::execute(
        lab,
        "texture-heap-samplers",
        |k| {
            let plane = image(k, 1, Dimension::D2, COLOR, Access::Read, 1);
            let sampler = heap(k, ResourceKind::Sampler { comparison: false });
            for (slot, at) in [(0, 0.625), (1, 0.5)] {
                let (level, at) = (k.b.float(0.0), k.b.float(at));
                let slot = k.number(slot);
                let texture = k.access(plane);
                let values = k.b.emit(Operation::Sample {
                    texture,
                    sampler: ResourceAccess {
                        resource: sampler,
                        index: slot,
                        non_uniform: false,
                    },
                    coordinates: vec![at, at],
                    offsets: Vec::new(),
                    sampling: Sampling::Level(level),
                    ty: Type::F32,
                })?;
                k.write(values[3])?;
            }
            Ok(())
        },
        &[],
        &[],
        |_| vec![2.0_f32.to_bits(), 1.5_f32.to_bits()],
    )
}

fn writes(lab: &mut Lab) -> Result<()> {
    let build = || {
        let mut r = Recorder::new()?;
        let word = Texel {
            component: Component::Unsigned32,
            count: 1,
        };
        let real = Texel {
            component: Component::Float32,
            count: 1,
        };
        let write = Access::Write { coherent: false };
        let plane = image(&mut r.kernel, 1, Dimension::D2, word, write, 1);
        let volume = image(&mut r.kernel, 3, Dimension::D3, real, write, 1);
        let value = r.kernel.number(0xabcd_0123);
        let coordinates = r.integers(&[5, 6]);
        let texture = r.kernel.access(plane);
        r.kernel.b.emit(Operation::StoreTexture {
            texture,
            coordinates: coordinates.clone(),
            values: [value; 4],
        })?;
        let one = r.kernel.number(1);
        r.check(
            Operation::Atomic {
                operation: AtomicOperation::Add,
                target: AtomicTarget::Resource {
                    access: texture,
                    address: coordinates.clone(),
                },
                value: one,
            },
            &[Expected::Exact(0xabcd_0123)],
        )?;
        r.check(
            Operation::LoadTexture {
                texture,
                coordinates,
                level: None,
                ty: Type::I32,
            },
            &[Expected::Exact(0xabcd_0124)],
        )?;
        let value = r.kernel.b.float(-2.5);
        let coordinates = r.integers(&[7, 1, 4]);
        let texture = r.kernel.access(volume);
        r.kernel.b.emit(Operation::StoreTexture {
            texture,
            coordinates: coordinates.clone(),
            values: [value; 4],
        })?;
        r.check(
            Operation::LoadTexture {
                texture,
                coordinates,
                level: None,
                ty: Type::F32,
            },
            &[Expected::float(-2.5)],
        )?;
        r.check(
            Operation::TextureSize {
                texture,
                level: None,
            },
            &[Expected::Exact(8); 3],
        )?;
        Ok::<_, shader_compiler::Error>(r)
    };
    build()?.run(lab, "texture-writes")
}

pub fn run(lab: &mut Lab) -> Result<()> {
    loads(lab)?;
    samples(lab)?;
    comparisons(lab)?;
    indexed(lab)?;
    heap_resources(lab)?;
    heap_samplers(lab)?;
    writes(lab)
}
