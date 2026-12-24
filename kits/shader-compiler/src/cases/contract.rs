use std::collections::BTreeSet;

use anyhow::{Context, Result, bail, ensure};
use shader_compiler::shader::{
    Access, Axis, Barrier, Binary, BlockId, BufferLayout, Builtin, Component, Conversion,
    Definition, Dimension, Element, IntegerComparison, Interpolation, Operation, Register,
    Resource, ResourceAccess, ResourceId, ResourceKind, Sampling, Semantic, Stage, Terminator,
    Texel, Type, Unary, Value,
};
use shader_compiler::{
    Builder, Denormals, Error, ErrorKind, Location, Options, Shader, VERSION, WaveSize, compile,
};

use crate::Lab;
use crate::kernel::{Built, Kernel, access};

const COMPUTE: Stage = Stage::Compute {
    thread_group: [1, 1, 1],
};
const VERTEX: Stage = Stage::Vertex;
const PIXEL: Stage = Stage::Pixel {
    early_depth_stencil: false,
};

type Fault = fn() -> Built<Shader>;

fn finish(mut b: Builder) -> Built<Shader> {
    b.terminate(Terminator::Return);
    Ok(b.finish())
}

fn with_resource(resource: Resource) -> Built<Shader> {
    let mut b = Builder::new(COMPUTE);
    b.resource(resource);
    finish(b)
}

fn buffer(layout: BufferLayout, access: Access) -> Resource {
    Resource {
        kind: ResourceKind::Buffer { layout, access },
        space: 0,
        register: 0,
        count: Some(1),
    }
}

fn element(semantic: Semantic, columns: u8, row: u8) -> Element {
    Element {
        name: "VALUE".to_owned(),
        index: 0,
        semantic,
        component: Component::Float32,
        columns,
        register: Some(Register { row, column: 0 }),
        interpolation: Interpolation::Linear,
    }
}

fn emit(stage: Stage, make: impl FnOnce(&mut Builder) -> Operation) -> Built<Shader> {
    let mut b = Builder::new(stage);
    let operation = make(&mut b);
    b.emit(operation)?;
    finish(b)
}

fn load(b: &mut Builder, resource: Resource, address: usize) -> Operation {
    let resource = b.resource(resource);
    let zero = b.integer(0);
    Operation::LoadBuffer {
        buffer: access(b, resource),
        address: vec![zero; address],
        ty: Type::I32,
        count: 1,
    }
}

type Matcher = fn(ErrorKind) -> bool;

