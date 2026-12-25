use std::{
    io,
    mem::size_of,
    ptr,
    sync::{Weak, mpsc},
    thread::{self, JoinHandle},
};

use sxng_engine::session::InputCode;
use windows_sys::{
    Win32::{
        Foundation::HWND,
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::{
                GetRawInputData,
                KeyboardAndMouse::{MAPVK_VK_TO_VSC_EX, MapVirtualKeyW, VK_NUMLOCK},
                RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE,
                RIM_TYPEKEYBOARD, RIM_TYPEMOUSE, RegisterRawInputDevices,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, GetSystemMetrics,
                HWND_MESSAGE, MSG, PostThreadMessageW, SM_CXSCREEN, SM_CXVIRTUALSCREEN,
                SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON, WM_INPUT, WM_QUIT,
            },
        },
    },
    w,
};

use crate::{host, hub::Hub};

const KEY_BREAK: u32 = 0x1;
const KEY_EXTENDED: u32 = 0x2;
const KEY_PAUSE: u32 = 0x4;
const NO_KEY: u32 = 0xff;
const PAUSE_SCAN: u16 = 0x45;
const NUM_LOCK_SCAN: u16 = 0xe045;

const MOVE_ABSOLUTE: u16 = 0x1;
const MOVE_VIRTUAL_DESKTOP: u16 = 0x2;
const ABSOLUTE_RANGE: i64 = 65_535;
const WHEEL: u32 = 0x400;
const PRESSES: u32 = 0x155;
const BUTTONS: [(u32, u32, u8); 5] = [
    (0x1, 0x2, 0),
    (0x10, 0x20, 1),
    (0x4, 0x8, 2),
    (0x40, 0x80, 3),
    (0x100, 0x200, 4),
];

const GENERIC_DESKTOP: u16 = 0x1;
const MOUSE_USAGE: u16 = 0x2;
const KEYBOARD_USAGE: u16 = 0x6;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RawMouse {
    pub(crate) flags: u32,
    pub(crate) data: i32,
    pub(crate) dx: i32,
    pub(crate) dy: i32,
}

impl RawMouse {
    pub(crate) fn wheel(&self) -> i32 {
        if self.flags & WHEEL != 0 {
            self.data
        } else {
            0
        }
    }

    pub(crate) fn buttons(&self) -> Vec<(InputCode, bool)> {
        BUTTONS
            .iter()
            .flat_map(|&(down, up, button)| [(down, button, true), (up, button, false)])
            .filter(|(flag, _, _)| self.flags & flag != 0)
            .map(|(_, button, down)| (InputCode::Mouse(button), down))
            .collect()
    }

    fn presses(&self) -> bool {
        self.flags & PRESSES != 0
    }

    fn swapped(mut self) -> Self {
        let primary = self.flags & 0x3;
        let secondary = self.flags & 0xc;
        self.flags = self.flags & !0xf | primary << 2 | secondary >> 2;
        self
    }
}

pub(crate) fn key(make: u32, flags: u32, virtual_key: u32) -> Option<(InputCode, bool)> {
    if virtual_key >= NO_KEY {
        return None;
    }
    let scan = if flags & KEY_PAUSE != 0 {
        PAUSE_SCAN
    } else if virtual_key == u32::from(VK_NUMLOCK) {
        NUM_LOCK_SCAN
    } else if make == 0 {
        u16::try_from(unsafe { MapVirtualKeyW(virtual_key, MAPVK_VK_TO_VSC_EX) }).ok()?
    } else {
        let extended = if flags & KEY_EXTENDED != 0 { 0xe000 } else { 0 };
        u16::try_from(make & 0x7f).ok()? | extended
    };
    (scan != 0).then_some((InputCode::Key(scan), flags & KEY_BREAK == 0))
}

pub(crate) struct Listener {
    thread: JoinHandle<()>,
    id: u32,
}

