mod fixture;
mod random;

use fixture::{Element, Interface, NONE, Pipeline as Metadata, container, put, signature, words};
use random::Random;
use shader_ir::instruction::{
    Dimension, ExportTarget, Half, ImageComponent, LaneShuffle, Lanes, OutputScale, Role, Select,
    ShareOffset, UnusedBits,
};
use shader_ir::isa::{Kind, Traits, op};
use shader_ir::pipeline::{BindingClass, BindingShape, Semantic, StageState};
use shader_ir::program::Condition;
use shader_ir::signature::{ComponentType, SystemValue};
use shader_ir::{
    Attributes, BlockId, Container, Encoding, Error, ErrorKind, FourCc, Instruction, Module,
    Pipeline, Program, Section, Signature, Stage, Terminator, Type, Value, WaveSize,
};

const END: u32 = 0xbf81_0000;
const MOVE: u32 = 0x7e00_0280;

fn part(name: FourCc, data: &[u8]) -> shader_ir::Part<'_> {
    shader_ir::Part {
        name,
        offset: 0,
        data,
    }
}

fn decode(code: &[u32]) -> Result<Program, Error> {
    Program::decode(&words(code), WaveSize::Wave32)
}

fn first(code: &[u32]) -> Instruction {
    let mut code = code.to_vec();
    code.push(END);
    decode(&code).expect("valid program").instructions()[0]
}

fn failure(code: &[u32]) -> (usize, ErrorKind) {
    let error = decode(code).expect_err("invalid program");
    assert_eq!(error.section, Section::Program);
    (error.offset, error.kind)
}

#[test]
fn operand_free_vector_encodings_preserve_instruction_boundaries() {
    for opcode in [op::V_NOP, op::V_PIPEFLUSH, op::V_CLREXCP] {
        let short = 0x7ffe_0000 | (u32::from(opcode.code) << 9) | 0xfa;
        let long = (0x35 << 26) | ((0x180 + u32::from(opcode.code)) << 16) | 0xffff;
        let literal_selector = 0xff << 18;
        let program = decode(&[
            short,
            long,
            0xffff_ffff,
            long,
            literal_selector,
            MOVE,
            MOVE,
            END,
        ])
        .unwrap();
        let instructions = program.instructions();
        assert_eq!(instructions.len(), 5);
        for (instruction, encoding, offset, size) in [
            (&instructions[0], Encoding::Vop1, 0, 4),
            (&instructions[1], Encoding::Vop3, 4, 8),
            (&instructions[2], Encoding::Vop3, 12, 12),
        ] {
            assert_eq!(instruction.opcode, opcode);
            assert_eq!(instruction.encoding, encoding);
            assert_eq!((instruction.offset, instruction.size), (offset, size));
            assert!(instruction.destinations.is_empty());
            assert!(instruction.sources.is_empty());
            assert_eq!(instruction.output, Default::default());
            assert_eq!(instruction.lanes, Lanes::Own);
        }
        assert_eq!(instructions[3].opcode, op::V_MOV_B32);
        assert_eq!(instructions[3].offset, 24);
        assert!(matches!(failure(&[long]), (0, ErrorKind::Truncated { .. })));
        assert!(matches!(
            failure(&[long, literal_selector]),
            (0, ErrorKind::Truncated { .. })
        ));
    }
}

fn consistent(program: &Program, size: usize) {
    let blocks = program.blocks();
    assert_eq!(program.entry(), BlockId(0));
    assert_eq!(blocks[0].offset, 0);
    let mut next = 0;
    let mut end = 0;
    for (index, block) in blocks.iter().enumerate() {
        assert_eq!(block.instructions.start, next);
        let stop = block.control.map_or(block.instructions.end, |at| at + 1);
        assert!(stop > next && stop <= program.instructions().len());
        assert!(block.control.is_none_or(|at| at == block.instructions.end));
        assert!(block.offset >= end);
        let mut at = block.offset;
        for instruction in &program.instructions()[next..stop] {
            assert_eq!(instruction.offset, at);
            at += u32::from(instruction.size);
        }
        next = stop;
        end = at;
        for instruction in program.body(block) {
            assert!(!instruction.traits.has(Traits::CONTROL));
        }
        if block.control.is_none() {
            assert_eq!(
                block.terminator,
                Terminator::Jump(BlockId(index as u32 + 1))
            );
            assert_eq!(blocks[index + 1].offset, end);
        }
        for successor in block.terminator.successors() {
            let target = program.block(successor).expect("successor");
            assert!(target.predecessors.contains(&BlockId(index as u32)));
        }
        for &BlockId(origin) in &block.predecessors {
            let mut successors = blocks[origin as usize].terminator.successors();
            assert!(successors.any(|id| id == BlockId(index as u32)));
        }
    }
    assert_eq!(next, program.instructions().len());
    assert!(end as usize <= size);
}

fn compute() -> Vec<u32> {
    vec![
        0xf409_0201,
        0xfa00_0020,
        0xf420_0304,
        0x0800_0010,
        0x7e02_02ff,
        0x4049_0fdb,
        0xd54b_8102,
        0x4bc8_1901,
        0xe070_200c,
        0x8042_0200,
        END,
    ]
}

