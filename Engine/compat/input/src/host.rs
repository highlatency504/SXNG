use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    UI::Input::XboxController::{
        XINPUT_GAMEPAD, XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_BACK,
        XINPUT_GAMEPAD_DPAD_DOWN, XINPUT_GAMEPAD_DPAD_LEFT, XINPUT_GAMEPAD_DPAD_RIGHT,
        XINPUT_GAMEPAD_DPAD_UP, XINPUT_GAMEPAD_LEFT_SHOULDER, XINPUT_GAMEPAD_LEFT_THUMB,
        XINPUT_GAMEPAD_RIGHT_SHOULDER, XINPUT_GAMEPAD_RIGHT_THUMB, XINPUT_GAMEPAD_START,
        XINPUT_GAMEPAD_X, XINPUT_GAMEPAD_Y, XINPUT_STATE, XINPUT_VIBRATION, XInputGetState,
        XInputSetState,
    },
};

use crate::abi::{GamepadState, RumbleParams};

pub(crate) const SLOTS: usize = 4;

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

pub(crate) fn sample(slot: usize) -> Option<GamepadState> {
    let mut state = XINPUT_STATE::default();
    let index = u32::try_from(slot).ok()?;
    (unsafe { XInputGetState(index, &mut state) } == ERROR_SUCCESS).then(|| convert(&state.Gamepad))
}

pub(crate) fn vibrate(slot: usize, rumble: RumbleParams) {
    let speed = |value: f32| (value * f32::from(u16::MAX)).round() as u16;
    let vibration = XINPUT_VIBRATION {
        wLeftMotorSpeed: speed(rumble.low_frequency),
        wRightMotorSpeed: speed(rumble.high_frequency),
    };
    if let Ok(index) = u32::try_from(slot) {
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
