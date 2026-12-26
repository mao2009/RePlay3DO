//! CD-ROM device behind the CLIO XBUS window.
//!
//! Register layout (XBUS decode):
//! * `0x500..0x540` device select / status,
//! * `0x540..0x580` poll register,
//! * `0x580..0x5C0` command FIFO (write) / response FIFO (read),
//! * `0x5C0..0x600` parameter FIFO (write) / data FIFO (read).
//!
//! # Protocol
//!
//! The 3DO drive is driven by **7-byte command packets written to `0x580`**,
//! not by standard SCSI CDBs. Observed packet layout for the read command:
//!
//! ```text
//! [0x10, minutes, seconds, frames, 0, 0, sector_count]
//! ```
//!
//! The address is MSF with the CD 2-second lead-in (LBA = (m*60+s)*75+f-150).
//! The drive answers with a response byte stream on `0x580` and sector data
//! on `0x5C0`. Other commands used during boot are `0x80` (data path check),
//! `0x82` (last status), `0x83` (READ_ID), `0x8B` (disc info), `0x8C` (TOC)
//! and `0x8D` (session info). Command history from a Boot ROM + in-disc OS
//! run shows exactly these seven opcodes (`0x10`, `0x80`, `0x82`, `0x83`,
//! `0x8B`, `0x8C`, `0x8D`), with `0x10`, `0x83` and `0x82` dominating.
//!
//! The response bytes were derived from observed drive behaviour; the packet
//! layout is inferred from the sector data actually returned (each read was
//! matched against the disc image). Commands that are not understood get no
//! fabricated success response; they are counted.
//!
//! # Response format
//!
//! A tagged response is `opcode, payload..., drive_status`. The **last** byte
//! is the drive status byte, not a protocol terminator. The status bit layout
//! is the reference `CDROM_STATUS_*` one (READY `0x01`, DOUBLE_SPEED `0x02`,
//! ERROR `0x10`, SPIN_UP `0x20`, DISC_IN `0x40`, DOOR `0x80`); at boot with a
//! disc inserted the reference reports `0xE3`. The Portfolio OS driver
//! (`CDROMDriver.c` `Level1EndAction`, `xbusdevice.c` `CheckStatus`) reads the
//! last byte and tests its error bit, so a failed command must end with the
//! error bit set rather than with `0xE3`. Earlier notes here called `0xE3` an
//! end marker; that reading was wrong for the tagged protocol.
//!
//! # Status byte rule
//!
//! Every tagged response ends with exactly one drive status byte:
//!
//! * For a command that operates the drive (`0x80`, `0x83`, `0x8B`, `0x8C`,
//!   `0x8D`, `READ`), the byte is `drive_status()` evaluated after the
//!   command's state effects. It is never a hardcoded terminator: the
//!   disc-in/spin-up bits follow loaded media, the door bit follows the tray,
//!   and the error/ready bits follow the latched error.
//! * A failed `READ` has no payload; its response is `[0x10, drive_status]`
//!   with ERROR set and READY clear.
//! * `0x82` GET_LAST_STATUS is a query: its trailing byte reports the stored
//!   status of the most recent command (including an error), falling back to
//!   the current drive status when no command has completed since power-on, a
//!   media change or a reset. It does not overwrite the stored status.
//! * `0x00` is the legacy two-byte form of that query (`0x82`, status).
//!
//! The disc-info (`0x8B`) and TOC (`0x8C`) payloads are computed from the
//! inserted disc's TOC (see [`lba_to_msf`] and the handlers); their trailing
//! status byte is live as well.
//!
//! # Provenance of the remaining fixed responses
//!
//! The response payloads for `0x82`, `0x83` and `0x8D` are
//! observed-reference-derived: they were captured from the reference drive
//! implementation, not from hardware documentation, and this repository holds
//! no independent evidence for the individual bytes. They are therefore
//! behavioural data, not a specification, and none of them resolves MIT
//! eligibility (see `docs/license-audit.md` section 16.1). `0x83` READ_ID in
//! particular is drive-persona identity data: the reference synthesises it
//! from a configured persona, so it describes that drive configuration rather
//! than a hardware requirement.
//!
//! Unconfirmed semantics (see KI-030): a read with `sector_count == 0` is
//! treated as one sector, MSF addresses before the 2-second lead-in saturate
//! to LBA 0, and FIFO consumption differs between status and data accesses.

use std::collections::VecDeque;

use replay3do_media::{MediaManager, TrackKind};
use serde::{Deserialize, Serialize};

pub const SECTOR_SIZE: u32 = 2048;
/// CPU cycles per CD sector at double speed.
///
/// Derived from the CD frame rate (75 sectors/s at 1x, 150 at 2x) and the
/// 12.5 MHz ARM clock: `12_500_000 / (75 * 2) = 83_333` cycles. The reference
/// subtracts a measured per-sector overhead compensation; this model does not
/// yet, so it is slightly slower than the reference and never faster.
pub const SECTOR_CYCLES_2X: u64 = replay3do_clio::ARM_CLOCK_HZ / (75 * 2);
/// Command packet length in bytes.
pub const PACKET_LEN: usize = 7;
/// Drive status byte observed at boot: READY | DOUBLE_SPEED | SPIN_UP |
/// DISC_IN | DOOR. Historically named an end-of-response marker; the last
/// byte of a tagged response is the drive status byte. It is the value of
/// `drive_status()` with a disc loaded, the tray closed and no error.
pub const RESPONSE_END: u8 = 0xE3;
/// Drive (XBUS) status bits reported as the last byte of a tagged response.
/// Layout is the reference `CDROM_STATUS_*` one, which is distinct from the
/// internal `STATUS_*` condition bits below.
///
/// Provenance: the bit meanings come from the reference implementation
/// (`opera_cdrom.h`), not from hardware documentation. The persona value
/// observed at boot is `RESPONSE_END` (`READY | DOUBLE_SPEED | SPIN_UP |
/// DISC_IN | DOOR`).
pub const DRIVE_STATUS_READY: u8 = 0x01;
pub const DRIVE_STATUS_DOUBLE_SPEED: u8 = 0x02;
pub const DRIVE_STATUS_ERROR: u8 = 0x10;
pub const DRIVE_STATUS_SPIN_UP: u8 = 0x20;
pub const DRIVE_STATUS_DISC_IN: u8 = 0x40;
pub const DRIVE_STATUS_DOOR: u8 = 0x80;
/// Drive status byte for a failed command on the boot persona: the observed
/// boot status with READY (`0x01`) cleared and ERROR (`0x10`) set. Live code
/// uses `drive_status()` so the media bits stay accurate; this constant is the
/// error persona with a disc loaded and is kept for tests/documentation.
pub const RESPONSE_STATUS_ERROR: u8 = (RESPONSE_END & !0x01) | 0x10;
/// Read command.
pub const CMD_READ: u8 = 0x10;
/// Data path check.
pub const CMD_DATA_PATH_CHECK: u8 = 0x80;
/// Read drive identification (READ_ID).
pub const CMD_READ_ID: u8 = 0x83;
/// Abort the current operation. Executed on its opcode byte alone.
pub const CMD_ABORT: u8 = 0x08;
/// Flush the data transfer.
pub const CMD_FLUSH: u8 = 0x0B;
/// Length of the padded ABORT/FLUSH response: opcode, zero padding and the
/// drive status as the last byte. Portfolio treats 32 or more bytes as an
/// error, so the response is exactly 31 bytes.
pub const ABORT_FLUSH_RESPONSE_LEN: usize = 31;

/// READ_ID (`0x83`) response, in FIFO order.
///
/// Structure: the tagged status layout is `opcode, payload..., drive_status`,
/// so the length is the payload length plus two. The READ_ID payload is the
/// five BE16 persona words (manufacturer id, device, revision, flags, driver
/// tag-table words) = 10 bytes, giving a 12-byte response. Portfolio's
/// `ReadID` (`xbusdevice.c`) parses exactly that: `0x83`, four BE16 fields,
/// the tag-table word, then one status byte with the error bit `0x10`.
///
/// Provenance: the payload is OBSERVED drive-persona data from the reference
/// (`cdrom_cmd_read_id` calls `cdrom_status_tagged` with a 10-byte payload),
/// not a hardware specification. The manufacturer id `0x0010` is MEI and the
/// device `0x0001` is CD-ROM; revision, flags and tag-table words are zero.
/// This repository has no independent evidence for the values and the
/// observation does not resolve MIT eligibility.
///
/// A previous 13-byte stream carried one spurious `0x00` payload byte before
/// the status byte. That made the status byte the 13th byte while the driver
/// consumed 12, leaving one byte queued and `POLST` asserted. Removing the
/// spurious byte is a structural correction, not truncation: all 10 persona
/// payload bytes and the drive status byte are still delivered.
pub const READ_ID_RESPONSE: [u8; 12] = [
    CMD_READ_ID,
    0x00,
    0x10, // manufacturer id 0x0010 (MEI)
    0x00,
    0x01, // manufacturer device 0x0001 (CD-ROM)
    0x00,
    0x00, // manufacturer revision
    0x00,
    0x00, // manufacturer flags
    0x00,
    0x00, // driver tag table words
    RESPONSE_END,
];

/// XBUS controller address, selected by the low four bits of CLIO `0x500`.
/// The controller is the bus itself, not a drive: Portfolio uses it to read
/// the bus identity and poll state.
pub const XBUS_CONTROLLER: u32 = 0x0F;
/// Trailing status byte of the XBUS controller READ_ID response.
///
/// This is OBSERVED controller-persona data, not a hardware specification.
/// Read in the drive status bit layout it is READY | SPIN_UP | DISC_IN |
/// DOOR with DOUBLE_SPEED clear (`0xE1`), which is exactly the drive's boot
/// status `0xE3` minus the double-speed bit. The controller is the bus
/// interface and has no disc or tray of its own, so those bits must not be
/// interpreted as drive state: the byte is a fixed identity value and this
/// repository has no independent evidence for its bit meanings. Earlier
/// documentation called it "READY only", which contradicted the value.
pub const XBUS_CONTROLLER_STATUS: u8 = 0xE1;

/// READ_ID response produced by the XBUS controller path: opcode, the same
/// MEI manufacturer `0x0010` / CD-ROM device `0x0001` identity words as the
/// drive, zero revision/flags/tag-table words, and the controller status
/// [`XBUS_CONTROLLER_STATUS`].
pub const XBUS_CONTROLLER_READ_ID: [u8; 12] = [
    CMD_READ_ID,
    0x00,
    0x10,
    0x00,
    0x01,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    0x00,
    XBUS_CONTROLLER_STATUS,
];

pub const STATUS_DATA_AVAILABLE: u32 = 1 << 0;
pub const STATUS_BUSY: u32 = 1 << 1;
pub const STATUS_MEDIA_CHANGED: u32 = 1 << 2;
pub const STATUS_ERROR: u32 = 1 << 3;
pub const STATUS_MESSAGE: u32 = 1 << 4;
/// Poll bit indicating a response/status byte is available (`POLST`).
pub const POLL_RESPONSE: u32 = 0x10;
/// Poll bit indicating sector data is available (`POLDT`).
pub const POLL_DATA: u32 = 0x20;
/// Poll bit indicating a media/disc-change condition (`POLMA`).
pub const POLL_MEDIA: u32 = 0x40;
/// Poll control bit 3. It is latched with the other low bits like the
/// reference register; the reference trace does not show it resetting the
/// FIFOs on a write, so no one-shot reset side effect is modelled.
pub const POLL_RESET: u32 = 0x08;
/// Poll control bit: media-access/power-on state (`POLRE`), cleared by
/// writing one.
pub const POLL_POWER_ON: u32 = 0x80;
/// Guest interrupt enable for the response/status condition (`POLSTMASK`).
pub const POLL_ENABLE_STATUS: u32 = 0x01;
/// Guest interrupt enable for the data-ready condition (`POLDTMASK`).
pub const POLL_ENABLE_DATA: u32 = 0x02;
/// Guest interrupt enable for the media/disc-change condition (`POLMAMASK`).
pub const POLL_ENABLE_MEDIA: u32 = 0x04;
/// Maximum response bytes buffered (hardware FIFO depth is unconfirmed).
pub const RESPONSE_FIFO_CAPACITY: usize = 32;

/// Identity of the inserted disc, derived from its TOC and ISO volume.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscId {
    pub tracks: usize,
    pub leadout_lba: u32,
    pub volume_id: Option<String>,
    pub volume_space: Option<u32>,
}

/// CD-ROM diagnostics.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CdromStats {
    pub commands: u64,
    pub unsupported_commands: u64,
    pub sectors_read: u64,
    pub read_errors: u64,
    pub disc_changes: u64,
    pub interrupts: u64,
    pub last_command: u8,
    pub response_overflows: u64,
}

/// Semantic CD/XBUS event recorded at the device processing point.
///
/// Events carry the request id of the command packet they belong to, so a
/// command can be followed from its first byte to its sectors, error or
/// interrupt. Raw MMIO accesses are a separate (bus-level) trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CdEvent {
    CommandByte {
        request: u64,
        value: u8,
    },
    PacketComplete {
        request: u64,
        command: u8,
    },
    CommandAccepted {
        request: u64,
        command: u8,
        read: bool,
    },
    ReadBegin {
        request: u64,
        lba: u32,
        sectors: u32,
        sector_size: u32,
    },
    SectorReady {
        request: u64,
        lba: u32,
        queued_bytes: u32,
        remaining_sectors: u32,
    },
    FifoDrained {
        request: u64,
        lba: u32,
    },
    ReadError {
        request: u64,
        status: u32,
    },
    Abort {
        request: u64,
    },
    Interrupt {
        request: u64,
        cause: u32,
        delivered: bool,
    },
    MaskChanged {
        request: u64,
        poll: u32,
    },
    Reset {
        generation: u64,
    },
    DiscChange {
        inserted: bool,
        generation: u64,
    },
}

impl CdEvent {
    /// Stable short name for trace output.
    pub fn name(self) -> &'static str {
        match self {
            Self::CommandByte { .. } => "command_byte",
            Self::PacketComplete { .. } => "packet_complete",
            Self::CommandAccepted { .. } => "command_accepted",
            Self::ReadBegin { .. } => "read_begin",
            Self::SectorReady { .. } => "sector_ready",
            Self::FifoDrained { .. } => "fifo_drained",
            Self::ReadError { .. } => "read_error",
            Self::Abort { .. } => "abort",
            Self::Interrupt { .. } => "interrupt",
            Self::MaskChanged { .. } => "mask_changed",
            Self::Reset { .. } => "reset",
            Self::DiscChange { .. } => "disc_change",
        }
    }
}