fn pixel_metadata() -> Metadata {
    let mut metadata = Metadata::new(3, 0);
    metadata.state[0] = 1;
    metadata.limits = (32, 64);
    metadata.bindings = vec![
        [2, 0, 0, 0, 13, 0],
        [3, 1, 4, 9, 2, 1],
        [6, 0, 2, NONE, 6, 0],
    ];
    metadata.interfaces[0].push(Interface {
        name: "TEXCOORD",
        indices: &[3, 4],
        row: 1,
        columns: 0x52,
        semantic: 0,
        component: 3,
        interpolation: 2,
        dynamic: 0x21,
    });
    metadata.interfaces[1].push(Interface {
        name: "",
        indices: &[0],
        row: 0,
        columns: 0x44,
        semantic: 16,
        component: 3,
        interpolation: 0,
        dynamic: 0,
    });
    metadata
}

fn elements() -> Vec<Element> {
    vec![
        Element {
            name: "TEXCOORD",
            index: 3,
            stream: 0,
            system: 0,
            component: 3,
            register: 1,
            mask: 0x3,
            usage: 0x1,
        },
        Element {
            name: "SV_Position",
            index: 0,
            stream: 1,
            system: 1,
            component: 3,
            register: NONE,
            mask: 0xf,
            usage: 0,
        },
    ]
}

fn pixel_container() -> Vec<u8> {
    let bitcode = words(&[
        0x0000_0065,
        8,
        0x4c49_5844,
        0x0105,
        16,
        5,
        0xdec0_4342,
        0x35,
    ]);
    container(&[
        (FourCc::FEATURES, 0x8000_0040_u64.to_le_bytes().to_vec()),
        (FourCc::INPUT_SIGNATURE, signature(&elements())),
        (FourCc::OUTPUT_SIGNATURE, signature(&elements()[..1])),
        (FourCc::PIPELINE_STATE, pixel_metadata().encode()),
        (FourCc::BYTECODE, bitcode),
    ])
}

#[test]
fn containers_expose_parts_and_bytecode() {
    let mut data = pixel_container();
    let size = data.len();
    data.extend([0xaa; 7]);
    let parsed = Container::parse(&data).unwrap();
    assert_eq!(parsed.size(), size);
    assert_eq!(
        parsed.digest(),
        std::array::from_fn(|index| 0x10 + index as u8)
    );
    let names: Vec<_> = parsed.parts().iter().map(|part| part.name).collect();
    assert_eq!(
        names,
        [
            FourCc::FEATURES,
            FourCc::INPUT_SIGNATURE,
            FourCc::OUTPUT_SIGNATURE,
            FourCc::PIPELINE_STATE,
            FourCc::BYTECODE,
        ]
    );
    for part in parsed.parts() {
        assert_eq!(&data[part.offset..part.offset + part.data.len()], part.data);
    }
    assert_eq!(parsed.features().unwrap(), Some(0x8000_0040));
    let bytecode = parsed.bytecode().unwrap().unwrap();
    assert_eq!((bytecode.stage, bytecode.model), (Stage::Pixel, (6, 5)));
    assert_eq!(bytecode.version, 0x0105);
    assert_eq!(bytecode.data, &data[bytecode.offset..bytecode.offset + 5]);
    assert_eq!(bytecode.data[..4], [0x42, 0x43, 0xc0, 0xde]);
}

#[test]
fn malformed_containers_locate_the_field() {
    let valid = pixel_container();
    let check = |at: usize, value: u32, offset: usize, kind: ErrorKind| {
        let mut data = valid.clone();
        put(&mut data, at, value);
        let error = Container::parse(&data).unwrap_err();
        assert_eq!(
            (error.section, error.offset, error.kind),
            (Section::Container, offset, kind)
        );
    };
    check(0, 0x1234, 0, ErrorKind::InvalidMagic(0x1234));
    check(
        20,
        0x0001_0002,
        20,
        ErrorKind::UnsupportedVersion { major: 2, minor: 1 },
    );
    check(24, 31, 24, ErrorKind::InvalidSize(31));
    check(32, 40, 32, ErrorKind::OverlappingPart);
    let first = u32::from_le_bytes(valid[32..36].try_into().unwrap());
    check(36, first, 36, ErrorKind::OverlappingPart);

    let twice = container(&[
        (FourCc::FEATURES, vec![0; 8]),
        (FourCc::FEATURES, vec![0; 8]),
    ]);
    let parsed = Container::parse(&twice).unwrap();
    let error = parsed.features().unwrap_err();
    assert_eq!(
        (error.offset, error.kind),
        (56, ErrorKind::DuplicatePart(FourCc::FEATURES))
    );
    let error = parsed.require(FourCc::PIPELINE_STATE).unwrap_err();
    assert_eq!(error.kind, ErrorKind::MissingPart(FourCc::PIPELINE_STATE));
}

