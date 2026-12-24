use crate::{
    gpu::Gpu,
    oracle,
    raw::{self, Inputs, TriangleFields},
};
use anyhow::{Result, ensure};
use sxng_raytracing::{
    Error,
    build::{Build, flags},
    capability::{Prebuild, Support, Tier},
    host,
};
use windows::Win32::Graphics::Direct3D12::*;

const USED: u64 = 0x7_0000;

fn mesh(indexed: bool, triangles: u32, transform: u64, address: u64) -> [u8; raw::GEOMETRY_SIZE] {
    raw::triangles(TriangleFields {
        flags: 1,
        transform,
        index_format: if indexed { 57 } else { 0 },
        vertex_format: 6,
        index_count: if indexed { triangles * 3 } else { 0 },
        vertex_count: triangles * 3,
        indices: if indexed { address } else { 0 },
        vertices: address,
        stride: 12,
    })
}

fn top(count: u32, address: u64) -> Result<Build, Error> {
    Inputs {
        kind: raw::TOP,
        flags: 0,
        count,
        layout: raw::ARRAY,
        descs: address,
    }
    .read()
}

fn direct(gpu: &Gpu, inputs: &Inputs) -> Prebuild {
    let bytes = inputs.bytes();
    let mut info = D3D12_RAYTRACING_ACCELERATION_STRUCTURE_PREBUILD_INFO::default();
    unsafe {
        let inputs = bytes
            .as_ptr()
            .cast::<D3D12_BUILD_RAYTRACING_ACCELERATION_STRUCTURE_INPUTS>()
            .read_unaligned();
        gpu.device
            .GetRaytracingAccelerationStructurePrebuildInfo(&inputs, &mut info);
    }
    Prebuild {
        result: info.ResultDataMaxSizeInBytes,
        scratch: info.ScratchDataSizeInBytes,
        update_scratch: info.UpdateScratchDataSizeInBytes,
    }
}

pub fn run(gpu: &Gpu, support: &Support) -> Result<String> {
    let sizes = |build: &Build| host::prebuild(&gpu.device, support, build);
    let mut compared = 0;
    for indexed in [false, true] {
        for transform in [0, USED] {
            for build_flags in [0, 1, 2, 3, 4, 8, 0x10] {
                let desc = mesh(indexed, 40, transform, USED);
                let aligned = raw::words(&desc);
                let raw = Inputs {
                    kind: raw::BOTTOM,
                    flags: build_flags,
                    count: 1,
                    layout: raw::ARRAY,
                    descs: aligned.as_ptr() as u64,
                };
                let known = sizes(&raw.read()?)?;
                ensure!(
                    known == direct(gpu, &raw),
                    "sizes differ from the host: {known:?}"
                );
                ensure!(
                    known.result > 0 && known.scratch > 0,
                    "empty sizes {known:?}"
                );
                ensure!(
                    known.update_scratch == 0 || build_flags & flags::ALLOW_UPDATE != 0,
                    "update scratch with flags {build_flags:#x}: {known:?}"
                );
                for unknown in [0, 1, 0x7001] {
                    let pending = mesh(
                        indexed,
                        40,
                        if transform == 0 { 0 } else { 0x7001 },
                        unknown,
                    );
                    let found = sizes(&raw::bottom(&[pending], build_flags)?);
                    ensure!(
                        found == Ok(known),
                        "sizes with the undecided address {unknown:#x}: {found:?} instead of {known:?}"
                    );
                }
                compared += 1;
            }
        }
    }

    let instances = sizes(&top(100, USED)?)?;
    ensure!(
        instances.result > 0 && instances.scratch > 0,
        "top-level sizes"
    );
    for unknown in [0, 1, 0x7008] {
        let found = sizes(&top(100, unknown)?);
        ensure!(
            found == Ok(instances),
            "top-level sizes with the undecided address {unknown:#x}: {found:?}"
        );
    }
    let boxes = |count, address| raw::bottom(&[raw::boxes(0, count, address, 24)], 0);
    let bounds = sizes(&boxes(100, USED)?)?;
    ensure!(
        sizes(&boxes(100, 0)?) == Ok(bounds),
        "box sizes with an undecided address"
    );

    let mut previous = [Prebuild::NONE; 3];
    let counts = [0, 1, 2, 7, 64, 1000, 5000];
    for count in counts {
        let current = [
            sizes(&raw::bottom(&[mesh(false, count, 0, USED)], 1)?)?,
            sizes(&top(count, USED)?)?,
            sizes(&boxes(count as u64, USED)?)?,
        ];
        for (before, now) in previous.iter().zip(&current) {
            ensure!(
                before.result <= now.result
                    && before.scratch <= now.scratch
                    && before.update_scratch <= now.update_scratch,
                "{count} elements need less than a smaller build: {before:?} and {now:?}"
            );
        }
        previous = current;
    }

    let mut refused = 0;
    for build in [
        raw::bottom(&[mesh(false, 1, 0, USED)], 0xc)?,
        raw::bottom(&[mesh(false, 1, 0, USED)], 0x40)?,
        raw::bottom(&[mesh(false, 1, 0, USED), raw::boxes(0, 1, USED, 24)], 0)?,
        raw::bottom(&[raw::boxes(0, (1 << 29) + 1, USED, 24)], 0)?,
        raw::bottom(&[raw::boxes(0, 1, USED, 20)], 0)?,
        top((1 << 24) + 1, USED)?,
    ] {
        let found = sizes(&build);
        let broken = oracle::broken_rules(&build, true, false);
        ensure!(
            matches!(&found, Err(error) if oracle::class(error).is_some_and(|class| broken.contains(&class))),
            "sizes of a malformed build: {found:?}, broken rules {broken:?}"
        );
        refused += 1;
    }
    let none = Support { tier: Tier::None };
    ensure!(
        host::prebuild(&gpu.device, &none, &top(1, 0)?) == Ok(Prebuild::NONE),
        "sizes without ray tracing"
    );
    Ok(format!(
        "{compared} configurations match the host with known, null and unaligned addresses; sizes grow over {} counts; {refused} malformed builds refused",
        counts.len()
    ))
}
