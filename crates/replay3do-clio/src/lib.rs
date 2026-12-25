//! CLIO (peripheral/system controller) initial implementation.
//!
//! Implemented:
//! * the 64 KiB CLIO register window,
//! * two interrupt pending/mask pairs combined into the FIQ line (the CLIO
//!   has no separate IRQ output), including the CD-ROM/XBUS and XBUS-DMA
//!   sources in the primary pair,
//! * eight down-counters with reload, cascade and interrupt generation, and
//!   the reference's OR/clear write semantics for their control registers,
//! * the DSP window (data/instruction memory, semaphore, start/stop, reset),
//! * a system reset request event consumed by the machine.
//!
//! The timer scan period follows the reference clock model: 16 slots of four
//! M25M ticks plus a gap of four plus the programmable slack (0x220). At the
//! 12.5 MHz ARM clock that is `(68 + slack) / 2` cycles per scan; the period
//! is kept in 16.16 fixed point so odd slack values do not lose a half cycle.
//!
//! Not implemented (known issue): the CD-ROM/XBUS SCSI engine (handled by the
//! core) and serial port timing.

use replay3do_dsp::Dsp;
use serde::{Deserialize, Serialize};

/// CLIO register window size.
pub const CLIO_WINDOW: u32 = 0x10000;
/// Number of 32-bit registers in the window.
pub const CLIO_REG_COUNT: usize = 0x4000;
/// Number of hardware timers (two banks of eight).
pub const TIMER_COUNT: usize = 16;

pub const REG_INT0_PENDING: u32 = 0x40;
pub const REG_INT0_CLEAR: u32 = 0x44;
pub const REG_INT0_MASK: u32 = 0x48;
pub const REG_INT0_MASK_CLEAR: u32 = 0x4C;
pub const REG_INT1_PENDING: u32 = 0x60;
pub const REG_INT1_CLEAR: u32 = 0x64;
pub const REG_INT1_MASK: u32 = 0x68;
pub const REG_INT1_MASK_CLEAR: u32 = 0x6C;
pub const REG_CSTAT: u32 = 0x28;
pub const REG_WDOG: u32 = 0x2C;
pub const REG_VINT0: u32 = 0x08;
pub const REG_VINT1: u32 = 0x0C;
pub const REG_HCNT: u32 = 0x30;
pub const REG_VCNT: u32 = 0x34;
pub const REG_ROM_SELECT: u32 = 0x84;
pub const REG_TIMER_BASE: u32 = 0x100;
pub const REG_TIMER_END: u32 = 0x17C;
/// Timer control nibbles for timers 0-7 (0x200) and 8-15 (0x208).
/// Writes to these registers OR the nibble bits in; the matching 0x204/0x20C
/// registers clear them instead.
pub const REG_TIMER_CONTROL0: u32 = 0x200;
pub const REG_TIMER_CONTROL0_CLEAR: u32 = 0x204;
pub const REG_TIMER_CONTROL1: u32 = 0x208;
pub const REG_TIMER_CONTROL1_CLEAR: u32 = 0x20C;
/// Clock-timer slack written by the OS (the timer scan gap).
pub const REG_TIMER_DELAY: u32 = 0x220;
/// Only the low ten bits of the slack register are implemented.
pub const TIMER_DELAY_MASK: u32 = 0x3FF;
/// Power-on value of the clock-timer delay (observed on the reference).
pub const TIMER_DELAY_INIT: u32 = 64;
/// M25M master clock ticks per timer slot.
pub const TIMER_SLOT_TICKS: u32 = 4;
/// Timer slots scanned per pass.
pub const TIMER_SLOT_COUNT: u32 = 16;
/// M25M master clock in Hz (the ARM60 runs at half of it).
pub const M25M_HZ: u64 = 25_000_000;
/// ARM60 clock in Hz.
pub const ARM_CLOCK_HZ: u64 = 12_500_000;
/// Timer control nibble bits (reference `opera_clio.c`).
pub const TIMER_CONTROL_DECREMENT: u32 = 0x1;
pub const TIMER_CONTROL_RELOAD: u32 = 0x2;
pub const TIMER_CONTROL_CASCADE: u32 = 0x4;
/// DMA enable register (ORs on write; XBUS bit 0x00100000).
pub const REG_DMA_ENABLE: u32 = 0x304;
/// DMA disable/clear register (clears the bits written).
pub const REG_DMA_CLEAR: u32 = 0x308;
/// XBUS status/direction register. [`XBUS_DMA_DONE`] is the DMA completion
/// flag: the DMA path clears it when a transfer starts and sets it when the
/// transfer finishes.
pub const REG_XBUS_STATUS: u32 = 0x400;
/// XBUS DMA mode register. The reference tests [`XBUS_DMA_MODE_SELECT`]
/// before choosing the DMA path; it is a plain guest-writable register and is
/// not an acknowledge for the done flag.
pub const REG_XBUS_DMA_MODE: u32 = 0x404;
/// XBUS DMA completion flag in [`REG_XBUS_STATUS`].
pub const XBUS_DMA_DONE: u32 = 0x80;
/// A write to [`REG_XBUS_STATUS`] with this bit set is ignored (reference
/// `opera_clio.c`, address 0x400).
pub const XBUS_STATUS_WRITE_IGNORE: u32 = 0x800;
/// DMA mode select bit in [`REG_XBUS_DMA_MODE`].
pub const XBUS_DMA_MODE_SELECT: u32 = 0x200;
pub const REG_DSP_SEMAPHORE: u32 = 0x17D0;
pub const REG_DSP_RESET: u32 = 0x17E8;
pub const REG_DSP_NOISE: u32 = 0x17F0;
pub const REG_DSP_START_STOP: u32 = 0x17FC;

// CSTAT (0x28) register definitions.
//
// The bit values below are hardware register definitions (bit positions),
// not derived logic. The CLIO documentation does not publish the full field
// map, so the write rules are the observed register behaviour recorded in
// this crate's notes:
// * PON, ROLLOVER and DIPIR_RESET are status bits with write-0-to-clear
//   behaviour: a written 0 clears the bit, a written 1 leaves it unchanged.
// * The watchdog field is hardware-owned: a guest write does not change it.
// * RESET_SOFT and RESET_CLEAR_DIPIR are command bits and are not stored.
//   RESET_SOFT alone requests a soft reset; together with RESET_CLEAR_DIPIR
//   it requests a DIPIR reset and latches DIPIR_RESET.
// * Every other bit is plain read/write.
//
// PON is the power-on status: it is initialised to 1 and kept across a soft
// reset here. Whether the hardware keeps it is unconfirmed.
//
// The write handler is a field-by-field restatement of these rules: the
// composition is re-derived from them, while the rules themselves are
// observed register behaviour. This is not a claim of clean-room
// independence from any reference.
/// CSTAT command bit: request a soft reset.
pub const RESET_SOFT: u32 = 0x10;
/// CSTAT command bit: with [`RESET_SOFT`], request a DIPIR reset.
pub const RESET_CLEAR_DIPIR: u32 = 0x20;
/// CSTAT bit 0: power-on status (write-0-to-clear).
pub const CSTAT_PON: u32 = 0x01;
/// CSTAT bit 1: display rollover status (write-0-to-clear).
pub const CSTAT_ROLLOVER: u32 = 0x02;
/// CSTAT watchdog field, bits 2-3 (hardware-owned).
pub const CSTAT_WDOG_MASK: u32 = 0x0C;
/// CSTAT bit 6: DIPIR reset status (write-0-to-clear; latched by a combined
/// [`RESET_SOFT`] + [`RESET_CLEAR_DIPIR`] request).
pub const CSTAT_DIPIR_RESET: u32 = 0x40;
/// Status bits that a written 0 clears and a written 1 keeps.
pub const CSTAT_CLEAR_ON_ZERO_MASK: u32 = CSTAT_PON | CSTAT_ROLLOVER | CSTAT_DIPIR_RESET;
/// Every CSTAT bit with a rule other than plain read/write.
pub const CSTAT_FIELD_MASK: u32 =
    CSTAT_CLEAR_ON_ZERO_MASK | CSTAT_WDOG_MASK | RESET_SOFT | RESET_CLEAR_DIPIR;
