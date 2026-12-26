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

/// Value returned for a read from an address with no mapped device.
///
/// This is RePlay3DO's own representation, not a hardware-defined value: an
/// unterminated bus reads as all ones, which is also what the byte and halfword
/// paths already return (`0xFF` / `0xFFFF`). Its top nibble is the ARM "never"
/// condition, so if it is fetched as an instruction it never executes rather
/// than being decoded as a real operation. Diagnostics use
/// [`BusStats::unmapped_reads`], not this value.
pub const UNMAPPED_READ: u32 = 0xFFFF_FFFF;

/// XBUS/CD-ROM DMA enable bit in CLIO `0x304`.
const CLIO_XBUS_DMA_ENABLE: u32 = 0x0010_0000;
/// XBUS DMA done bit in CLIO `0x400`.
const CLIO_XBUS_DMA_DONE: u32 = 0x80;
/// FIQ pending bit raised when an XBUS DMA finishes.
const CLIO_FIQ_XBUS_DMA: u32 = 1 << 29;
/// MADAM register holding the XBUS DMA target address.
const MADAM_DMA_ADDRESS: u32 = 0x540;
/// MADAM register holding the XBUS DMA byte count minus four.
const MADAM_DMA_LENGTH: u32 = 0x544;
/// Length register value written when a DMA transfer finishes.
const DMA_LENGTH_DONE: u32 = 0xFFFF_FFFC;

/// Provisional ROM instruction-fetch cost in ARM cycles.
///
/// The ARM60 runs at 12.5 MHz, half of the 25 MHz system clock, and has no
/// instruction cache, so ROM fetches dominate boot timing. Exact ROM wait
/// states are not documented in this repository; this keeps the
/// reference-observed `35/2 = 17.5` figure rounded down to 17. It is a
/// provisional RePlay3DO timing model, not a hardware-confirmed value.
const ROM_FETCH_CYCLES: u32 = 17;
/// Fetch cost for RAM and other regions with no modelled wait states.
const FAST_FETCH_CYCLES: u32 = 1;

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

/// One access or device action observed during a single CPU step.
///
/// The log exists only for debuggers and tracers: it is cleared every step and
/// is empty (and allocation free) unless explicitly enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusEvent {
    /// CPU memory access. `op` is 0 for read, 1 for write; `width` is 1, 2 or 4.
    /// For writes, `old_value` is the pre-write contents captured from the
    /// RAM slice (never via an MMIO read, which would have side effects);
    /// `None` when the target is not fully inside RAM or for reads.
    Access {
        op: u8,
        address: u32,
        value: u32,
        width: u8,
        old_value: Option<u32>,
    },
    /// XBUS DMA transfer into RAM.
    Dma { address: u32, length: u32 },
    /// Non-CPU direct RAM write overlapping a monitored write range
    /// (XBUS DMA, DMA8 or MADAM CEL blit). Emitted once per overlapping
    /// range per transfer, never per byte; `address` is the start of the
    /// overlap and `length` its byte count.
    DirectWrite {
        source: &'static str,
        address: u32,
        length: u32,
    },
}

/// Effective start address of a bus access of `width` bytes.
///
/// ARM60 word accesses ignore address bits [1:0], so the bytes actually
/// changed begin at `address & !3` even when the requested address is
/// unaligned. Byte and halfword accesses use the requested address.
/// `old_value` capture and debugger range matching must both use this
/// effective address, not the raw requested address (CR-R4-08).
pub fn effective_access_address(address: u32, width: u8) -> u32 {
    if width == 4 {
        address & !3
    } else {
        address
    }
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
    pub xbus_dmas: u64,
    /// XBUS DMAs that ran out of CD data before the requested length.
    pub xbus_dma_underruns: u64,
    /// MADAM DMA8 (control-port peripheral bus) transfers run.
    pub dma8_transfers: u64,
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
    /// (op, address, value) MMIO trace; op 0 = read, 1 = write.
    pub mmio_log: Vec<(u8, u32, u32, u32)>,
    /// PC of the instruction currently being executed (for MMIO tracing).
    pub current_pc: u32,
    pub mmio_log_limit: usize,
    /// Per-step access log used by the debugger (empty when disabled).
    pub step_events: Vec<BusEvent>,
    pub step_event_limit: usize,
    /// Write-trace ranges mirrored from the debugger for narrow observation
    /// of direct (non-CPU) RAM writes. Empty unless event tracing is active.
    pub direct_write_watches: Vec<(u32, u32)>,
    pub stats: BusStats,
}

impl DeviceBus {
    pub fn new(bios: BiosImage, media: MediaManager, nvram: Nvram) -> Self {
        let mut rom = vec![0u8; ROM_SIZE];
        let n = bios.data.len().min(ROM_SIZE);
        rom[..n].copy_from_slice(&bios.data[..n]);
        let mut madam = Madam::new();
        madam.set_memory_config(
            (DRAM_SIZE / 1_048_576) as u32,
            (VRAM_SIZE / 1_048_576) as u32,
        );
        Self {
            ram: vec![0; RAM_SIZE],
            rom,
            nvram,
            madam,
            clio: Clio::new(),
            input: InputState::new(),
            media,
            cdrom: Cdrom::new(),
            rom_overlay: true,
            reset_request: None,
            diag_out: Vec::new(),
            mmio_log: Vec::new(),
            current_pc: 0,
            mmio_log_limit: 0,
            step_events: Vec::new(),
            step_event_limit: 0,
            direct_write_watches: Vec::new(),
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
        self.input.ports[1].buttons = 0;
        self.input.refresh_pbus();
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

    /// Side-effect free byte read for debuggers and MCP clients.
    ///
    /// Unlike `Bus::read8` this never pops FIFOs, starts DMA or otherwise
    /// changes device state.
    pub fn peek8(&mut self, addr: u32) -> u8 {
        if self.rom_overlay && addr < ROM_BASE {
            let w = self.rom_word(addr & !3);
            return (w >> ((3 - (addr & 3)) * 8)) as u8;
        }
        if (addr as usize) < RAM_SIZE {
            return self.ram[addr as usize];
        }
        if let Some(i) = Self::nvram_index(addr) {
            return self.nvram.read(i);
        }
        match addr >> 20 {
            0x030 | 0x060 => {
                let w = self.rom_word(addr);
                (w >> ((3 - (addr & 3)) * 8)) as u8
            }
            0x032 => self.input.read(addr - SPORT_BASE) as u8,
            0x033 => {
                let w = self.madam.peek(addr - MADAM_BASE & !3);
                (w >> ((3 - (addr & 3)) * 8)) as u8
            }
            0x034 => {
                let off = addr - CLIO_BASE;
                if (0x500..0x600).contains(&off) {
                    match off {
                        0x5C0..=0x5FF => self.cdrom.peek_data_byte() as u8,
                        0x580..=0x5BF => self.cdrom.peek_status() as u8,
                        _ => self.cdrom.peek_selected() as u8,
                    }
                } else {
                    let w = self.clio.peek_raw(off & !3);
                    (w >> ((3 - (addr & 3)) * 8)) as u8
                }
            }
            _ => 0xFF,
        }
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
        match self.rom.get(a..a + 4) {
            Some(s) => u32::from_be_bytes([s[0], s[1], s[2], s[3]]),
            None => 0,
        }
    }

    /// Record and return the value for a read from an unmapped address.
    fn unmapped_read(&mut self, addr: u32) -> u32 {
        self.stats.unmapped_reads += 1;
        self.stats.last_unmapped_read = addr;
        UNMAPPED_READ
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

    /// Write a MADAM register with the reference's read-only semantics.
    ///
    /// MADAM `ID` and `MSYSBITS` are read-only in hardware. The reference
    /// prints writes to `ID` on the host console (the in-disc OS uses it as a
    /// debug sink) and ignores writes to `MSYSBITS`; neither is stored.
    fn madam_write(&mut self, off: u32, value: u32) {
        let off = off & !3;
        match off {
            // `ID` is read-only in hardware. The in-disc OS uses a write to it
            // as its kernel debug character sink, so capture the byte instead
            // of storing it. `MSYSBITS` writes are ignored.
            replay3do_madam::REG_ID => {
                self.diag_out.push(value as u8);
                if self.diag_out.len() > 4096 {
                    self.diag_out.remove(0);
                }
            }
            replay3do_madam::REG_MSYSBITS => {}
            _ => {
                self.madam.poke(off, value);
                if off == REG_SPRSTRT {
                    let Self { madam, ram, .. } = self;
                    madam.run_pending_cel(&mut ram[..RAM_SIZE]);
                    // MADAM's CEL blit writes VRAM through the shared RAM
                    // slice; report the bounding box of those writes once,
                    // not per pixel. A bounding box may include addresses
                    // the CEL did not touch, so it is labelled _bbox.
                    if let Some((start, end)) = madam.take_cel_write_bbox() {
                        self.record_direct_ram_write("madam_cel_bbox", start as u64, end as u64);
                    }
                }
                if off == replay3do_madam::REG_MCTL && value & replay3do_madam::MCTL_PLAYXEN != 0 {
                    self.run_dma8();
                }
            }
        }
    }

    fn nvram_index(addr: u32) -> Option<usize> {
        if (NVRAM_BASE..NVRAM_BASE + 0x40_000).contains(&addr) {
            Some((((addr - NVRAM_BASE) >> 2) as usize) & (NVRAM_SIZE - 1))
        } else {
            None
        }
    }

    /// Record up to `limit` MMIO accesses.
    pub fn enable_mmio_trace(&mut self, limit: usize) {
        self.mmio_log.clear();
        self.mmio_log_limit = limit;
    }

    /// Enable the per-step access log, keeping at most `limit` events per
    /// step. Zero disables it and releases the buffer.
    pub fn enable_step_events(&mut self, limit: usize) {
        self.step_event_limit = limit;
        self.step_events.clear();
        if limit == 0 {
            self.step_events.shrink_to_fit();
            self.direct_write_watches.clear();
            self.direct_write_watches.shrink_to_fit();
        }
    }

    /// Mirror the debugger's write-trace ranges for direct RAM writes.
    ///
    /// Only transfers overlapping one of `ranges` produce a `DirectWrite`
    /// event; no per-byte logging and no generic tracing framework.
    pub fn enable_direct_write_watches(&mut self, ranges: &[(u32, u32)]) {
        self.direct_write_watches.clear();
        for &(start, end) in ranges {
            if self.direct_write_watches.len() >= crate::debugger::MAX_WRITE_WATCHES {
                break;
            }
            self.direct_write_watches.push((start, end.max(start)));
        }
    }

    /// Emit one `DirectWrite` event per monitored range overlapped by the
    /// RAM byte range `[start, end)`. The transfer's own length is irrelevant
    /// to the event count: a large fill overlapping one watch produces one
    /// event, not one per byte.
    fn record_direct_ram_write(&mut self, source: &'static str, start: u64, end: u64) {
        if self.step_event_limit == 0 || self.direct_write_watches.is_empty() || start >= end {
            return;
        }
        let ram_len = self.ram.len() as u64;
        let start = start.min(ram_len);
        let end = end.min(ram_len);
        for &(watch_start, watch_end) in &self.direct_write_watches {
            let overlap_start = start.max(watch_start as u64);
            let overlap_end = end.min((watch_end as u64).saturating_add(1));
            if overlap_start >= overlap_end {
                continue;
            }
            if self.step_events.len() >= self.step_event_limit {
                break;
            }
            self.step_events.push(BusEvent::DirectWrite {
                source,
                address: overlap_start as u32,
                length: (overlap_end - overlap_start) as u32,
            });
        }
    }

    /// Take the events of the step that just ran, leaving the log empty.
    pub fn take_step_events(&mut self) -> Vec<BusEvent> {
        std::mem::take(&mut self.step_events)
    }

    /// Drop the events of the previous step (called before each CPU step).
    pub fn clear_step_events(&mut self) {
        self.step_events.clear();
    }

    fn record_access(&mut self, op: u8, address: u32, value: u32, width: u8) {
        if self.step_event_limit == 0 {
            return;
        }
        if self.step_events.len() < self.step_event_limit {
            // All write call sites record before the inner write runs, so
            // the pre-write RAM contents are still intact here. Capture is
            // a plain slice read of RAM only: an MMIO read could pop a
            // FIFO or change device state, so non-RAM targets stay `None`.
            // DMA fills (XBUS/DMA8) do not emit Access events and are not
            // captured.
            let old_value = if op == 1 {
                // Word writes mask the address in write_word_inner, so the
                // captured word must use the same effective aligned start
                // (CR-R4-08).
                let start = effective_access_address(address, width) as usize;
                let end = start.saturating_add(width as usize);
                if end <= self.ram.len() {
                    let mut v = 0u32;
                    for &b in &self.ram[start..end] {
                        v = (v << 8) | b as u32;
                    }
                    Some(v)
                } else {
                    None
                }
            } else {
                None
            };
            self.step_events.push(BusEvent::Access {
                op,
                address,
                value,
                width,
                old_value,
            });
        }
    }

    fn log_mmio(&mut self, op: u8, addr: u32, value: u32) {
        if self.mmio_log_limit > 0 && self.mmio_log.len() < self.mmio_log_limit {
            self.mmio_log.push((op, addr, value, self.current_pc));
        }
    }

    fn read_word(&mut self, addr: u32) -> u32 {
        let value = self.read_word_inner(addr);
        self.record_access(0, addr, value, 4);
        if addr >= 0x0300_0000 {
            self.log_mmio(0, addr, value);
        }
        value
    }

    fn read_word_inner(&mut self, addr: u32) -> u32 {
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
                    self.unmapped_read(addr)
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
                    match off {
                        0x580..=0x5BF => self.cdrom.read_status_byte(),
                        // The XBUS FIFOs are byte wide: a 32-bit load returns
                        // one byte, zero-extended, and pops one byte.
                        0x5C0..=0x5FF => self.cdrom.read_data_byte(&mut self.media),
                        _ => self.cdrom.read(off, &mut self.media),
                    }
                } else {
                    self.clio.peek(off)
                }
            }
            _ => self.unmapped_read(addr),
        }
    }

