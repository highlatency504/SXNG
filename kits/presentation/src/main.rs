mod api;
mod desktop;
mod gpu;

use std::{
    env,
    path::PathBuf,
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use windows::{
    Win32::{
        Graphics::{
            Direct3D12::{
                D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATES, ID3D12Resource,
            },
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT},
        },
        UI::WindowsAndMessaging::{SW_MINIMIZE, SW_RESTORE},
    },
    core::Interface,
};

use api::{
    Api, CLOSE_REQUESTED, Diagnostic, MINIMIZED, PHASE_CAPTURE, PHASE_CONFIG, PHASE_DEVICE,
    PHASE_SOURCE, PRESENTED, PresentRequest, PresentResult, Presenter, PresenterDesc, RESIZED,
    RESTORED, S_FALSE, S_OK, SKIPPED, Window, WindowDesc, WindowEvent,
};
use gpu::{Gpu, references};

const BGRA: u32 = 87;
const FOLLOW_SOURCE: u32 = 0;
const ALLOW_TEARING: u32 = 1;
const PREFER_TEARING: u32 = 2;
const SIZE_FROM_SOURCE: u32 = 4;
const CLEAR: [f32; 4] = [1.0, 0.0, 1.0, 1.0];
const CLEAR_BGRA: [u8; 4] = [255, 0, 255, 255];
const E_INVALIDARG: i32 = 0x8007_0057_u32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
const BUSY: i32 = 0x8007_00AA_u32 as i32;
const INSUFFICIENT_BUFFER: i32 = 0x8007_007A_u32 as i32;
const DEVICE_LOSS: [i32; 4] = [
    0x887A_0005_u32 as i32,
    0x887A_0006_u32 as i32,
    0x887A_0007_u32 as i32,
    0x887A_0020_u32 as i32,
];

struct Image {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Image {
    fn pattern(width: u32, height: u32, seed: u32) -> Self {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                pixels.extend_from_slice(&[
                    (x * 7 + seed) as u8,
                    (y * 13 + seed * 3) as u8,
                    ((x ^ y) + seed * 5) as u8,
                    255,
                ]);
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    fn upload(&self, gpu: &mut Gpu, state: D3D12_RESOURCE_STATES) -> Result<ID3D12Resource> {
        gpu.texture(
            self.width,
            self.height,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            4,
            &self.pixels,
            state,
        )
    }

    fn expected(&self, width: u32, height: u32, x: u32, y: u32) -> [u8; 4] {
        debug_assert!(x < width && y < height);
        if x < self.width && y < self.height {
            let at = ((y * self.width + x) * 4) as usize;
            self.pixels[at..at + 4].try_into().unwrap_or(CLEAR_BGRA)
        } else {
            CLEAR_BGRA
        }
    }

    fn verify(&self, actual: &[u8], width: u32, height: u32, channels: usize) -> Result<()> {
        ensure!(
            actual.len() >= (width * height * 4) as usize,
            "capture length {}",
            actual.len()
        );
        for y in 0..height {
            for x in 0..width {
                let at = ((y * width + x) * 4) as usize;
                let expected = self.expected(width, height, x, y);
                if actual[at..at + channels] != expected[..channels] {
                    bail!(
                        "pixel ({x},{y}) {:?} expected {:?}",
                        &actual[at..at + 4],
                        expected
                    );
                }
            }
        }
        Ok(())
    }
}

fn desc(buffer_count: u32, sync_interval: u32) -> PresenterDesc {
    PresenterDesc {
        version: 1,
        format: BGRA,
        buffer_count,
        sync_interval,
        flags: 0,
        clear: CLEAR,
    }
}

fn capture_buffer(width: u32, height: u32) -> Vec<u8> {
    vec![0; (width * height * 4) as usize]
}

fn presenter<'a>(
    api: &'a Api,
    window: &Window,
    gpu: &Gpu,
    desc: &PresenterDesc,
) -> Result<Presenter<'a>> {
    let (code, presenter, diagnostic) = api.create_presenter(window, &gpu.base(), &gpu.queue, desc);
    match presenter {
        Some(presenter) if code == S_OK => Ok(presenter),
        _ => bail!("presenter create {code:#010x} {diagnostic:?}"),
    }
}

