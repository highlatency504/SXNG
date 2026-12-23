mod graphics_memory;
mod host;
mod shader;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use host::{Adapter, Session};

const WORDS: usize = 1 << 20;
const WARMUP: u32 = 10;
const SAMPLES: u32 = 100;

fn fill(input: &mut [u32], seed: u32) {
    for (j, word) in input.iter_mut().enumerate() {
        *word = (j as u32).wrapping_mul(0x9e37_79b9) ^ seed;
    }
}

fn verify(expected: &[u32], output: &[u32]) -> Result<()> {
    ensure!(output.len() == expected.len(), "readback length mismatch");
    if let Some(j) = output.iter().zip(expected).position(|(a, b)| a != b) {
        bail!(
            "word {j}: expected {:#010x}, got {:#010x}",
            expected[j],
            output[j]
        );
    }
    Ok(())
}

fn benchmark(adapter: Adapter) -> Result<()> {
    let mut gpu = Session::open(adapter, WORDS)?;
    let mut input = vec![0; WORDS];
    let mut output = vec![0; WORDS];
    let mut times = Vec::with_capacity(SAMPLES as usize);
    let mut completed = 0;
    for i in 0..WARMUP + SAMPLES {
        fill(&mut input, i);
        let sample = gpu
            .copy(&input, &mut output)
            .with_context(|| format!("copy {i}"))?;
        completed = sample.completed;
        ensure!(
            completed == u64::from(i + 1),
            "stale fence {completed} at copy {i}"
        );
        verify(&input, &output).with_context(|| format!("copy {i}"))?;
        if i >= WARMUP {
            times.push(sample.elapsed);
        }
    }
    let sum: u64 = output.into_iter().map(u64::from).sum();
    times.sort_unstable();
    let percentile = |p: usize| -> Duration { times[(p * times.len()).div_ceil(100) - 1] };
    let us = |p| percentile(p).as_secs_f64() * 1e6;
    println!(
        "COPY4M adapter=\"{}\" warmup={WARMUP} n={SAMPLES} bytes={} fence={completed} sum={sum} p50_us={:.3} p95_us={:.3} p99_us={:.3}",
        gpu.adapter_name(),
        size_of_val(input.as_slice()),
        us(50),
        us(95),
        us(99)
    );
    Ok(())
}

fn main() -> Result<()> {
    let mut adapter = Adapter::Hardware;
    let mut copy_only = false;
    let mut graphics_memory = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--copy" => copy_only = true,
            "--warp" => adapter = Adapter::Warp,
            "--graphics-memory" => {
                graphics_memory = Some(PathBuf::from(
                    args.next().context("missing adapter directory")?,
                ));
            }
            _ => bail!("usage: sxng-d3d12-lab [--warp] [--copy] [--graphics-memory directory]"),
        }
    }
    if let Some(directory) = graphics_memory {
        return graphics_memory::validate(adapter, &directory);
    }
    benchmark(adapter)?;
    if !copy_only {
        validate(adapter)?;
    }
    Ok(())
}

fn validate(adapter: Adapter) -> Result<()> {
    let mut gpu = Session::open(adapter, 4096)?;
    gpu.probe_timeout()?;
    let mut output = vec![0; 4096];
    let mut input = vec![0; output.len()];
    ensure!(gpu.copy(&[], &mut []).is_err(), "empty copy accepted");
    ensure!(
        gpu.copy(&input[1..], &mut output).is_err(),
        "mismatched copy accepted"
    );
    ensure!(
        gpu.copy(&vec![0; 4097], &mut vec![0; 4097]).is_err(),
        "oversized copy accepted"
    );
    fill(&mut input, 777);
    let sample = gpu.copy(&input, &mut output)?;
    ensure!(sample.completed == 1, "new session fence");
    verify(&input, &output)?;
    println!(
        "LIFETIME adapter=\"{}\" timeout=pass invalid=3 retry=pass reopened_fence=1",
        gpu.adapter_name()
    );
    let kernel = shader::Kernel::compile()?;
    ensure!(
        gpu.dispatch(&kernel, &input[1..], &mut output[1..])
            .is_err(),
        "partial group accepted"
    );
    let sample = gpu.dispatch(&kernel, &input, &mut output)?;
    ensure!(sample.completed == 2, "compute fence");
    for (j, word) in input.iter_mut().enumerate() {
        *word = (*word ^ 0xa53c_8127)
            .wrapping_mul(17)
            .wrapping_add(j as u32);
    }
    verify(&input, &output)?;
    let sum: u64 = output.into_iter().map(u64::from).sum();
    println!(
        "DISPATCH adapter=\"{}\" cs=5.1 groups=64 words=4096 sum={sum} fence=2 partial_group=rejected",
        gpu.adapter_name()
    );
    Ok(())
}
