//! 3DO system bus and memory map.
//!
//! Memory map (following the public 3DO hardware documentation):
//! * `0x00000000..0x00300000` - 2 MiB DRAM followed by 1 MiB VRAM,
//! * `0x03000000..0x030FFFFF` - BIOS ROM (overlayed at 0 on reset),
//! * `0x03100000..0x031FFFFF` - NVRAM window (`+0x40000`) and diagnostic port,
//! * `0x03200000..0x032FFFFF` - SPORT (controller ports),
//! * `0x03300000..0x033007FF` - MADAM registers,
//! * `0x03400000..0x034FFFFF` - CLIO (XBUS CD-ROM at `+0x500..0x600`),
//! * `0x06000000..0x060FFFFF` - ANVIL ROM alias.
//!
//! The ARM60 is big-endian (BE-32): all multi-byte values use big-endian
//! byte order.

use replay3do_clio::{Clio, ClioEvent};
use replay3do_cpu::Bus;
use replay3do_madam::{Madam, REG_SPRSTRT};
use replay3do_media::MediaManager;
use serde::{Deserialize, Serialize};

use crate::bios::BiosImage;
use crate::cdrom::Cdrom;
use crate::input::InputState;
use crate::nvram::Nvram;

pub const DRAM_SIZE: usize = 2 * 1024 * 1024;
pub const VRAM_SIZE: usize = 1024 * 1024;
pub const RAM_SIZE: usize = DRAM_SIZE + VRAM_SIZE;
pub const ROM_SIZE: usize = 2 * 1024 * 1024;
pub const NVRAM_SIZE: usize = 32 * 1024;
pub const UNMAPPED_READ: u32 = 0xBADACCE5;

pub const MADAM_BASE: u32 = 0x0330_0000;
pub const CLIO_BASE: u32 = 0x0340_0000;
pub const NVRAM_BASE: u32 = 0x0314_0000;
pub const DIAG_BASE: u32 = 0x0318_0000;
pub const SPORT_BASE: u32 = 0x0320_0000;
pub const ROM_BASE: u32 = 0x0300_0000;
pub const ANVIL_ROM_BASE: u32 = 0x0600_0000;

/// Kind of reset requested by a CLIO register write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResetKind {
    Soft,
    Dipir,
}

/// Bus diagnostics.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BusStats {
    pub unmapped_reads: u64,
    pub unmapped_writes: u64,
    pub rom_reads: u64,
    pub rom_writes: u64,
    pub madam_writes: u64,
    pub clio_writes: u64,
    pub cdrom_writes: u64,
    pub sport_accesses: u64,
    pub nvram_accesses: u64,
    pub overlay_disabled_by_pc: Option<u32>,
    pub last_unmapped_read: u32,
    pub last_unmapped_write: u32,
}

/// The machine's memory and peripheral bus.
pub struct DeviceBus {
    pub ram: Vec<u8>,
    pub rom: Vec<u8>,
    pub nvram: Nvram,
    pub madam: Madam,
    pub clio: Clio,
    pub input: InputState,
    pub media: MediaManager,
    pub cdrom: Cdrom,
    pub rom_overlay: bool,
    pub reset_request: Option<ResetKind>,
    pub diag_out: Vec<u8>,
    pub stats: BusStats,
}

impl DeviceBus {
    pub fn new(bios: BiosImage, media: MediaManager, nvram: Nvram) -> Self {
        let mut rom = vec![0u8; ROM_SIZE];
        let n = bios.data.len().min(ROM_SIZE);
        rom[..n].copy_from_slice(&bios.data[..n]);
        Self {
            ram: vec![0; RAM_SIZE],
            rom,
            nvram,
            madam: Madam::new(),
            clio: Clio::new(),
            input: InputState::new(),
            media,
            cdrom: Cdrom::new(),
            rom_overlay: true,
            reset_request: None,
            diag_out: Vec::new(),
            stats: BusStats::default(),
        }
    }

    pub fn reset(&mut self) {
        self.rom_overlay = true;
        self.clio.reset();
        self.madam.reset();
        self.cdrom.reset();
        self.reset_request = None;
        self.input.ports[0].buttons = 0;
    }

    pub fn vram(&self) -> &[u8] {
        &self.ram[DRAM_SIZE..RAM_SIZE]
    }

    pub fn vram_mut(&mut self) -> &mut [u8] {
        &mut self.ram[DRAM_SIZE..RAM_SIZE]
    }