fn present_checked(
    presenter: &Presenter,
    source: &ID3D12Resource,
    state: D3D12_RESOURCE_STATES,
    image: &Image,
    width: u32,
    height: u32,
) -> Result<PresentResult> {
    let mut capture = capture_buffer(width, height);
    let (code, result) = presenter.present(source, state, Some(&mut capture));
    ensure!(
        code == S_OK && result.status == PRESENTED,
        "present {code:#010x} {result:?} {:?}",
        presenter.diagnostic()
    );
    ensure!(
        (result.width, result.height) == (width, height),
        "backbuffer {}x{}",
        result.width,
        result.height
    );
    ensure!(
        result.capture_pitch == width * 4,
        "pitch {}",
        result.capture_pitch
    );
    ensure!(
        (result.copied_width, result.copied_height)
            == (image.width.min(width), image.height.min(height)),
        "copied {}x{}",
        result.copied_width,
        result.copied_height
    );
    image.verify(&capture, width, height, 4)?;
    Ok(result)
}

fn wait_event(window: &Window, kind: u32) -> Result<WindowEvent> {
    for _ in 0..200 {
        while let Some(event) = window.poll() {
            if event.kind == kind {
                return Ok(event);
            }
        }
        thread::sleep(Duration::from_millis(10));
    }
    bail!("window event {kind} not observed")
}

fn expect_failure(code: i32, expected: i32, diagnostic: Diagnostic, phase: u32) -> Result<()> {
    ensure!(
        code == expected && diagnostic.phase == phase && diagnostic.hresult == expected,
        "expected {expected:#010x} phase {phase}, observed {code:#010x} {diagnostic:?}"
    );
    Ok(())
}