#[test]
fn signatures_keep_names_registers_and_streams() {
    let data = signature(&elements());
    let parsed = Signature::parse(&part(FourCc::INPUT_SIGNATURE, &data)).unwrap();
    let [first, second] = parsed.elements() else {
        panic!("two elements");
    };
    assert_eq!((first.name, first.index, first.stream), ("TEXCOORD", 3, 0));
    assert_eq!(first.component_type, ComponentType::Float32);
    assert_eq!(
        (first.register, first.mask, first.usage_mask),
        (Some(1), 3, 1)
    );
    assert_eq!((second.name, second.stream), ("SV_Position", 1));
    assert_eq!(second.system_value, SystemValue::Position);
    assert_eq!(second.register, None);
    assert_eq!(parsed.find("sv_position", 0), Some(second));
    assert_eq!(parsed.find("SV_Position", 1), None);
}

#[test]
fn malformed_signatures_locate_the_field() {
    let valid = signature(&elements());
    let check = |at: usize, value: u32, offset: usize, kind: ErrorKind| {
        let mut data = valid.clone();
        put(&mut data, at, value);
        let part = shader_ir::Part {
            name: FourCc::INPUT_SIGNATURE,
            offset: 100,
            data: &data,
        };
        let error = Signature::parse(&part).unwrap_err();
        assert_eq!(error.section, Section::Part(FourCc::INPUT_SIGNATURE));
        assert_eq!((error.offset, error.kind), (100 + offset, kind));
    };
    check(4, 4, 4, ErrorKind::InvalidSize(4));
    check(8, 4, 8, ErrorKind::InvalidIndex(4));
    check(8, 2, 40, ErrorKind::InvalidIndex(1));
    check(12, 16, 12, ErrorKind::InvalidString);
    check(12, valid.len() as u32, 12, ErrorKind::InvalidString);
    check(20, 99, 20, ErrorKind::InvalidEnumeration(99));
    check(24, 99, 24, ErrorKind::InvalidEnumeration(99));
    check(32, 0x10, 32, ErrorKind::ReservedBits);
    check(36, 3, 36, ErrorKind::InvalidEnumeration(3));
}

#[test]
fn pipelines_expose_bindings_and_interfaces() {
    let data = pixel_metadata().encode();
    let parsed = Pipeline::parse(&part(FourCc::PIPELINE_STATE, &data)).unwrap();
    assert_eq!(parsed.stage, Some(Stage::Pixel));
    assert_eq!(
        parsed.state,
        StageState::Pixel {
            depth_output: true,
            sample_frequency: false,
        }
    );
    assert_eq!(
        (parsed.minimum_lanes, parsed.maximum_lanes),
        (Some(32), Some(64))
    );
    assert_eq!(
        (parsed.entry, parsed.thread_group),
        (Some("main"), Some([0; 3]))
    );
    let classes: Vec<_> = parsed
        .bindings
        .iter()
        .map(|binding| {
            (
                binding.class,
                binding.shape,
                binding.space,
                binding.first,
                binding.last,
            )
        })
        .collect();
    assert_eq!(
        classes,
        [
            (
                BindingClass::ConstantBuffer,
                BindingShape::ConstantBuffer,
                0,
                0,
                0
            ),
            (BindingClass::TypedRead, BindingShape::Texture2D, 1, 4, 9),
            (
                BindingClass::TypedWrite,
                BindingShape::Texture1DArray,
                0,
                2,
                NONE
            ),
        ]
    );
    assert_eq!(parsed.bindings[1].flags, 1);
    let input = &parsed.inputs[0];
    assert_eq!((input.name, &input.indices[..]), ("TEXCOORD", &[3, 4][..]));
    assert_eq!(
        (input.rows, input.columns, input.location),
        (2, 2, Some((1, 1)))
    );
    assert_eq!(
        (input.interpolation, input.dynamic_mask, input.stream),
        (2, 1, 2)
    );
    assert_eq!(parsed.outputs[0].semantic, Semantic::Target);
    assert!(parsed.patch.is_empty());
}

#[test]
fn every_pipeline_version_and_stage_parses() {
    for version in 0..4 {
        for stage in 0..16 {
            let mut metadata = Metadata::new(version, stage);
            metadata.state = std::array::from_fn(|index| index as u8 + 1);
            metadata.group = [8, 4, 2];
            metadata.vertices = 77;
            metadata.topology = 2;
            metadata.view = true;
            metadata.wide_bindings = version > 1;
            metadata.bindings = vec![[1, 0, 3, 3, 14, 0]];
            let data = metadata.encode();
            let parsed = Pipeline::parse(&part(FourCc::PIPELINE_STATE, &data)).unwrap();
            assert_eq!(
                parsed.stage.map(Stage::code),
                (version > 0).then_some(stage.into())
            );
            assert_eq!(parsed.uses_view_id, version > 0);
            assert_eq!(parsed.thread_group, (version > 1).then_some([8, 4, 2]));
            assert_eq!(parsed.entry, (version > 2).then_some("main"));
            assert_eq!(parsed.bindings[0].class, BindingClass::Sampler);
            let shape = if version > 1 {
                BindingShape::Sampler
            } else {
                BindingShape::Unspecified
            };
            assert_eq!(parsed.bindings[0].shape, shape);
            match (parsed.stage, parsed.state) {
                (None, StageState::None) => {}
                (Some(Stage::Geometry), StageState::Geometry { max_vertices, .. }) => {
                    assert_eq!(max_vertices, 77);
                }
                (
                    Some(Stage::Mesh),
                    StageState::Mesh {
                        shared_bytes,
                        max_vertices,
                        max_primitives,
                        output_topology,
                        ..
                    },
                ) => {
                    assert_eq!(shared_bytes, 0x0403_0201);
                    assert_eq!((max_vertices, max_primitives), (0x0e0d, 0x100f));
                    assert_eq!(output_topology, 2);
                }
                (
                    Some(Stage::Hull),
                    StageState::Hull {
                        output_primitive, ..
                    },
                ) => {
                    assert_eq!(output_primitive, 0x100f_0e0d);
                }
                (Some(_), _) => {}
                (None, state) => panic!("unexpected {state:?}"),
            }
        }
    }
}