    pub fn dram(&self) -> &[u8] {
        &self.ram[..DRAM_SIZE]
    }

    fn rom_word(&self, addr: u32) -> u32 {
        let bank = if self.clio.peek_raw(0x84) & 0x04 != 0 {
            1
        } else {
            0
        };
        let index = (addr as usize) & 0x000F_FFFF;
        let base = bank * 0x0010_0000;
        let a = base + index;
        let s = &self.rom[a..a + 4];
        u32::from_be_bytes([s[0], s[1], s[2], s[3]])
    }

    fn ram_word(&self, addr: u32) -> u32 {
        let a = addr as usize;
        let s = &self.ram[a..a + 4];
        u32::from_be_bytes([s[0], s[1], s[2], s[3]])
    }

    fn ram_write_word(&mut self, addr: u32, value: u32) {
        let a = addr as usize;
        self.ram[a..a + 4].copy_from_slice(&value.to_be_bytes());
    }

    fn nvram_index(addr: u32) -> Option<usize> {
        if (NVRAM_BASE..NVRAM_BASE + 0x40_000).contains(&addr) {
            Some((((addr - NVRAM_BASE) >> 2) as usize) & (NVRAM_SIZE - 1))
        } else {
            None
        }
    }

    fn read_word(&mut self, addr: u32) -> u32 {
        let addr = addr & !3;
        if self.rom_overlay && addr < ROM_BASE {
            self.stats.rom_reads += 1;
            return self.rom_word(addr);
        }
        if (addr as usize) < RAM_SIZE {
            return self.ram_word(addr);
        }
        match addr >> 20 {
            0x030 => {
                self.stats.rom_reads += 1;
                self.rom_word(addr)
            }
            0x060 => {
                self.stats.rom_reads += 1;
                self.rom_word(addr)
            }
            0x031 => {
                if addr >= DIAG_BASE {
                    self.diag_out.last().copied().unwrap_or(0) as u32
                } else if let Some(i) = Self::nvram_index(addr) {
                    self.stats.nvram_accesses += 1;
                    self.nvram.read(i) as u32
                } else {
                    UNMAPPED_READ
                }
            }
            0x032 => {
                self.stats.sport_accesses += 1;
                self.input.read(addr - SPORT_BASE)
            }
            0x033 => self.madam.peek(addr - MADAM_BASE),
            0x034 => {
                let off = addr - CLIO_BASE;
                if (0x500..0x600).contains(&off) {
                    if (0x580..0x5C0).contains(&off) {
                        self.cdrom.read_data_word(&mut self.media)
                    } else {
                        self.cdrom.read(off, &mut self.media)
                    }
                } else {
                    self.clio.peek(off)
                }
            }
            _ => {
                self.stats.unmapped_reads += 1;
                self.stats.last_unmapped_read = addr;
                UNMAPPED_READ
            }
        }
    }

    fn write_word(&mut self, addr: u32, value: u32) {
        let addr = addr & !3;
        if (addr as usize) < DRAM_SIZE && self.rom_overlay {
            self.rom_overlay = false;
            self.stats.overlay_disabled_by_pc = Some(addr);
        }
        if (addr as usize) < RAM_SIZE {
            self.ram_write_word(addr, value);
            return;
        }
        match addr >> 20 {
            0x030 | 0x060 => {
                self.stats.rom_writes += 1;
            }
            0x031 => {
                if addr >= DIAG_BASE {
                    self.diag_out.push(value as u8);
                    if self.diag_out.len() > 4096 {
                        self.diag_out.remove(0);
                    }
                } else if let Some(i) = Self::nvram_index(addr) {
                    self.stats.nvram_accesses += 1;
                    self.nvram.write(i, value as u8);
                }
            }
            0x032 => {
                self.stats.sport_accesses += 1;
                self.input.write(addr - SPORT_BASE, value);
            }
            0x033 => {
                self.stats.madam_writes += 1;
                let off = addr - MADAM_BASE;
                self.madam.poke(off, value);
                if off == REG_SPRSTRT {
                    let Self { madam, ram, .. } = self;
                    madam.run_pending_cel(&mut ram[..RAM_SIZE]);
                }
            }
            0x034 => {
                self.stats.clio_writes += 1;
                let off = addr - CLIO_BASE;
                if (0x500..0x600).contains(&off) {
                    self.stats.cdrom_writes += 1;
                    match off {
                        0x580..=0x5BF => self
                            .cdrom
                            .write_command(&value.to_be_bytes(), &mut self.media),
                        0x5C0..=0x5FF => self
                            .cdrom
                            .write_param(&value.to_be_bytes(), &mut self.media),
                        _ => self.cdrom.write(off, value, &mut self.media),
                    }
                } else {
                    match self.clio.poke(off, value) {
                        ClioEvent::None => {}
                        ClioEvent::SoftReset => self.reset_request = Some(ResetKind::Soft),
                        ClioEvent::DipirReset => self.reset_request = Some(ResetKind::Dipir),
                    }
                }
            }
            _ => {
                self.stats.unmapped_writes += 1;
                self.stats.last_unmapped_write = addr;
            }
        }
    }
}