fn surface(api: &Api, gpu: &mut Gpu) -> Result<()> {
    let mut window = api.window(320, 200)?;
    ensure!(
        desktop::client(window.hwnd)? == (320, 200),
        "initial client size"
    );
    let mut presenter = presenter(api, &window, gpu, &desc(2, 1))?;

    let small = Image::pattern(256, 160, 1);
    let shader_read = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
    let first = small.upload(gpu, shader_read)?;
    let result = present_checked(&presenter, &first, shader_read, &small, 320, 200)?;
    ensure!(
        result.frame == 1 && result.fence == 1,
        "first frame {result:?}"
    );
    let large = Image::pattern(400, 260, 2);
    let clipped = large.upload(gpu, D3D12_RESOURCE_STATE_COMMON)?;
    present_checked(
        &presenter,
        &clipped,
        D3D12_RESOURCE_STATE_COMMON,
        &large,
        320,
        200,
    )?;
    println!("P01 pixels=pass letterbox=256x160 clip=400x260 backbuffer=320x200");

    present_checked(&presenter, &first, shader_read, &small, 320, 200)?;
    desktop::settle();
    match desktop::capture(window.hwnd, 320, 200)? {
        Some(pixels) => {
            small.verify(&pixels, 320, 200, 3)?;
            println!("P02 window=pass client=320x200");
        }
        None => println!("P02 window=skip reason=PrintWindow-unavailable client=320x200"),
    }

    let base_first = references(&first)? - 1;
    let base_clipped = references(&clipped)? - 1;
    let mut fence = 3;
    for index in 0..120u64 {
        let (source, state) = if index % 2 == 0 {
            (&clipped, D3D12_RESOURCE_STATE_COMMON)
        } else {
            (&first, shader_read)
        };
        let (code, result) = presenter.present(source, state, None);
        ensure!(
            code == S_OK,
            "frame {index} {code:#010x} {:?}",
            presenter.diagnostic()
        );
        ensure!(
            result.fence == fence + 1,
            "fence {} after {fence}",
            result.fence
        );
        ensure!(result.frame == result.fence, "frame {}", result.frame);
        fence = result.fence;
    }
    ensure!(
        references(&first)? == base_first + 1 && references(&clipped)? == base_clipped + 1,
        "retained sources {} {}",
        references(&first)?,
        references(&clipped)?
    );
    ensure!(presenter.wait_idle() == S_OK, "wait idle");
    ensure!(
        references(&first)? == base_first && references(&clipped)? == base_clipped,
        "released sources"
    );
    println!("P03 frames=120 fence={fence} retained=pass released=pass");

    desktop::resize(window.hwnd, 480, 270)?;
    let event = wait_event(&window, RESIZED)?;
    ensure!(
        (event.width, event.height) == (480, 270),
        "resize event {event:?}"
    );
    let result = present_checked(&presenter, &first, shader_read, &small, 480, 270)?;
    ensure!(
        result.resized == 1 && result.fence == fence + 1,
        "resize {result:?}"
    );
    fence = result.fence;
    println!("P04 resize=pass backbuffer=480x270 fence={fence}");

    desktop::show(window.hwnd, SW_MINIMIZE);
    wait_event(&window, MINIMIZED)?;
    let (code, result) = presenter.present(&first, shader_read, None);
    ensure!(
        code == S_FALSE && result.status == SKIPPED && result.fence == fence,
        "minimized {code:#010x} {result:?}"
    );
    desktop::show(window.hwnd, SW_RESTORE);
    let event = wait_event(&window, RESTORED)?;
    ensure!(
        (event.width, event.height) == (480, 270),
        "restore event {event:?}"
    );
    let result = present_checked(&presenter, &first, shader_read, &small, 480, 270)?;
    ensure!(
        result.resized == 0 && result.fence == fence + 1,
        "restore {result:?}"
    );
    println!("P05 minimize=skip restore=pass fence={}", result.fence);

    desktop::request_close(window.hwnd)?;
    wait_event(&window, CLOSE_REQUESTED)?;
    ensure!(desktop::exists(window.hwnd), "window closed before owner");
    ensure!(window.destroy() == BUSY, "destroy with presenter");
    ensure!(
        references(&first)? > base_first,
        "source retained before destroy"
    );
    ensure!(presenter.destroy() == S_OK, "presenter destroy");
    ensure!(
        references(&first)? == base_first,
        "presenter released source"
    );
    let hwnd = window.hwnd;
    ensure!(window.destroy() == S_OK, "window destroy");
    ensure!(!desktop::exists(hwnd), "window remains");
    println!("P06 close=pass busy=0x800700aa order=presenter-window");
    Ok(())
}

