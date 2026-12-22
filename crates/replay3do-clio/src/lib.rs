//! CLIO (peripheral/system controller) initial implementation.
//!
//! Implemented:
//! * the 64 KiB CLIO register window,
//! * two interrupt pending/mask pairs with IRQ/FIQ line computation, including
//!   the CD-ROM/XBUS and XBUS-DMA sources in the FIQ pair,
//! * eight down-counters with reload and interrupt generation,
//! * the DSP window (data/instruction memory, semaphore, start/stop, reset),
//! * a system reset request event consumed by the machine.
//!
//! Not implemented (known issue): the CD-ROM/XBUS SCSI engine (handled by the
//! core), the exact timer prescaler semantics and serial port timing.

use replay3do_dsp::Dsp;
use serde::{Deserialize, Serialize};

/// CLIO register window size.
pub const CLIO_WINDOW: u32 = 0x10000;
/// Number of 32-bit registers in the window.
pub const CLIO_REG_COUNT: usize = 0x4000;
/// Number of hardware timers.
pub const TIMER_COUNT: usize = 8;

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
pub const REG_DSP_SEMAPHORE: u32 = 0x17D0;
pub const REG_DSP_RESET: u32 = 0x17E8;
pub const REG_DSP_NOISE: u32 = 0x17F0;
pub const REG_DSP_START_STOP: u32 = 0x17FC;