impl Bus for DeviceBus {
    fn read8(&mut self, addr: u32) -> u32 {
        if self.rom_overlay && addr < ROM_BASE {
            let w = self.rom_word(addr & !3);
            return (w >> ((3 - (addr & 3)) * 8)) & 0xFF;
        }
        if (addr as usize) < RAM_SIZE {
            return self.ram[addr as usize] as u32;
        }
        if let Some(i) = Self::nvram_index(addr) {
            self.stats.nvram_accesses += 1;
            return self.nvram.read(i) as u32;
        }
        match addr >> 20 {
            0x032 => self.input.read(addr - SPORT_BASE) & 0xFF,
            0x033 => {
                let w = self.madam.peek(addr - MADAM_BASE & !3);
                (w >> ((3 - (addr & 3)) * 8)) & 0xFF
            }
            0x034 => {
                let off = addr - CLIO_BASE;
                if (0x580..0x5C0).contains(&off) {
                    self.cdrom.read_data_byte(&mut self.media)
                } else if (0x500..0x600).contains(&off) {
                    self.cdrom.read(off & !3, &mut self.media) & 0xFF
                } else {
                    let w = self.clio.peek_raw(off & !3);
                    (w >> ((3 - (addr & 3)) * 8)) & 0xFF
                }
            }
            _ => 0xFF,
        }
    }

    fn read16(&mut self, addr: u32) -> u32 {
        if self.rom_overlay && addr < ROM_BASE {
            let w = self.rom_word(addr & !3);
            return (w >> (((addr & 2) == 0) as u32 * 16)) & 0xFFFF;
        }
        if (addr as usize) + 1 < RAM_SIZE {
            let a = addr as usize;
            return u16::from_be_bytes([self.ram[a], self.ram[a + 1]]) as u32;
        }
        if let Some(i) = Self::nvram_index(addr) {
            self.stats.nvram_accesses += 1;
            return self.nvram.read(i) as u32;
        }
        match addr >> 20 {
            0x032 => self.input.read(addr - SPORT_BASE) & 0xFFFF,
            0x033 => {
                let w = self.madam.peek(addr - MADAM_BASE & !3);
                (w >> (((addr & 2) == 0) as u32 * 16)) & 0xFFFF
            }
            0x034 => {
                let off = addr - CLIO_BASE;
                if (0x580..0x5C0).contains(&off) {
                    let hi = self.cdrom.read_data_byte(&mut self.media);
                    let lo = self.cdrom.read_data_byte(&mut self.media);
                    (hi << 8) | lo
                } else if (0x500..0x600).contains(&off) {
                    self.cdrom.read(off & !3, &mut self.media) & 0xFFFF
                } else {
                    let w = self.clio.peek_raw(off & !3);
                    (w >> (((addr & 2) == 0) as u32 * 16)) & 0xFFFF
                }
            }
            _ => 0xFFFF,
        }
    }

    fn read32(&mut self, addr: u32) -> u32 {
        self.read_word(addr)
    }

