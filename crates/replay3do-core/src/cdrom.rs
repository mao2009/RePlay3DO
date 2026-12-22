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
//! The drive answers with a response byte stream on `0x580`, terminated by
//! `0xE3`, and sector data on `0x5C0`. Other commands used during boot are
//! `0x82`, `0x8B`, `0x8C`, `0x8D` (drive identification/configuration).
//!
//! The response bytes were derived from observed drive behaviour; the packet
//! layout is inferred from the sector data actually returned (each read was
//! matched against the disc image). Commands that are not understood get no
//! fabricated success response; they are counted.
//!
//! # Provenance of the fixed responses
//!
//! The response payloads for `0x82`, `0x8B`, `0x8C` and `0x8D` are
//! observed-reference-derived: they were captured from the reference drive
//! implementation, not from hardware documentation, and this repository holds
//! no independent evidence for the individual bytes. They are therefore
//! behavioural data, not a specification. `0x83` (READ_ID) is deliberately
//! not answered: its payload is drive-persona identity data whose values are
//! not fixed by any evidence available here, so fabricating one would be
//! invention. It is named, counted as unsupported and raises the error state.
//!
//! Unconfirmed semantics (see KI-030): a read with `sector_count == 0` is
//! treated as one sector, MSF addresses before the 2-second lead-in saturate
//! to LBA 0, and FIFO consumption differs between status and data accesses.

use std::collections::VecDeque;

use replay3do_media::MediaManager;
use serde::{Deserialize, Serialize};

pub const SECTOR_SIZE: u32 = 2048;
/// Command packet length in bytes.
pub const PACKET_LEN: usize = 7;
/// End-of-response marker used by the drive.
pub const RESPONSE_END: u8 = 0xE3;
/// Read command.
pub const CMD_READ: u8 = 0x10;