impl Listener {
    pub(crate) fn start(hub: Weak<Hub>) -> io::Result<Self> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("sxng-input-raw".into())
            .spawn(move || match Registration::open() {
                Ok(registration) => {
                    let _ = sender.send(Ok(unsafe { GetCurrentThreadId() }));
                    listen(&hub);
                    drop(registration);
                }
                Err(error) => {
                    let _ = sender.send(Err(error));
                }
            })?;
        match receiver.recv() {
            Ok(Ok(id)) => Ok(Self { thread, id }),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }

    pub(crate) fn stop(self) {
        if unsafe { PostThreadMessageW(self.id, WM_QUIT, 0, 0) } != 0 {
            let _ = self.thread.join();
        }
    }
}

struct Registration(HWND);

impl Registration {
    fn open() -> io::Result<Self> {
        let window = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        let registration = Self(window);
        if !register(RIDEV_INPUTSINK, window) {
            return Err(io::Error::last_os_error());
        }
        Ok(registration)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        register(RIDEV_REMOVE, ptr::null_mut());
        unsafe { DestroyWindow(self.0) };
    }
}

fn register(flags: u32, window: HWND) -> bool {
    let devices = [MOUSE_USAGE, KEYBOARD_USAGE].map(|usage| RAWINPUTDEVICE {
        usUsagePage: GENERIC_DESKTOP,
        usUsage: usage,
        dwFlags: flags,
        hwndTarget: window,
    });
    unsafe {
        RegisterRawInputDevices(
            devices.as_ptr(),
            devices.len() as u32,
            size_of::<RAWINPUTDEVICE>() as u32,
        ) != 0
    }
}

fn listen(hub: &Weak<Hub>) {
    let mut pointer = AbsolutePointer::default();
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
        if message.message == WM_INPUT
            && let Some(input) = read(message.lParam)
            && let Some(hub) = hub.upgrade()
        {
            match input.header.dwType {
                RIM_TYPEKEYBOARD => {
                    let keyboard = unsafe { input.data.keyboard };
                    let event = key(
                        keyboard.MakeCode.into(),
                        keyboard.Flags.into(),
                        keyboard.VKey.into(),
                    );
                    if let Some((code, down)) = event {
                        hub.key(code, down);
                    }
                }
                RIM_TYPEMOUSE => {
                    let mouse = unsafe { input.data.mouse };
                    let buttons = unsafe { mouse.Anonymous.Anonymous };
                    let (dx, dy) = pointer.travel(mouse.usFlags, mouse.lLastX, mouse.lLastY);
                    let mut event = RawMouse {
                        flags: buttons.usButtonFlags.into(),
                        data: i32::from(buttons.usButtonData.cast_signed()),
                        dx,
                        dy,
                    };
                    if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
                        event = event.swapped();
                    }
                    let inside = event.presses() && host::pointer_inside_window();
                    hub.mouse(&event, inside);
                }
                _ => {}
            }
        }
        unsafe { DispatchMessageW(&message) };
    }
}

fn read(handle: isize) -> Option<RAWINPUT> {
    let mut input = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let copied = unsafe {
        GetRawInputData(
            handle as _,
            RID_INPUT,
            ptr::from_mut(&mut input).cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    (copied != u32::MAX && copied != 0).then_some(input)
}

#[derive(Default)]
struct AbsolutePointer(Option<(i32, i32)>);

impl AbsolutePointer {
    fn travel(&mut self, flags: u16, x: i32, y: i32) -> (i32, i32) {
        if flags & MOVE_ABSOLUTE == 0 {
            self.0 = None;
            return (x, y);
        }
        let (width, height) = if flags & MOVE_VIRTUAL_DESKTOP != 0 {
            (SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN)
        } else {
            (SM_CXSCREEN, SM_CYSCREEN)
        };
        let scale = |value: i32, metric| {
            let extent = i64::from(unsafe { GetSystemMetrics(metric) });
            i32::try_from(i64::from(value) * extent / ABSOLUTE_RANGE).unwrap_or(0)
        };
        let position = (scale(x, width), scale(y, height));
        let previous = self.0.replace(position).unwrap_or(position);
        (position.0 - previous.0, position.1 - previous.1)
    }
}
