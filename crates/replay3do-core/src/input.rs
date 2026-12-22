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
            p.buttons |= button;
            p.connected = true;
        }
    }

    pub fn release(&mut self, port: usize, button: u16) {
        if let Some(p) = self.ports.get_mut(port) {
            p.buttons &= !button;
        }
    }

    pub fn read(&self, _offset: u32) -> u32 {
        self.ports
            .get(self.selected)
            .map(|p| p.buttons as u32)
            .unwrap_or(0xF0)
    }

    pub fn write(&mut self, offset: u32, value: u32) {
        if offset < 0x2000 {
            self.selected = ((value >> 16) & 1) as usize;
        }
    }
}