#[test]
fn malformed_pipelines_locate_the_field() {
    let valid = pixel_metadata().encode();
    let check = |at: usize, value: u32, offset: usize, kind: ErrorKind| {
        let mut data = valid.clone();
        put(&mut data, at, value);
        let error = Pipeline::parse(&part(FourCc::PIPELINE_STATE, &data)).unwrap_err();
        assert_eq!((error.offset, error.kind), (offset, kind));
    };
    check(0, 20, 0, ErrorKind::InvalidSize(20));
    check(0, 54, 0, ErrorKind::InvalidSize(54));
    check(
        20,
        128,
        20,
        ErrorKind::InvalidRange {
            first: 128,
            last: 64,
        },
    );
    check(28, 16, 28, ErrorKind::InvalidEnumeration(16));
    check(60, 12, 60, ErrorKind::InvalidSize(12));
    check(64, 10, 64, ErrorKind::InvalidEnumeration(10));
    check(72, 1, 72, ErrorKind::InvalidRange { first: 1, last: 0 });
    check(80, 19, 80, ErrorKind::InvalidEnumeration(19));
}

#[test]
fn modules_join_metadata_and_code() {
    let data = pixel_container();
    let parsed = Container::parse(&data).unwrap();
    let code = words(&[0xc810_0900, 0xf800_1803, 0x0000_0100, END]);
    let module = Module::decode(&parsed, &code, WaveSize::Wave64).unwrap();
    assert_eq!((module.stage, module.features), (Stage::Pixel, 0x8000_0040));
    assert_eq!(
        (
            module.inputs.elements().len(),
            module.outputs.elements().len()
        ),
        (2, 1)
    );
    assert!(module.patch.elements().is_empty());
    assert_eq!(module.pipeline.bindings.len(), 3);
    assert_eq!(module.program.wave(), WaveSize::Wave64);

    let position = words(&[MOVE, 0xf800_08cf, 0x0302_0100, END]);
    let error = Module::decode(&parsed, &position, WaveSize::Wave32).unwrap_err();
    assert_eq!((error.section, error.offset), (Section::Program, 4));
    assert_eq!(error.kind, ErrorKind::StageMismatch);

    let mut narrow = pixel_metadata();
    narrow.limits = (64, 64);
    let data = container(&[(FourCc::PIPELINE_STATE, narrow.encode())]);
    let parsed = Container::parse(&data).unwrap();
    let error = Module::decode(&parsed, &code, WaveSize::Wave32).unwrap_err();
    assert_eq!(error.section, Section::Part(FourCc::PIPELINE_STATE));
    assert_eq!(error.kind, ErrorKind::WaveSizeMismatch);

    let compute = container(&[(FourCc::PIPELINE_STATE, Metadata::new(2, 5).encode())]);
    let parsed = Container::parse(&compute).unwrap();
    let error = Module::decode(&parsed, &code, WaveSize::Wave32).unwrap_err();
    assert_eq!((error.offset, error.kind), (0, ErrorKind::StageMismatch));
    let missing = container(&[]);
    let error = Module::decode(
        &Container::parse(&missing).unwrap(),
        &code,
        WaveSize::Wave32,
    );
    assert_eq!(
        error.unwrap_err().kind,
        ErrorKind::MissingPart(FourCc::PIPELINE_STATE)
    );
}

