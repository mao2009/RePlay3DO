//! CD-ROM device behind the CLIO XBUS window.
//!
//! Register layout (XBUS decode):
//! * `0x500..0x540` device select / status,
//! * `0x540..0x580` poll and status FIFO,
//! * `0x580..0x5C0` command FIFO (write) / FIFO status (read),
//! * `0x5C0..0x600` parameter FIFO (write) / data FIFO (read).
//!
//! The device speaks the SCSI-like command set used by CD-ROM drives. A
//! command is a full CDB: the opcode goes to the command FIFO and the
//! remaining CDB bytes go to the parameter FIFO. The command executes once the
//! whole CDB has arrived.
//!
//! Implemented commands: TEST UNIT READY, REQUEST SENSE, INQUIRY, READ(6),
//! READ(10), READ CAPACITY, READ TOC, START STOP UNIT, PREVENT/ALLOW MEDIUM
//! REMOVAL. Unsupported commands set an illegal-request sense key and are
//! counted; they are never reported as success.
//!
//! Not implemented (known issue): exact 3DO XBUS status encoding, DMA, and
//! hardware-accurate FIFO timing. The status byte protocol is a simplified
//! SCSI phase model.

use std::collections::VecDeque;

use replay3do_media::MediaManager;
use serde::{Deserialize, Serialize};

pub const SECTOR_SIZE: u32 = 2048;

pub const STATUS_DATA_AVAILABLE: u32 = 1 << 0;
pub const STATUS_BUSY: u32 = 1 << 1;
pub const STATUS_MEDIA_CHANGED: u32 = 1 << 2;
pub const STATUS_ERROR: u32 = 1 << 3;
pub const STATUS_MESSAGE: u32 = 1 << 4;

/// SCSI status bytes used by the simplified phase model.
pub const SCSI_STATUS_GOOD: u8 = 0x00;
pub const SCSI_STATUS_CHECK_CONDITION: u8 = 0x01;

const SENSE_NONE: u8 = 0x00;
const SENSE_ILLEGAL_REQUEST: u8 = 0x05;
const SENSE_UNIT_ATTENTION: u8 = 0x06;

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
}