const FAULTS: &[(&str, Fault, Matcher)] = &[
    (
        "empty-thread-group",
        || {
            finish(Builder::new(Stage::Compute {
                thread_group: [0, 1, 1],
            }))
        },
        |kind| kind == ErrorKind::InvalidThreadGroup,
    ),
    (
        "large-thread-group",
        || {
            finish(Builder::new(Stage::Compute {
                thread_group: [u32::MAX, 2, 1],
            }))
        },
        |kind| kind == ErrorKind::InvalidThreadGroup,
    ),
    (
        "large-shared-memory",
        || {
            let mut b = Builder::new(COMPUTE);
            b.shared_words(8193);
            finish(b)
        },
        |kind| kind == ErrorKind::InvalidSharedMemory,
    ),
    (
        "shared-address",
        || {
            let mut b = Builder::new(COMPUTE);
            b.shared_words(4);
            let address = b.integer(4);
            b.value(Operation::LoadShared(address))?;
            finish(b)
        },
        |kind| kind == ErrorKind::InvalidSharedMemory,
    ),
    (
        "missing-terminator",
        || Ok(Builder::new(COMPUTE).finish()),
        |kind| kind == ErrorKind::MissingTerminator,
    ),
    (
        "unknown-target",
        || {
            let mut b = Builder::new(COMPUTE);
            b.terminate(Terminator::Jump(BlockId(9)));
            Ok(b.finish())
        },
        |kind| kind == ErrorKind::UnknownBlock(BlockId(9)),
    ),
    (
        "entry-loop",
        || {
            let mut b = Builder::new(COMPUTE);
            b.terminate(Terminator::Jump(Shader::ENTRY));
            Ok(b.finish())
        },
        |kind| kind == ErrorKind::EntryPredecessor,
    ),
    (
        "irreducible",
        || {
            let mut b = Builder::new(COMPUTE);
            let condition = b.boolean(true);
            let (left, right) = (b.block(), b.block());
            b.terminate(Terminator::Branch {
                condition,
                taken: left,
                otherwise: right,
            });
            b.enter(left)?;
            b.terminate(Terminator::Jump(right));
            b.enter(right)?;
            b.terminate(Terminator::Jump(left));
            Ok(b.finish())
        },
        |kind| kind == ErrorKind::IrreducibleControlFlow,
    ),
    (
        "undominated",
        || {
            let mut b = Builder::new(COMPUTE);
            let condition = b.boolean(true);
            let (left, exit) = (b.block(), b.block());
            b.terminate(Terminator::Branch {
                condition,
                taken: left,
                otherwise: exit,
            });
            b.enter(left)?;
            let value = b.value(Operation::Builtin(Builtin::GroupIndex))?;
            b.terminate(Terminator::Jump(exit));
            b.enter(exit)?;
            b.unary(Unary::Negate, value)?;
            finish(b)
        },
        |kind| matches!(kind, ErrorKind::UndominatedUse(_)),
    ),
    (
        "phi-sources",
        || {
            let mut b = Builder::new(COMPUTE);
            let exit = b.block();
            b.terminate(Terminator::Jump(exit));
            b.enter(exit)?;
            b.phi(Type::I32);
            finish(b)
        },
        |kind| matches!(kind, ErrorKind::PhiMismatch(_)),
    ),
    (
        "phi-type",
        || {
            let mut b = Builder::new(COMPUTE);
            let entry = b.current();
            let value = b.float(1.0);
            let exit = b.block();
            b.terminate(Terminator::Jump(exit));
            b.enter(exit)?;
            let phi = b.phi(Type::I32);
            b.incoming(phi, entry, value)?;
            finish(b)
        },
        |kind| {
            kind == ErrorKind::TypeMismatch {
                expected: Type::I32,
                found: Type::F32,
            }
        },
    ),
    (
        "branch-type",
        || {
            let mut b = Builder::new(COMPUTE);
            let condition = b.integer(1);
            let exit = b.block();
            b.terminate(Terminator::Branch {
                condition,
                taken: exit,
                otherwise: exit,
            });
            b.enter(exit)?;
            finish(b)
        },
        |kind| {
            kind == ErrorKind::TypeMismatch {
                expected: Type::Bool,
                found: Type::I32,
            }
        },
    ),
    (
        "operand-type",
        || {
            emit(COMPUTE, |b| {
                Operation::Binary(Binary::Add, [b.integer(1), b.float(1.0)])
            })
        },
        |kind| {
            kind == ErrorKind::TypeMismatch {
                expected: Type::I32,
                found: Type::F32,
            }
        },
    ),
    (
        "operation-type",
        || emit(COMPUTE, |b| Operation::Unary(Unary::Sine, b.integer(1))),
        |kind| kind == ErrorKind::UnsupportedType(Type::I32),
    ),
    (
        "conversion",
        || {
            emit(COMPUTE, |b| {
                Operation::Convert(Conversion::Bitcast, b.integer(1), Type::F16)
            })
        },
        |kind| matches!(kind, ErrorKind::TypeMismatch { .. }),
    ),
    (
        "unknown-resource",
        || {
            emit(COMPUTE, |b| {
                let index = b.integer(0);
                Operation::LoadConstants {
                    buffer: ResourceAccess {
                        resource: ResourceId(3),
                        index,
                        non_uniform: false,
                    },
                    row: index,
                    ty: Type::I32,
                }
            })
        },
        |kind| kind == ErrorKind::UnknownResource(ResourceId(3)),
    ),
    (
        "resource-kind",
        || {
            emit(COMPUTE, |b| {
                let resource = b.resource(buffer(BufferLayout::Raw, Access::Read));
                Operation::LoadConstants {
                    buffer: access(b, resource),
                    row: b.integer(0),
                    ty: Type::I32,
                }
            })
        },
        |kind| kind == ErrorKind::ResourceMismatch(ResourceId(0)),
    ),
    (
        "address-count",
        || {
            emit(COMPUTE, |b| {
                load(
                    b,
                    buffer(BufferLayout::Structured { stride: 16 }, Access::Read),
                    1,
                )
            })
        },
        |kind| {
            kind == ErrorKind::OperandCount {
                expected: 2,
                found: 1,
            }
        },
    ),
    (
        "read-only-store",
        || {
            emit(COMPUTE, |b| {
                let resource = b.resource(buffer(BufferLayout::Raw, Access::Read));
                let zero = b.integer(0);
                Operation::StoreBuffer {
                    buffer: access(b, resource),
                    address: vec![zero],
                    values: vec![zero],
                }
            })
        },
        |kind| kind == ErrorKind::ResourceMismatch(ResourceId(0)),
    ),
    (
        "constant-index",
        || {
            emit(COMPUTE, |b| {
                let resource = b.resource(buffer(BufferLayout::Raw, Access::Read));
                let index = b.integer(1);
                Operation::LoadBuffer {
                    buffer: ResourceAccess {
                        resource,
                        index,
                        non_uniform: false,
                    },
                    address: vec![index],
                    ty: Type::I32,
                    count: 1,
                }
            })
        },
        |kind| kind == ErrorKind::InvalidBinding,
    ),
    (
        "binding-overlap",
        || {
            let mut b = Builder::new(COMPUTE);
            b.resource(Resource {
                count: None,
                ..buffer(BufferLayout::Raw, Access::Read)
            });
            b.resource(Resource {
                register: 40,
                ..buffer(BufferLayout::Raw, Access::Read)
            });
            finish(b)
        },
        |kind| kind == ErrorKind::InvalidBinding,
    ),
    (
        "stride",
        || with_resource(buffer(BufferLayout::Structured { stride: 6 }, Access::Read)),
        |kind| kind == ErrorKind::InvalidLayout,
    ),
    (
        "writable-cube",
        || {
            with_resource(Resource {
                kind: ResourceKind::Texture {
                    dimension: Dimension::Cube,
                    texel: Texel {
                        component: Component::Float32,
                        count: 4,
                    },
                    access: Access::Write { coherent: false },
                },
                space: 0,
                register: 0,
                count: Some(1),
            })
        },
        |kind| kind == ErrorKind::InvalidLayout,
    ),
    (
        "compute-signature",
        || {
            let mut b = Builder::new(COMPUTE);
            b.input(element(Semantic::Arbitrary, 4, 0));
            finish(b)
        },
        |kind| kind == ErrorKind::StageMismatch,
    ),
    (
        "register-overlap",
        || {
            let mut b = Builder::new(PIXEL);
            b.input(element(Semantic::Arbitrary, 4, 1));
            b.input(Element {
                index: 1,
                ..element(Semantic::Arbitrary, 1, 1)
            });
            finish(b)
        },
        |kind| kind == ErrorKind::InvalidRegister,
    ),
    (
        "target-register",
        || {
            let mut b = Builder::new(PIXEL);
            b.output(element(Semantic::Target, 4, 2));
            finish(b)
        },
        |kind| kind == ErrorKind::InvalidRegister,
    ),
    (
        "repeated-semantic",
        || {
            let mut b = Builder::new(VERTEX);
            b.output(element(Semantic::Position, 4, 0));
            b.output(element(Semantic::Position, 4, 1));
            finish(b)
        },
        |kind| kind == ErrorKind::InvalidSemantic,
    ),
    (
        "reserved-name",
        || {
            let mut b = Builder::new(VERTEX);
            b.output(Element {
                name: "sv_Custom".to_owned(),
                ..element(Semantic::Arbitrary, 4, 0)
            });
            finish(b)
        },
        |kind| kind == ErrorKind::InvalidSemantic,
    ),
    (
        "unknown-element",
        || {
            emit(PIXEL, |_| Operation::LoadInput {
                element: 0,
                column: 0,
            })
        },
        |kind| kind == ErrorKind::UnknownElement(0),
    ),
    (
        "stage-derivative",
        || {
            emit(VERTEX, |b| {
                Operation::Unary(Unary::DerivativeFineX, b.float(1.0))
            })
        },
        |kind| kind == ErrorKind::StageMismatch,
    ),
    (
        "stage-barrier",
        || {
            emit(PIXEL, |_| {
                Operation::Barrier(Barrier {
                    synchronize_group: true,
                    ..Barrier::default()
                })
            })
        },
        |kind| kind == ErrorKind::StageMismatch,
    ),
    (
        "stage-builtin",
        || emit(PIXEL, |_| Operation::Builtin(Builtin::ThreadId(Axis::X))),
        |kind| kind == ErrorKind::StageMismatch,
    ),
    (
        "sampler-kind",
        || {
            emit(COMPUTE, |b| {
                let texture = b.resource(Resource {
                    kind: ResourceKind::Texture {
                        dimension: Dimension::D1,
                        texel: Texel {
                            component: Component::Float32,
                            count: 4,
                        },
                        access: Access::Read,
                    },
                    space: 0,
                    register: 0,
                    count: Some(1),
                });
                let sampler = b.resource(Resource {
                    kind: ResourceKind::Sampler { comparison: true },
                    space: 0,
                    register: 0,
                    count: Some(1),
                });
                let zero = b.float(0.0);
                Operation::Sample {
                    texture: access(b, texture),
                    sampler: access(b, sampler),
                    coordinates: vec![zero],
                    offsets: Vec::new(),
                    sampling: Sampling::Level(zero),
                    ty: Type::F32,
                }
            })
        },
        |kind| kind == ErrorKind::ResourceMismatch(ResourceId(1)),
    ),
];

