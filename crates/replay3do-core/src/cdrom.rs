//! CD-ROM device behind the CLIO XBUS window.
//!
//! The register layout follows the XBUS decode used by the 3DO:
//! * `0x500..0x540` device select,
//! * `0x540..0x580` poll/status,
//! * `0x580..0x5C0` command FIFO (write) / data FIFO (read),
//! * `0x5C0..0x600` parameter FIFO.
//!
//! Implemented SCSI-style commands: TEST UNIT READY, REQUEST SENSE, INQUIRY,
//! READ(6), READ(10), READ CAPACITY, READ TOC, START STOP UNIT and
//! PREVENT/ALLOW MEDIUM REMOVAL. Unsupported commands set an illegal-request
//! sense key and are counted.

use std::collections::VecDeque;

use replay3do_media::MediaManager;
use serde::{Deserialize, Serialize};

pub const SECTOR_SIZE: u32 = 2048;

pub const STATUS_DATA_AVAILABLE: u32 = 1 << 0;
pub const STATUS_BUSY: u32 = 1 << 1;
pub const STATUS_MEDIA_CHANGED: u32 = 1 << 2;
pub const STATUS_ERROR: u32 = 1 << 3;

const SENSE_NONE: u8 = 0x00;
const SENSE_ILLEGAL_REQUEST: u8 = 0x05;
const SENSE_UNIT_ATTENTION: u8 = 0x06;

