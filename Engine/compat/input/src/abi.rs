use std::ffi::c_void;

use windows_sys::core::GUID;

pub(crate) const IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
pub(crate) const GAME_INPUT: GUID = GUID::from_u128(0x11be2a7e_4254_445a_9c09_ffc40f006918);
pub(crate) const READING: GUID = GUID::from_u128(0x2156947a_e1fa_4de0_a30b_d812931dbd8d);
pub(crate) const DEVICE: GUID = GUID::from_u128(0x31dd86fb_4c1b_408a_868f_439b3cd47125);

pub(crate) const DEVICE_DISCONNECTED: i32 = 0x838a_0001_u32 as i32;
pub(crate) const DEVICE_NOT_FOUND: i32 = 0x838a_0002_u32 as i32;
pub(crate) const READING_NOT_FOUND: i32 = 0x838a_0003_u32 as i32;
pub(crate) const REFERENCE_READING_TOO_OLD: i32 = 0x838a_0004_u32 as i32;
pub(crate) const TIMESTAMP_OUT_OF_RANGE: i32 = 0x838a_0005_u32 as i32;
pub(crate) const ILLEGAL_METHOD_CALL: i32 = 0x8000_000e_u32 as i32;
pub(crate) const WAIT_TIMEOUT: i32 = 0x8007_05b4_u32 as i32;

pub(crate) fn is_interface(iid: &GUID, expected: &GUID) -> bool {
    iid.data1 == expected.data1
        && iid.data2 == expected.data2
        && iid.data3 == expected.data3
        && iid.data4 == expected.data4
}

pub(crate) const KIND_GAMEPAD: u32 = 0x0004_0000;
pub(crate) const GAMEPAD_BUTTONS: u32 = 0x3fff;
pub(crate) const STATUS_ACTIVE: u32 = 0x7;
pub(crate) const FOCUS_POLICIES: u32 = 0x3f;
pub(crate) const FOCUS_SUPPRESSES_BACKGROUND: u32 = 0x3;
pub(crate) const RUMBLE_MOTORS: u32 = 0xf;
pub(crate) const RUMBLE_HOST_MOTORS: u32 = 0x3;
pub(crate) const ENUMERATE_ASYNC: u32 = 1;
pub(crate) const ENUMERATE_BLOCKING: u32 = 2;
pub(crate) const FAMILY_VIRTUAL: i32 = -1;
pub(crate) const FAMILY_XBOX360: i32 = 2;
pub(crate) const BATTERY_UNKNOWN: i32 = -1;

pub(crate) const MOUSE_STATE_BYTES: usize = 40;
pub(crate) const MOTION_STATE_BYTES: usize = 68;
pub(crate) const ARCADE_STICK_STATE_BYTES: usize = 4;
pub(crate) const FLIGHT_STICK_STATE_BYTES: usize = 24;
pub(crate) const RACING_WHEEL_STATE_BYTES: usize = 28;
pub(crate) const UI_NAVIGATION_STATE_BYTES: usize = 4;

pub(crate) type Out = *mut *mut c_void;
pub(crate) type DeviceId = [u8; 32];
pub(crate) type ReadingCallback = unsafe extern "system" fn(u64, *mut c_void, *mut c_void, bool);
pub(crate) type DeviceCallback =
    unsafe extern "system" fn(u64, *mut c_void, *mut c_void, u64, u32, u32);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct GamepadState {
    pub(crate) buttons: u32,
    pub(crate) left_trigger: f32,
    pub(crate) right_trigger: f32,
    pub(crate) left_x: f32,
    pub(crate) left_y: f32,
    pub(crate) right_x: f32,
    pub(crate) right_y: f32,
}

impl GamepadState {
    pub(crate) const NEUTRAL: Self = Self {
        buttons: 0,
        left_trigger: 0.0,
        right_trigger: 0.0,
        left_x: 0.0,
        left_y: 0.0,
        right_x: 0.0,
        right_y: 0.0,
    };

    pub(crate) fn is_valid(&self) -> bool {
        let unit = |value: f32| (0.0..=1.0).contains(&value);
        let signed = |value: f32| (-1.0..=1.0).contains(&value);
        self.buttons & !GAMEPAD_BUTTONS == 0
            && unit(self.left_trigger)
            && unit(self.right_trigger)
            && [self.left_x, self.left_y, self.right_x, self.right_y]
                .into_iter()
                .all(signed)
    }