pub const WDOG_RESTART: u32 = 0x0B;
pub const VINT_MASK: u32 = 0x7FF;
pub const HCNT_MASK: u32 = 0x7FF;
pub const VCNT_MASK: u32 = 0x7FF;
pub const VCNT_FIELD: u32 = 0x800;
/// Vertical display interrupt for VINT0 (raised at line `VINT0`).
pub const INT_VINT0: u32 = 1 << 0;
/// Vertical display interrupt for VINT1 (raised at line `VINT1`).
pub const INT_VINT1: u32 = 1 << 1;
/// CD-ROM/XBUS interrupt in the INT0 (FIQ) pending register.
///
/// The reference xbus CD-ROM plugin reports `XBP_FIQ`, and the CLIO maps that
/// to INT0 bit 2 (`opera_clio_fiq_generate(4, 0)` in opera_xbus.c).
pub const INT_CDROM: u32 = 1 << 2;
/// AudioFIQ source, INT0 bit 11. Raised when the DSP writes its INT register.
pub const INT_AUDIO: u32 = 1 << 11;
/// XBUS DMA completion in the INT0 (FIQ) pending register.
///
/// Matches the reference (`opera_clio_fiq_generate(1 << 29, 0)` after the
/// XBUS DMA executes) and the raise in `DeviceBus::xbus_dma`.
pub const INT_XBUS_DMA: u32 = 1 << 29;
/// Bit 31 of INT0 is a read-only summary of the enabled INT1 sources.
pub const INT0_SECONDARY: u32 = 0x8000_0000;

/// Reset request produced by a register write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClioEvent {
    #[default]
    None,
    SoftReset,
    DipirReset,
}

/// CLIO diagnostics.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClioStats {
    pub unhandled_writes: u64,
    pub timer_interrupts: u64,
    pub dsp_data_writes: u64,
    pub dsp_imem_writes: u64,
}

/// CLIO state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Clio {
    pub regs: Vec<u32>,
    /// CPU cycles per scanline (set by the machine).
    pub cycles_per_line: u32,
    /// Scanlines per field (NTSC).
    pub lines_per_field: u16,
    pub line_accum: u32,
    pub vcnt: u16,
    pub hcnt: u32,
    pub dsp: Dsp,
    /// Accumulated ARM cycles towards the next timer scan, in 16.16 fixed
    /// point. Kept as `u32` so the serialized CLIO layout does not change.
    pub timer_scan_accum: u32,
    pub cpu_ticks: u64,
    pub stats: ClioStats,
}

impl Default for Clio {
    fn default() -> Self {
        Self::new()
    }
}

impl Clio {
    pub fn new() -> Self {
        let mut regs = vec![0; CLIO_REG_COUNT];
        // Power-on status and XBUS ready, as observed on the reference.
        regs[(REG_CSTAT / 4) as usize] = CSTAT_PON;
        regs[(REG_XBUS_STATUS / 4) as usize] = XBUS_DMA_DONE;
        // Clock-timer delay: the reference initialises 0x220 to 64 and the
        // boot driver reads it back into its timing block (0x26CC).
        regs[(REG_TIMER_DELAY / 4) as usize] = TIMER_DELAY_INIT;
        Self {
            regs,
            cycles_per_line: 795,
            lines_per_field: 262,
            line_accum: 0,
            vcnt: 0,
            hcnt: 0,
            dsp: Dsp::new(),
            timer_scan_accum: 0,
            cpu_ticks: 0,
            stats: ClioStats::default(),
        }
    }

    /// Check the invariants a decoded save state must satisfy.
    ///
    /// `tick` normalises `hcnt` by subtracting `cycles_per_line` in a loop:
    /// a crafted `hcnt` far above a small period would spin billions of
    /// times before returning. After a normal tick both counters are always
    /// inside their period, so out-of-range values are rejected.
    pub fn validate_state(&self) -> Result<(), String> {
        if self.regs.len() != CLIO_REG_COUNT {
            return Err(format!(
                "regs has {} entries, expected {CLIO_REG_COUNT}",
                self.regs.len()
            ));
        }
        if self.cycles_per_line == 0 {
            return Err("cycles_per_line is zero".into());
        }
        if self.lines_per_field == 0 {
            return Err("lines_per_field is zero".into());
        }
        if self.hcnt >= self.cycles_per_line {
            return Err(format!(
                "hcnt {} is not below cycles_per_line {}",
                self.hcnt, self.cycles_per_line
            ));
        }
        if self.vcnt >= self.lines_per_field {
            return Err(format!(
                "vcnt {} is not below lines_per_field {}",
                self.vcnt, self.lines_per_field
            ));
        }
        self.dsp.validate_state().map_err(|e| format!("dsp: {e}"))?;
        Ok(())
    }

    pub fn reset(&mut self) {
        self.regs.fill(0);
        self.regs[(REG_CSTAT / 4) as usize] = CSTAT_PON;
        self.regs[(REG_XBUS_STATUS / 4) as usize] = XBUS_DMA_DONE;
        self.regs[(REG_TIMER_DELAY / 4) as usize] = TIMER_DELAY_INIT;
        self.line_accum = 0;
        self.vcnt = 0;
        self.hcnt = 0;
        self.dsp.reset();
        self.timer_scan_accum = 0;
        self.cpu_ticks = 0;
    }

    fn reg(&self, offset: u32) -> u32 {
        self.regs[((offset as usize) / 4) % CLIO_REG_COUNT]
    }

    fn set_reg(&mut self, offset: u32, value: u32) {
        self.regs[((offset as usize) / 4) % CLIO_REG_COUNT] = value;
    }

    /// Raw register read without side effects.
    pub fn peek_raw(&self, offset: u32) -> u32 {
        self.reg(offset)
    }

