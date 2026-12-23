use std::{
    ffi::{CStr, c_void},
    mem::{MaybeUninit, transmute_copy},
    os::windows::ffi::OsStrExt,
    ptr,
};

use opus_pure::{Application, MAX_PACKET_SAMPLES, OpusDecoder, OpusEncoder};
use windows_sys::Win32::{
    Foundation::{E_INVALIDARG, E_NOTIMPL, FreeLibrary, GetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{
        LibraryLoader::{GetProcAddress, LoadLibraryW},
        Threading::WaitForSingleObject,
    },
};

const FULL: i32 = 0x8ac8_1000_u32 as i32;
const EMPTY: i32 = 0x8ac8_1001_u32 as i32;
const BAD_COMMAND: i32 = 0x8ac8_1002_u32 as i32;
const BAD_STREAM: i32 = 0x8ac8_1003_u32 as i32;
const ALREADY_ACTIVE: i32 = 0x8ac8_1005_u32 as i32;
const BAD_PACKET: i32 = 0x8ac8_1008_u32 as i32;
const MEMORY_SIZE: usize = 131_072;

#[repr(C)]
#[derive(Clone, Copy)]
struct Config {
    mode: u32,
    streams: u32,
    depth: u32,
    memory: u32,
    chunk: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ConnectionInfo {
    memory: usize,
    event: usize,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Header {
    id: u32,
    stream: u32,
    sequence: u32,
    flags: u32,
    context: u64,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Activate {
    header: Header,
    channels: u32,
    init_size: u32,
    init: usize,
    ratio: f32,
    state_size: u32,
    state: usize,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Process {
    header: Header,
    ramp: f32,
    target: f32,
    skip: u32,
    frames: u32,
    input_len: u32,
    input: usize,
    output_len: u32,
    output: usize,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Completed {
    header: Header,
    state: u32,
    state_data: u64,
    elapsed_us: u64,
    error: i32,
    frames: u32,
    output_len: u32,
    output: usize,
    ratio: f32,
    input_len: u32,
    input: usize,
}

type Open = unsafe extern "system" fn(*const Config, *mut ConnectionInfo, *mut usize) -> i32;
type Close = unsafe extern "system" fn(usize) -> i32;
type Enqueue = unsafe extern "system" fn(usize, *const c_void, *mut u32) -> i32;
type Dequeue = unsafe extern "system" fn(usize, *mut Completed) -> i32;
type Count = unsafe extern "system" fn(usize, *mut u32) -> u32;

struct Api {
    module: *mut c_void,
    open: Open,
    close: Close,
    enqueue: Enqueue,
    dequeue: Dequeue,
    count: Count,
}

impl Api {
    fn visit(path: &std::path::Path) -> Self {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        assert!(!module.is_null(), "LoadLibraryW: {}", unsafe {
            GetLastError()
        });
        unsafe fn load<T: Copy>(module: *mut c_void, name: &CStr) -> T {
            let symbol =
                unsafe { GetProcAddress(module, name.as_ptr().cast()) }.expect("XApu export");
            assert_eq!(size_of::<T>(), size_of_val(&symbol));
            unsafe { transmute_copy(&symbol) }
        }
        unsafe {
            Self {
                module,
                open: load(module, c"XApuConnect"),
                close: load(module, c"XApuDisconnect"),
                enqueue: load(module, c"XApuEnqueueCommand"),
                dequeue: load(module, c"XApuDequeueResult"),
                count: load(module, c"XApuGetResultCount"),
            }
        }
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.module) };
    }
}

struct TestConnection<'a> {
    api: &'a Api,
    handle: usize,
    info: ConnectionInfo,
}

impl<'a> TestConnection<'a> {
    fn open(api: &'a Api, mode: u32, chunk: u32, flags: u32, depth: u32) -> Self {
        let cfg = Config {
            mode,
            streams: 2,
            depth,
            memory: MEMORY_SIZE as u32,
            chunk,
            flags,
        };
        let mut info = ConnectionInfo::default();
        let mut handle = 0;
        assert_eq!(unsafe { (api.open)(&cfg, &mut info, &mut handle) }, 0);
        assert_ne!(handle, 0);
        assert_eq!(info.memory % 16, 0);
        assert_ne!(info.memory, 0);
        assert_eq!(info.event != 0, flags & 8 != 0);
        assert!(
            unsafe { std::slice::from_raw_parts(info.memory as *const u8, MEMORY_SIZE) }
                .iter()
                .all(|&b| b == 0)
        );
        Self { api, handle, info }
    }

    fn submit<T>(&self, command: &T) -> (i32, u32) {
        let mut accepted = u32::MAX;
        let result = unsafe {
            (self.api.enqueue)(self.handle, ptr::from_ref(command).cast(), &mut accepted)
        };
        (result, accepted)
    }

    fn receive(&self) -> Result<Completed, i32> {
        let mut result = MaybeUninit::uninit();
        match unsafe { (self.api.dequeue)(self.handle, result.as_mut_ptr()) } {
            0 => Ok(unsafe { result.assume_init() }),
            error => Err(error),
        }
    }

    fn run<T>(&self, command: &T) -> Completed {
        assert_eq!(self.submit(command).0, 0);
        self.receive().expect("completion")
    }

    fn activate(&self, stream: u32, channels: u32, ratio: f32) -> i32 {
        let command = Activate {
            header: header(1, stream, 10, 0),
            channels,
            init_size: 0,
            init: 0,
            ratio,
            state_size: 0,
            state: 0,
        };
        self.run(&command).error
    }

    fn available(&self) -> (u32, u32) {
        let mut consumed = u32::MAX;
        let ready = unsafe { (self.api.count)(self.handle, &mut consumed) };
        (ready, consumed)
    }

    fn write(&self, offset: usize, bytes: &[u8]) -> usize {
        assert!(offset + bytes.len() <= MEMORY_SIZE);
        let address = self.info.memory + offset;
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len()) };
        address
    }

    fn samples(&self, offset: usize, count: usize) -> Vec<f32> {
        assert!(offset + count * 4 <= MEMORY_SIZE);
        unsafe { std::slice::from_raw_parts((self.info.memory + offset) as *const u8, count * 4) }
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| f32::from_le_bytes(*p))
            .collect()
    }

    fn disconnect(mut self) -> usize {
        let handle = self.handle;
        assert_eq!(unsafe { (self.api.close)(handle) }, 0);
        self.handle = 0;
        handle
    }
}

