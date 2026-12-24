use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use guest_shader::{link, programs};
use shader_compiler::Options;
use shader_ir::{Container, Program};

use crate::host::component;
use crate::validator::Validator;

fn outcomes(data: &[u8], validator: &Validator) -> Vec<String> {
    let container = match Container::parse(data) {
        Ok(container) => container,
        Err(error) => return vec![format!("container: {:?}", error.kind)],
    };
    let programs = match programs(&container) {
        Ok(programs) => programs,
        Err(error) => return vec![format!("programs: {:?}", error.kind)],
    };
    programs
        .iter()
        .map(|native| {
            let outcome = || -> Result<(), String> {
                let linkage = link(&container, native, &component)
                    .map_err(|error| format!("link: {:?}", error.kind))?;
                let program = Program::decode(&native.code, native.wave)
                    .map_err(|error| format!("decode: {:?}", error.kind))?;
                let translation = shader_translator::translate(&program, &linkage.environment)
                    .map_err(|error| format!("translate: {}", error.kind))?;
                let options = Options {
                    wave_size: translation.interface.wave_size,
                    ..Options::default()
                };
                let shader = shader_compiler::compile(&translation.shader, &options)
                    .map_err(|error| format!("compile: {:?}", error.kind))?;
                validator
                    .check(&shader)
                    .map_err(|error| format!("validate: {error:#}"))
            };
            let outcome = outcome().err().unwrap_or_else(|| "translated".into());
            format!("{:?} {outcome}", native.stage)
        })
        .collect()
}

pub fn run(directory: &Path, validator: &Validator) -> Result<()> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let entries = std::fs::read_dir(directory).with_context(|| directory.display().to_string())?;
    for entry in entries {
        let path = entry?.path();
        if path.is_file() {
            let data = std::fs::read(&path).with_context(|| path.display().to_string())?;
            for outcome in outcomes(&data, validator) {
                *counts.entry(outcome).or_default() += 1;
            }
        }
    }
    let mut counts: Vec<_> = counts.into_iter().collect();
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    for (outcome, count) in counts {
        println!("{count:6} {outcome}");
    }
    Ok(())
}
