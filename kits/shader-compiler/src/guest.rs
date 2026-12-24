use anyhow::{Context, Result};
use shader_compiler::Options;
use shader_compiler::shader::{Axis, Component, Stage};
use shader_ir::Program;
use shader_translator::environment::{
    DescriptorRange, Region, RootKind, ScalarInput, VectorInput, View,
};
use shader_translator::{Environment, Interface, Translation};

use crate::gpu::{
    CONSTANT_INPUT, RAW_INPUT, RAW_OUTPUT, STRIDE, STRUCTURED_INPUT, STRUCTURED_OUTPUT,
};

const fn range(first: u32, view: View, writable: bool) -> DescriptorRange {
    DescriptorRange {
        first,
        count: Some(1),
        view,
        writable,
    }
}

fn pointer(region: u16) -> [Option<ScalarInput>; 2] {
    [
        Some(ScalarInput::PointerLow {
            region,
            user_data: None,
        }),
        Some(ScalarInput::PointerHigh { region }),
    ]
}

pub fn environment(stage: Stage) -> Environment {
    let mut environment = Environment::new(stage);
    let color = View::Typed(Component::Float32);
    environment.regions = vec![
        Region::Memory {
            kind: RootKind::Read,
            register: 0,
        },
        Region::Memory {
            kind: RootKind::Write,
            register: 0,
        },
        Region::Resources(vec![
            DescriptorRange {
                count: Some(6),
                ..range(0, color, false)
            },
            range(6, View::Typed(Component::Unsigned32), false),
            DescriptorRange {
                count: Some(4),
                ..range(7, color, false)
            },
            DescriptorRange {
                count: Some(2),
                ..range(11, View::Typed(Component::Unsigned32), true)
            },
            range(13, color, true),
            range(STRUCTURED_INPUT, View::Structured { stride: STRIDE }, false),
            range(STRUCTURED_OUTPUT, View::Structured { stride: STRIDE }, true),
            range(RAW_INPUT, View::Raw, false),
            range(RAW_OUTPUT, View::Raw, true),
            range(CONSTANT_INPUT, View::Constant, false),
        ]),
        Region::Samplers,
        Region::Memory {
            kind: RootKind::Constant,
            register: 0,
        },
    ];
    environment.program = Some(0);
    environment.scalars = (0..5).flat_map(pointer).collect();
    environment.scalars.extend([
        Some(ScalarInput::UserData(0)),
        Some(ScalarInput::UserData(1)),
    ]);
    if let Stage::Compute { .. } = stage {
        environment
            .scalars
            .push(Some(ScalarInput::GroupId(Axis::X)));
        environment.vectors = [Axis::X, Axis::Y, Axis::Z]
            .map(|axis| Some(VectorInput::GroupThreadId(axis)))
            .to_vec();
    }
    environment
}

pub fn compute(threads: u32) -> Environment {
    environment(Stage::Compute {
        thread_group: [threads, 1, 1],
    })
}

pub fn build(
    program: &Program,
    environment: &Environment,
    options: &Options,
) -> Result<(Vec<u8>, Interface)> {
    let Translation { shader, interface } =
        shader_translator::translate(program, environment).context("translate")?;
    let options = Options {
        wave_size: interface.wave_size.or(options.wave_size),
        ..*options
    };
    let shader = shader_compiler::compile(&shader, &options).context("compile translation")?;
    Ok((shader, interface))
}