impl Drop for TestConnection<'_> {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe { (self.api.close)(self.handle) };
        }
    }
}

fn header(id: u32, stream: u32, sequence: u32, flags: u32) -> Header {
    Header {
        id,
        stream,
        sequence,
        flags,
        context: 0xab00_0000_0000_0000 | u64::from(sequence),
    }
}

fn packet_process(
    connection: &TestConnection<'_>,
    packet: &[u8],
    skip: u32,
    frames: u32,
    output_size: u32,
    flags: u32,
) -> Process {
    Process {
        header: header(3, 0, 31, flags),
        ramp: 0.0,
        target: 1.0,
        skip,
        frames,
        input_len: packet.len() as u32,
        input: connection.write(3, packet),
        output_len: output_size,
        output: connection.info.memory + 32_769,
    }
}

fn check_config(api: &Api) {
    let mut cfg = Config {
        mode: 1,
        streams: 0,
        depth: 1,
        memory: 256,
        chunk: 0,
        flags: 0,
    };
    let mut handle = usize::MAX;
    let mut result = ConnectionInfo {
        memory: 1,
        event: 1,
    };
    assert_eq!(
        unsafe { (api.open)(&cfg, &mut result, &mut handle) },
        E_INVALIDARG
    );
    assert_eq!((handle, result.memory, result.event), (0, 0, 0));
    cfg.streams = 1;
    cfg.chunk = 256;
    assert_eq!(
        unsafe { (api.open)(&cfg, &mut result, &mut handle) },
        E_INVALIDARG
    );
    cfg.mode = 999;
    assert_eq!(
        unsafe { (api.open)(&cfg, &mut result, &mut handle) },
        E_NOTIMPL
    );
    cfg.mode = 2;
    cfg.chunk = 255;
    assert_eq!(
        unsafe { (api.open)(&cfg, &mut result, &mut handle) },
        E_INVALIDARG
    );
    println!("PASS invalid configurations and zeroed outputs");
}