fn faults() -> Result<()> {
    for (name, build, matches) in FAULTS {
        match build().and_then(|shader| compile(&shader, &Options::default())) {
            Ok(_) => bail!("{name}: invalid shader was accepted"),
            Err(error) => {
                ensure!(matches(error.kind), "{name}: unexpected error {error}");
                ensure!(!error.to_string().is_empty(), "{name}: empty message");
            }
        }
    }
    Ok(())
}

fn located() -> Result<()> {
    let mut b = Builder::new(COMPUTE);
    let next = b.block();
    b.terminate(Terminator::Jump(next));
    b.enter(next)?;
    let value = b.value(Operation::Builtin(Builtin::GroupIndex))?;
    let one = b.integer(1);
    b.compare_integer(IntegerComparison::Equal, value, one)?;
    b.terminate(Terminator::Return);
    let mut shader = b.finish();
    let index = shader
        .values
        .iter()
        .position(|info| info.definition == Definition::Constant(1))
        .context("constant is missing")?;
    shader.values[index].ty = Type::F32;
    let expected = Error {
        location: Location::Instruction {
            block: next,
            index: 1,
        },
        kind: ErrorKind::TypeMismatch {
            expected: Type::I32,
            found: Type::F32,
        },
    };
    let found = compile(&shader, &Options::default()).err();
    ensure!(found == Some(expected), "unexpected location: {found:?}");
    Ok(())
}

