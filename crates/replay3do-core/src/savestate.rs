//! Versioned save-state format.
//!
//! The payload is a bincode-encoded [`SaveState`] preceded by a magic header
//! and a format version. Media is stored as paths plus the selected index and
//! is reopened on load; copyrighted disc data is never embedded in a state.

use std::path::PathBuf;

use bincode::Options;
use replay3do_clio::Clio;
use replay3do_cpu::Arm60;
use replay3do_madam::Madam;
use serde::{Deserialize, Serialize};

use crate::bus::{DeviceBus, ResetKind};
use crate::cdrom::Cdrom;
use crate::nvram::Nvram;

pub const STATE_MAGIC: &[u8; 5] = b"R3DOS";
pub const STATE_VERSION: u32 = 3;
/// Upper bound for a save state payload (defends against crafted lengths).
pub const MAX_STATE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("not a RePlay3DO save state")]
    BadMagic,
    #[error("unsupported save state version {0} (this build supports {STATE_VERSION})")]
    BadVersion(u32),
    #[error("corrupt save state: {0}")]
    Corrupt(String),
    #[error("save state i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("media referenced by the save state is unavailable: {0}")]
    Media(String),
}

/// Serializable snapshot of the machine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveState {
    pub version: u32,
    pub cpu: Arm60,
    pub ram: Vec<u8>,
    pub rom_crc32: u32,
    pub nvram: Nvram,
    pub madam: Madam,
    pub clio: Clio,
    pub cdrom: Cdrom,
    pub reset_request: Option<ResetKind>,
    pub rom_overlay: bool,
    pub media_paths: Vec<PathBuf>,
    pub media_index: Option<usize>,
    pub media_ejected: bool,
    pub media_selection: usize,
    pub swap_policy: String,
    pub frames: u64,
    pub input_buttons: [u16; 2],
    pub input_selected: usize,
}

impl SaveState {
    pub fn from_bus(bus: &DeviceBus, cpu: &Arm60, frames: u64, rom_crc32: u32) -> Self {
        Self {
            version: STATE_VERSION,
            cpu: cpu.clone(),
            ram: bus.ram.clone(),
            rom_crc32,
            nvram: bus.nvram.clone(),
            madam: bus.madam.clone(),
            clio: bus.clio.clone(),
            cdrom: bus.cdrom.clone(),
            reset_request: bus.reset_request,
            rom_overlay: bus.rom_overlay,
            media_paths: bus.media.labels().into_iter().map(PathBuf::from).collect(),
            media_index: bus.media.current_index(),
            media_ejected: !bus.media.has_disc(),
            media_selection: bus.media.media_selection(),
            swap_policy: bus.media.policy().as_str().to_string(),
            frames,
            input_buttons: [bus.input.ports[0].buttons, bus.input.ports[1].buttons],
            input_selected: bus.input.selected,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(STATE_MAGIC);
        out.extend_from_slice(&STATE_VERSION.to_le_bytes());
        out.extend_from_slice(
            &bincode::serialize(self).expect("save state serialization cannot fail"),
        );
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StateError> {
        if bytes.len() < 9 || &bytes[..5] != STATE_MAGIC {
            return Err(StateError::BadMagic);
        }
        let version = u32::from_le_bytes(bytes[5..9].try_into().unwrap());
        if version != STATE_VERSION {
            return Err(StateError::BadVersion(version));
        }
        let options = bincode::DefaultOptions::new()
            .with_fixint_encoding()
            .with_limit(MAX_STATE_BYTES);
        let state: SaveState = options
            .deserialize(&bytes[9..])
            .map_err(|e| StateError::Corrupt(e.to_string()))?;
        state.validate()?;
        Ok(state)
    }

    /// Reject states whose fixed-size device buffers do not match the
    /// emulator layout (a short vector would otherwise panic later).
    pub fn validate(&self) -> Result<(), StateError> {
        let check = |name: &str, got: usize, want: usize| -> Result<(), StateError> {
            if got == want {
                Ok(())
            } else {
                Err(StateError::Corrupt(format!(
                    "{name} has {got} entries, expected {want}"
                )))
            }
        };
        check("ram", self.ram.len(), crate::bus::RAM_SIZE)?;
        check("nvram", self.nvram.data.len(), crate::nvram::NVRAM_SIZE)?;
        check(
            "madam.regs",
            self.madam.regs.len(),
            replay3do_madam::MADAM_REGISTER_COUNT,
        )?;
        check(
            "madam.plut",
            self.madam.plut.len(),
            replay3do_madam::PLUT_ENTRIES,
        )?;
        check(
            "madam.framebuffer",
            self.madam.framebuffer.len(),
            replay3do_madam::MAX_WIDTH * replay3do_madam::MAX_HEIGHT,
        )?;
        check(
            "clio.regs",
            self.clio.regs.len(),
            replay3do_clio::CLIO_REG_COUNT,
        )?;
        check(
            "dsp.imem",
            self.clio.dsp.imem.len(),
            replay3do_dsp::IMEM_WORDS,
        )?;
        check(
            "dsp.dmem",
            self.clio.dsp.dmem.len(),
            replay3do_dsp::DMEM_WORDS,
        )?;
        Ok(())
    }
}

/// Write a state file atomically (temp file then rename).
pub fn write_state(path: &std::path::Path, state: &SaveState) -> Result<(), StateError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, state.encode())?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

pub fn read_state(path: &std::path::Path) -> Result<SaveState, StateError> {
    // Reject oversized files before loading them into memory.
    let len = std::fs::metadata(path)?.len();
    if len > MAX_STATE_BYTES + 9 {
        return Err(StateError::Corrupt(format!(
            "state file is {len} bytes, limit is {}",
            MAX_STATE_BYTES + 9
        )));
    }
    let bytes = std::fs::read(path)?;
    SaveState::decode(&bytes)
}