    /// Pop one byte for the XBUS DMA, or `None` when the FIFO cannot supply
    /// one.
    ///
    /// `read_data_byte` returns 0 both for a real zero byte and for an empty
    /// or failed FIFO, so availability is checked first and a failed sector
    /// read is treated as a short transfer rather than as valid CD data.
    fn cdrom_dma_byte(&mut self) -> Option<u8> {
        if !self.cdrom.has_data() {
            return None;
        }
        let byte = self.cdrom.read_data_byte(&mut self.media) as u8;
        if self.cdrom.last_read_error && self.cdrom.queued_bytes() == 0 {
            return None;
        }
        Some(byte)
    }

    /// Run one MADAM DMA8 transfer (control-port peripheral bus in).
    ///
    /// Triggered synchronously by an `MCTL` write that sets `PLAYXEN`.
    /// The first word is sludge (`0xFFFFFFFF`; `DMA8_LEN` counts the bytes
    /// after it), followed by bytes from the player-bus FIFO built from the
    /// connected pads ([`InputState::refresh_pbus`]); once the FIFO runs
    /// dry the remaining bytes use the `0xFF` idle-line fill. With no real
    /// packet bytes (empty FIFO) the transfer is all `0xFF`, matching the
    /// empty-pbus behaviour. On completion `PLAYXEN` clears, the length
    /// register takes the idle sentinel, destination/progress advance by
    /// the full requested transfer size, and CLIO INT1 bit 0 is raised
    /// (summarised into INT0 bit 31 / FIQ). A negative (idle) length still
    /// completes the handshake without writing or consuming the FIFO.
    ///
    /// Writes are clamped at the RAM end (a destination at or beyond the
    /// RAM end writes nothing, never wrapping back into low RAM), while
    /// `DEST` (24-bit wrap) and `PROGRESS` (u32 wrap) advance by the full
    /// `4 + length` requested bytes. The current model also clocks/consumes
    /// available pbus bytes for the full requested transfer even if its RAM
    /// destination is out of range; that exact FIFO-on-invalid-destination
    /// hardware behavior is unconfirmed. Unaligned guest behaviour is
    /// unconfirmed; the byte-count model keeps writes inside the programmed
    /// byte range.
    fn run_dma8(&mut self) {
        use replay3do_madam::{DMA8_IDLE_LEN, REG_DMA8_DEST, REG_DMA8_LEN, REG_DMA8_PROGRESS};
        let dest = self.madam.peek(REG_DMA8_DEST) & 0x00FF_FFFF;
        let progress = self.madam.peek(REG_DMA8_PROGRESS);
        let length = self.madam.peek(REG_DMA8_LEN) as i32;
        if length >= 0 {
            // The first word is sludge and the remaining `length` bytes
            // come from the pbus FIFO, padded with 0xFF when it runs dry.
            let total_bytes = 4u64 + length as u64;
            // The write range is [dest, min(dest + total_bytes, ram.len()));
            // addresses at or beyond the RAM end write nothing, so a
            // destination near the 24-bit wrap cannot wrap back into
            // low RAM (review F-1).
            let start = dest as u64;
            let end = (start + total_bytes).min(self.ram.len() as u64);
            if start < end {
                self.ram[start as usize..end as usize].fill(0xFF);
                self.record_direct_ram_write("dma8", start, end);
            }
            // Consume queued pbus bytes for the requested data portion
            // (after the sludge word). Clamping the RAM writes does not
            // change the requested transfer quantity or register advance.
            let pbus_bytes = self.input.pbus_len().min(length as usize);
            for i in 0..pbus_bytes {
                let byte = self.input.pop_pbus_byte().unwrap_or(0xFF);
                let addr = start + 4 + i as u64;
                if addr < end {
                    self.ram[addr as usize] = byte;
                }
            }
            // The destination register wraps at 24 bits.
            let dest = ((start + total_bytes) & 0x00FF_FFFF) as u32;
            let progress = progress.wrapping_add(total_bytes as u32);
            self.madam.poke(REG_DMA8_DEST, dest);
            self.madam.poke(REG_DMA8_PROGRESS, progress);
        }
        self.madam.poke(REG_DMA8_LEN, DMA8_IDLE_LEN);
        let mctl = self.madam.peek(replay3do_madam::REG_MCTL);
        self.madam.poke(
            replay3do_madam::REG_MCTL,
            mctl & !replay3do_madam::MCTL_PLAYXEN,
        );
        self.clio.raise_int1_interrupt(Clio::INT1_DMA8);
        self.stats.dma8_transfers += 1;
    }

    /// Copy the CD-ROM data FIFO into memory, as the 3DO XBUS DMA does.
    ///
    /// Target address and length come from the MADAM DMA registers 0x540 and
    /// 0x544. The length register counts bytes minus four, so 0 transfers one
    /// word and a negative value transfers none. The transfer is clamped to
    /// the RAM window: an out-of-range target performs no writes and a target
    /// near the end transfers only the words that fit, leaving the rest of the
    /// FIFO intact.
    ///
    /// A short transfer (the FIFO runs dry or a sector read fails) is counted
    /// in [`BusStats::xbus_dma_underruns`], never padded with fabricated zero
    /// bytes, and leaves the length register at the remaining byte count
    /// instead of the completion sentinel. A transfer truncated by the RAM
    /// window (or with an out-of-range target) also keeps the remaining-length
    /// encoding rather than claiming completion; it is not a FIFO underrun.
    /// Completion still clears the XBUS enable bit, sets the XBUS done bit in
    /// CLIO 0x400 and raises the FIQ, so a short transfer does not leave the
    /// guest waiting. Only a transfer that delivered every requested word
    /// writes `0xFFFFFFFC` to the length register. A zero-word request is not
    /// a completion: the length register keeps its value (which is the
    /// sentinel only for the canonical `-4` zero-word encoding).
    fn xbus_dma(&mut self) {
        let target = self.madam.peek(MADAM_DMA_ADDRESS) & 0x00FF_FFFF;
        let length = self.madam.peek(MADAM_DMA_LENGTH) as i32;
        // Acknowledge only this channel; other DMA enable bits stay set.
        self.clio.regs[(0x304 / 4) as usize] &= !CLIO_XBUS_DMA_ENABLE;
        self.clio.regs[(0x400 / 4) as usize] &= !CLIO_XBUS_DMA_DONE;
        let max_words = if (target as usize) < self.ram.len() {
            ((self.ram.len() - target as usize) / 4) as u32
        } else {
            0
        };
        let requested_words = if length < 0 {
            0
        } else {
            (length as u32).wrapping_add(4) / 4
        };
        let words = requested_words.min(max_words);
        // A transfer clamped by the RAM window did not deliver everything the
        // length register asked for, even though the FIFO may be untouched.
        let truncated = words < requested_words;
        let mut addr = target;
        let mut transferred_bytes = 0u32;
        let mut underrun = false;
        for _ in 0..words {
            let mut word = [0u8; 4];
            let mut got = 0usize;
            while got < word.len() {
                match self.cdrom_dma_byte() {
                    Some(byte) => {
                        word[got] = byte;
                        got += 1;
                    }
                    None => {
                        underrun = true;
                        break;
                    }
                }
            }
            let a = addr as usize;
            // Only bytes the CD actually delivered are written; a short word
            // leaves the rest of the target untouched.
            self.ram[a..a + got].copy_from_slice(&word[..got]);
            addr += got as u32;
            transferred_bytes += got as u32;
            if underrun {
                break;
            }
        }
        if transferred_bytes > 0 {
            self.record_direct_ram_write(
                "xbus_dma",
                target as u64,
                target as u64 + transferred_bytes as u64,
            );
        }
        if underrun {
            self.stats.xbus_dma_underruns += 1;
        }
        if underrun || truncated || requested_words == 0 {
            // length counts bytes minus four, so subtracting the consumed
            // bytes leaves the remaining count in the same encoding. For a
            // zero-word request this preserves the value (the sentinel only
            // for the canonical -4 encoding).
            let remaining = (length as u32).wrapping_sub(transferred_bytes);
            self.madam.poke(MADAM_DMA_LENGTH, remaining);
        } else {
            self.madam.poke(MADAM_DMA_LENGTH, DMA_LENGTH_DONE);
        }
        self.clio.regs[(0x400 / 4) as usize] |= CLIO_XBUS_DMA_DONE;
        self.clio.raise_interrupt(CLIO_FIQ_XBUS_DMA);
        self.stats.xbus_dmas += 1;
        if self.step_event_limit > 0 && self.step_events.len() < self.step_event_limit {
            self.step_events.push(BusEvent::Dma {
                address: target,
                length: transferred_bytes,
            });
        }
    }

    /// Write a CLIO register, running the XBUS DMA when the write newly
    /// enables it.
    ///
    /// The enable bit lives in the 32-bit DMA enable register 0x304, but the
    /// guest may set it with a byte or halfword store. The trigger therefore
    /// looks at the updated register, not at the store width or value, and
    /// only on the clear-to-set transition: the transfer clears the bit, so
    /// each enable runs exactly one DMA.
    fn clio_write(&mut self, off: u32, value: u32) -> ClioEvent {
        let off = off & !3;
        let was_enabled = self.clio.peek_raw(0x304) & CLIO_XBUS_DMA_ENABLE != 0;
        let event = self.clio.poke(off, value);
        if off == 0x304 && !was_enabled && self.clio.peek_raw(0x304) & CLIO_XBUS_DMA_ENABLE != 0 {
            self.xbus_dma();
        }
        event
    }

    fn write_word(&mut self, addr: u32, value: u32) {
        if addr >= 0x0300_0000 {
            self.log_mmio(1, addr, value);
        }
        self.record_access(1, addr, value, 4);
        self.write_word_inner(addr, value)
    }