/// CD-ROM device state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cdrom {
    pub selected: u32,
    pub status: u32,
    /// Guest control bits only (interrupt enables in the low three bits plus
    /// the power-on `POLRE` bit). Device status bits are derived on read.
    pub poll: u32,
    pub current_lba: u32,
    pub pending_sectors: u32,
    /// TOC leadout in LBA. Zero means the leadout is unknown, not that no
    /// disc is loaded: media presence is `disc_present`.
    pub disc_leadout: u32,
    /// A disc is loaded. Set by insert/eject notification and reconciled with
    /// the media manager's TOC on every command; it is not inferred from
    /// `disc_leadout`.
    #[serde(default)]
    pub disc_present: bool,
    pub tray_open: bool,
    /// Mirrors the `STATUS_MEDIA_CHANGED` condition bit; both are raised by a
    /// disc-change notification and cleared together by a poll write or
    /// reset.
    pub disc_changed: bool,
    pub interrupt_pending: bool,
    pub last_command: u8,
    pub command_name: String,
    pub disc_id: DiscId,
    /// True when the last data read failed, so an error can be told apart
    /// from a valid sector that happens to contain zero bytes.
    pub last_read_error: bool,
    /// Drive status byte of the most recent command, or `None` when no
    /// command has completed since power-on, a media change or a reset. The
    /// `0x82` query reports this without overwriting it.
    #[serde(default)]
    pub last_status: Option<u8>,
    /// XBUS controller path: device condition bits (high nibble).
    pub ctrl_poldev: u32,
    ctrl_cmd: [u8; PACKET_LEN],
    ctrl_cmd_len: usize,
    ctrl_status: VecDeque<u8>,
    packet: Vec<u8>,
    out: VecDeque<u8>,
    response: VecDeque<u8>,
    pub stats: CdromStats,
    /// Bounded semantic event log for the debugger (not saved).
    #[serde(skip)]
    pub events: std::collections::VecDeque<CdEvent>,
    #[serde(skip)]
    pub event_limit: usize,
    /// Id of the current command packet; increments at its first byte.
    #[serde(default)]
    pub request_id: u64,
    /// Id of the command packet the device accepted.
    #[serde(default)]
    pub accepted_id: u64,
    /// Id of the active asynchronous READ; stays fixed until it completes.
    #[serde(default)]
    pub read_id: u64,
    /// Id of the last completed READ.
    #[serde(default)]
    pub completion_id: u64,
    /// Increments on every media change.
    #[serde(default)]
    pub media_generation: u64,
    /// Increments on every device reset.
    #[serde(default)]
    pub reset_generation: u64,
    /// Last interrupt cause observed, to avoid logging an unchanged level.
    #[serde(skip)]
    last_interrupt_cause: u32,
    /// CPU cycles since power-on, advanced by the bus. Persisted since v6 so
    /// a restored CD keeps its sector pacing phase.
    pub clock: u64,
    /// CPU cycle at which the next sector of the active READ may be loaded.
    /// Persisted since v6, like `clock`.
    next_sector_cycle: u64,
}

impl Default for Cdrom {
    fn default() -> Self {
        Self::new()
    }
}

impl Cdrom {
    pub fn new() -> Self {
        Self {
            selected: 0,
            status: 0,
            poll: 0x0F,
            current_lba: 0,
            pending_sectors: 0,
            disc_leadout: 0,
            disc_present: false,
            // A console powers on with the tray closed; `notify_disc_change`
            // tracks the open/closed state afterwards (insert closes it,
            // eject opens it). The Boot ROM's drive status reports the door
            // bit for this state.
            tray_open: false,
            // Power-on matches a reset: no pending media-change notification.
            disc_changed: false,
            interrupt_pending: false,
            last_command: 0,
            command_name: String::new(),
            disc_id: DiscId::default(),
            last_read_error: false,
            last_status: None,
            ctrl_poldev: 0,
            ctrl_cmd: [0; PACKET_LEN],
            ctrl_cmd_len: 0,
            ctrl_status: VecDeque::new(),
            packet: Vec::with_capacity(PACKET_LEN),
            out: VecDeque::new(),
            response: VecDeque::new(),
            stats: CdromStats::default(),
            events: std::collections::VecDeque::new(),
            event_limit: 0,
            request_id: 0,
            accepted_id: 0,
            read_id: 0,
            completion_id: 0,
            media_generation: 0,
            reset_generation: 0,
            last_interrupt_cause: 0,
            clock: 0,
            next_sector_cycle: 0,
        }
    }

    /// Check the invariants a decoded save state must satisfy.
    ///
    /// The FIFOs are bounded in normal operation: sector data is fetched one
    /// 2048-byte sector at a time, tagged responses respect the response
    /// capacity, and a READ packet carries at most 255 sectors. A crafted
    /// state with a huge `pending_sectors` or FIFO would otherwise turn every
    /// later access into unbounded work, and an out-of-range packet length
    /// would desynchronise command assembly.
    pub fn validate_state(&self) -> Result<(), String> {
        if self.out.len() > SECTOR_SIZE as usize {
            return Err(format!(
                "data FIFO has {} bytes, at most {SECTOR_SIZE} expected",
                self.out.len()
            ));
        }
        if self.response.len() > RESPONSE_FIFO_CAPACITY {
            return Err(format!(
                "response FIFO has {} bytes, capacity is {RESPONSE_FIFO_CAPACITY}",
                self.response.len()
            ));
        }
        if self.ctrl_status.len() > RESPONSE_FIFO_CAPACITY {
            return Err(format!(
                "controller FIFO has {} bytes, capacity is {RESPONSE_FIFO_CAPACITY}",
                self.ctrl_status.len()
            ));
        }
        if self.packet.len() >= PACKET_LEN {
            return Err(format!(
                "command packet holds {} bytes, at most {PACKET_LEN} expected",
                self.packet.len()
            ));
        }
        if self.ctrl_cmd_len > PACKET_LEN {
            return Err(format!(
                "controller packet length {} exceeds {PACKET_LEN}",
                self.ctrl_cmd_len
            ));
        }
        if self.disc_changed != (self.status & STATUS_MEDIA_CHANGED != 0) {
            return Err(format!(
                "disc_changed {} disagrees with status {:#04x}",
                self.disc_changed, self.status
            ));
        }
        // A READ packet's sector count is currently one byte (zero is
        // normalised to one), so no legitimate transfer exceeds 255 sectors.
        if self.pending_sectors > 255 {
            return Err(format!(
                "pending_sectors {} exceeds the one-byte packet field",
                self.pending_sectors
            ));
        }
        if self.poll & !(POLL_POWER_ON | 0x0F) != 0 {
            return Err(format!("poll latch {:#04x} has undefined bits", self.poll));
        }
        if self.status & !0x1F != 0 {
            return Err(format!("status {:#04x} has undefined bits", self.status));
        }
        // v6 persists the pacing phase. A valid deadline is never more than
        // one sector period ahead of the clock (the fetch rule takes the max
        // of the old deadline and the clock before adding one period).
        if self.next_sector_cycle > self.clock.saturating_add(SECTOR_CYCLES_2X) {
            return Err(format!(
                "pacing deadline {} is more than one sector period ahead of clock {}",
                self.next_sector_cycle, self.clock
            ));
        }
        Ok(())
    }

    /// Enable the bounded semantic event log (`0` disables and frees it).
    pub fn enable_events(&mut self, limit: usize) {
        self.event_limit = limit;
        self.events.clear();
        if limit == 0 {
            self.events.shrink_to_fit();
        }
    }

    /// Take the events recorded since the last drain.
    pub fn take_events(&mut self) -> Vec<CdEvent> {
        self.events.drain(..).collect()
    }