fn stage_option() -> Result<()> {
    let shader = finish(Builder::new(PIXEL))?;
    let options = Options {
        wave_size: Some(WaveSize::Wave32),
        ..Options::default()
    };
    let found = compile(&shader, &options).map_err(|error| error.kind);
    ensure!(
        found == Err(ErrorKind::OptionMismatch),
        "wave size was accepted outside compute"
    );
    Ok(())
}

fn mutations() -> Result<()> {
    let mut kernel = Kernel::new(8)?;
    let mut value = kernel.operand(0, 1)?;
    for amount in 1..6 {
        let mixed: Value = kernel.scale(value, amount)?;
        value = kernel.b.binary(Binary::Xor, value, mixed)?;
        kernel.write(value)?;
    }
    kernel.b.terminate(Terminator::Return);
    let shader = kernel.b.finish();
    let options = Options::default();
    compile(&shader, &options)?;
    let count = shader.values.len();
    let mut rejected = 0;
    for index in 0..count {
        for ty in [Type::Bool, Type::I16, Type::F32, Type::I64] {
            let mut altered = shader.clone();
            altered.values[index].ty = ty;
            rejected += u32::from(compile(&altered, &options).is_err());
        }
        let mut truncated = shader.clone();
        truncated.values.truncate(index);
        ensure!(
            compile(&truncated, &options).is_err(),
            "missing value {index} was accepted"
        );
    }
    let block = &shader.blocks[0];
    for index in 0..block.instructions.len() {
        let mut altered = shader.clone();
        altered.blocks[0].instructions.remove(index);
        rejected += u32::from(compile(&altered, &options).is_err());
        let mut altered = shader.clone();
        altered.blocks[0].instructions.swap(0, index);
        rejected += u32::from(compile(&altered, &options).is_err());
        let mut altered = shader.clone();
        altered.blocks[0].instructions[index].results.end += 1;
        ensure!(
            compile(&altered, &options).is_err(),
            "extra result {index} was accepted"
        );
    }
    ensure!(
        rejected as usize > count * 3,
        "only {rejected} mutations were rejected"
    );
    Ok(())
}