#[test]
fn scalar_operands_keep_types_and_constants() {
    let load = first(&[0xf409_0201, 0xfa00_0020]);
    assert_eq!(load.opcode, op::S_LOAD_DWORDX4);
    assert_eq!(
        (load.destinations[0].value, load.destinations[0].ty),
        (Value::Scalar(8), Type::B128)
    );
    assert_eq!(
        (load.sources[0].value, load.sources[0].ty),
        (Value::Scalar(2), Type::B64)
    );
    let Attributes::ScalarMemory { offset, coherence } = load.attributes else {
        panic!("scalar memory");
    };
    assert_eq!(
        (offset, coherence.global, coherence.device),
        (0x20, true, false)
    );

    let buffer = first(&[0xf420_0304, 0x0800_0010]);
    assert_eq!(
        (buffer.sources[0].role, buffer.sources[0].ty),
        (Role::Resource, Type::B128)
    );
    assert_eq!(
        (buffer.sources[1].role, buffer.sources[1].value),
        (Role::Offset, Value::Scalar(4))
    );

    assert_eq!(first(&[0xb005_fffe]).sources[0].constant(), Some(0xfffe));
    assert_eq!(first(&[0xb005_fffe]).sources[0].value, Value::Integer(-2));
    let shift = first(&[0x8f86_a1c5]);
    assert_eq!(shift.sources[0].constant(), Some(-5_i64 as u64));
    assert_eq!(shift.sources[1].constant(), Some(0x21));
    assert!(shift.traits.has(Traits::SCC_OUT));

    let save = first(&[0xbe86_3c6a]);
    assert_eq!(
        (save.sources[0].value, save.sources[0].ty),
        (Value::Vcc, Type::B32)
    );
    assert!(
        save.traits
            .has(Traits::EXEC_IN.with(Traits::EXEC_OUT).with(Traits::SCC_OUT))
    );
    let set = first(&[0xba80_0901, 3]);
    let field = Value::HardwareRegister {
        id: 1,
        offset: 4,
        bits: 2,
    };
    assert_eq!(
        (set.sources[0].value, set.sources[1].constant()),
        (field, Some(3))
    );
}

#[test]
fn implicit_state_is_declared() {
    let check = |code: &[u32], name: &str, expected: Traits| {
        let instruction = first(code);
        assert_eq!(instruction.opcode.name(), name);
        for flag in [
            Traits::SCC_IN,
            Traits::SCC_OUT,
            Traits::VCC_IN,
            Traits::EXEC_IN,
            Traits::EXEC_OUT,
            Traits::M0_IN,
        ] {
            assert_eq!(instruction.traits.has(flag), expected.has(flag), "{name}");
        }
    };
    let carry = Traits::SCC_IN.with(Traits::SCC_OUT);
    check(&[0x8200_0100], "S_ADDC_U32", carry);
    check(&[0x8500_0100], "S_CSELECT_B32", Traits::SCC_IN);
    check(&[0x9300_0100], "S_MUL_I32", Traits::NONE);
    check(&[0xbf06_8000], "S_CMP_EQ_U32", Traits::SCC_OUT);
    check(&[0xbf85_0000], "S_CBRANCH_SCC1", Traits::SCC_IN);
    check(&[0xbf86_0000], "S_CBRANCH_VCCZ", Traits::VCC_IN);
    check(&[0xbf88_0000], "S_CBRANCH_EXECZ", Traits::EXEC_IN);
    check(&[0xbe80_2e01], "S_MOVRELS_B32", Traits::M0_IN);
    let message = Traits::M0_IN.with(Traits::EXEC_IN);
    check(&[0xbf90_0000], "S_SENDMSG", message);
    check(&[0xbf91_0000], "S_SENDMSGHALT", message);
    check(&[0xbf96_0000], "S_TTRACEDATA", Traits::M0_IN);
    check(&[0xbfa8_0000], "S_TTRACEDATA_IMM", Traits::NONE);
    check(&[0x7c22_0501], "V_CMPX_LT_F32", Traits::EXEC_OUT);
    check(
        &[0xd56f_0002, 0x040e_0501],
        "V_DIV_FMAS_F32",
        Traits::VCC_IN,
    );
    check(&[0xc810_0900], "V_INTERP_P1_F32", Traits::M0_IN);
}

#[test]
fn vector_operands_keep_modifiers_and_masks() {
    let fused = first(&[0xd54b_8102, 0x4bc8_1901]);
    assert_eq!(
        (fused.output.clamp, fused.output.scale),
        (true, OutputScale::Two)
    );
    assert!(fused.sources[0].modifiers.absolute && !fused.sources[0].modifiers.negate);
    assert!(fused.sources[1].modifiers.negate);
    assert_eq!(fused.sources[1].value, Value::Scalar(12));
    assert_eq!(fused.sources[2].constant(), Some(0x3f80_0000));
    let double = first(&[0xd54c_0004, 0x03dd_ff02, 0x4008_0000]);
    assert_eq!(f64::from_bits(double.sources[1].constant().unwrap()), 3.0);
    assert_eq!(f64::from_bits(double.sources[2].constant().unwrap()), -4.0);

    let narrow = first(&[0x0606_02f9, 0x1602_1502]);
    assert_eq!(
        narrow.destinations[0].modifiers.select,
        Select::Half(Half::High)
    );
    assert_eq!(narrow.output.unused, UnusedBits::Preserve);
    assert_eq!(narrow.sources[0].modifiers.select, Select::Byte(2));
    assert!(narrow.sources[1].modifiers.negate);

    let shifted = first(&[0x4a06_02fa, 0xff09_1302]);
    let Lanes::Row {
        shuffle,
        bound_control,
        bank_mask,
        row_mask,
        ..
    } = shifted.lanes
    else {
        panic!("row shuffle");
    };
    assert_eq!((shuffle, bound_control), (LaneShuffle::ShiftRight(3), true));
    assert_eq!((bank_mask, row_mask), (0xf, 0xf));
    let group = Lanes::Group {
        lanes: [7, 6, 5, 4, 3, 2, 1, 0],
        fetch_inactive: false,
    };
    assert_eq!(first(&[0x7e06_02e9, 0x0539_7702]).lanes, group);

    let packed = first(&[0xcc0f_5006, 0x2802_0501]);
    let halves = |low, high| Select::Packed { low, high };
    assert_eq!(
        packed.sources[0].modifiers.select,
        halves(Half::Low, Half::High)
    );
    assert_eq!(
        packed.sources[1].modifiers.select,
        halves(Half::High, Half::Low)
    );
    assert_eq!(packed.sources[0].ty, Type::V2F16);
    let mixed = first(&[0xcc20_0c06, 0x0c0e_0501]);
    assert_eq!(
        (mixed.sources[0].ty, mixed.sources[1].ty),
        (Type::F16, Type::F32)
    );
    assert!(mixed.sources[2].modifiers.absolute);

    for (wave, bits) in [(WaveSize::Wave32, 32), (WaveSize::Wave64, 64)] {
        let program = Program::decode(&words(&[0x7c02_0501, 0x0208_0501, END]), wave).unwrap();
        let [compare, select, _] = program.instructions() else {
            panic!("three instructions");
        };
        assert_eq!(compare.destinations[0].value, Value::Vcc);
        assert_eq!(compare.destinations[0].ty, select.sources[2].ty);
        assert_eq!(compare.destinations[0].ty.bits, bits);
    }
}