    pub fn peek(&mut self, offset: u32) -> u32 {
        match offset {
            REG_HCNT => return (self.hcnt & HCNT_MASK) as u32,
            REG_VCNT => {
                return (self.vcnt as u32 & VCNT_MASK)
                    | if self.vcnt as u32 >= self.lines_per_field as u32 / 2 {
                        VCNT_FIELD
                    } else {
                        0
                    }
            }
            // INT0 reads expose the raw pending bits plus a summary of the
            // enabled INT1 sources in bit 31 (reference `opera_clio_peek`).
            REG_INT0_PENDING => {
                (self.reg(REG_INT0_PENDING) & !INT0_SECONDARY)
                    | if self.reg(REG_INT1_PENDING) & self.reg(REG_INT1_MASK) != 0 {
                        INT0_SECONDARY
                    } else {
                        0
                    }
            }
            REG_INT0_MASK => self.reg(REG_INT0_MASK) | INT0_SECONDARY,
            REG_INT1_PENDING => self.reg(REG_INT1_PENDING),
            REG_INT1_MASK => self.reg(REG_INT1_MASK),
            // The reference mirrors the clear/mask-clear registers onto the
            // pending/mask registers for reads (`addr_ &= ~4`).
            REG_INT0_CLEAR => self.peek(REG_INT0_PENDING),
            REG_INT0_MASK_CLEAR => self.peek(REG_INT0_MASK),
            REG_INT1_CLEAR => self.peek(REG_INT1_PENDING),
            REG_INT1_MASK_CLEAR => self.peek(REG_INT1_MASK),
            REG_TIMER_CONTROL0_CLEAR => self.reg(REG_TIMER_CONTROL0),
            REG_TIMER_CONTROL1_CLEAR => self.reg(REG_TIMER_CONTROL1),
            // The reference mirrors the DMA clear register onto the enable
            // register for reads (`opera_clio_peek`: 0x308 returns 0x304).
            REG_DMA_CLEAR => self.reg(REG_DMA_ENABLE),
            REG_DSP_SEMAPHORE => self.dsp.arm_semaphore_read(),
            0x3800..=0x3BFF => {
                let addr = ((offset - 0x3800) >> 1) as u16;
                let hi = self.dsp.dmem_read(addr);
                let lo = self.dsp.dmem_read(addr + 1);
                ((hi as u32) << 16) | lo as u32
            }
            0x3C00..=0x3FFF => {
                let addr = ((offset - 0x3C00) >> 1) as u16;
                let hi = self.dsp.imem_read(addr);
                let lo = self.dsp.imem_read(addr + 1);
                ((hi as u32) << 16) | lo as u32
            }
            REG_TIMER_BASE..=REG_TIMER_END => self.reg(offset) & 0xFFFF,
            REG_DSP_NOISE => 0,
            0x3EB => self.dsp.audio_status as u32,
            0x3EC => 0,
            0x3ED => self.dsp.dsp_semaphore,
            0x3EE => self.dsp.int as u32,
            0x3EF => self.dsp.program_count as u32,
            _ => self.reg(offset),
        }
    }

    pub fn poke(&mut self, offset: u32, value: u32) -> ClioEvent {
        match offset {
            REG_INT0_PENDING => {
                let old = self.reg(REG_INT0_PENDING);
                self.set_reg(REG_INT0_PENDING, old | (value & !INT0_SECONDARY));
            }
            REG_INT0_CLEAR => {
                let old = self.reg(REG_INT0_PENDING);
                self.set_reg(REG_INT0_PENDING, old & !value);
            }
            REG_INT0_MASK => {
                let old = self.reg(REG_INT0_MASK);
                self.set_reg(REG_INT0_MASK, old | (value & !INT0_SECONDARY));
            }
            REG_INT0_MASK_CLEAR => {
                let old = self.reg(REG_INT0_MASK);
                self.set_reg(REG_INT0_MASK, old & !value & !INT0_SECONDARY);
            }
            REG_INT1_PENDING => {
                let old = self.reg(REG_INT1_PENDING);
                self.set_reg(REG_INT1_PENDING, old | value);
            }
            REG_INT1_CLEAR => {
                let old = self.reg(REG_INT1_PENDING);
                self.set_reg(REG_INT1_PENDING, old & !value);
            }
            REG_INT1_MASK => {
                let old = self.reg(REG_INT1_MASK);
                self.set_reg(REG_INT1_MASK, old | value);
            }
            REG_INT1_MASK_CLEAR => {
                let old = self.reg(REG_INT1_MASK);
                self.set_reg(REG_INT1_MASK, old & !value);
            }
            0x1800..=0x1FFF => {
                let addr = ((offset - 0x1800) >> 1) as u16;
                self.dsp.dmem_write(addr, (value >> 16) as u16);
                self.dsp.dmem_write(addr + 1, value as u16);
                self.stats.dsp_data_writes += 1;
            }
            0x2000..=0x2FFF => {
                let addr = ((offset - 0x2000) >> 2) as u16;
                self.dsp.dmem_write(addr, value as u16);
                self.stats.dsp_data_writes += 1;
            }
            0x3000..=0x33FF => {
                // The word index is 8 bits wide: the reference masks it with
                // 0xFF (opera_clio.c, 0x3000 case), so the window repeats
                // every 0x200 bytes. Each ARM word writes a hi/lo pair.
                let addr = (((offset - 0x3000) >> 1) as u16) & 0xFF;
                self.dsp.imem_write(addr, (value >> 16) as u16);
                self.dsp.imem_write(addr + 1, value as u16);
                self.stats.dsp_imem_writes += 1;
            }
            0x3400..=0x37FF => {
                // ((0x37FF - 0x3400) >> 2) == 0xFF, so the reference's 0xFF
                // mask is a no-op here: this window selects 256 distinct
                // words, one per ARM word.
                let addr = ((offset - 0x3400) >> 2) as u16;
                self.dsp.imem_write(addr, value as u16);
                self.stats.dsp_imem_writes += 1;
            }
            REG_CSTAT => {
                let old = self.reg(REG_CSTAT);
                let reset_request = value & (RESET_SOFT | RESET_CLEAR_DIPIR);

                // Bits outside the defined fields are plain read/write.
                let mut cstat = value & !CSTAT_FIELD_MASK;

                // PON, ROLLOVER and DIPIR_RESET are write-0-to-clear status
                // bits: a written 0 clears the bit, a written 1 keeps it.
                if value & CSTAT_PON != 0 {
                    cstat |= old & CSTAT_PON;
                }
                if value & CSTAT_ROLLOVER != 0 {
                    cstat |= old & CSTAT_ROLLOVER;
                }
                if value & CSTAT_DIPIR_RESET != 0 {
                    cstat |= old & CSTAT_DIPIR_RESET;
                }

                // The watchdog field is hardware-owned: guest writes leave it.
                cstat |= old & CSTAT_WDOG_MASK;

                // A combined soft-reset and DIPIR-clear request latches the
                // DIPIR reset status bit.
                if reset_request == (RESET_SOFT | RESET_CLEAR_DIPIR) {
                    cstat |= CSTAT_DIPIR_RESET;
                }
                self.set_reg(REG_CSTAT, cstat);

                if reset_request & RESET_SOFT != 0 {
                    return if reset_request & RESET_CLEAR_DIPIR != 0 {
                        ClioEvent::DipirReset
                    } else {
                        ClioEvent::SoftReset
                    };
                }
            }
            REG_WDOG => {
                if value & 0x0F == WDOG_RESTART {
                    self.set_reg(REG_WDOG, WDOG_RESTART);
                }
            }
            REG_TIMER_CONTROL0 => {
                let old = self.reg(REG_TIMER_CONTROL0);
                self.set_reg(REG_TIMER_CONTROL0, old | value);
            }
            REG_TIMER_CONTROL0_CLEAR => {
                let old = self.reg(REG_TIMER_CONTROL0);
                self.set_reg(REG_TIMER_CONTROL0, old & !value);
            }
            REG_TIMER_CONTROL1 => {
                let old = self.reg(REG_TIMER_CONTROL1);
                self.set_reg(REG_TIMER_CONTROL1, old | value);
            }
            REG_TIMER_CONTROL1_CLEAR => {
                let old = self.reg(REG_TIMER_CONTROL1);
                self.set_reg(REG_TIMER_CONTROL1, old & !value);
            }
            REG_TIMER_DELAY => self.set_reg(REG_TIMER_DELAY, value & TIMER_DELAY_MASK),
            REG_DMA_ENABLE => {
                let old = self.reg(REG_DMA_ENABLE);
                self.set_reg(REG_DMA_ENABLE, old | value);
            }
            REG_DMA_CLEAR => {
                let old = self.reg(REG_DMA_ENABLE);
                self.set_reg(REG_DMA_ENABLE, old & !value);
            }
            REG_XBUS_STATUS => {
                // The reference replaces the register on write, so a guest
                // write acknowledges (clears) the done flag. Bit 0x800 locks
                // the write and leaves the register unchanged.
                if value & XBUS_STATUS_WRITE_IGNORE == 0 {
                    self.set_reg(REG_XBUS_STATUS, value);
                }
            }
            REG_VINT0 | REG_VINT1 => self.set_reg(offset, value & VINT_MASK),
            REG_TIMER_BASE..=REG_TIMER_END => self.set_reg(offset, value & 0xFFFF),
            REG_HCNT | REG_VCNT => {
                // Live counters are read-only; ignore writes but keep the
                // last written value for state compatibility.
                self.set_reg(offset, value);
            }
            REG_DSP_SEMAPHORE => self.dsp.arm_semaphore_write(value),
            REG_DSP_RESET => self.dsp.reset(),
            REG_DSP_START_STOP => self.dsp.set_running(value > 0),
            _ => self.set_reg(offset, value),
        }
        ClioEvent::None
    }

