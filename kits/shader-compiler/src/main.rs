mod assembler;
mod cases;
mod gpu;
mod guest;
mod kernel;
mod validator;

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use assembler::Assembler;
use gpu::{Adapter, Device, Dispatch, Draw, Frame};

use validator::Validator;

pub struct Lab {
    pub assembler: Assembler,
    validator: Validator,
    device: Option<Device>,
    dump: Option<PathBuf>,
    shaders: usize,
    executions: usize,
}

impl Lab {
    pub fn check(&mut self, name: &str, shader: &[u8]) -> Result<()> {
        if let Some(directory) = &self.dump {
            let path = directory.join(format!("{name}.dxil"));
            std::fs::write(&path, shader).with_context(|| path.display().to_string())?;
        }
        self.shaders += 1;
        self.validator
            .check(shader)
            .with_context(|| format!("validate {name}"))
    }

    pub fn dispatch(&mut self, name: &str, dispatch: &Dispatch) -> Result<Option<Vec<u32>>> {
        self.check(name, dispatch.shader)?;
        let Some(device) = &mut self.device else {
            return Ok(None);
        };
        self.executions += 1;
        device
            .dispatch(dispatch)
            .with_context(|| format!("dispatch {name}"))
            .map(Some)
    }

    pub fn draw(&mut self, name: &str, draw: &Draw) -> Result<Option<Frame>> {
        self.check(&format!("{name}-vertex"), draw.vertex)?;
        self.check(&format!("{name}-pixel"), draw.pixel)?;
        let Some(device) = &mut self.device else {
            return Ok(None);
        };
        self.executions += 1;
        device
            .draw(draw)
            .with_context(|| format!("draw {name}"))
            .map(Some)
    }

    pub fn on_hardware(&mut self, run: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        self.when(|device| matches!(device.adapter, Adapter::Hardware), run)
    }

    pub fn with_lanes<T>(
        &mut self,
        lanes: u32,
        run: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        self.when(
            |device| {
                let [minimum, maximum] = device.capabilities.lanes;
                (minimum..=maximum).contains(&lanes)
            },
            run,
        )
    }

    fn when<T>(
        &mut self,
        supported: impl FnOnce(&Device) -> bool,
        run: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let device = self.device.take_if(|device| !supported(device));
        let outcome = run(self);
        self.device = self.device.take().or(device);
        outcome
    }

    pub fn supports_native_half(&self) -> bool {
        self.device
            .as_ref()
            .is_none_or(|device| device.capabilities.native_half)
    }

    pub fn supports_wide_integers(&self) -> bool {
        self.device
            .as_ref()
            .is_none_or(|device| device.capabilities.wide_integers)
    }

    pub fn supports_doubles(&self) -> bool {
        self.device
            .as_ref()
            .is_none_or(|device| device.capabilities.doubles)
    }
}

fn main() -> Result<()> {
    let mut adapter = Some(Adapter::Hardware);
    let mut tools = None;
    let mut dump = None;
    let mut rustc = PathBuf::from("rustc");
    let mut filter = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--warp") => adapter = Some(Adapter::Warp),
            Some("--validate-only") => adapter = None,
            Some("--tools") => tools = arguments.next().map(PathBuf::from),
            Some("--rustc") => {
                rustc = arguments.next().context("--rustc <path>")?.into();
            }
            Some("--dump") => dump = arguments.next().map(PathBuf::from),
            Some("--case") => filter = arguments.next(),
            _ => bail!("unknown argument {}", argument.display()),
        }
    }
    let tools =
        tools.context("--tools <directory with dxcompiler.dll and dxil.dll> is required")?;
    let device = adapter.map(Device::open).transpose()?;
    match &device {
        Some(device) => println!("adapter: {} ({})", device.name, device.capabilities),
        None => println!("adapter: none"),
    }
    let mut lab = Lab {
        assembler: Assembler::new(rustc),
        validator: Validator::open(&tools)?,
        device,
        dump,
        shaders: 0,
        executions: 0,
    };
    let mut failures = 0;
    for (name, run) in cases::ALL {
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
    println!(
        "{} shaders validated, {} executions, {failures} failed cases",
        lab.shaders, lab.executions
    );
    if failures > 0 {
        bail!("{failures} failed cases");
    }
    Ok(())
}