#[test]
fn memory_operands_keep_addresses_and_payloads() {
    let pair = |code: &[u32]| {
        let instruction = first(code);
        let Attributes::Share { offset, global } = instruction.attributes else {
            panic!("data share");
        };
        (instruction, offset, global)
    };
    let (write, offset, _) = pair(&[0xd83c_0201, 0x0002_0100]);
    assert_eq!(offset, ShareOffset::Pair([256, 512]));
    assert_eq!(write.sources.len(), 3);
    let (read, offset, _) = pair(&[0xd9dc_0503, 0x0400_0000]);
    assert_eq!(offset, ShareOffset::Pair([24, 40]));
    assert_eq!(read.destinations[0].ty.registers(), 4);
    let (atomic, offset, global) = pair(&[0xd882_0008, 0x0400_0100]);
    assert_eq!((offset, global), (ShareOffset::Single(8), true));
    assert!(atomic.traits.has(Traits::M0_IN));

    let load = first(&[0xe008_3fff, 0x0582_0400]);
    assert_eq!(load.destinations[0].ty, Type::B96);
    assert_eq!(load.destinations[1].value, Value::Vector(7));
    assert_eq!(load.destinations[1].role, Role::Status);
    assert_eq!(
        (load.sources[0].role, load.sources[0].ty),
        (Role::Address, Type::V2B32)
    );
    assert!(matches!(
        load.attributes,
        Attributes::Buffer { offset: 4095, .. }
    ));
    let global = first(&[0xdc34_9ff8, 0x0402_0000]);
    assert_eq!(
        (global.sources[0].value, global.sources[0].ty),
        (Value::Scalar(2), Type::U64)
    );
    assert_eq!(
        (global.sources[1].role, global.sources[1].ty),
        (Role::Offset, Type::U32)
    );
    assert!(matches!(
        global.attributes,
        Attributes::Memory { offset: -8, .. }
    ));

    let typed = first(&[0xe838_286d, 0x178d_acdc]);
    assert_eq!(typed.destinations[1].value, Value::Vector(173));
    assert!(matches!(
        typed.attributes,
        Attributes::Buffer {
            format: Some(7),
            ..
        }
    ));
}