    /// Advance timers and the DSP by `ticks` CPU cycles.
    pub fn tick(&mut self, ticks: u32) {
        self.cpu_ticks += ticks as u64;
        self.dsp.tick(ticks);
        if self.dsp.audio_fiq {
            // The DSP asked for audio service. One FIQ per request: the flag
            // is cleared here and set again only by another DSP INT write, so
            // a masked or unacknowledged request cannot flood the line.
            self.dsp.audio_fiq = false;
            self.raise_interrupt(INT_AUDIO);
        }
        // Scanline timing: the display counters the boot ROM polls.
        self.hcnt = self.hcnt.saturating_add(ticks);
        // A zero period cannot advance; the guard keeps a corrupt device
        // state from hanging the emulator (see the save-state validation).
        while self.cycles_per_line != 0 && self.hcnt >= self.cycles_per_line {
            self.hcnt -= self.cycles_per_line;
            self.vcnt = (self.vcnt + 1) % self.lines_per_field.max(1);
            let vint0 = (self.reg(REG_VINT0) & VINT_MASK) as u16;
            let vint1 = (self.reg(REG_VINT1) & VINT_MASK) as u16;
            if self.vcnt == vint0 {
                self.raise_vint(INT_VINT0);
            }
            if self.vcnt == vint1 {
                self.raise_vint(INT_VINT1);
            }
        }
        // The CLIO scans 16 timer slots of 4 M25M ticks each, then waits a
        // gap of 4 + slack M25M ticks (0x220). In 16.16 ARM-cycle fixed point
        // the scan period is ((16 * 4 + 4 + slack) << 16) / 2.
        let scan_period = self.timer_scan_period_fx();
        let mut accum = self.timer_scan_accum as u64 + ((ticks as u64) << 16);
        while accum >= scan_period {
            accum -= scan_period;
            self.timer_scan();
        }
        self.timer_scan_accum = accum as u32;
    }

    /// Timer scan period in 16.16 fixed-point ARM cycles.
    fn timer_scan_period_fx(&self) -> u64 {
        let slack = (self.reg(REG_TIMER_DELAY) & TIMER_DELAY_MASK) as u64;
        let m25m_ticks =
            TIMER_SLOT_TICKS as u64 * TIMER_SLOT_COUNT as u64 + TIMER_SLOT_TICKS as u64 + slack;
        // M25M ticks -> ARM cycles, in 16.16 (the ARM runs at half of M25M).
        let m25m_to_arm_fx = (ARM_CLOCK_HZ << 16) / M25M_HZ;
        (m25m_ticks * m25m_to_arm_fx).max(1)
    }

    /// Control nibble of timer `i`.
    fn timer_control(&self, i: usize) -> u32 {
        let base = if i < 8 {
            REG_TIMER_CONTROL0
        } else {
            REG_TIMER_CONTROL1
        };
        (self.reg(base) >> ((i & 7) * 4)) & 0xF
    }

    fn set_timer_control(&mut self, i: usize, flags: u32) {
        let base = if i < 8 {
            REG_TIMER_CONTROL0
        } else {
            REG_TIMER_CONTROL1
        };
        let shift = (i & 7) * 4;
        let value = (self.reg(base) & !(0xF << shift)) | ((flags & 0xF) << shift);
        self.set_reg(base, value);
    }

    fn timer_reload(&self, i: usize) -> u16 {
        self.reg(REG_TIMER_BASE + (i as u32) * 8 + 4) as u16
    }

    fn timer_count(&self, i: usize) -> u16 {
        self.reg(REG_TIMER_BASE + (i as u32) * 8) as u16
    }

    fn set_timer_count(&mut self, i: usize, value: u16) {
        self.set_reg(REG_TIMER_BASE + (i as u32) * 8, value as u32);
    }

    /// One pass over the 16 timer slots.
    fn timer_scan(&mut self) {
        let mut carry = false;
        for i in 0..TIMER_COUNT {
            let flags = self.timer_control(i);
            if flags & TIMER_CONTROL_DECREMENT == 0 {
                carry = false;
                continue;
            }
            if flags & TIMER_CONTROL_CASCADE != 0 && !carry {
                carry = false;
                continue;
            }
            if self.timer_count(i) == 0 {
                carry = true;
                // Only odd timers raise an interrupt, on INT0 bit
                // 10 - (timer / 2) (reference `opera_clio_timer_execute`).
                if i & 1 != 0 {
                    self.raise_interrupt(1 << (10 - (i >> 1)));
                    self.stats.timer_interrupts += 1;
                }
                if flags & TIMER_CONTROL_RELOAD != 0 {
                    self.set_timer_count(i, self.timer_reload(i));
                } else {
                    self.set_timer_count(i, 0xFFFF);
                    self.set_timer_control(i, flags & !TIMER_CONTROL_DECREMENT);
                }
            } else {
                carry = false;
                self.set_timer_count(i, self.timer_count(i) - 1);
            }
        }
    }