fn check_lifecycle(api: &Api) {
    let connection = TestConnection::open(api, 1, 0, 8, 2);
    assert_eq!(connection.receive().err(), Some(EMPTY));
    assert_eq!(
        connection.submit(&header(100, 0, 1, 0)),
        (BAD_COMMAND, u32::MAX)
    );
    assert_eq!(
        connection.submit(&header(4, 2, 1, 0)),
        (BAD_STREAM, u32::MAX)
    );
    assert_eq!(connection.submit(&header(4, 0, 1, 1)), (0, 1));
    assert_eq!(connection.submit(&header(4, 0, 2, 1)), (0, 2));
    assert_eq!(connection.submit(&header(4, 0, 3, 0)), (FULL, u32::MAX));
    assert_eq!(connection.submit(&header(4, 1, 4, 0)), (0, 3));
    assert_eq!(connection.available(), (3, 0));
    let event = connection.info.event as *mut c_void;
    assert_eq!(unsafe { WaitForSingleObject(event, 0) }, WAIT_OBJECT_0);
    let first = connection.receive().unwrap();
    assert_eq!({ first.header.sequence }, 1);
    assert_eq!({ first.header.context }, 0xab00_0000_0000_0001);
    assert_eq!(unsafe { WaitForSingleObject(event, 0) }, WAIT_OBJECT_0);
    assert_eq!({ connection.receive().unwrap().header.sequence }, 2);
    assert_eq!({ connection.receive().unwrap().header.sequence }, 4);
    assert_eq!(unsafe { WaitForSingleObject(event, 0) }, WAIT_TIMEOUT);
    assert_eq!(connection.available(), (0, 3));
    let mut unaligned = [0u8; 25];
    unsafe {
        unaligned
            .as_mut_ptr()
            .add(1)
            .cast::<Header>()
            .write_unaligned(header(4, 1, 7, 0))
    };
    let mut accepted = 0;
    assert_eq!(
        unsafe {
            (api.enqueue)(
                connection.handle,
                unaligned.as_ptr().add(1).cast(),
                &mut accepted,
            )
        },
        0
    );
    assert_eq!(accepted, 4);
    assert_eq!({ connection.receive().unwrap().header.sequence }, 7);
    assert_eq!(connection.activate(0, 3, 1.0), E_INVALIDARG);
    assert_eq!(connection.activate(0, 1, 1.0), 0);
    assert_eq!(connection.activate(0, 1, 1.0), ALREADY_ACTIVE);
    assert_eq!({ connection.run(&header(2, 0, 15, 0)).error }, 0);
    assert_eq!({ connection.run(&header(5, 0, 16, 0)).error }, 0);
    let command = packet_process(&connection, &[0x03], 0, 10, 80, 0);
    assert_eq!({ connection.run(&command).error }, BAD_STREAM);
    let old = connection.disconnect();
    assert_eq!(unsafe { (api.close)(old) }, E_INVALIDARG);
    assert_eq!(unsafe { (api.count)(old, ptr::null_mut()) }, 0);
    assert_eq!(unsafe { GetLastError() }, 6);
    let replacement = TestConnection::open(api, 1, 0, 0, 2);
    assert_ne!(replacement.handle, old);
    assert_eq!(
        unsafe {
            (api.enqueue)(
                old,
                ptr::from_ref(&header(4, 0, 1, 0)).cast(),
                ptr::null_mut(),
            )
        },
        E_INVALIDARG
    );
    assert_eq!(replacement.available(), (0, 0));
    println!(
        "PASS FIFO order, independent stream limits, event delivery, activation and stale handles"
    );
}

fn fixture() -> (Vec<u8>, Vec<f32>) {
    let source: Vec<f32> = (0..960)
        .flat_map(|i| {
            let t = i as f32 / 48_000.0;
            [
                (t * 440.0 * std::f32::consts::TAU).sin() * 0.4,
                (t * 659.0 * std::f32::consts::TAU).sin() * 0.25,
            ]
        })
        .collect();
    let mut encoder = OpusEncoder::new(48_000, 2, Application::Audio).unwrap();
    let mut packet = vec![0u8; 4096];
    let size = encoder.encode(&source, 960, &mut packet).unwrap();
    packet.truncate(size);
    let mut decoder = OpusDecoder::new(48_000, 2).unwrap();
    let mut expected = vec![0.0; MAX_PACKET_SAMPLES * 2];
    let decoded = decoder
        .decode(&packet, MAX_PACKET_SAMPLES, &mut expected)
        .unwrap();
    assert_eq!(decoded, 960);
    expected.truncate(decoded * 2);
    assert!(expected.iter().all(|sample| sample.is_finite()));
    assert!(expected.iter().any(|sample| sample.abs() > 0.05));
    (packet, expected)
}

