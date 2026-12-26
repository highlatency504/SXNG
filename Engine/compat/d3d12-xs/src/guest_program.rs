use guest_shader::{ErrorKind, HardwareStage, RootBinding, Source, program_register};
use shader_compiler::{Options, shader::Component};
use shader_ir::{Container, FourCc, Program};
use shader_translator::{Interface, environment::RootKind};
use sxng_pipeline::{
    GuestStage, INPUT_LAYOUT, RESOURCE_HEAP, RootView, SAMPLER_HEAP, build_guest_root,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_STATIC_SAMPLER_DESC, ID3D12Resource, ID3D12RootSignature,
};
use windows_sys::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL};

use super::{device::Device, samplers, upload};

pub(super) const MAX_SHADER_BYTES: usize = 64 << 20;

pub(super) struct Stage {
    kind: u32,
    interface: Interface,
    samplers: Vec<D3D12_STATIC_SAMPLER_DESC>,
    pub bindings: Vec<RootBinding>,
    pub code: Vec<u8>,
    module: Option<(u32, Vec<u8>)>,
}

pub(super) fn translate(bytes: &[u8], kind: u32) -> Result<Option<Stage>, i32> {
    if !bytes.starts_with(b"DXBC") {
        return Err(E_NOTIMPL);
    }
    let container = Container::parse(bytes).map_err(|_| E_INVALIDARG)?;
    if container
        .find(FourCc::BYTECODE)
        .map_err(|_| E_INVALIDARG)?
        .is_none()
    {
        return Ok(None);
    }
    let native = match guest_shader::programs(&container) {
        Ok(native) => native,
        Err(error) if error.kind == ErrorKind::MissingIndex => return Ok(None),
        Err(_) => return Err(E_INVALIDARG),
    };
    let hardware = match kind {
        1 => HardwareStage::Vertex,
        2 => HardwareStage::Pixel,
        6 => HardwareStage::Compute,
        _ => return Err(E_NOTIMPL),
    };
    let mut matching = native
        .into_iter()
        .filter(|program| program.stage == hardware);
    let native = matching.next().ok_or(E_NOTIMPL)?;
    if matching.next().is_some() {
        return Err(E_NOTIMPL);
    }
    let linked =
        guest_shader::link(&container, &native, &|_| Component::Float32).map_err(|_| E_NOTIMPL)?;
    let program = Program::decode(&native.code, native.wave).map_err(|_| E_NOTIMPL)?;
    let mut translated =
        shader_translator::translate(&program, &linked.environment).map_err(|_| E_NOTIMPL)?;
    if linked
        .bindings
        .iter()
        .any(|binding| matches!(binding.source, Source::ResourceHeap | Source::SamplerHeap))
    {
        return Err(E_NOTIMPL);
    }
    let native_samplers = std::mem::take(&mut translated.interface.samplers)
        .into_iter()
        .map(samplers::packed_static)
        .collect::<Option<Vec<_>>>()
        .ok_or(E_NOTIMPL)?;
    let options = Options {
        wave_size: translated.interface.wave_size,
        ..Default::default()
    };
    let code = shader_compiler::compile(&translated.shader, &options).map_err(|_| E_NOTIMPL)?;
    let register = program_register(hardware);
    let module = translated
        .interface
        .views
        .iter()
        .any(|view| view.kind == RootKind::Read && view.register == register)
        .then_some((register, native.code));
    Ok(Some(Stage {
        kind,
        interface: translated.interface,
        samplers: native_samplers,
        bindings: linked.bindings,
        code,
        module,
    }))
}

pub(super) struct Plan {
    pub root: ID3D12RootSignature,
    pub serialized: Vec<u8>,
    pub stages: Vec<StageBindings>,
    pub views: Vec<View>,
}

pub(super) struct StageBindings {
    pub words: usize,
    pub bindings: Vec<RootBinding>,
}

pub(super) struct View {
    pub kind: RootKind,
    pub register: u32,
    pub module: Option<ID3D12Resource>,
}

impl Plan {
    pub(super) fn build(
        device: &Device,
        stages: &mut [Stage],
        graphics: bool,
    ) -> Result<Self, i32> {
        let mut flags = if graphics { INPUT_LAYOUT } else { 0 };
        let mut stages_desc = Vec::with_capacity(stages.len());
        let mut view_keys = Vec::new();
        for stage in stages.iter() {
            if stage.interface.resource_heap {
                flags |= RESOURCE_HEAP;
            }
            if stage.interface.sampler_heap {
                flags |= SAMPLER_HEAP;
            }
            stages_desc.push(GuestStage {
                kind: stage.kind,
                user_data: stage.interface.user_data,
                samplers: &stage.samplers,
            });
            view_keys.extend(stage.interface.views.iter().map(|view| RootView {
                kind: match view.kind {
                    RootKind::Constant => sxng_pipeline::VIEW_CBV,
                    RootKind::Read => sxng_pipeline::VIEW_SRV,
                    RootKind::Write => sxng_pipeline::VIEW_UAV,
                },
                register: view.register,
            }));
        }
        view_keys.sort_unstable();
        view_keys.dedup();
        let serialized =
            build_guest_root(flags, &stages_desc, &view_keys).map_err(|error| error.code.0)?;
        let root = unsafe { device.host.CreateRootSignature(0, &serialized) }
            .map_err(|error| error.code().0)?;
        let mut views = Vec::with_capacity(view_keys.len());
        for view in view_keys {
            let kind = match view.kind {
                sxng_pipeline::VIEW_CBV => RootKind::Constant,
                sxng_pipeline::VIEW_SRV => RootKind::Read,
                _ => RootKind::Write,
            };
            let module = stages.iter().find_map(|stage| match &stage.module {
                Some((register, code)) if *register == view.register && kind == RootKind::Read => {
                    Some(code.as_slice())
                }
                _ => None,
            });
            views.push(View {
                kind,
                register: view.register,
                module: module
                    .map(|code| upload::upload_data(device, code))
                    .transpose()?,
            });
        }
        Ok(Self {
            root,
            serialized,
            stages: stages
                .iter_mut()
                .map(|stage| StageBindings {
                    words: stage.interface.user_data.max(1) as usize,
                    bindings: std::mem::take(&mut stage.bindings),
                })
                .collect(),
            views,
        })
    }
}