    fn write8(&mut self, addr: u32, value: u32) {
        if (addr as usize) < DRAM_SIZE && self.rom_overlay {
            self.rom_overlay = false;
            self.stats.overlay_disabled_by_pc = Some(addr);
        }
        if (addr as usize) < RAM_SIZE {
            self.ram[addr as usize] = value as u8;
            return;
        }
        if let Some(i) = Self::nvram_index(addr) {
            self.stats.nvram_accesses += 1;
            self.nvram.write(i, value as u8);
            return;
        }
        match addr >> 20 {
            0x032 => self.input.write(addr - SPORT_BASE, value),
            0x033 => {
                let off = addr - MADAM_BASE;
                let shift = (3 - (addr & 3)) * 8;
                let old = self.madam.peek(off & !3);
                let new = (old & !(0xFF << shift)) | ((value & 0xFF) << shift);
                self.madam.poke(off & !3, new);
            }
            0x034 => {
                let off = addr - CLIO_BASE;
                match off {
                    0x580..=0x5BF => self.cdrom.write_command(&[value as u8], &mut self.media),
                    0x5C0..=0x5FF => self.cdrom.write_param(&[value as u8], &mut self.media),
                    _ if (0x500..0x600).contains(&off) => {
                        self.cdrom.write(off & !3, value, &mut self.media)
                    }
                    _ => {
                        let shift = (3 - (addr & 3)) * 8;
                        let old = self.clio.peek_raw(off & !3);
                        let new = (old & !(0xFF << shift)) | ((value & 0xFF) << shift);
                        self.clio.poke(off & !3, new);
                    }
                }
            }
            _ => {}
        }
    }

    fn write16(&mut self, addr: u32, value: u32) {
        if (addr as usize) < DRAM_SIZE && self.rom_overlay {
            self.rom_overlay = false;
            self.stats.overlay_disabled_by_pc = Some(addr);
        }
        if (addr as usize) + 1 < RAM_SIZE {
            let a = addr as usize;
            self.ram[a..a + 2].copy_from_slice(&(value as u16).to_be_bytes());
            return;
        }
        match addr >> 20 {
            0x032 => self.input.write(addr - SPORT_BASE, value),
            0x033 => {
                let off = addr - MADAM_BASE;
                let shift = if addr & 2 == 0 { 16 } else { 0 };
                let old = self.madam.peek(off & !3);
                let new = (old & !(0xFFFF << shift)) | ((value & 0xFFFF) << shift);
                self.madam.poke(off & !3, new);
            }
            0x034 => {
                let off = addr - CLIO_BASE;
                let bytes = (value as u16).to_be_bytes();
                match off {
                    0x580..=0x5BF => self.cdrom.write_command(&bytes, &mut self.media),
                    0x5C0..=0x5FF => self.cdrom.write_param(&bytes, &mut self.media),
                    _ if (0x500..0x600).contains(&off) => {
                        self.cdrom.write(off & !3, value, &mut self.media)
                    }
                    _ => {
                        let shift = if addr & 2 == 0 { 16 } else { 0 };
                        let old = self.clio.peek_raw(off & !3);
                        let new = (old & !(0xFFFF << shift)) | ((value & 0xFFFF) << shift);
                        self.clio.poke(off & !3, new);
                    }
                }
            }
            _ => {}
        }
    }

    fn write32(&mut self, addr: u32, value: u32) {
        self.write_word(addr, value);
    }

    fn fetch32(&mut self, addr: u32) -> u32 {
        self.read_word(addr & !3)
    }

    fn tick(&mut self, cycles: u32) {
        self.clio.tick(cycles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::BiosImage;
    use crate::nvram::Nvram;

    fn bus() -> DeviceBus {
        DeviceBus::new(
            BiosImage::absent(),
            MediaManager::new(replay3do_media::SwapPolicy::AutoReset),
            Nvram::new(),
        )
    }

    #[test]
    fn sub_word_mmio_access_is_big_endian() {
        let mut b = bus();
        // MADAM MCTL register.
        b.write32(MADAM_BASE + 0x008, 0x1122_3344);
        assert_eq!(b.read8(MADAM_BASE + 0x008), 0x11);
        assert_eq!(b.read8(MADAM_BASE + 0x009), 0x22);
        assert_eq!(b.read8(MADAM_BASE + 0x00A), 0x33);
        assert_eq!(b.read8(MADAM_BASE + 0x00B), 0x44);
        assert_eq!(b.read16(MADAM_BASE + 0x008), 0x1122);
        assert_eq!(b.read16(MADAM_BASE + 0x00A), 0x3344);
        b.write8(MADAM_BASE + 0x009, 0xAA);
        assert_eq!(b.read32(MADAM_BASE + 0x008), 0x11AA_3344);
        b.write16(MADAM_BASE + 0x00A, 0xBBCC);
        assert_eq!(b.read32(MADAM_BASE + 0x008), 0x11AA_BBCC);
    }

    #[test]
    fn rom_overlay_reads_big_endian_sub_words() {
        let mut b = bus();
        b.rom[0..4].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        assert!(b.rom_overlay);
        assert_eq!(b.read8(0), 0x11);
        assert_eq!(b.read8(1), 0x22);
        assert_eq!(b.read16(2), 0x3344);
    }
}