fn check_decode(api: &Api, packet: &[u8], expected: &[f32]) {
    let connection = TestConnection::open(api, 1, 0, 0, 2);
    assert_eq!(connection.activate(0, 2, 1.0), 0);
    let command = packet_process(&connection, packet, 17, 400, 276 * 8 + 1, 0);
    connection.write(32_769, &vec![0x5a; 276 * 8 + 4]);
    let result = connection.run(&command);
    assert_eq!(
        ({ result.error }, { result.frames }, { result.output_len }),
        (0, 276, 276 * 8)
    );
    assert_eq!({ result.input }, { command.input });
    assert_eq!({ result.input_len }, packet.len() as u32);
    assert_eq!({ result.output }, { command.output });
    let actual = connection.samples(32_769, 276 * 2);
    let expected_slice = &expected[17 * 2..(17 + 276) * 2];
    let max_error = actual
        .iter()
        .zip(expected_slice)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert_eq!(max_error, 0.0);
    assert_eq!(
        unsafe { *((connection.info.memory + 32_769 + 276 * 8) as *const u8) },
        0x5a
    );
    assert_eq!({ connection.run(&header(5, 0, 32, 0)).error }, 0);
    assert_eq!({ connection.run(&command).error }, 0);
    assert_eq!(connection.samples(32_769, 276 * 2), actual);
    let invalid = packet_process(&connection, &[3], 0, 960, 7680, 0);
    assert_eq!({ connection.run(&invalid).error }, BAD_PACKET);
    let mut invalid_range = command;
    invalid_range.input = connection.info.memory + MEMORY_SIZE - 1;
    invalid_range.input_len = 2;
    assert_eq!({ connection.run(&invalid_range).error }, E_INVALIDARG);
    invalid_range = command;
    invalid_range.output = usize::MAX;
    assert_eq!({ connection.run(&invalid_range).error }, E_INVALIDARG);
    let planar = TestConnection::open(api, 1, 0, 4, 2);
    assert_eq!(planar.activate(0, 2, 1.0), 0);
    let command = packet_process(&planar, packet, 3, 128, 128 * 8, 0);
    let result = planar.run(&command);
    assert_eq!(
        ({ result.error }, { result.frames }, { result.output_len }),
        (0, 128, 1024)
    );
    let output = planar.samples(32_769, 256);
    for i in 0..128 {
        assert_eq!(output[i], expected[(i + 3) * 2]);
        assert_eq!(output[128 + i], expected[(i + 3) * 2 + 1]);
    }
    println!(
        "PASS encoded Opus roundtrip, reset, invalid packet, range and planar outputs; max sample error {max_error}"
    );
}

fn pcm_bytes(samples: impl Iterator<Item = f32>) -> Vec<u8> {
    samples.flat_map(f32::to_le_bytes).collect()
}