    fn write_word_inner(&mut self, addr: u32, value: u32) {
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
                self.madam_write(addr - MADAM_BASE, value);
            }
            0x034 => {
                self.stats.clio_writes += 1;
                let off = addr - CLIO_BASE;
                if (0x500..0x600).contains(&off) {
                    self.stats.cdrom_writes += 1;
                    match off {
                        // The XBUS FIFOs are byte wide: a 32-bit store pushes
                        // its low byte (the reference casts to uint8_t).
                        0x580..=0x5BF => self
                            .cdrom
                            .write_command(&[(value & 0xFF) as u8], &mut self.media),
                        0x5C0..=0x5FF => self
                            .cdrom
                            .write_param(&[(value & 0xFF) as u8], &mut self.media),
                        _ => self.cdrom.write(off, value, &mut self.media),
                    }
                } else {
                    match self.clio_write(off, value) {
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
    fn read8_inner(&mut self, addr: u32) -> u32 {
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
            0x030 | 0x060 => {
                let w = self.rom_word(addr & !3);
                (w >> ((3 - (addr & 3)) * 8)) & 0xFF
            }
            0x031 => {
                if addr >= DIAG_BASE {
                    self.diag_out.last().copied().unwrap_or(0) as u32
                } else {
                    self.unmapped_read(addr) & 0xFF
                }
            }
            0x032 => self.input.read(addr - SPORT_BASE) & 0xFF,
            0x033 => {
                let w = self.madam.peek(addr - MADAM_BASE & !3);
                (w >> ((3 - (addr & 3)) * 8)) & 0xFF
            }
            0x034 => {
                let off = addr - CLIO_BASE;
                match off {
                    0x580..=0x5BF => self.cdrom.read_status_byte(),
                    0x5C0..=0x5FF => self.cdrom.read_data_byte(&mut self.media),
                    _ if (0x500..0x600).contains(&off) => {
                        // Non-FIFO CD registers are 32-bit words: extract the
                        // addressed byte (big-endian) like other CLIO registers.
                        let w = self.cdrom.read(off & !3, &mut self.media);
                        (w >> ((3 - (addr & 3)) * 8)) & 0xFF
                    }
                    _ => {
                        // Use the live register view for every CLIO offset so
                        // sub-word reads agree with word reads.
                        let w = self.clio.peek(off & !3);
                        (w >> ((3 - (addr & 3)) * 8)) & 0xFF
                    }
                }
            }
            _ => self.unmapped_read(addr) & 0xFF,
        }
    }

    fn write8_inner(&mut self, addr: u32, value: u32) {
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
            0x031 => {
                if addr >= DIAG_BASE {
                    self.diag_out.push(value as u8);
                    if self.diag_out.len() > 4096 {
                        self.diag_out.remove(0);
                    }
                }
            }
            0x032 => self.input.write(addr - SPORT_BASE, value),
            0x033 => {
                let off = addr - MADAM_BASE;
                let shift = (3 - (addr & 3)) * 8;
                let old = self.madam.peek(off & !3);
                let new = (old & !(0xFF << shift)) | ((value & 0xFF) << shift);
                self.madam_write(off, new);
            }
            0x034 => {
                let off = addr - CLIO_BASE;
                match off {
                    0x580..=0x5BF => self.cdrom.write_command(&[value as u8], &mut self.media),
                    0x5C0..=0x5FF => self.cdrom.write_param(&[value as u8], &mut self.media),
                    _ if (0x500..0x600).contains(&off) => {
                        // Non-FIFO XBUS device registers are 32-bit words; merge
                        // the byte into its big-endian lane (same RMW contract as
                        // other MMIO, see docs/verification.md CR-07).
                        let shift = (3 - (addr & 3)) * 8;
                        let old = self.cdrom.rmw_base(off & !3);
                        let new = (old & !(0xFF << shift)) | ((value & 0xFF) << shift);
                        let is_poll = (off & !3) >= 0x540 && (off & !3) < 0x580;
                        let written_sets_reset =
                            (((value & 0xFF) as u32) << shift) & crate::cdrom::POLL_RESET != 0;
                        if is_poll && (new & crate::cdrom::POLL_RESET) != 0 && !written_sets_reset {
                            self.cdrom.write_poll_merged_upper(new);
                        } else {
                            self.cdrom.write(off & !3, new, &mut self.media);
                        }
                    }
                    _ => {
                        let shift = (3 - (addr & 3)) * 8;
                        let old = self.clio.peek_raw(off & !3);
                        let new = (old & !(0xFF << shift)) | ((value & 0xFF) << shift);
                        self.clio_write(off & !3, new);
                    }
                }
            }
            _ => {}
        }
    }

    fn read16_inner(&mut self, addr: u32) -> u32 {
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
            0x030 | 0x060 => {
                let w = self.rom_word(addr & !3);
                (w >> (((addr & 2) == 0) as u32 * 16)) & 0xFFFF
            }
            0x031 => {
                if addr >= DIAG_BASE {
                    self.diag_out.last().copied().unwrap_or(0) as u32
                } else {
                    self.unmapped_read(addr) & 0xFFFF
                }
            }
            0x032 => self.input.read(addr - SPORT_BASE) & 0xFFFF,
            0x033 => {
                let w = self.madam.peek(addr - MADAM_BASE & !3);
                (w >> (((addr & 2) == 0) as u32 * 16)) & 0xFFFF
            }
            0x034 => {
                let off = addr - CLIO_BASE;
                match off {
                    0x580..=0x5BF => self.cdrom.read_status_byte(),
                    // Byte-wide FIFO: a halfword load still yields one byte.
                    0x5C0..=0x5FF => self.cdrom.read_data_byte(&mut self.media),
                    _ if (0x500..0x600).contains(&off) => {
                        // Non-FIFO CD registers are 32-bit words: extract the
                        // addressed halfword (big-endian).
                        let w = self.cdrom.read(off & !3, &mut self.media);
                        (w >> (((addr & 2) == 0) as u32 * 16)) & 0xFFFF
                    }
                    _ => {
                        let w = self.clio.peek(off & !3);
                        (w >> (((addr & 2) == 0) as u32 * 16)) & 0xFFFF
                    }
                }
            }
            _ => self.unmapped_read(addr) & 0xFFFF,
        }
    }

