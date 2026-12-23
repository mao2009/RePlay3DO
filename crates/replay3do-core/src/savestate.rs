//! Versioned save-state format.
//!
//! The payload is a postcard-encoded [`SaveState`] preceded by a magic header
//! and a format version. Media is stored as paths plus the selected index and
//! is reopened on load; copyrighted disc data is never embedded in a state.

use std::io::{Read, Write};
use std::path::PathBuf;

use replay3do_clio::Clio;
use replay3do_cpu::Arm60;
use replay3do_madam::Madam;
use serde::{Deserialize, Serialize};

use crate::bus::{DeviceBus, ResetKind};
use crate::cdrom::Cdrom;
use crate::nvram::Nvram;

pub const STATE_MAGIC: &[u8; 5] = b"R3DOS";
pub const STATE_VERSION: u32 = 5;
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
    /// The rename already installed the new state, but syncing the directory
    /// entry failed: the file is visible yet its durability is unknown. The
    /// previous state is *not* guaranteed to exist any more.
    #[error("state file was replaced but its durability is unknown: {0}")]
    DurabilityUnknown(std::io::Error),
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
    /// Partial frame in progress `(start cycle, target cycle, instructions)`.
    /// `None` means the state was taken at a frame boundary.
    pub frame_progress: Option<(u64, u64, u64)>,
    /// Set when a version-4 state was read: it has no frame progress, so it
    /// can only be restored at a frame boundary. Not serialized.
    #[serde(skip)]
    pub legacy_frame_boundary: bool,
}

/// Version-4 save state layout, kept so old states can still be read.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SaveStateV4 {
    version: u32,
    cpu: Arm60,
    ram: Vec<u8>,
    rom_crc32: u32,
    nvram: Nvram,
    madam: Madam,
    clio: Clio,
    cdrom: Cdrom,
    reset_request: Option<ResetKind>,
    rom_overlay: bool,
    media_paths: Vec<PathBuf>,
    media_index: Option<usize>,
    media_ejected: bool,
    media_selection: usize,
    swap_policy: String,
    frames: u64,
    input_buttons: [u16; 2],
    input_selected: usize,
}

impl From<SaveStateV4> for SaveState {
    fn from(old: SaveStateV4) -> Self {
        Self {
            version: STATE_VERSION,
            cpu: old.cpu,
            ram: old.ram,
            rom_crc32: old.rom_crc32,
            nvram: old.nvram,
            madam: old.madam,
            clio: old.clio,
            cdrom: old.cdrom,
            reset_request: old.reset_request,
            rom_overlay: old.rom_overlay,
            media_paths: old.media_paths,
            media_index: old.media_index,
            media_ejected: old.media_ejected,
            media_selection: old.media_selection,
            swap_policy: old.swap_policy,
            frames: old.frames,
            input_buttons: old.input_buttons,
            input_selected: old.input_selected,
            // A v4 state was always taken at a frame boundary (the machine
            // had no partial-frame save), so restoring it as one is exact.
            frame_progress: None,
            legacy_frame_boundary: true,
        }
    }
}

