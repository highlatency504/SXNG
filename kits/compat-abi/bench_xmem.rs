use std::{
    ffi::{CStr, c_void},
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::Barrier,
    thread,
    time::Instant,
};

const BURST: usize = 32;
const BURSTS_PER_SAMPLE: usize = 4;

type Allocate = unsafe extern "system" fn(usize, u64) -> *mut c_void;
type Release = unsafe extern "system" fn(*mut c_void, u64);
type Export = unsafe extern "system" fn();

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(path: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const i8) -> Option<Export>;
    fn FreeLibrary(module: *mut c_void) -> i32;
}

struct Module(*mut c_void);

impl Module {
    fn load(path: &Path) -> Self {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let handle = unsafe { LoadLibraryW(path.as_ptr()) };
        assert!(!handle.is_null(), "{}", std::io::Error::last_os_error());
        Self(handle)
    }

    fn export(&self, name: &CStr) -> Export {
        unsafe { GetProcAddress(self.0, name.as_ptr()) }.expect("required XMem export")
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.0) };
    }
}

fn burst(allocate: Allocate, release: Release, seed: usize) {
    let mut pointers = [(std::ptr::null_mut(), 0); BURST];
    for (index, (pointer, attributes)) in pointers.iter_mut().enumerate() {
        let index = index + seed;
        let size = [48, 96, 512, 1024, 1800, 4096][index % 6];
        *attributes = [4, 6, 8][index % 3] << 24;
        *pointer = unsafe { allocate(size, *attributes) };
        assert!(!pointer.is_null(), "allocation failed");
        unsafe { pointer.cast::<u8>().write_volatile(1) };
    }
    for (pointer, attributes) in pointers {
        unsafe { release(pointer, attributes) };
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let library = args.next().expect("DLL path");
    let api = args.next().expect("API name");
    let workers: usize = args
        .next()
        .expect("workers")
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    let samples: usize = args
        .next()
        .expect("samples")
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(workers > 0 && samples > 0);

    let module = Module::load(Path::new(&library));
    let (allocate_name, release_name) = match api.to_str() {
        Some("default") => (c"XMemAllocDefault", c"XMemFreeDefault"),
        Some("guest") => (c"XMemAlloc", c"XMemFree"),
        _ => panic!("expected default or guest"),
    };
    let allocate: Allocate = unsafe { std::mem::transmute(module.export(allocate_name)) };
    let release: Release = unsafe { std::mem::transmute(module.export(release_name)) };

    let ready = Barrier::new(workers + 1);
    let start = Barrier::new(workers + 1);
    let ready = &ready;
    let start = &start;
    let (wall_time, mut durations) = thread::scope(|scope| {
        let threads: Vec<_> = (0..workers)
            .map(|worker| {
                scope.spawn(move || {
                    let mut durations = Vec::with_capacity(samples);
                    for index in 0..24 {
                        burst(allocate, release, index + worker);
                    }
                    ready.wait();
                    start.wait();
                    for sample in 0..samples {
                        let begin = Instant::now();
                        for index in 0..BURSTS_PER_SAMPLE {
                            burst(allocate, release, index + sample + worker);
                        }
                        durations.push(begin.elapsed().as_nanos());
                    }
                    durations
                })
            })
            .collect();
        ready.wait();
        let begin = Instant::now();
        start.wait();
        let durations: Vec<_> = threads
            .into_iter()
            .flat_map(|worker| worker.join().unwrap())
            .collect();
        (begin.elapsed().as_nanos(), durations)
    });
    durations.sort_unstable();
    let pairs = BURST * BURSTS_PER_SAMPLE;
    let total_pairs = pairs * workers * samples;
    println!(
        "{} {} {} {} {}",
        total_pairs,
        wall_time,
        pairs,
        durations[durations.len().div_ceil(2) - 1],
        durations[(durations.len() * 99).div_ceil(100) - 1]
    );
}
