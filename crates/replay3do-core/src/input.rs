//! Controller input state and player-bus (pbus) packet FIFO.
//!
//! The 3DO pad is read through the SPORT serial port. This initial
//! implementation exposes a simple register model: a port is selected by a
//! write to the SPORT window and reads return the button bitmask of the
//! selected port. Exact shift-register timing is a known issue.
//!
//! Pad state also feeds the player-bus packet consumed by MADAM DMA8. The
//! joypad bit layout follows the published player-bus device format
//! (`pbus.txt`): byte 0 carries the embedded `0x80` ID plus down/up/right/
//! left/A, byte 1 carries B/C/P/X/right-trigger/left-trigger. Packets are
//! queued in [`InputState::pbus_fifo`] and terminated with `0xFF` end-of-chain
//! padding to a word boundary; non-joypad device types are not modelled.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// Upper bound on queued player-bus bytes per input poll.
const PBUS_MAX_BYTES: usize = 256;
/// Player-bus end-of-chain / idle-line byte.
const PBUS_END_CHAIN: u8 = 0xFF;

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

/// Both controller ports plus the selected source and pbus packet FIFO.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InputState {
    pub ports: [PadState; 2],
    pub selected: usize,
    /// Player-bus bytes queued for the next DMA8 transfer, derived from
    /// `ports`. Volatile per-frame input state: excluded from serialization
    /// and rebuilt on state restore.
    #[serde(skip)]
    pub pbus_fifo: VecDeque<u8>,
}

/// Encode the two-byte player-bus joypad packet from RePlay3DO's button mask.
///
/// Bit positions follow the player-bus joypad layout (`pbus.txt`):
/// * byte 0: `0x80` embedded ID bit, two unused zero bits, down, up, right,
///   left, A (bits 4..0);
/// * byte 1: B, C, P, X, right trigger, left trigger (bits 7..2), two unused
///   zero bits.
///
/// Current legacy-mask translation places `PAD_START` in the P wire position
/// (bit 5) and `PAD_P` in the X wire position (bit 4); the naming/semantic
/// correspondence of these legacy flags is not independently confirmed.
/// `PAD_X`, `PAD_Y` and `PAD_Z` are currently ignored by this translation,
/// even though the packet has an X wire bit; that frontend mapping remains an
/// explicit follow-up rather than a hardware claim.
fn joypad_packet(buttons: u16) -> [u8; 2] {
    let b0 = 0x80
        | (((buttons & PAD_DOWN) != 0) as u8) << 4
        | (((buttons & PAD_UP) != 0) as u8) << 3
        | (((buttons & PAD_RIGHT) != 0) as u8) << 2
        | (((buttons & PAD_LEFT) != 0) as u8) << 1
        | (((buttons & PAD_A) != 0) as u8);
    let b1 = (((buttons & PAD_B) != 0) as u8) << 7
        | (((buttons & PAD_C) != 0) as u8) << 6
        | (((buttons & PAD_START) != 0) as u8) << 5
        | (((buttons & PAD_P) != 0) as u8) << 4
        | (((buttons & PAD_R1) != 0) as u8) << 3
        | (((buttons & PAD_L1) != 0) as u8) << 2;
    [b0, b1]
}

impl InputState {
    pub fn new() -> Self {
        let mut state = Self {
            ports: [
                PadState {
                    connected: true,
                    buttons: 0,
                },
                PadState::default(),
            ],
            selected: 0,
            pbus_fifo: VecDeque::new(),
        };
        state.refresh_pbus();
        state
    }

    /// Rebuild the player-bus FIFO from the currently connected pads.
    ///
    /// Each connected port contributes one joypad packet, followed by at
    /// least one `0xFF` end-of-chain byte and enough `0xFF` padding to reach
    /// a four-byte word boundary (the DMA8 reads words). With no connected
    /// port the FIFO stays empty and DMA8's 0xFF idle-line fill supplies the
    /// whole transfer.
    pub fn refresh_pbus(&mut self) {
        self.pbus_fifo.clear();
        for port in &self.ports {
            if !port.connected {
                continue;
            }
            let [b0, b1] = joypad_packet(port.buttons);
            if self.pbus_fifo.len() + 2 <= PBUS_MAX_BYTES {
                self.pbus_fifo.push_back(b0);
                self.pbus_fifo.push_back(b1);
            }
        }
        if !self.pbus_fifo.is_empty() {
            loop {
                if self.pbus_fifo.len() >= PBUS_MAX_BYTES {
                    break;
                }
                self.pbus_fifo.push_back(PBUS_END_CHAIN);
                if self.pbus_fifo.len() & 3 == 0 {
                    break;
                }
            }
        }
    }

