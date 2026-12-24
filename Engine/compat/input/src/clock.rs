use std::sync::OnceLock;

use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

pub(crate) fn microseconds() -> u64 {
    static FREQUENCY: OnceLock<u128> = OnceLock::new();
    let frequency = *FREQUENCY.get_or_init(|| {
        let mut frequency = 0_i64;
        unsafe { QueryPerformanceFrequency(&mut frequency) };
        u128::try_from(frequency).unwrap_or(1).max(1)
    });
    let mut counter = 0_i64;
    unsafe { QueryPerformanceCounter(&mut counter) };
    let ticks = u128::try_from(counter).unwrap_or(0);
    u64::try_from(ticks * 1_000_000 / frequency).unwrap_or(u64::MAX)
}
