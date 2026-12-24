mod batch;
mod execute;
#[allow(dead_code)]
#[path = "../../raytracing/src/gpu.rs"]
mod gpu;
mod layout;
mod malformed;
mod memory;
mod oracle;
mod ranges;
mod raw;
mod sizes;

use anyhow::{Context, Result, bail, ensure};
use sxng_raytracing::{
    capability::{Feature, Tier},
    host,
};

fn main() -> Result<()> {
    let mut warp = false;
    let mut probe = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--warp" => warp = true,
            "--probe" => probe = Some(arguments.next().context("probe path")?),
            _ => bail!("unknown argument {argument}"),
        }
    }
    let code = std::fs::read(probe.context("missing --probe")?).context("probe shader")?;

    let mut failures = 0;
    let mut report = |name: &str, result: Result<String>| match result {
        Ok(detail) => println!("{name}: pass, {detail}"),
        Err(error) => {
            failures += 1;
            println!("{name}: FAIL, {error:#}");
        }
    };
    report("A01 input layout", layout::run());
    report("A02 generated inputs", malformed::run());
    report("A03 address ranges", ranges::run());
    report("A04 batches", batch::run());

    let mut gpu = gpu::Gpu::open(warp)?;
    let support = host::support(&gpu.device);
    println!("adapter: {}, tier {:?}", gpu.name, support.tier);
    if support.tier == Tier::None {
        println!("A05 sizes: skipped, no acceleration structures");
    } else {
        report("A05 sizes", sizes::run(&gpu, &support));
    }
    if support.allows(Feature::InlineQueries) {
        report("A06 execution", execute::run(&mut gpu, &support, &code));
    } else {
        println!("A06 execution: skipped, no inline ray queries");
    }
    ensure!(failures == 0, "{failures} cases failed");
    Ok(())
}
