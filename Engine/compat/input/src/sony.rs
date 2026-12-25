use crate::abi::{GamepadState, RumbleParams};

const VENDOR: u16 = 0x054c;
const OUTPUT_SEED: u8 = 0xa2;
const WIRELESS_OUTPUT_BYTES: usize = 78;
const CHECKSUM_BYTES: usize = 4;
const ADAPTER_STATUS: usize = 31;
const ADAPTER_EMPTY: u8 = 0x4;

const HAT: [u32; 8] = [0x40, 0x240, 0x200, 0x280, 0x80, 0x180, 0x100, 0x140];
const FACE: [(u8, u32); 4] = [(0x10, 0x10), (0x20, 0x4), (0x40, 0x8), (0x80, 0x20)];
const SHOULDERS: [(u8, u32); 6] = [
    (0x1, 0x400),
    (0x2, 0x800),
    (0x10, 0x2),
    (0x20, 0x1),
    (0x40, 0x1000),
    (0x80, 0x2000),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Model {
    DualShock4,
    DualShock4Adapter,
    DualSense,
}

struct Layout {
    start: usize,
    face: usize,
    triggers: usize,
}

impl Model {
    pub(crate) fn find(vendor: u16, product: u16) -> Option<Self> {
        match (vendor, product) {
            (VENDOR, 0x05c4 | 0x09cc) => Some(Self::DualShock4),
            (VENDOR, 0x0ba0) => Some(Self::DualShock4Adapter),
            (VENDOR, 0x0ce6 | 0x0df2) => Some(Self::DualSense),
            _ => None,
        }
    }

    fn layout(self, identifier: u8, wireless: bool) -> Option<Layout> {
        let compact = |start| Layout {
            start,
            face: 4,
            triggers: 7,
        };
        let extended = |start| Layout {
            start,
            face: 7,
            triggers: 4,
        };
        match (self, identifier, wireless) {
            (Self::DualSense, 0x01, false) => Some(extended(1)),
            (Self::DualSense, 0x31, true) => Some(extended(2)),
            (Self::DualShock4, 0x11..=0x19, true) => Some(compact(3)),
            (_, 0x01, _) => Some(compact(1)),
            _ => None,
        }
    }

    pub(crate) fn decode(self, report: &[u8], wireless: bool) -> Option<Option<GamepadState>> {
        let layout = self.layout(*report.first()?, wireless)?;
        let body: &[u8; 9] = report.get(layout.start..)?.first_chunk()?;
        if self == Self::DualShock4Adapter && report.get(ADAPTER_STATUS)? & ADAPTER_EMPTY != 0 {
            return Some(None);
        }
        let (face, shoulders) = (body[layout.face], body[layout.face + 1]);
        let pressed = |value: u8, map: &[(u8, u32)]| {
            map.iter()
                .filter(|(bit, _)| value & bit != 0)
                .fold(0, |buttons, (_, guest)| buttons | guest)
        };
        let hat = HAT.get(usize::from(face & 0xf)).copied().unwrap_or(0);
        let trigger = |index: usize| f32::from(body[layout.triggers + index]) / 255.0;
        Some(Some(GamepadState {
            buttons: hat | pressed(face, &FACE) | pressed(shoulders, &SHOULDERS),
            left_trigger: trigger(0),
            right_trigger: trigger(1),
            left_x: axis(body[0]),
            left_y: -axis(body[1]),
            right_x: axis(body[2]),
            right_y: -axis(body[3]),
        }))
    }

    pub(crate) fn encode(self, rumble: RumbleParams, wireless: bool, sequence: u8) -> Vec<u8> {
        let speed = |value: f32| (value * 255.0).round() as u8;
        let strong = speed(rumble.low_frequency);
        let weak = speed(rumble.high_frequency);
        let mut report = match (self, wireless) {
            (Self::DualSense, false) => {
                let mut report = vec![0; 48];
                report[..5].copy_from_slice(&[0x02, 0x03, 0x00, weak, strong]);
                return report;
            }
            (_, false) => {
                let mut report = vec![0; 32];
                report[..6].copy_from_slice(&[0x05, 0x01, 0x00, 0x00, weak, strong]);
                return report;
            }
            (Self::DualSense, true) => {
                let mut report = vec![0; WIRELESS_OUTPUT_BYTES];
                let header = [0x31, sequence << 4, 0x10, 0x03, 0x00, weak, strong];
                report[..7].copy_from_slice(&header);
                report
            }
            (_, true) => {
                let mut report = vec![0; WIRELESS_OUTPUT_BYTES];
                let header = [0x11, 0xc0, 0x20, 0xf1, 0x04, 0x00, weak, strong];
                report[..8].copy_from_slice(&header);
                report
            }
        };
        let covered = WIRELESS_OUTPUT_BYTES - CHECKSUM_BYTES;
        let checksum = checksum(&report[..covered]);
        report[covered..].copy_from_slice(&checksum.to_le_bytes());
        report
    }
}

fn axis(value: u8) -> f32 {
    ((f32::from(value) - 128.0) / 127.0).max(-1.0)
}

fn checksum(report: &[u8]) -> u32 {
    let update = |state: u32, byte: &u8| {
        (0..8).fold(state ^ u32::from(*byte), |state, _| {
            let carry = if state & 1 != 0 { 0xedb8_8320 } else { 0 };
            state >> 1 ^ carry
        })
    };
    !report.iter().fold(update(u32::MAX, &OUTPUT_SEED), update)
}
