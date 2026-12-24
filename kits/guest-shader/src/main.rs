#[allow(dead_code)]
#[path = "../../pipeline/src/api.rs"]
mod api;
#[path = "../../shader-compiler/src/assembler.rs"]
mod assembler;
mod compute;
mod contract;
mod draw;
#[allow(dead_code)]
#[path = "../../shader-ir/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "../../pipeline/src/gpu.rs"]
mod gpu;
mod host;
mod inspect;
mod native;
#[allow(dead_code)]
#[path = "../../pipeline/src/stream.rs"]
mod stream;
#[path = "../../shader-compiler/src/validator.rs"]
mod validator;

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use api::Api;
use assembler::Assembler;
use gpu::Gpu;
use validator::Validator;

pub struct Lab {
    pub assembler: Assembler,
    pub validator: Validator,
    pub api: Api,
    pub gpu: Gpu,
}

type Case = fn(&mut Lab) -> Result<()>;

const CASES: [(&str, Case); 3] = [
    ("compute", compute::run),
    ("draw", draw::run),
    ("contract", contract::run),
];

fn main() -> Result<()> {
    let mut warp = false;
    let mut paths: [Option<PathBuf>; 4] = Default::default();
    let mut filter = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        let slot = match argument.to_str() {
            Some("--warp") => {
                warp = true;
                continue;
            }
            Some("--case") => {
                filter = arguments.next();
                continue;
            }
            Some("--bin") => 0,
            Some("--tools") => 1,
            Some("--rustc") => 2,
            Some("--inspect") => 3,
            _ => bail!("unknown argument {}", argument.display()),
        };
        paths[slot] = arguments.next().map(PathBuf::from);
    }
    let [bin, tools, rustc, containers] = paths;
    let validator = Validator::open(&tools.context("--tools <directory with dxil.dll>")?)?;
    if let Some(containers) = containers {
        return inspect::run(&containers, &validator);
    }
    let mut lab = Lab {
        assembler: Assembler::new(rustc.unwrap_or_else(|| "rustc".into())),
        validator,
        api: Api::load(&bin.context("--bin <directory with sxng_pipeline.dll>")?)?,
        gpu: Gpu::open(warp)?,
    };
    println!("adapter: {}", lab.gpu.name);
    let mut failures = 0;
    for (name, run) in CASES {
        if filter.as_ref().is_some_and(|filter| filter != name) {
            continue;
        }
        match run(&mut lab) {
            Ok(()) => println!("pass {name}"),
            Err(error) => {
                failures += 1;
                println!("FAIL {name}: {error:#}");
            }
        }
    }
    if failures > 0 {
        bail!("{failures} failed cases");
    }
    Ok(())
}
