//! Controller input state.
//!
//! The 3DO pad is read through the SPORT serial port. This initial
//! implementation exposes a simple register model: a port is selected by a
//! write to the SPORT window and reads return the button bitmask of the
//! selected port. Exact shift-register timing is a known issue.

use serde::{Deserialize, Serialize};

pub const PAD_UP: u16 = 1 << 0;
pub const PAD_DOWN: u16 = 1 << 1;
pub const PAD_LEFT: u16 = 1 << 2;
pub const PAD_RIGHT: u16 = 1 << 3;
pub const PAD_A: u16 = 1 << 4;
pub const PAD_B: u16 = 1 << 5;
pub const PAD_C: u16 = 1 << 6;
pub const PAD_START: u16 = 1 << 7;
pub const PAD_X: u16 = 1 << 8;
pub const PAD_Y: u16 = 1 << 9;
pub const PAD_Z: u16 = 1 << 10;
pub const PAD_L1: u16 = 1 << 11;
pub const PAD_R1: u16 = 1 << 12;
pub const PAD_P: u16 = 1 << 13;

/// State of one controller port.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PadState {
    pub connected: bool,
    pub buttons: u16,
}

/// Both controller ports plus the selected source.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InputState {
    pub ports: [PadState; 2],
    pub selected: usize,
}

impl InputState {
    pub fn new() -> Self {
        Self {
            ports: [
                PadState {
                    connected: true,
                    buttons: 0,
                },
                PadState::default(),
            ],
            selected: 0,
        }
    }

    pub fn set_buttons(&mut self, port: usize, buttons: u16) {
        if let Some(p) = self.ports.get_mut(port) {
            p.buttons = buttons;
            p.connected = true;
        }
    }

    pub fn press(&mut self, port: usize, button: u16) {
        if let Some(p) = self.ports.get_mut(port) {
            if button != 0 {
                p.connected = true;
            }
            p.buttons |= button;
        }
    }

    pub fn release(&mut self, port: usize, button: u16) {
        if let Some(p) = self.ports.get_mut(port) {
            p.buttons &= !button;
        }
    }

    pub fn read(&self, _offset: u32) -> u32 {
        match self.ports.get(self.selected) {
            // A disconnected port has no button state; do not report the
            // bits left over from before it was unplugged.
            Some(p) if p.connected => p.buttons as u32,
            Some(_) => 0,
            None => 0xF0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32) {
        if offset < 0x2000 {
            self.selected = ((value >> 16) & 1) as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_BUTTONS: [u16; 14] = [
        PAD_UP, PAD_DOWN, PAD_LEFT, PAD_RIGHT, PAD_A, PAD_B, PAD_C, PAD_START, PAD_X, PAD_Y, PAD_Z,
        PAD_L1, PAD_R1, PAD_P,
    ];

    #[test]
    fn every_button_is_a_distinct_bit() {
        let mut seen = 0u16;
        for button in ALL_BUTTONS {
            assert_eq!(button.count_ones(), 1, "{button:#x} is not a single bit");
            assert_eq!(seen & button, 0, "{button:#x} overlaps another button");
            seen |= button;
        }
        assert_eq!(seen.count_ones(), ALL_BUTTONS.len() as u32);
    }

    #[test]
    fn press_and_release_transitions() {
        let mut input = InputState::new();
        input.press(0, PAD_A);
        assert_eq!(input.ports[0].buttons, PAD_A);
        input.press(0, PAD_B);
        assert_eq!(input.ports[0].buttons, PAD_A | PAD_B);
        input.release(0, PAD_A);
        assert_eq!(input.ports[0].buttons, PAD_B);
        input.release(0, PAD_B);
        assert_eq!(input.ports[0].buttons, 0);
    }

    #[test]
    fn opposite_directions_are_independent() {
        let mut input = InputState::new();
        input.press(0, PAD_UP);
        input.press(0, PAD_DOWN);
        assert_eq!(input.ports[0].buttons, PAD_UP | PAD_DOWN);
        input.release(0, PAD_UP);
        assert_eq!(input.ports[0].buttons, PAD_DOWN);
        input.press(0, PAD_LEFT);
        input.press(0, PAD_RIGHT);
        assert_eq!(
            input.ports[0].buttons,
            PAD_DOWN | PAD_LEFT | PAD_RIGHT,
            "directions must not cancel each other"
        );
    }

    #[test]
    fn set_buttons_replaces_the_state_and_connects_the_port() {
        let mut input = InputState::new();
        assert!(!input.ports[1].connected);
        input.set_buttons(1, PAD_START | PAD_C);
        assert!(input.ports[1].connected);
        assert_eq!(input.ports[1].buttons, PAD_START | PAD_C);
        input.set_buttons(1, PAD_X);
        assert_eq!(input.ports[1].buttons, PAD_X);
    }

    #[test]
    fn press_connects_a_port_but_empty_press_and_release_do_not() {
        let mut input = InputState::new();
        input.press(1, 0);
        assert!(!input.ports[1].connected);
        input.press(1, PAD_A);
        assert!(input.ports[1].connected);
        input.ports[1].connected = false;
        input.release(1, PAD_A);
        assert!(!input.ports[1].connected);
        assert_eq!(input.ports[1].buttons, 0);
    }

    #[test]
    fn read_reports_the_selected_port() {
        let mut input = InputState::new();
        input.set_buttons(0, PAD_A);
        input.set_buttons(1, PAD_B);
        assert_eq!(input.read(0), PAD_A as u32);
        input.write(0, 1 << 16);
        assert_eq!(input.selected, 1);
        assert_eq!(input.read(0), PAD_B as u32);
        input.write(0, 0);
        assert_eq!(input.selected, 0);
        assert_eq!(input.read(0), PAD_A as u32);
    }

    #[test]
    fn read_ignores_stale_bits_of_a_disconnected_pad() {
        let mut input = InputState::new();
        input.ports[1].buttons = PAD_A | PAD_START;
        input.write(0, 1 << 16);
        assert!(!input.ports[1].connected);
        assert_eq!(input.read(0), 0);
    }

    #[test]
    fn write_outside_the_sport_window_does_not_select() {
        let mut input = InputState::new();
        input.write(0x2000, 1 << 16);
        assert_eq!(input.selected, 0);
        input.write(0x1FFF, 1 << 16);
        assert_eq!(input.selected, 1);
    }

    #[test]
    fn out_of_range_port_access_is_ignored() {
        let mut input = InputState::new();
        input.press(9, PAD_A);
        input.release(9, PAD_A);
        input.set_buttons(9, PAD_B);
        assert_eq!(input.ports[0].buttons, 0);
        assert_eq!(input.ports[1].buttons, 0);
    }
}
