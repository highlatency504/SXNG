use std::io::Error;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::time::Instant;
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

const PAGE: usize = 64 * 1024;
const COUNT: usize = 64;
const WARMUP: usize = 50;
const SAMPLES: usize = 500;

fn section() -> OwnedHandle {
    let handle = unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            null(),
            PAGE_READWRITE,
            0,
            (COUNT * PAGE) as u32,
            null(),
        )
    };
    assert!(
        !handle.is_null(),
        "CreateFileMappingW: {}",
        Error::last_os_error()
    );
    unsafe { OwnedHandle::from_raw_handle(handle) }
}

struct Slot {
    base: *mut u8,
    bytes: usize,
    page: usize,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let ok = unsafe { VirtualFree(self.base.cast(), 0, MEM_RELEASE) };
        assert_ne!(ok, 0, "VirtualFree release: {}", Error::last_os_error());
    }
}

struct Window(Vec<Slot>);

#[derive(Debug)]
struct MapViewFailure {
    slot: usize,
    error: Error,
}

impl Window {
    fn reserve(order: &[usize], group: bool) -> Self {
        assert!((1..=COUNT).contains(&order.len()) && order.iter().all(|&p| p < COUNT));
        let mut slots = Vec::with_capacity(order.len());
        let bytes = order.len() * PAGE;
        let base = unsafe {
            VirtualAlloc2(
                GetCurrentProcess(),
                null(),
                bytes,
                MEM_RESERVE | MEM_RESERVE_PLACEHOLDER,
                PAGE_NOACCESS,
                null_mut(),
                0,
            )
        };
        assert!(!base.is_null(), "VirtualAlloc2: {}", Error::last_os_error());
        slots.push(Slot {
            base: base.cast(),
            bytes,
            page: 0,
        });
        for run in order.chunk_by(|a, b| group && *b == *a + 1) {
            let slot = slots.last_mut().unwrap();
            slot.page = run[0];
            let length = run.len() * PAGE;
            if length < slot.bytes {
                let split = unsafe {
                    VirtualFree(
                        slot.base.cast(),
                        length,
                        MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER,
                    )
                };
                assert_ne!(split, 0, "VirtualFree split: {}", Error::last_os_error());
                let base = slot.base.wrapping_add(length);
                let bytes = slot.bytes - length;
                slot.bytes = length;
                slots.push(Slot {
                    base,
                    bytes,
                    page: 0,
                });
            }
        }
        Self(slots)
    }

    fn map(&mut self, handle: &OwnedHandle, origin: usize) -> Result<View<'_>, MapViewFailure> {
        assert!(origin < COUNT);
        let mut view = View {
            slots: &self.0,
            mapped: 0,
        };
        for slot in &self.0 {
            let address = unsafe {
                MapViewOfFile3(
                    handle.as_raw_handle(),
                    GetCurrentProcess(),
                    slot.base.cast(),
                    ((origin + slot.page) * PAGE) as u64,
                    slot.bytes,
                    MEM_REPLACE_PLACEHOLDER,
                    PAGE_READWRITE,
                    null_mut(),
                    0,
                )
            };
            if address.Value.is_null() {
                return Err(MapViewFailure {
                    slot: view.mapped,
                    error: Error::last_os_error(),
                });
            }
            view.mapped += 1;
            assert_eq!(address.Value, slot.base.cast());
        }
        Ok(view)
    }
}

struct View<'a> {
    slots: &'a [Slot],
    mapped: usize,
}

impl View<'_> {
    fn validate_order(&self, order: &[usize]) {
        let mut pages = order.iter();
        for slot in self.slots {
            for offset in (0..slot.bytes).step_by(PAGE) {
                let marker = unsafe { slot.base.wrapping_add(offset).read_volatile() };
                assert_eq!(marker, (pages.next().unwrap() + 1) as u8);
            }
        }
        assert!(pages.next().is_none());
    }

    fn byte(&self, index: usize, offset: usize) -> *mut u8 {
        assert!(offset < PAGE);
        let mut relative = index.checked_mul(PAGE).unwrap() + offset;
        for slot in &self.slots[..self.mapped] {
            if relative < slot.bytes {
                return slot.base.wrapping_add(relative);
            }
            relative -= slot.bytes;
        }
        panic!("page {index} out of range");
    }

    fn read(&self, index: usize, offset: usize) -> u8 {
        unsafe { self.byte(index, offset).read_volatile() }
    }

    fn write(&self, index: usize, offset: usize, value: u8) {
        unsafe { self.byte(index, offset).write_volatile(value) }
    }
}

impl Drop for View<'_> {
    fn drop(&mut self) {
        for slot in self.slots[..self.mapped].iter().rev() {
            let address = MEMORY_MAPPED_VIEW_ADDRESS {
                Value: slot.base.cast(),
            };
            let ok =
                unsafe { UnmapViewOfFile2(GetCurrentProcess(), address, MEM_PRESERVE_PLACEHOLDER) };
            assert_ne!(ok, 0, "UnmapViewOfFile2: {}", Error::last_os_error());
        }
    }
}

