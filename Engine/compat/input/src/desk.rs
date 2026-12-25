use std::f32::consts::FRAC_1_SQRT_2;

use sxng_engine::session::{Control, InputCode};

use crate::{
    abi::GamepadState,
    mapping::{self, Mapping},
};

const SMOOTHING_MICROSECONDS: f32 = 16_000.0;
const FULL_SPEED: f32 = 2_000.0;
const STILL: f32 = 0.01;
const NOTCH_MICROSECONDS: u64 = 80_000;
const NOTCH_LIMIT: u64 = 4;
const WHEEL_DELTA: i32 = 120;

#[derive(Default)]
pub(crate) struct Desk {
    held: Vec<InputCode>,
    wheel: [u64; 2],
    wheel_remainder: i32,
    travel: (f32, f32),
    deflection: (f32, f32),
    engaged: bool,
}

impl Desk {
    pub(crate) fn engaged(&self) -> bool {
        self.engaged
    }

    pub(crate) fn release(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn press(&mut self, code: InputCode, down: bool, inside: bool, mapping: &Mapping) {
        if !mapping.keys().iter().any(|(bound, _)| *bound == code) {
            return;
        }
        if !down {
            self.held.retain(|held| *held != code);
        } else if inside && !self.held.contains(&code) {
            self.held.push(code);
            self.engaged = true;
        }
    }

    pub(crate) fn travel(&mut self, dx: i32, dy: i32) {
        if self.engaged {
            self.travel.0 += dx as f32;
            self.travel.1 += dy as f32;
        }
    }

    pub(crate) fn turn_wheel(&mut self, delta: i32) {
        if !self.engaged || delta == 0 {
            return;
        }
        if self.wheel_remainder.signum() != delta.signum() {
            self.wheel_remainder = 0;
        }
        let total = self.wheel_remainder.saturating_add(delta);
        self.wheel_remainder = total % WHEEL_DELTA;
        let notches = u64::from((total / WHEEL_DELTA).unsigned_abs());
        let remaining = &mut self.wheel[usize::from(delta < 0)];
        *remaining = remaining
            .saturating_add(notches.saturating_mul(NOTCH_MICROSECONDS))
            .min(NOTCH_LIMIT * NOTCH_MICROSECONDS);
    }

    pub(crate) fn advance(&mut self, elapsed: u64, mapping: &Mapping) {
        if elapsed == 0 {
            return;
        }
        for remaining in &mut self.wheel {
            *remaining = remaining.saturating_sub(elapsed);
        }
        let travel = std::mem::take(&mut self.travel);
        if travel == (0.0, 0.0) && self.deflection == (0.0, 0.0) {
            return;
        }
        let pointer = mapping.pointer();
        let elapsed = elapsed as f32;
        let weight = 1.0 - (-elapsed / SMOOTHING_MICROSECONDS).exp();
        let gain = pointer.scale * 1_000_000.0 / (elapsed * FULL_SPEED);
        let follow = |current: f32, counts: f32| current + (counts * gain - current) * weight;
        let vertical = if pointer.invert_y {
            travel.1
        } else {
            -travel.1
        };
        let next = (
            follow(self.deflection.0, travel.0),
            follow(self.deflection.1, vertical),
        );
        let distance = next.0.hypot(next.1);
        self.deflection = if distance < STILL {
            (0.0, 0.0)
        } else if distance > 1.0 {
            (next.0 / distance, next.1 / distance)
        } else {
            next
        };
    }

    pub(crate) fn output(&self, mapping: &Mapping) -> GamepadState {
        let active = |control: Control| {
            mapping
                .keys()
                .iter()
                .any(|(code, target)| *target == control && self.pressed(*code))
        };
        let axis = |positive: Control, negative: Control| {
            f32::from(i8::from(active(positive)) - i8::from(active(negative)))
        };
        let x = axis(Control::MoveRight, Control::MoveLeft);
        let y = axis(Control::MoveUp, Control::MoveDown);
        let length = if x != 0.0 && y != 0.0 {
            FRAC_1_SQRT_2
        } else {
            1.0
        };
        let trigger = |control: Control| f32::from(u8::from(active(control)));
        GamepadState {
            buttons: mapping
                .keys()
                .iter()
                .filter(|(code, _)| self.pressed(*code))
                .fold(0, |buttons, (_, control)| buttons | mapping::bit(*control)),
            left_trigger: trigger(Control::LeftTrigger),
            right_trigger: trigger(Control::RightTrigger),
            left_x: x * length,
            left_y: y * length,
            right_x: self.deflection.0.clamp(-1.0, 1.0),
            right_y: self.deflection.1.clamp(-1.0, 1.0),
        }
    }

    fn pressed(&self, code: InputCode) -> bool {
        let notch = |remaining: u64| {
            remaining
                .checked_sub(1)
                .is_some_and(|left| left % NOTCH_MICROSECONDS >= NOTCH_MICROSECONDS / 2)
        };
        match code {
            InputCode::WheelUp => notch(self.wheel[0]),
            InputCode::WheelDown => notch(self.wheel[1]),
            code => self.held.contains(&code),
        }
    }
}
