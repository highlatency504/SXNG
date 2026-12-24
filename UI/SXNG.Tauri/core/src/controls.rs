use crate::presets::{PresetSettings, Presets};
use crate::storage::{LauncherError, Result, write};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const INPUT_CODE_LIMIT: usize = 24;
const INPUT_PROFILE: &str = "launcher-input-profile.json";

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PadButton {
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
}

impl PadButton {
    pub const ALL: [Self; 16] = [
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

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyTarget {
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
pub struct StickSettings {
    pub dead_zone: u8,
    pub outer_zone: u8,
    pub curve: StickCurve,
    pub invert_x: bool,
    pub invert_y: bool,
}

impl Default for StickSettings {
    fn default() -> Self {
        Self {
            dead_zone: 10,
            outer_zone: 98,
            curve: StickCurve::Linear,
            invert_x: false,
            invert_y: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TriggerSettings {
    pub start: u8,
    pub end: u8,
}

impl Default for TriggerSettings {
    fn default() -> Self {
        Self { start: 5, end: 100 }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct VibrationSettings {
    pub grips: u8,
    pub triggers: u8,
}

impl Default for VibrationSettings {
    fn default() -> Self {
        Self {
            grips: 100,
            triggers: 100,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct MouseSettings {
    pub sensitivity: u16,
    pub invert_y: bool,
}

impl Default for MouseSettings {
    fn default() -> Self {
        Self {
            sensitivity: 100,
            invert_y: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ControlSettings {
    pub buttons: BTreeMap<PadButton, Option<PadButton>>,
    pub swap_sticks: bool,
    pub left_stick: StickSettings,
    pub right_stick: StickSettings,
    pub left_trigger: TriggerSettings,
    pub right_trigger: TriggerSettings,
    pub vibration: VibrationSettings,
    pub keys: BTreeMap<KeyTarget, Option<String>>,
    pub mouse: MouseSettings,
}

impl Default for ControlSettings {
    fn default() -> Self {
        let keys = [
            (KeyTarget::A, "Space"),
            (KeyTarget::B, "KeyC"),
            (KeyTarget::X, "KeyR"),
            (KeyTarget::Y, "KeyF"),
            (KeyTarget::LeftBumper, "KeyQ"),
            (KeyTarget::RightBumper, "KeyE"),
            (KeyTarget::LeftTrigger, "Mouse2"),
            (KeyTarget::RightTrigger, "Mouse0"),
            (KeyTarget::View, "Tab"),
            (KeyTarget::Menu, "Escape"),
            (KeyTarget::LeftStick, "ShiftLeft"),
            (KeyTarget::RightStick, "Mouse1"),
            (KeyTarget::Up, "ArrowUp"),
            (KeyTarget::Down, "ArrowDown"),
            (KeyTarget::Left, "ArrowLeft"),
            (KeyTarget::Right, "ArrowRight"),
            (KeyTarget::MoveUp, "KeyW"),
            (KeyTarget::MoveDown, "KeyS"),
            (KeyTarget::MoveLeft, "KeyA"),
            (KeyTarget::MoveRight, "KeyD"),
        ];
        Self {
            buttons: PadButton::ALL
                .into_iter()
                .map(|button| (button, Some(button)))
                .collect(),
            swap_sticks: false,
            left_stick: StickSettings::default(),
            right_stick: StickSettings::default(),
            left_trigger: TriggerSettings::default(),
            right_trigger: TriggerSettings::default(),
            vibration: VibrationSettings::default(),
            keys: keys
                .into_iter()
                .map(|(target, code)| (target, Some(code.into())))
                .collect(),
            mouse: MouseSettings::default(),
        }
    }
}

impl PresetSettings for ControlSettings {
    const DOCUMENT: &'static str = "launcher-control-presets.json";
    const LOCK: &'static str = "launcher-control-presets.lock";
    const FORMAT: &'static str = "sxng-control-preset";

    fn validate(&self) -> Result<()> {
        let sticks = [&self.left_stick, &self.right_stick]
            .iter()
            .all(|stick| stick.dead_zone <= 50 && (60..=100).contains(&stick.outer_zone));
        let triggers = [&self.left_trigger, &self.right_trigger]
            .iter()
            .all(|trigger| trigger.start <= 50 && (60..=100).contains(&trigger.end));
        let vibration = self.vibration.grips <= 100 && self.vibration.triggers <= 100;
        let mouse = (10..=400).contains(&self.mouse.sensitivity);
        let keys = self.keys.values().flatten().all(|code| {
            (1..=INPUT_CODE_LIMIT).contains(&code.len())
                && code.bytes().all(|byte| byte.is_ascii_alphanumeric())
        });
        if sticks && triggers && vibration && mouse && keys {
            Ok(())
        } else {
            Err(LauncherError(
                "A controller setting is outside its supported range.".into(),
            ))
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InputProfile {
    schema_version: u32,
    #[serde(flatten)]
    settings: ControlSettings,
}

pub(crate) fn publish_input_profile(root: &Path, installation: Uuid) -> Result<PathBuf> {
    let settings = Presets::<ControlSettings>::new(root)
        .load()?
        .for_installation(installation);
    let profile = InputProfile {
        schema_version: 1,
        settings,
    };
    write(root, INPUT_PROFILE, &profile)?;
    Ok(root.join(INPUT_PROFILE))
}
