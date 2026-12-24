use anyhow::{Context, Result, ensure};
use guest_shader::native::{ParameterKind, ResourceClass};
use guest_shader::{
    Error, ErrorKind, HardwareStage, Linkage, Location, NativeProgram, Source, link, programs,
};
use shader_compiler::shader::Stage;
use shader_ir::{Container, FourCc, Program, WaveSize};
use shader_translator::environment::{Region, ScalarInput, VectorInput};

use crate::Lab;
use crate::compute::{container, tables};
use crate::draw;
use crate::fixture::{self, put};
use crate::host::{self, component};
use crate::native::{self, Native, Resource, State};

const MUTATIONS: u32 = 6000;

type Change = fn(&mut Native);

fn load(data: &[u8]) -> Result<Vec<(NativeProgram, Linkage)>, Error> {
    let container = Container::parse(data)?;
    programs(&container)?
        .into_iter()
        .map(|native| {
            let linkage = link(&container, &native, &component)?;
            Ok((native, linkage))
        })
        .collect()
}

fn compute_faults() -> Vec<(&'static str, Change, ErrorKind)> {
    vec![
        (
            "merged stage",
            |native| {
                native.slot = native::MESH;
                native.state = State::Merged;
            },
            ErrorKind::UnsupportedStage,
        ),
        (
            "static sampler",
            |native| {
                native.parameters[5].kind = native::STATIC_SAMPLER;
                native.parameters[5].words = 1;
            },
            ErrorKind::UnsupportedParameter(ParameterKind::StaticSampler),
        ),
        (
            "parameter kind",
            |native| native.parameters[0].kind = 2,
            ErrorKind::InvalidEnumeration(2),
        ),
        (
            "resource class",
            |native| native.resources[0].class = 9,
            ErrorKind::InvalidEnumeration(9),
        ),
        (
            "user data range",
            |native| native.parameters[0].first = 62,
            ErrorKind::UnresolvedParameter { word: 62 },
        ),
        (
            "short pointer",
            |native| native.parameters[1].words = 1,
            ErrorKind::UnresolvedParameter { word: 4 },
        ),
        (
            "constant offset",
            |native| native.parameters[0].offset = 4,
            ErrorKind::UnresolvedParameter { word: 0 },
        ),
        (
            "mixed table",
            |native| native.resources[4].class = native::SAMPLER,
            ErrorKind::UnresolvedResource { register: 10 },
        ),
        (
            "undeclared resource",
            |native| native.resources[5].register = 90,
            ErrorKind::UnresolvedResource { register: 90 },
        ),
        (
            "unaligned descriptor",
            |native| native.resources[4].offset = 36,
            ErrorKind::UnresolvedResource { register: 11 },
        ),
        (
            "structured view without stride",
            |native| native.resources[3].stride = 0,
            ErrorKind::UnresolvedResource { register: 10 },
        ),
        (
            "conflicting root view",
            |native| {
                let resource = native.resources[1];
                native.resources.push(Resource {
                    class: native::WRITE,
                    ..resource
                });
            },
            ErrorKind::UnresolvedResource { register: 2 },
        ),
        (
            "scratch memory",
            |native| {
                native.state = State::Compute {
                    resources: 13 << 1 | 1,
                    group: [8, 2, 1],
                }
            },
            ErrorKind::UnsupportedSystemRegister,
        ),
        (
            "user register count",
            |native| {
                native.state = State::Compute {
                    resources: 12 << 1,
                    group: [8, 2, 1],
                }
            },
            ErrorKind::InvalidCount(12),
        ),
        (
            "thread group",
            |native| {
                native.state = State::Compute {
                    resources: 13 << 1,
                    group: [4, 2, 1],
                }
            },
            ErrorKind::InvalidCount(4),
        ),
    ]
}

fn expect(name: &str, data: &[u8], kind: ErrorKind) -> Result<()> {
    match load(data) {
        Err(error) if error.kind == kind => Ok(()),
        other => anyhow::bail!("{name}: {:?}, expected {kind:?}", other.map(|_| "accepted")),
    }
}

fn bytecode(data: &[u8]) -> Result<usize> {
    let container = Container::parse(data)?;
    Ok(container.require(FourCc::BYTECODE)?.offset)
}

