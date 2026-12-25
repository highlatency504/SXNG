mod assembly;
mod encodings;
mod random;

use encodings::{FORMATS, assembles, canonical, encode, long_codes, scalar_reads};
use random::Random;
use shader_ir::isa::opcodes;
use shader_ir::{Container, Encoding, Instruction, Opcode, Pipeline, Program, Signature, WaveSize};
use std::error::Error;

const END: [u8; 4] = 0xbf81_0000_u32.to_le_bytes();
const ATTEMPTS: u32 = 960;

fn single(words: &[u32], wave: WaveSize) -> Result<Instruction, String> {
    let mut last = String::new();
    for size in 1..=words.len() {
        let mut code: Vec<u8> = words[..size]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        for _ in 0..12 {
            code.extend(END);
        }
        match Program::decode(&code, wave) {
            Ok(program) if usize::from(program.instructions()[0].size) == size * 4 => {
                return Ok(program.instructions()[0]);
            }
            Ok(_) => {}
            Err(error) => last = error.to_string(),
        }
    }
    Err(last)
}

fn codes(format: Encoding) -> Vec<(Opcode, u32)> {
    match format {
        Encoding::Vop3 => long_codes().collect(),
        Encoding::Exp => vec![(shader_ir::isa::EXPORT, 0)],
        _ => opcodes(format)
            .map(|opcode| (opcode, u32::from(opcode.code)))
            .collect(),
    }
}

fn sweep(wave: WaveSize) {
    let mut random = Random::new(0x9e37_79b9_7f4a_7c15);
    for format in FORMATS {
        let wanted = match format {
            Encoding::Exp | Encoding::Mimg => 24,
            _ => 12,
        };
        for (opcode, code) in codes(format) {
            let mut found = 0;
            let mut last = String::new();
            for variant in 0..ATTEMPTS {
                let words = encode(format, code, variant, &mut random);
                let instruction = match single(&words, wave) {
                    Ok(instruction) => instruction,
                    Err(error) => {
                        last = error;
                        continue;
                    }
                };
                if format == Encoding::Vop3 && scalar_reads(&instruction) > 2
                    || !assembles(&instruction)
                {
                    continue;
                }
                let mut words = words[..usize::from(instruction.size) / 4].to_vec();
                canonical(format, &mut words, &instruction);
                let words: Vec<_> = words.iter().map(|word| format!("{word:08x}")).collect();
                println!(
                    "{format:?}\t{}\t{}\t{}",
                    opcode.name(),
                    words.join(" "),
                    assembly::text(&instruction)
                );
                found += 1;
                if found == wanted {
                    break;
                }
            }
            if found == 0 {
                println!("{format:?}\t{}\t\t{last}", opcode.name());
            }
        }
    }
}

fn names() {
    for format in FORMATS {
        for opcode in opcodes(format) {
            println!("{format:?}\t{}\t{}", opcode.code, opcode.name());
        }
    }
}

fn inspect(path: &str) -> Result<(), Box<dyn Error>> {
    let data = std::fs::read(path)?;
    let container = Container::parse(&data)?;
    let part = container.require(shader_ir::FourCc::PIPELINE_STATE)?;
    let pipeline = Pipeline::parse(&part)?;
    println!("stage {:?}", pipeline.stage.ok_or("missing stage")?);
    println!("state {:?}", pipeline.state);
    println!("entry {:?}", pipeline.entry);
    println!("group {:?}", pipeline.thread_group);
    println!(
        "lanes {:?} {:?}",
        pipeline.minimum_lanes, pipeline.maximum_lanes
    );
    for binding in &pipeline.bindings {
        println!(
            "binding {:?} {:?} space{} {}..={}",
            binding.class, binding.shape, binding.space, binding.first, binding.last
        );
    }
    let groups = [&pipeline.inputs, &pipeline.outputs, &pipeline.patch];
    for (group, elements) in ["input", "output", "patch"].into_iter().zip(groups) {
        for element in elements {
            println!(
                "{group} {:?} {:?} {:?} {:?} {}x{}",
                element.name,
                element.semantic,
                element.indices,
                element.location,
                element.rows,
                element.columns
            );
        }
    }
    for name in [
        shader_ir::FourCc::INPUT_SIGNATURE,
        shader_ir::FourCc::OUTPUT_SIGNATURE,
        shader_ir::FourCc::PATCH_SIGNATURE,
    ] {
        let Some(part) = container.find(name)? else {
            continue;
        };
        for element in Signature::parse(&part)?.elements() {
            println!(
                "{name} {}{} {:?} {:?} register {:?} mask {:x}",
                element.name,
                element.index,
                element.system_value,
                element.component_type,
                element.register,
                element.mask
            );
        }
    }
    let bytecode = container.bytecode()?.ok_or("missing bytecode")?;
    println!(
        "bytecode {:?} {:?} {:02x?}",
        bytecode.stage,
        bytecode.model,
        &bytecode.data[..4]
    );
    println!("features {:?}", container.features()?);
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["sweep", "32"] => sweep(WaveSize::Wave32),
        ["sweep", "64"] => sweep(WaveSize::Wave64),
        ["names"] => names(),
        ["inspect", path] => inspect(path)?,
        _ => return Err("usage: tool sweep 32|64 | names | inspect FILE".into()),
    }
    Ok(())
}