/// CD-ROM device state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cdrom {
    pub selected: u32,
    pub status: u32,
    pub sense: u8,
    pub current_lba: u32,
    pub pending_sectors: u32,
    pub disc_leadout: u32,
    pub tray_locked: bool,
    /// XBUS poll flags. Bit 0x80 (device ready) is set at power-on, as
    /// observed on the reference implementation.
    pub poll: u32,
    pub tray_open: bool,
    pub disc_changed: bool,
    pub interrupt_pending: bool,
    pub last_command: u8,
    pub command_name: String,
    pub disc_id: DiscId,
    params: Vec<u8>,
    expected_params: usize,
    command_active: bool,
    out: VecDeque<u8>,
    status_fifo: VecDeque<u8>,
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
            sense: SENSE_NONE,
            current_lba: 0,
            pending_sectors: 0,
            disc_leadout: 0,
            tray_locked: false,
            poll: 0x80,
            tray_open: true,
            disc_changed: true,
            interrupt_pending: false,
            last_command: 0,
            command_name: String::new(),
            disc_id: DiscId::default(),
            params: Vec::new(),
            expected_params: 0,
            command_active: false,
            out: VecDeque::new(),
            status_fifo: VecDeque::new(),
            stats: CdromStats::default(),
        }
    }

    pub fn reset(&mut self) {
        self.status = 0;
        self.sense = SENSE_NONE;
        self.poll = 0x80;
        self.current_lba = 0;
        self.pending_sectors = 0;
        self.out.clear();
        self.status_fifo.clear();
        self.params.clear();
        self.expected_params = 0;
        self.command_active = false;
        self.interrupt_pending = false;
    }

    /// Called by the machine when a disc is inserted or ejected.
    pub fn notify_disc_change(&mut self, inserted: bool) {
        self.tray_open = !inserted;
        self.disc_changed = true;
        self.status |= STATUS_MEDIA_CHANGED;
        self.sense = SENSE_UNIT_ATTENTION;
        self.interrupt_pending = true;
        self.disc_id = DiscId::default();
        self.stats.disc_changes += 1;
    }

    /// Consume the pending CD-ROM interrupt (wired to CLIO by the bus).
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
        !self.status_fifo.is_empty()
    }

    /// Currently selected XBUS device (side-effect free).
    pub fn peek_selected(&self) -> u32 {
        self.selected
    }

    /// Number of bytes waiting in the data FIFO (diagnostics/tests).
    pub fn queued_bytes(&self) -> usize {
        self.out.len()
    }

    /// Side-effect free data read: returns the next queued byte (0 if the
    /// FIFO is empty) without fetching or popping.
    pub fn peek_data_byte(&self) -> u32 {
        self.out.front().copied().unwrap_or(0) as u32
    }

    /// Side-effect free status read: no FIFO is consumed.
    pub fn peek_status(&self) -> u32 {
        if let Some(s) = self.status_fifo.front() {
            *s as u32
        } else if self.has_data() {
            STATUS_DATA_AVAILABLE
        } else {
            self.status
        }
    }

    /// Read a CD-ROM register.
    pub fn read(&mut self, offset: u32, media: &mut MediaManager) -> u32 {
        match offset {
            0x500..=0x53F => self.selected,
            0x540..=0x57F => {
                let mut poll = self.poll;
                if self.has_data() {
                    poll |= STATUS_DATA_AVAILABLE;
                }
                if self.has_status() {
                    poll |= STATUS_MESSAGE;
                }
                poll
            }
            0x580..=0x5BF => self.read_status_byte(),
            _ => 0,
        }
    }

    /// Byte read of the data register without a read-modify-write of the
    /// FIFO (a word read would pop four bytes and discard three).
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

    fn fetch_sector(&mut self, media: &mut MediaManager) -> bool {
        let mut buf = [0u8; SECTOR_SIZE as usize];
        match media.read_sector(self.current_lba, &mut buf) {
            Ok(true) => {
                self.out.extend(buf.iter().copied());
                self.current_lba = self.current_lba.wrapping_add(1);
                self.pending_sectors -= 1;
                self.stats.sectors_read += 1;
                true
            }
            Ok(false) | Err(_) => {
                self.pending_sectors = 0;
                self.status |= STATUS_ERROR;
                self.stats.read_errors += 1;
                self.sense = SENSE_ILLEGAL_REQUEST;
                false
            }
        }
    }

    /// Write a CD-ROM register.
    pub fn write(&mut self, offset: u32, value: u32, media: &mut MediaManager) {
        match offset {
            0x500..=0x53F => self.selected = value,
            0x540..=0x57F => {
                if value & 1 != 0 {
                    self.status = 0;
                    self.out.clear();
                    self.status_fifo.clear();
                    self.pending_sectors = 0;
                }
                self.poll = (value & !1) | 0x80;
            }
            0x580..=0x5BF => self.write_command(&value.to_be_bytes(), media),
            0x5C0..=0x5FF => self.write_param(&value.to_be_bytes(), media),
            _ => {}
        }
    }

    /// Push bytes into the command FIFO. The first byte starts a CDB, the
    /// following bytes are its parameters.
    pub fn write_command(&mut self, bytes: &[u8], media: &mut MediaManager) {
        for &b in bytes {
            if !self.command_active {
                self.begin_command(b, media);
                self.command_active = self.expected_params > 0;
            } else {
                self.write_param_byte(b, media);
            }
        }
    }

    /// Push bytes into the parameter FIFO.
    pub fn write_param(&mut self, bytes: &[u8], media: &mut MediaManager) {
        for &b in bytes {
            if self.command_active {
                self.write_param_byte(b, media);
            }
        }
    }

    fn write_param_byte(&mut self, b: u8, media: &mut MediaManager) {
        self.params.push(b);
        if self.expected_params > 0 && self.params.len() >= self.expected_params {
            self.execute_command(media);
            self.command_active = false;
        }
    }

    /// Read the FIFO status byte (register 0x580).
    pub fn read_status_byte(&mut self) -> u32 {
        if let Some(status) = self.status_fifo.pop_front() {
            status as u32
        } else if self.has_data() {
            STATUS_DATA_AVAILABLE
        } else {
            self.status
        }
    }

    /// Read four data-FIFO bytes as a big-endian word.
    pub fn read_data_word(&mut self, media: &mut MediaManager) -> u32 {
        let mut value = 0u32;
        for _ in 0..4 {
            value = (value << 8) | self.read_data_byte(media);
        }
        value
    }

    fn begin_command(&mut self, cmd: u8, media: &mut MediaManager) {
        self.last_command = cmd;
        self.stats.commands += 1;
        self.stats.last_command = cmd;
        self.params.clear();
        self.out.clear();
        self.status_fifo.clear();
        self.status &= !STATUS_ERROR;
        self.command_name = match cmd {
            0x00 => "TEST UNIT READY",
            0x03 => "REQUEST SENSE",
            0x06 => "MODE SENSE(6)",
            0x08 => "READ(6)",
            0x12 => "INQUIRY",
            0x1B => "START STOP UNIT",
            0x1E => "PREVENT/ALLOW",
            0x25 => "READ CAPACITY",
            0x28 => "READ(10)",
            0x43 => "READ TOC",
            _ => "UNKNOWN",
        }
        .to_string();
        // Remaining bytes of a 6-byte or 10-byte CDB.
        self.expected_params = match cmd {
            0x08 | 0x00 | 0x03 | 0x06 | 0x12 | 0x1B | 0x1E => 5,
            0x25 | 0x28 | 0x43 => 9,
            _ => 0,
        };
        if self.expected_params == 0 {
            self.execute_command(media);
        }
    }

    fn push_status(&mut self, status: u8) {
        self.status_fifo.push_back(status);
        self.interrupt_pending = true;
    }

    fn execute_command(&mut self, media: &mut MediaManager) {
        self.refresh_disc_info(media);
        match self.last_command {
            0x00 => {
                self.sense = SENSE_NONE;
                self.push_status(SCSI_STATUS_GOOD);
            }
            0x03 => {
                self.out.push_back(self.sense);
                self.out.extend(std::iter::repeat_n(0, 17));
                self.sense = SENSE_NONE;
                self.push_status(SCSI_STATUS_GOOD);
            }
            0x06 => {
                // MODE SENSE(6): minimal header, no block descriptor.
                let alloc = self.params.get(3).copied().unwrap_or(4) as usize;
                let resp = [0x03u8, 0x00, 0x00, 0x00];
                self.out.extend(resp.into_iter().take(alloc));
                self.push_status(SCSI_STATUS_GOOD);
            }
            0x12 => {
                let alloc = self.params.get(3).copied().unwrap_or(36) as usize;
                let mut resp = vec![0u8; 36];
                resp[0] = 0x05; // CD-ROM device
                resp[1] = 0x80; // removable
                resp[2] = 0x02; // SCSI-2
                resp[3] = 0x02;
                resp[4] = 31;
                resp[8..11].copy_from_slice(b"3DO");
                resp[16..24].copy_from_slice(b"CD-ROM  ");
                resp[32..36].copy_from_slice(b"0001");
                let n = alloc.min(resp.len());
                self.out.extend(resp.into_iter().take(n));
                self.push_status(SCSI_STATUS_GOOD);
            }
            0x08 => {
                let lba = (((self.params[0] as u32) & 0x1F) << 16)
                    | ((self.params[1] as u32) << 8)
                    | self.params[2] as u32;
                let count = if self.params[3] == 0 {
                    256
                } else {
                    self.params[3] as u32
                };
                self.start_read(lba, count);
                self.push_status(SCSI_STATUS_GOOD);
            }
            0x28 => {
                let lba = u32::from_be_bytes([
                    self.params[1],
                    self.params[2],
                    self.params[3],
                    self.params[4],
                ]);
                let count = u16::from_be_bytes([self.params[6], self.params[7]]) as u32;
                self.start_read(lba, count);
                self.push_status(SCSI_STATUS_GOOD);
            }
            0x25 => {
                let last = self.disc_leadout.saturating_sub(1);
                self.out.extend(last.to_be_bytes());
                self.out.extend(SECTOR_SIZE.to_be_bytes());
                self.push_status(SCSI_STATUS_GOOD);
            }
            0x43 => {
                self.build_toc(media);
                self.push_status(SCSI_STATUS_GOOD);
            }
            0x1B | 0x1E => {
                self.sense = SENSE_NONE;
                self.push_status(SCSI_STATUS_GOOD);
            }
            _ => {
                self.stats.unsupported_commands += 1;
                self.sense = SENSE_ILLEGAL_REQUEST;
                self.status |= STATUS_ERROR;
                self.push_status(SCSI_STATUS_CHECK_CONDITION);
            }
        }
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
        // The volume descriptor normally lives at LBA 16 relative to the data
        // track; try both 16 and the first data track start + 16.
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
                    let volume = volume
                        .iter()
                        .copied()
                        .take_while(|b| *b != 0 && *b != b' ')
                        .collect::<Vec<u8>>();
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

    fn build_toc(&mut self, media: &mut MediaManager) {
        let Some(toc) = media.toc() else {
            self.sense = SENSE_UNIT_ATTENTION;
            return;
        };
        let msf = self.params.get(1).copied().unwrap_or(0) & 1 != 0;
        let first = self.params.get(5).copied().unwrap_or(0);
        let tracks = &toc.tracks;
        if tracks.is_empty() {
            return;
        }
        let first_track = tracks[0].number;
        let last_track = tracks[tracks.len() - 1].number;
        let to_bcd = |n: u32| -> u8 { ((((n / 10) % 10) << 4) | (n % 10)) as u8 };
        let lba_bytes = |lba: u32| -> [u8; 4] {
            if msf {
                let lba = lba.saturating_add(150);
                let m = lba / (75 * 60);
                let s = (lba / 75) % 60;
                let f = lba % 75;
                [0, to_bcd(m), to_bcd(s), to_bcd(f)]
            } else {
                lba.to_be_bytes()
            }
        };
        self.out.push_back(first_track);
        self.out.push_back(last_track);
        self.out.extend([0, 0]);
        for track in tracks {
            if track.number < first {
                continue;
            }
            let control = match track.kind {
                replay3do_media::TrackKind::Audio => 0x10,
                replay3do_media::TrackKind::Data => 0x14,
            };
            self.out.push_back(0);
            self.out.push_back(control);
            self.out.push_back(track.number);
            self.out.push_back(0);
            self.out.extend(lba_bytes(track.start_lba));
        }
        // Lead-out.
        self.out.push_back(0);
        self.out.push_back(0x14);
        self.out.push_back(0xAA);
        self.out.push_back(0);
        self.out.extend(lba_bytes(toc.leadout_lba));
    }

    fn start_read(&mut self, lba: u32, count: u32) {
        self.current_lba = lba;
        self.pending_sectors = count;
        self.status &= !STATUS_MEDIA_CHANGED;
        self.disc_changed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn iso(dir: &std::path::Path) -> std::path::PathBuf {
        let path = dir.join("disc.iso");
        let mut data = vec![0u8; 2048 * 20];
        // ISO9660 primary volume descriptor at sector 16.
        let pvd = &mut data[16 * 2048..17 * 2048];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[40..44].copy_from_slice(b"TEST");
        pvd[80..84].copy_from_slice(&20u32.to_le_bytes());
        // Pattern in sector 18.
        for (i, b) in data[18 * 2048..19 * 2048].iter_mut().enumerate() {
            *b = (i & 0xFF) as u8;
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

    fn drain(cd: &mut Cdrom, media: &mut MediaManager) -> Vec<u8> {
        let mut out = Vec::new();
        while cd.has_data() {
            out.push(cd.read_data_byte(media) as u8);
        }
        out
    }

    #[test]
    fn inquiry_identifies_the_device_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write_command(&[0x12], &mut media);
        cd.write_param(&[0, 0, 0, 36, 0], &mut media);
        let out = drain(&mut cd, &mut media);
        assert_eq!(out.len(), 36);
        assert_eq!(&out[8..11], b"3DO");
        assert_eq!(&out[16..24], b"CD-ROM  ");
        assert!(cd.has_status());
    }

    #[test]
    fn read_toc_comes_from_the_inserted_media() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write_command(&[0x43], &mut media);
        cd.write_param(&[0, 0, 0, 0, 0, 0, 0, 0x10, 0], &mut media);
        let out = drain(&mut cd, &mut media);
        assert_eq!(out[0], 1); // first track
        assert_eq!(out[1], 1); // last track
        assert_eq!(out[2..4], [0, 0]);
        // Lead-out descriptor is the last 8 bytes: track 0xAA at LBA 20.
        let leadout = &out[out.len() - 8..];
        assert_eq!(leadout[2], 0xAA);
        assert_eq!(u32::from_be_bytes(leadout[4..8].try_into().unwrap()), 20);
    }

    #[test]
    fn read10_returns_sector_data() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write_command(&[0x28], &mut media);
        // flags, LBA=18, group, length=1, control
        cd.write_param(&[0, 0, 0, 0, 18, 0, 0, 1, 0], &mut media);
        let out = drain(&mut cd, &mut media);
        assert_eq!(out.len(), 2048);
        assert_eq!(out[0], 0);
        assert_eq!(out[1], 1);
        assert_eq!(cd.stats.sectors_read, 1);
    }

    #[test]
    fn peek_status_does_not_consume_the_fifo() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write_command(&[0x12], &mut media);
        cd.write_param(&[0, 0, 0, 36, 0], &mut media);
        assert!(cd.has_status());
        let _ = cd.peek_status();
        assert!(cd.has_status(), "peeking must not pop the status FIFO");
    }

    #[test]
    fn mode_sense_returns_a_minimal_header() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write_command(&[0x06], &mut media);
        cd.write_param(&[0, 0, 0, 4, 0], &mut media);
        let out = drain(&mut cd, &mut media);
        assert_eq!(out, vec![3, 0, 0, 0]);
    }

    #[test]
    fn unsupported_command_sets_check_condition() {
        let dir = tempfile::tempdir().unwrap();
        let mut media = media(&iso(dir.path()));
        let mut cd = Cdrom::new();
        cd.write_command(&[0x7F], &mut media);
        assert_eq!(cd.stats.unsupported_commands, 1);
        assert_eq!(cd.sense, SENSE_ILLEGAL_REQUEST);
        assert_eq!(
            cd.status_fifo.pop_front(),
            Some(SCSI_STATUS_CHECK_CONDITION)
        );
    }
}
