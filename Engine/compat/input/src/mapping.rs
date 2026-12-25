use std::env;

use sxng_engine::session::{
    Control, INPUT_PROFILE_VARIABLE, InputCode, InputProfile, StickCurve, StickProfile,
    TriggerProfile,
};

use crate::abi::{GamepadState, RumbleParams};

const PRESSED: f32 = 0.5;
const BUTTONS: [(Control, u32); 14] = [
    (Control::Menu, 0x1),
    (Control::View, 0x2),
    (Control::A, 0x4),
    (Control::B, 0x8),
    (Control::X, 0x10),
    (Control::Y, 0x20),
    (Control::Up, 0x40),
    (Control::Down, 0x80),
    (Control::Left, 0x100),
    (Control::Right, 0x200),
    (Control::LeftBumper, 0x400),
    (Control::RightBumper, 0x800),
    (Control::LeftStick, 0x1000),
    (Control::RightStick, 0x2000),
];

pub(crate) struct Mapping {
    profile: InputProfile,
    keys: Vec<(InputCode, Control)>,
}

pub(crate) struct Pointer {
    pub(crate) scale: f32,
    pub(crate) invert_y: bool,
}

impl Mapping {
    pub(crate) fn from_environment() -> Result<Option<Self>, ()> {
        let Some(text) = env::var_os(INPUT_PROFILE_VARIABLE) else {
            return Ok(None);
        };
        let profile = InputProfile::parse(text.to_str().ok_or(())?).map_err(|_| ())?;
        let keys = profile
            .keys
            .iter()
            .filter_map(|(control, code)| Some((InputCode::parse(code.as_deref()?)?, *control)))
            .collect();
        Ok(Some(Self { profile, keys }))
    }

    pub(crate) fn keys(&self) -> &[(InputCode, Control)] {
        &self.keys
    }

    pub(crate) fn pointer(&self) -> Pointer {
        Pointer {
            scale: f32::from(self.profile.mouse.sensitivity) / 100.0,
            invert_y: self.profile.mouse.invert_y,
        }
    }

    pub(crate) fn pad(&self, input: &GamepadState) -> GamepadState {
        let value = |target: Control| {
            let source = self.profile.buttons.get(&target).copied();
            source
                .unwrap_or(Some(target))
                .map_or(0.0, |source| level(input, source))
        };
        let left = (input.left_x, input.left_y);
        let right = (input.right_x, input.right_y);
        let (left, right) = if self.profile.swap_sticks {
            (right, left)
        } else {
            (left, right)
        };
        let (left_x, left_y) = stick(left, &self.profile.left_stick);
        let (right_x, right_y) = stick(right, &self.profile.right_stick);
        GamepadState {
            buttons: BUTTONS
                .iter()
                .filter(|(control, _)| value(*control) >= PRESSED)
                .fold(0, |buttons, (_, bit)| buttons | bit),
            left_trigger: trigger(value(Control::LeftTrigger), &self.profile.left_trigger),
            right_trigger: trigger(value(Control::RightTrigger), &self.profile.right_trigger),
            left_x,
            left_y,
            right_x,
            right_y,
        }
    }

    pub(crate) fn rumble(&self, requested: RumbleParams) -> RumbleParams {
        let grips = f32::from(self.profile.vibration.grips) / 100.0;
        let triggers = f32::from(self.profile.vibration.triggers) / 100.0;
        RumbleParams {
            low_frequency: requested.low_frequency * grips,
            high_frequency: requested.high_frequency * grips,
            left_trigger: requested.left_trigger * triggers,
            right_trigger: requested.right_trigger * triggers,
        }
    }
}

pub(crate) fn bit(control: Control) -> u32 {
    BUTTONS
        .iter()
        .find(|(button, _)| *button == control)
        .map_or(0, |(_, bit)| *bit)
}

pub(crate) fn merge(pad: &GamepadState, desk: &GamepadState) -> GamepadState {
    let (left_x, left_y) = farther((pad.left_x, pad.left_y), (desk.left_x, desk.left_y));
    let (right_x, right_y) = farther((pad.right_x, pad.right_y), (desk.right_x, desk.right_y));
    GamepadState {
        buttons: pad.buttons | desk.buttons,
        left_trigger: pad.left_trigger.max(desk.left_trigger),
        right_trigger: pad.right_trigger.max(desk.right_trigger),
        left_x,
        left_y,
        right_x,
        right_y,
    }
}

fn farther(first: (f32, f32), second: (f32, f32)) -> (f32, f32) {
    if second.0.hypot(second.1) > first.0.hypot(first.1) {
        second
    } else {
        first
    }
}

fn level(input: &GamepadState, source: Control) -> f32 {
    match source {
        Control::LeftTrigger => input.left_trigger,
        Control::RightTrigger => input.right_trigger,
        button if input.buttons & bit(button) != 0 => 1.0,
        _ => 0.0,
    }
}

fn trigger(value: f32, profile: &TriggerProfile) -> f32 {
    let start = f32::from(profile.start) / 100.0;
    let end = f32::from(profile.end) / 100.0;
    ((value - start) / (end - start)).clamp(0.0, 1.0)
}

fn stick((x, y): (f32, f32), profile: &StickProfile) -> (f32, f32) {
    let distance = x.hypot(y);
    if distance == 0.0 {
        return (0.0, 0.0);
    }
    let inner = f32::from(profile.dead_zone) / 100.0;
    let outer = f32::from(profile.outer_zone) / 100.0;
    let exponent = match profile.curve {
        StickCurve::Linear => 1.0,
        StickCurve::Precise => 1.8,
        StickCurve::Fast => 0.6,
    };
    let response = ((distance - inner) / (outer - inner))
        .clamp(0.0, 1.0)
        .powf(exponent);
    let axis = |value: f32, inverted: bool| {
        let output = (value * response / distance).clamp(-1.0, 1.0);
        if inverted { -output } else { output }
    };
    (axis(x, profile.invert_x), axis(y, profile.invert_y))
}
