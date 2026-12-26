//! Versioned save-state format.
//!
//! The payload is a postcard-encoded [`SaveState`] preceded by a magic header
//! and a format version. Media is stored as paths plus the selected index and
//! is reopened on load; copyrighted disc data is never embedded in a state.

use std::io::{Read, Write};
use std::path::PathBuf;

use replay3do_clio::Clio;
use replay3do_cpu::Arm60;
use replay3do_madam::{Madam, DMA8_IDLE_LEN, REG_DMA8_DEST, REG_DMA8_LEN, REG_DMA8_PROGRESS};
use serde::{Deserialize, Serialize};

use crate::bus::{DeviceBus, ResetKind};
use crate::cdrom::Cdrom;
use crate::nvram::Nvram;

pub const STATE_MAGIC: &[u8; 5] = b"R3DOS";
pub const STATE_VERSION: u32 = 9;
/// Upper bound for a save state payload (defends against crafted lengths).
pub const MAX_STATE_BYTES: u64 = 64 * 1024 * 1024;
/// Emulator-internal defensive cap for the serialized pbus FIFO remainder.
/// Bounds deserialization/allocation; not a hardware-validated FIFO size.
pub const PBUS_FIFO_MAX_BYTES: usize = 64;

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
    /// Index into `media_paths` of the inserted/selected disc image.
    pub media_index: Option<usize>,
    pub media_ejected: bool,
    /// Index of the selected media object *inside the selected disc image*
    /// (a ZMD archive can contain several discs). It is NOT an index into
    /// `media_paths`: the same disc can expose many media objects, and a
    /// multi-disc playlist can have one media object per disc. 0 is the
    /// default and is also valid after an eject (the tray keeps the selection
    /// so it can be reopened). The range can only be checked against the disc
    /// backend at restore time, never against `media_paths.len()`.
    pub media_selection: usize,
    pub swap_policy: String,
    pub frames: u64,
    pub input_buttons: [u16; 2],
    pub input_connected: [bool; 2],
    pub input_selected: usize,
    /// Partial frame in progress `(start cycle, target cycle, instructions)`.
    /// `None` means the state was taken at a frame boundary.
    pub frame_progress: Option<(u64, u64, u64)>,
    /// Unconsumed player-bus FIFO bytes at save time (v9, CR-R6-01).
    /// `Some` preserves the exact DMA8 consumption position for a
    /// mid-frame save; `None` (migrated v6/v7/v8 states, which never
    /// recorded the FIFO) rebuilds the FIFO from the pad state on
    /// restore, matching the pre-v9 behaviour.
    pub pbus_fifo: Option<Vec<u8>>,
}

/// Exact v7 payload layout used only for compatibility decoding.
#[derive(Serialize, Deserialize)]
struct SaveStateV7 {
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
    frame_progress: Option<(u64, u64, u64)>,
}

/// Exact v8 payload layout used only for compatibility decoding.
/// Identical to the v7 layout plus persisted controller connection
/// state; v9 adds the pbus FIFO remainder (CR-R6-01).
///
/// DTO coupling: this is also the v9 wire prefix. The native-v9 decode path
/// deserializes this prefix then reads `pbus_fifo` separately, so field
/// order/types here must remain identical to `SaveState` minus `pbus_fifo`.
#[derive(Serialize, Deserialize)]
struct SaveStateV8 {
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
    input_connected: [bool; 2],
    input_selected: usize,
    frame_progress: Option<(u64, u64, u64)>,
}

impl SaveStateV8 {
    fn into_current(self) -> SaveState {
        SaveState {
            version: self.version,
            cpu: self.cpu,
            ram: self.ram,
            rom_crc32: self.rom_crc32,
            nvram: self.nvram,
            madam: self.madam,
            clio: self.clio,
            cdrom: self.cdrom,
            reset_request: self.reset_request,
            rom_overlay: self.rom_overlay,
            media_paths: self.media_paths,
            media_index: self.media_index,
            media_ejected: self.media_ejected,
            media_selection: self.media_selection,
            swap_policy: self.swap_policy,
            frames: self.frames,
            input_buttons: self.input_buttons,
            input_connected: self.input_connected,
            input_selected: self.input_selected,
            frame_progress: self.frame_progress,
            // v8 never recorded the FIFO consumption position; restore
            // rebuilds it from the pad state (pre-v9 behaviour).
            pbus_fifo: None,
        }
    }
}

impl SaveStateV7 {
    fn into_current(self) -> SaveState {
        SaveState {
            version: self.version,
            cpu: self.cpu,
            ram: self.ram,
            rom_crc32: self.rom_crc32,
            nvram: self.nvram,
            madam: self.madam,
            clio: self.clio,
            cdrom: self.cdrom,
            reset_request: self.reset_request,
            rom_overlay: self.rom_overlay,
            media_paths: self.media_paths,
            media_index: self.media_index,
            media_ejected: self.media_ejected,
            media_selection: self.media_selection,
            swap_policy: self.swap_policy,
            frames: self.frames,
            input_buttons: self.input_buttons,
            input_connected: [true, self.input_buttons[1] != 0],
            input_selected: self.input_selected,
            frame_progress: self.frame_progress,
            pbus_fifo: None,
        }
    }
}