pub const STATUS_DATA_AVAILABLE: u32 = 1 << 0;
pub const STATUS_BUSY: u32 = 1 << 1;
pub const STATUS_MEDIA_CHANGED: u32 = 1 << 2;
pub const STATUS_ERROR: u32 = 1 << 3;
pub const STATUS_MESSAGE: u32 = 1 << 4;
/// Poll bit indicating a response/status byte is available (`POLST`).
pub const POLL_RESPONSE: u32 = 0x10;
/// Poll bit indicating sector data is available (`POLDT`).
pub const POLL_DATA: u32 = 0x20;
/// Poll control bit: the reference's reset mask (`POLREMASK`). Writing it
/// clears the FIFOs and any in-flight transfer.
pub const POLL_RESET: u32 = 0x08;
/// Poll control bit: power-on state (`POLRE`), cleared by writing one.
pub const POLL_POWER_ON: u32 = 0x80;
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
    pub disc_leadout: u32,
    pub tray_locked: bool,
    pub tray_open: bool,
    pub disc_changed: bool,
    pub interrupt_pending: bool,
    pub last_command: u8,
    pub command_name: String,
    pub disc_id: DiscId,
    /// True when the last data read failed, so an error can be told apart
    /// from a valid sector that happens to contain zero bytes.
    pub last_read_error: bool,
    packet: Vec<u8>,
    out: VecDeque<u8>,
    response: VecDeque<u8>,
    pub stats: CdromStats,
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
            poll: 0x80,
            current_lba: 0,
            pending_sectors: 0,
            disc_leadout: 0,
            tray_locked: false,
            tray_open: true,
            disc_changed: true,
            interrupt_pending: false,
            last_command: 0,
            command_name: String::new(),
            disc_id: DiscId::default(),
            last_read_error: false,
            packet: Vec::with_capacity(PACKET_LEN),
            out: VecDeque::new(),
            response: VecDeque::new(),
            stats: CdromStats::default(),
        }
    }

    pub fn reset(&mut self) {
        self.status = 0;
        self.poll = 0x80;
        self.current_lba = 0;
        self.pending_sectors = 0;
        self.out.clear();
        self.response.clear();
        self.packet.clear();
        self.interrupt_pending = false;
    }

    /// Called by the machine when a disc is inserted or ejected.
    pub fn notify_disc_change(&mut self, inserted: bool) {
        // A disc change invalidates any buffered response or in-flight
        // sector transfer and any partially assembled packet.
        self.out.clear();
        self.response.clear();
        self.packet.clear();
        self.pending_sectors = 0;
        self.current_lba = 0;
        self.tray_open = !inserted;
        self.disc_changed = true;
        // A disc change invalidates the previous error and device status; the
        // media-change notification is the only status that survives it.
        self.status &= !(STATUS_ERROR | STATUS_DATA_AVAILABLE | STATUS_BUSY | STATUS_MESSAGE);
        self.status |= STATUS_MEDIA_CHANGED;
        self.interrupt_pending = true;
        self.disc_id = DiscId::default();
        self.disc_leadout = 0;
        self.last_read_error = false;
        self.stats.disc_changes += 1;
    }

    pub fn take_interrupt(&mut self) -> bool {
        if self.interrupt_pending {
            self.interrupt_pending = false;
            self.stats.interrupts += 1;
            true
        } else {
            false
        }
    }

    pub fn has_data(&self) -> bool {
        !self.out.is_empty() || self.pending_sectors > 0
    }

    pub fn has_status(&self) -> bool {
        !self.response.is_empty()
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
        !self.out.is_empty() || (self.last_command == CMD_READ && self.pending_sectors > 0)
    }

    /// Read a CD-ROM register.
    pub fn read(&mut self, offset: u32, media: &mut MediaManager) -> u32 {
        match offset {
            0x500..=0x53F => self.selected,
            0x540..=0x57F => {
                // The register combines guest control bits (low nibble and
                // POLRE) with device status bits, as the reference does.
                // Status is not signalled while a READ transfer is active;
                // the completion status appears after the data is drained.
                let mut value = self.poll & 0x87;
                if !self.response.is_empty() && !self.transfer_active() {
                    value |= POLL_RESPONSE;
                }
                if self.data_available() {
                    value |= POLL_DATA;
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
        self.response.pop_front().unwrap_or(0) as u32
    }

    /// Read one data byte (register `0x5C0`).
    pub fn read_data_byte(&mut self, media: &mut MediaManager) -> u32 {
        if let Some(b) = self.out.pop_front() {
            return b as u32;
        }
        if self.pending_sectors > 0 {
            self.fetch_sector(media);
            return self.out.pop_front().unwrap_or(0) as u32;
        }
        0
    }

    /// Read four data bytes as a big-endian word.
    pub fn read_data_word(&mut self, media: &mut MediaManager) -> u32 {
        let mut value = 0u32;
        for _ in 0..4 {
            value = (value << 8) | self.read_data_byte(media);
        }
        value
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
                self.current_lba = self.current_lba.wrapping_add(1);
                self.pending_sectors -= 1;
                self.stats.sectors_read += 1;
                true
            }
            Ok(false) | Err(_) => {
                self.pending_sectors = 0;
                self.status |= STATUS_ERROR;
                self.last_read_error = true;
                self.stats.read_errors += 1;
                false
            }
        }
    }

    /// Write a CD-ROM register.
    pub fn write(&mut self, offset: u32, value: u32, media: &mut MediaManager) {
        match offset {
            0x500..=0x53F => self.selected = value,
            0x540..=0x57F => {
                // Bit 3 is the reference reset mask: it clears the FIFOs and
                // any in-flight transfer. The reference holds the drive in
                // reset while the bit remains set; that hold is not modeled
                // here, so the bit is treated as a one-shot.
                if value & POLL_RESET != 0 {
                    self.out.clear();
                    self.response.clear();
                    self.packet.clear();
                    self.pending_sectors = 0;
                    self.last_read_error = false;
                }
                // Bit 7 is the power-on control bit, cleared by writing one.
                if value & POLL_POWER_ON != 0 {
                    self.poll &= !POLL_POWER_ON;
                }
                // The low three bits are the guest interrupt enables.
                self.poll = (self.poll & POLL_POWER_ON) | (value & 0x07);
            }
            // Byte-wide FIFOs: a 32-bit store contributes its low byte.
            0x580..=0x5BF => self.write_command(&[(value & 0xFF) as u8], media),
            0x5C0..=0x5FF => self.write_param(&[(value & 0xFF) as u8], media),
            _ => {}
        }
    }

    /// Push bytes into the command FIFO. Every complete 7-byte packet is
    /// executed.
    pub fn write_command(&mut self, bytes: &[u8], media: &mut MediaManager) {
        for &b in bytes {
            self.packet.push(b);
            if self.packet.len() == PACKET_LEN {
                let packet: [u8; PACKET_LEN] =
                    self.packet.as_slice().try_into().expect("length checked");
                self.packet.clear();
                self.execute_packet(packet, media);
            }
        }
    }

    /// Parameter FIFO. The 3DO command packets are sent whole through
    /// `0x580`, so parameter bytes are appended to the current packet.
    pub fn write_param(&mut self, bytes: &[u8], media: &mut MediaManager) {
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
        match packet[0] {
            0x00 => {
                // Observed drive response to the zero packet: a single 0x82.
                self.command_name = "GET_STATUS".into();
                self.push_response(&[0x82]);
            }
            0x10 => {
                self.command_name = "READ".into();
                let lba = msf_to_lba(packet[1], packet[2], packet[3]);
                let count = (packet[6] as u32).max(1);
                // A new READ replaces any unconsumed transfer.
                self.out.clear();
                self.current_lba = lba;
                self.pending_sectors = count;
                self.push_response(&[CMD_READ, RESPONSE_END]);
            }
            0x82 => {
                // Provenance: observed reference response, no independent
                // evidence for the individual bytes.
                self.command_name = "DRIVE_STATUS".into();
                self.push_response(&[
                    0x82,
                    0x00,
                    0x00,
                    0x00,
                    0x00,
                    0x00,
                    0x00,
                    0x00,
                    0x00,
                    RESPONSE_END,
                ]);
            }
            0x83 => {
                // READ_ID is drive identity data (manufacturer id/device,
                // revision, flags, tag-table size) that depends on the drive
                // persona. No evidence available here fixes those values, so
                // no response is fabricated; the command is explicit and
                // counted as unsupported.
                self.command_name = "READ_ID (unsupported)".into();
                self.stats.unsupported_commands += 1;
                self.status |= STATUS_ERROR;
            }
            0x8B => {
                // Provenance: observed reference response, no independent
                // evidence for the individual bytes.
                self.command_name = "DRIVE_ID".into();
                // Version 1.1, region 0x47, firmware 0x0C34.
                self.push_response(&[0x8B, 0x00, 0x01, 0x01, 0x47, 0x0C, 0x34, RESPONSE_END]);
            }
            0x8C => {
                // Provenance: observed reference response, no independent
                // evidence for the individual bytes.
                self.command_name = "DRIVE_CONFIG".into();
                self.push_response(&[
                    0x8C,
                    0x00,
                    0x14,
                    0x01,
                    0x00,
                    0x00,
                    0x02,
                    0x00,
                    0x00,
                    RESPONSE_END,
                ]);
            }
            0x8D => {
                // Provenance: observed reference response, no independent
                // evidence for the individual bytes.
                self.command_name = "DRIVE_MODE".into();
                self.push_response(&[0x8D, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, RESPONSE_END]);
            }
            other => {
                self.command_name = format!("UNKNOWN {other:#04x}");
                self.stats.unsupported_commands += 1;
                self.status |= STATUS_ERROR;
            }
        }
        // `poll` holds control bits only; the response-pending bit is derived
        // from the response FIFO in `read(0x540)`.
    }

    fn refresh_disc_info(&mut self, media: &mut MediaManager) {
        if let Some(toc) = media.toc() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn iso(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("disc.iso");
        let mut data = vec![0u8; 2048 * 20];
        let pvd = &mut data[16 * 2048..17 * 2048];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[40..44].copy_from_slice(b"TEST");
        pvd[80..84].copy_from_slice(&20u32.to_le_bytes());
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
        assert_eq!(
            response,
            vec![0x8B, 0, 1, 1, 0x47, 0x0C, 0x34, RESPONSE_END]
        );
        assert_eq!(cd.stats.commands, 1);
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
        for _ in 0..4096 {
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
        // The power-on bit is combined with, not replaced by, the status bit.
        assert_eq!(cd.read(0x540, &mut media), POLL_POWER_ON | POLL_RESPONSE);
        while cd.has_status() {
            cd.read_status_byte();
        }
        assert_eq!(cd.read(0x540, &mut media), POLL_POWER_ON);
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
        assert_eq!(
            cd.read(0x540, &mut media),
            POLL_POWER_ON | 0x03 | POLL_RESPONSE
        );
        // The reset mask clears the FIFOs instead of latching as a status bit.
        cd.write(0x540, POLL_RESET, &mut media);
        assert_eq!(cd.queued_status(), 0);
        assert_eq!(cd.read(0x540, &mut media), POLL_POWER_ON);
        // Writing the power-on bit clears it.
        cd.write(0x540, POLL_POWER_ON, &mut media);
        assert_eq!(cd.read(0x540, &mut media), 0);
    }

    #[test]
    fn read_id_is_unsupported_and_counted() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        send(&mut cd, &mut media, [0x83, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.command_name, "READ_ID (unsupported)");
        assert_eq!(cd.stats.unsupported_commands, 1);
        assert_eq!(cd.queued_status(), 0, "no fabricated payload");
        assert!(cd.status & STATUS_ERROR != 0);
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
        // Power-on control bit, cleared by writing 0x80 to the poll register.
        assert_eq!(cd.read(0x540, &mut media), 0x80);
        send(&mut cd, &mut media, [0x8D, 0, 0, 0, 0, 0, 0]);
        assert_eq!(cd.read(0x540, &mut media), 0x80 | POLL_RESPONSE);
        while cd.has_status() {
            cd.read_status_byte();
        }
        assert_eq!(cd.read(0x540, &mut media), 0x80);
        cd.write(0x540, 0x80, &mut media);
        assert_eq!(cd.read(0x540, &mut media), 0);
    }
}