fn state(address: *mut u8) -> u32 {
    let mut info = MEMORY_BASIC_INFORMATION::default();
    let result = unsafe { VirtualQuery(address.cast(), &mut info, size_of_val(&info)) };
    assert_ne!(result, 0, "VirtualQuery: {}", Error::last_os_error());
    info.State
}

fn verify() {
    let handle = section();
    let mut a = Window::reserve(&[0, 1, 2, 3], true);
    let mut b = Window::reserve(&[0, 1, 3, 0], true);
    assert_eq!(b.0.len(), 3);
    let bases: Vec<_> = b.0.iter().map(|slot| slot.base).collect();
    let left = a.map(&handle, 0).unwrap();
    let right = b.map(&handle, 0).unwrap();
    assert!(bases.iter().all(|&base| state(base) == MEM_COMMIT));
    assert_ne!(left.byte(0, 0), right.byte(0, 0));
    left.write(0, 0, 17);
    assert_eq!(right.read(0, 0), 17);
    assert_eq!(right.read(3, 0), 17);
    right.write(1, PAGE - 1, 29);
    assert_eq!(left.read(1, PAGE - 1), 29);
    assert_eq!(left.read(2, PAGE - 1), 0);
    drop(right);
    assert!(bases.iter().all(|&base| state(base) == MEM_RESERVE));
    let error = b
        .map(&handle, COUNT - 2)
        .err()
        .expect("expected short section");
    assert_eq!(error.slot, 1, "{error:?}");
    assert!(bases.iter().all(|&base| state(base) == MEM_RESERVE));
    assert_eq!(left.read(0, 0), 17);
    let retry = b.map(&handle, 1).unwrap();
    assert_eq!(retry.byte(0, 0), bases[0]);
    assert_eq!(retry.read(0, PAGE - 1), 29);
    retry.write(0, 0, 41);
    assert_eq!(left.read(0, 0), 17);
    assert_eq!(left.read(1, 0), 41);
    drop(handle);
    assert_eq!(retry.read(3, 0), 41);
    drop(retry);
    drop(b);
    assert!(bases.iter().all(|&base| state(base) == MEM_FREE));
    assert_eq!(left.read(1, 0), 41);
    println!(
        "PASS alias, rollback (MapViewOfFile3 slot {}: {}), remap, close, release",
        error.slot, error.error
    );
}

#[derive(Default)]
struct Timings {
    map: Vec<u128>,
    unmap: Vec<u128>,
}

fn percentiles(mut ns: Vec<u128>) -> (u128, u128) {
    assert_eq!(ns.len(), SAMPLES);
    ns.sort_unstable();
    let at = |percent: usize| ns[(ns.len() * percent).div_ceil(100) - 1];
    (at(50), at(99))
}

fn measure(handle: &OwnedHandle, case: &str, order: &[usize], expected_runs: usize) {
    let mut windows = [Window::reserve(order, false), Window::reserve(order, true)];
    assert_eq!(windows[0].0.len(), COUNT);
    assert_eq!(windows[1].0.len(), expected_runs);
    let mut samples = [Timings::default(), Timings::default()];
    for iteration in 0..WARMUP + SAMPLES {
        for variant in [iteration % 2, 1 - iteration % 2] {
            let start = Instant::now();
            let view = windows[variant].map(handle, 0).unwrap();
            let map_ns = start.elapsed().as_nanos();
            view.validate_order(order);
            let start = Instant::now();
            drop(view);
            let unmap_ns = start.elapsed().as_nanos();
            if iteration >= WARMUP {
                samples[variant].map.push(map_ns);
                samples[variant].unmap.push(unmap_ns);
            }
        }
    }
    for ((name, window), times) in ["page", "run"].iter().zip(&windows).zip(samples) {
        let (m50, m99) = percentiles(times.map);
        let (u50, u99) = percentiles(times.unmap);
        println!("{case},{name},{},{m50},{m99},{u50},{u99}", window.0.len());
    }
}

fn main() {
    verify();
    let handle = section();
    let mut order: Vec<_> = (0..COUNT).collect();
    {
        let mut window = Window::reserve(&order, true);
        let view = window.map(&handle, 0).unwrap();
        for page in 0..COUNT {
            view.write(page, 0, (page + 1) as u8);
        }
    }
    println!("pages={COUNT} page_bytes={PAGE} warmup={WARMUP} samples={SAMPLES}");
    println!("order,variant,views,map_p50_ns,map_p99_ns,unmap_p50_ns,unmap_p99_ns");
    measure(&handle, "ascending", &order, 1);
    order.reverse();
    for run in order.as_chunks_mut::<8>().0 {
        run.reverse();
    }
    measure(&handle, "runs8", &order, COUNT / 8);
    order.sort_unstable_by(|a, b| b.cmp(a));
    measure(&handle, "descending", &order, COUNT);
}