    /// IRQ line. The CLIO has no separate IRQ output: INT1 (0x60/0x68) is
    /// summarised into the FIQ line instead, so this is always low.
    pub fn irq_line(&self) -> bool {
        // The CLIO drives only FIQ: INT1 is a second interrupt source/mask
        // pair summarised into the FIQ line (reference `opera_clio_fiq_needed`).
        false
    }

    /// FIQ line: enabled INT0 sources plus enabled INT1 sources.
    ///
    /// The reference combines both pairs (`opera_clio_fiq_needed`); bit 31 of
    /// INT0 is the read-only summary of the INT1 pair, not a source.
    pub fn fiq_line(&self) -> bool {
        ((self.reg(REG_INT0_PENDING) & self.reg(REG_INT0_MASK) & !INT0_SECONDARY) != 0)
            || ((self.reg(REG_INT1_PENDING) & self.reg(REG_INT1_MASK)) != 0)
    }

    /// Raise a vertical display interrupt (`INT_VINT0` or `INT_VINT1`).
    pub fn raise_vint(&mut self, bit: u32) {
        self.raise_interrupt(bit);
    }

    /// Raise an INT0 source. [`INT0_SECONDARY`] is a read-only summary of the
    /// INT1 pair, so it is never latched as a source (the reference masks it
    /// in `opera_clio_fiq_generate`); otherwise it would be a pending bit that
    /// can never be dispatched.
    pub fn raise_interrupt(&mut self, bit: u32) {
        let pending = self.reg(REG_INT0_PENDING);
        self.set_reg(REG_INT0_PENDING, pending | (bit & !INT0_SECONDARY));
    }

    /// Raise the CD-ROM/XBUS interrupt (INT0 bit 2, delivered as FIQ).
    pub fn raise_cdrom_interrupt(&mut self) {
        self.raise_interrupt(INT_CDROM);
    }

    /// INT1 source raised by a completed MADAM DMA8 transfer (bit 0).
    pub const INT1_DMA8: u32 = 1 << 0;

