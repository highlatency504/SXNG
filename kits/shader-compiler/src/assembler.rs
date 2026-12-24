use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, ensure};
use shader_ir::{Program, WaveSize};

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
