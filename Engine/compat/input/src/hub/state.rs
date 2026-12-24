use sxng_engine::session::InputCode;

use super::{
    HISTORY, Slot, State,
    callbacks::{Delivery, Target, enqueue},
};
use crate::{
    abi::{FOCUS_SUPPRESSES_BACKGROUND, GamepadState, RumbleParams, STATUS_ACTIVE},
    clock, hid, host,
    mapping::merge,
    reading::{ReadingData, ReadingRef},
};

const DESK_SLOT: usize = 0;

impl State {
    pub(super) fn has_focus(&self) -> bool {
        self.focused && self.foreground
    }

    pub(super) fn suppressed(&self) -> bool {
        !self.has_focus() && self.policy & FOCUS_SUPPRESSES_BACKGROUND != 0
    }

    pub(super) fn set_foreground(&mut self, foreground: bool) {
        if self.foreground != foreground {
            self.foreground = foreground;
            self.focus_changed();
        }
    }

    pub(super) fn focus_changed(&mut self) {
        if !self.has_focus()
            && let Some(desk) = &mut self.desk
        {
            desk.release();
            self.sync(DESK_SLOT);
        }
        self.refresh();
    }

    pub(super) fn attach(&mut self, port: usize, sample: Option<GamepadState>) {
        let external = port >= host::SLOTS;
        let wired = |slot: &Slot| slot.port.is_some_and(|port| port < host::SLOTS);
        let sample = sample.filter(|_| !external || !self.slots.iter().any(wired));
        let known = self.slots.iter().position(|slot| slot.port == Some(port));
        if known.is_none() && sample.is_some() && !external {
            for other in (host::SLOTS..host::SLOTS + hid::PADS).rev() {
                self.attach(other, None);
            }
        }
        let slot = match known {
            Some(slot) => slot,
            None if sample.is_none() => return,
            None if self.desk.is_some() || external => {
                let free = |slot: &Slot| slot.port.is_none() && slot.pad.is_none();
                let Some(free) = self.slots.iter().position(free) else {
                    return;
                };
                free
            }
            None => port,
        };
        let entry = &mut self.slots[slot];
        if entry.pad.is_some() != sample.is_some() {
            entry.applied = RumbleParams::OFF;
        }
        entry.port = sample.is_some().then_some(port);
        entry.pad = sample;
        self.sync(slot);
    }

    pub(super) fn press(&mut self, events: &[(InputCode, bool)], inside: bool) {
        if events.is_empty() || !self.has_focus() {
            return;
        }
        let (Some(desk), Some(mapping)) = (&mut self.desk, &self.mapping) else {
            return;
        };
        for (code, down) in events {
            desk.press(*code, *down, inside || desk.engaged(), mapping);
        }
        self.sync(DESK_SLOT);
    }

    pub(super) fn advance(&mut self, elapsed: u64) {
        if let (Some(desk), Some(mapping)) = (&mut self.desk, &self.mapping) {
            desk.advance(elapsed, mapping);
            self.sync(DESK_SLOT);
        }
    }

    pub(super) fn sync(&mut self, slot: usize) {
        let pad = self.slots[slot].pad.map(|pad| match &self.mapping {
            Some(mapping) => mapping.pad(&pad),
            None => pad,
        });
        let desk = match (&self.desk, &self.mapping) {
            (Some(desk), Some(mapping)) if slot == DESK_SLOT => Some(desk.output(mapping)),
            _ => None,
        };
        let state = match (pad, desk) {
            (Some(pad), Some(desk)) => Some(merge(&pad, &desk)),
            (pad, desk) => pad.or(desk),
        };
        match state {
            Some(state) => self.observe(slot, state),
            None => self.disconnect(slot),
        }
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
        let entry = &mut self.slots[slot];
        let reading = ReadingRef::new(ReadingData {
            sequence: self.sequence,
            timestamp,
            device: entry.device.clone(),
            gamepad,
        });
        if entry.history.len() == HISTORY
            && let Some(evicted) = entry.history.pop_front()
        {
            entry.evicted = evicted.sequence;
        }
        entry.history.push_back(reading.clone());
        entry.recorded = gamepad;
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
                    reading: reading.clone(),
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

    fn observe(&mut self, slot: usize, gamepad: GamepadState) {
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

    fn disconnect(&mut self, slot: usize) {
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
