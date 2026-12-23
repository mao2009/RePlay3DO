//! Versioned save-state format.
//!
//! The payload is a postcard-encoded [`SaveState`] preceded by a magic header
//! and a format version. Media is stored as paths plus the selected index and
//! is reopened on load; copyrighted disc data is never embedded in a state.

use std::path::PathBuf;

use replay3do_clio::Clio;
use replay3do_cpu::Arm60;
use replay3do_madam::Madam;
use serde::{Deserialize, Serialize};

use crate::bus::{DeviceBus, ResetKind};
use crate::cdrom::Cdrom;
use crate::nvram::Nvram;

pub const STATE_MAGIC: &[u8; 5] = b"R3DOS";
pub const STATE_VERSION: u32 = 4;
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
            &postcard::to_allocvec(self).expect("save state serialization cannot fail"),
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
        // postcard only reads from the slice it is given, so bounding the
        // input bounds every length-prefixed read it performs. The check is
        // explicit here because `decode` is also reachable without `read_state`.
        let payload = &bytes[9..];
        if payload.len() as u64 > MAX_STATE_BYTES {
            return Err(StateError::Corrupt(format!(
                "state payload is {} bytes, limit is {MAX_STATE_BYTES}",
                payload.len()
            )));
        }
        let (state, rest): (SaveState, &[u8]) =
            postcard::take_from_bytes(payload).map_err(|e| StateError::Corrupt(e.to_string()))?;
        if !rest.is_empty() {
            return Err(StateError::Corrupt(format!(
                "{} trailing bytes after save state payload",
                rest.len()
            )));
        }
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
        // Scalar fields feed unchecked arithmetic in the device models. A
        // crafted state must not be able to underflow a line stride, index
        // outside the frame buffer or overflow a counter.
        if self.madam.display_width == 0
            || self.madam.display_width as usize > replay3do_madam::MAX_WIDTH
        {
            return Err(StateError::Corrupt(format!(
                "madam.display_width {} is outside 1..={}",
                self.madam.display_width,
                replay3do_madam::MAX_WIDTH
            )));
        }
        if self.madam.vdl.bitmap > u32::MAX - 4 * replay3do_madam::MAX_WIDTH as u32 {
            return Err(StateError::Corrupt(format!(
                "madam.vdl.bitmap {:#010x} is out of range",
                self.madam.vdl.bitmap
            )));
        }
        if self.madam.frame_counter == u64::MAX {
            return Err(StateError::Corrupt(
                "madam.frame_counter is saturated".into(),
            ));
        }
        if self.cpu.cycles > u64::MAX - crate::machine::CYCLES_PER_FRAME {
            return Err(StateError::Corrupt(
                "cpu.cycles is too close to u64::MAX".into(),
            ));
        }
        // A zero scanline period would make the CLIO tick loop never
        // terminate; a zero field length is equally meaningless.
        if self.clio.cycles_per_line == 0 {
            return Err(StateError::Corrupt("clio.cycles_per_line is zero".into()));
        }
        if self.clio.lines_per_field == 0 {
            return Err(StateError::Corrupt("clio.lines_per_field is zero".into()));
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machine::{Machine, MachineConfig};

    fn sample_state() -> SaveState {
        let machine = Machine::new(MachineConfig::default()).unwrap();
        SaveState::decode(&machine.state_bytes()).unwrap()
    }

    #[test]
    fn round_trip_preserves_the_payload() {
        let machine = Machine::new(MachineConfig::default()).unwrap();
        let bytes = machine.state_bytes();
        let state = SaveState::decode(&bytes).unwrap();
        assert_eq!(state.version, STATE_VERSION);
        assert_eq!(state.ram, machine.bus.ram);
        // postcard is canonical: re-encoding a decoded state reproduces it.
        assert_eq!(state.encode(), bytes);
    }

    #[test]
    fn truncated_payload_is_rejected() {
        let bytes = Machine::new(MachineConfig::default())
            .unwrap()
            .state_bytes();
        for cut in [9, 10, bytes.len() / 2, bytes.len() - 1] {
            let err = SaveState::decode(&bytes[..cut]).unwrap_err();
            assert!(
                matches!(err, StateError::Corrupt(_)),
                "cut {cut} gave {err}"
            );
        }
    }

    #[test]
    fn trailing_payload_bytes_are_rejected() {
        let mut bytes = Machine::new(MachineConfig::default())
            .unwrap()
            .state_bytes();
        bytes.push(0);
        let err = SaveState::decode(&bytes).unwrap_err();
        assert!(err.to_string().contains("trailing"), "{err}");
    }

    #[test]
    fn oversized_payload_is_rejected() {
        let mut bytes = vec![0u8; (MAX_STATE_BYTES + 10) as usize];
        bytes[..5].copy_from_slice(STATE_MAGIC);
        bytes[5..9].copy_from_slice(&STATE_VERSION.to_le_bytes());
        let err = SaveState::decode(&bytes).unwrap_err();
        assert!(matches!(err, StateError::Corrupt(_)), "{err}");
        assert!(err.to_string().contains("limit"), "{err}");
    }

    #[test]
    fn oversized_state_file_is_rejected_before_reading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oversized.state");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(MAX_STATE_BYTES + 10).unwrap();
        let err = read_state(&path).unwrap_err();
        assert!(matches!(err, StateError::Corrupt(_)), "{err}");
        assert!(err.to_string().contains("limit"), "{err}");
    }

    #[test]
    fn out_of_range_scalar_fields_are_rejected() {
        let machine = Machine::new(MachineConfig::default()).unwrap();
        let base = SaveState::decode(&machine.state_bytes()).unwrap();

        let mut bad_width = base.clone();
        bad_width.madam.display_width = 0;
        assert!(matches!(
            SaveState::decode(&bad_width.encode()),
            Err(StateError::Corrupt(_))
        ));

        let mut bad_bitmap = base.clone();
        bad_bitmap.madam.vdl.bitmap = u32::MAX;
        assert!(matches!(
            SaveState::decode(&bad_bitmap.encode()),
            Err(StateError::Corrupt(_))
        ));

        let mut bad_cycles = base.clone();
        bad_cycles.cpu.cycles = u64::MAX;
        assert!(matches!(
            SaveState::decode(&bad_cycles.encode()),
            Err(StateError::Corrupt(_))
        ));

        // A zero scanline period would make the CLIO tick loop non-terminating.
        let mut bad_period = base;
        bad_period.clio.cycles_per_line = 0;
        assert!(matches!(
            SaveState::decode(&bad_period.encode()),
            Err(StateError::Corrupt(_))
        ));
    }

    #[test]
    fn crafted_length_prefix_does_not_allocate_unbounded_memory() {
        // Locate the length prefix of `ram` by diffing two encodings that only
        // differ in that vector's length.
        let mut state = sample_state();
        state.ram = vec![0u8; 8];
        let short = state.encode();
        state.ram = vec![0u8; 9];
        let long = state.encode();
        let offset = short
            .iter()
            .zip(&long)
            .position(|(a, b)| a != b)
            .expect("encodings must differ");
        assert_eq!(short[offset], 8, "expected the ram length prefix");

        // Replace it with a u32::MAX length prefix. A codec that trusts the
        // prefix and reserves capacity eagerly would try to allocate 4 GiB and
        // abort here; postcard reads from the bounded slice instead.
        let mut crafted = short[..offset].to_vec();
        crafted.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F]);
        crafted.extend_from_slice(&short[offset + 1..]);

        let err = SaveState::decode(&crafted).unwrap_err();
        assert!(matches!(err, StateError::Corrupt(_)), "{err}");
    }
}