    fn push_event(&mut self, event: CdEvent) {
        if self.event_limit == 0 {
            return;
        }
        if self.events.len() == self.event_limit {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    pub fn reset(&mut self) {
        self.status = 0;
        self.poll = 0x0F;
        self.current_lba = 0;
        self.pending_sectors = 0;
        self.out.clear();
        self.response.clear();
        self.packet.clear();
        self.interrupt_pending = false;
        // A normal reset clears the error and media-change notifications too,
        // so the next boot starts from the same state as a fresh device.
        self.last_read_error = false;
        self.clear_media_changed();
        // The previous command outcome is no longer meaningful; `0x82` falls
        // back to the current drive status until a command completes.
        self.last_status = None;
        self.ctrl_poldev = 0;
        self.ctrl_cmd_len = 0;
        self.ctrl_status.clear();
        self.reset_generation = self.reset_generation.wrapping_add(1);
        self.last_interrupt_cause = 0;
        self.push_event(CdEvent::Reset {
            generation: self.reset_generation,
        });
    }

    /// Called by the machine when a disc is inserted or ejected.
    ///
    /// This is the single media-change event: it updates the tray and media
    /// presence, raises both `disc_changed` and `STATUS_MEDIA_CHANGED`, and
    /// invalidates the previous command status. A guest poll write (or a
    /// reset) clears the notification pair.
    pub fn notify_disc_change(&mut self, inserted: bool) {
        // A disc change invalidates any buffered response or in-flight
        // sector transfer and any partially assembled packet: those belong to
        // the drive and describe the old disc. The XBUS controller state
        // (`ctrl_*`) is bus-level hardware and is deliberately preserved, as
        // is the shared poll latch (guest control bits).
        self.out.clear();
        self.response.clear();
        self.packet.clear();
        self.pending_sectors = 0;
        self.current_lba = 0;
        self.tray_open = !inserted;
        // Media presence is a drive state, not something derived from the TOC:
        // immediately after insertion the TOC may not have been read yet.
        self.disc_present = inserted;
        // A disc change invalidates the previous error and device status; the
        // media-change notification is the only status that survives it.
        self.status &= !(STATUS_ERROR | STATUS_DATA_AVAILABLE | STATUS_BUSY | STATUS_MESSAGE);
        self.raise_media_changed();
        self.disc_id = DiscId::default();
        self.disc_leadout = 0;
        self.last_read_error = false;
        self.last_status = None;
        self.stats.disc_changes += 1;
        self.media_generation = self.media_generation.wrapping_add(1);
        self.push_event(CdEvent::DiscChange {
            inserted,
            generation: self.media_generation,
        });
    }

    /// Raise the media-change notification on both representations at once.
    fn raise_media_changed(&mut self) {
        self.disc_changed = true;
        self.status |= STATUS_MEDIA_CHANGED;
    }

    /// Clear the media-change notification on both representations at once.
    fn clear_media_changed(&mut self) {
        self.disc_changed = false;
        self.status &= !STATUS_MEDIA_CHANGED;
    }

    /// Whether the device currently asserts the CD-ROM interrupt line.
    ///
    /// The reference (`opera_cdrom_update_fiq`) combines level conditions with
    /// the guest enable bits: status-ready (`POLST` & `POLSTMASK`), data-ready
    /// (`POLDT` & `POLDTMASK`) and media (`POLMA` & `POLMAMASK`). Command
    /// completion and read errors both surface as a queued status response, so
    /// they use the status source rather than a separate line.
    ///
    /// The line is level-sensitive: after the guest acknowledges the CLIO
    /// latch it is asserted again on the next step while the condition holds.
    /// `interrupt_pending` carries latched notifications (and is consumed by
    /// this call); `stats.interrupts` counts those latched deliveries. Level
    /// assertions are re-evaluated every step and are deliberately not
    /// counted, which would otherwise inflate the counter per instruction.
    pub fn take_interrupt(&mut self) -> bool {
        let delivered = self.take_interrupt_inner();
        let cause = self.interrupt_cause();
        if delivered || cause != self.last_interrupt_cause {
            self.push_event(CdEvent::Interrupt {
                request: if self.read_id != 0 {
                    self.read_id
                } else {
                    self.accepted_id
                },
                cause,
                delivered,
            });
            self.last_interrupt_cause = cause;
        }
        delivered
    }

    /// Re-establish derived interrupt bookkeeping after a save-state restore.
    ///
    /// `last_interrupt_cause` is not saved, so it is recomputed instead of
    /// defaulting to zero (which would emit a duplicate level event).
    pub fn resync_after_restore(&mut self) {
        self.last_interrupt_cause = self.interrupt_cause();
    }

    /// Bit 0: status response, bit 1: data available, bit 2: media change.
    pub fn interrupt_cause(&self) -> u32 {
        let status_ready =
            (!self.response.is_empty() && !self.transfer_active()) || !self.ctrl_status.is_empty();
        let mut cause = 0;
        if status_ready {
            cause |= 1;
        }
        if self.data_available() {
            cause |= 2;
        }
        if self.status & STATUS_MEDIA_CHANGED != 0 {
            cause |= 4;
        }
        cause
    }

    fn take_interrupt_inner(&mut self) -> bool {
        // The interrupt request is a device-level line, not an MMIO window
        // view: the XBUS selection only chooses which register bank a load
        // or store addresses. A pending drive or controller condition keeps
        // requesting the FIQ while the guest scans other slots, which is why
        // the OS handler walks every device. `poll_value` remains windowed.
        //
        // The controller path queues its READ_ID response in `ctrl_status`,
        // not `response`, and must be part of the same line.
        // A drive READ transfer masks the drive status (the data path owns
        // the FIFO) but never the separate controller queue.
        let status_ready =
            (!self.response.is_empty() && !self.transfer_active()) || !self.ctrl_status.is_empty();
        let data_ready = self.data_available();
        let media_changed = self.status & STATUS_MEDIA_CHANGED != 0;
        let level = (status_ready && self.poll & POLL_ENABLE_STATUS != 0)
            || (data_ready && self.poll & POLL_ENABLE_DATA != 0)
            || (media_changed && self.poll & POLL_ENABLE_MEDIA != 0);
        if self.interrupt_pending {
            self.interrupt_pending = false;
            self.stats.interrupts += 1;
            return true;
        }
        level
    }

    /// Physical drive data availability: FIFO bytes, or a pending sector that
    /// the pacing clock has released. This is device state, not a window
    /// view: the XBUS DMA uses it regardless of which slot is selected.
    ///
    /// A DMA burst runs in zero emulated time, so it can only consume sectors
    /// already released. A burst longer than one sector therefore stops at
    /// the next pacing boundary, keeps the remaining length in the MADAM DMA
    /// length register and is counted in `xbus_dma_underruns`; it is not a
    /// silent success. Retriggering after the next sector is ready continues
    /// the transfer.
    pub fn has_data(&self) -> bool {
        // Physical availability for DMA/backpressure: unlike the POLL_DATA
        // view it does not depend on the last command being READ, but it does
        // respect the pacing clock.
        !self.out.is_empty() || (self.pending_sectors > 0 && self.clock >= self.next_sector_cycle)
    }

    /// Advance the CD clock by `cycles` CPU cycles.
    ///
    /// Sector delivery is paced by the drive speed: one sector every
    /// [`SECTOR_CYCLES_2X`] cycles at double speed (75 sectors/s at 1x,
    /// derived from the CD frame rate and the ARM clock). The clock is
    /// persisted in a save state since v6.
    pub fn tick(&mut self, cycles: u32) {
        self.clock = self.clock.saturating_add(cycles as u64);
    }

    /// Status bytes readable through the selected MMIO window (`0x580`):
    /// the controller queue at `0x0F`, the drive response at device 0, and
    /// nothing for an unpopulated slot (which reads as open bus).
    pub fn has_status(&self) -> bool {
        if self.controller_selected() {
            return !self.ctrl_status.is_empty();
        }
        self.drive_selected() && !self.response.is_empty()
    }

    /// Number of bytes waiting in the data FIFO (diagnostics/tests).
    pub fn queued_bytes(&self) -> usize {
        self.out.len()
    }

    /// Number of response bytes waiting (diagnostics/tests).
    pub fn queued_status(&self) -> usize {
        self.response.len()
    }

    /// Side-effect free data peek: the next queued byte, or 0.
    pub fn peek_data_byte(&self) -> u32 {
        self.out.front().copied().unwrap_or(0) as u32
    }

    /// Side-effect free response peek.
    pub fn peek_status(&self) -> u32 {
        self.response.front().copied().unwrap_or(0) as u32
    }

    pub fn peek_selected(&self) -> u32 {
        self.selected
    }

    /// True while a READ transfer still has data queued or sectors pending.
    fn transfer_active(&self) -> bool {
        self.last_command == CMD_READ && (self.pending_sectors > 0 || !self.out.is_empty())
    }

    /// True when sector data can be read from the data FIFO now.
    fn data_available(&self) -> bool {
        !self.out.is_empty()
            || (self.last_command == CMD_READ
                && self.pending_sectors > 0
                && self.clock >= self.next_sector_cycle)
    }

    /// Drive (XBUS) status byte reported as the last byte of a tagged
    /// response (the `xbus_status` byte in the reference protocol).
    ///
    /// This is separate from `status`: `status` holds internal conditions
    /// (`STATUS_*`, a different bit layout), while this byte uses the
    /// reference `CDROM_STATUS_*` layout that the guest driver parses.
    ///
    /// Derived from modeled drive state rather than hardcoded: the
    /// double-speed persona bit is always set; the door bit is set while the
    /// tray is closed; disc-in and spin-up are set while a disc is loaded
    /// (`disc_present`, reconciled with the TOC by `refresh_disc_info`); a
    /// latched error sets the error bit and clears READY.
    ///
    /// This is the one producer for the trailing status byte of every tagged
    /// drive response (see the module status-byte rule). `0x82` reports the
    /// stored status of the previous command instead.
    ///
    /// Limits: the remaining bits are the observed drive persona, not a
    /// hardware specification.
    fn drive_status(&self) -> u8 {
        let mut drive = DRIVE_STATUS_DOUBLE_SPEED;
        if !self.tray_open {
            drive |= DRIVE_STATUS_DOOR;
        }
        if self.disc_present {
            drive |= DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP;
        }
        if self.status & STATUS_ERROR != 0 {
            drive |= DRIVE_STATUS_ERROR;
        } else {
            drive |= DRIVE_STATUS_READY;
        }
        drive
    }

    /// XBUS device address currently selected by the guest (low four bits of
    /// CLIO `0x500`). Devices other than the CD-ROM and the controller are
    /// not modelled: their window reads the open bus (condition bits high in
    /// the poll register, `0xFF` from the status/data registers) and writes
    /// are discarded.
    pub fn selected_device(&self) -> u32 {
        self.selected & 0x0F
    }

    /// Whether the guest has selected the XBUS controller rather than a
    /// device.
    fn controller_selected(&self) -> bool {
        self.selected_device() == XBUS_CONTROLLER
    }

    /// Whether the drive (device 0) is selected. The drive's FIFOs and
    /// condition bits belong to that device window.
    fn drive_selected(&self) -> bool {
        self.selected_device() == 0
    }

    /// Poll register value shared by every XBUS selection.
    ///
    /// The poll latch is one register on the bus, not one per device: the
    /// reference trace shows the low nibble written while one device is
    /// selected being read back after another is selected. The low nibble is
    /// the guest control/enable state, bit 7 is the power-on (`POLRE`) state,
    /// and the upper condition bits are derived from the drive state.
    fn poll_value(&self) -> u32 {
        let mut value = self.poll & (POLL_POWER_ON | 0x0F);
        if self.controller_selected() {
            if !self.ctrl_status.is_empty() {
                value |= POLL_RESPONSE;
            }
        } else if self.drive_selected() {
            if !self.response.is_empty() && !self.transfer_active() {
                value |= POLL_RESPONSE;
            }
            if self.data_available() {
                value |= POLL_DATA;
            }
            if self.status & STATUS_MEDIA_CHANGED != 0 {
                value |= POLL_MEDIA;
            }
        } else {
            // An unpopulated XBUS slot floats the condition bits high (open
            // bus). The OS probe waits for the status bit before reading an
            // identity packet, so returning zero here would stall the scan.
            value |= POLL_RESPONSE | POLL_DATA;
        }
        value
    }

    /// Write the shared poll latch: bit 7 is cleared by writing one, the low
    /// four bits are latched, and a poll write clears the media-change
    /// notification.
    fn write_poll(&mut self, value: u32) {
        // Bit 3 is the local reset mask: it clears the FIFOs, any in-flight
        // transfer and the latched error. The bit is also kept in the latch
        // (the reference reads it back), unlike a one-shot-only model.
        if value & POLL_RESET != 0 {
            // Invariant after a poll reset: no FIFO holds a byte, no packet
            // is half assembled, no transfer is pending and no condition is
            // latched. `status` is cleared as a whole rather than only the
            // error bit: BUSY/DATA_AVAILABLE/MESSAGE describe the transfer
            // that was just discarded, and the media-change bit is cleared
            // below by the normal poll-write path.
            self.out.clear();
            self.response.clear();
            self.packet.clear();
            self.pending_sectors = 0;
            self.last_read_error = false;
            self.status = 0;
            self.last_status = None;
            self.interrupt_pending = false;
            self.ctrl_status.clear();
            self.ctrl_cmd_len = 0;
            self.ctrl_poldev &= !0xF0;
        }
        if value & POLL_POWER_ON != 0 {
            self.poll &= !POLL_POWER_ON;
        }
        self.clear_media_changed();
        let new_poll = (self.poll & POLL_POWER_ON) | (value & 0x0F);
        if new_poll != self.poll {
            self.poll = new_poll;
            self.push_event(CdEvent::MaskChanged {
                request: self.accepted_id,
                poll: self.poll,
            });
        }
    }

    /// Upper-lane poll RMW merge: preserve latched bits 0-3 (including reset
    /// bit 3 readback) and apply the power-on write-1-to-clear command, but do
    /// NOT trigger a reset. An upper-lane subword write cannot intentionally
    /// set bit 3 (it lives in the poll LSB lane), so any bit 3 present in the
    /// merged value came from rmw_base latch preservation.
    pub fn write_poll_merged_upper(&mut self, value: u32) {
        if value & POLL_POWER_ON != 0 {
            self.poll &= !POLL_POWER_ON;
        }
        self.clear_media_changed();
        let new_poll = (self.poll & POLL_POWER_ON) | (value & 0x0F);
        if new_poll != self.poll {
            self.poll = new_poll;
            self.push_event(CdEvent::MaskChanged {
                request: self.accepted_id,
                poll: self.poll,
            });
        }
    }

    fn controller_write_command(&mut self, byte: u8) {
        if self.ctrl_cmd_len < PACKET_LEN {
            self.ctrl_cmd[self.ctrl_cmd_len] = byte;
            self.ctrl_cmd_len += 1;
        }
        if self.ctrl_cmd_len == PACKET_LEN {
            // The controller only answers the identity query itself; every
            // other packet is for a device and is dropped here. The response
            // queue is bounded like the drive FIFO: an unbounded queue would
            // be a guest-triggerable memory growth.
            if self.ctrl_cmd[0] == CMD_READ_ID {
                if self.ctrl_status.len() + XBUS_CONTROLLER_READ_ID.len() > RESPONSE_FIFO_CAPACITY {
                    self.stats.response_overflows += 1;
                } else {
                    self.ctrl_status.extend(XBUS_CONTROLLER_READ_ID);
                    self.ctrl_poldev |= POLL_RESPONSE;
                }
            }
            self.ctrl_cmd_len = 0;
        }
    }

    fn controller_read_status(&mut self) -> u32 {
        let byte = self.ctrl_status.pop_front().unwrap_or(0);
        if self.ctrl_status.is_empty() {
            self.ctrl_poldev &= !POLL_RESPONSE;
        }
        byte as u32
    }

    /// Read a CD-ROM register.
    pub fn read(&mut self, offset: u32, media: &mut MediaManager) -> u32 {
        match offset {
            // 0x500 is the bus-level device-select register, not a device
            // register: it reads back the last written selection for every
            // device (see `selected_device`).
            0x500..=0x53F => self.selected,
            0x540..=0x57F => {
                // One shared poll latch for every selection. The condition
                // bits of the controller path are additionally folded in
                // when it is selected.
                let mut value = self.poll_value();
                if self.controller_selected() {
                    value |= self.ctrl_poldev & 0xF0;
                }
                value
            }
            0x580..=0x5BF => self.read_status_byte(),
            0x5C0..=0x5FF => self.read_data_byte(media),
            _ => 0,
        }
    }

    /// Read one response byte (register `0x580`).
    pub fn read_status_byte(&mut self) -> u32 {
        if self.controller_selected() {
            return self.controller_read_status();
        }
        if !self.drive_selected() {
            // Open bus on an unpopulated slot.
            return 0xFF;
        }
        let b = self.response.pop_front().unwrap_or(0);
        b as u32
    }

    /// Read one data byte (register `0x5C0`).
    pub fn read_data_byte(&mut self, media: &mut MediaManager) -> u32 {
        if !self.drive_selected() {
            // Open bus on an unpopulated slot.
            return 0xFF;
        }
        if let Some(b) = self.out.pop_front() {
            if self.pending_sectors == 0
                && self.out.is_empty()
                && self.read_id != 0
                && self.completion_id != self.read_id
            {
                // The drive-side transfer is finished: every requested sector
                // was supplied and the data FIFO is empty. This is NOT the OS
                // I/O completion, which also needs DMA, interrupt delivery and
                // the OS driver's own bookkeeping.
                self.completion_id = self.read_id;
                self.push_event(CdEvent::FifoDrained {
                    request: self.read_id,
                    lba: self.current_lba,
                });
            }
            return b as u32;
        }
        if self.pending_sectors > 0 {
            if self.clock < self.next_sector_cycle {
                // The next sector is not on the data line yet. The guest
                // polls POLL_DATA; a read in between returns an empty FIFO.
                return 0;
            }
            self.fetch_sector(media);
            // Do not bank credit while the guest was idle: the next deadline
            // is one full period after the later of the old deadline and the
            // current clock. Taking `max` before adding (not after) is what
            // keeps a long idle from making the following sector immediate.
            // The deadline is persisted since v6, so a restored state keeps
            // this phase instead of restarting it.
            self.next_sector_cycle = self
                .next_sector_cycle
                .max(self.clock)
                .saturating_add(SECTOR_CYCLES_2X);
            return self.out.pop_front().unwrap_or(0) as u32;
        }
        0
    }

    fn fetch_sector(&mut self, media: &mut MediaManager) -> bool {
        let mut buf = [0u8; SECTOR_SIZE as usize];
        match media.read_sector(self.current_lba, &mut buf) {
            Ok(true) => {
                // A successful read clears a previous read error; the error
                // state is not sticky across successful sectors.
                self.status &= !STATUS_ERROR;
                self.last_read_error = false;
                self.out.extend(buf.iter().copied());
                let lba = self.current_lba;
                self.current_lba = self.current_lba.wrapping_add(1);
                self.pending_sectors -= 1;
                self.stats.sectors_read += 1;
                self.push_event(CdEvent::SectorReady {
                    request: self.read_id,
                    lba,
                    queued_bytes: self.out.len() as u32,
                    remaining_sectors: self.pending_sectors,
                });
                true
            }
            Ok(false) | Err(_) => {
                // A failed sector must not leave the normal READ completion
                // as the final status; replace it with the error status.
                self.fail_read();
                self.push_event(CdEvent::ReadError {
                    request: self.read_id,
                    status: self.status,
                });
                false
            }
        }
    }

    /// Record a READ failure and publish the guest-visible error status.
    ///
    /// The reference sets the drive ERROR bit, clears READY, drops the
    /// transfer and returns a tagged error status (MEI error code
    /// `end_address` for a range error). The last response byte is the drive
    /// status, so appending `0xE3` after an error would hide it from the
    /// driver; the error response therefore ends with the error status.
    fn fail_read(&mut self) {
        self.pending_sectors = 0;
        self.out.clear();
        self.status |= STATUS_ERROR;
        self.last_read_error = true;
        self.stats.read_errors += 1;
        // The error response carries the live drive status (ERROR set, READY
        // clear) so media bits stay accurate; record it as the last command
        // status before `0x82` can clear the latched error.
        let status = self.drive_status();
        self.last_status = Some(status);
        // Replace a still-queued normal completion instead of leaving two
        // contradictory responses. If the guest already consumed it, the
        // error response is appended and is still the last status.
        if self.response.len() == 2
            && self.response[0] == CMD_READ
            && self.response[1] & DRIVE_STATUS_ERROR == 0
        {
            self.response.clear();
        }
        self.push_response(&[CMD_READ, status]);
    }

    /// Whether a READ of `count` sectors at `lba` fits on the inserted disc.
    ///
    /// A missing disc or unknown leadout is rejected: without a disc there is
    /// nothing to read. `count` is the already-normalised sector count.
    fn read_range_valid(&self, lba: u32, count: u32) -> bool {
        let leadout = self.disc_leadout;
        leadout != 0 && lba < leadout && count <= leadout - lba
    }

    /// Read-side base for a bus subword RMW merge.
    ///
    /// Unlike [`read`], this returns only the latched write-state for registers
    /// whose read value includes dynamic status or write-1-to-act command bits.
    /// Using the full read value as an RMW base would re-trigger command bits
    /// (poll reset bit 3, power-on clear bit 7) or fold read-only status bits
    /// into a merged write.
    pub fn rmw_base(&self, offset: u32) -> u32 {
        match offset {
            0x500..=0x53F => self.selected,
            // Enable latch bits 0-3. Bit 3 is the reset-mask latch (readable)
            // but is also a reset trigger; the bus suppresses re-triggering it
            // on upper-lane RMW merges (see write_poll_merged_upper). Exclude
            // power-on bit 7: write-1-to-clear command, so preserving it from a
            // read-back would clear power-on on an unrelated subword write.
            // Condition bits are read-only and must not be merged into a write.
            0x540..=0x57F => self.poll & 0x0F,
            _ => 0,
        }
    }

    /// Write a CD-ROM register.
    pub fn write(&mut self, offset: u32, value: u32, media: &mut MediaManager) {
        match offset {
            0x500..=0x53F => self.selected = value,
            0x540..=0x57F => self.write_poll(value),
            // Byte-wide FIFOs: a 32-bit store contributes its low byte.
            0x580..=0x5BF => {
                if self.controller_selected() {
                    self.controller_write_command((value & 0xFF) as u8);
                } else if self.drive_selected() {
                    self.write_command(&[(value & 0xFF) as u8], media);
                }
            }
            0x5C0..=0x5FF => {
                if self.drive_selected() {
                    self.write_param(&[(value & 0xFF) as u8], media);
                }
            }
            _ => {}
        }
    }

    /// Push bytes into the command FIFO. Every complete 7-byte packet is
    /// executed.
    pub fn write_command(&mut self, bytes: &[u8], media: &mut MediaManager) {
        if self.controller_selected() {
            for &b in bytes {
                self.controller_write_command(b);
            }
            return;
        }
        for &b in bytes {
            if self.packet.is_empty() {
                self.request_id = self.request_id.wrapping_add(1);
            }
            let request = self.request_id;
            self.push_event(CdEvent::CommandByte { request, value: b });
            // ABORT is executed on its opcode byte alone (the reference
            // parser checks `cmd[0] == 0x08` before the seven-byte count).
            // Without this a one-byte ABORT would consume the next six bytes
            // of a following command and desynchronise the packet stream.
            if self.packet.is_empty() && b == CMD_ABORT {
                self.execute_immediate_abort();
                continue;
            }
            self.packet.push(b);
            if self.packet.len() == PACKET_LEN {
                let packet: [u8; PACKET_LEN] =
                    self.packet.as_slice().try_into().expect("length checked");
                self.packet.clear();
                self.push_event(CdEvent::PacketComplete {
                    request,
                    command: packet[0],
                });
                self.execute_packet(packet, media);
            }
        }
    }

    /// Parameter FIFO. The 3DO command packets are sent whole through
    /// `0x580`, so parameter bytes are appended to the current packet.
    pub fn write_param(&mut self, bytes: &[u8], media: &mut MediaManager) {
        if self.controller_selected() {
            return;
        }
        self.write_command(bytes, media);
    }

    fn push_response(&mut self, bytes: &[u8]) {
        // Never expose a truncated response: a response either fits whole or
        // is dropped whole and counted. Partial status streams would be
        // misparsed by the guest as a different response.
        if self.response.len() + bytes.len() > RESPONSE_FIFO_CAPACITY {
            self.stats.response_overflows += 1;
            return;
        }
        self.response.extend(bytes.iter().copied());
    }

    fn execute_packet(&mut self, packet: [u8; PACKET_LEN], media: &mut MediaManager) {
        // A command starts a new transaction: the reference drains any pending
        // status response and clears the previous error before executing.
        self.response.clear();
        self.status &= !(STATUS_ERROR | STATUS_MESSAGE);
        self.stats.commands += 1;
        self.stats.last_command = packet[0];
        self.last_command = packet[0];
        self.refresh_disc_info(media);
        let request = self.request_id;
        self.accepted_id = request;
        self.push_event(CdEvent::CommandAccepted {
            request,
            command: packet[0],
            read: packet[0] == 0x10,
        });
        match packet[0] {
            0x00 => {
                // Legacy form of the 0x82 query. The observed first byte is
                // the GET_LAST_STATUS opcode; the status byte that a tagged
                // response requires was missing, so it is appended.
                self.command_name = "GET_STATUS".into();
                let last = self.last_status.unwrap_or_else(|| self.drive_status());
                self.push_response(&[0x82, last]);
            }
            0x10 => {
                // READ: `[0x10, minutes, seconds, frames, .., count]`.
                //
                // The Opera reference reads the count as a 24-bit field
                // (`cmd[4]<<16 | cmd[5]<<8 | cmd[6]`), which would make
                // `[10,00,02,00,01,00,00]` a 65536-sector request. The Boot
                // ROM then polls POLL_RESPONSE at 0x3003FB4..0x3003FC4 while
                // the transfer is active, and a transfer of that size keeps
                // POLL_RESPONSE suppressed until it completes: measured
                // deadlock and "label read failed". The 24-bit reading is
                // therefore not adopted. This model uses the last byte (zero
                // means one sector), the interpretation the boot path was
                // verified with; the exact field layout stays an open
                // question in the MSF/count contract.
                self.command_name = "READ".into();
                let (minutes, seconds, frames) = (packet[1], packet[2], packet[3]);
                let count = (packet[6] as u32).max(1);
                // A new READ replaces any unconsumed transfer.
                self.out.clear();
                self.pending_sectors = 0;
                self.next_sector_cycle = 0;
                // An MSF address is invalid when its seconds or frames field
                // is out of range (minutes have no field limit).
                if seconds >= 60 || frames >= 75 {
                    self.command_name = "READ (bad address)".into();
                    self.fail_read();
                    return;
                }
                let lba = msf_to_lba(minutes, seconds, frames);
                // The reference validates the whole requested range before
                // starting the transfer and answers a tagged error status
                // (`end_address`) instead of a completion response.
                if !self.read_range_valid(lba, count) {
                    self.command_name = "READ (error)".into();
                    self.fail_read();
                    self.push_event(CdEvent::ReadError {
                        request,
                        status: self.status,
                    });
                    self.read_id = 0;
                    return;
                }
                self.current_lba = lba;
                self.pending_sectors = count;
                self.read_id = request;
                self.completion_id = 0;
                // The first sector is available at once; later sectors are
                // paced. The reference schedules the first sector one period
                // later, but that latency is not independently measured here
                // and making it immediate keeps the command handshake simple.
                self.next_sector_cycle = self.clock;
                self.push_event(CdEvent::ReadBegin {
                    request,
                    lba,
                    sectors: count,
                    sector_size: SECTOR_SIZE,
                });
                self.push_response(&[CMD_READ, self.drive_status()]);
            }
            0x80 => {
                // DATA_PATH_CHECK. The reference sets READY and answers with a
                // 4-byte tagged response `[0x80, 0xAA, 0x55, xbus_status]`
                // (`cdrom_cmd_data_path_check`: status_len 4, POLST set,
                // MEI_status no_error). `0xAA`/`0x55` are a fixed pattern with
                // no documented meaning; the last byte is the live drive
                // status, not an end marker.
                //
                // Provenance: response shape and the pattern bytes are from
                // the reference implementation. The status byte is derived
                // from modeled drive state (see `drive_status`); its exact
                // persona bits are observed-reference-derived and not a
                // hardware specification.
                self.command_name = "DATA_PATH_CHECK".into();
                let drive = self.drive_status();
                self.push_response(&[CMD_DATA_PATH_CHECK, 0xAA, 0x55, drive]);
            }
            0x82 => {
                // GET_LAST_STATUS is a query, not a drive operation: its
                // trailing byte is the stored status of the previous command
                // (including a read error), not the current status after this
                // command cleared the latched error. With no recorded status
                // it falls back to the live drive status.
                //
                // Provenance: observed reference response shape, no
                // independent evidence for the payload bytes.
                self.command_name = "GET_LAST_STATUS".into();
                let last = self.last_status.unwrap_or_else(|| self.drive_status());
                self.push_response(&[0x82, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, last]);
            }
            0x83 => {
                // READ_ID (`0x83`): command packet is the 7-byte envelope
                // with command 0x83 and otherwise-unused parameter bytes; the
                // reference ignores them.
                //
                // Response (see READ_ID_RESPONSE): 12 bytes (10-byte
                // persona payload plus opcode and drive status). Poll
                // transition: queueing it raises the response-ready
                // condition (`0x10` at 0x540) and, when the guest enabled the
                // status interrupt (poll bit 0), the FIQ line; consuming the
                // last byte clears both. There is no data or media condition
                // from this command.
                //
                // Provenance: OBSERVED drive-persona data, not a hardware
                // specification. It does not resolve MIT eligibility.
                self.command_name = "READ_ID".into();
                let mut response = READ_ID_RESPONSE;
                response[response.len() - 1] = self.drive_status();
                self.push_response(&response);
            }
            0x8B => {
                // READ_DISC_INFO: `[opcode, disc_id, first_track,
                // last_track, total MSF, status]`.
                //
                // Derived from the inserted disc's TOC rather than from a
                // captured response: the total MSF is the TOC lead-out in
                // absolute MSF (the lead-out LBA plus the 150-frame
                // two-second lead-in), and the track bytes are the TOC's
                // first and last track numbers. The disc-id byte has no
                // source in the TOC and stays 0 (the value measured on every
                // reference disc). With no disc there is no geometry to
                // report, so those fields are 0.
                self.command_name = "READ_DISC_INFO".into();
                let (disc_id, first, last, total) = match media.toc() {
                    Some(toc) if !toc.tracks.is_empty() => {
                        let first = toc.tracks.first().map(|t| t.number).unwrap_or(1);
                        let last = toc.tracks.last().map(|t| t.number).unwrap_or(first);
                        (0, first, last, lba_to_msf(toc.leadout_lba))
                    }
                    _ => (0, 0, 0, [0, 0, 0]),
                };
                self.push_response(&[
                    0x8B,
                    disc_id,
                    first,
                    last,
                    total[0],
                    total[1],
                    total[2],
                    self.drive_status(),
                ]);
            }
            0x8C => {
                // READ_TOC: packet byte 2 selects a track number; `0xAA`
                // selects the lead-out. The response is the selected
                // eight-byte TOC entry (`res0, CDCTL, track, res1, MSF,
                // res2`) followed by the live status byte.
                //
                // CDCTL is the Q sub-channel control/ADR byte: ADR 1 in the
                // high nibble plus the data-track bit for data tracks. Start
                // MSF is the track start LBA in absolute MSF. Pre-emphasis and
                // copy control bits are not modelled (no source in the TOC).
                // The lead-out entry uses the last track's control bits.
                //
                // A request that is not an existing track (including 0, and a
                // gap in non-contiguous track numbering) is answered with the
                // two-byte tagged error `[opcode, status]`, ERROR set and
                // READY clear. This matches the drive protocol observed in the
                // reference; the real hardware response is not independently
                // documented.
                self.command_name = "READ_TOC".into();
                let requested = packet[2];
                let toc = media.toc();
                let control = |kind: TrackKind| match kind {
                    TrackKind::Data => 0x14,
                    TrackKind::Audio => 0x10,
                };
                let entry = toc.as_ref().and_then(|toc| {
                    if requested == 0xAA {
                        let last = toc.tracks.last()?;
                        Some((0xAA, control(last.kind), lba_to_msf(toc.leadout_lba)))
                    } else if requested > 0 && requested < 100 {
                        // Red Book numbering is 1..=99.
                        toc.tracks
                            .iter()
                            .find(|t| t.number == requested)
                            .map(|t| (t.number, control(t.kind), lba_to_msf(t.start_lba)))
                    } else {
                        None
                    }
                });
                match entry {
                    Some((number, control, start)) => self.push_response(&[
                        0x8C,
                        0,
                        control,
                        number,
                        0,
                        start[0],
                        start[1],
                        start[2],
                        0,
                        self.drive_status(),
                    ]),
                    None => {
                        let mut status = self.drive_status();
                        status |= DRIVE_STATUS_ERROR;
                        status &= !DRIVE_STATUS_READY;
                        self.status |= STATUS_ERROR;
                        self.push_response(&[0x8C, status]);
                    }
                }
            }
            0x8D => {
                // READ_SESSION_INFO.
                // Provenance: observed reference response, no independent
                // evidence for the individual bytes.
                self.command_name = "READ_SESSION_INFO".into();
                self.push_response(&[
                    0x8D,
                    0x00,
                    0x00,
                    0x00,
                    0x00,
                    0x00,
                    0x00,
                    self.drive_status(),
                ]);
            }
            0x02 => {
                // Observed reference response: opcode plus the live drive
                // status byte. The OS issues it during drive initialisation.
                self.command_name = "DRIVE_INIT".into();
                self.push_response(&[0x02, self.drive_status()]);
            }
            0x85 => {
                // Observed reference response; the payload bytes have no
                // independent hardware evidence and describe the inserted
                // media (subcode/session style data).
                self.command_name = "READ_SUBCODE".into();
                self.push_response(&[
                    0x85,
                    0x00,
                    0x3B,
                    0x0B,
                    0x41,
                    0x00,
                    0x00,
                    self.drive_status(),
                ]);
            }
            0x09 => {
                // Observed reference response: opcode plus drive status,
                // independent of the mode parameters in the packet.
                self.command_name = "SET_MODE".into();
                self.push_response(&[0x09, self.drive_status()]);
            }
            CMD_ABORT => {
                self.command_name = "ABORT".into();
                self.execute_abort(CMD_ABORT);
            }
            CMD_FLUSH => {
                self.command_name = "FLUSH".into();
                self.execute_abort(CMD_FLUSH);
            }
            other => {
                self.command_name = format!("UNKNOWN {other:#04x}");
                self.stats.unsupported_commands += 1;
                self.status |= STATUS_ERROR;
            }
        }
        // Record this command's outcome for the `0x82` query. The two query
        // forms do not overwrite it: they report the previous command.
        if !matches!(packet[0], 0x00 | 0x82) {
            self.last_status = Some(self.drive_status());
        }
        // `poll` holds control bits only; the response-pending bit is derived
        // from the response FIFO in `read(0x540)`.
    }

    /// Run a one-byte ABORT with the same bookkeeping as a packet command.
    ///
    /// The padded abort response is 31 bytes in a 32-byte queue, so a stale
    /// response byte would make it be dropped whole. A command always starts
    /// a new transaction, therefore the previous response is discarded here
    /// exactly as `execute_packet` does.
    fn execute_immediate_abort(&mut self) {
        let request = if self.read_id != 0 {
            self.read_id
        } else {
            self.request_id
        };
        self.push_event(CdEvent::Abort { request });
        self.response.clear();
        self.status &= !(STATUS_ERROR | STATUS_MESSAGE);
        self.stats.commands += 1;
        self.stats.last_command = CMD_ABORT;
        self.last_command = CMD_ABORT;
        self.command_name = "ABORT".into();
        self.execute_abort(CMD_ABORT);
        self.last_status = Some(self.drive_status());
    }

    /// Abort or flush the transfer and answer with the padded status the
    /// guest expects.
    ///
    /// Response shape: `[opcode, 0 x 29, drive_status]` (31 bytes). The
    /// padding length is what Portfolio requires (32+ bytes is an error); the
    /// zero payload has no further meaning.
    fn execute_abort(&mut self, opcode: u8) {
        self.out.clear();
        self.pending_sectors = 0;
        self.last_read_error = false;
        self.status &= !STATUS_ERROR;
        let mut response = [0u8; ABORT_FLUSH_RESPONSE_LEN];
        response[0] = opcode;
        response[ABORT_FLUSH_RESPONSE_LEN - 1] = self.drive_status();
        self.push_response(&response);
    }

    fn refresh_disc_info(&mut self, media: &mut MediaManager) {
        if let Some(toc) = media.toc() {
            self.disc_present = true;
            self.disc_leadout = toc.leadout_lba;
            if self.disc_id.tracks != toc.tracks.len()
                || self.disc_id.leadout_lba != toc.leadout_lba
            {
                self.disc_id = DiscId {
                    tracks: toc.tracks.len(),
                    leadout_lba: toc.leadout_lba,
                    volume_id: None,
                    volume_space: None,
                };
                self.read_iso_volume(media);
            }
        } else {
            self.disc_present = false;
            self.disc_leadout = 0;
            self.disc_id = DiscId::default();
        }
    }

    /// Read the ISO9660 primary volume descriptor (sector 16) for the disc ID.
    fn read_iso_volume(&mut self, media: &mut MediaManager) {
        let mut sector = [0u8; SECTOR_SIZE as usize];
        let candidates = [
            16u32,
            media
                .toc()
                .and_then(|t| t.first_data_track().map(|tr| tr.start_lba + 16))
                .unwrap_or(16),
        ];
        for lba in candidates {
            if let Ok(true) = media.read_sector(lba, &mut sector) {
                if sector[1..6] == *b"CD001" && sector[0] == 1 {
                    let volume = &sector[40..72];
                    // Trim only trailing NUL/space padding; interior spaces
                    // are part of the volume identifier.
                    let mut end = volume.len();
                    while end > 0 && (volume[end - 1] == 0 || volume[end - 1] == b' ') {
                        end -= 1;
                    }
                    let volume = volume[..end].to_vec();
                    if !volume.is_empty() {
                        self.disc_id.volume_id =
                            Some(String::from_utf8_lossy(&volume).into_owned());
                    }
                    self.disc_id.volume_space = Some(u32::from_le_bytes(
                        sector[80..84].try_into().unwrap_or([0; 4]),
                    ));
                    return;
                }
            }
        }
    }
}

/// MSF address with the CD 2-second lead-in to an LBA.
pub fn msf_to_lba(minutes: u8, seconds: u8, frames: u8) -> u32 {
    let absolute = (minutes as u32 * 60 + seconds as u32) * 75 + frames as u32;
    absolute.saturating_sub(150)
}

/// Absolute MSF address of an LBA: `[minutes, seconds, frames]`.
///
/// This is the inverse of [`msf_to_lba`]: CD addresses count from the start of
/// the two-second (150-frame) lead-in, so the absolute frame count is
/// `lba + 150`. The drive reports disc and track addresses in this space (the
/// reference's `disc_data` stores `msf_total = leadout + 150` and
/// `msf_current = current_sector + 150`, verified against its runtime save
/// states).
///
/// A CD address is at most 99:59:74; larger inputs (a corrupt or oversized
/// image) saturate there instead of wrapping the one-byte fields.
pub fn lba_to_msf(lba: u32) -> [u8; 3] {
    let absolute = lba.saturating_add(150);
    let minutes = absolute / (60 * 75);
    let rest = absolute % (60 * 75);
    if minutes > 99 {
        return [99, 59, 74];
    }
    [minutes as u8, (rest / 75) as u8, (rest % 75) as u8]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::BiosImage;
    use crate::bus::{DeviceBus, CLIO_BASE};
    use crate::nvram::Nvram;
    use replay3do_cpu::Bus;
    use std::io::Write;

    fn iso(dir: &std::path::Path) -> std::path::PathBuf {
        iso_sized(dir, 20)
    }

    /// ISO image with `sectors` 2048-byte sectors, used to exercise responses
    /// that depend on the disc geometry.
    fn iso_sized(dir: &std::path::Path, sectors: u32) -> std::path::PathBuf {
        let path = dir.join(format!("disc-{sectors}.iso"));
        let mut data = vec![0u8; 2048 * sectors as usize];
        let pvd = &mut data[16 * 2048..17 * 2048];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[40..44].copy_from_slice(b"TEST");
        pvd[80..84].copy_from_slice(&sectors.to_le_bytes());
        for (i, b) in data[18 * 2048..19 * 2048].iter_mut().enumerate() {
            *b = (i & 0xFF) as u8;
        }
        // A second, clearly different non-zero pattern so a multi-sector read
        // cannot pass by returning zeros or by repeating the first sector.
        for (i, b) in data[19 * 2048..20 * 2048].iter_mut().enumerate() {
            *b = 0xA5 ^ ((i & 0xFF) as u8);
        }
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&data).unwrap();
        path
    }

    fn media(path: &std::path::Path) -> MediaManager {
        let mut m = MediaManager::new(replay3do_media::SwapPolicy::AutoReset);
        m.open(path).unwrap();
        m
    }

    fn send(cd: &mut Cdrom, media: &mut MediaManager, packet: [u8; 7]) {
        cd.write_command(&packet, media);
    }

    fn drain_status(cd: &mut Cdrom) -> Vec<u8> {
        (0..cd.queued_status())
            .map(|_| cd.read_status_byte() as u8)
            .collect()
    }

    #[test]
    fn read_request_id_survives_a_later_command() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.enable_events(256);
        // MSF 00:02:18 -> LBA 18, two sectors.
        send(&mut cd, &mut media, [0x10, 0x00, 0x02, 0x12, 0, 0, 2]);
        assert_eq!(cd.read_id, 1);
        assert_eq!(cd.accepted_id, 1);
        let _ = cd.read_data_byte(&mut media);
        // A status command while the READ is still active.
        send(&mut cd, &mut media, [0x00, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.request_id, 2);
        assert_eq!(cd.accepted_id, 2);
        assert_eq!(cd.read_id, 1, "the active READ keeps its identity");
        // Two sectors: the first is immediate, the second is paced.
        for n in 0..(2 * 2048) {
            if n == 2048 {
                cd.tick(SECTOR_CYCLES_2X as u32);
            }
            let _ = cd.read_data_byte(&mut media);
        }
        let events = cd.take_events();
        let sector_requests: Vec<u64> = events
            .iter()
            .filter_map(|event| match event {
                CdEvent::SectorReady { request, .. } => Some(*request),
                _ => None,
            })
            .collect();
        assert!(!sector_requests.is_empty());
        assert!(
            sector_requests.iter().all(|request| *request == 1),
            "{sector_requests:?}"
        );
        assert!(events
            .iter()
            .any(|event| matches!(event, CdEvent::FifoDrained { request: 1, .. })));
    }

    #[test]
    fn sector_events_use_explicit_units() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.enable_events(256);
        send(&mut cd, &mut media, [0x10, 0x00, 0x02, 0x12, 0, 0, 1]);
        let _ = cd.read_data_byte(&mut media);
        let events = cd.take_events();
        let begin = events
            .iter()
            .find_map(|event| match event {
                CdEvent::ReadBegin {
                    sectors,
                    sector_size,
                    ..
                } => Some((*sectors, *sector_size)),
                _ => None,
            })
            .unwrap();
        assert_eq!(begin, (1, SECTOR_SIZE));
        let ready = events
            .iter()
            .find_map(|event| match event {
                CdEvent::SectorReady { queued_bytes, .. } => Some(*queued_bytes),
                _ => None,
            })
            .unwrap();
        assert_eq!(ready, SECTOR_SIZE, "queued bytes, not sectors");
    }