/// CD-ROM diagnostics.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CdromStats {
    pub commands: u64,
    pub unsupported_commands: u64,
    pub sectors_read: u64,
    pub read_errors: u64,
    pub disc_changes: u64,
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
    pub disc_changed: bool,
    pub last_command: u8,
    pub command_name: String,
    #[serde(skip)]
    params: Vec<u8>,
    #[serde(skip)]
    expected_params: usize,
    #[serde(skip)]
    out: VecDeque<u8>,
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
            disc_changed: false,
            last_command: 0,
            command_name: String::new(),
            params: Vec::new(),
            expected_params: 0,
            out: VecDeque::new(),
            stats: CdromStats::default(),
        }
    }

    pub fn reset(&mut self) {
        self.status = 0;
        self.sense = SENSE_NONE;
        self.current_lba = 0;
        self.pending_sectors = 0;
        self.out.clear();
        self.params.clear();
        self.expected_params = 0;
    }

    /// Called by the machine when the disc changes.
    pub fn notify_disc_change(&mut self) {
        self.disc_changed = true;
        self.status |= STATUS_MEDIA_CHANGED;
        self.sense = SENSE_UNIT_ATTENTION;
        self.stats.disc_changes += 1;
    }

    pub fn has_data(&self) -> bool {
        !self.out.is_empty() || self.pending_sectors > 0
    }

    /// Read a CD-ROM register.
    pub fn read(&mut self, offset: u32, media: &mut MediaManager) -> u32 {
        match offset {
            0x500..=0x53F => self.selected,
            0x540..=0x57F => {
                if self.has_data() {
                    STATUS_DATA_AVAILABLE
                } else {
                    self.status
                }
            }
            0x580..=0x5BF => {
                if let Some(b) = self.out.pop_front() {
                    b as u32
                } else if self.pending_sectors > 0 {
                    self.fetch_sector(media)
                } else {
                    0
                }
            }
            _ => 0,
        }
    }

    fn fetch_sector(&mut self, media: &mut MediaManager) -> u32 {
        let mut buf = [0u8; SECTOR_SIZE as usize];
        match media.read_sector(self.current_lba, &mut buf) {
            Ok(true) => {
                self.out.extend(buf.iter().copied());
                self.current_lba = self.current_lba.wrapping_add(1);
                self.pending_sectors -= 1;
                self.stats.sectors_read += 1;
                self.out.pop_front().unwrap_or(0) as u32
            }
            Ok(false) => {
                self.pending_sectors = 0;
                self.status |= STATUS_ERROR;
                self.stats.read_errors += 1;
                0
            }
            Err(_) => {
                self.pending_sectors = 0;
                self.status |= STATUS_ERROR;
                self.stats.read_errors += 1;
                0
            }
        }
    }

    /// Write a CD-ROM register.
    pub fn write(&mut self, offset: u32, value: u32, _media: &mut MediaManager) {
        match offset {
            0x500..=0x53F => self.selected = value,
            0x540..=0x57F => {
                if value & 1 != 0 {
                    self.status = 0;
                    self.out.clear();
                    self.pending_sectors = 0;
                }
            }
            0x580..=0x5BF => {
                self.disc_leadout = _media.toc().map(|t| t.leadout_lba).unwrap_or(0);
                self.begin_command(value as u8)
            }
            0x5C0..=0x5FF => {
                self.params.push(value as u8);
                if self.expected_params > 0 && self.params.len() >= self.expected_params {
                    self.execute_command();
                }
            }
            _ => {}
        }
    }

    fn begin_command(&mut self, cmd: u8) {
        self.last_command = cmd;
        self.stats.commands += 1;
        self.stats.last_command = cmd;
        self.params.clear();
        self.out.clear();
        self.status &= !STATUS_ERROR;
        self.command_name = match cmd {
            0x00 => "TEST UNIT READY",
            0x03 => "REQUEST SENSE",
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
        self.expected_params = match cmd {
            0x08 => 3,
            0x28 => 6,
            0x43 => 2,
            _ => 0,
        };
        if self.expected_params == 0 {
            self.execute_command();
        }
    }

    fn execute_command(&mut self) {
        match self.last_command {
            0x00 => {
                // TEST UNIT READY
                self.sense = SENSE_NONE;
            }
            0x03 => {
                // REQUEST SENSE
                self.out.push_back(self.sense);
                self.out.extend(std::iter::repeat_n(0, 17));
                self.sense = SENSE_NONE;
            }
            0x12 => {
                // INQUIRY
                let mut resp = vec![0u8; 36];
                resp[0] = 0x00; // direct access device
                resp[2] = 0x02; // SCSI-2
                resp[4] = 31;
                resp[8..13].copy_from_slice(b"RePly");
                resp[16..24].copy_from_slice(b"3DO CD-ROM");
                resp[32..36].copy_from_slice(b"0001");
                self.out.extend(resp);
            }
            0x08 => {
                let lba = (((self.params[0] as u32) & 0x1F) << 16)
                    | ((self.params[1] as u32) << 8)
                    | self.params[2] as u32;
                self.start_read(lba, 1);
            }
            0x28 => {
                let lba = u32::from_be_bytes([
                    self.params[0],
                    self.params[1],
                    self.params[2],
                    self.params[3],
                ]);
                let count = u16::from_be_bytes([self.params[4], self.params[5]]) as u32;
                self.start_read(lba, count);
            }
            0x25 => {
                // READ CAPACITY: last LBA and block size.
                let last = self.disc_leadout.saturating_sub(1);
                self.out.extend(last.to_be_bytes());
                self.out.extend(SECTOR_SIZE.to_be_bytes());
            }
            0x43 => {
                self.out.push_back(1); // first track
                self.out.push_back(1); // last track
                self.out.extend([0, 0]);
                // Track 1 descriptor.
                self.out.extend([0, 1, 1, 0]);
                self.out.extend(0u32.to_be_bytes());
                // Lead-out.
                self.out.extend([0, 1, 0xAA, 0]);
                self.out.extend(0u32.to_be_bytes());
            }
            0x1B | 0x1E => {
                self.sense = SENSE_NONE;
            }
            _ => {
                self.stats.unsupported_commands += 1;
                self.sense = SENSE_ILLEGAL_REQUEST;
                self.status |= STATUS_ERROR;
            }
        }
    }

    fn start_read(&mut self, lba: u32, count: u32) {
        self.current_lba = lba;
        self.pending_sectors = count;
        self.status &= !STATUS_MEDIA_CHANGED;
        self.disc_changed = false;
    }
}
