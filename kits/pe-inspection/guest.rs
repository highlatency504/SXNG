#![no_std]
#![no_main]

use core::panic::PanicInfo;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn ExitProcess(code: u32) -> !;
}

#[unsafe(no_mangle)]
extern "system" fn sxng_guest_entry() -> ! {
    unsafe { ExitProcess(7) }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    unsafe { ExitProcess(99) }
}