    #[test]
    fn interrupt_events_only_on_change_or_delivery() {
        let mut cd = Cdrom::new();
        cd.enable_events(256);
        for _ in 0..10 {
            let _ = cd.take_interrupt();
        }
        assert_eq!(cd.take_events().len(), 0, "idle checks are not events");

        cd.poll |= POLL_ENABLE_STATUS;
        cd.response.push_back(0x82);
        assert!(cd.take_interrupt());
        let events = cd.take_events();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, CdEvent::Interrupt { .. }))
                .count(),
            1
        );
        for _ in 0..5 {
            let _ = cd.take_interrupt();
        }
        assert!(!cd.take_events().iter().any(|event| matches!(
            event,
            CdEvent::Interrupt {
                delivered: false,
                ..
            }
        )));
    }

    #[test]
    fn reset_and_disc_change_advance_generations() {
        let mut cd = Cdrom::new();
        cd.enable_events(256);
        cd.reset();
        cd.reset();
        assert_eq!(cd.reset_generation, 2);
        cd.notify_disc_change(true);
        cd.notify_disc_change(false);
        assert_eq!(cd.media_generation, 2);
        let events = cd.take_events();
        assert!(events
            .iter()
            .any(|event| matches!(event, CdEvent::Reset { generation: 2 })));
        assert!(events.iter().any(|event| matches!(
            event,
            CdEvent::DiscChange {
                inserted: false,
                generation: 2
            }
        )));
    }

    #[test]
    fn read_packet_returns_the_addressed_sector() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        // MSF 00:02:18 (frames are binary: 18 = 0x12) -> LBA 18.
        send(&mut cd, &mut media, [0x10, 0x00, 0x02, 0x12, 0, 0, 1]);
        assert_eq!(cd.queued_status(), 2);
        assert_eq!(cd.read_status_byte(), 0x10);
        assert_eq!(cd.read_status_byte(), RESPONSE_END as u32);
        let mut sector = Vec::new();
        for _ in 0..2048 {
            sector.push(cd.read_data_byte(&mut media) as u8);
        }
        assert_eq!(sector[0], 0);
        assert_eq!(sector[1], 1);
        assert_eq!(cd.stats.sectors_read, 1);
    }

    #[test]
    fn read_rejects_out_of_range_msf_fields() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso_sized(dir.path(), 5000));
        let mut cd = Cdrom::new();
        // Frames 75 would alias the next second; LBA 75 is inside the disc,
        // so only the field check can reject it.
        send(&mut cd, &mut media, [0x10, 0, 2, 75, 0, 0, 1]);
        assert_eq!(drain_status(&mut cd), vec![0x10, RESPONSE_STATUS_ERROR]);
        assert_eq!(cd.pending_sectors, 0);
        // Seconds 60 would alias the next minute; LBA 4350 is in range.
        send(&mut cd, &mut media, [0x10, 0, 60, 0, 0, 0, 1]);
        assert_eq!(drain_status(&mut cd), vec![0x10, RESPONSE_STATUS_ERROR]);
        assert_eq!(cd.pending_sectors, 0);
        // The largest valid fields are accepted.
        send(&mut cd, &mut media, [0x10, 0, 2, 74, 0, 0, 1]);
        assert_eq!(drain_status(&mut cd), vec![0x10, RESPONSE_END]);
        assert_eq!(cd.pending_sectors, 1);
    }

    #[test]
    fn msf_addresses_include_the_two_second_lead_in() {
        assert_eq!(msf_to_lba(0, 2, 0), 0);
        assert_eq!(msf_to_lba(0, 2, 1), 1);
        assert_eq!(msf_to_lba(0, 5, 2), 227);
        assert_eq!(msf_to_lba(0, 0, 0), 0);
    }

    #[test]
    fn drive_identification_commands_respond() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x8B, 0, 0, 0, 0, 0, 0]);
        let response: Vec<u8> = (0..cd.queued_status())
            .map(|_| cd.read_status_byte() as u8)
            .collect();
        // A 20-sector image: absolute MSF of the lead-out is LBA 20 + 150 =
        // 00:02:20.
        assert_eq!(response, vec![0x8B, 0, 1, 1, 0, 2, 0x14, RESPONSE_END]);
        assert_eq!(cd.stats.commands, 1);
    }

    #[test]
    fn disc_info_follows_the_inserted_media_geometry() {
        // The payload is the disc's own TOC geometry, so two different image
        // sizes must produce two different responses (the old fixed value
        // could not). LBA 100 + 150 = 250 frames = 00:03:25.
        for (sectors, expected) in [
            (20u32, [0x8B, 0, 1, 1, 0, 2, 0x14]),
            (100, [0x8B, 0, 1, 1, 0, 3, 25]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut media = media(&iso_sized(dir.path(), sectors));
            let mut cd = Cdrom::new();
            send(&mut cd, &mut media, [0x8B, 0, 0, 0, 0, 0, 0]);
            let response: Vec<u8> = (0..cd.queued_status())
                .map(|_| cd.read_status_byte() as u8)
                .collect();
            let mut expected = expected.to_vec();
            expected.push(RESPONSE_END);
            assert_eq!(response, expected, "{sectors}-sector image");
        }
    }

    #[test]
    fn toc_response_is_the_requested_track_entry() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso_sized(dir.path(), 100));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x8C, 0, 1, 0, 0, 0, 0]);
        // res0, CDCTL (ADR 1 | data track), track 1, res1, start MSF 00:02:00,
        // res2, status. The start MSF is track 1's LBA 0 + 150 frames.
        let response: Vec<u8> = (0..cd.queued_status())
            .map(|_| cd.read_status_byte() as u8)
            .collect();
        assert_eq!(
            response,
            vec![0x8C, 0, 0x14, 1, 0, 0, 2, 0, 0, RESPONSE_END]
        );
        // A track that is not on the disc gets an error status and no entry.
        send(&mut cd, &mut media, [0x8C, 0, 2, 0, 0, 0, 0]);
        let response: Vec<u8> = (0..cd.queued_status())
            .map(|_| cd.read_status_byte() as u8)
            .collect();
        assert_eq!(response, vec![0x8C, RESPONSE_STATUS_ERROR]);
    }

    /// Multi-file CUE: a 20-sector data track followed by a 300-sector audio
    /// file split into track 2 (150 sectors) and track 3 (150 sectors).
    fn multi_track_cue(dir: &std::path::Path) -> std::path::PathBuf {
        std::fs::write(dir.join("data.bin"), vec![0u8; 2352 * 20]).unwrap();
        std::fs::write(dir.join("audio.bin"), vec![0u8; 2352 * 300]).unwrap();
        let cue = dir.join("multi.cue");
        std::fs::write(
            &cue,
            "FILE \"data.bin\" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n             FILE \"audio.bin\" BINARY\n  TRACK 02 AUDIO\n    INDEX 01 00:00:00\n             \x20 TRACK 03 AUDIO\n    INDEX 01 00:02:00\n",
        )
        .unwrap();
        cue
    }

    #[test]
    fn multi_track_media_reports_every_track_and_the_leadout() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&multi_track_cue(dir.path()));
        let mut cd = Cdrom::new();
        // Track starts: 1 at LBA 0, 2 at 20 (after the data file), 3 at 170
        // (150 audio sectors later); lead-out 320. In absolute MSF (LBA+150):
        // 00:02:00, 00:02:20, 00:04:20 and 00:06:20.
        send(&mut cd, &mut media, [0x8B, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            drain_status(&mut cd),
            vec![0x8B, 0, 1, 3, 0, 6, 0x14, RESPONSE_END]
        );
        for (track, expected) in [
            (1u8, vec![0x8C, 0, 0x14, 1, 0, 0, 2, 0, 0, RESPONSE_END]),
            (2, vec![0x8C, 0, 0x10, 2, 0, 0, 2, 0x14, 0, RESPONSE_END]),
            (3, vec![0x8C, 0, 0x10, 3, 0, 0, 4, 0x14, 0, RESPONSE_END]),
            // 0xAA is the lead-out entry: last track control, lead-out MSF.
            (
                0xAA,
                vec![0x8C, 0, 0x10, 0xAA, 0, 0, 6, 0x14, 0, RESPONSE_END],
            ),
        ] {
            send(&mut cd, &mut media, [0x8C, 0, track, 0, 0, 0, 0]);
            assert_eq!(drain_status(&mut cd), expected, "track {track:#04x}");
        }
        // No track 4 on this disc.
        send(&mut cd, &mut media, [0x8C, 0, 4, 0, 0, 0, 0]);
        assert_eq!(drain_status(&mut cd), vec![0x8C, RESPONSE_STATUS_ERROR]);
    }

    #[test]
    fn disc_change_replaces_the_reported_geometry() {
        let dir = tempfile::tempdir().unwrap();
        let first = iso_sized(dir.path(), 20);
        let second = iso_sized(dir.path(), 100);
        let mut media = media(&first);
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x8B, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            drain_status(&mut cd),
            vec![0x8B, 0, 1, 1, 0, 2, 0x14, RESPONSE_END]
        );
        assert_eq!(cd.queued_status(), 0, "the response queue is drained");
        assert_eq!(cd.disc_id.leadout_lba, 20);

        media.eject();
        cd.notify_disc_change(false);
        send(&mut cd, &mut media, [0x8B, 0, 0, 0, 0, 0, 0]);
        let ejected = drain_status(&mut cd);
        assert_eq!(&ejected[..7], &[0x8B, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            ejected[7] & (DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP),
            0
        );
        assert_eq!(cd.disc_id, DiscId::default(), "old disc identity is gone");

        media.open(&second).unwrap();
        cd.notify_disc_change(true);
        send(&mut cd, &mut media, [0x8B, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            drain_status(&mut cd),
            vec![0x8B, 0, 1, 1, 0, 3, 25, RESPONSE_END],
            "the new disc's 100-sector geometry is reported"
        );
        assert_eq!(cd.disc_id.leadout_lba, 100);
    }

    #[test]
    fn disc_info_and_toc_without_a_disc_report_no_geometry() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        media.eject();
        cd.notify_disc_change(false);
        send(&mut cd, &mut media, [0x8B, 0, 0, 0, 0, 0, 0]);
        let info = drain_status(&mut cd);
        assert_eq!(&info[..7], &[0x8B, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            info[7] & (DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP),
            0,
            "no disc geometry is reported"
        );
        send(&mut cd, &mut media, [0x8C, 0, 0, 0, 0, 0, 0]);
        let toc = drain_status(&mut cd);
        assert_eq!(toc.len(), 2, "an error response has no TOC entry");
        assert_eq!(toc[0], 0x8C);
        assert_eq!(toc[1] & DRIVE_STATUS_ERROR, DRIVE_STATUS_ERROR);
        assert_eq!(toc[1] & DRIVE_STATUS_READY, 0);
        assert_eq!(toc[1] & (DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP), 0);
    }

    #[test]
    fn idle_time_does_not_bank_sector_credits() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso_sized(dir.path(), 100));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 4]);
        // Idle for four sector periods: still only one sector may be taken
        // before the next period, so a zero-time DMA cannot consume a burst.
        cd.tick(SECTOR_CYCLES_2X as u32 * 4);
        for _ in 0..2048 {
            let _ = cd.read_data_byte(&mut media);
        }
        assert_eq!(cd.pending_sectors, 3);
        assert!(!cd.has_data(), "no credit was banked while idle");
        cd.tick(SECTOR_CYCLES_2X as u32);
        assert!(cd.has_data());
    }

    #[test]
    fn data_window_and_physical_availability_differ_after_a_non_read_command() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso_sized(dir.path(), 20));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 2]);
        for _ in 0..2048 {
            let _ = cd.read_data_byte(&mut media);
        }
        cd.tick(SECTOR_CYCLES_2X as u32);
        // A query does not stop the already-accepted transfer.
        send(&mut cd, &mut media, [0x00, 0, 0, 0, 0, 0, 0]);
        assert!(
            cd.has_data(),
            "the pending sector is still physically there"
        );
        assert_eq!(
            cd.read(0x540, &mut media) & POLL_DATA,
            0,
            "the poll view no longer reports data for a non-READ command"
        );
        for _ in 0..2048 {
            let _ = cd.read_data_byte(&mut media);
        }
        assert!(!cd.has_data());
    }

    #[test]
    fn pacing_deadline_does_not_bank_after_idle() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso_sized(dir.path(), 100));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 4]);
        // First sector after a long idle.
        cd.tick(SECTOR_CYCLES_2X as u32 * 4);
        for _ in 0..2048 {
            let _ = cd.read_data_byte(&mut media);
        }
        assert!(!cd.has_data(), "after the first post-idle sector");
        // A second long idle must not bank another immediate sector: the
        // deadline has to move one full period past the current clock.
        cd.tick(SECTOR_CYCLES_2X as u32 * 10);
        for _ in 0..2048 {
            let _ = cd.read_data_byte(&mut media);
        }
        assert!(!cd.has_data(), "idle time must not bank a second credit");
        cd.tick(SECTOR_CYCLES_2X as u32);
        assert!(cd.has_data());
    }

    #[test]
    fn pacing_phase_survives_a_state_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso_sized(dir.path(), 100));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 4]);
        cd.tick(SECTOR_CYCLES_2X as u32 * 3);
        let _ = cd.read_data_byte(&mut media);
        assert_eq!(cd.validate_state(), Ok(()));
        let encoded = postcard::to_allocvec(&cd).unwrap();
        let restored: Cdrom = postcard::from_bytes(&encoded).unwrap();
        assert_eq!(restored.clock, cd.clock, "CD clock is part of v6");
        assert_eq!(
            restored.next_sector_cycle, cd.next_sector_cycle,
            "pacing deadline is part of v6"
        );
        assert_eq!(restored.pending_sectors, cd.pending_sectors);
    }

    #[test]
    fn an_impossible_pacing_deadline_is_rejected() {
        let mut cd = Cdrom::new();
        cd.clock = 10;
        cd.next_sector_cycle = 10 + SECTOR_CYCLES_2X + 1;
        assert!(cd.validate_state().is_err());
        cd.next_sector_cycle = 10 + SECTOR_CYCLES_2X;
        assert_eq!(cd.validate_state(), Ok(()));
    }

    #[test]
    fn absolute_msf_boundaries_saturate_at_the_cd_limit() {
        // MSF fields are one byte each; a CD address is at most 99:59:74
        // (absolute frame 449999, LBA 449849). The conversion is the inverse
        // of msf_to_lba inside that range and saturates outside it.
        assert_eq!(lba_to_msf(0), [0, 2, 0]);
        assert_eq!(lba_to_msf(74), [0, 2, 74]);
        assert_eq!(lba_to_msf(75), [0, 3, 0]);
        assert_eq!(lba_to_msf(449848), [99, 59, 73]);
        assert_eq!(lba_to_msf(449849), [99, 59, 74]);
        assert_eq!(lba_to_msf(449850), [99, 59, 74]);
        assert_eq!(lba_to_msf(u32::MAX), [99, 59, 74]);
        assert_eq!(msf_to_lba(99, 59, 74), 449849);
    }

    #[test]
    fn drive_state_distinguishes_tray_open_from_disc_inserted() {
        let dir = tempfile::tempdir().unwrap();
        let path = iso(dir.path());
        let mut media = media(&path);
        let mut cd = Cdrom::new();
        media.eject();
        cd.notify_disc_change(false);
        send(&mut cd, &mut media, [0x8B, 0, 0, 0, 0, 0, 0]);
        let open = drain_status(&mut cd);
        assert_eq!(&open[..7], &[0x8B, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            open[7] & (DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP),
            0,
            "no disc while the tray is open"
        );
        assert_eq!(open[7] & DRIVE_STATUS_READY, DRIVE_STATUS_READY);
        assert_eq!(open[7] & DRIVE_STATUS_ERROR, 0);

        media.open(&path).unwrap();
        cd.notify_disc_change(true);
        send(&mut cd, &mut media, [0x8B, 0, 0, 0, 0, 0, 0]);
        let inserted = drain_status(&mut cd);
        assert_eq!(&inserted[..7], &[0x8B, 0, 1, 1, 0, 2, 0x14]);
        assert_eq!(
            inserted[7] & (DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP),
            DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP,
            "disc present after insertion"
        );
    }

    #[test]
    fn absolute_msf_matches_the_confirmed_disc_geometry() {
        // TOC lead-outs measured from the reference disc_data in its runtime
        // save states (MEDIA-A discs 1-3, leadout LBA): the disc
        // info MSF is the absolute address, so these are the exact bytes the
        // drive returns for those discs.
        assert_eq!(lba_to_msf(320302), [0x47, 0x0C, 0x34]);
        assert_eq!(lba_to_msf(307502), [68, 22, 2]);
        assert_eq!(lba_to_msf(317742), [70, 38, 42]);
        // Inverse of the read-command address conversion on round numbers.
        for lba in [0u32, 1, 74, 75, 149, 150, 227, 320302] {
            let [m, s, f] = lba_to_msf(lba);
            assert_eq!(msf_to_lba(m, s, f), lba);
        }
        // A CD address saturates at 99:59:74 rather than wrapping a byte.
        assert_eq!(lba_to_msf(u32::MAX), [99, 59, 74]);
    }

    #[test]
    fn one_byte_abort_is_immediate_and_padded() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write(0x580, CMD_ABORT as u32, &mut media);
        // The reference answers ABORT with a 31-byte padded status:
        // opcode, zero padding and the drive status as the last byte.
        assert_eq!(cd.queued_status(), ABORT_FLUSH_RESPONSE_LEN);
        assert_eq!(cd.read_status_byte(), CMD_ABORT as u32);
        let mut last = 0;
        for _ in 1..ABORT_FLUSH_RESPONSE_LEN {
            last = cd.read_status_byte();
        }
        assert_eq!(last & DRIVE_STATUS_ERROR as u32, 0);
        assert_eq!(cd.queued_status(), 0);

        // The following seven-byte packet is still framed correctly.
        for byte in [0x09, 0, 0, 0x08, 0, 0, 0] {
            cd.write(0x580, byte as u32, &mut media);
        }
        assert_eq!(cd.read_status_byte(), 0x09);
    }

    #[test]
    fn one_byte_abort_discards_a_stale_response() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        // A READ completion is still queued (2 bytes) when ABORT arrives.
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 1]);
        assert_eq!(cd.queued_status(), 2);
        cd.write(0x580, CMD_ABORT as u32, &mut media);
        // The 31-byte abort response must not be dropped for lack of space.
        assert_eq!(cd.queued_status(), ABORT_FLUSH_RESPONSE_LEN);
        assert_eq!(cd.stats.response_overflows, 0);
        assert_eq!(cd.read_status_byte(), CMD_ABORT as u32);
    }

    #[test]
    fn flush_packet_answers_with_the_padded_status() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [CMD_FLUSH, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.queued_status(), ABORT_FLUSH_RESPONSE_LEN);
        assert_eq!(cd.read_status_byte(), CMD_FLUSH as u32);
    }

    #[test]
    fn unknown_command_is_counted_not_answered() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x7F, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.stats.unsupported_commands, 1);
        assert_eq!(cd.queued_status(), 0);
        assert!(cd.status & STATUS_ERROR != 0);
    }

    #[test]
    fn read_returns_the_full_sector() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        let mut sector = Vec::new();
        for _ in 0..2048 {
            sector.push(cd.read_data_byte(&mut media) as u8);
        }
        let expected: Vec<u8> = (0..2048).map(|i| (i & 0xFF) as u8).collect();
        assert_eq!(sector, expected);
        assert_eq!(cd.pending_sectors, 0);
    }

    #[test]
    fn multi_sector_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 2]);
        assert_eq!(cd.current_lba, 18);
        assert_eq!(cd.pending_sectors, 2);
        assert_eq!(cd.status & STATUS_ERROR, 0);
        while cd.has_status() {
            cd.read_status_byte();
        }
        let mut data = Vec::new();
        for n in 0..4096 {
            if n == 2048 {
                // The second sector is paced one sector period after the
                // first (the first is available at command time).
                cd.tick(SECTOR_CYCLES_2X as u32);
            }
            data.push(cd.read_data_byte(&mut media) as u8);
        }
        let first: Vec<u8> = (0..2048).map(|i| (i & 0xFF) as u8).collect();
        let second: Vec<u8> = (0..2048).map(|i| 0xA5 ^ ((i & 0xFF) as u8)).collect();
        assert_eq!(&data[..2048], &first[..], "first sector content");
        assert_eq!(&data[2048..], &second[..], "second sector content");
        assert_eq!(cd.stats.sectors_read, 2);
        assert_eq!(cd.stats.read_errors, 0);
        assert_eq!(cd.pending_sectors, 0);
        assert_eq!(cd.current_lba, 20, "LBA advances once per sector");
        assert_eq!(
            cd.queued_bytes(),
            0,
            "no FIFO residue after the last sector"
        );
        // One more data read is empty and does not fetch a sector.
        assert_eq!(cd.read_data_byte(&mut media), 0);
        assert_eq!(cd.queued_bytes(), 0);
        // Recovery after an error: a past-the-end read fails, then a valid read
        // succeeds and leaves no error behind.
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        assert_eq!(cd.read_data_byte(&mut media), 0);
        assert!(cd.status & STATUS_ERROR != 0);
        assert_eq!(cd.stats.read_errors, 1);
        assert_eq!(cd.pending_sectors, 0);
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        assert_eq!(cd.read_data_byte(&mut media), 0);
        assert_eq!(cd.read_data_byte(&mut media), 1);
        assert_eq!(cd.status & STATUS_ERROR, 0);
        assert!(!cd.last_read_error);
        assert_eq!(cd.stats.sectors_read, 3);
    }

    #[test]
    fn read_poll_handshake_reports_data_then_completion() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write(0x540, 0x80, &mut media);
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 1]);
        assert_eq!(cd.read(0x540, &mut media), POLL_DATA);
        for _ in 0..2048 {
            cd.read_data_byte(&mut media);
        }
        // The completion status is signalled only after the data is drained.
        assert_eq!(cd.read(0x540, &mut media), POLL_RESPONSE);
        assert_eq!(cd.read_status_byte(), 0x10);
        assert_eq!(cd.read_status_byte(), RESPONSE_END as u32);
        assert_eq!(cd.read(0x540, &mut media), 0);
    }

    #[test]
    fn poll_transitions_around_a_response() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x8D, 0, 0, 0, 0, 0, 0]);
        // The latched control nibble is combined with the status bit.
        assert_eq!(cd.read(0x540, &mut media), 0x0F | POLL_RESPONSE);
        while cd.has_status() {
            cd.read_status_byte();
        }
        assert_eq!(cd.read(0x540, &mut media), 0x0F);
        cd.write(0x540, 0x80, &mut media);
        assert_eq!(cd.read(0x540, &mut media), 0);
        send(&mut cd, &mut media, [0x10, 0, 2, 0, 0, 0, 1]);
        assert_eq!(
            cd.read(0x540, &mut media),
            POLL_DATA,
            "sector data is signalled while the read transfer is active"
        );
        for _ in 0..2048 {
            cd.read_data_byte(&mut media);
        }
        assert_eq!(cd.read(0x540, &mut media), POLL_RESPONSE);
    }

    #[test]
    fn poll_keeps_control_bits_with_status_bits() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x8D, 0, 0, 0, 0, 0, 0]);
        // Guest interrupt enables are preserved next to the status bit.
        cd.write(0x540, 0x03, &mut media);
        assert_eq!(cd.read(0x540, &mut media), 0x03 | POLL_RESPONSE);
        // The reset mask clears the FIFOs and is latched in the poll register.
        cd.write(0x540, POLL_RESET, &mut media);
        assert_eq!(cd.queued_status(), 0);
        assert_eq!(cd.read(0x540, &mut media), POLL_RESET);
        // Writing the power-on bit clears it; a write without the low bits
        // also clears the latched control nibble.
        cd.write(0x540, POLL_POWER_ON, &mut media);
        assert_eq!(cd.read(0x540, &mut media), 0);
    }

    #[test]
    fn read_id_returns_the_observed_persona_response() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x83, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.command_name, "READ_ID");
        assert_eq!(cd.stats.unsupported_commands, 0);
        assert_eq!(cd.status & STATUS_ERROR, 0);
        assert_eq!(cd.queued_status(), READ_ID_RESPONSE.len());
        let response: Vec<u8> = (0..cd.queued_status())
            .map(|_| cd.read_status_byte() as u8)
            .collect();
        assert_eq!(&response[..], &READ_ID_RESPONSE[..]);
        // Tagged layout: opcode, 10-byte payload, drive status. The status is
        // the last byte and carries no error bit.
        assert_eq!(response.len(), 12);
        assert_eq!(response[11], RESPONSE_END);
        assert_eq!(response[11] & DRIVE_STATUS_ERROR, 0);
        // Manufacturer id (MEI) and device (CD-ROM) per the Portfolio parse.
        assert_eq!(u16::from_be_bytes([response[1], response[2]]), 0x0010);
        assert_eq!(u16::from_be_bytes([response[3], response[4]]), 0x0001);
    }

    #[test]
    fn drive_status_is_derived_from_media_and_error_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        // No TOC known yet: door closed, but no disc-in/spin-up.
        assert_eq!(
            cd.drive_status(),
            DRIVE_STATUS_READY | DRIVE_STATUS_DOUBLE_SPEED | DRIVE_STATUS_DOOR
        );
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.drive_status(), RESPONSE_END, "disc present at boot");
        cd.status |= STATUS_ERROR;
        assert_eq!(
            cd.drive_status(),
            RESPONSE_STATUS_ERROR,
            "error clears READY and sets the error bit"
        );
    }

    #[test]
    fn read_success_status_reports_ready_media() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 1]);
        let response = drain_status(&mut cd);
        assert_eq!(response[0], CMD_READ);
        let status = response[1];
        assert_eq!(status, cd.drive_status());
        assert_eq!(status & DRIVE_STATUS_ERROR, 0);
        assert_eq!(status & DRIVE_STATUS_READY, DRIVE_STATUS_READY);
        assert_eq!(
            status & (DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP),
            DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP
        );
        // 0x82 replays the same status without rewriting it.
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        let replay = drain_status(&mut cd);
        assert_eq!(replay[replay.len() - 1], status);
    }

    #[test]
    fn read_failure_status_reports_the_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 1]);
        let response = drain_status(&mut cd);
        assert_eq!(response[0], CMD_READ);
        let status = response[1];
        assert_eq!(status & DRIVE_STATUS_ERROR, DRIVE_STATUS_ERROR);
        assert_eq!(status & DRIVE_STATUS_READY, 0);
        assert_eq!(status, RESPONSE_STATUS_ERROR, "disc loaded, error persona");
        // The query clears the latched error but still reports the outcome.
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.status & STATUS_ERROR, 0);
        let replay = drain_status(&mut cd);
        assert_eq!(replay[replay.len() - 1], status);
    }

    #[test]
    fn eject_status_has_no_disc() {
        let dir = tempfile::tempdir().unwrap();
        let path = iso(dir.path());
        let mut media = media(&path);
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x80, 0, 0, 0, 0, 0, 0]);
        assert_eq!(drain_status(&mut cd)[3], RESPONSE_END);
        media.eject();
        cd.notify_disc_change(false);
        assert!(!cd.disc_present);
        assert!(cd.tray_open);
        assert!(cd.disc_changed);
        assert!(cd.status & STATUS_MEDIA_CHANGED != 0);
        send(&mut cd, &mut media, [0x80, 0, 0, 0, 0, 0, 0]);
        let status = drain_status(&mut cd)[3];
        assert_eq!(
            status & (DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP | DRIVE_STATUS_DOOR),
            0,
            "no disc and the tray is open"
        );
        assert_eq!(status & DRIVE_STATUS_READY, DRIVE_STATUS_READY);
        assert_eq!(status & DRIVE_STATUS_ERROR, 0);
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        let replay = drain_status(&mut cd);
        assert_eq!(replay[replay.len() - 1], status);
    }

    #[test]
    fn reinsert_status_has_disc_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = iso(dir.path());
        let mut media = media(&path);
        let mut cd = Cdrom::new();
        media.eject();
        cd.notify_disc_change(false);
        media.open(&path).unwrap();
        cd.notify_disc_change(true);
        assert!(cd.disc_present);
        assert!(!cd.tray_open);
        send(&mut cd, &mut media, [0x80, 0, 0, 0, 0, 0, 0]);
        let status = drain_status(&mut cd)[3];
        assert_eq!(
            status & (DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP | DRIVE_STATUS_DOOR),
            DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP | DRIVE_STATUS_DOOR
        );
        assert_eq!(status & DRIVE_STATUS_READY, DRIVE_STATUS_READY);
        assert_eq!(status, RESPONSE_END);
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        let replay = drain_status(&mut cd);
        assert_eq!(replay[replay.len() - 1], status);
    }

    #[test]
    fn get_last_status_replays_success_error_eject_and_reinsert() {
        let dir = tempfile::tempdir().unwrap();
        let path = iso(dir.path());
        let mut media = media(&path);
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x80, 0, 0, 0, 0, 0, 0]);
        let ok = drain_status(&mut cd)[3];
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        assert_eq!(drain_status(&mut cd)[9], ok);
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 1]);
        let err = drain_status(&mut cd)[1];
        assert_eq!(err & DRIVE_STATUS_ERROR, DRIVE_STATUS_ERROR);
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        assert_eq!(drain_status(&mut cd)[9], err);
        media.eject();
        cd.notify_disc_change(false);
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        let no_disc = drain_status(&mut cd)[9];
        assert_eq!(no_disc & (DRIVE_STATUS_DISC_IN | DRIVE_STATUS_SPIN_UP), 0);
        media.open(&path).unwrap();
        cd.notify_disc_change(true);
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        assert_eq!(drain_status(&mut cd)[9], RESPONSE_END);
    }

    #[test]
    fn data_path_check_returns_the_tagged_drive_status() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x80, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.command_name, "DATA_PATH_CHECK");
        assert_eq!(cd.stats.unsupported_commands, 0);
        assert_eq!(cd.queued_status(), 4);
        let response: Vec<u8> = (0..4).map(|_| cd.read_status_byte() as u8).collect();
        assert_eq!(response[..3], [0x80, 0xAA, 0x55]);
        assert_eq!(response[3], RESPONSE_END);
        assert_eq!(response[3] & DRIVE_STATUS_ERROR, 0);
        assert_eq!(cd.queued_status(), 0);
    }

    #[test]
    fn read_id_response_raises_only_the_status_condition() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write(0x540, POLL_POWER_ON, &mut media);
        cd.write(
            0x540,
            POLL_ENABLE_STATUS | POLL_ENABLE_DATA | POLL_ENABLE_MEDIA,
            &mut media,
        );
        send(&mut cd, &mut media, [0x83, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.read(0x540, &mut media), POLL_RESPONSE | 0x07);
        // Status condition with its enable bit: asserted. Data/media are not.
        assert!(cd.take_interrupt());
        while cd.has_status() {
            cd.read_status_byte();
        }
        // ACK alone does not re-notify once the condition is gone.
        assert!(!cd.take_interrupt());
    }

    #[test]
    fn xbus_selection_is_per_device_and_unpopulated_slots_float_high() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        // 0x500 is the bus-level select register: it reads back the written
        // value for the CD-ROM, the controller and an absent device alike.
        for device in [0u32, XBUS_CONTROLLER, 1] {
            cd.write(0x500, device, &mut media);
            assert_eq!(cd.read(0x500, &mut media), device);
            assert_eq!(cd.selected_device(), device);
        }
        cd.write(0x500, 0, &mut media);
        send(&mut cd, &mut media, [0x80, 0, 0, 0, 0, 0, 0]);

        // An unpopulated slot does not expose the drive's FIFOs. Its condition
        // bits float high (the OS probe waits for the status bit before it
        // reads an identity packet) and the data lines read as open bus.
        cd.write(0x500, 1, &mut media);
        assert_eq!(
            cd.read(0x540, &mut media) & (POLL_RESPONSE | POLL_DATA),
            POLL_RESPONSE | POLL_DATA
        );
        assert_eq!(cd.read(0x580, &mut media), 0xFF);
        assert_eq!(cd.read(0x5C0, &mut media), 0xFF);
        // Writes to an absent slot never reach the drive.
        for byte in [CMD_READ_ID, 0, 0, 0, 0, 0, 0] {
            cd.write(0x580, byte as u32, &mut media);
            cd.write(0x5C0, byte as u32, &mut media);
        }
        assert_eq!(cd.queued_status(), 4, "drive response untouched");
        assert_eq!(cd.queued_bytes(), 0, "drive data untouched");

        // The drive's queued response is still there when it is selected.
        cd.write(0x500, 0, &mut media);
        for expected in [CMD_DATA_PATH_CHECK, 0xAA, 0x55] {
            assert_eq!(cd.read(0x580, &mut media), expected as u32);
        }
    }

    #[test]
    fn xbus_controller_poll_and_read_id_handshake() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write(0x500, XBUS_CONTROLLER, &mut media);
        // The poll latch is shared by every selection; it powers on as 0x0F.
        assert_eq!(cd.read(0x540, &mut media), 0x0F);
        cd.write(0x540, POLL_POWER_ON, &mut media);
        assert_eq!(cd.read(0x540, &mut media), 0);
        for byte in [CMD_READ_ID, 0, 0, 0, 0, 0, 0] {
            cd.write(0x580, byte as u32, &mut media);
        }
        assert_eq!(cd.read(0x540, &mut media), POLL_RESPONSE);
        assert!(cd.has_status(), "controller bytes are status bytes");
        for expected in XBUS_CONTROLLER_READ_ID {
            assert_eq!(cd.read(0x580, &mut media), expected as u32);
        }
        assert_eq!(cd.read(0x540, &mut media), 0, "response drained");
    }

    #[test]
    fn controller_status_is_the_observed_persona_not_ready_only() {
        // 0xE1 is the drive boot persona 0xE3 with the double-speed bit clear.
        // The controller has no disc or tray, so the bits are not drive state;
        // this test pins the documented relationship instead of a bit claim.
        let mut cd = Cdrom::new();
        cd.disc_present = true;
        cd.tray_open = false;
        assert_eq!(cd.drive_status(), RESPONSE_END);
        assert_eq!(
            XBUS_CONTROLLER_STATUS,
            cd.drive_status() & !DRIVE_STATUS_DOUBLE_SPEED
        );
    }

    #[test]
    fn interrupt_line_is_device_level_not_window_level() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write(0x540, POLL_ENABLE_STATUS, &mut media);
        send(&mut cd, &mut media, [0x80, 0, 0, 0, 0, 0, 0]);
        // The drive has a pending response, but the guest has selected the
        // controller: the controller's poll window is empty while the line
        // still asks. (An unpopulated slot floats high, so it cannot show
        // this.)
        cd.write(0x500, XBUS_CONTROLLER, &mut media);
        assert_eq!(cd.read(0x540, &mut media) & POLL_RESPONSE, 0);
        assert!(cd.take_interrupt(), "the drive still requests the FIQ");
        // Drain the drive response so the next assertion can only be
        // satisfied by the controller queue (the window must be the drive).
        cd.write(0x500, 0, &mut media);
        while cd.queued_status() > 0 {
            cd.read(0x580, &mut media);
        }
        assert!(!cd.take_interrupt(), "no condition remains after draining");
        cd.write(0x500, XBUS_CONTROLLER, &mut media);
        for byte in [CMD_READ_ID, 0, 0, 0, 0, 0, 0] {
            cd.write(0x580, byte as u32, &mut media);
        }
        assert!(cd.take_interrupt());
    }

    #[test]
    fn status_apis_distinguish_window_from_device_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0, 0, 0, 1]);
        assert!(cd.has_status(), "drive response is readable at slot 0");
        assert!(cd.has_data(), "one sector is pending");
        cd.write(0x500, XBUS_CONTROLLER, &mut media);
        assert!(!cd.has_status(), "the controller has queued nothing");
        // Data availability is physical device state, independent of the
        // selected window (the DMA path uses it).
        assert!(cd.has_data());
        assert_eq!(cd.queued_status(), 2);
    }

    #[test]
    fn poll_reset_clears_every_condition() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 2]);
        cd.status |= STATUS_ERROR | STATUS_DATA_AVAILABLE | STATUS_BUSY | STATUS_MESSAGE;
        cd.interrupt_pending = true;
        cd.write(0x500, XBUS_CONTROLLER, &mut media);
        for byte in [CMD_READ_ID, 0, 0, 0, 0, 0, 0] {
            cd.write(0x580, byte as u32, &mut media);
        }
        cd.write(0x540, POLL_RESET, &mut media);
        assert_eq!(cd.queued_status(), 0);
        assert_eq!(cd.queued_bytes(), 0);
        assert_eq!(cd.status, 0);
        assert!(!cd.interrupt_pending);
        assert!(
            cd.validate_state().is_ok(),
            "reset state is an invariant state"
        );
    }

    #[test]
    fn controller_response_asserts_the_interrupt_line() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write(0x500, XBUS_CONTROLLER, &mut media);
        cd.write(0x540, POLL_ENABLE_STATUS, &mut media);
        for byte in [CMD_READ_ID, 0, 0, 0, 0, 0, 0] {
            cd.write(0x580, byte as u32, &mut media);
        }
        // The poll register reports the controller response...
        assert_eq!(cd.read(0x540, &mut media) & POLL_RESPONSE, POLL_RESPONSE);
        // ...so the interrupt line must see it too.
        assert!(cd.take_interrupt());
    }

    #[test]
    fn controller_response_queue_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write(0x500, XBUS_CONTROLLER, &mut media);
        for _ in 0..16 {
            for byte in [CMD_READ_ID, 0, 0, 0, 0, 0, 0] {
                cd.write(0x580, byte as u32, &mut media);
            }
        }
        let mut drained = 0;
        while cd.read(0x540, &mut media) & POLL_RESPONSE != 0 {
            cd.read(0x580, &mut media);
            drained += 1;
        }
        // Whole responses only: two 12-byte responses fit in the 32-byte
        // queue, the third is dropped rather than truncated.
        assert_eq!(drained, 2 * XBUS_CONTROLLER_READ_ID.len());
        assert!(cd.stats.response_overflows > 0);
    }

    #[test]
    fn disc_change_preserves_controller_state_and_clears_drive_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        // Queue a drive response and a controller response.
        cd.write(0x500, 0, &mut media);
        send(&mut cd, &mut media, [0x80, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.queued_status(), 4);
        cd.write(0x500, XBUS_CONTROLLER, &mut media);
        for byte in [CMD_READ_ID, 0, 0, 0, 0, 0, 0] {
            cd.write(0x580, byte as u32, &mut media);
        }
        assert_eq!(cd.read(0x580, &mut media), CMD_READ_ID as u32);

        cd.notify_disc_change(true);

        // The controller is bus-level hardware: the disc change does not
        // cancel its in-flight identity response.
        assert_eq!(
            cd.read(0x580, &mut media),
            XBUS_CONTROLLER_READ_ID[1] as u32
        );
        // The drive's packet/response state belongs to the old disc.
        cd.write(0x500, 0, &mut media);
        assert_eq!(cd.queued_status(), 0);
        assert!(cd.status & STATUS_MEDIA_CHANGED != 0);
    }

    #[test]
    fn disc_change_clears_stale_error_and_status() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        cd.read_data_byte(&mut media);
        assert!(cd.status & STATUS_ERROR != 0);
        assert!(cd.last_read_error);
        cd.notify_disc_change(true);
        assert_eq!(cd.status & STATUS_ERROR, 0, "error is not sticky");
        assert!(cd.status & STATUS_MEDIA_CHANGED != 0);
        assert!(!cd.last_read_error);
        assert_eq!(cd.pending_sectors, 0);
        assert_eq!(cd.queued_status(), 0);
        assert_eq!(cd.queued_bytes(), 0);
    }

    #[test]
    fn successful_read_clears_the_error_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        cd.read_data_byte(&mut media);
        assert!(cd.status & STATUS_ERROR != 0);
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        for _ in 0..2048 {
            cd.read_data_byte(&mut media);
        }
        assert_eq!(cd.status & STATUS_ERROR, 0);
        assert!(!cd.last_read_error);
        assert_eq!(cd.stats.read_errors, 1);
    }

    #[test]
    fn oversized_response_is_dropped_whole_not_truncated() {
        let mut cd = Cdrom::new();
        cd.push_response(&[0xAA; RESPONSE_FIFO_CAPACITY + 1]);
        assert_eq!(cd.queued_status(), 0, "no partial response");
        assert_eq!(cd.stats.response_overflows, 1);
        cd.push_response(&[0xBB; RESPONSE_FIFO_CAPACITY]);
        assert_eq!(cd.queued_status(), RESPONSE_FIFO_CAPACITY);
    }

    #[test]
    fn new_command_discards_the_previous_response() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x8D, 0, 0, 0, 0, 0, 0]);
        let first = cd.queued_status();
        assert!(first > 0);
        send(&mut cd, &mut media, [0x8D, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            cd.queued_status(),
            first,
            "a new command replaces, not accumulates, the response"
        );
        assert_eq!(cd.stats.response_overflows, 0);
    }

    #[test]
    fn disc_change_clears_transfer_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        let _ = cd.read_data_byte(&mut media);
        assert!(cd.queued_bytes() > 0);
        cd.notify_disc_change(false);
        assert_eq!(cd.queued_bytes(), 0);
        assert_eq!(cd.pending_sectors, 0);
        assert_eq!(cd.queued_status(), 0);
    }

    #[test]
    fn new_read_replaces_the_old_transfer() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        let _ = cd.read_data_byte(&mut media);
        // A new READ for LBA 0 must start from sector 0.
        send(&mut cd, &mut media, [0x10, 0, 2, 0x00, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        assert_eq!(cd.read_data_byte(&mut media), 0, "first byte of sector 0");
        // The whole sector is fetched at once, so the remaining bytes are in
        // the data FIFO rather than in pending_sectors.
        assert_eq!(cd.queued_bytes(), 2047);
    }

    #[test]
    fn read_past_the_end_reports_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 1]);
        while cd.has_status() {
            cd.read_status_byte();
        }
        let value = cd.read_data_byte(&mut media);
        assert_eq!(value, 0);
        assert!(cd.status & STATUS_ERROR != 0);
        assert_eq!(cd.pending_sectors, 0);
        assert_eq!(cd.stats.read_errors, 1);
        assert!(cd.last_read_error);
        // A valid read of zero data must not be reported as an error.
        send(&mut cd, &mut media, [0x10, 0, 2, 0x00, 0, 0, 1]);
        assert_eq!(cd.read_data_byte(&mut media), 0);
        assert!(!cd.last_read_error);
    }

    #[test]
    fn volume_id_keeps_interior_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("disc.iso");
        let mut data = vec![0u8; 2048 * 20];
        let pvd = &mut data[16 * 2048..17 * 2048];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[40..47].copy_from_slice(b"MY DISC");
        std::fs::write(&path, &data).unwrap();
        let mut media = media(&path);
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x82, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.disc_id.volume_id.as_deref(), Some("MY DISC"));
    }

    #[test]
    fn poll_reports_a_pending_response() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        // The poll register powers on with the control nibble 0x0F and no
        // power-on bit; the low nibble is cleared by writing 0x80.
        assert_eq!(cd.read(0x540, &mut media), 0x0F);
        send(&mut cd, &mut media, [0x8D, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.read(0x540, &mut media), 0x0F | POLL_RESPONSE);
        while cd.has_status() {
            cd.read_status_byte();
        }
        assert_eq!(cd.read(0x540, &mut media), 0x0F);
        cd.write(0x540, 0x80, &mut media);
        assert_eq!(cd.read(0x540, &mut media), 0);
    }

    #[test]
    fn read_past_end_returns_an_error_status_not_a_completion() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 1]);
        assert_eq!(cd.queued_status(), 2);
        assert_eq!(cd.read_status_byte(), CMD_READ as u32);
        assert_eq!(cd.read_status_byte(), RESPONSE_STATUS_ERROR as u32);
        assert_ne!(
            RESPONSE_STATUS_ERROR & 0x10,
            0,
            "the drive status error bit is set"
        );
        assert!(cd.status & STATUS_ERROR != 0);
        assert!(cd.last_read_error);
        assert_eq!(cd.pending_sectors, 0, "no transfer is started");
        assert_eq!(cd.stats.read_errors, 1);
        assert_eq!(cd.read_data_byte(&mut media), 0, "no sector data");
    }

    #[test]
    fn mid_transfer_failure_replaces_the_completion_response() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        // Two sectors from LBA 18 are valid on the 20-sector test disc.
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 2]);
        assert_eq!(cd.pending_sectors, 2);
        // Inject a media failure for the next sector fetch (the media backend
        // has no way to fail an in-range sector from outside).
        cd.current_lba = 1_000;
        assert_eq!(cd.read_data_byte(&mut media), 0);
        assert_eq!(cd.pending_sectors, 0);
        assert_eq!(cd.stats.read_errors, 1);
        assert!(cd.last_read_error);
        // The normal completion was still queued and must be replaced.
        assert_eq!(cd.queued_status(), 2);
        assert_eq!(cd.read_status_byte(), CMD_READ as u32);
        assert_eq!(cd.read_status_byte(), RESPONSE_STATUS_ERROR as u32);
    }

    #[test]
    fn interrupt_sources_are_gated_by_the_enable_bits() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write(0x540, POLL_POWER_ON, &mut media);
        send(&mut cd, &mut media, [0x83, 0, 0, 0, 0, 0, 0]);
        assert!(!cd.take_interrupt(), "status enable bit is clear");
        cd.write(0x540, POLL_ENABLE_STATUS, &mut media);
        assert!(cd.take_interrupt(), "status condition with its enable");
        // Level semantics: the condition is still present, so an ACK is
        // followed by a re-notification until the response is drained.
        assert!(cd.take_interrupt(), "re-notified after an ACK");
        while cd.has_status() {
            cd.read_status_byte();
        }
        assert!(!cd.take_interrupt(), "condition gone");
        // Data-ready source.
        send(&mut cd, &mut media, [0x10, 0, 2, 0x12, 0, 0, 1]);
        assert!(!cd.take_interrupt(), "only status is enabled");
        cd.write(0x540, POLL_ENABLE_DATA, &mut media);
        assert!(cd.take_interrupt(), "data condition with its enable");
        for _ in 0..2048 {
            cd.read_data_byte(&mut media);
        }
        assert!(!cd.take_interrupt(), "data drained");
    }

    #[test]
    fn media_change_interrupt_needs_the_media_enable() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write(0x540, POLL_ENABLE_MEDIA, &mut media);
        cd.notify_disc_change(true);
        assert!(cd.disc_changed);
        assert!(cd.status & STATUS_MEDIA_CHANGED != 0);
        assert!(cd.take_interrupt());
        assert_eq!(cd.read(0x540, &mut media), POLL_ENABLE_MEDIA | POLL_MEDIA);
        assert!(cd.take_interrupt());
        assert!(cd.take_interrupt(), "still asserted until acknowledged");
        cd.write(0x540, 0, &mut media);
        assert!(!cd.disc_changed, "both media-change forms clear together");
        assert_eq!(cd.status & STATUS_MEDIA_CHANGED, 0);
        assert!(!cd.take_interrupt(), "poll write clears the notification");
    }

    #[test]
    fn poll_reset_clears_the_error_consistently() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x10, 0, 30, 0, 0, 0, 1]);
        assert!(cd.status & STATUS_ERROR != 0);
        assert!(cd.last_read_error);
        cd.write(0x540, POLL_RESET, &mut media);
        assert_eq!(cd.status & STATUS_ERROR, 0);
        assert!(!cd.last_read_error);
        assert_eq!(cd.queued_status(), 0);
        assert_eq!(cd.pending_sectors, 0);
        // A normal reset clears the media notification as well.
        cd.notify_disc_change(true);
        assert!(cd.status & STATUS_MEDIA_CHANGED != 0);
        cd.reset();
        assert_eq!(cd.status, 0);
        assert!(!cd.last_read_error);
        assert!(!cd.disc_changed);
        assert!(!cd.interrupt_pending);
    }

    fn mmio_bus(path: &std::path::Path) -> DeviceBus {
        DeviceBus::new(BiosImage::absent(), media(path), Nvram::new())
    }

    fn mmio_send(bus: &mut DeviceBus, packet: [u8; 7]) {
        for byte in packet {
            bus.write8(CLIO_BASE + 0x580, byte as u32);
        }
    }

    fn mmio_response(bus: &mut DeviceBus, len: usize) -> Vec<u8> {
        (0..len)
            .map(|_| bus.read8(CLIO_BASE + 0x580) as u8)
            .collect()
    }

    #[test]
    fn mmio_read_id_reports_the_observed_response() {
        let dir = tempfile::tempdir().unwrap();
        let mut bus = mmio_bus(&iso(dir.path()));
        bus.write32(CLIO_BASE + 0x540, POLL_POWER_ON);
        mmio_send(&mut bus, [0x83, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            bus.read32(CLIO_BASE + 0x540),
            POLL_RESPONSE,
            "response-ready is visible at the poll register"
        );
        let response = mmio_response(&mut bus, READ_ID_RESPONSE.len());
        assert_eq!(&response[..], &READ_ID_RESPONSE[..]);
        assert_eq!(bus.read32(CLIO_BASE + 0x540), 0, "drained");
    }

    #[test]
    fn mmio_read_id_leaves_no_fifo_residue() {
        let dir = tempfile::tempdir().unwrap();
        let mut bus = mmio_bus(&iso(dir.path()));
        bus.write32(CLIO_BASE + 0x540, POLL_POWER_ON);
        mmio_send(&mut bus, [0x83, 0, 0, 0, 0, 0, 0]);
        assert_eq!(bus.read32(CLIO_BASE + 0x540), POLL_RESPONSE);
        // The Portfolio driver consumes the 12-byte tagged response.
        let response = mmio_response(&mut bus, 12);
        assert_eq!(&response[..], &READ_ID_RESPONSE[..]);
        assert_eq!(response[11], RESPONSE_END);
        assert_eq!(
            bus.read32(CLIO_BASE + 0x540),
            0,
            "consuming the last status byte clears POLST"
        );
        assert_eq!(
            bus.cdrom.queued_status(),
            0,
            "no residue for the next command"
        );
        assert_eq!(
            bus.cdrom.queued_bytes(),
            0,
            "status reads do not touch data"
        );
    }

    #[test]
    fn mmio_data_path_check_raises_and_clears_the_status_poll() {
        let dir = tempfile::tempdir().unwrap();
        let mut bus = mmio_bus(&iso(dir.path()));
        bus.write32(CLIO_BASE + 0x540, POLL_POWER_ON);
        mmio_send(&mut bus, [0x80, 0, 0, 0, 0, 0, 0]);
        assert_eq!(bus.read32(CLIO_BASE + 0x540), POLL_RESPONSE);
        let response = mmio_response(&mut bus, 4);
        assert_eq!(response, vec![0x80, 0xAA, 0x55, RESPONSE_END]);
        assert_eq!(response[3] & DRIVE_STATUS_ERROR, 0, "no error bit");
        assert_eq!(bus.read32(CLIO_BASE + 0x540), 0);
        assert_eq!(bus.cdrom.stats.unsupported_commands, 0);
        assert_eq!(
            bus.cdrom.queued_bytes(),
            0,
            "status reads do not touch data"
        );
    }

    #[test]
    fn mmio_handles_every_command_seen_in_the_boot_os_history() {
        let dir = tempfile::tempdir().unwrap();
        let mut bus = mmio_bus(&iso(dir.path()));
        bus.write32(CLIO_BASE + 0x540, POLL_POWER_ON);
        // Opcodes observed from the Boot ROM + in-disc OS over 1800 frames,
        // in first-issue order. READ (0x10) is last because it starts a
        // transfer.
        let packets = [
            [0x82, 0, 0, 0, 0, 0, 0],
            [0x8B, 0, 0, 0, 0, 0, 0],
            [0x8D, 0, 0, 0, 0, 0, 0],
            [0x8C, 0, 1, 0, 0, 0, 0],
            [0x83, 0, 0, 0, 0, 0, 0],
            [0x80, 0, 0, 0, 0, 0, 0],
            [0x10, 0, 2, 0x12, 0, 0, 1],
        ];
        for packet in packets {
            mmio_send(&mut bus, packet);
            assert_eq!(
                bus.cdrom.stats.unsupported_commands, 0,
                "opcode {:#04x} must be handled",
                packet[0]
            );
            while bus.cdrom.has_status() {
                bus.read8(CLIO_BASE + 0x580);
            }
        }
        assert_eq!(bus.cdrom.stats.commands, 7);
        assert_eq!(bus.cdrom.stats.sectors_read, 0);
        assert_eq!(bus.cdrom.pending_sectors, 1);
    }

    #[test]
    fn mmio_read_error_is_visible_through_the_error_status() {
        let dir = tempfile::tempdir().unwrap();
        let mut bus = mmio_bus(&iso(dir.path()));
        bus.write32(CLIO_BASE + 0x540, POLL_POWER_ON);
        mmio_send(&mut bus, [0x10, 0, 30, 0, 0, 0, 1]);
        assert_eq!(bus.read32(CLIO_BASE + 0x540), POLL_RESPONSE);
        let response = mmio_response(&mut bus, 2);
        assert_eq!(response, vec![CMD_READ, RESPONSE_STATUS_ERROR]);
        assert_ne!(response[1] & 0x10, 0, "guest-visible error bit");
        assert_eq!(bus.read8(CLIO_BASE + 0x5C0), 0, "no sector data");
        assert_eq!(bus.cdrom.pending_sectors, 0);
    }

    #[test]
    fn mmio_poll_reset_recovers_from_a_read_error() {
        let dir = tempfile::tempdir().unwrap();
        let mut bus = mmio_bus(&iso(dir.path()));
        bus.write32(CLIO_BASE + 0x540, POLL_POWER_ON);
        mmio_send(&mut bus, [0x10, 0, 30, 0, 0, 0, 1]);
        assert!(bus.cdrom.last_read_error);
        bus.write32(CLIO_BASE + 0x540, POLL_RESET);
        assert!(!bus.cdrom.last_read_error);
        assert_eq!(bus.cdrom.status & STATUS_ERROR, 0);
        // A valid read works afterwards.
        mmio_send(&mut bus, [0x10, 0, 2, 0x12, 0, 0, 1]);
        assert_eq!(bus.read8(CLIO_BASE + 0x580), CMD_READ as u32);
        assert_eq!(bus.read8(CLIO_BASE + 0x580), RESPONSE_END as u32);
        assert_eq!(bus.read8(CLIO_BASE + 0x5C0), 0);
        assert_eq!(bus.cdrom.stats.read_errors, 1);
    }
}