/// Peeks the declared pbus FIFO length from a postcard-encoded
/// `Option<Vec<u8>>` without allocating the buffer. Returns `Ok(None)` for a
/// `None` option, or `Ok(Some(len))` for `Some` with the declared length.
fn peek_pbus_fifo_len(bytes: &[u8]) -> Result<Option<usize>, StateError> {
    let (&tag, rest) = bytes
        .split_first()
        .ok_or_else(|| StateError::Corrupt("missing pbus_fifo field".to_string()))?;
    match tag {
        0 => Ok(None),
        1 => {
            let (len, _): (u64, &[u8]) = postcard::take_from_bytes(rest)
                .map_err(|e| StateError::Corrupt(format!("pbus_fifo length: {e}")))?;
            usize::try_from(len)
                .map(Some)
                .map_err(|_| StateError::Corrupt(format!("pbus_fifo length {len} overflows usize")))
        }
        _ => Err(StateError::Corrupt(format!(
            "invalid pbus_fifo option tag {tag}"
        ))),
    }
}

/// Rebuilds the pbus FIFO bytes from saved pad state using the input
/// subsystem's canonical logic. Used when re-encoding a legacy-migrated state
/// so the emitted v9 file carries an explicit FIFO (native v9 requires Some).
fn rebuild_pbus_fifo_bytes(input_buttons: [u16; 2], input_connected: [bool; 2]) -> Vec<u8> {
    let mut input = crate::input::InputState::default();
    input.ports[0].connected = input_connected[0];
    input.ports[0].buttons = input_buttons[0];
    input.ports[1].connected = input_connected[1];
    input.ports[1].buttons = input_buttons[1];
    input.refresh_pbus();
    input.pbus_fifo.iter().copied().collect()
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
            input_connected: [bus.input.ports[0].connected, bus.input.ports[1].connected],
            input_selected: bus.input.selected,
            frame_progress,
            pbus_fifo: Some(bus.input.pbus_fifo.iter().copied().collect()),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        // CR-R7-01: never serialize a v9 state with a missing FIFO. Legacy
        // migrations decode as `pbus_fifo: None` and rebuild on restore; when
        // such a state is re-encoded, materialize the rebuilt FIFO so the
        // resulting v9 file is self-contained and valid.
        let mut owned;
        let state: &SaveState = if self.pbus_fifo.is_none() {
            owned = self.clone();
            owned.pbus_fifo = Some(rebuild_pbus_fifo_bytes(
                self.input_buttons,
                self.input_connected,
            ));
            owned.version = STATE_VERSION;
            &owned
        } else {
            self
        };
        let mut out = Vec::new();
        out.extend_from_slice(STATE_MAGIC);
        out.extend_from_slice(&STATE_VERSION.to_le_bytes());
        out.extend_from_slice(
            &postcard::to_allocvec(state).expect("save state serialization cannot fail"),
        );
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, StateError> {
        if bytes.len() < 9 || &bytes[..5] != STATE_MAGIC {
            return Err(StateError::BadMagic);
        }
        let version = u32::from_le_bytes(bytes[5..9].try_into().unwrap());
        if version == 4 {
            // Version 4 cannot be mapped safely: the CD device gained
            // serialized fields afterwards and postcard has no field
            // boundaries, so old bytes would be reinterpreted as new fields.
            return Err(StateError::Corrupt(
                "version 4 save states are not readable: the CD layout changed after v4 and postcard has no field boundaries, so they cannot be migrated; start a new session"
                    .to_string(),
            ));
        }
        // v6, v7 and v8 states are accepted through explicit compatibility paths;
        // only the current version is written back by `encode`.
        if version != 6 && version != 7 && version != 8 && version != STATE_VERSION {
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
        let mut state = if version <= 7 {
            let (legacy, rest): (SaveStateV7, &[u8]) = postcard::take_from_bytes(payload)
                .map_err(|e| StateError::Corrupt(e.to_string()))?;
            if !rest.is_empty() {
                return Err(StateError::Corrupt(format!(
                    "{} trailing bytes after save state payload",
                    rest.len()
                )));
            }
            legacy.into_current()
        } else if version == 8 {
            let (legacy, rest): (SaveStateV8, &[u8]) = postcard::take_from_bytes(payload)
                .map_err(|e| StateError::Corrupt(e.to_string()))?;
            if !rest.is_empty() {
                return Err(StateError::Corrupt(format!(
                    "{} trailing bytes after save state payload",
                    rest.len()
                )));
            }
            legacy.into_current()
        } else {
            // v9 (current): decode the v8-compatible prefix, then the FIFO
            // remainder manually so the declared length is checked before a
            // buffer is allocated (CR-R7-02), and reject a missing FIFO
            // (CR-R7-01: native v9 must carry Some, including empty).
            let (head, rest): (SaveStateV8, &[u8]) = postcard::take_from_bytes(payload)
                .map_err(|e| StateError::Corrupt(e.to_string()))?;
            let declared_fifo_len = peek_pbus_fifo_len(rest)?;
            let Some(fifo_len) = declared_fifo_len else {
                return Err(StateError::Corrupt(
                    "native v9 save state is missing pbus_fifo (expected Some)".to_string(),
                ));
            };
            if fifo_len > PBUS_FIFO_MAX_BYTES {
                return Err(StateError::Corrupt(format!(
                    "pbus_fifo has {fifo_len} entries, expected at most {PBUS_FIFO_MAX_BYTES}"
                )));
            }
            let (pbus_fifo, tail): (Option<Vec<u8>>, &[u8]) =
                postcard::take_from_bytes(rest).map_err(|e| StateError::Corrupt(e.to_string()))?;
            if !tail.is_empty() {
                return Err(StateError::Corrupt(format!(
                    "{} trailing bytes after save state payload",
                    tail.len()
                )));
            }
            SaveState {
                version: head.version,
                cpu: head.cpu,
                ram: head.ram,
                rom_crc32: head.rom_crc32,
                nvram: head.nvram,
                madam: head.madam,
                clio: head.clio,
                cdrom: head.cdrom,
                reset_request: head.reset_request,
                rom_overlay: head.rom_overlay,
                media_paths: head.media_paths,
                media_index: head.media_index,
                media_ejected: head.media_ejected,
                media_selection: head.media_selection,
                swap_policy: head.swap_policy,
                frames: head.frames,
                input_buttons: head.input_buttons,
                input_connected: head.input_connected,
                input_selected: head.input_selected,
                frame_progress: head.frame_progress,
                pbus_fifo,
            }
        };
        // R-01: the header version is not authoritative by itself. The
        // payload carries its own version field, which a crafted or
        // partially rewritten file can disagree with; a v3 payload would be
        // interpreted with v4 field meanings.
        if state.version != version {
            return Err(StateError::Corrupt(format!(
                "payload version {} does not match header version {version}",
                state.version
            )));
        }
        if version == 8 {
            // v8 did not persist the pbus FIFO consumption position
            // (CR-R6-01); it migrates with `pbus_fifo: None` and restore
            // rebuilds the FIFO from the pad state.
            state.version = STATE_VERSION;
        }
        if version == 7 {
            // v7 did not persist port connection state. The legacy-layout
            // conversion above keeps port 0 connected and infers port 1 from
            // whether its saved button mask is nonzero. A zero-button
            // connected port cannot be distinguished and migrates disconnected.
            state.version = STATE_VERSION;
        }
        if version == 6 {
            // CR-R4-04 compatibility decision for the all-zero DMA8 pattern.
            // Actual old v6 contracts differ across revisions:
            // - pre-DMA8 v6 (e.g. old HEAD 8eaa1c3) zero-initializes the
            //   MADAM register file, so 0x570/0x574/0x578 are all zero and
            //   no DMA8 transfer is armed;
            // - DMA8 v6 (e.g. old HEAD 8d69b78) sets REG_DMA8_LEN to
            //   DMA8_IDLE_LEN on Madam::new/reset, so all-zero there can
            //   only come from explicit guest zero writes to those registers
            //   (a zero-length armed transfer).
            // The v6 payload alone cannot distinguish those two origins.
            // Decision: migrate the all-zero triple to the idle sentinel
            // (preserving pre-DMA8 v6 states, per docs/savestate-v6.md and
            // CR-R3-04) and write no other register. A v6 state with
            // LEN == 0 and a nonzero destination/progress keeps LEN == 0.
            // Residual ambiguity: a genuine DMA8-v6 state with an armed
            // LEN=0/DEST=0/PROGRESS=0 transfer is decoded as idle.
            if state.madam.peek(REG_DMA8_LEN) == 0
                && state.madam.peek(REG_DMA8_DEST) == 0
                && state.madam.peek(REG_DMA8_PROGRESS) == 0
            {
                state.madam.poke(REG_DMA8_LEN, DMA8_IDLE_LEN);
            }
            state.version = STATE_VERSION;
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
        // Emulator-internal defensive cap (not a hardware-validated FIFO size):
        // the real FIFO holds one packet per connected port plus end-of-chain
        // padding, but the serialized remainder is bounded here to reject
        // crafted states before they can drive large allocations/work.
        if let Some(fifo) = &self.pbus_fifo {
            if fifo.len() > PBUS_FIFO_MAX_BYTES {
                return Err(StateError::Corrupt(format!(
                    "pbus_fifo has {} entries, expected at most {PBUS_FIFO_MAX_BYTES}",
                    fifo.len()
                )));
            }
        }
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
            // The frame clock is anchored at `start`: it can never be in the
            // future, its span is one frame, and the CPU cannot be more than
            // one instruction past the target. All arithmetic is checked.
            let span = target.checked_sub(start).ok_or_else(|| {
                StateError::Corrupt(format!("frame target {target} is before its start {start}"))
            })?;
            if span == 0 || span > crate::machine::CYCLES_PER_FRAME {
                return Err(StateError::Corrupt(format!(
                    "frame span {span} is outside 1..={}",
                    crate::machine::CYCLES_PER_FRAME
                )));
            }
            if start > self.cpu.cycles {
                return Err(StateError::Corrupt(format!(
                    "frame starts at {start}, after the CPU cycle {}",
                    self.cpu.cycles
                )));
            }
            let elapsed = self.cpu.cycles - start;
            if elapsed > span + 64 {
                return Err(StateError::Corrupt(format!(
                    "CPU is {elapsed} cycles into a {span}-cycle frame"
                )));
            }
            if instructions > crate::machine::MAX_INSTRUCTIONS_PER_FRAME {
                return Err(StateError::Corrupt(format!(
                    "frame has {instructions} instructions, limit is {}",
                    crate::machine::MAX_INSTRUCTIONS_PER_FRAME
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
        // A media selection is a choice inside a disc image, so it requires a
        // selected image. Its upper bound is the disc's media count, which is
        // only known after the backend is reopened; comparing it with
        // media_paths.len() would reject legitimate states (an ejected tray,
        // or a ZMD with more media objects than playlist entries).
        if self.media_selection > 0 && self.media_index.is_none() {
            return Err(StateError::Corrupt(format!(
                "media_selection {} has no media_index to select inside",
                self.media_selection
            )));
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
    // Never write a state this build would reject on load (CR26-04).
    state.validate()?;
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
    fn version_four_state_is_explicitly_rejected() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(STATE_MAGIC);
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&[0u8; 32]);
        let err = SaveState::decode(&bytes).unwrap_err();
        match err {
            StateError::Corrupt(message) => assert!(message.contains("version 4")),
            other => panic!("unexpected {other}"),
        }
    }

    fn legacy_v7(state: &SaveState) -> SaveStateV7 {
        SaveStateV7 {
            version: 7,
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
            frame_progress: state.frame_progress,
        }
    }

    fn v6_bytes(mutate: impl FnOnce(&mut SaveState)) -> Vec<u8> {
        let mut state = sample_state();
        mutate(&mut state);
        let mut legacy = legacy_v7(&state);
        legacy.version = 6;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(STATE_MAGIC);
        bytes.extend_from_slice(&6u32.to_le_bytes());
        bytes.extend_from_slice(&postcard::to_allocvec(&legacy).unwrap());
        bytes
    }

    fn v7_bytes(state: &SaveState) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(STATE_MAGIC);
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes.extend_from_slice(&postcard::to_allocvec(&legacy_v7(state)).unwrap());
        bytes
    }

    #[test]
    fn v6_power_on_dma8_pattern_migrates_to_idle_sentinel() {
        // CR-R3-04: pre-sentinel v6 states carry all-zero DMA8 regs from
        // the zeroed register file; only that pattern migrates.
        let bytes = v6_bytes(|s| {
            s.madam.poke(replay3do_madam::REG_DMA8_LEN, 0);
            s.madam.poke(replay3do_madam::REG_DMA8_DEST, 0);
            s.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0);
        });
        let state = SaveState::decode(&bytes).unwrap();
        assert_eq!(state.version, STATE_VERSION);
        assert_eq!(state.input_connected, [true, false]);
        assert_eq!(
            state.madam.peek(replay3do_madam::REG_DMA8_LEN),
            replay3do_madam::DMA8_IDLE_LEN
        );
    }

    #[test]
    fn v6_zero_length_with_programmed_dest_is_preserved() {
        // A legitimate zero-length armed transfer (LEN==0, dest set)
        // must not be converted to the idle sentinel.
        let bytes = v6_bytes(|s| {
            s.madam.poke(replay3do_madam::REG_DMA8_LEN, 0);
            s.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x4000);
            s.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0x100);
        });
        let state = SaveState::decode(&bytes).unwrap();
        assert_eq!(state.version, STATE_VERSION);
        assert_eq!(state.madam.peek(replay3do_madam::REG_DMA8_LEN), 0);
        assert_eq!(state.madam.peek(replay3do_madam::REG_DMA8_DEST), 0x4000);
        assert_eq!(state.madam.peek(replay3do_madam::REG_DMA8_PROGRESS), 0x100);
    }

    #[test]
    fn v6_all_zero_migration_restores_machine_and_continues_execution() {
        // CR-R4-04: the migration must only install the LEN sentinel, leave
        // DEST/PROGRESS untouched, and produce a loadable machine that keeps
        // executing from its restored state.
        let bytes = v6_bytes(|s| {
            // Neutral ARM instruction stream: r0=0x5A, r1=0x5B, r2=0x5D,
            // then a self-loop (no BIOS or disc data).
            for (i, word) in [0xE3A0_005Au32, 0xE280_1001, 0xE281_2002, 0xEAFF_FFFE]
                .iter()
                .enumerate()
            {
                let at = 0x1000 + i * 4;
                s.ram[at..at + 4].copy_from_slice(&word.to_be_bytes());
            }
            s.cpu.r[13] = 0x0001_0000;
            s.cpu.r[14] = 0x0000_1000;
            s.cpu.r[15] = 0x0000_1000;
            s.rom_overlay = false;
            s.madam.poke(replay3do_madam::REG_DMA8_LEN, 0);
            s.madam.poke(replay3do_madam::REG_DMA8_DEST, 0);
            s.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0);
        });
        let state = SaveState::decode(&bytes).unwrap();
        assert_eq!(state.version, STATE_VERSION);
        assert_eq!(state.madam.peek(REG_DMA8_LEN), DMA8_IDLE_LEN);
        assert_eq!(state.madam.peek(REG_DMA8_DEST), 0);
        assert_eq!(state.madam.peek(REG_DMA8_PROGRESS), 0);

        let mut machine = Machine::new(MachineConfig::default()).unwrap();
        machine.load_state_bytes(&bytes).unwrap();
        assert_eq!(machine.cpu.r[15], 0x1000);
        assert_eq!(machine.cpu.r[13], 0x0001_0000);
        assert_eq!(machine.bus.madam.peek(REG_DMA8_LEN), DMA8_IDLE_LEN);
        let cycles = machine.cpu.cycles;
        for _ in 0..4 {
            assert_eq!(machine.step_instruction(), 1);
        }
        assert_eq!(machine.cpu.r[0], 0x5A);
        assert_eq!(machine.cpu.r[1], 0x5B);
        assert_eq!(machine.cpu.r[2], 0x5D);
        assert_eq!(machine.cpu.r[15], 0x100C);
        assert!(machine.cpu.cycles > cycles);
    }

    #[test]
    fn v6_sentinel_and_armed_dma8_are_not_migrated() {
        for (len, dest, progress) in [(DMA8_IDLE_LEN, 0, 0), (8, 0x2000, 0x40)] {
            let bytes = v6_bytes(|s| {
                s.madam.poke(REG_DMA8_LEN, len);
                s.madam.poke(REG_DMA8_DEST, dest);
                s.madam.poke(REG_DMA8_PROGRESS, progress);
            });
            let state = SaveState::decode(&bytes).unwrap();
            assert_eq!(state.version, STATE_VERSION);
            assert_eq!(state.madam.peek(REG_DMA8_LEN), len);
            assert_eq!(state.madam.peek(REG_DMA8_DEST), dest);
            assert_eq!(state.madam.peek(REG_DMA8_PROGRESS), progress);
        }
    }

    #[test]
    fn v7_payload_migrates_connection_state_without_inventing_empty_port() {
        let mut state = sample_state();
        state.input_buttons = [0, 1];
        state.input_connected = [true, true];
        let decoded = SaveState::decode(&v7_bytes(&state)).unwrap();
        assert_eq!(decoded.version, STATE_VERSION);
        assert_eq!(decoded.input_connected, [true, true]);
        assert_eq!(decoded.input_buttons, [0, 1]);

        // v7 could not represent a connected port whose buttons were all up.
        state.input_buttons = [0, 0];
        let decoded = SaveState::decode(&v7_bytes(&state)).unwrap();
        assert_eq!(decoded.input_connected, [true, false]);
    }

    #[test]
    fn v7_header_must_match_legacy_payload_version() {
        let state = sample_state();
        let mut bytes = v7_bytes(&state);
        // The first payload field is its own postcard u32 version.
        bytes[9] = 6;
        assert!(matches!(
            SaveState::decode(&bytes),
            Err(StateError::Corrupt(message))
                if message.contains("payload version 6 does not match header version 7")
        ));
    }

    #[test]
    fn v8_zero_length_is_preserved_on_roundtrip() {
        let mut state = sample_state();
        state.madam.poke(replay3do_madam::REG_DMA8_LEN, 0);
        state.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x4000);
        let decoded = SaveState::decode(&state.encode()).unwrap();
        assert_eq!(decoded.madam.peek(replay3do_madam::REG_DMA8_LEN), 0);
    }

    #[test]
    fn header_decisions_are_miri_friendly() {
        // Small, allocation-free inputs: this is the subset that runs under Miri
        // (the full state tests decode 2 MiB of RAM and are impractical there).
        assert!(matches!(SaveState::decode(&[]), Err(StateError::BadMagic)));
        assert!(matches!(
            SaveState::decode(STATE_MAGIC),
            Err(StateError::BadMagic)
        ));
        let mut bad_version = STATE_MAGIC.to_vec();
        bad_version.extend_from_slice(&(STATE_VERSION + 1).to_le_bytes());
        assert!(matches!(
            SaveState::decode(&bad_version),
            Err(StateError::BadVersion(_))
        ));
        let mut empty_payload = STATE_MAGIC.to_vec();
        empty_payload.extend_from_slice(&STATE_VERSION.to_le_bytes());
        assert!(SaveState::decode(&empty_payload).is_err());
    }

    #[test]
    fn invalid_magic_is_rejected() {
        let mut bytes = Machine::new(MachineConfig::default())
            .unwrap()
            .state_bytes();
        bytes[0] ^= 0xFF;
        let err = SaveState::decode(&bytes).unwrap_err();
        assert!(matches!(err, StateError::BadMagic), "{err}");
    }

    #[test]
    fn unsupported_header_version_is_rejected() {
        let mut bytes = Machine::new(MachineConfig::default())
            .unwrap()
            .state_bytes();
        bytes[5..9].copy_from_slice(&(STATE_VERSION + 1).to_le_bytes());
        let err = SaveState::decode(&bytes).unwrap_err();
        assert!(matches!(err, StateError::BadVersion(_)), "{err}");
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
    fn version_eight_state_decodes_without_fifo_remainder() {
        // CR-R6-01: a genuine v8 payload (no pbus_fifo field) must keep
        // decoding after the v9 bump, migrating to `pbus_fifo: None` so
        // restore rebuilds the FIFO from the pad state.
        let state = sample_state();
        let legacy = SaveStateV8 {
            version: 8,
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
            input_connected: state.input_connected,
            input_selected: state.input_selected,
            frame_progress: state.frame_progress,
        };
        let mut bytes = Vec::new();
        bytes.extend_from_slice(STATE_MAGIC);
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&postcard::to_allocvec(&legacy).unwrap());
        let decoded = SaveState::decode(&bytes).unwrap();
        assert_eq!(decoded.version, STATE_VERSION);
        assert_eq!(decoded.pbus_fifo, None);
        assert_eq!(decoded.input_connected, state.input_connected);
    }

    #[test]
    fn migrated_legacy_state_reencodes_as_valid_native_v9() {
        // A legacy v8 state (no pbus_fifo field) decodes as a migration
        // candidate (pbus_fifo == None). Re-encoding must emit a valid native
        // v9 payload with an explicit rebuilt FIFO, and that payload must
        // decode again without the v8-layout rejection.
        let state = sample_state();
        let legacy = SaveStateV8 {
            version: 8,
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
            input_connected: state.input_connected,
            input_selected: state.input_selected,
            frame_progress: state.frame_progress,
        };
        let mut bytes = Vec::new();
        bytes.extend_from_slice(STATE_MAGIC);
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&postcard::to_allocvec(&legacy).unwrap());

        let decoded = SaveState::decode(&bytes).unwrap();
        assert_eq!(decoded.pbus_fifo, None);

        let bytes2 = decoded.encode();
        let decoded2 = SaveState::decode(&bytes2).unwrap();
        assert_eq!(decoded2.version, STATE_VERSION);

        let expected_fifo = rebuild_pbus_fifo_bytes(decoded.input_buttons, decoded.input_connected);
        assert_eq!(
            decoded2.pbus_fifo.as_deref(),
            Some(expected_fifo.as_slice())
        );
        assert!(expected_fifo.len() <= PBUS_FIFO_MAX_BYTES);

        // Re-encoded native v9 must remain stable across a further round trip.
        let bytes3 = decoded2.encode();
        let decoded3 = SaveState::decode(&bytes3).unwrap();
        assert_eq!(decoded3.version, STATE_VERSION);
        assert_eq!(decoded3.pbus_fifo, decoded2.pbus_fifo);
        assert_eq!(bytes3, bytes2);
    }

    #[test]
    fn oversized_pbus_fifo_is_rejected() {
        // CR-R6-01 (review R7-02): the v9 FIFO remainder is bounded;
        // a crafted oversized remainder must be rejected on decode.
        let mut state = sample_state();
        state.pbus_fifo = Some(vec![0u8; 65]);
        let err = SaveState::decode(&state.encode()).unwrap_err();
        assert!(matches!(err, StateError::Corrupt(_)), "{err}");
    }

    #[test]
    fn pbus_fifo_boundary_lengths_are_enforced() {
        // CR-R7-02: boundary coverage for the emulator-internal defensive cap.
        let mut empty = sample_state();
        empty.pbus_fifo = Some(Vec::new());
        let decoded = SaveState::decode(&empty.encode()).unwrap();
        assert_eq!(decoded.pbus_fifo, Some(Vec::new()));

        let mut cap = sample_state();
        cap.pbus_fifo = Some(vec![0xA5; PBUS_FIFO_MAX_BYTES]);
        let decoded = SaveState::decode(&cap.encode()).unwrap();
        assert_eq!(
            decoded.pbus_fifo.as_ref().map(Vec::len),
            Some(PBUS_FIFO_MAX_BYTES)
        );
        assert_eq!(decoded.pbus_fifo.as_ref().unwrap()[0], 0xA5);

        let mut over = sample_state();
        over.pbus_fifo = Some(vec![0u8; PBUS_FIFO_MAX_BYTES + 1]);
        let err = SaveState::decode(&over.encode()).unwrap_err();
        assert!(matches!(err, StateError::Corrupt(_)), "{err}");
        assert!(err.to_string().contains("pbus_fifo"), "{err}");
    }

    #[test]
    fn native_v9_missing_pbus_fifo_is_rejected_but_empty_is_accepted() {
        // CR-R7-01: a native v9 state must carry an explicit FIFO field
        // (Some, including empty). `None` is reserved for migrated legacy
        // states that predate FIFO capture and must rebuild on restore.
        let mut missing = sample_state();
        missing.pbus_fifo = None;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(STATE_MAGIC);
        bytes.extend_from_slice(&STATE_VERSION.to_le_bytes());
        bytes.extend_from_slice(&postcard::to_allocvec(&missing).unwrap());
        let err = SaveState::decode(&bytes).unwrap_err();
        assert!(matches!(err, StateError::Corrupt(_)), "{err}");
        assert!(err.to_string().contains("pbus_fifo"), "{err}");

        let mut empty = sample_state();
        empty.pbus_fifo = Some(Vec::new());
        let decoded = SaveState::decode(&empty.encode()).unwrap();
        assert_eq!(decoded.pbus_fifo, Some(Vec::new()));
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

        // The selection is an index inside the disc, not into media_paths:
        // one playlist entry may expose many media objects.
        let mut one_path_many_media = base.clone();
        one_path_many_media.media_paths = vec![PathBuf::from("multi.zmd")];
        one_path_many_media.media_index = Some(0);
        one_path_many_media.media_selection = 7;
        assert!(SaveState::decode(&one_path_many_media.encode()).is_ok());

        // Multi-disc playlist: the selection belongs to the selected disc.
        let mut multi_disc = base.clone();
        multi_disc.media_paths = vec![
            PathBuf::from("disc1.cue"),
            PathBuf::from("disc2.cue"),
            PathBuf::from("disc3.cue"),
        ];
        multi_disc.media_index = Some(2);
        multi_disc.media_selection = 3;
        assert!(SaveState::decode(&multi_disc.encode()).is_ok());

        // A selection without a selected image cannot be restored.
        let mut selection_without_index = base.clone();
        selection_without_index.media_paths = vec![PathBuf::from("disc.cue")];
        selection_without_index.media_index = None;
        selection_without_index.media_selection = 1;
        assert!(rejected(&selection_without_index));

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

    #[test]
    fn write_state_refuses_a_state_it_could_not_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.bin");
        let mut state = sample_state();
        state.cpu.r[15] = 2; // not word aligned
        assert!(matches!(
            write_state(&path, &state),
            Err(StateError::Corrupt(_))
        ));
        assert!(!path.exists(), "a rejected state must not be written");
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

    #[test]
    fn restore_rebuilds_pbus_fifo_from_saved_pad_state() {
        // CR-R4-02: the pbus FIFO is volatile input state derived from the
        // saved button mask; restoring must reproduce the same DMA8 bytes.
        use crate::input::{PAD_A, PAD_DOWN};
        use replay3do_cpu::Bus;
        use replay3do_madam::{MCTL_PLAYXEN, REG_DMA8_DEST, REG_DMA8_LEN, REG_DMA8_PROGRESS};
        let mut machine = Machine::new(MachineConfig::default()).unwrap();
        machine.bus.input.set_buttons(0, PAD_DOWN | PAD_A);
        let saved = machine.state_bytes();
        assert_eq!(
            Vec::from(machine.bus.input.pbus_fifo.clone()),
            vec![0x91, 0x00, 0xFF, 0xFF]
        );
        // Diverge from the saved state, including draining the FIFO.
        machine.bus.input.set_buttons(0, 0);
        machine.bus.input.reset_pbus();
        machine.load_state_bytes(&saved).unwrap();
        assert_eq!(
            Vec::from(machine.bus.input.pbus_fifo.clone()),
            vec![0x91, 0x00, 0xFF, 0xFF],
            "FIFO matches the restored pad state"
        );
        machine.bus.madam.poke(REG_DMA8_DEST, 0x1000);
        machine.bus.madam.poke(REG_DMA8_LEN, 4);
        machine.bus.madam.poke(REG_DMA8_PROGRESS, 0);
        machine.bus.write32(
            crate::bus::MADAM_BASE + replay3do_madam::REG_MCTL,
            MCTL_PLAYXEN,
        );
        assert_eq!(
            &machine.bus.ram[0x1000..0x1008],
            &[0xFF, 0xFF, 0xFF, 0xFF, 0x91, 0x00, 0xFF, 0xFF]
        );
        assert_eq!(machine.bus.input.pbus_len(), 0);
    }

    #[test]
    fn restore_preserves_partially_consumed_pbus_fifo() {
        // CR-R6-01: a save taken after a DMA8 transfer has partially
        // consumed the pbus FIFO must restore the unconsumed remainder,
        // not rebuild a full FIFO from the pad state (which would replay
        // already-consumed bytes on the next DMA8).
        use crate::input::{PAD_A, PAD_DOWN};
        use replay3do_cpu::Bus;
        use replay3do_madam::{MCTL_PLAYXEN, REG_DMA8_DEST, REG_DMA8_LEN, REG_DMA8_PROGRESS};
        let mut machine = Machine::new(MachineConfig::default()).unwrap();
        machine.bus.input.set_buttons(0, PAD_DOWN | PAD_A);
        assert_eq!(
            Vec::from(machine.bus.input.pbus_fifo.clone()),
            vec![0x91, 0x00, 0xFF, 0xFF]
        );
        // Partially consume the FIFO: a 2-byte DMA8 pops [0x91, 0x00].
        machine.bus.madam.poke(REG_DMA8_DEST, 0x1000);
        machine.bus.madam.poke(REG_DMA8_LEN, 2);
        machine.bus.madam.poke(REG_DMA8_PROGRESS, 0);
        machine.bus.write32(
            crate::bus::MADAM_BASE + replay3do_madam::REG_MCTL,
            MCTL_PLAYXEN,
        );
        assert_eq!(
            Vec::from(machine.bus.input.pbus_fifo.clone()),
            vec![0xFF, 0xFF],
            "the first DMA8 consumed the packet head"
        );
        let saved = machine.state_bytes();
        // Diverge from the saved state, then restore.
        machine.bus.input.set_buttons(0, 0);
        machine.bus.input.reset_pbus();
        machine.load_state_bytes(&saved).unwrap();
        assert_eq!(
            Vec::from(machine.bus.input.pbus_fifo.clone()),
            vec![0xFF, 0xFF],
            "restore must preserve the partially consumed FIFO remainder"
        );
        // The next DMA8 must deliver the remainder, not a rebuilt packet.
        machine.bus.madam.poke(REG_DMA8_DEST, 0x2000);
        machine.bus.madam.poke(REG_DMA8_LEN, 4);
        machine.bus.madam.poke(REG_DMA8_PROGRESS, 0);
        machine.bus.write32(
            crate::bus::MADAM_BASE + replay3do_madam::REG_MCTL,
            MCTL_PLAYXEN,
        );
        assert_eq!(
            &machine.bus.ram[0x2004..0x2008],
            &[0xFF, 0xFF, 0xFF, 0xFF],
            "remainder delivered, then 0xFF fill on the empty FIFO"
        );
    }

    #[test]
    fn restore_preserves_partially_consumed_pbus_fifo_with_non_ff_remainder() {
        // CR-R7-03: the preserved remainder must keep its actual bytes (not be
        // reconstructed as 0xFF fill). Two connected ports yield an 8-byte FIFO
        // where the unconsumed tail includes identifiable non-0xFF packet bytes.
        use crate::input::{PAD_A, PAD_B, PAD_DOWN, PAD_UP};
        use replay3do_cpu::Bus;
        use replay3do_madam::{MCTL_PLAYXEN, REG_DMA8_DEST, REG_DMA8_LEN, REG_DMA8_PROGRESS};
        let mut machine = Machine::new(MachineConfig::default()).unwrap();
        machine.bus.input.ports[1].connected = true;
        machine.bus.input.set_buttons(0, PAD_DOWN | PAD_A);
        machine.bus.input.set_buttons(1, PAD_UP | PAD_B);
        // port0: 0x80 | down(0x10) | A(0x01) = 0x91, b1 = 0x00
        // port1: 0x80 | up(0x08) = 0x88, b1 = B(0x80)
        let full_fifo = vec![0x91, 0x00, 0x88, 0x80, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(Vec::from(machine.bus.input.pbus_fifo.clone()), full_fifo);
        // Partially consume the FIFO: a 2-byte DMA8 pops port 0's packet.
        machine.bus.madam.poke(REG_DMA8_DEST, 0x1000);
        machine.bus.madam.poke(REG_DMA8_LEN, 2);
        machine.bus.madam.poke(REG_DMA8_PROGRESS, 0);
        machine.bus.write32(
            crate::bus::MADAM_BASE + replay3do_madam::REG_MCTL,
            MCTL_PLAYXEN,
        );
        let remainder = vec![0x88, 0x80, 0xFF, 0xFF, 0xFF, 0xFF];
        assert_eq!(
            Vec::from(machine.bus.input.pbus_fifo.clone()),
            remainder,
            "the first DMA8 consumed port 0; port 1 packet bytes remain"
        );
        let saved = machine.state_bytes();
        // Diverge from the saved state, then restore.
        machine.bus.input.set_buttons(0, 0);
        machine.bus.input.ports[1].connected = false;
        machine.bus.input.reset_pbus();
        machine.load_state_bytes(&saved).unwrap();
        assert_eq!(
            Vec::from(machine.bus.input.pbus_fifo.clone()),
            remainder,
            "restore must preserve the exact non-0xFF remainder bytes"
        );
        // The next DMA8 must deliver the remainder, then 0xFF fill on empty FIFO.
        // DMA8 writes a 4-byte 0xFF sludge word at DEST, then `len` data bytes.
        machine.bus.madam.poke(REG_DMA8_DEST, 0x2000);
        machine.bus.madam.poke(REG_DMA8_LEN, 8);
        machine.bus.madam.poke(REG_DMA8_PROGRESS, 0);
        machine.bus.write32(
            crate::bus::MADAM_BASE + replay3do_madam::REG_MCTL,
            MCTL_PLAYXEN,
        );
        assert_eq!(
            &machine.bus.ram[0x2004..0x200C],
            &[0x88, 0x80, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
            "remainder delivered in order, then 0xFF fill after FIFO exhaustion"
        );
        assert_eq!(machine.bus.input.pbus_len(), 0);
    }

    #[test]
    fn restore_preserves_connected_port_with_zero_buttons() {
        use replay3do_cpu::Bus;
        use replay3do_madam::{MCTL_PLAYXEN, REG_DMA8_DEST, REG_DMA8_LEN, REG_DMA8_PROGRESS};
        let mut source = Machine::new(MachineConfig::default()).unwrap();
        source.bus.input.set_buttons(1, 0);
        let saved = source.state_bytes();
        let expected = source
            .bus
            .input
            .pbus_fifo
            .iter()
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(
            expected,
            vec![0x80, 0x00, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF]
        );

        let mut restored = Machine::new(MachineConfig::default()).unwrap();
        restored.load_state_bytes(&saved).unwrap();
        assert_eq!(
            restored
                .bus
                .input
                .pbus_fifo
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            expected
        );
        restored.bus.madam.poke(REG_DMA8_DEST, 0x1000);
        restored.bus.madam.poke(REG_DMA8_LEN, 8);
        restored.bus.madam.poke(REG_DMA8_PROGRESS, 0);
        restored.bus.write32(
            crate::bus::MADAM_BASE + replay3do_madam::REG_MCTL,
            MCTL_PLAYXEN,
        );
        assert_eq!(
            &restored.bus.ram[0x1000..0x100C],
            &[0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF]
        );
    }

    #[test]
    fn restore_keeps_disconnected_ports_disconnected() {
        let mut source = Machine::new(MachineConfig::default()).unwrap();
        source.bus.input.ports[0].connected = false;
        source.bus.input.ports[0].buttons = crate::input::PAD_A;
        source.bus.input.ports[1].connected = false;
        source.bus.input.ports[1].buttons = crate::input::PAD_B;
        source.bus.input.refresh_pbus();
        let saved = source.state_bytes();

        let mut restored = Machine::new(MachineConfig::default()).unwrap();
        restored.load_state_bytes(&saved).unwrap();
        assert_eq!(restored.bus.input.pbus_len(), 0);
        assert_eq!(restored.bus.input.read(0), 0);
        restored.bus.input.write(0, 1 << 16);
        assert_eq!(restored.bus.input.read(0), 0);
    }
}