    /// Raise an INT1 source. INT1 is summarised into INT0 bit 31 on reads
    /// and into the FIQ line while any enabled source is pending.
    pub fn raise_int1_interrupt(&mut self, bit: u32) {
        let pending = self.reg(REG_INT1_PENDING);
        self.set_reg(REG_INT1_PENDING, pending | bit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupt_mask_and_clear() {
        let mut c = Clio::new();
        c.poke(REG_INT0_PENDING, 0x4);
        assert!(!c.fiq_line());
        c.poke(REG_INT0_MASK, 0x4);
        assert!(c.fiq_line());
        c.poke(REG_INT0_CLEAR, 0x4);
        assert!(!c.fiq_line());
    }

    #[test]
    fn cdrom_interrupt_asserts_masks_and_acks() {
        let mut c = Clio::new();
        c.raise_cdrom_interrupt();
        assert_eq!(c.peek_raw(REG_INT0_PENDING) & INT_CDROM, INT_CDROM);
        // Masked by default: the pending bit is latched but the FIQ is low.
        assert!(!c.fiq_line());
        c.poke(REG_INT0_MASK, INT_CDROM);
        assert!(c.fiq_line());
        // Acknowledging through 0x44 clears the line.
        c.poke(REG_INT0_CLEAR, INT_CDROM);
        assert!(!c.fiq_line());
        assert_eq!(c.peek_raw(REG_INT0_PENDING) & INT_CDROM, 0);
    }

    #[test]
    fn xbus_dma_completion_uses_int0_bit_29() {
        let mut c = Clio::new();
        c.raise_interrupt(INT_XBUS_DMA);
        assert!(!c.fiq_line());
        c.poke(REG_INT0_MASK, INT_XBUS_DMA);
        assert!(c.fiq_line());
        c.poke(REG_INT0_CLEAR, INT_XBUS_DMA);
        assert!(!c.fiq_line());
    }

    /// Whole ARM cycles needed to complete one timer scan.
    fn scan_cycles(c: &Clio) -> u32 {
        ((c.timer_scan_period_fx() + 0xFFFF) >> 16) as u32
    }

    #[test]
    fn timer_underflow_raises_int0_bit_10() {
        let mut c = Clio::new();
        // Timer 1: count 0, reload 0, enabled with reload.
        c.poke(REG_TIMER_BASE + 8, 0);
        c.poke(REG_TIMER_BASE + 12, 0);
        c.set_timer_control(1, TIMER_CONTROL_DECREMENT | TIMER_CONTROL_RELOAD);
        c.tick(scan_cycles(&c));
        assert_eq!(c.reg(REG_INT0_PENDING), 1 << 10);
    }

    #[test]
    fn disabled_timer_does_not_interrupt() {
        let mut c = Clio::new();
        // Count/reload alone, no control nibble: the reference only
        // decrements a timer whose DECREMENT bit is set.
        c.poke(REG_TIMER_BASE + 8, 0xFFFF);
        c.poke(REG_TIMER_BASE + 12, 0xFFFF);
        c.tick(1000);
        assert_eq!(c.reg(REG_INT0_PENDING), 0);
    }

    #[test]
    fn os_timer_init_sequence_does_not_raise_fiq() {
        // Early in-disc OS init writes 0xFFFF to 0x110 and 0x114. With the
        // reference register layout those are timer 2 count/reload, which are
        // inert until timer 2's control nibble enables them. Reading 0x110 as
        // timer 1 control used to raise a spurious INT0 bit 1 (FIQ), sending
        // the OS into the early FIQ stub at 0x188ac forever.
        let mut c = Clio::new();
        c.poke(0x110, 0xFFFF);
        c.poke(0x114, 0xFFFF);
        c.tick(100_000);
        assert_eq!(c.reg(REG_INT0_PENDING), 0);
        // Timer 3 is an interrupting (odd) timer: INT0 bit 9.
        c.poke(0x118, 0);
        c.set_timer_control(3, TIMER_CONTROL_DECREMENT);
        c.tick(scan_cycles(&c));
        assert_eq!(c.reg(REG_INT0_PENDING), 1 << 9);
    }

    #[test]
    fn timer_reloads_and_wraps_without_reload() {
        // Timer 1: count at 0x108, reload at 0x10C.
        let mut c = Clio::new();
        c.poke(REG_TIMER_BASE + 8, 3);
        c.poke(REG_TIMER_BASE + 12, 3);
        c.set_timer_control(1, TIMER_CONTROL_DECREMENT | TIMER_CONTROL_RELOAD);
        let period = scan_cycles(&c);
        c.tick(period * 4);
        assert_eq!(c.timer_count(1), 3);
        // Without RELOAD the timer stops after underflow.
        c.set_timer_control(1, TIMER_CONTROL_DECREMENT);
        c.tick(period * 5);
        assert_eq!(c.timer_count(1), 0xFFFF);
        assert_eq!(c.timer_control(1) & TIMER_CONTROL_DECREMENT, 0);
    }

    #[test]
    fn timer_control_writes_or_and_clear_registers_clear() {
        let mut c = Clio::new();
        c.poke(REG_TIMER_CONTROL0, 0x1);
        c.poke(REG_TIMER_CONTROL0, 0x2);
        assert_eq!(c.reg(REG_TIMER_CONTROL0), 0x3, "0x200 ORs on write");
        c.poke(REG_TIMER_CONTROL0_CLEAR, 0x1);
        assert_eq!(c.reg(REG_TIMER_CONTROL0), 0x2, "0x204 clears bits");
        assert_eq!(
            c.peek(REG_TIMER_CONTROL0_CLEAR),
            0x2,
            "0x204 reads back the control register"
        );

        c.poke(REG_TIMER_CONTROL1, 0x10);
        c.poke(REG_TIMER_CONTROL1, 0x20);
        assert_eq!(c.reg(REG_TIMER_CONTROL1), 0x30, "0x208 ORs on write");
        c.poke(REG_TIMER_CONTROL1_CLEAR, 0x10);
        assert_eq!(c.reg(REG_TIMER_CONTROL1), 0x20, "0x20C clears bits");
        assert_eq!(c.peek(REG_TIMER_CONTROL1_CLEAR), 0x20);
    }

    #[test]
    fn timer_delay_is_masked_to_ten_bits() {
        let mut c = Clio::new();
        c.poke(REG_TIMER_DELAY, 0xFFFF_FFFF);
        assert_eq!(c.reg(REG_TIMER_DELAY), TIMER_DELAY_MASK);
        assert_eq!(c.peek(REG_TIMER_DELAY), TIMER_DELAY_MASK);
    }

    #[test]
    fn timer_scan_period_keeps_the_half_cycle() {
        let mut c = Clio::new();
        c.poke(REG_TIMER_DELAY, 64);
        // (16 * 4 + 4 + 64) M25M ticks / 2 = 66 ARM cycles.
        assert_eq!(c.timer_scan_period_fx(), 66 << 16);
        c.poke(REG_TIMER_DELAY, 65);
        // Odd slack is exactly 66.5 cycles, not truncated to 66.
        assert_eq!(c.timer_scan_period_fx(), (66 << 16) | 0x8000);

        // Accumulate whole cycles only: 66 cycles is short of 66.5, so no
        // scan happens; the extra cycle completes it and leaves 0.5 behind.
        c.poke(REG_TIMER_BASE, 5);
        c.set_timer_control(0, TIMER_CONTROL_DECREMENT);
        c.tick(66);
        assert_eq!(c.timer_count(0), 5);
        c.tick(1);
        assert_eq!(c.timer_count(0), 4);
        assert_eq!(c.timer_scan_accum, 0x8000);
    }

    #[test]
    fn cascade_timer_counts_only_after_the_previous_underflow() {
        let mut c = Clio::new();
        // Timer 0 reloads from 0 on underflow, feeding timer 1's cascade.
        c.poke(REG_TIMER_BASE, 0);
        c.poke(REG_TIMER_BASE + 4, 0);
        c.poke(REG_TIMER_BASE + 8, 5);
        c.set_timer_control(0, TIMER_CONTROL_DECREMENT | TIMER_CONTROL_RELOAD);
        c.set_timer_control(1, TIMER_CONTROL_DECREMENT | TIMER_CONTROL_CASCADE);
        c.tick(scan_cycles(&c));
        assert_eq!(
            c.timer_count(1),
            4,
            "cascade counts after timer 0 underflows"
        );

        // While timer 0 is still counting down, timer 1 does not move.
        c.poke(REG_TIMER_BASE, 2);
        c.tick(scan_cycles(&c));
        assert_eq!(c.timer_count(0), 1);
        assert_eq!(c.timer_count(1), 4, "no carry from timer 0 yet");
    }

    #[test]
    fn int0_secondary_bit_summarizes_enabled_int1_sources() {
        let mut c = Clio::new();
        c.poke(REG_INT1_PENDING, 0x1);
        assert_eq!(
            c.peek(REG_INT0_PENDING) & INT0_SECONDARY,
            0,
            "INT1 pending but masked"
        );
        c.poke(REG_INT1_MASK, 0x1);
        assert_eq!(c.peek(REG_INT0_PENDING) & INT0_SECONDARY, INT0_SECONDARY);
        assert_eq!(c.peek(REG_INT0_MASK) & INT0_SECONDARY, INT0_SECONDARY);
        c.poke(REG_INT1_MASK_CLEAR, 0x1);
        assert_eq!(c.peek(REG_INT0_PENDING) & INT0_SECONDARY, 0);
    }

    #[test]
    fn int0_secondary_bit_is_not_writable() {
        let mut c = Clio::new();
        c.poke(REG_INT0_PENDING, INT0_SECONDARY | 0x4);
        c.poke(REG_INT0_MASK, INT0_SECONDARY | 0x4);
        assert_eq!(c.reg(REG_INT0_PENDING), 0x4);
        assert_eq!(c.reg(REG_INT0_MASK), 0x4);
    }

    #[test]
    fn int1_sources_feed_the_fiq_line() {
        let mut c = Clio::new();
        c.poke(REG_INT1_PENDING, 0x1);
        assert!(!c.fiq_line(), "INT1 pending but masked");
        c.poke(REG_INT1_MASK, 0x1);
        assert!(c.fiq_line(), "enabled INT1 source raises FIQ");
        assert!(!c.irq_line(), "the CLIO has no separate IRQ output");
        c.poke(REG_INT1_MASK_CLEAR, 0x1);
        assert!(!c.fiq_line());
    }

    #[test]
    fn dsp_audio_request_raises_int0_bit_11_once() {
        let mut c = Clio::new();
        c.dsp.audio_fiq = true;
        c.tick(1);
        assert_eq!(c.peek_raw(REG_INT0_PENDING) & INT_AUDIO, INT_AUDIO);
        assert!(!c.dsp.audio_fiq, "the request is consumed");
        let pending = c.peek_raw(REG_INT0_PENDING);
        c.tick(1);
        assert_eq!(
            c.peek_raw(REG_INT0_PENDING),
            pending,
            "no new request without a DSP INT write"
        );
        assert!(
            c.validate_state().is_ok(),
            "the consumed request leaves a saveable state"
        );
    }

    #[test]
    fn audio_fiq_request_latches_while_masked() {
        let mut c = Clio::new();
        c.dsp.audio_fiq = true;
        c.tick(1);
        assert_eq!(c.peek_raw(REG_INT0_PENDING) & INT_AUDIO, INT_AUDIO);
        assert!(!c.fiq_line(), "the source is latched but masked");
        c.poke(REG_INT0_MASK, INT_AUDIO);
        assert!(c.fiq_line(), "unmasking delivers the latched request");
        c.poke(REG_INT0_CLEAR, INT_AUDIO);
        assert!(!c.fiq_line());
    }

    #[test]
    fn dma_enable_ors_and_clear_register_clears() {
        let mut c = Clio::new();
        c.poke(REG_DMA_ENABLE, 0x4000_0000);
        c.poke(REG_DMA_ENABLE, 0x0010_0000);
        assert_eq!(c.reg(REG_DMA_ENABLE), 0x4010_0000, "0x304 ORs on write");
        assert_eq!(
            c.peek(REG_DMA_CLEAR),
            c.reg(REG_DMA_ENABLE),
            "0x308 reads back as 0x304"
        );
        c.poke(REG_DMA_CLEAR, 0x4000_0000);
        assert_eq!(c.reg(REG_DMA_ENABLE), 0x0010_0000, "0x308 clears bits");
    }

    #[test]
    fn cstat_reset_requests_are_reachable() {
        let mut c = Clio::new();
        assert_eq!(c.poke(REG_CSTAT, RESET_SOFT), ClioEvent::SoftReset);
        assert_eq!(
            c.poke(REG_CSTAT, RESET_SOFT | RESET_CLEAR_DIPIR),
            ClioEvent::DipirReset
        );
        // A plain write does not request a reset.
        assert_eq!(c.poke(REG_CSTAT, 0), ClioEvent::None);
    }

    #[test]
    fn cstat_clear_on_zero_and_watchdog_bits() {
        let mut c = Clio::new();
        // Seed the hardware-owned watchdog bits and the clear-on-zero bits.
        c.regs[(REG_CSTAT / 4) as usize] =
            CSTAT_PON | CSTAT_ROLLOVER | CSTAT_DIPIR_RESET | CSTAT_WDOG_MASK;
        // Writing 1 preserves the clear-on-zero bits; watchdog bits survive.
        c.poke(REG_CSTAT, CSTAT_PON | CSTAT_ROLLOVER | CSTAT_DIPIR_RESET);
        assert_eq!(
            c.peek_raw(REG_CSTAT),
            CSTAT_PON | CSTAT_ROLLOVER | CSTAT_DIPIR_RESET | CSTAT_WDOG_MASK
        );
        // Writing 0 clears them; the watchdog bits remain.
        c.poke(REG_CSTAT, 0);
        assert_eq!(c.peek_raw(REG_CSTAT), CSTAT_WDOG_MASK);
    }

    #[test]
    fn cstat_combined_reset_write_latches_dipir_reset() {
        let mut c = Clio::new();
        assert_eq!(c.poke(REG_CSTAT, RESET_SOFT), ClioEvent::SoftReset);
        assert_eq!(c.peek_raw(REG_CSTAT) & CSTAT_DIPIR_RESET, 0);
        assert_eq!(
            c.poke(REG_CSTAT, RESET_SOFT | RESET_CLEAR_DIPIR),
            ClioEvent::DipirReset
        );
        assert_eq!(c.peek_raw(REG_CSTAT) & CSTAT_DIPIR_RESET, CSTAT_DIPIR_RESET);
    }

    #[test]
    fn cstat_write_field_table() {
        // Recorded expected values for the documented field rules. Each row
        // is (old register, written value, expected register, expected
        // event); the expectations are listed literally, not computed from
        // the handler.
        let cases: &[(u32, u32, u32, ClioEvent)] = &[
            // Power-on status: write-0-to-clear.
            (0, 0, 0, ClioEvent::None),
            (0, CSTAT_PON, 0, ClioEvent::None),
            (CSTAT_PON, 0, 0, ClioEvent::None),
            (CSTAT_PON, CSTAT_PON, CSTAT_PON, ClioEvent::None),
            // Rollover status: write-0-to-clear.
            (CSTAT_ROLLOVER, 0, 0, ClioEvent::None),
            (
                CSTAT_ROLLOVER,
                CSTAT_ROLLOVER,
                CSTAT_ROLLOVER,
                ClioEvent::None,
            ),
            // DIPIR reset status: write-0-to-clear.
            (CSTAT_DIPIR_RESET, 0, 0, ClioEvent::None),
            (
                CSTAT_DIPIR_RESET,
                CSTAT_DIPIR_RESET,
                CSTAT_DIPIR_RESET,
                ClioEvent::None,
            ),
            // Watchdog bits: hardware-owned, unaffected by writes.
            (CSTAT_WDOG_MASK, 0, CSTAT_WDOG_MASK, ClioEvent::None),
            (CSTAT_WDOG_MASK, 0x0F, CSTAT_WDOG_MASK, ClioEvent::None),
            (0, CSTAT_WDOG_MASK, 0, ClioEvent::None),
            // Soft-reset command.
            (0, RESET_SOFT, 0, ClioEvent::SoftReset),
            (CSTAT_DIPIR_RESET, RESET_SOFT, 0, ClioEvent::SoftReset),
            // DIPIR-clear alone is not a reset request.
            (0, RESET_CLEAR_DIPIR, 0, ClioEvent::None),
            // Combined request latches DIPIR_RESET and reports DipirReset.
            (
                0,
                RESET_SOFT | RESET_CLEAR_DIPIR,
                CSTAT_DIPIR_RESET,
                ClioEvent::DipirReset,
            ),
            (
                CSTAT_DIPIR_RESET,
                RESET_SOFT | RESET_CLEAR_DIPIR,
                CSTAT_DIPIR_RESET,
                ClioEvent::DipirReset,
            ),
            // Bits without a defined field are plain read/write.
            (0, 0x80, 0x80, ClioEvent::None),
            (0x80, 0, 0, ClioEvent::None),
            (0x80, 0x80, 0x80, ClioEvent::None),
            // Mixed fields.
            (
                CSTAT_PON | CSTAT_ROLLOVER | CSTAT_WDOG_MASK | CSTAT_DIPIR_RESET,
                0,
                CSTAT_WDOG_MASK,
                ClioEvent::None,
            ),
            (
                CSTAT_PON | CSTAT_ROLLOVER | CSTAT_WDOG_MASK | CSTAT_DIPIR_RESET,
                CSTAT_PON | CSTAT_ROLLOVER | CSTAT_DIPIR_RESET,
                CSTAT_PON | CSTAT_ROLLOVER | CSTAT_WDOG_MASK | CSTAT_DIPIR_RESET,
                ClioEvent::None,
            ),
            (
                CSTAT_PON | CSTAT_ROLLOVER | CSTAT_WDOG_MASK | CSTAT_DIPIR_RESET,
                RESET_SOFT | RESET_CLEAR_DIPIR,
                CSTAT_WDOG_MASK | CSTAT_DIPIR_RESET,
                ClioEvent::DipirReset,
            ),
            (0x80, 0xFF, 0x80 | CSTAT_DIPIR_RESET, ClioEvent::DipirReset),
            (0xFF, 0x7F, 0x4F, ClioEvent::DipirReset),
            (0xFF, 0xFF, 0xCF, ClioEvent::DipirReset),
        ];

        for &(old, written, expected, expected_event) in cases {
            let mut c = Clio::new();
            c.regs[(REG_CSTAT / 4) as usize] = old;
            let event = c.poke(REG_CSTAT, written);
            assert_eq!(
                event, expected_event,
                "event for old={old:#04x}, write={written:#04x}"
            );
            assert_eq!(
                c.peek_raw(REG_CSTAT),
                expected,
                "CSTAT for old={old:#04x}, write={written:#04x}"
            );
        }
    }

    #[test]
    fn power_on_state_survives_reset() {
        let mut c = Clio::new();
        assert_eq!(c.peek_raw(REG_CSTAT), CSTAT_PON);
        assert_eq!(c.peek_raw(REG_XBUS_STATUS), XBUS_DMA_DONE);
        c.poke(REG_CSTAT, 0);
        c.reset();
        assert_eq!(c.peek_raw(REG_CSTAT), CSTAT_PON);
        assert_eq!(c.peek_raw(REG_XBUS_STATUS), XBUS_DMA_DONE);
    }

    #[test]
    fn scanline_counters_are_live() {
        let mut c = Clio::new();
        c.tick(c.cycles_per_line);
        assert_eq!(c.peek(REG_VCNT) & VCNT_MASK, 1);
        assert_eq!(c.peek(REG_HCNT), 0);
        c.tick(c.cycles_per_line / 2);
        assert_eq!(c.peek(REG_HCNT), c.cycles_per_line / 2);
    }

    #[test]
    fn vint0_and_vint1_raise_distinct_int0_bits() {
        for (reg, bit) in [(REG_VINT0, INT_VINT0), (REG_VINT1, INT_VINT1)] {
            let mut c = Clio::new();
            c.poke(reg, 2);
            c.tick(c.cycles_per_line * 3);
            assert_eq!(c.reg(REG_INT0_PENDING), bit, "register {reg:#x}");
        }
    }

    #[test]
    fn dsp_window_routes_to_dsp() {
        let mut c = Clio::new();
        c.poke(0x3400, 0x1234); // imem[0] = 0x1234
        assert_eq!(c.dsp.imem_read(0), 0x1234);
    }

    #[test]
    fn dsp_imem_write_windows_use_the_reference_index_width() {
        let mut c = Clio::new();
        // 0x3000 window: 8-bit word index, hi/lo pair per ARM word.
        c.poke(0x3000, 0x1111_2222);
        assert_eq!(c.dsp.imem_read(0), 0x1111);
        assert_eq!(c.dsp.imem_read(1), 0x2222);
        // (0x3200 - 0x3000) >> 1 == 0x100, masked to 0: the documented alias.
        c.poke(0x3200, 0x3333_4444);
        assert_eq!(c.dsp.imem_read(0), 0x3333, "9-bit index aliases to 8 bits");
        assert_eq!(c.dsp.imem_read(1), 0x4444);
        // 0x3400 window: >>2 is already 8 bits, so addresses are distinct.
        c.poke(0x3400, 0x5555);
        c.poke(0x3500, 0x6666); // (0x3500 - 0x3400) >> 2 == 0x40
        assert_eq!(c.dsp.imem_read(0), 0x5555);
        assert_eq!(c.dsp.imem_read(0x40), 0x6666);
    }

    #[test]
    fn xbus_status_write_replaces_the_register_and_acknowledges_done() {
        let mut c = Clio::new();
        assert_eq!(c.peek_raw(REG_XBUS_STATUS), XBUS_DMA_DONE);
        c.poke(REG_XBUS_STATUS, 0);
        assert_eq!(
            c.peek_raw(REG_XBUS_STATUS),
            0,
            "a guest write is the acknowledge"
        );
        c.poke(REG_XBUS_STATUS, XBUS_DMA_DONE | XBUS_STATUS_WRITE_IGNORE);
        assert_eq!(
            c.peek_raw(REG_XBUS_STATUS),
            0,
            "writes with 0x800 are ignored"
        );
        c.poke(REG_XBUS_STATUS, XBUS_DMA_DONE);
        assert_eq!(c.peek_raw(REG_XBUS_STATUS), XBUS_DMA_DONE);
    }

    #[test]
    fn xbus_dma_mode_register_does_not_acknowledge_the_done_flag() {
        let mut c = Clio::new();
        c.poke(REG_XBUS_DMA_MODE, XBUS_DMA_MODE_SELECT);
        assert_eq!(c.peek_raw(REG_XBUS_DMA_MODE), XBUS_DMA_MODE_SELECT);
        assert_eq!(
            c.peek_raw(REG_XBUS_STATUS),
            XBUS_DMA_DONE,
            "0x404 is a mode register; 0x400 holds the done flag"
        );
    }

    #[test]
    fn clear_registers_read_back_as_their_pending_and_mask_registers() {
        let mut c = Clio::new();
        c.poke(REG_INT0_PENDING, 0x4);
        assert_eq!(c.peek(REG_INT0_CLEAR), 0x4);
        c.poke(REG_INT0_MASK, 0x4);
        assert_eq!(c.peek(REG_INT0_MASK_CLEAR), c.peek(REG_INT0_MASK));
        c.poke(REG_INT1_PENDING, 0x1);
        assert_eq!(c.peek(REG_INT1_CLEAR), 0x1);
        c.poke(REG_INT1_MASK, 0x1);
        assert_eq!(c.peek(REG_INT1_MASK_CLEAR), 0x1);
        // The INT1 summary shows through the mirrored INT0 pending read too.
        assert_eq!(c.peek(REG_INT0_CLEAR) & INT0_SECONDARY, INT0_SECONDARY);
    }

    #[test]
    fn raising_the_int0_secondary_summary_bit_is_ignored() {
        let mut c = Clio::new();
        c.raise_interrupt(INT0_SECONDARY);
        assert_eq!(c.reg(REG_INT0_PENDING), 0, "bit 31 is not a source");
        assert_eq!(c.peek(REG_INT0_PENDING), 0);
        assert!(!c.fiq_line());
    }

    #[test]
    fn timer_interrupt_bits_do_not_collide_with_other_int0_sources() {
        let mut seen = 0;
        for timer in (1..TIMER_COUNT).step_by(2) {
            let mut c = Clio::new();
            c.poke(REG_TIMER_BASE + timer as u32 * 8, 0);
            c.set_timer_control(timer, TIMER_CONTROL_DECREMENT);
            c.tick(scan_cycles(&c));
            let expected = 1 << (10 - (timer >> 1));
            assert_eq!(c.reg(REG_INT0_PENDING), expected, "timer {timer}");
            assert_eq!(seen & expected, 0, "timer {timer} shares a bit");
            seen |= expected;
        }
        assert_eq!(seen, 0x7F8, "odd timers occupy INT0 bits 3..=10");
        for other in [INT_VINT0, INT_VINT1, INT_CDROM, INT_XBUS_DMA] {
            assert_eq!(seen & other, 0, "timer bits collide with {other:#x}");
        }
        // Even timers never raise an interrupt.
        let mut c = Clio::new();
        c.poke(REG_TIMER_BASE, 0);
        c.set_timer_control(0, TIMER_CONTROL_DECREMENT);
        c.tick(scan_cycles(&c));
        assert_eq!(c.reg(REG_INT0_PENDING), 0);
    }
}