fn container_faults(native: &Native) -> Result<()> {
    let good = container(std::slice::from_ref(native), [8, 2, 1]);
    let part = bytecode(&good)?;
    let block = part + 0x24 + 24 + 20;
    let changed = |at: usize, value: u32| {
        let mut data = good.clone();
        put(&mut data, at, value);
        data
    };
    let magic = u32::from_le_bytes(*b"none");
    let cases = [
        (
            "index",
            changed(part + 0x18, magic),
            ErrorKind::MissingIndex,
        ),
        (
            "index count",
            changed(part + 0x1c, 65),
            ErrorKind::InvalidCount(65),
        ),
        (
            "entry kind",
            changed(part + 0x30, 8),
            ErrorKind::MissingProgram,
        ),
        (
            "block magic",
            changed(block, magic),
            ErrorKind::InvalidMagic(magic),
        ),
        (
            "block version",
            changed(block + 4, 4),
            ErrorKind::UnsupportedVersion(4),
        ),
        (
            "unpacked limit",
            changed(block + 16, 17 << 20),
            ErrorKind::InvalidSize(17 << 20),
        ),
        (
            "compressed data",
            changed(block + 28, u32::MAX),
            ErrorKind::InvalidCompression,
        ),
    ];
    for (name, data, kind) in cases {
        expect(name, &data, kind)?;
    }
    let empty = container(&[], [8, 2, 1]);
    expect("no program", &empty, ErrorKind::MissingProgram)
}

fn wrap(payload: &[u8], template: &[u8]) -> Result<Vec<u8>> {
    let source = Container::parse(template)?;
    let mut parts = Vec::new();
    for name in [
        FourCc::INPUT_SIGNATURE,
        FourCc::OUTPUT_SIGNATURE,
        FourCc::PIPELINE_STATE,
    ] {
        parts.push((name, source.require(name)?.data.to_vec()));
    }
    let block = native::block(payload);
    parts.push((FourCc::BYTECODE, native::part(&[(0x0d, block)])));
    Ok(fixture::container(&parts))
}

fn payload(data: &[u8]) -> Result<Vec<u8>> {
    let container = Container::parse(data)?;
    let part = container.require(FourCc::BYTECODE)?.data;
    let word = |at: usize| -> Result<usize> {
        let bytes = part.get(at..at + 4).context("short part")?;
        Ok(u32::from_le_bytes(bytes.try_into()?) as usize)
    };
    for entry in 0..word(0x1c)? {
        let at = 0x24 + entry * 12;
        if word(at)? == 0x0d {
            let start = word(at + 4)?;
            let block = &part[start..start + word(at + 8)?];
            let plain = miniz_oxide::inflate::decompress_to_vec_zlib(&block[24..])
                .map_err(|error| anyhow::anyhow!("{error}"))?;
            return Ok(plain[16..].to_vec());
        }
    }
    anyhow::bail!("no native entry")
}

fn mutations(containers: &[Vec<u8>]) -> Result<[u32; 3]> {
    let mut seed = 0x2545_f491_u32;
    let mut random = |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize % limit
    };
    let mut counts = [0; 3];
    for data in containers {
        let original = payload(data)?;
        for round in 0..MUTATIONS / containers.len() as u32 {
            let mut changed = original.clone();
            if round % 8 == 0 {
                changed.truncate(random(original.len()));
            } else {
                for _ in 0..1 + random(3) {
                    let at = random(changed.len());
                    changed[at] = if random(2) == 0 {
                        random(256) as u8
                    } else {
                        changed[at] ^ 1 << random(8)
                    };
                }
            }
            let Ok(loaded) = load(&wrap(&changed, data)?) else {
                counts[0] += 1;
                continue;
            };
            for (native, linkage) in loaded {
                let translated = Program::decode(&native.code, native.wave).is_ok_and(|program| {
                    shader_translator::translate(&program, &linkage.environment).is_ok()
                });
                counts[1 + usize::from(translated)] += 1;
            }
        }
    }
    Ok(counts)
}