fn errors(api: &Api, gpu: &mut Gpu) -> Result<()> {
    let (code, raw, diagnostic) = api.create_window(&WindowDesc {
        version: 0,
        width: 64,
        height: 64,
        flags: 0,
        title: std::ptr::null(),
    });
    ensure!(raw.is_null(), "invalid window created");
    expect_failure(code, E_INVALIDARG, diagnostic, PHASE_CONFIG)?;

    let window = api.window(200, 120)?;
    let (code, created, diagnostic) =
        api.create_presenter(&window, &gpu.base(), &gpu.queue, &desc(1, 0));
    ensure!(created.is_none(), "single buffer presenter");
    expect_failure(code, E_INVALIDARG, diagnostic, PHASE_CONFIG)?;
    let compute = Gpu::queue_on(&gpu.device, D3D12_COMMAND_LIST_TYPE_COMPUTE)?;
    let (code, created, diagnostic) =
        api.create_presenter(&window, &gpu.base(), &compute, &desc(2, 0));
    ensure!(created.is_none(), "compute queue presenter");
    expect_failure(code, E_INVALIDARG, diagnostic, PHASE_CONFIG)?;

    let mut presenter = presenter(api, &window, gpu, &desc(3, 0))?;
    let wide = gpu.texture(
        16,
        16,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        8,
        &[0; 16 * 16 * 8],
        D3D12_RESOURCE_STATE_COMMON,
    )?;
    let (code, _) = presenter.present(&wide, D3D12_RESOURCE_STATE_COMMON, None);
    expect_failure(code, E_INVALIDARG, presenter.diagnostic(), PHASE_SOURCE)?;

    let image = Image::pattern(96, 64, 3);
    let source = image.upload(gpu, D3D12_RESOURCE_STATE_COMMON)?;
    let mut short = [0u8; 16];
    let (code, _) = presenter.present(&source, D3D12_RESOURCE_STATE_COMMON, Some(&mut short));
    expect_failure(
        code,
        INSUFFICIENT_BUFFER,
        presenter.diagnostic(),
        PHASE_CAPTURE,
    )?;

    let request = PresentRequest {
        version: 2,
        source_state: 0,
        flags: 0,
        reserved: 0,
        capture: std::ptr::null_mut(),
        capture_capacity: 0,
    };
    let (code, _) = presenter.present_raw(source.as_raw(), &request);
    expect_failure(code, E_INVALIDARG, presenter.diagnostic(), PHASE_CONFIG)?;
    let request = PresentRequest {
        version: 1,
        ..request
    };
    let (code, _) = presenter.present_raw(gpu.queue.as_raw(), &request);
    expect_failure(code, E_NOINTERFACE, presenter.diagnostic(), PHASE_SOURCE)?;
    ensure!(
        presenter.diagnostic().lost == 0,
        "validation lost the presenter"
    );

    present_checked(
        &presenter,
        &source,
        D3D12_RESOURCE_STATE_COMMON,
        &image,
        200,
        120,
    )?;
    ensure!(presenter.destroy() == S_OK, "presenter destroy");
    drop(window);
    println!("P07 errors=pass config=1 source=6 capture=15 usable-after=pass");
    Ok(())
}

fn half_pattern(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((width * height * 8) as usize);
    for y in 0..height {
        for x in 0..width {
            for channel in 0..4u32 {
                let bits = (((x * 37 + y * 11 + channel * 101) & 0x3ff) | 0x3800) as u16;
                bytes.extend_from_slice(&bits.to_le_bytes());
            }
        }
    }
    bytes
}

fn source_modes(api: &Api, gpu: &mut Gpu) -> Result<()> {
    let mut window = api.window(300, 180)?;
    let both = PresenterDesc {
        flags: ALLOW_TEARING | PREFER_TEARING,
        ..desc(2, 0)
    };
    let (code, created, diagnostic) = api.create_presenter(&window, &gpu.base(), &gpu.queue, &both);
    ensure!(created.is_none(), "conflicting tearing flags");
    expect_failure(code, E_INVALIDARG, diagnostic, PHASE_CONFIG)?;

    let modes = PresenterDesc {
        format: FOLLOW_SOURCE,
        flags: SIZE_FROM_SOURCE | PREFER_TEARING,
        ..desc(2, 0)
    };
    let mut presenter = presenter(api, &window, gpu, &modes)?;
    let image = Image::pattern(256, 144, 5);
    let sdr = image.upload(gpu, D3D12_RESOURCE_STATE_COMMON)?;
    let first = present_checked(
        &presenter,
        &sdr,
        D3D12_RESOURCE_STATE_COMMON,
        &image,
        256,
        144,
    )?;
    ensure!(first.resized == 1, "source size {first:?}");

    let wide = half_pattern(64, 32);
    let hdr = gpu.texture(
        64,
        32,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        8,
        &wide,
        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
    )?;
    let mut capture = vec![0u8; wide.len()];
    let (code, result) = presenter.present(
        &hdr,
        D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE,
        Some(&mut capture),
    );
    ensure!(
        code == S_OK
            && result.resized == 1
            && (result.width, result.height, result.capture_pitch) == (64, 32, 512),
        "format change {code:#010x} {result:?} {:?}",
        presenter.diagnostic()
    );
    ensure!(capture == wide, "half-float content");

    let back = present_checked(
        &presenter,
        &sdr,
        D3D12_RESOURCE_STATE_COMMON,
        &image,
        256,
        144,
    )?;
    ensure!(back.resized == 1, "format restored {back:?}");
    desktop::resize(window.hwnd, 400, 240)?;
    wait_event(&window, RESIZED)?;
    let fixed = present_checked(
        &presenter,
        &sdr,
        D3D12_RESOURCE_STATE_COMMON,
        &image,
        256,
        144,
    )?;
    ensure!(
        fixed.resized == 0,
        "window resize changed a source-sized chain {fixed:?}"
    );
    let mut samples = Vec::with_capacity(240);
    for _ in 0..240 {
        let started = Instant::now();
        let (code, _) = presenter.present(&sdr, D3D12_RESOURCE_STATE_COMMON, None);
        samples.push(started.elapsed());
        ensure!(code == S_OK, "timed present {code:#010x}");
    }
    ensure!(presenter.wait_idle() == S_OK, "timed idle");
    samples.sort();
    let percentile = |p: usize| samples[(p * samples.len()).div_ceil(100) - 1].as_micros();
    println!(
        "COST present-call sync=0 frames=240 p50={}us p99={}us max={}us",
        percentile(50),
        percentile(99),
        samples[samples.len() - 1].as_micros()
    );
    ensure!(presenter.destroy() == S_OK, "presenter destroy");
    ensure!(window.destroy() == S_OK, "window destroy");
    println!(
        "P08 follow-source=pass formats=bgra8,rgba16f,bgra8 source-size=256x144 window-resize=kept"
    );
    Ok(())
}