pub const RESET_SOFT: u32 = 0x10;
pub const RESET_CLEAR_DIPIR: u32 = 0x20;
// CSTAT (0x28). The write model follows the reference register case
// (opera_clio.c, addr 0x28); individual bit meanings are only partly public.
// Provisional notes:
// * PON is the power-on status. The reference initializes it to 1 at CLIO
//   init, but its reset path clears the whole register. Keeping it across a
//   soft reset here is unconfirmed.
// * ROLLOVER and DIPIR_RESET are clear-on-zero: a written 0 clears them, a
//   written 1 preserves them.
// * The watchdog bits are hardware-owned: writes preserve the current value.
pub const CSTAT_PON: u32 = 0x01;
pub const CSTAT_ROLLOVER: u32 = 0x02;
pub const CSTAT_WDOG_MASK: u32 = 0x0C;
pub const CSTAT_DIPIR_RESET: u32 = 0x40;
pub const CSTAT_CLEAR_ON_ZERO_MASK: u32 = CSTAT_PON | CSTAT_ROLLOVER | CSTAT_DIPIR_RESET;
pub const WDOG_RESTART: u32 = 0x0B;
pub const VINT_MASK: u32 = 0x7FF;
pub const HCNT_MASK: u32 = 0x7FF;
pub const VCNT_MASK: u32 = 0x7FF;
pub const VCNT_FIELD: u32 = 0x800;
/// Approximate interrupt bit used for the vertical display interrupt.
pub const INT_VDL: u32 = 1 << 8;
/// CD-ROM/XBUS interrupt in the INT0 (FIQ) pending register.
///
/// The reference xbus CD-ROM plugin reports `XBP_FIQ`, and the CLIO maps that
/// to INT0 bit 2 (`opera_clio_fiq_generate(4, 0)` in opera_xbus.c).
pub const INT_CDROM: u32 = 1 << 2;
/// XBUS DMA completion in the INT0 (FIQ) pending register.
///
/// Matches the reference (`opera_clio_fiq_generate(1 << 29, 0)` after the
/// XBUS DMA executes) and the raise in `DeviceBus::xbus_dma`.
pub const INT_XBUS_DMA: u32 = 1 << 29;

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
    pub timer_counter: [u32; TIMER_COUNT],
    pub timer_accum: [u32; TIMER_COUNT],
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
        regs[(0x400 / 4) as usize] = 0x80;
        // Clock-timer delay: the reference initialises 0x220 to 64 and the
        // boot driver reads it back into its timing block (0x26CC).
        regs[(0x220 / 4) as usize] = 64;
        Self {
            regs,
            cycles_per_line: 795,
            lines_per_field: 262,
            line_accum: 0,
            vcnt: 0,
            hcnt: 0,
            dsp: Dsp::new(),
            timer_counter: [0; TIMER_COUNT],
            timer_accum: [0; TIMER_COUNT],
            cpu_ticks: 0,
            stats: ClioStats::default(),
        }
    }

    pub fn reset(&mut self) {
        self.regs.fill(0);
        self.regs[(REG_CSTAT / 4) as usize] = CSTAT_PON;
        self.regs[(0x400 / 4) as usize] = 0x80;
        self.regs[(0x220 / 4) as usize] = 64;
        self.line_accum = 0;
        self.vcnt = 0;
        self.hcnt = 0;
        self.dsp.reset();
        self.timer_counter = [0; TIMER_COUNT];
        self.timer_accum = [0; TIMER_COUNT];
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
            REG_INT0_PENDING => self.reg(REG_INT0_PENDING) & self.reg(REG_INT0_MASK),
            REG_INT1_PENDING => self.reg(REG_INT1_PENDING) & self.reg(REG_INT1_MASK),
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
                self.set_reg(REG_INT0_PENDING, old | value);
            }
            REG_INT0_CLEAR => {
                let old = self.reg(REG_INT0_PENDING);
                self.set_reg(REG_INT0_PENDING, old & !value);
            }
            REG_INT0_MASK => {
                let old = self.reg(REG_INT0_MASK);
                self.set_reg(REG_INT0_MASK, old | value);
            }
            REG_INT0_MASK_CLEAR => {
                let old = self.reg(REG_INT0_MASK);
                self.set_reg(REG_INT0_MASK, old & !value);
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
                let addr = (((offset - 0x3000) >> 1) as u16) & 0xFF;
                self.dsp.imem_write(addr, (value >> 16) as u16);
                self.dsp.imem_write(addr + 1, value as u16);
                self.stats.dsp_imem_writes += 1;
            }
            0x3400..=0x37FF => {
                let addr = (((offset - 0x3400) >> 2) as u16) & 0xFF;
                self.dsp.imem_write(addr, value as u16);
                self.stats.dsp_imem_writes += 1;
            }
            REG_CSTAT => {
                let cstat = (value
                    & !(RESET_SOFT
                        | RESET_CLEAR_DIPIR
                        | CSTAT_CLEAR_ON_ZERO_MASK
                        | CSTAT_WDOG_MASK))
                    | (self.reg(REG_CSTAT) & CSTAT_WDOG_MASK)
                    | (self.reg(REG_CSTAT) & value & CSTAT_CLEAR_ON_ZERO_MASK);
                let mut cstat = cstat;
                if value & (RESET_SOFT | RESET_CLEAR_DIPIR) == (RESET_SOFT | RESET_CLEAR_DIPIR) {
                    cstat |= CSTAT_DIPIR_RESET;
                }
                self.set_reg(REG_CSTAT, cstat);
                if value & RESET_SOFT != 0 {
                    return if value & RESET_CLEAR_DIPIR != 0 {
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
            REG_VINT0 | REG_VINT1 => self.set_reg(offset, value & VINT_MASK),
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
        // Scanline timing: the display counters the boot ROM polls.
        self.hcnt = self.hcnt.saturating_add(ticks);
        while self.hcnt >= self.cycles_per_line {
            self.hcnt -= self.cycles_per_line;
            self.vcnt = (self.vcnt + 1) % self.lines_per_field.max(1);
            let vint0 = (self.reg(REG_VINT0) & VINT_MASK) as u16;
            let vint1 = (self.reg(REG_VINT1) & VINT_MASK) as u16;
            if self.vcnt == vint0 || self.vcnt == vint1 {
                self.raise_vdl_interrupt();
            }
        }
        for i in 0..TIMER_COUNT {
            let base = REG_TIMER_BASE + (i as u32) * 16;
            let control = self.reg(base);
            if control & 1 == 0 {
                continue;
            }
            let prescale = self.reg(base + 12).max(1);
            self.timer_accum[i] = self.timer_accum[i].saturating_add(ticks);
            while self.timer_accum[i] >= prescale {
                self.timer_accum[i] -= prescale;
                if self.timer_counter[i] == 0 {
                    self.timer_counter[i] = self.reg(base + 8);
                    if control & 2 != 0 {
                        let pending = self.reg(REG_INT0_PENDING);
                        self.set_reg(REG_INT0_PENDING, pending | (1 << i));
                        self.stats.timer_interrupts += 1;
                    }
                } else {
                    self.timer_counter[i] -= 1;
                }
            }
        }
    }

    /// IRQ line from interrupt pair 1 (registers 0x60/0x68).
    pub fn irq_line(&self) -> bool {
        (self.reg(REG_INT1_PENDING) & self.reg(REG_INT1_MASK)) != 0
    }

    /// FIQ line from interrupt pair 0 (registers 0x40/0x48).
    pub fn fiq_line(&self) -> bool {
        (self.reg(REG_INT0_PENDING) & self.reg(REG_INT0_MASK)) != 0
    }

    /// Raise the vertical display interrupt (approximate: one per field).
    pub fn raise_vdl_interrupt(&mut self) {
        let pending = self.reg(REG_INT0_PENDING);
        self.set_reg(REG_INT0_PENDING, pending | INT_VDL);
    }

    pub fn raise_interrupt(&mut self, bit: u32) {
        let pending = self.reg(REG_INT0_PENDING);
        self.set_reg(REG_INT0_PENDING, pending | bit);
    }

    /// Raise the CD-ROM/XBUS interrupt (INT0 bit 2, delivered as FIQ).
    pub fn raise_cdrom_interrupt(&mut self) {
        self.raise_interrupt(INT_CDROM);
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

    #[test]
    fn timer_sets_interrupt() {
        let mut c = Clio::new();
        c.poke(REG_TIMER_BASE, 0b11); // enable + irq
        c.poke(REG_TIMER_BASE + 8, 0); // reload 0
        c.poke(REG_TIMER_BASE + 12, 1); // prescale 1
        c.tick(1);
        assert!(c.reg(REG_INT0_PENDING) & 1 != 0);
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
    fn power_on_state_survives_reset() {
        let mut c = Clio::new();
        assert_eq!(c.peek_raw(REG_CSTAT), CSTAT_PON);
        assert_eq!(c.peek_raw(0x400), 0x80);
        c.poke(REG_CSTAT, 0);
        c.reset();
        assert_eq!(c.peek_raw(REG_CSTAT), CSTAT_PON);
        assert_eq!(c.peek_raw(0x400), 0x80);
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
    fn both_vint_registers_raise_the_interrupt() {
        for reg in [REG_VINT0, REG_VINT1] {
            let mut c = Clio::new();
            c.poke(reg, 2);
            c.tick(c.cycles_per_line * 3);
            assert!(c.reg(REG_INT0_PENDING) & INT_VDL != 0, "register {reg:#x}");
        }
    }

    #[test]
    fn dsp_window_routes_to_dsp() {
        let mut c = Clio::new();
        c.poke(0x3400, 0x1234); // imem[0] = 0x1234
        assert_eq!(c.dsp.imem_read(0), 0x1234);
    }
}