fn validation(lab: &mut Lab) -> Result<()> {
    let shader = Kernel::new(8)?.finish(&Options::default())?;
    lab.check("validator-reference", &shader)?;
    for (part, offset) in [(b"SFI0", 0), (b"PSV0", 36), (b"DXIL", 24)] {
        let start = shader
            .windows(4)
            .position(|bytes| bytes == part)
            .context("container part is missing")?;
        let mut altered = shader.clone();
        altered[start + 8 + offset] ^= 0x15;
        ensure!(
            lab.check("validator-altered", &altered).is_err(),
            "validator accepted an altered {} part at {offset}",
            String::from_utf8_lossy(part)
        );
    }
    Ok(())
}

fn cache() -> Result<()> {
    let kernel = Kernel::new(8)?;
    let mut b = kernel.b;
    b.terminate(Terminator::Return);
    let shader = b.finish();
    let mut keys = BTreeSet::new();
    let mut outputs = BTreeSet::new();
    for denormals in [Denormals::Any, Denormals::Preserve, Denormals::Flush] {
        for wave_size in [None, Some(WaveSize::Wave32), Some(WaveSize::Wave64)] {
            let options = Options {
                denormals,
                wave_size,
            };
            let fields = options.cache_fields();
            ensure!(
                fields.contains(&("compiler", VERSION.to_string())),
                "cache fields omit the compiler version"
            );
            ensure!(
                fields.contains(&("target", "dxil-6.6".to_owned())),
                "cache fields omit the target"
            );
            let output = compile(&shader, &options)?;
            ensure!(
                output == compile(&shader, &options)?,
                "compilation is not deterministic"
            );
            keys.insert(fields.map(|(name, value)| format!("{name}={value}")));
            outputs.insert(output);
        }
    }
    ensure!(
        keys.len() == 9 && outputs.len() == 9,
        "{} keys identify {} outputs",
        keys.len(),
        outputs.len()
    );
    Ok(())
}

pub fn run(lab: &mut Lab) -> Result<()> {
    faults()?;
    located()?;
    stage_option()?;
    mutations()?;
    validation(lab)?;
    cache()
}