impl SaveState {
    pub fn from_bus(
        bus: &DeviceBus,
        cpu: &Arm60,
        frames: u64,
        rom_crc32: u32,
        frame_progress: Option<(u64, u64, u64)>,
    ) -> Self {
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
            frame_progress,
            legacy_frame_boundary: false,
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
        if version != STATE_VERSION && version != 4 {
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
        let (state, rest): (SaveState, &[u8]) = if version == STATE_VERSION {
            postcard::take_from_bytes(payload).map_err(|e| StateError::Corrupt(e.to_string()))?
        } else {
            let (old, rest): (SaveStateV4, &[u8]) = postcard::take_from_bytes(payload)
                .map_err(|e| StateError::Corrupt(format!("unsupported old state layout: {e}")))?;
            if old.version != 4 {
                return Err(StateError::Corrupt(format!(
                    "payload version {} does not match header version 4",
                    old.version
                )));
            }
            (SaveState::from(old), rest)
        };
        if !rest.is_empty() {
            return Err(StateError::Corrupt(format!(
                "{} trailing bytes after save state payload",
                rest.len()
            )));
        }
        // R-01: the header version is not authoritative by itself. The
        // payload carries its own version field, which a crafted or
        // partially rewritten file can disagree with; a v3 payload would be
        // interpreted with v4 field meanings.
        if !state.legacy_frame_boundary && state.version != version {
            return Err(StateError::Corrupt(format!(
                "payload version {} does not match header version {version}",
                state.version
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
        self.nvram
            .validate_state()
            .map_err(|e| StateError::Corrupt(format!("nvram: {e}")))?;
        self.cpu
            .validate_state()
            .map_err(|e| StateError::Corrupt(format!("cpu: {e}")))?;
        // Counters that are incremented with `+=` while the machine runs must
        // not be saturated in a decoded state: the next increment would panic
        // in a debug build. The margin covers the largest single increment
        // (a u32 tick batch).
        let counter = |name: &str, value: u64| -> Result<(), StateError> {
            if value > u64::MAX - u32::MAX as u64 {
                Err(StateError::Corrupt(format!(
                    "{name} is too close to u64::MAX"
                )))
            } else {
                Ok(())
            }
        };
        counter("cpu.cycles", self.cpu.cycles)?;
        counter("frames", self.frames)?;
        if let Some((start, target, instructions)) = self.frame_progress {
            let span = target.saturating_sub(start);
            if target < start
                || span > crate::machine::CYCLES_PER_FRAME * 2
                || instructions > crate::machine::MAX_INSTRUCTIONS_PER_FRAME * 2
            {
                return Err(StateError::Corrupt(format!(
                    "invalid frame progress (start {start}, target {target}, instructions {instructions})"
                )));
            }
        }
        // Also checked by Madam::validate_state; kept here so every runtime
        // counter uses the same margin rule.
        counter("madam.frame_counter", self.madam.frame_counter)?;
        for (name, value) in [
            ("cpu.stats.instructions", self.cpu.stats.instructions),
            ("cpu.stats.undefined", self.cpu.stats.undefined),
            ("cpu.stats.coprocessor", self.cpu.stats.coprocessor),
            ("cpu.stats.unaligned", self.cpu.stats.unaligned),
            (
                "cpu.stats.branch_exchanges",
                self.cpu.stats.branch_exchanges,
            ),
            ("clio.cpu_ticks", self.clio.cpu_ticks),
            (
                "clio.stats.unhandled_writes",
                self.clio.stats.unhandled_writes,
            ),
            (
                "clio.stats.timer_interrupts",
                self.clio.stats.timer_interrupts,
            ),
            (
                "clio.stats.dsp_data_writes",
                self.clio.stats.dsp_data_writes,
            ),
            (
                "clio.stats.dsp_imem_writes",
                self.clio.stats.dsp_imem_writes,
            ),
            ("dsp.stats.instructions", self.clio.dsp.stats.instructions),
            ("dsp.stats.unsupported", self.clio.dsp.stats.unsupported),
            ("dsp.stats.samples", self.clio.dsp.stats.samples),
            ("dsp.stats.fifo_overruns", self.clio.dsp.stats.fifo_overruns),
            (
                "dsp.stats.control_instructions",
                self.clio.dsp.stats.control_instructions,
            ),
            (
                "dsp.stats.alu_instructions",
                self.clio.dsp.stats.alu_instructions,
            ),
            ("madam.stats.vdl_entries", self.madam.stats.vdl_entries),
            ("madam.stats.vdl_frames", self.madam.stats.vdl_frames),
            ("madam.stats.cel_lists", self.madam.stats.cel_lists),
            ("madam.stats.cel_count", self.madam.stats.cel_count),
            ("madam.stats.cel_pixels", self.madam.stats.cel_pixels),
            ("madam.stats.cel_skipped", self.madam.stats.cel_skipped),
            (
                "madam.stats.cel_unsupported",
                self.madam.stats.cel_unsupported,
            ),
            ("madam.stats.vdl_lines", self.madam.stats.vdl_lines),
            ("madam.stats.vdl_vints", self.madam.stats.vdl_vints),
            ("cdrom.stats.commands", self.cdrom.stats.commands),
            (
                "cdrom.stats.unsupported_commands",
                self.cdrom.stats.unsupported_commands,
            ),
            ("cdrom.stats.sectors_read", self.cdrom.stats.sectors_read),
            ("cdrom.stats.read_errors", self.cdrom.stats.read_errors),
            ("cdrom.stats.disc_changes", self.cdrom.stats.disc_changes),
            ("cdrom.stats.interrupts", self.cdrom.stats.interrupts),
            (
                "cdrom.stats.response_overflows",
                self.cdrom.stats.response_overflows,
            ),
        ] {
            counter(name, value)?;
        }
        self.madam
            .validate_state()
            .map_err(|e| StateError::Corrupt(format!("madam: {e}")))?;
        self.clio
            .validate_state()
            .map_err(|e| StateError::Corrupt(format!("clio: {e}")))?;
        self.cdrom
            .validate_state()
            .map_err(|e| StateError::Corrupt(format!("cdrom: {e}")))?;
        // References into the saved media list must resolve; the loader
        // reopens these paths through the allowed root, so an out-of-range
        // index would otherwise be reinterpreted or ignored.
        // An index must address a saved path; this also rejects an index
        // when no media were saved. An ejected state may still carry an index
        // and a selection (the tray is reopened on restore), so ejection
        // alone is not an inconsistency.
        if let Some(index) = self.media_index {
            if index >= self.media_paths.len() {
                return Err(StateError::Corrupt(format!(
                    "media_index {index} is outside media_paths ({})",
                    self.media_paths.len()
                )));
            }
        }
        if self.input_selected >= 2 {
            return Err(StateError::Corrupt(format!(
                "input_selected {} is outside 0..2",
                self.input_selected
            )));
        }
        // An unparsable policy is silently replaced with the default by the
        // loader; reject it instead of changing behaviour on restore.
        if replay3do_media::SwapPolicy::parse(&self.swap_policy).is_none() {
            return Err(StateError::Corrupt(format!(
                "unknown swap policy {:?}",
                self.swap_policy
            )));
        }
        Ok(())
    }
}

/// Write a state file atomically.
///
/// The temporary file is created exclusively in the destination directory
/// with a random name (so concurrent saves cannot collide and a pre-existing
/// symlink is never followed), fully written and synced, and only then
/// renamed over the destination. Before the rename the guard removes the
/// temporary file and the previous state is untouched; after it (a directory
/// sync failure) the new state is already installed and the error is
/// reported as [`StateError::DurabilityUnknown`].
pub fn write_state(path: &std::path::Path, state: &SaveState) -> Result<(), StateError> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(parent) = parent {
        std::fs::create_dir_all(parent)?;
    }
    let dir = parent.unwrap_or_else(|| std::path::Path::new("."));
    let mut tmp = tempfile::Builder::new()
        .prefix(".replay3do-state-")
        .suffix(".tmp")
        .tempfile_in(dir)?;
    tmp.write_all(&state.encode())?;
    // Flush the payload before it becomes visible under the final name: a
    // crash must leave either the complete old state or the complete new one.
    tmp.as_file().sync_all()?;
    // Commit point: after this rename the new state is the visible file.
    // A failure here leaves the old state in place (the temp guard removes
    // the new data).
    tmp.persist(path).map_err(|e| StateError::Io(e.error))?;
    // Persist the directory entry as well (no equivalent on Windows, where
    // the rename is the durability boundary the platform offers). A failure
    // here is *after* the commit: the new state is visible but may not
    // survive a crash, so it is reported distinctly instead of pretending
    // the old state is still there.
    #[cfg(unix)]
    {
        let dir_file = std::fs::File::open(dir).map_err(StateError::DurabilityUnknown)?;
        dir_file.sync_all().map_err(StateError::DurabilityUnknown)?;
    }
    Ok(())
}

pub fn read_state(path: &std::path::Path) -> Result<SaveState, StateError> {
    // Read through one handle: the size check and the read then refer to the
    // same file object, and the `take` limit keeps a file that grows after
    // the check from being loaded without bound.
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let limit = MAX_STATE_BYTES + 9;
    if len > limit {
        return Err(StateError::Corrupt(format!(
            "state file is {len} bytes, limit is {limit}"
        )));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    (&mut file).take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(StateError::Corrupt(format!(
            "state file exceeds the {limit} byte limit while reading"
        )));
    }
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
    fn version_four_state_is_read_at_a_frame_boundary() {
        let state = sample_state();
        let old = SaveStateV4 {
            version: 4,
            cpu: state.cpu.clone(),
            ram: state.ram.clone(),
            rom_crc32: state.rom_crc32,
            nvram: state.nvram.clone(),
            madam: state.madam.clone(),
            clio: state.clio.clone(),
            cdrom: state.cdrom.clone(),
            reset_request: state.reset_request,
            rom_overlay: state.rom_overlay,
            media_paths: state.media_paths.clone(),
            media_index: state.media_index,
            media_ejected: state.media_ejected,
            media_selection: state.media_selection,
            swap_policy: state.swap_policy.clone(),
            frames: state.frames,
            input_buttons: state.input_buttons,
            input_selected: state.input_selected,
        };
        let mut bytes = Vec::new();
        bytes.extend_from_slice(STATE_MAGIC);
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&postcard::to_allocvec(&old).unwrap());
        let decoded = SaveState::decode(&bytes).unwrap();
        assert!(decoded.legacy_frame_boundary);
        assert_eq!(decoded.frame_progress, None);
        assert_eq!(decoded.version, STATE_VERSION);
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

    fn rejected(state: &SaveState) -> bool {
        matches!(
            SaveState::decode(&state.encode()),
            Err(StateError::Corrupt(_))
        )
    }

    #[test]
    fn payload_version_must_match_the_header() {
        let mut state = sample_state();
        assert_eq!(state.version, STATE_VERSION);
        state.version = STATE_VERSION - 1;
        let err = SaveState::decode(&state.encode()).unwrap_err();
        assert!(err.to_string().contains("payload version"), "{err}");
    }

    #[test]
    fn device_invariants_are_rejected() {
        let base = sample_state();

        let mut cpu_mode = base.clone();
        cpu_mode.cpu.mode = replay3do_cpu::Mode::User;
        assert!(rejected(&cpu_mode), "cpu.mode must agree with cpsr");

        let mut cpu_pc = base.clone();
        cpu_pc.cpu.r[15] = 2;
        assert!(rejected(&cpu_pc), "pc must be word-aligned");

        let mut madam_width = base.clone();
        madam_width.madam.display_width = replay3do_madam::MAX_WIDTH as u32 + 1;
        assert!(rejected(&madam_width));

        let mut madam_vdl = base.clone();
        madam_vdl.madam.vdl.next_entry = 0x0100_0000;
        assert!(rejected(&madam_vdl), "VDL pointer must stay in VRAM");

        let mut clio_hcnt = base.clone();
        clio_hcnt.clio.hcnt = clio_hcnt.clio.cycles_per_line;
        assert!(rejected(&clio_hcnt), "hcnt must be below the line period");

        let mut clio_vcnt = base.clone();
        clio_vcnt.clio.vcnt = clio_vcnt.clio.lines_per_field;
        assert!(rejected(&clio_vcnt));

        let mut dsp_phase = base.clone();
        dsp_phase.clio.dsp.tick_accumulator = 125_000;
        assert!(rejected(&dsp_phase), "tick phase must be reduced");

        let mut dsp_pc = base.clone();
        dsp_pc.clio.dsp.pc = u16::MAX;
        assert!(rejected(&dsp_pc), "DSP pc must be in data memory");

        let mut cd_pending = base.clone();
        cd_pending.cdrom.pending_sectors = 256;
        assert!(rejected(&cd_pending), "a packet carries one byte of count");

        let mut cd_poll = base.clone();
        cd_poll.cdrom.poll |= 0x40;
        assert!(rejected(&cd_poll), "poll latch has only control bits");

        let mut media_index = base.clone();
        media_index.media_paths = vec![PathBuf::from("disc.cue")];
        media_index.media_index = Some(1);
        assert!(rejected(&media_index));

        // An index without any saved media cannot be restored.
        let mut no_paths = base.clone();
        no_paths.media_paths.clear();
        no_paths.media_index = Some(0);
        assert!(rejected(&no_paths));

        // An ejected tray with a saved index and selection is legitimate:
        // the media is reopened and ejected again on restore.
        let mut ejected = base.clone();
        ejected.media_paths = vec![PathBuf::from("disc.cue")];
        ejected.media_index = Some(0);
        ejected.media_ejected = true;
        ejected.media_selection = 1;
        assert!(SaveState::decode(&ejected.encode()).is_ok());

        let mut input = base.clone();
        input.input_selected = 2;
        assert!(rejected(&input));

        let mut policy = base.clone();
        policy.swap_policy = "sometimes".into();
        assert!(rejected(&policy));

        // Saturated counters would overflow on the next increment.
        let mut cpu_counter = base.clone();
        cpu_counter.cpu.stats.instructions = u64::MAX;
        assert!(rejected(&cpu_counter));
        let mut clio_counter = base.clone();
        clio_counter.clio.cpu_ticks = u64::MAX;
        assert!(rejected(&clio_counter));
        let mut cd_counter = base.clone();
        cd_counter.cdrom.stats.commands = u64::MAX;
        assert!(rejected(&cd_counter));
        let mut frame_counter = base;
        frame_counter.frames = u64::MAX;
        assert!(rejected(&frame_counter));
    }

    #[cfg(unix)]
    #[test]
    fn write_replaces_a_symlink_instead_of_its_target() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"keep me").unwrap();
        let link = dir.path().join("state.bin");
        std::os::unix::fs::symlink(&victim, &link).unwrap();

        write_state(&link, &sample_state()).unwrap();

        assert_eq!(std::fs::read(&victim).unwrap(), b"keep me");
        assert!(!std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        read_state(&link).unwrap();
    }

    #[test]
    fn concurrent_writes_leave_one_complete_state_and_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.bin");
        let base = sample_state();
        let mut handles = Vec::new();
        for i in 0..4u64 {
            let path = path.clone();
            let mut state = base.clone();
            state.frames = i;
            handles.push(std::thread::spawn(move || write_state(&path, &state)));
        }
        for handle in handles {
            handle.join().unwrap().unwrap();
        }
        let restored = read_state(&path).unwrap();
        assert!(restored.frames < 4);
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "state.bin")
            .collect();
        assert!(leftovers.is_empty(), "temporary files left: {leftovers:?}");
    }

    #[test]
    fn pre_rename_failure_keeps_the_old_state_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.bin");
        write_state(&path, &sample_state()).unwrap();
        let before = std::fs::read(&path).unwrap();

        // Renaming over a directory fails after the temporary file exists.
        let as_dir = dir.path().join("occupied");
        std::fs::create_dir(&as_dir).unwrap();
        assert!(write_state(&as_dir, &sample_state()).is_err());

        assert_eq!(std::fs::read(&path).unwrap(), before);
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".replay3do-state-"))
            .collect();
        assert!(leftovers.is_empty(), "temporary files left: {leftovers:?}");
    }

    #[test]
    fn mutated_payloads_never_panic() {
        let base = Machine::new(MachineConfig::default())
            .unwrap()
            .state_bytes();
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..64 {
            let mut bytes = base.clone();
            for _ in 0..4 {
                let at = (next() as usize) % bytes.len();
                bytes[at] ^= next() as u8;
            }
            // Must return an error or a validated state, never panic.
            let _ = SaveState::decode(&bytes);
        }
        // Truncations at every prefix boundary near the header and payload.
        for cut in [0, 1, 5, 8, 9, 10, base.len() / 2, base.len() - 1] {
            let _ = SaveState::decode(&base[..cut]);
        }
    }
}