    fn write16_inner(&mut self, addr: u32, value: u32) {
        if (addr as usize) < DRAM_SIZE && self.rom_overlay {
            self.rom_overlay = false;
            self.stats.overlay_disabled_by_pc = Some(addr);
        }
        if (addr as usize) + 1 < RAM_SIZE {
            let a = addr as usize;
            self.ram[a..a + 2].copy_from_slice(&(value as u16).to_be_bytes());
            return;
        }
        if let Some(i) = Self::nvram_index(addr) {
            self.stats.nvram_accesses += 1;
            self.nvram.write(i, value as u8);
            return;
        }
        match addr >> 20 {
            0x031 => {
                if addr >= DIAG_BASE {
                    self.diag_out.push(value as u8);
                    if self.diag_out.len() > 4096 {
                        self.diag_out.remove(0);
                    }
                }
            }
            0x032 => self.input.write(addr - SPORT_BASE, value),
            0x033 => {
                let off = addr - MADAM_BASE;
                let shift = if addr & 2 == 0 { 16 } else { 0 };
                let old = self.madam.peek(off & !3);
                let new = (old & !(0xFFFF << shift)) | ((value & 0xFFFF) << shift);
                self.madam_write(off, new);
            }
            0x034 => {
                let off = addr - CLIO_BASE;
                let byte = [(value & 0xFF) as u8];
                match off {
                    0x580..=0x5BF => self.cdrom.write_command(&byte, &mut self.media),
                    0x5C0..=0x5FF => self.cdrom.write_param(&byte, &mut self.media),
                    _ if (0x500..0x600).contains(&off) => {
                        // Non-FIFO XBUS device registers are 32-bit words; merge
                        // the halfword into its big-endian lane (same RMW contract
                        // as other MMIO, see docs/verification.md CR-07).
                        let shift = if addr & 2 == 0 { 16 } else { 0 };
                        let old = self.cdrom.rmw_base(off & !3);
                        let new = (old & !(0xFFFF << shift)) | ((value & 0xFFFF) << shift);
                        let is_poll = (off & !3) >= 0x540 && (off & !3) < 0x580;
                        let written_sets_reset =
                            (((value & 0xFFFF) as u32) << shift) & crate::cdrom::POLL_RESET != 0;
                        if is_poll && (new & crate::cdrom::POLL_RESET) != 0 && !written_sets_reset {
                            self.cdrom.write_poll_merged_upper(new);
                        } else {
                            self.cdrom.write(off & !3, new, &mut self.media);
                        }
                    }
                    _ => {
                        let shift = if addr & 2 == 0 { 16 } else { 0 };
                        let old = self.clio.peek_raw(off & !3);
                        let new = (old & !(0xFFFF << shift)) | ((value & 0xFFFF) << shift);
                        self.clio_write(off & !3, new);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Bus for DeviceBus {
    fn read8(&mut self, addr: u32) -> u32 {
        let value = self.read8_inner(addr);
        self.record_access(0, addr, value, 1);
        value
    }

    fn write8(&mut self, addr: u32, value: u32) {
        self.record_access(1, addr, value, 1);
        self.write8_inner(addr, value);
    }

    fn read16(&mut self, addr: u32) -> u32 {
        let value = self.read16_inner(addr);
        self.record_access(0, addr, value, 2);
        value
    }

    fn write16(&mut self, addr: u32, value: u32) {
        self.record_access(1, addr, value, 2);
        self.write16_inner(addr, value);
    }

    fn read32(&mut self, addr: u32) -> u32 {
        self.read_word(addr)
    }

    fn write32(&mut self, addr: u32, value: u32) {
        self.write_word(addr, value);
    }

    fn fetch32(&mut self, addr: u32) -> u32 {
        // Instruction fetches are not MMIO accesses and are not logged.
        self.read_word_inner(addr & !3)
    }

    fn fetch_cycles(&mut self, addr: u32) -> u32 {
        // No instruction cache on the 3DO: ROM fetches dominate the cost.
        if self.rom_overlay && addr < ROM_BASE {
            ROM_FETCH_CYCLES
        } else {
            match addr >> 20 {
                0x030 | 0x060 => ROM_FETCH_CYCLES,
                _ => FAST_FETCH_CYCLES,
            }
        }
    }

    fn tick(&mut self, cycles: u32) {
        self.cdrom.tick(cycles);
        self.clio.tick(cycles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::BiosImage;
    use crate::bios::BiosSource;
    use crate::nvram::Nvram;

    fn bus() -> DeviceBus {
        DeviceBus::new(
            BiosImage::absent(),
            MediaManager::new(replay3do_media::SwapPolicy::AutoReset),
            Nvram::new(),
        )
    }

    /// Bus with a mounted 20-sector ISO whose bytes follow `index % 251`.
    fn iso_bus() -> (DeviceBus, tempfile::TempDir, Vec<u8>) {
        let dir = tempfile::tempdir().unwrap();
        let iso = dir.path().join("disc.iso");
        let image: Vec<u8> = (0..2048 * 20).map(|i| (i % 251) as u8).collect();
        std::fs::write(&iso, &image).unwrap();
        let mut media = MediaManager::new(replay3do_media::SwapPolicy::AutoReset);
        media.open(&iso).unwrap();
        (
            DeviceBus::new(BiosImage::absent(), media, Nvram::new()),
            dir,
            image,
        )
    }

    /// Queue a one-sector READ packet for LBA 0 on the XBUS command FIFO.
    fn request_one_sector(b: &mut DeviceBus) {
        for byte in [0x10u32, 0x00, 0x02, 0x00, 0, 0, 1] {
            b.write8(CLIO_BASE + 0x580, byte);
        }
    }

    #[test]
    fn sub_word_mmio_access_is_big_endian() {
        let mut b = bus();
        // MADAM MCTL register. The pattern avoids MCTL bit 15 (PLAYXEN),
        // which would arm a DMA8 transfer and clear itself on completion.
        b.write32(MADAM_BASE + 0x008, 0x1122_3344);
        assert_eq!(b.read8(MADAM_BASE + 0x008), 0x11);
        assert_eq!(b.read8(MADAM_BASE + 0x009), 0x22);
        assert_eq!(b.read8(MADAM_BASE + 0x00A), 0x33);
        assert_eq!(b.read8(MADAM_BASE + 0x00B), 0x44);
        assert_eq!(b.read16(MADAM_BASE + 0x008), 0x1122);
        assert_eq!(b.read16(MADAM_BASE + 0x00A), 0x3344);
        b.write8(MADAM_BASE + 0x009, 0xAA);
        assert_eq!(b.read32(MADAM_BASE + 0x008), 0x11AA_3344);
        b.write16(MADAM_BASE + 0x00A, 0x3BCC);
        assert_eq!(b.read32(MADAM_BASE + 0x008), 0x11AA_3BCC);
    }

    #[test]
    fn nvram_halfword_writes_reach_the_same_cells_as_other_widths() {
        let mut b = bus();
        // The NVRAM window is word-addressed: all four byte offsets of a word
        // select the same 32 KiB cell, and the image repeats in the window
        // (the same cell is reachable at +0x2_0000).
        let base = NVRAM_BASE + 0x10;
        let cell = 4;
        b.write16(base, 0x12AB);
        assert_eq!(b.nvram.read(cell), 0xAB, "halfword write must reach NVRAM");
        assert!(b.nvram.dirty, "halfword write must mark NVRAM dirty");
        assert_eq!(b.read8(base), 0xAB);
        assert_eq!(b.read16(base), 0xAB);
        assert_eq!(b.read32(base), 0xAB);
        assert_eq!(b.read8(base + 0x2_0000), 0xAB, "mirror must see the write");
        // Other access widths write the same cell.
        b.write8(base + 2, 0x34);
        assert_eq!(b.read16(base), 0x34);
        b.write32(base + 1, 0x0056);
        assert_eq!(b.read16(base), 0x56);
        assert_eq!(b.stats.nvram_accesses, 9);
        // The diagnostic port above the NVRAM window is unaffected.
        b.write16(DIAG_BASE, 0x9999);
        assert_eq!(b.read16(base), 0x56);
    }

    #[test]
    fn nvram_word_slot_neighbors_boundary_and_reads_stay_clean() {
        let mut b = bus();
        // Adjacent word slots are independent cells (neighboring-cell non-destruction).
        let base = NVRAM_BASE;
        b.write8(base, 0x11);
        b.write8(base + 4, 0x22);
        b.write8(base + 8, 0x33);
        assert_eq!(b.read8(base), 0x11);
        assert_eq!(b.read8(base + 4), 0x22);
        assert_eq!(b.read8(base + 8), 0x33);
        // All four byte offsets within a word slot map to the same cell;
        // an odd halfword address selects the same word slot.
        b.write16(base + 1, 0x00AA);
        assert_eq!(b.read8(base), 0xAA);
        assert_eq!(b.read8(base + 3), 0xAA);
        // 32 KiB image repeats through the 256 KiB window (word-slot index wraps).
        assert_eq!(b.read8(base + 0x2_0000), 0xAA);
        assert_eq!(b.read8(base + 0x2_0004), 0x22);
        // Last word slot in the window is addressable and mirrors at 32 KiB.
        let last = NVRAM_BASE + 0x3_FFFC;
        b.write8(last, 0x5A);
        assert_eq!(b.read8(last), 0x5A);
        assert_eq!(b.read8(base + 0x1_FFFC), 0x5A);
        // Reads do not mark NVRAM dirty.
        b.nvram.dirty = false;
        let _ = b.read8(base);
        let _ = b.read16(base + 2);
        let _ = b.read32(base);
        assert!(!b.nvram.dirty);
    }

    #[test]
    fn preserved_nvram_content_survives_guest_write_and_save_via_bus() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("corrupt.nvram");
        // Content-bearing invalid image (must NOT be auto-formatted on load).
        let mut image = vec![0u8; NVRAM_SIZE];
        image[10] = 0xAA;
        image[11] = 0xBB;
        image[200] = 0xCC;
        std::fs::write(&path, &image).unwrap();

        let nvram = Nvram::load(&path).unwrap();
        assert!(!nvram.is_initialized(), "setup: preserved, not formatted");
        let mut b = DeviceBus::new(
            BiosImage::absent(),
            MediaManager::new(replay3do_media::SwapPolicy::AutoReset),
            nvram,
        );

        // Guest write to one NVRAM word-slot via bus API.
        b.write8(NVRAM_BASE + 20 * 4, 0x5C); // cell 20
        b.nvram.save_if_dirty().unwrap();

        let reloaded = Nvram::load(&path).unwrap();
        assert_eq!(reloaded.data[10], 0xAA, "pre-existing byte preserved");
        assert_eq!(reloaded.data[11], 0xBB, "pre-existing byte preserved");
        assert_eq!(reloaded.data[200], 0xCC, "pre-existing byte preserved");
        assert_eq!(reloaded.data[20], 0x5C, "guest-written cell persisted");
        assert!(!reloaded.dirty);
    }

    #[test]
    fn diag_port_subword_accesses_match_word_contract() {
        let mut b = bus();
        // Word write pushes the low byte (existing contract).
        b.write32(DIAG_BASE, 0x1122_3341);
        assert_eq!(b.diag_out, vec![0x41]);
        assert_eq!(b.read32(DIAG_BASE), 0x41);
        // Sub-word writes push the low byte of the written value, like the
        // word path and the MADAM ID debug sink.
        b.write16(DIAG_BASE, 0x9942);
        b.write8(DIAG_BASE + 3, 0x43);
        assert_eq!(b.diag_out, vec![0x41, 0x42, 0x43]);
        // Sub-word reads return the last diagnostic byte (zero-extended),
        // consistent with the existing word read path.
        assert_eq!(b.read8(DIAG_BASE), 0x43);
        assert_eq!(b.read16(DIAG_BASE), 0x43);
        assert_eq!(b.read32(DIAG_BASE), 0x43);
        // A read below DIAG_BASE but outside the NVRAM window remains unmapped.
        assert_eq!(b.read8(0x0310_0000), 0xFF);
        assert_eq!(b.read16(0x0310_0000), 0xFFFF);
    }

    #[test]
    fn xbus_non_fifo_cdrom_register_subword_writes_use_big_endian_rmw() {
        let mut b = bus();

        // XBUS select (0x500) is a plain 32-bit latch: sub-word writes must
        // merge into the addressed lane, not replace the whole word.
        let select = CLIO_BASE + 0x500;
        b.write32(select, 0x1234_5678);
        assert_eq!(b.read32(select), 0x1234_5678);
        b.write8(select, 0xAA);
        assert_eq!(
            b.read32(select),
            0xAA34_5678,
            "byte write must merge into the addressed big-endian lane"
        );
        b.write8(select + 3, 0x11);
        assert_eq!(b.read32(select), 0xAA34_5611);
        b.write16(select, 0xBEEF);
        assert_eq!(b.read32(select), 0xBEEF_5611);
        b.write16(select + 2, 0x3344);
        assert_eq!(b.read32(select), 0xBEEF_3344);

        // XBUS poll (0x540) has write side effects (reset bit 3, power-on
        // bit 7). A sub-word write must be merged into the word lane so a
        // non-low-byte write cannot be misread as a raw poll value.
        let poll = CLIO_BASE + 0x540;
        b.write32(select, 0); // drive device selected
        b.write32(poll, 0x03); // enable status+data, no reset/power-on bit
        let before = b.read32(poll);
        assert_eq!(before & 0x0F, 0x03);
        // Writing 0x08 to the MSB lane would wrongly trigger POLL_RESET if the
        // raw byte were passed as the poll value (pre-fix bug).
        b.write8(poll, 0x08);
        let after = b.read32(poll);
        assert_eq!(
            after & 0x0F,
            0x03,
            "high-byte poll write must not be interpreted as a raw poll value"
        );
    }

    #[test]
    fn xbus_poll_rmw_does_not_retrigger_reset_from_latched_bit() {
        let mut b = bus();
        let select = CLIO_BASE + 0x500;
        let poll = CLIO_BASE + 0x540;
        b.write32(select, 0); // drive selected

        // Latch reset bit (clears FIFOs) so bit 3 is stored in the poll latch.
        b.write32(poll, crate::cdrom::POLL_RESET);
        assert_eq!(b.read32(poll) & 0x0F, crate::cdrom::POLL_RESET);

        // Produce an active response while reset bit remains latched.
        for byte in [0x83u32, 0, 0, 0, 0, 0, 0] {
            b.write8(CLIO_BASE + 0x580, byte);
        }
        let status_before = b.cdrom.queued_status();
        assert!(status_before > 0, "setup: READ_ID response queued");

        // Upper-lane byte RMW must not re-trigger reset (bit 3 was latched in
        // the read-back) and must not destroy the queued response.
        b.write8(poll, 0x00); // MSB
        assert_eq!(
            b.cdrom.queued_status(),
            status_before,
            "MSB RMW must not re-trigger poll reset and destroy queued response"
        );

        // Upper-lane halfword RMW likewise.
        b.write16(poll, 0x0000);
        assert_eq!(
            b.cdrom.queued_status(),
            status_before,
            "upper-halfword RMW must not re-trigger poll reset"
        );
    }

    #[test]
    fn xbus_poll_upper_lane_rmw_preserves_reset_latch_without_retrigger() {
        let mut b = bus();
        let select = CLIO_BASE + 0x500;
        let poll = CLIO_BASE + 0x540;
        b.write32(select, 0);

        // Latch reset bit (triggers reset) so bit 3 is stored in poll latch.
        b.write32(poll, crate::cdrom::POLL_RESET);
        assert_eq!(
            b.read32(poll) & 0x0F,
            crate::cdrom::POLL_RESET,
            "setup: reset bit3 latched/readable"
        );

        // Queue a response so we can detect spurious reset.
        for byte in [0x83u32, 0, 0, 0, 0, 0, 0] {
            b.write8(CLIO_BASE + 0x580, byte);
        }
        let status_before = b.cdrom.queued_status();
        assert!(status_before > 0, "setup: READ_ID response queued");

        // Upper-lane byte RMW must preserve bit3 latch readback and must NOT
        // re-trigger reset.
        b.write8(poll, 0x00); // MSB
        assert_eq!(
            b.read32(poll) & 0x0F,
            crate::cdrom::POLL_RESET,
            "MSB RMW must preserve reset bit3 latch readback"
        );
        assert_eq!(
            b.cdrom.queued_status(),
            status_before,
            "MSB RMW must not re-trigger poll reset"
        );

        // Upper-lane halfword RMW likewise.
        b.write16(poll, 0x0000);
        assert_eq!(
            b.read32(poll) & 0x0F,
            crate::cdrom::POLL_RESET,
            "upper-halfword RMW must preserve reset bit3 latch readback"
        );
        assert_eq!(
            b.cdrom.queued_status(),
            status_before,
            "upper-halfword RMW must not re-trigger poll reset"
        );

        // Explicit bit3 write still triggers reset.
        b.write32(poll, crate::cdrom::POLL_RESET);
        assert_eq!(
            b.cdrom.queued_status(),
            0,
            "explicit bit3 write must still trigger reset"
        );
    }

    #[test]
    fn xbus_poll_rmw_does_not_clear_power_on_from_readback_bit() {
        let mut b = bus();
        let select = CLIO_BASE + 0x500;
        let poll = CLIO_BASE + 0x540;
        b.write32(select, 0);

        // Simulate power-on state (write-1-to-clear command bit is latched as on).
        b.cdrom.poll |= crate::cdrom::POLL_POWER_ON;
        assert_ne!(
            b.read32(poll) & crate::cdrom::POLL_POWER_ON,
            0,
            "setup: power-on set"
        );

        // Unrelated upper-lane RMW must not clear power-on.
        b.write8(poll, 0x00); // MSB
        assert_ne!(
            b.cdrom.poll & crate::cdrom::POLL_POWER_ON,
            0,
            "MSB RMW must not clear power-on"
        );
        b.write16(poll, 0x0000); // upper half
        assert_ne!(
            b.cdrom.poll & crate::cdrom::POLL_POWER_ON,
            0,
            "upper-halfword RMW must not clear power-on"
        );

        // An explicit low-byte write containing bit 7 still clears power-on.
        b.write8(poll + 3, crate::cdrom::POLL_POWER_ON);
        assert_eq!(
            b.cdrom.poll & crate::cdrom::POLL_POWER_ON,
            0,
            "explicit LSB write with bit 7 must clear power-on"
        );
    }

    #[test]
    fn xbus_select_latch_preserved_across_poll_rmw_and_fifo_survives() {
        let mut b = bus();
        let select = CLIO_BASE + 0x500;
        let poll = CLIO_BASE + 0x540;

        // Select a non-default device id and confirm subword RMW preserves it.
        b.write32(select, 0x0000_0005);
        b.write8(poll, 0x00); // unrelated poll RMW
        b.write16(poll, 0x0000);
        assert_eq!(
            b.read32(select) & 0x0F,
            0x5,
            "select latch must survive unrelated poll RMW writes"
        );

        // Subword writes to select preserve other lanes and read back consistently.
        b.write32(select, 0x1122_3344);
        b.write8(select + 1, 0xAA); // byte lane 1 (big-endian)
        assert_eq!(b.read32(select), 0x11AA_3344);
        b.write16(select + 2, 0xBEEF); // lower half
        assert_eq!(b.read32(select), 0x11AA_BEEF);
        assert_eq!(b.cdrom.selected, 0x11AA_BEEF);

        // FIFO content survives RMW ops on non-FIFO XBUS registers.
        b.write32(select, 0); // drive
        for byte in [0x83u32, 0, 0, 0, 0, 0, 0] {
            b.write8(CLIO_BASE + 0x580, byte);
        }
        let queued = b.cdrom.queued_status();
        assert!(queued > 0);
        b.write8(select, 0x00); // RMW on select
        b.write16(poll, 0x0000); // RMW on poll
        assert_eq!(
            b.cdrom.queued_status(),
            queued,
            "response FIFO must survive unrelated non-FIFO RMW writes"
        );
        // Response bytes are still readable.
        let first = b.read8(CLIO_BASE + 0x580);
        assert_eq!(first, 0x83, "READ_ID opcode byte preserved after RMW ops");
    }

    #[test]
    fn xbus_data_fifo_survives_non_fifo_rmw_ops() {
        let (mut b, _dir, image) = iso_bus();
        let select = CLIO_BASE + 0x500;
        let poll = CLIO_BASE + 0x540;
        b.write32(select, 0);
        request_one_sector(&mut b);
        // Force a sector fetch into the FIFO by reading one byte.
        let first = b.read8(CLIO_BASE + 0x5C0);
        assert_eq!(first, image[0] as u32);
        let queued_before = b.cdrom.queued_bytes();
        assert!(queued_before > 0, "setup: data bytes queued");

        // RMW on non-FIFO registers must not disturb the data FIFO.
        b.write8(select, 0x00);
        b.write16(select, 0x0000);
        b.write8(poll, 0x00);
        b.write16(poll, 0x0000);
        assert_eq!(
            b.cdrom.queued_bytes(),
            queued_before,
            "data FIFO size preserved"
        );
        let second = b.read8(CLIO_BASE + 0x5C0);
        assert_eq!(
            second, image[1] as u32,
            "data FIFO content preserved after RMW"
        );
    }

    #[test]
    fn peek8_does_not_consume_cdrom_fifo() {
        let dir = tempfile::tempdir().unwrap();
        let iso = dir.path().join("disc.iso");
        std::fs::write(&iso, vec![0u8; 2048 * 20]).unwrap();
        let mut media = MediaManager::new(replay3do_media::SwapPolicy::AutoReset);
        media.open(&iso).unwrap();
        let mut b = DeviceBus::new(BiosImage::absent(), media, Nvram::new());
        for byte in [0x10u32, 0x00, 0x02, 0x00, 0, 0, 1] {
            b.write8(CLIO_BASE + 0x580, byte);
        }
        // Nothing is fetched until the data FIFO is actually read.
        assert_eq!(b.cdrom.queued_bytes(), 0);
        let _ = b.peek8(CLIO_BASE + 0x5C0);
        assert_eq!(b.cdrom.queued_bytes(), 0, "peek must not fetch a sector");
        let _ = b.read8(CLIO_BASE + 0x5C0);
        let before = b.cdrom.queued_bytes();
        assert_eq!(before, 2047);
        let _ = b.peek8(CLIO_BASE + 0x5C0);
        assert_eq!(b.cdrom.queued_bytes(), before, "peek must not pop");
        let _ = b.read8(CLIO_BASE + 0x5C0);
        assert_eq!(b.cdrom.queued_bytes(), before - 1);
    }

    #[test]
    fn mmio_trace_logs_data_accesses_but_not_fetches() {
        let mut b = bus();
        b.enable_mmio_trace(10);
        let _ = b.fetch32(0x0300_0000);
        assert!(b.mmio_log.is_empty(), "fetches must not be logged");
        let _ = b.read32(MADAM_BASE + 0x008);
        assert_eq!(b.mmio_log.len(), 1);
        assert_eq!(b.mmio_log[0].0, 0);
        assert_eq!(b.mmio_log[0].1, MADAM_BASE + 0x008);
        b.write32(MADAM_BASE + 0x008, 0x1234);
        assert_eq!(b.mmio_log.len(), 2);
        assert_eq!(b.mmio_log[1].0, 1);
    }

    #[test]
    fn xbus_word_store_pushes_one_command_byte() {
        let mut b = bus();
        b.write32(CLIO_BASE + 0x580, 0x0000_008B);
        // One byte assembled: six more complete the packet.
        for _ in 0..6 {
            b.write32(CLIO_BASE + 0x580, 0);
        }
        assert_eq!(b.cdrom.stats.commands, 1);
        assert_eq!(b.cdrom.stats.last_command, 0x8B);
    }

    #[test]
    fn xbus_status_and_data_registers_have_distinct_directions() {
        let dir = tempfile::tempdir().unwrap();
        let iso = dir.path().join("disc.iso");
        std::fs::write(&iso, vec![0u8; 2048 * 20]).unwrap();
        let mut media = MediaManager::new(replay3do_media::SwapPolicy::AutoReset);
        media.open(&iso).unwrap();
        let mut b = DeviceBus::new(BiosImage::absent(), media, Nvram::new());
        // READ packet for MSF 00:02:00 (LBA 0), one sector.
        for byte in [0x10u32, 0x00, 0x02, 0x00, 0, 0, 1] {
            b.write8(CLIO_BASE + 0x580, byte);
        }
        // Response FIFO at 0x580: command echo then end marker.
        assert_eq!(b.read8(CLIO_BASE + 0x580), 0x10);
        assert_eq!(b.read8(CLIO_BASE + 0x580), 0xE3);
        // Data FIFO at 0x5C0: the sector bytes.
        assert_eq!(b.read8(CLIO_BASE + 0x5C0), 0x00);
        assert_eq!(b.read8(CLIO_BASE + 0x5C0), 0x00);
    }

    #[test]
    fn xbus_data_fifo_returns_one_byte_per_access_regardless_of_width() {
        let (mut b, _dir, image) = iso_bus();
        request_one_sector(&mut b);
        // A 32-bit and a 16-bit load each return exactly one byte of the
        // byte-wide FIFO, zero-extended, just like the 8-bit load.
        assert_eq!(b.read32(CLIO_BASE + 0x5C0), image[0] as u32);
        assert_eq!(b.read16(CLIO_BASE + 0x5C0), image[1] as u32);
        assert_eq!(b.read8(CLIO_BASE + 0x5C0), image[2] as u32);
        assert_eq!(b.cdrom.queued_bytes(), 2048 - 3);
        // The remaining 2045 word loads drain the sector exactly once: every
        // byte is delivered in order and the FIFO never runs dry early.
        for i in 3..2048 {
            assert_eq!(b.read32(CLIO_BASE + 0x5C0), image[i] as u32, "byte {i}");
        }
        assert_eq!(b.cdrom.queued_bytes(), 0);
        assert_eq!(b.cdrom.stats.sectors_read, 1);
        // Further loads return 0 without fetching another sector.
        assert_eq!(b.read32(CLIO_BASE + 0x5C0), 0);
        assert_eq!(b.cdrom.stats.sectors_read, 1);
    }

    #[test]
    fn fetch_cost_depends_on_the_region() {
        let mut b = bus();
        assert_eq!(b.fetch_cycles(0), 17, "ROM fetch while overlay is on");
        b.write32(0x1000, 0);
        assert!(!b.rom_overlay);
        assert_eq!(b.fetch_cycles(0x1000), 1, "DRAM fetch");
        assert_eq!(b.fetch_cycles(0x0300_0000), 17, "ROM window fetch");
    }

    #[test]
    fn unmapped_reads_return_open_bus_and_are_counted() {
        let mut b = bus();
        // 0x03100000 is below the NVRAM window and the diagnostic port.
        assert_eq!(b.read32(0x0310_0000), UNMAPPED_READ);
        assert_eq!(b.stats.unmapped_reads, 1);
        assert_eq!(b.stats.last_unmapped_read, 0x0310_0000);
        // Entirely unmapped region: word, halfword and byte views agree.
        assert_eq!(b.read32(0x0400_0000), UNMAPPED_READ);
        assert_eq!(b.read16(0x0400_0000), 0xFFFF);
        assert_eq!(b.read8(0x0400_0000), 0xFF);
        assert_eq!(b.fetch32(0x0500_0000), UNMAPPED_READ);
        assert_eq!(b.stats.unmapped_reads, 5);
        // The representation is the ARM "never" condition, so a fetch of it
        // can never decode as an executable instruction.
        assert_eq!(UNMAPPED_READ >> 28, 0xF);
    }

    #[test]
    fn cd_non_fifo_sub_word_reads_use_the_byte_lane() {
        let mut b = bus();
        // 0x500 holds the selected-device register as a 32-bit word.
        b.write32(CLIO_BASE + 0x500, 0x1122_3344);
        assert_eq!(b.read8(CLIO_BASE + 0x500), 0x11);
        assert_eq!(b.read8(CLIO_BASE + 0x501), 0x22);
        assert_eq!(b.read8(CLIO_BASE + 0x502), 0x33);
        assert_eq!(b.read8(CLIO_BASE + 0x503), 0x44);
        assert_eq!(b.read16(CLIO_BASE + 0x500), 0x1122);
        assert_eq!(b.read16(CLIO_BASE + 0x502), 0x3344);
    }

    #[test]
    fn xbus_dma_is_triggered_by_byte_and_halfword_enable_writes() {
        let (mut b, _dir, image) = iso_bus();
        request_one_sector(&mut b);
        b.madam.poke(MADAM_DMA_ADDRESS, 0x1000);
        b.madam.poke(MADAM_DMA_LENGTH, 4);
        // Byte lane 1 carries the XBUS enable bit (0x00100000).
        b.write8(CLIO_BASE + 0x305, 0x10);
        assert_eq!(b.stats.xbus_dmas, 1);
        assert_eq!(&b.ram[0x1000..0x1008], &image[..8]);
        assert_eq!(b.clio.peek_raw(0x304) & CLIO_XBUS_DMA_ENABLE, 0);

        // Each new enable runs exactly one more DMA.
        b.madam.poke(MADAM_DMA_ADDRESS, 0x1008);
        b.madam.poke(MADAM_DMA_LENGTH, 4);
        b.write16(CLIO_BASE + 0x304, 0x0010);
        assert_eq!(b.stats.xbus_dmas, 2);
        assert_eq!(&b.ram[0x1008..0x1010], &image[8..16]);
    }

    #[test]
    fn xbus_dma_reports_underrun_without_fabricating_data() {
        let (mut b, _dir, _image) = iso_bus();
        request_one_sector(&mut b);
        b.madam.poke(MADAM_DMA_ADDRESS, 0x1000);
        // One sector is 2048 bytes; ask for 2052 (513 words).
        b.madam.poke(MADAM_DMA_LENGTH, 2048);
        b.ram[0x1800..0x1804].fill(0xAA);
        b.xbus_dma();

        assert_eq!(b.stats.xbus_dma_underruns, 1);
        assert_eq!(b.stats.xbus_dmas, 1);
        assert_eq!(b.cdrom.queued_bytes(), 0, "the sector was drained");
        assert!(
            b.ram[0x1800..0x1804].iter().all(|&x| x == 0xAA),
            "the missing word is not padded with zeros"
        );
        assert_ne!(
            b.madam.peek(MADAM_DMA_LENGTH),
            DMA_LENGTH_DONE,
            "a short transfer does not claim completion"
        );
        assert_eq!(
            b.clio.peek_raw(0x400) & CLIO_XBUS_DMA_DONE,
            CLIO_XBUS_DMA_DONE,
            "completion is still signalled"
        );
        assert_ne!(b.clio.regs[(0x40 / 4) as usize] & CLIO_FIQ_XBUS_DMA, 0);
    }

    #[test]
    fn xbus_dma_stops_at_a_pacing_boundary_and_keeps_the_remainder() {
        let (mut b, _dir, _image) = iso_bus();
        // A two-sector READ: the first sector is released immediately, the
        // second only after a pacing period, which a zero-time DMA burst
        // cannot cover.
        for byte in [0x10u32, 0x00, 0x02, 0x00, 0, 0, 2] {
            b.write8(CLIO_BASE + 0x580, byte);
        }
        b.madam.poke(MADAM_DMA_ADDRESS, 0x1000);
        // Length is bytes minus four: 4092 requests 4096 bytes (two sectors).
        b.madam.poke(MADAM_DMA_LENGTH, 4092);
        b.xbus_dma();
        assert_eq!(b.cdrom.queued_bytes(), 0, "the first sector was delivered");
        assert_eq!(
            b.stats.xbus_dma_underruns, 1,
            "the second sector was not yet paced in"
        );
        assert_eq!(
            b.madam.peek(MADAM_DMA_LENGTH),
            0x7FC,
            "the remainder keeps the bytes-minus-four encoding"
        );
        assert_ne!(b.madam.peek(MADAM_DMA_LENGTH), DMA_LENGTH_DONE);
    }

    #[test]
    fn xbus_status_done_is_cleared_through_0x400_not_0x404() {
        let mut b = bus();
        assert_eq!(
            b.clio.peek_raw(0x400) & CLIO_XBUS_DMA_DONE,
            CLIO_XBUS_DMA_DONE,
            "done/ready is set at reset"
        );
        // 0x404 belongs to the CLIO FIFO channel registers (reference
        // `opera_clio_fifo_write`), not to an XBUS acknowledge, so writing
        // 0x80 there must leave the status bit alone.
        b.write32(CLIO_BASE + 0x404, 0x80);
        assert_eq!(
            b.clio.peek_raw(0x400) & CLIO_XBUS_DMA_DONE,
            CLIO_XBUS_DMA_DONE
        );
        // The guest clears the status by writing 0x400 itself.
        b.write32(CLIO_BASE + 0x400, 0);
        assert_eq!(b.clio.peek_raw(0x400) & CLIO_XBUS_DMA_DONE, 0);
    }

    #[test]
    fn dma8_completion_fills_dest_clears_playxwen_and_raises_int1() {
        let mut b = bus();
        b.input.reset_pbus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0x0FF0);
        b.ram[0x1000..0x100C].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN | replay3do_madam::MCTL_VSCTXEN,
        );
        assert_eq!(b.stats.dma8_transfers, 1);
        assert_eq!(
            &b.ram[0x1000..0x100C],
            &[0xFFu8; 12],
            "sludge word plus two padding words on an empty pbus"
        );
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_DEST), 0x100C);
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_PROGRESS), 0x0FFC);
        assert_eq!(
            b.madam.peek(replay3do_madam::REG_DMA8_LEN),
            replay3do_madam::DMA8_IDLE_LEN
        );
        assert_eq!(
            b.madam.peek(replay3do_madam::REG_MCTL) & replay3do_madam::MCTL_PLAYXEN,
            0,
            "PLAYXEN clears on completion"
        );
        assert_ne!(
            b.clio.peek_raw(replay3do_clio::REG_INT1_PENDING) & Clio::INT1_DMA8,
            0,
            "INT1 DMA8 source raised"
        );
    }

    #[test]
    fn dma8_with_idle_length_completes_handshake_without_writing() {
        let mut b = bus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(
            replay3do_madam::REG_DMA8_LEN,
            replay3do_madam::DMA8_IDLE_LEN,
        );
        b.ram[0x1000..0x1004].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(b.ram[0x1000..0x1004], [0xAA; 4], "no sludge word when idle");
        assert_eq!(b.stats.dma8_transfers, 1);
        assert_ne!(
            b.clio.peek_raw(replay3do_clio::REG_INT1_PENDING) & Clio::INT1_DMA8,
            0
        );
    }

    #[test]
    fn dma8_dest_near_wrap_cannot_overwrite_low_ram() {
        let mut b = bus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x00FF_FFFC);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 16);
        b.ram[0..16].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(
            b.ram[0..16],
            [0xAA; 16],
            "wrapped dest must not write low RAM"
        );
        assert_eq!(b.stats.dma8_transfers, 1);
        assert_ne!(
            b.clio.peek_raw(replay3do_clio::REG_INT1_PENDING) & Clio::INT1_DMA8,
            0
        );
    }

    #[test]
    fn dma8_length_matrix_writes_exactly_sludge_plus_length_bytes() {
        // CR-R3-01/02: for every length class the fill is exactly
        // 4 (sludge) + length bytes; the byte after the programmed
        // range is untouched (no word-rounding over-write).
        for length in [0u32, 1, 2, 3, 4, 5, 7, 8] {
            let mut b = bus();
            b.input.reset_pbus();
            b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x2000);
            b.madam.poke(replay3do_madam::REG_DMA8_LEN, length);
            b.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0x100);
            b.ram[0x2000..0x2010].fill(0xAA);
            b.write32(
                MADAM_BASE + replay3do_madam::REG_MCTL,
                replay3do_madam::MCTL_PLAYXEN,
            );
            let total = 4 + length as usize;
            assert!(
                b.ram[0x2000..0x2000 + total].iter().all(|&x| x == 0xFF),
                "len {length}"
            );
            assert_eq!(b.ram[0x2000 + total], 0xAA, "over-write len {length}");
            assert_eq!(
                b.madam.peek(replay3do_madam::REG_DMA8_DEST),
                0x2000 + total as u32,
                "len {length}"
            );
            assert_eq!(
                b.madam.peek(replay3do_madam::REG_DMA8_PROGRESS),
                0x100 + total as u32,
                "len {length}"
            );
        }
    }

    #[test]
    fn dma8_huge_length_is_clamped_without_wrapping_into_low_ram() {
        // CR-R3-01: i32::MAX must complete promptly (one clamped fill,
        // no per-word loop) and must not wrap into low RAM.
        let mut b = bus();
        b.input.reset_pbus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x00FF_FFF0);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, i32::MAX as u32);
        b.ram[0..16].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(b.ram[0..16], [0xAA; 16]);
        assert_eq!(b.stats.dma8_transfers, 1);
        let expected_dest = ((0x00FF_FFF0u64 + 4 + i32::MAX as u64) & 0x00FF_FFFF) as u32;
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_DEST), expected_dest);
        // From inside RAM the fill stops exactly at the RAM end.
        let mut b = bus();
        b.input.reset_pbus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, i32::MAX as u32);
        b.ram[0x0FFC..0x1000].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(b.ram[0x0FFC..0x1000], [0xAA; 4], "before dest unchanged");
        assert!(
            b.ram[0x1000..RAM_SIZE].iter().all(|&x| x == 0xFF),
            "fill to RAM end"
        );
    }

    #[test]
    fn dma8_boundaries_ram_end_beyond_ram_unaligned_and_progress_wrap() {
        // CR-R3-03.
        let mut b = bus();
        b.madam
            .poke(replay3do_madam::REG_DMA8_DEST, (RAM_SIZE - 2) as u32);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.ram[RAM_SIZE - 4..RAM_SIZE].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(b.ram[RAM_SIZE - 4..RAM_SIZE - 2], [0xAA; 2]);
        assert_eq!(b.ram[RAM_SIZE - 2..], [0xFF; 2], "clamped at RAM end");
        assert_eq!(
            b.madam.peek(replay3do_madam::REG_DMA8_DEST),
            ((RAM_SIZE as u64 - 2 + 12) & 0x00FF_FFFF) as u32
        );

        let mut b = bus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x400000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.ram[0x1000..0x1010].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(
            b.ram[0x1000..0x1010],
            [0xAA; 16],
            "beyond RAM writes nothing"
        );
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_DEST), 0x40000C);
        assert_eq!(b.stats.dma8_transfers, 1);

        let mut b = bus();
        b.input.reset_pbus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1002);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 4);
        b.ram[0x1000..0x1010].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(b.ram[0x1002..0x100A], [0xFF; 8], "unaligned dest fill");
        assert_eq!(b.ram[0x1001], 0xAA);
        assert_eq!(b.ram[0x100A], 0xAA);

        let mut b = bus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.madam
            .poke(replay3do_madam::REG_DMA8_PROGRESS, u32::MAX - 2);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(
            b.madam.peek(replay3do_madam::REG_DMA8_PROGRESS),
            9,
            "progress wraps u32"
        );
    }

    #[test]
    fn dma8_negative_lengths_complete_without_writing() {
        for len in [-1i32, -100] {
            let mut b = bus();
            b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
            b.madam.poke(replay3do_madam::REG_DMA8_LEN, len as u32);
            b.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0x40);
            b.ram[0x1000..0x1004].fill(0xAA);
            b.write32(
                MADAM_BASE + replay3do_madam::REG_MCTL,
                replay3do_madam::MCTL_PLAYXEN,
            );
            assert_eq!(b.ram[0x1000..0x1004], [0xAA; 4], "len {len}");
            assert_eq!(
                b.madam.peek(replay3do_madam::REG_DMA8_DEST),
                0x1000,
                "len {len}"
            );
            assert_eq!(
                b.madam.peek(replay3do_madam::REG_DMA8_PROGRESS),
                0x40,
                "len {len}"
            );
            assert_eq!(
                b.madam.peek(replay3do_madam::REG_MCTL) & replay3do_madam::MCTL_PLAYXEN,
                0,
                "len {len}"
            );
            assert_eq!(
                b.madam.peek(replay3do_madam::REG_DMA8_LEN),
                replay3do_madam::DMA8_IDLE_LEN,
                "len {len}"
            );
            assert_eq!(b.stats.dma8_transfers, 1, "len {len}");
        }
    }

    #[test]
    fn dma8_int1_fiq_integration_mask_pending_and_coexistence() {
        // CR-R3-06: DMA8 -> INT1 pending -> INT0 bit31 summary -> FIQ,
        // through mask set/clear and pending clear, coexisting with an
        // INT0 source.
        use replay3do_clio::{
            INT0_SECONDARY, INT_CDROM, REG_INT0_CLEAR, REG_INT0_MASK, REG_INT0_PENDING,
            REG_INT1_CLEAR, REG_INT1_MASK, REG_INT1_MASK_CLEAR, REG_INT1_PENDING,
        };
        let mut b = bus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 4);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_ne!(
            b.clio.peek_raw(REG_INT1_PENDING) & Clio::INT1_DMA8,
            0,
            "INT1 pending raised"
        );
        assert!(!b.clio.fiq_line(), "masked INT1 must not raise FIQ yet");
        b.clio.poke(REG_INT1_MASK, Clio::INT1_DMA8);
        assert_ne!(
            b.clio.peek(REG_INT0_PENDING) & INT0_SECONDARY,
            0,
            "INT0 bit31 summary"
        );
        assert!(b.clio.fiq_line(), "enabled DMA8 INT1 raises FIQ");
        b.clio.poke(REG_INT1_MASK_CLEAR, Clio::INT1_DMA8);
        assert!(!b.clio.fiq_line(), "mask clear drops FIQ");
        assert_ne!(
            b.clio.peek_raw(REG_INT1_PENDING) & Clio::INT1_DMA8,
            0,
            "pending survives mask clear"
        );
        b.clio.poke(REG_INT1_MASK, Clio::INT1_DMA8);
        assert!(b.clio.fiq_line());
        // Coexistence: FIQ stays after INT1 pending is cleared.
        b.clio.raise_interrupt(INT_CDROM);
        b.clio.poke(REG_INT0_MASK, INT_CDROM);
        b.clio.poke(REG_INT1_CLEAR, Clio::INT1_DMA8);
        assert_eq!(
            b.clio.peek_raw(REG_INT1_PENDING) & Clio::INT1_DMA8,
            0,
            "INT1 pending cleared"
        );
        assert!(b.clio.fiq_line(), "INT0 CDROM source keeps FIQ");
        b.clio.poke(REG_INT0_CLEAR, INT_CDROM);
        assert!(!b.clio.fiq_line(), "all sources cleared");
    }

    #[test]
    fn step_event_write_captures_pre_write_ram_old_value() {
        // Trace old_value (R3 Worker A remainder): RAM writes capture the
        // pre-write bytes; MMIO writes capture None without any MMIO read.
        let mut b = bus();
        b.enable_step_events(16);
        b.ram[0x1000..0x1004].copy_from_slice(&0xDEAD_BEEFu32.to_be_bytes());
        b.write32(0x1000, 0x0102_0304);
        b.write8(0x1001, 0xFF);
        let events = b.take_step_events();
        let writes: Vec<(u32, u32, Option<u32>)> = events
            .iter()
            .filter_map(|e| match e {
                BusEvent::Access {
                    op: 1,
                    address,
                    value,
                    old_value,
                    ..
                } => Some((*address, *value, *old_value)),
                _ => None,
            })
            .collect();
        assert_eq!(writes[0], (0x1000, 0x01020304, Some(0xDEADBEEF)));
        assert_eq!(writes[1], (0x1001, 0xFF, Some(0x02)), "sub-word old byte");
        // Unaligned write32: capture uses the aligned word start (review R4-01).
        b.ram[0x2000..0x2004].copy_from_slice(&0xCAFEBABEu32.to_be_bytes());
        b.write32(0x2002, 0x11223344);
        let events = b.take_step_events();
        let w = events.iter().find_map(|e| match e {
            BusEvent::Access {
                op: 1,
                address,
                old_value,
                ..
            } if *address == 0x2002 => Some(*old_value),
            _ => None,
        });
        assert_eq!(
            w,
            Some(Some(0xCAFEBABE)),
            "aligned capture for unaligned write32"
        );
        // MMIO write: no capture, target register still gets the value.
        b.clio.poke(replay3do_clio::REG_INT1_MASK, 0);
        b.write32(MADAM_BASE + replay3do_madam::REG_MCTL, 0);
        let events = b.take_step_events();
        let mmio = events.iter().find_map(|e| match e {
            BusEvent::Access {
                op: 1,
                address,
                old_value,
                ..
            } if *address == MADAM_BASE + replay3do_madam::REG_MCTL => Some(*old_value),
            _ => None,
        });
        assert_eq!(mmio, Some(None), "MMIO old_value must be None");
        // Disabled tracing captures nothing.
        b.enable_step_events(0);
        b.write32(0x1000, 0);
        assert!(b.take_step_events().is_empty());
    }

    #[test]
    fn direct_write_watch_overlap_is_one_event_per_range_not_per_byte() {
        // CR-R4-07: DMA8 and XBUS DMA write RAM directly. With narrow
        // monitors (e.g. spin word 0x360cc, item table 0x26bc0), a large
        // transfer overlapping one range produces one observation, not one
        // event per byte, and disjoint ranges produce none.
        let mut b = bus();
        b.enable_step_events(16);
        b.enable_direct_write_watches(&[(0x26bc0, 0x26bff), (0x360c0, 0x360cf)]);
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x26b00);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 0xF5CC);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        let directs: Vec<(&'static str, u32, u32)> = b
            .take_step_events()
            .into_iter()
            .filter_map(|e| match e {
                BusEvent::DirectWrite {
                    source,
                    address,
                    length,
                } => Some((source, address, length)),
                _ => None,
            })
            .collect();
        assert_eq!(directs.len(), 2, "one per overlapping watch range");
        assert_eq!(directs[0], ("dma8", 0x26bc0, 0x40));
        assert_eq!(directs[1], ("dma8", 0x360c0, 0x10));
        assert_eq!(b.stats.dma8_transfers, 1);

        // A disjoint monitored range emits no DirectWrite events.
        b.enable_direct_write_watches(&[(0x1000, 0x1003)]);
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x26b00);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 0x10);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert!(!b
            .take_step_events()
            .iter()
            .any(|e| matches!(e, BusEvent::DirectWrite { .. })));
    }

    #[test]
    fn xbus_dma_direct_write_reports_transferred_overlap() {
        let (mut b, _dir, _image) = iso_bus();
        b.enable_step_events(16);
        b.enable_direct_write_watches(&[(0x26bc0, 0x26bc3)]);
        request_one_sector(&mut b);
        b.madam.poke(MADAM_DMA_ADDRESS, 0x26bb8);
        b.madam.poke(MADAM_DMA_LENGTH, 8);
        b.write32(CLIO_BASE + 0x304, CLIO_XBUS_DMA_ENABLE | 0x4000_0000);
        let events = b.take_step_events();
        let dma = events.iter().find_map(|e| match e {
            BusEvent::DirectWrite {
                source,
                address,
                length,
            } if *source == "xbus_dma" => Some((*address, *length)),
            _ => None,
        });
        assert_eq!(dma, Some((0x26bc0, 4)));
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, BusEvent::DirectWrite { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn rom_sub_word_reads_after_overlay() {
        let mut b = bus();
        b.rom[0..4].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        b.rom_overlay = false;
        assert_eq!(b.read8(0x0300_0000), 0x11);
        assert_eq!(b.read8(0x0300_0001), 0x22);
        assert_eq!(b.read16(0x0300_0002), 0x3344);
    }

    #[test]
    fn rom_word_at_the_end_of_a_bank_does_not_panic() {
        let mut b = bus();
        b.clio.regs[(0x84 / 4) as usize] |= 0x04; // select ROM bank 1
        let _ = b.peek8(0x030F_FFFF);
        let _ = b.read32(0x030F_FFFF);
    }

    #[test]
    fn xbus_dma_transfers_fifo_to_ram_and_completes() {
        let (mut b, _dir, image) = iso_bus();
        request_one_sector(&mut b);
        b.madam.poke(MADAM_DMA_ADDRESS, 0x1000);
        b.madam.poke(MADAM_DMA_LENGTH, 8); // byte count - 4: three words
        b.write32(CLIO_BASE + 0x304, CLIO_XBUS_DMA_ENABLE | 0x4000_0000);

        assert_eq!(
            &b.ram[0x1000..0x100C],
            &image[..12],
            "FIFO bytes land in order"
        );
        assert_eq!(
            b.madam.peek(MADAM_DMA_LENGTH),
            DMA_LENGTH_DONE,
            "length register is updated"
        );
        assert_eq!(
            b.clio.regs[(0x400 / 4) as usize] & CLIO_XBUS_DMA_DONE,
            CLIO_XBUS_DMA_DONE,
            "completion bit is set"
        );
        assert_ne!(
            b.clio.regs[(0x40 / 4) as usize] & CLIO_FIQ_XBUS_DMA,
            0,
            "completion raises the XBUS FIQ"
        );
        assert_eq!(
            b.clio.regs[(0x304 / 4) as usize] & CLIO_XBUS_DMA_ENABLE,
            0,
            "XBUS enable is acknowledged"
        );
        assert_eq!(
            b.clio.regs[(0x304 / 4) as usize] & 0x4000_0000,
            0x4000_0000,
            "other DMA enable bits are preserved"
        );
        assert_eq!(b.cdrom.queued_bytes(), 2048 - 12, "FIFO is consumed");
        assert_eq!(b.stats.xbus_dmas, 1);
    }

    #[test]
    fn xbus_dma_stops_at_the_end_of_ram() {
        let (mut b, _dir, image) = iso_bus();
        request_one_sector(&mut b);
        b.madam.poke(MADAM_DMA_ADDRESS, (RAM_SIZE - 8) as u32);
        b.madam.poke(MADAM_DMA_LENGTH, 0x100); // 65 words requested
        b.xbus_dma();

        assert_eq!(&b.ram[RAM_SIZE - 8..], &image[..8], "only two words fit");
        assert_eq!(
            b.cdrom.queued_bytes(),
            2048 - 8,
            "only those words are popped"
        );
        assert_eq!(
            b.madam.peek(MADAM_DMA_LENGTH),
            0x100 - 8,
            "the remaining count is kept, not the completion sentinel"
        );
        assert_eq!(b.stats.xbus_dma_underruns, 0, "the FIFO did not run dry");
        assert_eq!(
            b.clio.regs[(0x400 / 4) as usize] & CLIO_XBUS_DMA_DONE,
            CLIO_XBUS_DMA_DONE
        );
    }

    #[test]
    fn xbus_dma_with_an_out_of_range_target_reads_nothing() {
        let (mut b, _dir, image) = iso_bus();
        request_one_sector(&mut b);
        b.madam.poke(MADAM_DMA_ADDRESS, RAM_SIZE as u32);
        b.madam.poke(MADAM_DMA_LENGTH, 0x7FFF_FFFF);
        b.xbus_dma();

        assert_eq!(
            b.madam.peek(MADAM_DMA_LENGTH),
            0x7FFF_FFFF,
            "nothing was transferred, so the request is not complete"
        );
        assert_eq!(
            b.clio.regs[(0x400 / 4) as usize] & CLIO_XBUS_DMA_DONE,
            CLIO_XBUS_DMA_DONE
        );
        // The sector is still queued: the first data byte is the first byte.
        assert_eq!(b.read8(CLIO_BASE + 0x5C0), image[0] as u32);
    }

    #[test]
    fn xbus_dma_invalid_negative_length_does_not_claim_completion() {
        let (mut b, _dir, image) = iso_bus();
        request_one_sector(&mut b);
        b.madam.poke(MADAM_DMA_ADDRESS, 0x1000);
        // -8 is below the canonical zero-word encoding (-4), so it is invalid.
        b.madam.poke(MADAM_DMA_LENGTH, 0xFFFF_FFF8);
        b.xbus_dma();
        assert_eq!(
            b.madam.peek(MADAM_DMA_LENGTH),
            0xFFFF_FFF8,
            "an invalid length is left untouched"
        );
        assert_eq!(
            b.clio.regs[(0x400 / 4) as usize] & CLIO_XBUS_DMA_DONE,
            CLIO_XBUS_DMA_DONE
        );
        // Nothing was consumed: the sector is still queued for the guest.
        assert_eq!(b.read8(CLIO_BASE + 0x5C0), image[0] as u32);
    }

    #[test]
    fn xbus_dma_with_no_words_still_completes() {
        let mut b = bus();
        for byte in &mut b.ram[0x1000..0x1010] {
            *byte = 0xAA;
        }
        b.madam.poke(MADAM_DMA_ADDRESS, 0x1000);
        b.madam.poke(MADAM_DMA_LENGTH, 0xFFFF_FFFC); // -4: zero words
        b.xbus_dma();

        assert!(
            b.ram[0x1000..0x1010].iter().all(|&x| x == 0xAA),
            "no writes"
        );
        assert_eq!(b.cdrom.queued_bytes(), 0);
        assert_eq!(b.madam.peek(MADAM_DMA_LENGTH), DMA_LENGTH_DONE);
        assert_eq!(
            b.clio.regs[(0x400 / 4) as usize] & CLIO_XBUS_DMA_DONE,
            CLIO_XBUS_DMA_DONE
        );
        assert_ne!(b.clio.regs[(0x40 / 4) as usize] & CLIO_FIQ_XBUS_DMA, 0);
    }

    #[test]
    fn xbus_dma_enable_write_ors_with_other_channels() {
        let (mut b, _dir, image) = iso_bus();
        request_one_sector(&mut b);
        // Two words, with another DMA channel enabled first: no XBUS
        // transfer happens until the XBUS bit is written.
        b.madam.poke(MADAM_DMA_ADDRESS, 0x1000);
        b.madam.poke(MADAM_DMA_LENGTH, 4);
        b.write32(CLIO_BASE + 0x304, 0x4000_0000);
        assert_eq!(b.clio.regs[(0x304 / 4) as usize], 0x4000_0000);
        assert_eq!(b.stats.xbus_dmas, 0);
        // Enabling XBUS ORs into the register and runs the transfer.
        b.write32(CLIO_BASE + 0x304, CLIO_XBUS_DMA_ENABLE);
        assert_eq!(
            b.clio.regs[(0x304 / 4) as usize],
            0x4000_0000,
            "the XBUS bit is acknowledged, the other channel stays enabled"
        );
        assert_eq!(&b.ram[0x1000..0x1008], &image[..8]);
        assert_eq!(b.stats.xbus_dmas, 1);
    }

    #[test]
    fn xbus_dma_clear_register_disables_channels() {
        let mut b = bus();
        b.write32(CLIO_BASE + 0x304, 0x4000_0000);
        b.write32(CLIO_BASE + 0x308, 0x4000_0000);
        assert_eq!(b.clio.regs[(0x304 / 4) as usize], 0);
    }

    #[test]
    fn madam_id_and_msysbits_writes_are_ignored() {
        let mut b = bus();
        let id = b.read32(MADAM_BASE);
        let msys = b.read32(MADAM_BASE + 4);
        b.write32(MADAM_BASE, 0x41); // debug character sink in the OS
        b.write32(MADAM_BASE + 4, 0x99);
        b.write8(MADAM_BASE + 3, 0x7F);
        assert_eq!(b.read32(MADAM_BASE), id, "ID is read-only");
        assert_eq!(b.read32(MADAM_BASE + 4), msys, "MSYSBITS is read-only");
        // The ID write is the in-disc OS kernel debug character sink; the
        // sub-word write contributes its lane byte (0x7F).
        assert_eq!(b.diag_out, vec![0x41, 0x7F]);
    }

    #[test]
    fn clio_sub_word_read_matches_word_read() {
        let mut b = bus();
        b.clio.poke(replay3do_clio::REG_INT0_MASK, 0x4);
        b.clio.poke(replay3do_clio::REG_INT0_PENDING, 0x4);
        let pending = replay3do_clio::REG_INT0_PENDING;
        let word = b.read32(CLIO_BASE + pending);
        assert_eq!(b.read16(CLIO_BASE + pending + 2), word & 0xFFFF);
        assert_eq!(b.read8(CLIO_BASE + pending + 3), word & 0xFF);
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

    // ---- CR-R4-01/02/03: pbus data path and DMA8 contract ----

    #[test]
    fn dma8_delivers_real_pbus_packet_and_pads_idle_tail() {
        use crate::input::{PAD_A, PAD_B, PAD_DOWN, PAD_START};
        let mut b = bus();
        b.input.set_buttons(0, PAD_DOWN | PAD_A | PAD_B | PAD_START);
        assert_eq!(
            Vec::from(b.input.pbus_fifo.clone()),
            vec![0x91, 0xA0, 0xFF, 0xFF]
        );
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0x0FF0);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN | replay3do_madam::MCTL_VSCTXEN,
        );
        assert_eq!(
            &b.ram[0x1000..0x100C],
            &[
                0xFF, 0xFF, 0xFF, 0xFF, // sludge word
                0x91, 0xA0, 0xFF, 0xFF, // joypad packet + end-of-chain bytes
                0xFF, 0xFF, 0xFF, 0xFF, // idle-line fill once the FIFO runs dry
            ]
        );
        assert_eq!(b.input.pbus_len(), 0, "the FIFO was consumed");
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_DEST), 0x100C);
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_PROGRESS), 0x0FFC);
        assert_eq!(
            b.madam.peek(replay3do_madam::REG_DMA8_LEN),
            replay3do_madam::DMA8_IDLE_LEN
        );
        assert_eq!(b.stats.dma8_transfers, 1);
    }

    #[test]
    fn dma8_two_connected_pads_fill_two_packet_words() {
        use crate::input::{PAD_A, PAD_B};
        let mut b = bus();
        b.input.set_buttons(0, PAD_A);
        b.input.set_buttons(1, PAD_B);
        assert_eq!(b.input.pbus_len(), 8);
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(
            &b.ram[0x1000..0x100C],
            &[
                0xFF, 0xFF, 0xFF, 0xFF, // sludge
                0x81, 0x00, 0x80, 0x80, // port 0 and port 1 packets
                0xFF, 0xFF, 0xFF, 0xFF, // end-of-chain word
            ]
        );
        assert_eq!(b.input.pbus_len(), 0);
    }

    #[test]
    fn dma8_bus_reset_rebuilds_idle_pbus_packet_and_empty_fifo_fills_idle() {
        use crate::input::PAD_A;
        let mut b = bus();
        b.input.set_buttons(0, PAD_A);
        b.input.set_buttons(1, PAD_A);
        assert_eq!(
            Vec::from(b.input.pbus_fifo.clone()),
            vec![0x81, 0x00, 0x81, 0x00, 0xFF, 0xFF, 0xFF, 0xFF]
        );
        b.reset();
        assert_eq!(b.input.ports[0].buttons, 0);
        assert_eq!(b.input.ports[1].buttons, 0);
        assert_eq!(
            Vec::from(b.input.pbus_fifo.clone()),
            vec![0x80, 0x00, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF],
            "reset clears pressed buttons on both ports and rebuilds idle packets"
        );
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(
            &b.ram[0x1000..0x100C],
            &[0xFF, 0xFF, 0xFF, 0xFF, 0x80, 0x00, 0x80, 0x00, 0xFF, 0xFF, 0xFF, 0xFF,]
        );
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_DEST), 0x100C);
        // With no connected port the FIFO is empty and the whole transfer
        // comes from the 0xFF idle-line fill.
        b.input.reset_pbus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x2000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(&b.ram[0x2000..0x200C], &[0xFFu8; 12]);
    }

    #[test]
    fn dma8_pbus_fifo_drains_across_transfers_and_refills() {
        use crate::input::PAD_A;
        let mut b = bus();
        b.input.set_buttons(0, PAD_A);
        for (dest, len, expect_packet) in [(0x1000u32, 8u32, true), (0x2000, 8, false)] {
            b.madam.poke(replay3do_madam::REG_DMA8_DEST, dest);
            b.madam.poke(replay3do_madam::REG_DMA8_LEN, len);
            b.write32(
                MADAM_BASE + replay3do_madam::REG_MCTL,
                replay3do_madam::MCTL_PLAYXEN,
            );
            if expect_packet {
                assert_eq!(
                    &b.ram[dest as usize + 4..dest as usize + 8],
                    &[0x81, 0x00, 0xFF, 0xFF]
                );
            } else {
                assert_eq!(&b.ram[dest as usize..dest as usize + 12], &[0xFFu8; 12]);
            }
        }
        b.input.refresh_pbus();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x3000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(&b.ram[0x3004..0x3008], &[0x81, 0x00, 0xFF, 0xFF]);
    }

    #[test]
    fn dma8_pbus_data_at_ram_boundary_advances_regs_by_requested_transfer() {
        use crate::input::PAD_A;
        let mut b = bus();
        b.input.set_buttons(0, PAD_A);
        let dest = (RAM_SIZE - 8) as u32;
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, dest);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 8);
        b.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0x100);
        b.ram[RAM_SIZE - 12..].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        // Only the eight in-RAM bytes are written (carrying the sludge word
        // and real pbus data), while DEST/PROGRESS advance by the full
        // requested 12 bytes.
        assert_eq!(b.ram[RAM_SIZE - 12..RAM_SIZE - 8], [0xAA; 4]);
        assert_eq!(
            b.ram[RAM_SIZE - 8..],
            [0xFF, 0xFF, 0xFF, 0xFF, 0x81, 0x00, 0xFF, 0xFF]
        );
        assert_eq!(
            b.madam.peek(replay3do_madam::REG_DMA8_DEST),
            ((dest as u64 + 12) & 0x00FF_FFFF) as u32
        );
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_PROGRESS), 0x10C);
        assert_ne!(
            b.clio.peek_raw(replay3do_clio::REG_INT1_PENDING) & Clio::INT1_DMA8,
            0
        );
        assert_eq!(b.stats.dma8_transfers, 1);

        // The current model consumes pbus bytes even when the whole RAM target
        // is out of range; do not mistake this modeled behavior for confirmed
        // hardware FIFO semantics.
        let mut out = bus();
        out.input.set_buttons(0, PAD_A);
        out.madam
            .poke(replay3do_madam::REG_DMA8_DEST, (RAM_SIZE + 0x100) as u32);
        out.madam.poke(replay3do_madam::REG_DMA8_LEN, 4);
        out.ram[RAM_SIZE - 4..].fill(0xAA);
        out.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(out.input.pbus_len(), 0);
        assert_eq!(out.ram[RAM_SIZE - 4..], [0xAA; 4]);
    }

    #[test]
    fn dma8_unaligned_dest_places_pbus_bytes_after_sludge() {
        use crate::input::PAD_A;
        let mut b = bus();
        b.input.set_buttons(0, PAD_A);
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1002);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 4);
        b.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0x100);
        b.ram[0x1000..0x1010].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(b.ram[0x1001], 0xAA);
        assert_eq!(
            b.ram[0x1002..0x100A],
            [0xFF, 0xFF, 0xFF, 0xFF, 0x81, 0x00, 0xFF, 0xFF]
        );
        assert_eq!(b.ram[0x100A], 0xAA);
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_DEST), 0x100A);
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_PROGRESS), 0x108);
    }

    #[test]
    fn dma8_negative_length_does_not_consume_pbus_or_write_ram() {
        use crate::input::PAD_A;
        let mut b = bus();
        b.input.set_buttons(0, PAD_A);
        let packet: Vec<u8> = b.input.pbus_fifo.iter().copied().collect();
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(
            replay3do_madam::REG_DMA8_LEN,
            replay3do_madam::DMA8_IDLE_LEN,
        );
        b.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0x40);
        b.ram[0x1000..0x1010].fill(0xAA);
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN,
        );
        assert_eq!(b.ram[0x1000..0x1010], [0xAA; 16]);
        assert_eq!(Vec::from(b.input.pbus_fifo.clone()), packet);
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_DEST), 0x1000);
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_PROGRESS), 0x40);
        assert_ne!(
            b.clio.peek_raw(replay3do_clio::REG_INT1_PENDING) & Clio::INT1_DMA8,
            0
        );
    }

    #[test]
    fn dma8_playxen_completion_is_synchronous_and_clio_observable() {
        use crate::input::PAD_A;
        use replay3do_clio::{INT0_SECONDARY, REG_INT0_PENDING, REG_INT1_CLEAR, REG_INT1_MASK};
        let mut b = bus();
        b.input.set_buttons(0, PAD_A);
        b.clio.poke(REG_INT1_CLEAR, !0);
        b.madam.poke(replay3do_madam::REG_DMA8_DEST, 0x1000);
        b.madam.poke(replay3do_madam::REG_DMA8_LEN, 4);
        b.madam.poke(replay3do_madam::REG_DMA8_PROGRESS, 0);
        // One MCTL write arms and completes the transfer before the next
        // instruction: PLAYXEN is clear, INT1 is pending, other MCTL bits stay.
        b.write32(
            MADAM_BASE + replay3do_madam::REG_MCTL,
            replay3do_madam::MCTL_PLAYXEN | replay3do_madam::MCTL_VSCTXEN,
        );
        assert_eq!(
            b.madam.peek(replay3do_madam::REG_MCTL),
            replay3do_madam::MCTL_VSCTXEN
        );
        assert_eq!(
            b.madam.peek(replay3do_madam::REG_DMA8_LEN),
            replay3do_madam::DMA8_IDLE_LEN
        );
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_DEST), 0x1008);
        assert_eq!(b.madam.peek(replay3do_madam::REG_DMA8_PROGRESS), 8);
        assert_ne!(
            b.clio.peek_raw(replay3do_clio::REG_INT1_PENDING) & Clio::INT1_DMA8,
            0
        );
        b.clio.poke(REG_INT1_MASK, Clio::INT1_DMA8);
        assert_ne!(b.clio.peek(REG_INT0_PENDING) & INT0_SECONDARY, 0);
        assert!(b.clio.fiq_line());
        // Writing MCTL without PLAYXEN does not start another transfer.
        b.write32(MADAM_BASE + replay3do_madam::REG_MCTL, 0);
        assert_eq!(b.stats.dma8_transfers, 1);
    }

    #[test]
    fn direct_128k_rom_zero_fills_tail_and_anvil_matches_base() {
        let data: Vec<u8> = (0..128 * 1024)
            .map(|i| (i as u8).wrapping_mul(37).wrapping_add(13))
            .collect();
        let bios = BiosImage {
            data: data.clone(),
            source: BiosSource::UserProvided,
            path: None,
            size: data.len(),
            crc32: crc32fast::hash(&data),
        };
        let mut b = DeviceBus::new(
            bios,
            MediaManager::new(replay3do_media::SwapPolicy::AutoReset),
            Nvram::new(),
        );
        // Backing ROM contains the 128 KiB payload at offset 0.
        assert_eq!(&b.rom[..data.len()], &data[..]);
        // First reset-overlay word reads payload bytes in BE order.
        assert!(b.rom_overlay);
        let word = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        assert_eq!(b.read32(0), word);
        // 128 KiB..1 MiB tail is zero-filled, not mirror-wrapped.
        assert!(b.rom[128 * 1024..1024 * 1024].iter().all(|&x| x == 0));
        // Guest-visible read at the first tail offset is zero, not a mirror.
        assert_eq!(b.read32(ROM_BASE + 128 * 1024), 0);
        // ANVIL alias returns the same base ROM contents.
        assert_eq!(b.read32(ANVIL_ROM_BASE), b.read32(ROM_BASE));
        assert_eq!(b.read32(ROM_BASE), word);
    }

    #[test]
    fn existing_1mib_rom_path_unchanged() {
        let data = vec![0xCDu8; 1024 * 1024];
        let bios = BiosImage {
            data: data.clone(),
            source: BiosSource::UserProvided,
            path: None,
            size: data.len(),
            crc32: crc32fast::hash(&data),
        };
        let mut b = DeviceBus::new(
            bios,
            MediaManager::new(replay3do_media::SwapPolicy::AutoReset),
            Nvram::new(),
        );
        assert_eq!(&b.rom[..data.len()], &data[..]);
        let word = u32::from_be_bytes([0xCD, 0xCD, 0xCD, 0xCD]);
        assert!(b.rom_overlay);
        assert_eq!(b.read32(0), word);
        assert_eq!(b.read32(ANVIL_ROM_BASE), b.read32(ROM_BASE));
    }
}
