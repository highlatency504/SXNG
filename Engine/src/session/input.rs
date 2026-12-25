use std::{collections::BTreeMap, fmt, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::document;

pub const INPUT_PROFILE_VARIABLE: &str = "SXNG_INPUT_PROFILE";
const MAX_CODE_BYTES: usize = 24;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Control {
    A,
    B,
    X,
    Y,
    LeftBumper,
    RightBumper,
    LeftTrigger,
    RightTrigger,
    View,
    Menu,
    LeftStick,
    RightStick,
    Up,
    Down,
    Left,
    Right,
    MoveUp,
    MoveDown,
    MoveLeft,
    MoveRight,
}

impl Control {
    pub const BUTTONS: [Self; 16] = [
        Self::A,
        Self::B,
        Self::X,
        Self::Y,
        Self::LeftBumper,
        Self::RightBumper,
        Self::LeftTrigger,
        Self::RightTrigger,
        Self::View,
        Self::Menu,
        Self::LeftStick,
        Self::RightStick,
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
    ];
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StickCurve {
    #[default]
    Linear,
    Precise,
    Fast,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct StickProfile {
    pub dead_zone: u8,
    pub outer_zone: u8,
    pub curve: StickCurve,
    pub invert_x: bool,
    pub invert_y: bool,
}

impl Default for StickProfile {
    fn default() -> Self {
        Self {
            dead_zone: 0,
            outer_zone: 100,
            curve: StickCurve::Linear,
            invert_x: false,
            invert_y: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TriggerProfile {
    pub start: u8,
    pub end: u8,
}

impl Default for TriggerProfile {
    fn default() -> Self {
        Self { start: 0, end: 100 }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct VibrationProfile {
    pub grips: u8,
    pub triggers: u8,
}

impl Default for VibrationProfile {
    fn default() -> Self {
        Self {
            grips: 100,
            triggers: 100,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct MouseProfile {
    pub sensitivity: u16,
    pub invert_y: bool,
}

impl Default for MouseProfile {
    fn default() -> Self {
        Self {
            sensitivity: 100,
            invert_y: false,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct InputProfile {
    pub buttons: BTreeMap<Control, Option<Control>>,
    pub swap_sticks: bool,
    pub left_stick: StickProfile,
    pub right_stick: StickProfile,
    pub left_trigger: TriggerProfile,
    pub right_trigger: TriggerProfile,
    pub vibration: VibrationProfile,
    pub keys: BTreeMap<Control, Option<String>>,
    pub mouse: MouseProfile,
}

impl InputProfile {
    pub fn load(path: &Path) -> Result<Self, InputProfileError> {
        document::load::<Self>(path)
            .and_then(|profile| profile.ok_or_else(|| "the document does not exist".to_owned()))
            .and_then(Self::validated)
            .map_err(InputProfileError)
    }

    pub fn parse(text: &str) -> Result<Self, InputProfileError> {
        serde_json::from_str::<Map<String, Value>>(text)
            .and_then(|fields| serde_json::from_value::<Self>(Value::Object(fields)))
            .map_err(|error| error.to_string())
            .and_then(Self::validated)
            .map_err(InputProfileError)
    }

    pub fn ignored_keys(&self) -> Vec<&str> {
        self.keys
            .values()
            .flatten()
            .map(String::as_str)
            .filter(|code| InputCode::parse(code).is_none())
            .collect()
    }

    fn validated(self) -> Result<Self, String> {
        let button = |control: &Control| Control::BUTTONS.contains(control);
        if !self
            .buttons
            .iter()
            .all(|(target, source)| button(target) && source.as_ref().is_none_or(button))
        {
            return Err("buttons accepts only controller buttons".to_owned());
        }
        for stick in [&self.left_stick, &self.right_stick] {
            if stick.dead_zone > 50 || !(60..=100).contains(&stick.outer_zone) {
                return Err("stick zones must be 0 to 50 and 60 to 100".to_owned());
            }
        }
        for trigger in [&self.left_trigger, &self.right_trigger] {
            if trigger.start > 50 || !(60..=100).contains(&trigger.end) {
                return Err("trigger ranges must be 0 to 50 and 60 to 100".to_owned());
            }
        }
        if self.vibration.grips > 100 || self.vibration.triggers > 100 {
            return Err("vibration must be 0 to 100".to_owned());
        }
        if !(10..=400).contains(&self.mouse.sensitivity) {
            return Err("mouse sensitivity must be 10 to 400".to_owned());
        }
        if !self.keys.values().flatten().all(|code| {
            (1..=MAX_CODE_BYTES).contains(&code.len())
                && code.bytes().all(|byte| byte.is_ascii_alphanumeric())
        }) {
            return Err("keys accepts only input code names".to_owned());
        }
        Ok(self)
    }
}

#[derive(Debug)]
pub struct InputProfileError(String);

impl fmt::Display for InputProfileError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "input profile: {}", self.0)
    }
}

impl std::error::Error for InputProfileError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputCode {
    Key(u16),
    Mouse(u8),
    WheelUp,
    WheelDown,
}

impl InputCode {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "WheelUp" => return Some(Self::WheelUp),
            "WheelDown" => return Some(Self::WheelDown),
            _ => {}
        }
        if let Some(button) = name.strip_prefix("Mouse") {
            return match button.parse::<u8>() {
                Ok(index) if index < 5 && button.len() == 1 => Some(Self::Mouse(index)),
                _ => None,
            };
        }
        SCAN_CODES
            .iter()
            .find(|(code, _)| *code == name)
            .map(|(_, scan)| Self::Key(*scan))
    }
}

const SCAN_CODES: [(&str, u16); 113] = [
    ("Escape", 0x01),
    ("Digit1", 0x02),
    ("Digit2", 0x03),
    ("Digit3", 0x04),
    ("Digit4", 0x05),
    ("Digit5", 0x06),
    ("Digit6", 0x07),
    ("Digit7", 0x08),
    ("Digit8", 0x09),
    ("Digit9", 0x0a),
    ("Digit0", 0x0b),
    ("Minus", 0x0c),
    ("Equal", 0x0d),
    ("Backspace", 0x0e),
    ("Tab", 0x0f),
    ("KeyQ", 0x10),
    ("KeyW", 0x11),
    ("KeyE", 0x12),
    ("KeyR", 0x13),
    ("KeyT", 0x14),
    ("KeyY", 0x15),
    ("KeyU", 0x16),
    ("KeyI", 0x17),
    ("KeyO", 0x18),
    ("KeyP", 0x19),
    ("BracketLeft", 0x1a),
    ("BracketRight", 0x1b),
    ("Enter", 0x1c),
    ("ControlLeft", 0x1d),
    ("KeyA", 0x1e),
    ("KeyS", 0x1f),
    ("KeyD", 0x20),
    ("KeyF", 0x21),
    ("KeyG", 0x22),
    ("KeyH", 0x23),
    ("KeyJ", 0x24),
    ("KeyK", 0x25),
    ("KeyL", 0x26),
    ("Semicolon", 0x27),
    ("Quote", 0x28),
    ("Backquote", 0x29),
    ("ShiftLeft", 0x2a),
    ("Backslash", 0x2b),
    ("KeyZ", 0x2c),
    ("KeyX", 0x2d),
    ("KeyC", 0x2e),
    ("KeyV", 0x2f),
    ("KeyB", 0x30),
    ("KeyN", 0x31),
    ("KeyM", 0x32),
    ("Comma", 0x33),
    ("Period", 0x34),
    ("Slash", 0x35),
    ("ShiftRight", 0x36),
    ("NumpadMultiply", 0x37),
    ("AltLeft", 0x38),
    ("Space", 0x39),
    ("CapsLock", 0x3a),
    ("F1", 0x3b),
    ("F2", 0x3c),
    ("F3", 0x3d),
    ("F4", 0x3e),
    ("F5", 0x3f),
    ("F6", 0x40),
    ("F7", 0x41),
    ("F8", 0x42),
    ("F9", 0x43),
    ("F10", 0x44),
    ("Pause", 0x45),
    ("ScrollLock", 0x46),
    ("Numpad7", 0x47),
    ("Numpad8", 0x48),
    ("Numpad9", 0x49),
    ("NumpadSubtract", 0x4a),
    ("Numpad4", 0x4b),
    ("Numpad5", 0x4c),
    ("Numpad6", 0x4d),
    ("NumpadAdd", 0x4e),
    ("Numpad1", 0x4f),
    ("Numpad2", 0x50),
    ("Numpad3", 0x51),
    ("Numpad0", 0x52),
    ("NumpadDecimal", 0x53),
    ("IntlBackslash", 0x56),
    ("F11", 0x57),
    ("F12", 0x58),
    ("NumpadEqual", 0x59),
    ("IntlRo", 0x73),
    ("Convert", 0x79),
    ("NonConvert", 0x7b),
    ("IntlYen", 0x7d),
    ("NumpadComma", 0x7e),
    ("NumpadEnter", 0xe01c),
    ("ControlRight", 0xe01d),
    ("NumpadDivide", 0xe035),
    ("PrintScreen", 0xe037),
    ("AltRight", 0xe038),
    ("NumLock", 0xe045),
    ("Home", 0xe047),
    ("ArrowUp", 0xe048),
    ("PageUp", 0xe049),
    ("ArrowLeft", 0xe04b),
    ("ArrowRight", 0xe04d),
    ("End", 0xe04f),
    ("ArrowDown", 0xe050),
    ("PageDown", 0xe051),
    ("Insert", 0xe052),
    ("Delete", 0xe053),
    ("MetaLeft", 0xe05b),
    ("MetaRight", 0xe05c),
    ("ContextMenu", 0xe05d),
    ("BrowserBack", 0xe06a),
    ("BrowserForward", 0xe069),
];