fn layout(native: &Native) -> Result<()> {
    let data = container(std::slice::from_ref(native), [8, 2, 1]);
    let loaded = load(&data)?;
    let [(program, linkage)] = loaded.as_slice() else {
        anyhow::bail!("{} programs", loaded.len());
    };
    let environment = &linkage.environment;
    ensure!(program.stage == HardwareStage::Compute && program.wave == WaveSize::Wave32);
    ensure!(program.code == native.code && program.vector_registers == 64);
    ensure!(program.resources[0].class == ResourceClass::Constant);
    ensure!(
        environment.stage
            == Stage::Compute {
                thread_group: [8, 2, 1]
            }
    );
    ensure!(environment.vectors.len() == 2 && environment.shared_bytes == 0);
    ensure!(environment.scalars.len() == 16);
    ensure!(environment.scalars[3].is_none());
    ensure!(environment.scalars[15] == Some(ScalarInput::Unavailable));
    let sources: Vec<Source> = linkage
        .bindings
        .iter()
        .map(|binding| binding.source)
        .collect();
    ensure!(sources[0] == Source::Constants && sources[4] == Source::Table { offset: 0 });
    ensure!(
        sources[6] == Source::Table { offset: 12 * 32 },
        "{sources:?}"
    );
    let Region::Resources(ranges) = &environment.regions[4] else {
        anyhow::bail!("resource table {:?}", environment.regions);
    };
    let firsts: Vec<u32> = ranges.iter().map(|range| range.first).collect();
    ensure!(firsts == [0, 1, 2, 3, 4], "ranges {firsts:?}");
    ensure!(load(&data)? == loaded, "linkage is not deterministic");
    Ok(())
}

fn rejected(lab: &mut Lab, native: &Native) -> Result<()> {
    let group = "v_mov_b32 v4, s15\nglobal_store_dword v0, v4, s[8:9]";
    let heap = "s_mov_b32 s20, s10
        s_mov_b32 s21, 0
        s_load_dwordx4 s[24:27], s[20:21], 0x40
        buffer_load_dword v4, v0, s[24:27], 0 offen
        global_store_dword v0, v4, s[8:9]";
    let codes = lab.assembler.encode(&[group, heap], WaveSize::Wave32)?;
    let mut indexed = native.clone();
    indexed.parameters[4].kind = native::RESOURCE_HEAP;
    indexed.resources.retain(|resource| resource.first != 10);
    let cases = [
        (native, &codes[0], "UnresolvedRegister"),
        (&indexed, &codes[1], "UnresolvedDescriptor"),
    ];
    for (native, code, want) in cases {
        let native = Native {
            code: code.clone(),
            ..native.clone()
        };
        let error = host::translate(&container(&[native], [8, 2, 1]))
            .err()
            .with_context(|| format!("{want} was accepted"))?;
        ensure!(format!("{error:#}").contains(want), "{want}: {error:#}");
    }
    Ok(())
}

fn shared(native: &Native) -> Result<()> {
    let native = Native {
        state: State::Compute {
            resources: 13 << 1 | 3 << 15,
            group: [8, 2, 1],
        },
        ..native.clone()
    };
    let loaded = load(&container(&[native], [8, 2, 1]))?;
    let environment = &loaded[0].1.environment;
    ensure!(environment.shared_bytes == 1536 && environment.vectors.len() == 1);
    Ok(())
}

pub fn run(lab: &mut Lab) -> Result<()> {
    let code = lab
        .assembler
        .encode(&["s_nop 0"], WaveSize::Wave32)?
        .remove(0);
    let native = tables(code, true);
    layout(&native)?;
    rejected(lab, &native)?;
    shared(&native)?;
    for (name, change, kind) in compute_faults() {
        let mut native = native.clone();
        change(&mut native);
        expect(name, &container(&[native], [8, 2, 1]), kind)?;
    }
    let mut overlapping = native.clone();
    overlapping.parameters[1].first = 2;
    match load(&container(&[overlapping], [8, 2, 1])) {
        Err(Error {
            kind: ErrorKind::ConflictingParameters { first, second },
            location: Location::Stage(HardwareStage::Compute),
            ..
        }) => ensure!(first.index == 0 && second.index == 1),
        other => anyhow::bail!("overlapping parameters: {:?}", other.map(|_| "accepted")),
    }
    container_faults(&native)?;

    let [vertex, pixel] = draw::stages(lab, WaveSize::Wave32)?;
    let loaded = load(&vertex)?;
    let vectors = &loaded[0].1.environment.vectors;
    ensure!(
        vectors[1..3] == [Some(VectorInput::Unavailable); 2] && vectors[6..8] == [None; 2],
        "vertex registers {vectors:?}"
    );
    let full = lab
        .assembler
        .encode(&[crate::compute::TABLES], WaveSize::Wave32)?;
    let compute = container(&[tables(full[0].clone(), true)], [8, 2, 1]);
    let counts = mutations(&[compute, vertex, pixel])?;
    println!(
        "mutations: {} rejected by the container, {} by translation, {} translated",
        counts[0], counts[1], counts[2]
    );
    ensure!(counts.iter().all(|&count| count > 0), "mutation coverage");
    Ok(())
}