const PACING_WARMUP: usize = 30;
const PACING_FRAMES: usize = 240;
const STUTTER_WARMUP: usize = 8;
const STUTTER_HISTORY: usize = 32;
const STUTTER_MINIMUM_NS: u64 = 4_000_000;

fn nearest_rank(sorted: &[u64], per_mille: usize) -> u64 {
    sorted[(per_mille * sorted.len()).div_ceil(1000).max(1) - 1]
}

fn stutter(intervals: &[u64]) -> (usize, u64) {
    let mut count = 0;
    let mut excess = 0;
    for index in STUTTER_WARMUP..intervals.len() {
        let mut history = intervals[index.saturating_sub(STUTTER_HISTORY)..index].to_vec();
        history.sort_unstable();
        let median = nearest_rank(&history, 500);
        let interval = intervals[index];
        if interval > median * 2 && interval - median >= STUTTER_MINIMUM_NS {
            count += 1;
            excess += interval - median;
        }
    }
    (count, excess)
}

fn pacing(api: &Api, gpu: &mut Gpu) -> Result<()> {
    let mut window = api.window(256, 144)?;
    let mut presenter = presenter(api, &window, gpu, &desc(3, 1))?;
    let image = Image::pattern(256, 144, 6);
    let source = image.upload(gpu, D3D12_RESOURCE_STATE_COMMON)?;
    let mut previous: Option<Instant> = None;
    let mut intervals = Vec::with_capacity(PACING_FRAMES);
    let mut first_fence = 0;
    let mut last_fence = 0;
    for frame in 0..PACING_WARMUP + PACING_FRAMES + 1 {
        let (code, result) = presenter.present(&source, D3D12_RESOURCE_STATE_COMMON, None);
        let now = Instant::now();
        ensure!(
            code == S_OK && result.status == PRESENTED,
            "paced present {code:#010x} {result:?} {:?}",
            presenter.diagnostic()
        );
        if frame == PACING_WARMUP {
            first_fence = result.fence;
        } else if frame > PACING_WARMUP {
            ensure!(result.fence == last_fence + 1, "paced fence {result:?}");
            if let Some(previous) = previous {
                intervals.push(
                    u64::try_from(now.duration_since(previous).as_nanos()).unwrap_or(u64::MAX),
                );
            }
        }
        last_fence = result.fence;
        previous = Some(now);
    }
    ensure!(presenter.wait_idle() == S_OK, "paced idle");
    ensure!(
        last_fence == first_fence + PACING_FRAMES as u64,
        "paced fence span"
    );
    let (stutters, excess) = stutter(&intervals);
    let mut sorted = intervals.clone();
    sorted.sort_unstable();
    let micros = |value: u64| value / 1_000;
    println!(
        "P11 pacing sync=1 buffers=3 frames={} p50={}us p95={}us p99={}us max={}us stutter={} excess={}us",
        sorted.len(),
        micros(nearest_rank(&sorted, 500)),
        micros(nearest_rank(&sorted, 950)),
        micros(nearest_rank(&sorted, 990)),
        micros(sorted[sorted.len() - 1]),
        stutters,
        micros(excess)
    );
    ensure!(
        nearest_rank(&sorted, 500) >= 1_000_000,
        "a sync interval of one did not wait for vertical blank"
    );
    ensure!(presenter.destroy() == S_OK, "paced presenter destroy");
    ensure!(window.destroy() == S_OK, "paced window destroy");
    Ok(())
}