#[test]
fn image_addresses_name_every_component() {
    let image = |code: &[u32]| {
        let instruction = first(code);
        let Attributes::Image(image) = instruction.attributes else {
            panic!("image");
        };
        let addresses: Vec<_> = image
            .addresses
            .iter()
            .map(|address| (address.component, address.register, address.half))
            .collect();
        (instruction, image, addresses)
    };
    let (sample, state, addresses) = image(&[0xf0a8_070c, 0x0082_0400, 0x0403_0201, 0x0000_0605]);
    assert_eq!(state.dimension, Dimension::D2);
    use ImageComponent::{GradientX, GradientY, Reference, Slice, X, Y};
    let expected = [
        Reference,
        GradientX(0),
        GradientX(1),
        GradientY(0),
        GradientY(1),
        X,
        Y,
    ];
    let named: Vec<_> = addresses.iter().map(|entry| entry.0).collect();
    assert_eq!(named, expected);
    let registers: Vec<_> = addresses.iter().map(|entry| entry.1).collect();
    assert_eq!(registers, [0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(sample.destinations[0].ty, Type::B96);
    assert_eq!(sample.sources[0].ty, Type::B256);
    assert_eq!(
        (sample.sources[1].role, sample.sources[1].value),
        (Role::Sampler, Value::Scalar(16))
    );

    let (load, _, addresses) = image(&[0xf000_0328, 0xc002_0400]);
    assert_eq!(load.destinations[0].ty, Type::V2B16);
    assert_eq!(
        addresses,
        [(X, 0, Half::Low), (Y, 0, Half::High), (Slice, 1, Half::Low)]
    );
}

#[test]
fn fields_without_assembler_syntax_are_decoded() {
    let atomic = first(&[0xe0c0_a052, 0x3815_28bf]);
    let Attributes::Buffer { coherence, .. } = atomic.attributes else {
        panic!("buffer");
    };
    assert_eq!((coherence.device, coherence.global), (true, false));
    assert!(atomic.destinations.is_empty());
    let gather = first(&[0xf101_0112, 0x82ab_2578, 0x0000_3f50]);
    assert_eq!(gather.destinations[0].ty, Type::new(Kind::Bits, 16, 4));
    let status = gather.destinations[1];
    assert_eq!(
        (status.role, status.value),
        (Role::Status, Value::Vector(39))
    );
    let interpolated = first(&[0xd75a_401c, 0x040e_9157]);
    assert_eq!(interpolated.opcode, op::V_INTERP_P2_F16);
    let select = interpolated.destinations[0].modifiers.select;
    assert_eq!(select, Select::Half(Half::High));
}

#[test]
fn exports_mark_disabled_channels() {
    let color = first(&[0xf800_1803, 0x0000_0100]);
    let Attributes::Export {
        target,
        mask,
        done,
        valid_mask,
        compressed,
    } = color.attributes
    else {
        panic!("export");
    };
    assert_eq!((target, mask), (ExportTarget::Color(0), 3));
    assert!(done && valid_mask && !compressed);
    let values: Vec<_> = color.sources.iter().map(|source| source.value).collect();
    assert_eq!(
        values,
        [
            Value::Vector(0),
            Value::Vector(1),
            Value::Undefined,
            Value::Undefined
        ]
    );
    let packed = first(&[0xf800_1c1f, 0x0000_0100]);
    assert_eq!(
        (packed.sources.len(), packed.sources[0].ty),
        (2, Type::V2B16)
    );
}

#[test]
fn control_flow_covers_diamonds_loops_and_dead_data() {
    let code = [
        0xbf06_8000,
        0xbf85_0002,
        MOVE,
        0xbf82_0001,
        MOVE,
        MOVE,
        0xbf87_fffe,
        END,
        0xffff_ffff,
    ];
    let program = decode(&code).unwrap();
    consistent(&program, code.len() * 4);
    let offsets: Vec<_> = program.blocks().iter().map(|block| block.offset).collect();
    assert_eq!(offsets, [0, 8, 16, 20, 28]);
    let terminators: Vec<_> = program
        .blocks()
        .iter()
        .map(|block| block.terminator)
        .collect();
    assert_eq!(
        terminators,
        [
            Terminator::Branch {
                condition: Condition::SccSet,
                taken: BlockId(2),
                otherwise: BlockId(1),
            },
            Terminator::Jump(BlockId(3)),
            Terminator::Jump(BlockId(3)),
            Terminator::Branch {
                condition: Condition::VccNonzero,
                taken: BlockId(3),
                otherwise: BlockId(4),
            },
            Terminator::End,
        ]
    );
    let merged = &program.blocks()[3];
    assert_eq!(merged.predecessors, [BlockId(1), BlockId(2), BlockId(3)]);
    assert_eq!(program.instructions().len(), 8);

    let same = decode(&[0xbf84_0000, END]).unwrap();
    consistent(&same, 8);
    assert_eq!(same.blocks()[1].predecessors, [BlockId(0)]);
    let entry = decode(&[MOVE, 0xbf82_fffe]).unwrap();
    consistent(&entry, 8);
    assert_eq!(entry.blocks()[0].predecessors, [BlockId(0)]);
}

#[test]
fn invalid_programs_locate_the_instruction() {
    assert_eq!(failure(&[]), (0, ErrorKind::InvalidSize(0)));
    assert_eq!(failure(&[MOVE]), (0, ErrorKind::MissingTerminator));
    assert_eq!(
        failure(&[MOVE, 0xbf84_fffe]),
        (4, ErrorKind::MissingTerminator)
    );
    assert_eq!(
        failure(&[MOVE, 0xbf82_0001, END]),
        (4, ErrorKind::InvalidBranchTarget(12))
    );
    assert_eq!(
        failure(&[0xbf82_fffd, END]),
        (0, ErrorKind::InvalidBranchTarget(-8))
    );
    let inside = [0xbf84_0001, 0x7e02_02ff, 0xbf81_0000, END];
    let (offset, kind) = failure(&inside);
    assert_eq!(kind, ErrorKind::OverlappingInstruction);
    assert!(offset == 4 || offset == 8);
    let truncated = ErrorKind::Truncated {
        needed: 8,
        available: 4,
    };
    assert_eq!(failure(&[MOVE, 0x7e02_02ff]), (4, truncated));
    let unsupported = |encoding, code| ErrorKind::UnsupportedInstruction { encoding, code };
    assert_eq!(
        failure(&[MOVE, 0xbf9f_0000]),
        (4, unsupported(Encoding::Sopp, 31))
    );
    assert_eq!(
        failure(&[0x7e00_fe80]),
        (0, unsupported(Encoding::Vop1, 0x7f))
    );
    assert_eq!(
        failure(&[0xc400_0000]),
        (0, ErrorKind::UnknownEncoding(0xc400_0000))
    );
    assert_eq!(
        failure(&[0xbe80_2000]),
        (0, ErrorKind::UnsupportedControlFlow(op::S_SETPC_B64))
    );
}

#[test]
fn unsupported_modifiers_are_rejected() {
    let reject = |code: &[u32], kind: ErrorKind| {
        let mut code = [&[MOVE], code].concat();
        code.push(END);
        assert_eq!(failure(&code), (4, kind), "{:08x}", code[1]);
    };
    reject(&[0x7c02_04fa, 0xff00_e401], ErrorKind::UnsupportedModifier);
    reject(&[0x7e06_08f9, 0x0006_0602], ErrorKind::UnsupportedModifier);
    reject(&[0x7e06_02fa, 0xff01_0002], ErrorKind::UnsupportedModifier);
    reject(&[0x7e06_02fa, 0xff02_e402], ErrorKind::ReservedBits);
    reject(&[0xd51b_80c1, 0x0003_79ee], ErrorKind::UnsupportedModifier);
    reject(&[0xd51b_00c1, 0x2003_79ee], ErrorKind::ReservedBits);
    reject(&[0xe071_200c, 0x8042_0200], ErrorKind::UnsupportedModifier);
    reject(&[0xe070_200c, 0x80c2_0200], ErrorKind::UnsupportedModifier);
    reject(&[0xdc34_bff8, 0x0402_0000], ErrorKind::UnsupportedModifier);
    reject(&[0xf100_0308, 0x0082_0400], ErrorKind::InvalidOperand(3));
    reject(&[0xf080_0008, 0x0082_0400], ErrorKind::InvalidOperand(0));
    reject(&[0xf080_0130, 0x0082_0400], ErrorKind::UnsupportedModifier);
    reject(&[0xf198_1f01, 0x0002_0400], ErrorKind::ReservedBits);
    reject(&[0xf800_00a0, 0], ErrorKind::InvalidOperand(10));
    reject(&[0x7e02_04c1], ErrorKind::InvalidOperand(193));
    reject(&[0xbe81_03d1], ErrorKind::InvalidOperand(209));
    reject(&[0xbe81_0480], ErrorKind::InvalidOperand(1));
}

#[test]
fn truncated_inputs_always_fail_inside_the_input() {
    let data = pixel_container();
    for size in 0..data.len() {
        let error = Container::parse(&data[..size]).unwrap_err();
        assert!(
            matches!(error.kind, ErrorKind::Truncated { .. }),
            "{size}: {error}"
        );
        assert_eq!(error.section, Section::Container);
        assert!(error.offset <= size);
    }
    for (name, data) in [
        (FourCc::INPUT_SIGNATURE, signature(&elements())),
        (FourCc::PIPELINE_STATE, pixel_metadata().encode()),
    ] {
        for size in 0..data.len() {
            let part = part(name, &data[..size]);
            let error = match name {
                FourCc::INPUT_SIGNATURE => Signature::parse(&part).err(),
                _ => Pipeline::parse(&part).err(),
            };
            let used = data.iter().rposition(|&byte| byte != 0).unwrap() + 1;
            match error {
                Some(error) => assert_eq!(error.section, Section::Part(name)),
                None => assert!(size > used, "{name}: {size}"),
            }
        }
    }
    let code = words(&compute());
    for size in 0..code.len() {
        let error = Program::decode(&code[..size], WaveSize::Wave32).unwrap_err();
        assert!(error.offset <= size, "{size}: {error}");
    }
}

#[test]
fn mutated_inputs_never_break_the_graph() {
    let mut random = Random::new(0x5eed_1234_9876_4321);
    let source = pixel_container();
    let mut accepted = 0;
    for _ in 0..60_000 {
        let mut data = source.clone();
        for _ in 0..1 + random.below(3) {
            let at = random.below(data.len() as u32) as usize;
            data[at] = random.next() as u8;
        }
        let Ok(parsed) = Container::parse(&data) else {
            continue;
        };
        for part in parsed.parts() {
            assert_eq!(&data[part.offset..part.offset + part.data.len()], part.data);
        }
        let _ = (parsed.bytecode(), parsed.features());
        accepted += usize::from(Module::decode(&parsed, &words(&[END]), WaveSize::Wave32).is_ok());
    }
    assert!(accepted > 1000);

    let mut decoded = 0;
    for round in 0..200_000 {
        let size = 2 + random.below(14) as usize;
        let mut code: Vec<u32> = (0..size)
            .map(|_| match random.below(4) {
                0 => random.next(),
                1 => {
                    0xbf82_0000 | random.below(8) << 16 | random.below(12).wrapping_sub(6) & 0xffff
                }
                _ => MOVE | random.below(256) << 17,
            })
            .collect();
        code.push(END);
        let bytes = words(&code);
        let wave = if round % 2 == 0 {
            WaveSize::Wave32
        } else {
            WaveSize::Wave64
        };
        match Program::decode(&bytes, wave) {
            Ok(program) => {
                consistent(&program, bytes.len());
                decoded += 1;
            }
            Err(error) => {
                assert_eq!(error.section, Section::Program);
                assert!(error.offset < bytes.len());
            }
        }
    }
    assert!(decoded > 10_000);
}
