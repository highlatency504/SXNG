use std::{ptr, time::Duration};

use windows_sys::Win32::{
    Foundation::{ERROR_SUCCESS, HWND, POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    System::Threading::GetCurrentProcessId,
    UI::{
        Input::XboxController::{
            XINPUT_GAMEPAD, XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_BACK,
            XINPUT_GAMEPAD_DPAD_DOWN, XINPUT_GAMEPAD_DPAD_LEFT, XINPUT_GAMEPAD_DPAD_RIGHT,
            XINPUT_GAMEPAD_DPAD_UP, XINPUT_GAMEPAD_LEFT_SHOULDER, XINPUT_GAMEPAD_LEFT_THUMB,
            XINPUT_GAMEPAD_RIGHT_SHOULDER, XINPUT_GAMEPAD_RIGHT_THUMB, XINPUT_GAMEPAD_START,
            XINPUT_GAMEPAD_X, XINPUT_GAMEPAD_Y, XINPUT_STATE, XINPUT_VIBRATION, XInputGetState,
            XInputSetState,
        },
        WindowsAndMessaging::{
            ClipCursor, GA_ROOT, GetAncestor, GetClientRect, GetClipCursor, GetCursorPos,
            GetForegroundWindow, GetWindowThreadProcessId, WindowFromPoint,
        },
    },
};

use crate::{
    abi::{GamepadState, RumbleParams},
    clock,
};

pub(crate) const SLOTS: usize = 4;
pub(crate) const POLL: Duration = Duration::from_millis(2);
pub(crate) const FOCUS_POLL: Duration = Duration::from_millis(16);
const RESCAN_MICROSECONDS: u64 = 1_000_000;
const CAPTURE_MICROSECONDS: u64 = 50_000;

const BUTTONS: [(u16, u32); 14] = [
    (XINPUT_GAMEPAD_START, 0x1),
    (XINPUT_GAMEPAD_BACK, 0x2),
    (XINPUT_GAMEPAD_A, 0x4),
    (XINPUT_GAMEPAD_B, 0x8),
    (XINPUT_GAMEPAD_X, 0x10),
    (XINPUT_GAMEPAD_Y, 0x20),
    (XINPUT_GAMEPAD_DPAD_UP, 0x40),
    (XINPUT_GAMEPAD_DPAD_DOWN, 0x80),
    (XINPUT_GAMEPAD_DPAD_LEFT, 0x100),
    (XINPUT_GAMEPAD_DPAD_RIGHT, 0x200),
    (XINPUT_GAMEPAD_LEFT_SHOULDER, 0x400),
    (XINPUT_GAMEPAD_RIGHT_SHOULDER, 0x800),
    (XINPUT_GAMEPAD_LEFT_THUMB, 0x1000),
    (XINPUT_GAMEPAD_RIGHT_THUMB, 0x2000),
];

#[derive(Default)]
pub(crate) struct Poller {
    connected: [bool; SLOTS],
    rescan_at: [u64; SLOTS],
    polled_at: u64,
    capture: Capture,
}

impl Poller {
    pub(crate) fn sample(&mut self) -> Vec<(usize, Option<GamepadState>)> {
        let now = clock::microseconds();
        let mut samples = Vec::new();
        for port in 0..SLOTS {
            if !self.connected[port] && now < self.rescan_at[port] {
                continue;
            }
            let sample = sample(port);
            self.connected[port] = sample.is_some();
            if sample.is_none() {
                self.rescan_at[port] = clock::microseconds().saturating_add(RESCAN_MICROSECONDS);
            }
            samples.push((port, sample));
        }
        samples
    }

    pub(crate) fn elapsed(&mut self) -> u64 {
        let now = clock::microseconds();
        let previous = std::mem::replace(&mut self.polled_at, now);
        if previous == 0 {
            0
        } else {
            now.saturating_sub(previous)
        }
    }

    pub(crate) fn pause(&self) -> Duration {
        if self.connected.contains(&true) {
            return POLL;
        }
        let next = self.rescan_at.iter().copied().min().unwrap_or(0);
        Duration::from_micros(next.saturating_sub(clock::microseconds())).max(POLL)
    }

    pub(crate) fn capture(&mut self, window: Option<HWND>) {
        self.capture.update(window);
    }
}

#[derive(Default)]
struct Capture {
    active: bool,
    checked_at: u64,
}

impl Capture {
    fn update(&mut self, window: Option<HWND>) {
        let Some(window) = window else {
            self.release();
            return;
        };
        let now = clock::microseconds();
        if self.active && now.saturating_sub(self.checked_at) < CAPTURE_MICROSECONDS {
            return;
        }
        self.checked_at = now;
        let Some(area) = client_area(window) else {
            self.release();
            return;
        };
        let mut current = RECT::default();
        unsafe { GetClipCursor(&mut current) };
        let same = (current.left, current.top, current.right, current.bottom)
            == (area.left, area.top, area.right, area.bottom);
        if same || unsafe { ClipCursor(&area) } != 0 {
            self.active = true;
        }
    }

    fn release(&mut self) {
        if std::mem::take(&mut self.active) {
            unsafe { ClipCursor(ptr::null()) };
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.release();
    }
}

pub(crate) fn foreground_window() -> Option<HWND> {
    let window = unsafe { GetForegroundWindow() };
    if window.is_null() {
        return None;
    }
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(window, &mut owner) };
    (owner == unsafe { GetCurrentProcessId() }).then_some(window)
}

pub(crate) fn pointer_inside_window() -> bool {
    let Some(area) = foreground_window().and_then(|window| {
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return None;
        }
        let target = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
        (target == window)
            .then(|| client_area(window))
            .flatten()
            .map(|area| (area, point))
    }) else {
        return false;
    };
    let (area, point) = area;
    (area.left..area.right).contains(&point.x) && (area.top..area.bottom).contains(&point.y)
}