fn device_loss(api: &Api, warp: bool) -> Result<()> {
    let mut window = api.window(256, 144)?;
    let image = Image::pattern(256, 144, 4);
    {
        let mut gpu = Gpu::open(warp)?;
        let source = image.upload(&mut gpu, D3D12_RESOURCE_STATE_COMMON)?;
        let mut presenter = presenter(api, &window, &gpu, &desc(2, 0))?;
        present_checked(
            &presenter,
            &source,
            D3D12_RESOURCE_STATE_COMMON,
            &image,
            256,
            144,
        )?;
        unsafe { gpu.device.RemoveDevice() };
        let (code, _) = presenter.present(&source, D3D12_RESOURCE_STATE_COMMON, None);
        let diagnostic = presenter.diagnostic();
        ensure!(
            DEVICE_LOSS.contains(&code)
                && diagnostic.phase == PHASE_DEVICE
                && diagnostic.lost == 1
                && diagnostic.removed_reason < 0
                && diagnostic.frame == 1,
            "device loss {code:#010x} {diagnostic:?}"
        );
        let (again, _) = presenter.present(&source, D3D12_RESOURCE_STATE_COMMON, None);
        ensure!(again == code, "repeat loss {again:#010x}");
        ensure!(presenter.wait_idle() == S_OK, "idle after loss");
        ensure!(presenter.destroy() == S_OK, "destroy after loss");
        println!(
            "P09 loss=pass hresult={code:#010x} phase=device removed={:#010x}",
            diagnostic.removed_reason
        );
    }
    let mut gpu = Gpu::open(warp)?;
    let source = image.upload(&mut gpu, D3D12_RESOURCE_STATE_COMMON)?;
    let mut presenter = presenter(api, &window, &gpu, &desc(2, 0))?;
    let result = present_checked(
        &presenter,
        &source,
        D3D12_RESOURCE_STATE_COMMON,
        &image,
        256,
        144,
    )?;
    ensure!(
        result.frame == 1 && result.fence == 1,
        "recovered {result:?}"
    );
    ensure!(presenter.destroy() == S_OK, "recovered destroy");
    ensure!(window.destroy() == S_OK, "window destroy");
    println!("P10 recovery=pass device=new window=same");
    Ok(())
}

fn run(directory: PathBuf, warp: bool) -> Result<()> {
    let api = Api::load(&directory)?;
    {
        let mut gpu = Gpu::open(warp)?;
        println!("adapter={} warp={warp}", gpu.name);
        surface(&api, &mut gpu)?;
        errors(&api, &mut gpu)?;
        source_modes(&api, &mut gpu)?;
        pacing(&api, &mut gpu)?;
    }
    device_loss(&api, warp)
}

fn main() -> ExitCode {
    let mut arguments = env::args().skip(1);
    let mut directory = None;
    let mut warp = false;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--bin" => directory = arguments.next().map(PathBuf::from),
            "--warp" => warp = true,
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::from(2);
            }
        }
    }
    let result = directory
        .context("--bin <directory containing sxng_presentation.dll> is required")
        .and_then(|directory| run(directory, warp));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("FAIL {error:#}");
            ExitCode::FAILURE
        }
    }
}
