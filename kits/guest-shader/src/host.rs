use anyhow::{Context, Result, ensure};
use guest_shader::{
    HardwareStage, Linkage, NativeProgram, Source, link, program_register, programs,
};
use shader_compiler::Options;
use shader_compiler::shader::Component;
use shader_ir::pipeline::Binding;
use shader_ir::signature::ComponentType;
use shader_ir::{Container, Program};
use shader_translator::environment::RootKind;
use shader_translator::interface::RootView;
use shader_translator::{Interface, Translation};
use windows::Win32::Graphics::Direct3D12::ID3D12GraphicsCommandList;

use crate::api::{self, Api, InterfaceDesc, S_OK, StageInterface};

pub const UNSIGNED_REGISTER: u32 = 20;

#[derive(Clone)]
pub enum Argument {
    Constants(Vec<u32>),
    View(u64),
    Table(u32),
}

pub struct Stage {
    pub native: NativeProgram,
    pub linkage: Linkage,
    pub interface: Interface,
    pub shader: Vec<u8>,
}

pub fn component(binding: &Binding) -> Component {
    if binding.first == UNSIGNED_REGISTER {
        Component::Unsigned32
    } else {
        Component::Float32
    }
}

pub fn translate(container: &[u8]) -> Result<Vec<Stage>> {
    let container = Container::parse(container)?;
    programs(&container)?
        .into_iter()
        .map(|native| {
            let linkage = link(&container, &native, &component)?;
            let program = Program::decode(&native.code, native.wave)?;
            let Translation { shader, interface } =
                shader_translator::translate(&program, &linkage.environment)?;
            let options = Options {
                wave_size: interface.wave_size,
                ..Options::default()
            };
            let shader = shader_compiler::compile(&shader, &options)?;
            Ok(Stage {
                native,
                linkage,
                interface,
                shader,
            })
        })
        .collect()
}

pub fn build_root(api: &Api, stages: &[&Stage]) -> Result<(Vec<u8>, Vec<RootView>)> {
    let mut views: Vec<RootView> = stages
        .iter()
        .flat_map(|stage| stage.interface.views.iter().copied())
        .collect();
    views.sort_unstable();
    views.dedup();
    let list: Vec<api::RootView> = views
        .iter()
        .map(|view| api::RootView {
            kind: match view.kind {
                RootKind::Constant => 1,
                RootKind::Read => 2,
                RootKind::Write => 3,
            },
            register: view.register,
        })
        .collect();
    let blocks: Vec<StageInterface> = stages
        .iter()
        .map(|stage| StageInterface {
            stage: match stage.native.stage {
                HardwareStage::Pixel => 2,
                HardwareStage::Compute => 6,
                _ => 1,
            },
            user_data: stage.interface.user_data,
            sampler_count: 0,
            reserved: 0,
            samplers: std::ptr::null(),
        })
        .collect();
    let any = |test: fn(&Interface) -> bool| stages.iter().any(|stage| test(&stage.interface));
    let mut flags = 0;
    for (flag, enabled) in [
        (api::RESOURCE_HEAP, any(|interface| interface.resource_heap)),
        (api::SAMPLER_HEAP, any(|interface| interface.sampler_heap)),
        (api::INPUT_LAYOUT, stages.len() > 1),
    ] {
        flags |= if enabled { flag } else { 0 };
    }
    let desc = InterfaceDesc {
        version: 1,
        flags,
        stage_count: blocks.len() as u32,
        view_count: list.len() as u32,
        stages: blocks.as_ptr(),
        views: if list.is_empty() {
            std::ptr::null()
        } else {
            list.as_ptr()
        },
    };
    let (code, root, _, diagnostic) = api.build_root(&desc, 8192);
    ensure!(code == S_OK, "root signature {code:#010x} {diagnostic:?}");
    Ok((root, views))
}

fn user_data(stage: &Stage, arguments: &[Argument]) -> Result<Vec<u32>> {
    let mut data = vec![0; stage.interface.user_data.max(1) as usize];
    for binding in &stage.linkage.bindings {
        let argument = arguments
            .get(usize::from(binding.parameter))
            .context("missing root argument")?;
        let words = match (binding.source, argument) {
            (Source::Constants, Argument::Constants(words)) => {
                words[..usize::from(binding.words)].to_vec()
            }
            (Source::Table { offset }, Argument::Table(base)) => vec![base + offset],
            (Source::View(_), Argument::View(_)) => continue,
            (source, _) => anyhow::bail!("argument does not match {source:?}"),
        };
        for (slot, word) in data.iter_mut().skip(binding.first_word.into()).zip(words) {
            *slot = word;
        }
    }
    Ok(data)
}

pub struct Bindings {
    blocks: Vec<Vec<u32>>,
    views: Vec<(RootKind, u64)>,
}

impl Bindings {
    pub fn new(
        stages: &[&Stage],
        views: &[RootView],
        arguments: &[Argument],
        code: impl Fn(&NativeProgram) -> Result<u64>,
    ) -> Result<Self> {
        let blocks = stages
            .iter()
            .map(|stage| user_data(stage, arguments))
            .collect::<Result<_>>()?;
        let views = views
            .iter()
            .map(|view| {
                let owner = stages
                    .iter()
                    .find(|stage| program_register(stage.native.stage) == view.register);
                let address = match (owner, arguments.get(view.register as usize)) {
                    (Some(stage), _) => code(&stage.native)?,
                    (None, Some(Argument::View(address))) => *address,
                    _ => anyhow::bail!("missing root view {view:?}"),
                };
                Ok((view.kind, address))
            })
            .collect::<Result<_>>()?;
        Ok(Self { blocks, views })
    }

    pub fn compute(&self, list: &ID3D12GraphicsCommandList) {
        for (index, block) in (0..).zip(&self.blocks) {
            unsafe {
                list.SetComputeRoot32BitConstants(
                    index,
                    block.len() as u32,
                    block.as_ptr().cast(),
                    0,
                );
            }
        }
        for (index, &(kind, address)) in (self.blocks.len() as u32..).zip(&self.views) {
            unsafe {
                match kind {
                    RootKind::Constant => list.SetComputeRootConstantBufferView(index, address),
                    RootKind::Read => list.SetComputeRootShaderResourceView(index, address),
                    RootKind::Write => list.SetComputeRootUnorderedAccessView(index, address),
                }
            }
        }
    }

    pub fn graphics(&self, list: &ID3D12GraphicsCommandList) {
        for (index, block) in (0..).zip(&self.blocks) {
            unsafe {
                list.SetGraphicsRoot32BitConstants(
                    index,
                    block.len() as u32,
                    block.as_ptr().cast(),
                    0,
                );
            }
        }
        for (index, &(kind, address)) in (self.blocks.len() as u32..).zip(&self.views) {
            unsafe {
                match kind {
                    RootKind::Constant => list.SetGraphicsRootConstantBufferView(index, address),
                    RootKind::Read => list.SetGraphicsRootShaderResourceView(index, address),
                    RootKind::Write => list.SetGraphicsRootUnorderedAccessView(index, address),
                }
            }
        }
    }
}

pub const UINT: u32 = ComponentType::Uint32 as u32;
pub const FLOAT: u32 = ComponentType::Float32 as u32;