fn client_area(window: HWND) -> Option<RECT> {
    let mut client = RECT::default();
    let mut origin = POINT::default();
    let located = unsafe {
        GetClientRect(window, &mut client) != 0 && ClientToScreen(window, &mut origin) != 0
    };
    (located && client.right > 0 && client.bottom > 0).then(|| RECT {
        left: origin.x,
        top: origin.y,
        right: origin.x + client.right,
        bottom: origin.y + client.bottom,
    })
}

fn sample(port: usize) -> Option<GamepadState> {
    let mut state = XINPUT_STATE::default();
    let index = u32::try_from(port).ok()?;
    (unsafe { XInputGetState(index, &mut state) } == ERROR_SUCCESS).then(|| convert(&state.Gamepad))
}

pub(crate) fn vibrate(port: usize, rumble: RumbleParams) {
    let speed = |value: f32| (value * f32::from(u16::MAX)).round() as u16;
    let vibration = XINPUT_VIBRATION {
        wLeftMotorSpeed: speed(rumble.low_frequency),
        wRightMotorSpeed: speed(rumble.high_frequency),
    };
    if let Ok(index) = u32::try_from(port) {
        unsafe { XInputSetState(index, &vibration) };
    }
}

fn convert(pad: &XINPUT_GAMEPAD) -> GamepadState {
    let trigger = |value: u8| f32::from(value) / 255.0;
    let axis = |value: i16| (f32::from(value) / 32767.0).max(-1.0);
    GamepadState {
        buttons: BUTTONS
            .iter()
            .filter(|(host, _)| pad.wButtons & host != 0)
            .fold(0, |buttons, (_, guest)| buttons | guest),
        left_trigger: trigger(pad.bLeftTrigger),
        right_trigger: trigger(pad.bRightTrigger),
        left_x: axis(pad.sThumbLX),
        left_y: axis(pad.sThumbLY),
        right_x: axis(pad.sThumbRX),
        right_y: axis(pad.sThumbRY),
    }
}
