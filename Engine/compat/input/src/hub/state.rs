use std::{sync::Arc, time::Duration};

use super::{
    HISTORY, HOST_POLL, State,
    callbacks::{Delivery, Target, enqueue},
};
use crate::{
    abi::{FOCUS_SUPPRESSES_BACKGROUND, GamepadState, RumbleParams, STATUS_ACTIVE},
    clock,
    device::DeviceCore,
    reading::ReadingData,
};

impl State {
    pub(super) fn host_pause(&self) -> Duration {
        if self.slots.iter().any(|slot| slot.connected) {
            return HOST_POLL;
        }
        let now = clock::microseconds();
        let next = self
            .slots
            .iter()
            .map(|slot| slot.rescan_at)
            .min()
            .unwrap_or(now);
        Duration::from_micros(next.saturating_sub(now)).max(HOST_POLL)
    }

    pub(super) fn suppressed(&self) -> bool {
        !self.focused && self.policy & FOCUS_SUPPRESSES_BACKGROUND != 0
    }

    pub(super) fn effective(&self, slot: usize) -> GamepadState {
        if self.suppressed() {
            GamepadState::NEUTRAL
        } else {
            self.slots[slot].host
        }
    }

    pub(super) fn stamp(&mut self) -> u64 {
        self.last_timestamp = clock::microseconds().max(self.last_timestamp);
        self.last_timestamp
    }

    pub(super) fn record(&mut self, slot: usize, gamepad: GamepadState) {
        let timestamp = self.stamp();
        self.sequence += 1;
        let device = self.slots[slot].device.clone();
        let reading = Arc::new(ReadingData {
            sequence: self.sequence,
            timestamp,
            device,
            gamepad,
        });
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(Arc::clone(&reading));
        self.slots[slot].recorded = gamepad;
        for registration in &mut self.registrations {
            if !registration.accepts(&reading.device) {
                continue;
            }
            let Target::Reading {
                function,
                threshold,
                delivered,
            } = &mut registration.target
            else {
                continue;
            };
            let last = &mut delivered[slot];
            let changed = last.is_none_or(|previous| {
                *threshold <= 0.0
                    || previous.buttons != gamepad.buttons
                    || previous.analog_distance(&gamepad) > *threshold
            });
            if changed {
                *last = Some(gamepad);
                let delivery = Delivery::Reading {
                    token: registration.token,
                    function: *function,
                    context: registration.context,
                    reading: Arc::clone(&reading),
                };
                enqueue(&mut self.pending, &mut self.overrun, delivery);
            }
        }
    }

    pub(super) fn set_status(&mut self, slot: usize, current: u32) {
        let device = self.slots[slot].device.clone();
        let previous = device.core().replace_status(current);
        if previous == current {
            return;
        }
        let timestamp = self.stamp();
        for registration in &self.registrations {
            let Target::Device { function, filter } = registration.target else {
                continue;
            };
            if registration.accepts(&device) && (current ^ previous) & filter != 0 {
                let delivery = Delivery::Device {
                    token: registration.token,
                    function,
                    context: registration.context,
                    device: device.clone(),
                    timestamp,
                    current,
                    previous,
                };
                enqueue(&mut self.pending, &mut self.overrun, delivery);
            }
        }
    }

    pub(super) fn observe(&mut self, slot: usize, gamepad: GamepadState) {
        self.slots[slot].host = gamepad;
        if !self.slots[slot].connected {
            let entry = &mut self.slots[slot];
            entry.connected = true;
            entry.seen = true;
            entry.requested = RumbleParams::OFF;
            self.set_status(slot, STATUS_ACTIVE);
            let effective = self.effective(slot);
            self.record(slot, effective);
            return;
        }
        let effective = self.effective(slot);
        if effective != self.slots[slot].recorded {
            self.record(slot, effective);
        }
    }

    pub(super) fn disconnect(&mut self, slot: usize) {
        if !self.slots[slot].connected {
            return;
        }
        if self.slots[slot].recorded != GamepadState::NEUTRAL {
            self.record(slot, GamepadState::NEUTRAL);
        }
        let entry = &mut self.slots[slot];
        entry.connected = false;
        entry.host = GamepadState::NEUTRAL;
        entry.requested = RumbleParams::OFF;
        self.set_status(slot, 0);
    }

    pub(super) fn refresh(&mut self) {
        for slot in 0..self.slots.len() {
            let effective = self.effective(slot);
            if self.slots[slot].connected && effective != self.slots[slot].recorded {
                self.record(slot, effective);
            }
        }
    }

    pub(super) fn matches(
        reading: &ReadingData,
        kind: u32,
        device: Option<&Arc<DeviceCore>>,
    ) -> bool {
        reading.kind() & kind != 0
            && device.is_none_or(|device| Arc::ptr_eq(reading.device.core(), device))
    }

    pub(super) fn active(&self, token: u64) -> bool {
        self.registrations
            .iter()
            .any(|registration| registration.token == token && !registration.stopped)
    }

    pub(super) fn take_overrun(&mut self, token: u64) -> bool {
        let position = self.overrun.iter().position(|&flagged| flagged == token);
        position
            .map(|index| self.overrun.swap_remove(index))
            .is_some()
    }

    pub(super) fn allocate_token(&mut self) -> u64 {
        self.next_token += 1;
        self.next_token
    }
}