    /// Empty the player-bus FIFO (reset / unplugged control port).
    pub fn reset_pbus(&mut self) {
        self.pbus_fifo.clear();
    }

    /// Pop the next byte queued for DMA8, or `None` when the FIFO is empty.
    pub fn pop_pbus_byte(&mut self) -> Option<u8> {
        self.pbus_fifo.pop_front()
    }

    /// Number of bytes currently queued for DMA8.
    pub fn pbus_len(&self) -> usize {
        self.pbus_fifo.len()
    }

    pub fn set_buttons(&mut self, port: usize, buttons: u16) {
        if let Some(p) = self.ports.get_mut(port) {
            p.buttons = buttons;
            p.connected = true;
            self.refresh_pbus();
        }
    }

    pub fn press(&mut self, port: usize, button: u16) {
        if let Some(p) = self.ports.get_mut(port) {
            if button != 0 {
                p.connected = true;
            }
            p.buttons |= button;
            self.refresh_pbus();
        }
    }

    pub fn release(&mut self, port: usize, button: u16) {
        if let Some(p) = self.ports.get_mut(port) {
            p.buttons &= !button;
            self.refresh_pbus();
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

    #[test]
    fn pbus_joypad_packet_layout_matches_the_player_bus_format() {
        assert_eq!(
            joypad_packet(0),
            [0x80, 0x00],
            "embedded ID bit 0x80, all other bits clear"
        );
        assert_eq!(
            joypad_packet(PAD_DOWN | PAD_UP | PAD_RIGHT | PAD_LEFT | PAD_A),
            [0x80 | 0x1F, 0x00]
        );
        assert_eq!(
            joypad_packet(PAD_B | PAD_C | PAD_START | PAD_P | PAD_R1 | PAD_L1),
            [0x80, 0xFC]
        );
        assert_eq!(
            joypad_packet(PAD_X | PAD_Y | PAD_Z),
            [0x80, 0x00],
            "buttons outside the standard joypad packet are ignored"
        );
    }

    #[test]
    fn pbus_fifo_pads_to_word_boundary_and_rebuilds_on_input_change() {
        let mut input = InputState::new();
        // One connected joypad: two packet bytes plus two 0xFF end-chain bytes.
        assert_eq!(input.pbus_len(), 4);
        assert_eq!(
            Vec::from(input.pbus_fifo.clone()),
            vec![0x80, 0x00, 0xFF, 0xFF]
        );
        input.set_buttons(0, PAD_DOWN | PAD_B);
        assert_eq!(
            Vec::from(input.pbus_fifo.clone()),
            vec![0x90, 0x80, 0xFF, 0xFF]
        );
        // Two connected joypads: 4 packet bytes plus one full 0xFF end word.
        input.set_buttons(1, PAD_A | PAD_START);
        assert_eq!(input.pbus_len(), 8);
        assert_eq!(
            Vec::from(input.pbus_fifo.clone()),
            vec![0x90, 0x80, 0x81, 0x20, 0xFF, 0xFF, 0xFF, 0xFF]
        );
        input.refresh_pbus();
        assert_eq!(input.pbus_len(), 8, "refresh must not duplicate bytes");
        input.reset_pbus();
        assert_eq!(input.pbus_len(), 0, "reset empties the FIFO");
        input.ports[0].connected = false;
        input.ports[1].connected = false;
        input.refresh_pbus();
        assert_eq!(
            input.pbus_len(),
            0,
            "no connected port leaves an empty FIFO"
        );
    }

    #[test]
    fn press_and_release_refresh_the_pbus_packet() {
        let mut input = InputState::new();
        input.press(0, PAD_A);
        assert_eq!(
            Vec::from(input.pbus_fifo.clone()),
            vec![0x81, 0x00, 0xFF, 0xFF]
        );
        input.release(0, PAD_A);
        assert_eq!(
            Vec::from(input.pbus_fifo.clone()),
            vec![0x80, 0x00, 0xFF, 0xFF]
        );
    }
}