    pub(crate) fn analog_distance(&self, other: &Self) -> f32 {
        [
            self.left_trigger - other.left_trigger,
            self.right_trigger - other.right_trigger,
            self.left_x - other.left_x,
            self.left_y - other.left_y,
            self.right_x - other.right_x,
            self.right_y - other.right_y,
        ]
        .into_iter()
        .fold(0.0, |largest, delta| largest.max(delta.abs()))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct RumbleParams {
    pub(crate) low_frequency: f32,
    pub(crate) high_frequency: f32,
    pub(crate) left_trigger: f32,
    pub(crate) right_trigger: f32,
}

impl RumbleParams {
    pub(crate) const OFF: Self = Self {
        low_frequency: 0.0,
        high_frequency: 0.0,
        left_trigger: 0.0,
        right_trigger: 0.0,
    };

    pub(crate) fn clamped(self) -> Self {
        let clamp = |value: f32| {
            if value.is_nan() {
                0.0
            } else {
                value.clamp(0.0, 1.0)
            }
        };
        Self {
            low_frequency: clamp(self.low_frequency),
            high_frequency: clamp(self.high_frequency),
            left_trigger: clamp(self.left_trigger),
            right_trigger: clamp(self.right_trigger),
        }
    }

    pub(crate) fn masked(self, motors: u32) -> Self {
        let keep = |bit: u32, value: f32| if motors & bit != 0 { value } else { 0.0 };
        Self {
            low_frequency: keep(0x1, self.low_frequency),
            high_frequency: keep(0x2, self.high_frequency),
            left_trigger: keep(0x4, self.left_trigger),
            right_trigger: keep(0x8, self.right_trigger),
        }
    }
}

#[repr(C)]
pub(crate) struct BatteryState {
    pub(crate) charge_rate: f32,
    pub(crate) max_charge_rate: f32,
    pub(crate) remaining_capacity: f32,
    pub(crate) full_charge_capacity: f32,
    pub(crate) status: i32,
}

#[repr(C)]
pub(crate) struct InputString {
    pub(crate) size_in_bytes: u32,
    pub(crate) code_point_count: u32,
    pub(crate) data: *const u8,
}

#[repr(C)]
pub(crate) struct Usage {
    pub(crate) page: u16,
    pub(crate) id: u16,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct Version {
    pub(crate) major: u16,
    pub(crate) minor: u16,
    pub(crate) build: u16,
    pub(crate) revision: u16,
}

#[repr(C)]
pub(crate) struct GamepadInfo {
    pub(crate) labels: [i32; 14],
}

#[repr(C)]
pub(crate) struct DeviceInfo {
    pub(crate) info_size: u32,
    pub(crate) vendor_id: u16,
    pub(crate) product_id: u16,
    pub(crate) revision_number: u16,
    pub(crate) interface_number: u8,
    pub(crate) collection_number: u8,
    pub(crate) usage: Usage,
    pub(crate) hardware_version: Version,
    pub(crate) firmware_version: Version,
    pub(crate) device_id: DeviceId,
    pub(crate) device_root_id: DeviceId,
    pub(crate) device_family: i32,
    pub(crate) capabilities: u32,
    pub(crate) supported_input: u32,
    pub(crate) supported_rumble_motors: u32,
    pub(crate) report_and_control_counts: [u32; 12],
    pub(crate) report_and_control_info: [*const c_void; 12],
    pub(crate) gamepad_info: *const GamepadInfo,
    pub(crate) racing_wheel_info: *const c_void,
    pub(crate) ui_navigation_info: *const c_void,
    pub(crate) force_feedback_motor_info: *const c_void,
    pub(crate) haptic_feedback_motor_info: *const c_void,
    pub(crate) display_name: *const InputString,
    pub(crate) device_strings: *const InputString,
    pub(crate) device_descriptor_data: *const c_void,
    pub(crate) supported_system_buttons: u32,
}

pub(crate) static XBOX_GAMEPAD_LABELS: GamepadInfo = GamepadInfo {
    labels: [4, 5, 7, 8, 9, 10, 11, 12, 13, 14, 15, 18, 17, 20],
};

const _: () = {
    use std::mem::{align_of, offset_of};
    assert!(size_of::<GamepadState>() == 28);
    assert!(size_of::<RumbleParams>() == 16);
    assert!(size_of::<BatteryState>() == 20);
    assert!(size_of::<InputString>() == 16);
    assert!(size_of::<GamepadInfo>() == 56);
    assert!(size_of::<DeviceInfo>() == 328 && align_of::<DeviceInfo>() == 8);
    assert!(offset_of!(DeviceInfo, usage) == 12);
    assert!(offset_of!(DeviceInfo, hardware_version) == 16);
    assert!(offset_of!(DeviceInfo, device_id) == 32);
    assert!(offset_of!(DeviceInfo, device_root_id) == 64);
    assert!(offset_of!(DeviceInfo, device_family) == 96);
    assert!(offset_of!(DeviceInfo, supported_input) == 104);
    assert!(offset_of!(DeviceInfo, supported_rumble_motors) == 108);
    assert!(offset_of!(DeviceInfo, report_and_control_counts) == 112);
    assert!(offset_of!(DeviceInfo, report_and_control_info) == 160);
    assert!(offset_of!(DeviceInfo, gamepad_info) == 256);
    assert!(offset_of!(DeviceInfo, display_name) == 296);
    assert!(offset_of!(DeviceInfo, device_descriptor_data) == 312);
    assert!(offset_of!(DeviceInfo, supported_system_buttons) == 320);
};