fn check_convert(api: &Api, packet: &[u8], expected: &[f32]) {
    let planar = TestConnection::open(api, 3, 256, 2 | 4, 2);
    assert_eq!(planar.activate(0, 2, 1.0), 0);
    let left = |i: usize| i as f32 / 512.0;
    let right = |i: usize| -(i as f32) / 512.0;
    let p1 = pcm_bytes((0..129).map(left).chain((0..129).map(right)));
    let p2 = pcm_bytes((129..301).map(left).chain((129..301).map(right)));
    let process = packet_process(&planar, &p1, 0, 0, 256 * 8, 0);
    let first = planar.run(&process);
    assert_eq!(
        ({ first.error }, { first.frames }, { first.state }),
        (0, 0, 2)
    );
    let process = packet_process(&planar, &p2, 0, 0, 256 * 8, 0);
    let second = planar.run(&process);
    assert_eq!(
        ({ second.error }, { second.frames }, { second.output_len }),
        (0, 256, 2048)
    );
    assert_eq!({ second.state_data } & 0xffff, 44);
    let output = planar.samples(32_769, 512);
    for i in 0..256 {
        assert_eq!(output[i], left(i));
        assert_eq!(output[i + 256], right(i));
    }
    let flush = packet_process(&planar, &[], 0, 0, 256 * 8, 2);
    let tail = planar.run(&flush);
    assert_eq!(
        ({ tail.error }, { tail.frames }, { tail.output_len }),
        (0, 44, (256 + 44) * 4)
    );
    let output = planar.samples(32_769, 300);
    for i in 0..44 {
        assert_eq!(output[i], left(i + 256));
        assert_eq!(output[i + 256], right(i + 256));
    }
    assert_eq!({ planar.run(&header(5, 0, 70, 0)).error }, 0);
    assert_eq!({ planar.run(&flush).frames }, 0);
    let mono = TestConnection::open(api, 3, 256, 0, 2);
    assert_eq!(mono.activate(0, 1, 2.0), 0);
    let values = pcm_bytes((0..513).map(left));
    let mut process = packet_process(&mono, &values, 0, 0, 256 * 4, 0);
    process.target = 2.0;
    let result = mono.run(&process);
    assert_eq!(
        ({ result.error }, { result.frames }, { result.ratio }),
        (0, 256, 2.0)
    );
    for (i, sample) in mono.samples(32_769, 256).into_iter().enumerate() {
        assert_eq!(sample, left(i * 2));
    }
    let decoded = TestConnection::open(api, 2, 256, 0, 2);
    assert_eq!(decoded.activate(0, 2, 1.0), 0);
    let process = packet_process(&decoded, packet, 0, 960, 256 * 8, 0);
    let result = decoded.run(&process);
    assert_eq!(
        ({ result.error }, { result.frames }, { result.state }),
        (0, 256, 5)
    );
    assert_eq!(decoded.samples(32_769, 512), expected[..512]);
    let remaining = packet_process(&decoded, &[], 0, 0, 256 * 8, 2);
    assert_eq!({ decoded.run(&remaining).frames }, 256);
    assert_eq!(decoded.samples(32_769, 512), expected[512..1024]);
    println!(
        "PASS PCM and Opus rate conversion, streaming boundary, planar stride, flush, reset and 2:1 pitch"
    );

    let bounded = TestConnection::open(api, 3, 256, 0, 2);
    assert_eq!(bounded.activate(0, 1, 0.125), 0);
    let large = pcm_bytes((0..30_000).map(|_| 0.125));
    let mut process = packet_process(&bounded, &large, 0, 0, 0, 0);
    process.target = 0.125;
    assert_eq!({ bounded.run(&process).error }, 0);
    assert_eq!({ bounded.run(&process).error }, 0);
    assert_eq!({ bounded.run(&process).error }, FULL);
    assert_eq!({ bounded.run(&header(5, 0, 90, 0)).error }, 0);
    let empty = packet_process(&bounded, &[], 0, 0, 1024, 2);
    assert_eq!({ bounded.run(&empty).frames }, 0);
    println!("PASS bounded rate converter backpressure and reset");
}

fn check_concurrent(api: &Api) {
    let connection = TestConnection::open(api, 1, 0, 0, 16);
    let handle = connection.handle;
    let enqueue = api.enqueue;
    let mut totals: Vec<u32> = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..2)
            .map(|stream| {
                scope.spawn(move || {
                    (0..16)
                        .map(|sequence| {
                            let mut total = 0;
                            let command = header(4, stream, sequence, 0);
                            assert_eq!(
                                unsafe {
                                    enqueue(handle, ptr::from_ref(&command).cast(), &mut total)
                                },
                                0
                            );
                            total
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap())
            .collect()
    });
    totals.sort_unstable();
    assert_eq!(totals, (1..=32).collect::<Vec<_>>());
    let mut next = [0, 0];
    for _ in 0..32 {
        let completion = connection.receive().unwrap();
        let stream = completion.header.stream as usize;
        assert_eq!({ completion.header.sequence }, next[stream]);
        next[stream] += 1;
    }
    assert_eq!(next, [16, 16]);
    assert_eq!(connection.available(), (0, 32));
    println!("PASS concurrent stream submissions with monotonic totals and per-stream FIFO");
}

fn main() {
    assert_eq!(size_of::<Config>(), 24);
    assert_eq!(size_of::<ConnectionInfo>(), 16);
    assert_eq!(size_of::<Header>(), 24);
    assert_eq!(size_of::<Activate>(), 56);
    assert_eq!(size_of::<Process>(), 64);
    assert_eq!(size_of::<Completed>(), 80);
    let dll = std::env::args_os().nth(1).expect("path to xapu.dll");
    let api = Api::visit(std::path::Path::new(&dll));
    check_config(&api);
    check_lifecycle(&api);
    let (packet, expected) = fixture();
    check_decode(&api, &packet, &expected);
    check_convert(&api, &packet, &expected);
    check_concurrent(&api);
}
