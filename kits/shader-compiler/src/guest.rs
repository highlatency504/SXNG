use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};
use shader_compiler::Options;
use shader_compiler::shader::{Axis, Component, Stage};
use shader_ir::{Program, WaveSize};
use shader_translator::environment::{
    DescriptorRange, Region, RootKind, ScalarInput, VectorInput, View,
};
use shader_translator::{Environment, Interface, Translation};

use crate::gpu::{
    CONSTANT_INPUT, RAW_INPUT, RAW_OUTPUT, STRIDE, STRUCTURED_INPUT, STRUCTURED_OUTPUT,
};

const MARK: u32 = 0xdead_beef;
const TARGET: &str = "amdgcn-amd-amdhsa";
const PROCESSOR: &str = "gfx1030";
const SECTION: &[u8] = b".text.shader\0";
const PRELUDE: &str = r#"
#![feature(no_core, lang_items, rustc_attrs, asm_experimental_arch, intrinsics, abi_gpu_kernel)]
#![allow(internal_features, named_asm_labels)]
#![no_core]
#![no_std]
#![crate_type = "rlib"]
#[lang = "pointee_sized"] pub trait PointeeSized {}
#[lang = "meta_sized"] pub trait MetaSized: PointeeSized {}
#[lang = "sized"] pub trait Sized: MetaSized {}
#[lang = "copy"] pub trait Copy {}
#[rustc_builtin_macro] macro_rules! asm { () => {} }
#[unsafe(no_mangle)] #[unsafe(link_section = ".text.shader")]
"#;

pub struct Assembler {
    rustc: PathBuf,
    count: u32,
}

impl Assembler {
    pub const fn new(rustc: PathBuf) -> Self {
        Self { rustc, count: 0 }
    }

    pub fn assemble<T: AsRef<str>>(
        &mut self,
        sources: &[T],
        wave: WaveSize,
    ) -> Result<Vec<Program>> {
        self.encode(sources, wave)?
            .iter()
            .zip(sources)
            .map(|(code, source)| {
                Program::decode(code, wave).with_context(|| format!("decode {}", source.as_ref()))
            })
            .collect()
    }

    pub fn encode<T: AsRef<str>>(&mut self, sources: &[T], wave: WaveSize) -> Result<Vec<Vec<u8>>> {
        let mut text = String::from("s_code_end\n");
        for (index, source) in sources.iter().enumerate() {
            let source = spell(source.as_ref(), wave);
            text.push_str(&format!(".long {MARK:#x}, {index}\n{source}\ns_endpgm\n"));
        }
        text.push_str(&format!(".long {MARK:#x}, {}\n", sources.len()));
        self.count += 1;
        let directory =
            std::env::temp_dir().join(format!("sxng-guest-{}-{}", std::process::id(), self.count));
        std::fs::create_dir(&directory).context("assembler directory")?;
        let object = self.build(&directory, &text, wave);
        let _ = std::fs::remove_dir_all(&directory);
        let words = section(&object?).context("assembled section")?;
        let mut programs = Vec::with_capacity(sources.len());
        let mut start = None;
        for (at, pair) in words.windows(2).enumerate() {
            if pair != [MARK, programs.len() as u32 + u32::from(start.is_some())] {
                continue;
            }
            if let Some(start) = start.replace(at + 2) {
                programs.push(bytes(&words[start..at]));
            }
        }
        ensure!(programs.len() == sources.len(), "missing assembled program");
        Ok(programs)
    }

    fn build(&self, directory: &Path, text: &str, wave: WaveSize) -> Result<Vec<u8>> {
        let source = directory.join("guest.rs");
        let object = directory.join("guest.o");
        std::fs::write(
            &source,
            format!(
                "{PRELUDE}pub extern \"gpu-kernel\" fn shader() {{ unsafe {{ asm!(r#\"\n{text}\"#) }} }}\n"
            ),
        )?;
        let mut command = Command::new(&self.rustc);
        command
            .env("RUSTC_BOOTSTRAP", "1")
            .args(["--edition", "2024", "--emit", "obj", "--target", TARGET])
            .args(["-C", "panic=abort", "-C", "opt-level=1"])
            .arg("-C")
            .arg(format!("target-cpu={PROCESSOR}"));
        if wave == WaveSize::Wave64 {
            command.args(["-C", "target-feature=+wavefrontsize64,-wavefrontsize32"]);
        }
        let output = command
            .arg(&source)
            .arg("-o")
            .arg(&object)
            .output()
            .context("rustc")?;
        let message = String::from_utf8_lossy(&output.stderr);
        ensure!(
            output.status.success(),
            "assemble: {}",
            message.chars().take(4000).collect::<String>()
        );
        std::fs::read(&object).context("assembled object")
    }
}

pub fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn spell(source: &str, wave: WaveSize) -> String {
    let wide = wave == WaveSize::Wave64;
    let mut text = source
        .replace("$vcc", if wide { "vcc" } else { "vcc_lo" })
        .replace("$exec", if wide { "exec" } else { "exec_lo" })
        .replace("$b", if wide { "b64" } else { "b32" });
    while let Some(at) = text.find("$m") {
        let digits = text[at + 2..]
            .find(|character: char| !character.is_ascii_digit())
            .map_or(text.len(), |length| at + 2 + length);
        let first: u32 = text[at + 2..digits].parse().unwrap_or_default();
        let name = if wide {
            format!("s[{first}:{}]", first + 1)
        } else {
            format!("s{first}")
        };
        text.replace_range(at..digits, &name);
    }
    text
}

fn section(object: &[u8]) -> Option<Vec<u32>> {
    let bytes = |at: usize, count: usize| object.get(at..at + count);
    let short = |at| Some(u16::from_le_bytes(bytes(at, 2)?.try_into().ok()?) as usize);
    let word = |at| Some(u32::from_le_bytes(bytes(at, 4)?.try_into().ok()?) as usize);
    let long = |at| Some(u64::from_le_bytes(bytes(at, 8)?.try_into().ok()?) as usize);
    let (table, size, count, names) = (long(0x28)?, short(0x3a)?, short(0x3c)?, short(0x3e)?);
    let strings = long(table + names * size + 0x18)?;
    (0..count).find_map(|index| {
        let header = table + index * size;
        let name = bytes(strings + word(header)?, SECTION.len())?;
        if name != SECTION {
            return None;
        }
        let (start, length) = (long(header + 0x18)?, long(header + 0x20)?);
        let words = bytes(start, length)?.as_chunks::<4>().0;
        Some(words.iter().map(|&word| u32::from_le_bytes(word)).collect())
    })
}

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
