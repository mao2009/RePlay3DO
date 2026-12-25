//! ARM60 (ARMv3) interpreter for the 3DO.
//!
//! The 3DO uses an ARM60 in big-endian (BE-32) configuration without Thumb.
//! This interpreter implements the ARMv3 integer instruction set (data
//! processing, multiplies, swaps, halfword/signed transfers, single and block
//! transfers, branches, MRS/MSR, SWI and exceptions). Coprocessor instructions
//! are not implemented and raise the undefined exception, which is the
//! architecturally correct behaviour for an ARM60 without coprocessors.
//!
//! Data and prefetch aborts are raised by the memory system through
//! [`Arm60::take_data_abort`] and [`Arm60::take_prefetch_abort`], because the
//! [`Bus`] interface has no fault return.
//!
//! Unimplemented or unexpected encodings are counted in [`CpuStats`] so they
//! are never silently treated as success.

use serde::{Deserialize, Serialize};

use crate::bus::Bus;

pub const FLAG_N: u32 = 1 << 31;
pub const FLAG_Z: u32 = 1 << 30;
pub const FLAG_C: u32 = 1 << 29;
pub const FLAG_V: u32 = 1 << 28;
pub const FLAG_I: u32 = 1 << 7;
pub const FLAG_F: u32 = 1 << 6;
pub const FLAG_T: u32 = 1 << 5;

pub const MODE_USER_BITS: u32 = 0x10;
pub const MODE_FIQ_BITS: u32 = 0x11;
pub const MODE_IRQ_BITS: u32 = 0x12;
pub const MODE_SUPERVISOR_BITS: u32 = 0x13;
pub const MODE_ABORT_BITS: u32 = 0x17;
pub const MODE_UNDEFINED_BITS: u32 = 0x1B;
pub const MODE_SYSTEM_BITS: u32 = 0x1F;

pub const VECTOR_RESET: u32 = 0x00;
pub const VECTOR_UNDEFINED: u32 = 0x04;
pub const VECTOR_SWI: u32 = 0x08;
pub const VECTOR_PREFETCH_ABORT: u32 = 0x0C;
pub const VECTOR_DATA_ABORT: u32 = 0x10;
pub const VECTOR_IRQ: u32 = 0x18;
pub const VECTOR_FIQ: u32 = 0x1C;

/// ARM operating modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    User,
    Fiq,
    Irq,
    Supervisor,
    Abort,
    Undefined,
    System,
}

impl Mode {
    pub fn bits(self) -> u32 {
        match self {
            Mode::User => MODE_USER_BITS,
            Mode::Fiq => MODE_FIQ_BITS,
            Mode::Irq => MODE_IRQ_BITS,
            Mode::Supervisor => MODE_SUPERVISOR_BITS,
            Mode::Abort => MODE_ABORT_BITS,
            Mode::Undefined => MODE_UNDEFINED_BITS,
            Mode::System => MODE_SYSTEM_BITS,
        }
    }

    pub fn from_bits(bits: u32) -> Mode {
        match bits & 0x1F {
            MODE_FIQ_BITS => Mode::Fiq,
            MODE_IRQ_BITS => Mode::Irq,
            MODE_SUPERVISOR_BITS => Mode::Supervisor,
            MODE_ABORT_BITS => Mode::Abort,
            MODE_UNDEFINED_BITS => Mode::Undefined,
            MODE_SYSTEM_BITS => Mode::System,
            _ => Mode::User,
        }
    }

    /// Register bank index. User and System share one bank.
    pub fn bank(self) -> usize {
        match self {
            Mode::User | Mode::System => 0,
            Mode::Fiq => 1,
            Mode::Irq => 2,
            Mode::Supervisor => 3,
            Mode::Abort => 4,
            Mode::Undefined => 5,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::User => "usr",
            Mode::Fiq => "fiq",
            Mode::Irq => "irq",
            Mode::Supervisor => "svc",
            Mode::Abort => "abt",
            Mode::Undefined => "und",
            Mode::System => "sys",
        }
    }
}

/// Diagnostics counters. Nothing is silently ignored.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CpuStats {
    pub instructions: u64,
    pub undefined: u64,
    pub coprocessor: u64,
    pub unaligned: u64,
    pub last_undefined: u32,
    pub branch_exchanges: u64,
}

/// Exception deliveries since reset. Diagnostics only: the counters are not
/// part of the save state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExceptionCounts {
    pub reset: u64,
    pub undefined: u64,
    pub swi: u64,
    pub prefetch_abort: u64,
    pub data_abort: u64,
    pub irq: u64,
    pub fiq: u64,
}

/// Exception kind recorded in the CPU event log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExceptionKind {
    Reset,
    Undefined,
    Swi,
    PrefetchAbort,
    DataAbort,
    Irq,
    Fiq,
}

impl ExceptionKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Reset => "reset",
            Self::Undefined => "undefined",
            Self::Swi => "swi",
            Self::PrefetchAbort => "prefetch_abort",
            Self::DataAbort => "data_abort",
            Self::Irq => "irq",
            Self::Fiq => "fiq",
        }
    }
}

/// One entry in the optional CPU event log.
///
/// The log is a bounded ring used by debuggers and trace importers. It is not
/// part of the save state and is disabled (and allocation free) by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuEventKind {
    Exception {
        exception: ExceptionKind,
        vector: u32,
        from_mode: Mode,
        to_mode: Mode,
        lr: u32,
        spsr: u32,
        swi_number: Option<u32>,
    },
    Return {
        from_mode: Mode,
        to_mode: Mode,
        pc: u32,
        spsr: u32,
    },
    ModeChange {
        from: Mode,
        to: Mode,
    },
}

/// CPU event with the context needed to attribute it to a trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuEvent {
    pub kind: CpuEventKind,
    /// PC of the instruction that produced the event.
    pub pc: u32,
    /// Retired instructions before this event.
    pub instruction: u64,
    /// CPU cycles before this event.
    pub cycle: u64,
    /// CPSR at the time of the event.
    pub cpsr: u32,
}

/// Result of a single [`Arm60::step`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepResult {
    Executed,
    Halted,
}

/// ARM60 register file and interpreter state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Arm60 {
    pub r: [u32; 16],
    pub cpsr: u32,
    pub spsr: u32,
    pub mode: Mode,
    bank_r13: [u32; 6],
    bank_r14: [u32; 6],
    bank_spsr: [u32; 6],
    fiq_r8_12: [u32; 5],
    user_r8_12: [u32; 5],
    pub cycles: u64,
    pub halted: bool,
    pub irq_line: bool,
    pub fiq_line: bool,
    pub stats: CpuStats,
    #[serde(skip)]
    pub exceptions: ExceptionCounts,
    #[serde(skip)]
    branched: bool,
    #[serde(skip)]
    pub last_pc: u32,
    /// Encoding of the instruction executed by the last [`Arm60::step`].
    #[serde(skip)]
    pub last_insn: u32,
    /// False when the last step entered an exception instead of executing
    /// the instruction at `last_pc` (so `last_insn` is stale).
    #[serde(skip)]
    pub last_insn_valid: bool,
    /// Bounded CPU event log (debugger/trace support, not saved).
    #[serde(skip)]
    pub events: std::collections::VecDeque<CpuEvent>,
    #[serde(skip)]
    pub event_limit: usize,
}

impl Default for Arm60 {
    fn default() -> Self {
        let mut cpu = Self {
            r: [0; 16],
            cpsr: 0,
            spsr: 0,
            mode: Mode::Supervisor,
            bank_r13: [0; 6],
            bank_r14: [0; 6],
            bank_spsr: [0; 6],
            fiq_r8_12: [0; 5],
            user_r8_12: [0; 5],
            cycles: 0,
            halted: false,
            irq_line: false,
            fiq_line: false,
            stats: CpuStats::default(),
            exceptions: ExceptionCounts::default(),
            branched: false,
            last_pc: 0,
            last_insn: 0,
            last_insn_valid: false,
            events: std::collections::VecDeque::new(),
            event_limit: 0,
        };
        cpu.reset();
        cpu
    }
}

/// Isolated experiment knobs: N=4 (FiveDo default) or 2 (datasheet), and
/// DATA_ACCESS_ONLY to price only single load/store classes on top of the
/// fetch-equivalent S=1 baseline.
const N_CYCLES: u32 = 4;
const DATA_ACCESS_ONLY: bool = false;

impl Arm60 {
    pub fn new() -> Self {
        Self::default()
    }

    /// Power-on reset: supervisor mode, interrupts masked, PC at the reset
    /// vector (which the 3DO maps to the BIOS ROM overlay).
    pub fn reset(&mut self) {
        self.r = [0; 16];
        self.bank_r13 = [0; 6];
        self.bank_r14 = [0; 6];
        self.bank_spsr = [0; 6];
        self.fiq_r8_12 = [0; 5];
        self.user_r8_12 = [0; 5];
        self.mode = Mode::Supervisor;
        self.cpsr = MODE_SUPERVISOR_BITS | FLAG_I | FLAG_F;
        self.spsr = 0;
        self.cycles = 0;
        self.halted = false;
        self.irq_line = false;
        self.fiq_line = false;
        self.stats = CpuStats::default();
        self.exceptions = ExceptionCounts::default();
        self.exceptions.reset = 1;
        self.branched = false;
        self.last_pc = 0;
        self.last_insn = 0;
        self.last_insn_valid = false;
        self.events.clear();
    }

    /// Check the invariants a decoded save state must satisfy.
    ///
    /// ARM60 has no Thumb state, so the program counter is always
    /// word-aligned, and `mode` must agree with the mode bits of `cpsr`
    /// (the banked-register selection uses `mode`, while exception entry
    /// and CPSR reads use the register bits; a mismatch would silently
    /// select the wrong bank).
    pub fn validate_state(&self) -> Result<(), String> {
        if self.r[15] & 0x3 != 0 {
            return Err(format!("pc {:#010x} is not word-aligned", self.r[15]));
        }
        if self.mode.bits() != self.cpsr & 0x1F {
            return Err(format!(
                "mode {:?} does not match cpsr mode bits {:#04x}",
                self.mode,
                self.cpsr & 0x1F
            ));
        }
        Ok(())
    }

    #[inline]
    pub fn pc(&self) -> u32 {
        self.r[15]
    }

    /// Start recording CPU events, keeping at most `limit` of them.
    /// `limit == 0` disables the log and releases its memory.
    pub fn enable_event_log(&mut self, limit: usize) {
        self.events.clear();
        self.event_limit = limit;
    }

    /// Take the recorded events (oldest first), leaving the log empty.
    pub fn drain_events(&mut self) -> Vec<CpuEvent> {
        self.events.drain(..).collect()
    }

    /// Banked r13/r14/SPSR for every ARM mode, plus the live FIQ r8-r12 view.
    ///
    /// Read-only debugger view; it does not switch modes or change state.
    pub fn banked_registers(&self) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        for mode in [
            Mode::User,
            Mode::Fiq,
            Mode::Irq,
            Mode::Supervisor,
            Mode::Abort,
            Mode::Undefined,
        ] {
            let bank = mode.bank();
            out.push((format!("{}_r13", mode.name()), self.bank_r13[bank]));
            out.push((format!("{}_r14", mode.name()), self.bank_r14[bank]));
            out.push((format!("{}_spsr", mode.name()), self.bank_spsr[bank]));
        }
        for (index, value) in self.fiq_r8_12.iter().enumerate() {
            out.push((format!("fiq_r{}", index + 8), *value));
        }
        for (index, value) in self.user_r8_12.iter().enumerate() {
            out.push((format!("usr_r{}", index + 8), *value));
        }
        out
    }

    fn push_event(&mut self, pc: u32, kind: CpuEventKind) {
        if self.event_limit == 0 {
            return;
        }
        if self.events.len() == self.event_limit {
            self.events.pop_front();
        }
        self.events.push_back(CpuEvent {
            kind,
            pc,
            instruction: self.stats.instructions,
            cycle: self.cycles,
            cpsr: self.cpsr,
        });
    }

    #[inline]
    fn flag(&self, mask: u32) -> bool {
        self.cpsr & mask != 0
    }

    #[inline]
    fn carry(&self) -> bool {
        self.flag(FLAG_C)
    }

    #[inline]
    fn set_nz(&mut self, value: u32) {
        self.cpsr &= !(FLAG_N | FLAG_Z);
        if value & 0x8000_0000 != 0 {
            self.cpsr |= FLAG_N;
        }
        if value == 0 {
            self.cpsr |= FLAG_Z;
        }
    }

    #[inline]
    fn set_c(&mut self, c: bool) {
        if c {
            self.cpsr |= FLAG_C;
        } else {
            self.cpsr &= !FLAG_C;
        }
    }

    /// Read a register with ARM PC pipelining (PC reads as instruction + 8).
    #[inline]
    pub fn reg(&self, i: usize) -> u32 {
        if i == 15 {
            self.r[15].wrapping_add(8)
        } else {
            self.r[i]
        }
    }

    #[inline]
    fn set_reg(&mut self, i: usize, value: u32) {
        if i == 15 {
            self.r[15] = value;
            self.branched = true;
        } else {
            self.r[i] = value;
        }
    }

    fn switch_mode(&mut self, new_mode: Mode) {
        if new_mode == self.mode {
            return;
        }
        let old = self.mode.bank();
        let new = new_mode.bank();
        self.bank_r13[old] = self.r[13];
        self.bank_r14[old] = self.r[14];
        self.bank_spsr[old] = self.spsr;
        if self.mode == Mode::Fiq {
            self.fiq_r8_12.copy_from_slice(&self.r[8..13]);
            self.r[8..13].copy_from_slice(&self.user_r8_12);
        }
        self.mode = new_mode;
        if new_mode == Mode::Fiq {
            self.user_r8_12.copy_from_slice(&self.r[8..13]);
            self.r[8..13].copy_from_slice(&self.fiq_r8_12);
        }
        self.r[13] = self.bank_r13[new];
        self.r[14] = self.bank_r14[new];
        self.spsr = self.bank_spsr[new];
        self.cpsr = (self.cpsr & !0x1F) | new_mode.bits();
    }

    fn write_cpsr(&mut self, value: u32, mask: u32) {
        self.write_cpsr_inner(value, mask, true);
    }

    fn write_cpsr_inner(&mut self, value: u32, mask: u32, record_mode_change: bool) {
        // In User mode only the condition flags are writable; writes to the
        // control and interrupt fields are ignored.
        let mask = if self.mode == Mode::User {
            mask & 0xF000_0000
        } else {
            mask
        };
        // The mode is selected by the resulting mode field, not by the
        // operand alone: a partial write (for example CPSR[0] only) keeps the
        // remaining mode bits from the old CPSR.
        let new_cpsr = (self.cpsr & !mask) | (value & mask);
        let new_mode = Mode::from_bits(new_cpsr);
        if mask & 0x1F != 0 && self.mode != Mode::User && new_mode != self.mode {
            let from = self.mode;
            self.switch_mode(new_mode);
            if record_mode_change {
                self.push_event(
                    self.last_pc,
                    CpuEventKind::ModeChange { from, to: new_mode },
                );
            }
        }
        let new_cpsr = (new_cpsr & !0x1F) | self.mode.bits();
        self.cpsr = new_cpsr;
    }

    fn restore_cpsr(&mut self, value: u32) {
        self.write_cpsr_inner(value, 0xFFFF_FFFF, false);
    }

    fn user_reg(&self, i: usize) -> u32 {
        // In User/System mode the user bank *is* the live register file.
        if self.mode.bank() == 0 {
            return self.r[i];
        }
        match i {
            8..=12 => {
                if self.mode == Mode::Fiq {
                    self.user_r8_12[i - 8]
                } else {
                    self.r[i]
                }
            }
            13 => self.bank_r13[0],
            14 => self.bank_r14[0],
            _ => self.r[i],
        }
    }

    fn set_user_reg(&mut self, i: usize, value: u32) {
        // In User/System mode the user bank *is* the live register file.
        if self.mode.bank() == 0 {
            self.r[i] = value;
            return;
        }
        match i {
            8..=12 => {
                if self.mode == Mode::Fiq {
                    self.user_r8_12[i - 8] = value;
                } else {
                    self.r[i] = value;
                }
            }
            13 => self.bank_r13[0] = value,
            14 => self.bank_r14[0] = value,
            _ => self.r[i] = value,
        }
    }

    /// Enter an exception.
    ///
    /// The mode's banked R13/R14 and SPSR are swapped in, the old CPSR is saved
    /// as SPSR, and R14 is set to the address of the instruction that was about
    /// to execute plus `return_offset`:
    ///
    /// * 4 for IRQ, FIQ, SWI, undefined and prefetch abort, returned from with
    ///   `SUBS PC, LR, #4` (or `MOVS PC, LR` for SWI/undefined),
    /// * 8 for data abort, so a handler that retries the faulting access
    ///   returns with `SUBS PC, LR, #8`.
    ///
    /// Interrupt masking follows ARMv3: FIQ entry sets I and F, IRQ and SWI
    /// entry set I, and abort and undefined entry leave both masks unchanged.
    fn enter_exception(
        &mut self,
        vector: u32,
        mode: Mode,
        return_offset: u32,
        swi_number: Option<u32>,
    ) {
        let from_mode = self.mode;
        let pc = self.r[15];
        let spsr = self.cpsr;
        self.switch_mode(mode);
        self.spsr = spsr;
        self.bank_spsr[mode.bank()] = spsr;
        self.cpsr = (self.cpsr & !0x1F) | mode.bits();
        self.cpsr &= !FLAG_T;
        if matches!(mode, Mode::Fiq | Mode::Irq | Mode::Supervisor) {
            self.cpsr |= FLAG_I;
        }
        if mode == Mode::Fiq {
            self.cpsr |= FLAG_F;
        }
        self.r[14] = self.r[15].wrapping_add(return_offset);
        self.r[15] = vector;
        self.branched = true;
        let exception = match vector {
            VECTOR_UNDEFINED => ExceptionKind::Undefined,
            VECTOR_SWI => ExceptionKind::Swi,
            VECTOR_PREFETCH_ABORT => ExceptionKind::PrefetchAbort,
            VECTOR_DATA_ABORT => ExceptionKind::DataAbort,
            VECTOR_IRQ => ExceptionKind::Irq,
            VECTOR_FIQ => ExceptionKind::Fiq,
            _ => ExceptionKind::Reset,
        };
        self.push_event(
            pc,
            CpuEventKind::Exception {
                exception,
                vector,
                from_mode,
                to_mode: mode,
                lr: self.r[14],
                spsr,
                swi_number,
            },
        );
    }

    /// Entry hook for a failed instruction fetch.
    ///
    /// A memory system that cannot fetch the instruction at the current PC
    /// calls this instead of letting the instruction execute. `LR_abt` is the
    /// faulting address plus 4, so the handler returns to the faulting
    /// instruction with `SUBS PC, LR, #4`. The ARM60 has no fault address
    /// register, so the handler recovers the address from the instruction.
    pub fn take_prefetch_abort(&mut self) {
        self.exceptions.prefetch_abort += 1;
        self.enter_exception(VECTOR_PREFETCH_ABORT, Mode::Abort, 4, None);
    }

    /// Entry hook for a failed data access.
    ///
    /// A memory system that cannot complete a load or store calls this. The
    /// link register is the faulting instruction plus 8 (the address of the
    /// next instruction in the pipeline), so a handler that retries the access
    /// returns with `SUBS PC, LR, #8`.
    pub fn take_data_abort(&mut self) {
        self.exceptions.data_abort += 1;
        self.enter_exception(VECTOR_DATA_ABORT, Mode::Abort, 8, None);
    }

    /// Take the undefined-instruction exception, recording the encoding.
    fn take_undefined(&mut self, insn: u32) {
        self.stats.undefined += 1;
        self.stats.last_undefined = insn;
        self.exceptions.undefined += 1;
        self.enter_exception(VECTOR_UNDEFINED, Mode::Undefined, 4, None);
    }

    /// Extra memory wait for an instruction/vector fetch beyond the single
    /// DRAM fetch already covered by the S cycle of the class cost.
    ///
    /// `bus.fetch_cycles()` reports 1 for DRAM and 17 for ROM; subtracting 1
    /// keeps ROM wait states (16) without double-counting DRAM fetch cycles.
    fn fetch_wait<B: Bus>(bus: &mut B, addr: u32) -> u32 {
        bus.fetch_cycles(addr).saturating_sub(1)
    }

    /// Pure encoding check mirroring the MRS/MSR branch of `try_mrs_msr`.
    fn is_mrs_msr(insn: u32) -> bool {
        insn & 0x0FBF_0FFF == 0x010F_0000
            || insn & 0x0FB0_FFF0 == 0x0120_F000
            || insn & 0x0FB0_F000 == 0x0320_F000
    }

    /// ARM60 S/I/N cycle cost of `insn` (excluding extra memory wait).
    ///
    /// Behavioral facts from FiveDo `Arm60.cs`: S=1, I=1 (lines 28-29) and
    /// N=4 for the default FreeDO-compatible timing mode (line 87). Step starts
    /// at `-Scycle` (line 335), so each charge below is the additional cost on
    /// top of S=1:
    /// - condition fail: S only (lines 335, 348)
    /// - MRS/MSR, DP writing PC/CPSR: I+N (lines 729, 752)
    /// - register-shifted DP operand: +I (line 673)
    /// - MUL: min(16, ((CalcBits(Rs)+5)>>1)-1) (lines 551-552)
    /// - halfword/swap: 2N+I (line 625)
    /// - LDR: N+I, +S+N if Rd=PC (lines 841, 844)
    /// - STR: -S+2N (line 874)
    /// - LDM: (n-1)S+N+I, +S+N if PC in list (lines 902, 1007)
    /// - STM: (n-2)S+2N (line 1091)
    /// - B, SWI, undefined: S+N (lines 1104, 1109, 1144)
    /// - exception entry (EnterFiq/EnterIrq, lines 1152-1159): S only; returns
    ///   are priced by the DP/LDM PC charges above.
    fn instruction_cycles(&self, insn: u32) -> u32 {
        const S: u32 = 1;
        const I: u32 = 1;
        const N: u32 = N_CYCLES;
        if DATA_ACCESS_ONLY
            && !((insn >> 26) & 0x3 == 0b01 || insn & 0x0FB0_0FF0 == 0x0100_0090)
        {
            return S;
        }
        if !Self::cond(insn >> 28, self.cpsr) {
            return S;
        }
        let extra = match (insn >> 26) & 0x3 {
            0b00 => {
                if Self::is_mrs_msr(insn) {
                    I + N
                } else if insn & 0x0FC0_00F0 == 0x0000_0090 {
                    let rs = self.reg(((insn >> 8) & 0xF) as usize);
                    let bits = 32 - rs.leading_zeros();
                    ((bits + 5) >> 1).saturating_sub(1).min(16)
                } else if insn & 0x0F80_00F0 == 0x0080_0090 {
                    // Long multiply has no dedicated `_cycles -=` site in Arm60.cs.
                    0
                } else if insn & 0x0FB0_0FF0 == 0x0100_0090 {
                    2 * N + I
                } else if insn & 0x0E00_0090 == 0x0000_0090
                    && (insn >> 5) & 3 != 0
                    && (insn & (1 << 20) != 0 || (insn >> 5) & 3 == 1)
                {
                    2 * N + I
                } else if insn & 0x0200_0090 == 0x0000_0090 {
                    S + N
                } else {
                    let mut c = 0;
                    if insn & (1 << 25) == 0 && insn & (1 << 4) != 0 {
                        c += I;
                    }
                    let rd = (insn >> 12) & 0xF;
                    let write = !matches!((insn >> 21) & 0xF, 0x8..=0xB);
                    if write && rd == 15 {
                        c += I + N;
                    }
                    c
                }
            }
            0b01 => {
                let load = insn & (1 << 20) != 0;
                let rd = (insn >> 12) & 0xF;
                if load {
                    N + I + if rd == 15 { S + N } else { 0 }
                } else {
                    (-(S as i32) + 2 * (N as i32)) as u32
                }
            }
            0b10 => {
                if insn & (1 << 25) != 0 {
                    S + N
                } else {
                    let count = (insn & 0xFFFF).count_ones();
                    let load = insn & (1 << 20) != 0;
                    if count == 0 {
                        // Empty list takes the undefined exception in block_transfer.
                        S + N
                    } else if load {
                        (count - 1) * S + N + I + if insn & 0x8000 != 0 { S + N } else { 0 }
                    } else {
                        count.saturating_sub(2) * S + 2 * N
                    }
                }
            }
            // SWI (line 1109) and coprocessor/undefined (line 1144).
            _ => S + N,
        };
        S + extra
    }

    /// Execute one instruction.
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> StepResult {
        if self.halted {
            return StepResult::Halted;
        }
        if self.fiq_line && !self.flag(FLAG_F) {
            self.exceptions.fiq += 1;
            self.last_insn_valid = false;
            let cost = 1 + Self::fetch_wait(bus, VECTOR_FIQ);
            self.enter_exception(VECTOR_FIQ, Mode::Fiq, 4, None);
            self.cycles += cost as u64;
            bus.tick(cost);
            return StepResult::Executed;
        }
        if self.irq_line && !self.flag(FLAG_I) {
            self.exceptions.irq += 1;
            self.last_insn_valid = false;
            let cost = 1 + Self::fetch_wait(bus, VECTOR_IRQ);
            self.enter_exception(VECTOR_IRQ, Mode::Irq, 4, None);
            self.cycles += cost as u64;
            bus.tick(cost);
            return StepResult::Executed;
        }
        let pc = self.r[15];
        let insn = bus.fetch32(pc & !3);
        let cost = self.instruction_cycles(insn) + Self::fetch_wait(bus, pc);
        self.last_pc = pc;
        self.last_insn = insn;
        self.last_insn_valid = true;
        self.branched = false;
        self.execute(bus, insn);
        if !self.branched {
            self.r[15] = pc.wrapping_add(4);
        }
        self.cycles += cost as u64;
        self.stats.instructions += 1;
        bus.tick(cost);
        StepResult::Executed
    }

    /// Execute `count` instructions (or until halted).
    pub fn run<B: Bus>(&mut self, bus: &mut B, count: u64) -> u64 {
        let mut done = 0;
        while done < count {
            if self.step(bus) == StepResult::Halted {
                break;
            }
            done += 1;
        }
        done
    }

    #[inline]
    fn cond(cond: u32, cpsr: u32) -> bool {
        let n = cpsr & FLAG_N != 0;
        let z = cpsr & FLAG_Z != 0;
        let c = cpsr & FLAG_C != 0;
        let v = cpsr & FLAG_V != 0;
        match cond {
            0x0 => z,
            0x1 => !z,
            0x2 => c,
            0x3 => !c,
            0x4 => n,
            0x5 => !n,
            0x6 => v,
            0x7 => !v,
            0x8 => c && !z,
            0x9 => !c || z,
            0xA => n == v,
            0xB => n != v,
            0xC => !z && n == v,
            0xD => z || n != v,
            0xE => true,
            _ => false,
        }
    }

    fn execute<B: Bus>(&mut self, bus: &mut B, insn: u32) {
        let cond = insn >> 28;
        if !Self::cond(cond, self.cpsr) {
            return;
        }
        match (insn >> 26) & 0x3 {
            0b00 => {
                if self.try_mrs_msr(insn) {
                    // handled
                } else if insn & 0x0FC0_00F0 == 0x0000_0090 {
                    self.mul(insn);
                } else if insn & 0x0F80_00F0 == 0x0080_0090 {
                    self.mul_long(insn);
                } else if insn & 0x0FB0_0FF0 == 0x0100_0090 {
                    self.swap(bus, insn);
                } else if insn & 0x0E00_0090 == 0x0000_0090
                    && (insn >> 5) & 3 != 0
                    && (insn & (1 << 20) != 0 || (insn >> 5) & 3 == 1)
                {
                    // Extra load/store. SH=10 and SH=11 exist only as loads
                    // (LDRSB/LDRSH); with L=0 they are undefined on ARMv3 and
                    // fall through to the reserved-space check below.
                    self.halfword_transfer(bus, insn);
                } else if insn & 0x0200_0090 == 0x0000_0090 {
                    // Reserved multiply/swap encoding space (bits 7-4 = 1001
                    // with bit 25 clear). Bit 7 is SBZ in a register-shifted
                    // data-processing operand, so this is undefined on ARMv3.
                    self.take_undefined(insn);
                } else {
                    self.data_processing(bus, insn);
                }
            }
            0b01 => self.single_transfer(bus, insn),
            0b10 => {
                if insn & (1 << 25) != 0 {
                    self.branch(insn);
                } else {
                    self.block_transfer(bus, insn);
                }
            }
            _ => {
                if insn & 0x0F00_0000 == 0x0F00_0000 {
                    self.exceptions.swi += 1;
                    self.enter_exception(VECTOR_SWI, Mode::Supervisor, 4, Some(insn & 0x00FF_FFFF));
                } else {
                    // Coprocessor space: CDP, MCR, MRC, LDC and STC. The ARM60
                    // has no coprocessor, so all of them are undefined.
                    self.stats.coprocessor += 1;
                    self.take_undefined(insn);
                }
            }
        }
    }

    fn shift_imm(&self, value: u32, ty: u32, amount: u32, carry_in: bool) -> (u32, bool) {
        match ty {
            0 => match amount {
                0 => (value, carry_in),
                a if a < 32 => (value << a, (value >> (32 - a)) & 1 != 0),
                32 => (0, value & 1 != 0),
                _ => (0, false),
            },
            1 => match amount {
                0 | 32 => (0, value & 0x8000_0000 != 0),
                a if a < 32 => (value >> a, (value >> (a - 1)) & 1 != 0),
                _ => (0, false),
            },
            2 => match amount {
                0 | 32 => {
                    let sign = value & 0x8000_0000 != 0;
                    (if sign { u32::MAX } else { 0 }, sign)
                }
                a if a < 32 => {
                    let v = ((value as i32) >> a) as u32;
                    (v, (value >> (a - 1)) & 1 != 0)
                }
                _ => {
                    let sign = value & 0x8000_0000 != 0;
                    (if sign { u32::MAX } else { 0 }, sign)
                }
            },
            _ => match amount {
                0 => {
                    // RRX
                    (value >> 1 | (carry_in as u32) << 31, value & 1 != 0)
                }
                a => {
                    let r = value.rotate_right(a & 31);
                    (r, r & 0x8000_0000 != 0)
                }
            },
        }
    }

    fn shift_reg(&self, value: u32, ty: u32, amount: u32, carry_in: bool) -> (u32, bool) {
        if amount == 0 {
            return (value, carry_in);
        }
        match ty {
            0 => match amount {
                a if a < 32 => (value << a, (value >> (32 - a)) & 1 != 0),
                32 => (0, value & 1 != 0),
                _ => (0, false),
            },
            1 => match amount {
                a if a < 32 => (value >> a, (value >> (a - 1)) & 1 != 0),
                32 => (0, value & 0x8000_0000 != 0),
                _ => (0, false),
            },
            2 => match amount {
                a if a < 32 => (((value as i32) >> a) as u32, (value >> (a - 1)) & 1 != 0),
                _ => {
                    let sign = value & 0x8000_0000 != 0;
                    (if sign { u32::MAX } else { 0 }, sign)
                }
            },
            _ => match amount & 31 {
                0 => (value, value & 0x8000_0000 != 0),
                a => {
                    let r = value.rotate_right(a);
                    (r, r & 0x8000_0000 != 0)
                }
            },
        }
    }

    fn operand2(&self, insn: u32) -> (u32, Option<bool>) {
        let carry_in = self.carry();
        if insn & (1 << 25) != 0 {
            let imm = insn & 0xFF;
            let rot = ((insn >> 8) & 0xF) * 2;
            let value = imm.rotate_right(rot);
            let carry = if rot == 0 {
                carry_in
            } else {
                value & 0x8000_0000 != 0
            };
            (value, Some(carry))
        } else {
            let rm = (insn & 0xF) as usize;
            let value = self.reg(rm);
            let ty = (insn >> 5) & 3;
            if insn & (1 << 4) != 0 {
                let rs = ((insn >> 8) & 0xF) as usize;
                let amount = self.reg(rs) & 0xFF;
                let (v, c) = self.shift_reg(value, ty, amount, carry_in);
                (v, Some(c))
            } else {
                let amount = (insn >> 7) & 0x1F;
                let (v, c) = self.shift_imm(value, ty, amount, carry_in);
                (v, Some(c))
            }
        }
    }

    fn data_processing<B: Bus>(&mut self, _bus: &mut B, insn: u32) {
        let opcode = (insn >> 21) & 0xF;
        let s = insn & (1 << 20) != 0;
        let rn = ((insn >> 16) & 0xF) as usize;
        let rd = ((insn >> 12) & 0xF) as usize;
        let (op2, shifter_carry) = self.operand2(insn);
        let a = self.reg(rn);
        let carry = self.carry() as u32;

        let test_only = matches!(opcode, 0x8..=0xB);
        let write = !test_only;
        let result: u32;
        let set_flags = s || test_only;
        let mut logical = false;

        match opcode {
            0x0 => {
                result = a & op2;
                logical = true;
            }
            0x1 => {
                result = a ^ op2;
                logical = true;
            }
            0x2 => {
                let (r, c, v) = sub_with_carry(a, op2, true);
                result = r;
                if set_flags {
                    self.set_c(c);
                    self.cpsr = (self.cpsr & !FLAG_V) | if v { FLAG_V } else { 0 };
                }
            }
            0x3 => {
                let (r, c, v) = sub_with_carry(op2, a, true);
                result = r;
                if set_flags {
                    self.set_c(c);
                    self.cpsr = (self.cpsr & !FLAG_V) | if v { FLAG_V } else { 0 };
                }
            }
            0x4 => {
                let (r, c, v) = add_with_carry(a, op2, false);
                result = r;
                if set_flags {
                    self.set_c(c);
                    self.cpsr = (self.cpsr & !FLAG_V) | if v { FLAG_V } else { 0 };
                }
            }
            0x5 => {
                let (r, c, v) = add_with_carry(a, op2, carry != 0);
                result = r;
                if set_flags {
                    self.set_c(c);
                    self.cpsr = (self.cpsr & !FLAG_V) | if v { FLAG_V } else { 0 };
                }
            }
            0x6 => {
                // SBC: a - b - !C, and sub_with_carry takes the carry as C.
                let (r, c, v) = sub_with_carry(a, op2, carry != 0);
                result = r;
                if set_flags {
                    self.set_c(c);
                    self.cpsr = (self.cpsr & !FLAG_V) | if v { FLAG_V } else { 0 };
                }
            }
            0x7 => {
                // RSC: b - a - !C
                let (r, c, v) = sub_with_carry(op2, a, carry != 0);
                result = r;
                if set_flags {
                    self.set_c(c);
                    self.cpsr = (self.cpsr & !FLAG_V) | if v { FLAG_V } else { 0 };
                }
            }
            0x8 => {
                result = a & op2;
                logical = true;
            }
            0x9 => {
                result = a ^ op2;
                logical = true;
            }
            0xA => {
                let (r, c, v) = sub_with_carry(a, op2, true);
                result = r;
                if set_flags {
                    self.set_c(c);
                    self.cpsr = (self.cpsr & !FLAG_V) | if v { FLAG_V } else { 0 };
                }
            }
            0xB => {
                let (r, c, v) = add_with_carry(a, op2, false);
                result = r;
                if set_flags {
                    self.set_c(c);
                    self.cpsr = (self.cpsr & !FLAG_V) | if v { FLAG_V } else { 0 };
                }
            }
            0xC => {
                result = a | op2;
                logical = true;
            }
            0xD => {
                result = op2;
                logical = true;
            }
            0xE => {
                result = a & !op2;
                logical = true;
            }
            _ => {
                result = !op2;
                logical = true;
            }
        }

        if logical {
            if let Some(c) = shifter_carry {
                if set_flags {
                    self.set_c(c);
                }
            }
        }
        if set_flags {
            self.set_nz(result);
        }

        if write {
            if rd == 15 && s {
                let from_mode = self.mode;
                let spsr = self.spsr;
                self.restore_cpsr(self.spsr);
                self.push_event(
                    self.last_pc,
                    CpuEventKind::Return {
                        from_mode,
                        to_mode: self.mode,
                        pc: result,
                        spsr,
                    },
                );
                self.r[15] = result;
                self.branched = true;
            } else {
                self.set_reg(rd, result);
            }
        }
    }

    fn mul(&mut self, insn: u32) {
        let s = insn & (1 << 20) != 0;
        let rd = ((insn >> 16) & 0xF) as usize;
        let rn = ((insn >> 12) & 0xF) as usize;
        let rs = ((insn >> 8) & 0xF) as usize;
        let rm = (insn & 0xF) as usize;
        let acc = if insn & (1 << 21) != 0 {
            self.reg(rn)
        } else {
            0
        };
        let result = self.reg(rm).wrapping_mul(self.reg(rs)).wrapping_add(acc);
        self.set_reg(rd, result);
        if s {
            self.set_nz(result);
        }
    }

    fn mul_long(&mut self, insn: u32) {
        let s = insn & (1 << 20) != 0;
        let signed = insn & (1 << 22) != 0;
        let accumulate = insn & (1 << 21) != 0;
        let rd_hi = ((insn >> 16) & 0xF) as usize;
        let rd_lo = ((insn >> 12) & 0xF) as usize;
        let rs = ((insn >> 8) & 0xF) as usize;
        let rm = (insn & 0xF) as usize;
        let acc: u64 = if accumulate {
            ((self.reg(rd_hi) as u64) << 32) | self.reg(rd_lo) as u64
        } else {
            0
        };
        let result: u64 = if signed {
            ((self.reg(rm) as i32 as i64) * (self.reg(rs) as i32 as i64)) as u64
        } else {
            (self.reg(rm) as u64) * (self.reg(rs) as u64)
        }
        .wrapping_add(acc);
        self.r[rd_hi] = (result >> 32) as u32;
        self.r[rd_lo] = result as u32;
        if s {
            self.cpsr &= !(FLAG_N | FLAG_Z);
            if result & (1 << 63) != 0 {
                self.cpsr |= FLAG_N;
            }
            if result == 0 {
                self.cpsr |= FLAG_Z;
            }
        }
    }

    fn swap<B: Bus>(&mut self, bus: &mut B, insn: u32) {
        let byte = insn & (1 << 22) != 0;
        let rn = ((insn >> 16) & 0xF) as usize;
        let rd = ((insn >> 12) & 0xF) as usize;
        let rm = (insn & 0xF) as usize;
        let addr = self.reg(rn);
        if byte {
            let data = bus.read8(addr);
            bus.write8(addr, self.reg(rm) & 0xFF);
            self.set_reg(rd, data & 0xFF);
        } else {
            let aligned = addr & !3;
            let data = bus.read32(aligned);
            bus.write32(aligned, self.reg(rm));
            self.set_reg(rd, data);
        }
    }

    fn halfword_transfer<B: Bus>(&mut self, bus: &mut B, insn: u32) {
        let pre = insn & (1 << 24) != 0;
        let up = insn & (1 << 23) != 0;
        let immediate = insn & (1 << 22) != 0;
        let writeback = insn & (1 << 21) != 0;
        let load = insn & (1 << 20) != 0;
        let rn = ((insn >> 16) & 0xF) as usize;
        let rd = ((insn >> 12) & 0xF) as usize;
        let op = (insn >> 5) & 3; // 1 = H, 2 = SB, 3 = SH
        let offset = if immediate {
            ((insn >> 4) & 0xF0) | (insn & 0xF)
        } else {
            self.reg((insn & 0xF) as usize)
        };
        let base = self.reg(rn);
        let address = if pre {
            if up {
                base.wrapping_add(offset)
            } else {
                base.wrapping_sub(offset)
            }
        } else {
            base
        };

        if load {
            let value = match op {
                1 => bus.read16(address) & 0xFFFF,
                2 => {
                    let b = bus.read8(address) & 0xFF;
                    ((b as i32) << 24 >> 24) as u32
                }
                _ => {
                    let h = bus.read16(address) & 0xFFFF;
                    ((h as i32) << 16 >> 16) as u32
                }
            };
            self.set_reg(rd, value);
        } else {
            bus.write16(address, self.reg(rd) & 0xFFFF);
        }
        if !pre || writeback {
            let new_base = if up {
                base.wrapping_add(offset)
            } else {
                base.wrapping_sub(offset)
            };
            self.set_reg(rn, new_base);
        }
    }

    fn single_transfer<B: Bus>(&mut self, bus: &mut B, insn: u32) {
        let pre = insn & (1 << 24) != 0;
        let up = insn & (1 << 23) != 0;
        let byte = insn & (1 << 22) != 0;
        let writeback = insn & (1 << 21) != 0;
        let load = insn & (1 << 20) != 0;
        let rn = ((insn >> 16) & 0xF) as usize;
        let rd = ((insn >> 12) & 0xF) as usize;
        let offset = if insn & (1 << 25) != 0 {
            let rm = (insn & 0xF) as usize;
            let ty = (insn >> 5) & 3;
            if insn & (1 << 4) != 0 {
                let rs = ((insn >> 8) & 0xF) as usize;
                let amount = self.reg(rs) & 0xFF;
                self.shift_reg(self.reg(rm), ty, amount, self.carry()).0
            } else {
                let amount = (insn >> 7) & 0x1F;
                self.shift_imm(self.reg(rm), ty, amount, self.carry()).0
            }
        } else {
            insn & 0xFFF
        };
        let base = self.reg(rn);
        let offset_addr = if up {
            base.wrapping_add(offset)
        } else {
            base.wrapping_sub(offset)
        };
        let address = if pre { offset_addr } else { base };

        if load {
            let value = if byte {
                bus.read8(address) & 0xFF
            } else {
                let aligned = address & !3;
                let word = bus.read32(aligned);
                if address & 3 != 0 {
                    self.stats.unaligned += 1;
                }
                word.rotate_right((address & 3) * 8)
            };
            self.set_reg(rd, value);
        } else if byte {
            bus.write8(address, self.reg(rd) & 0xFF);
        } else {
            if address & 3 != 0 {
                self.stats.unaligned += 1;
            }
            bus.write32(address & !3, self.reg(rd));
        }
        if !pre || writeback {
            self.set_reg(rn, offset_addr);
        }
    }

    fn block_transfer<B: Bus>(&mut self, bus: &mut B, insn: u32) {
        let pre = insn & (1 << 24) != 0;
        let up = insn & (1 << 23) != 0;
        let user_bank = insn & (1 << 22) != 0;
        let writeback = insn & (1 << 21) != 0;
        let load = insn & (1 << 20) != 0;
        let rn = ((insn >> 16) & 0xF) as usize;
        let list = insn & 0xFFFF;
        let count = list.count_ones();

        if list == 0 {
            // CR-R3-05: the ARM60 hardware behaviour for an empty register
            // list is UNCONFIRMED. ARMv3-generic documentation describes a
            // PC+base-register transfer quirk for empty lists on some
            // ARMv3 cores, but no primary ARM60 source or hardware
            // measurement in this repo confirms whether the ARM60 does
            // that, takes undefined, or does something else. This
            // interpreter currently takes the undefined exception for
            // consistency with other unsupported encodings; that is a
            // placeholder choice, NOT verified hardware compatibility.
            // Do not cite the regression tests as hardware proof.
            self.take_undefined(insn);
            return;
        }

        let base = self.reg(rn);
        let mut addr = if up {
            if pre {
                base.wrapping_add(4)
            } else {
                base
            }
        } else if pre {
            base.wrapping_sub(count * 4)
        } else {
            base.wrapping_sub((count - 1) * 4)
        };

        let return_from_exception = load && user_bank && list & (1 << 15) != 0;

        for i in 0..16 {
            if list & (1 << i) == 0 {
                continue;
            }
            // Word transfers ignore address bits [1:0].
            let access = addr & !3;
            if load {
                let value = bus.read32(access);
                if user_bank && !return_from_exception {
                    self.set_user_reg(i, value);
                } else {
                    self.set_reg(i, value);
                }
            } else {
                let value = if i == 15 {
                    // R15 is not banked, so the S bit does not change it: store
                    // the pipelined PC value like any other PC read.
                    self.reg(15)
                } else if user_bank {
                    self.user_reg(i)
                } else {
                    self.reg(i)
                };
                bus.write32(access, value);
            }
            addr = addr.wrapping_add(4);
        }

        if writeback {
            let new_base = if up {
                base.wrapping_add(count * 4)
            } else {
                base.wrapping_sub(count * 4)
            };
            // ARM: when the base is in the list, LDM keeps the loaded value.
            if !(load && list & (1 << rn) != 0) {
                self.set_reg(rn, new_base);
            }
        }
        if return_from_exception {
            let from_mode = self.mode;
            let spsr = self.spsr;
            let pc = self.r[15];
            self.restore_cpsr(self.spsr);
            self.push_event(
                self.last_pc,
                CpuEventKind::Return {
                    from_mode,
                    to_mode: self.mode,
                    pc,
                    spsr,
                },
            );
            self.branched = true;
        }
    }

    fn branch(&mut self, insn: u32) {
        let link = insn & (1 << 24) != 0;
        let mut offset = ((insn & 0x00FF_FFFF) << 2) as i32;
        if offset & 0x0200_0000 != 0 {
            offset -= 0x0400_0000;
        }
        let target = self.r[15].wrapping_add(8).wrapping_add(offset as u32);
        if link {
            self.r[14] = self.r[15].wrapping_add(4);
        }
        self.set_reg(15, target);
    }

    /// Execute a MRS/MSR instruction if the encoding matches.
    fn try_mrs_msr(&mut self, insn: u32) -> bool {
        if insn & 0x0FBF_0FFF == 0x010F_0000 {
            let rd = ((insn >> 12) & 0xF) as usize;
            let spsr = insn & (1 << 22) != 0;
            let value = if spsr { self.spsr } else { self.cpsr };
            self.set_reg(rd, value);
            return true;
        }
        let (is_msr, immediate) = if insn & 0x0FB0_FFF0 == 0x0120_F000 {
            (true, false)
        } else if insn & 0x0FB0_F000 == 0x0320_F000 {
            (true, true)
        } else {
            (false, false)
        };
        if !is_msr {
            return false;
        }
        let spsr = insn & (1 << 22) != 0;
        let field_mask = (insn >> 16) & 0xF;
        let mut mask = 0u32;
        if field_mask & 1 != 0 {
            mask |= 0x0000_00FF;
        }
        if field_mask & 2 != 0 {
            mask |= 0x0000_FF00;
        }
        if field_mask & 4 != 0 {
            mask |= 0x00FF_0000;
        }
        if field_mask & 8 != 0 {
            mask |= 0xFF00_0000;
        }
        let value = if immediate {
            let imm = insn & 0xFF;
            let rot = ((insn >> 8) & 0xF) * 2;
            imm.rotate_right(rot)
        } else {
            self.reg((insn & 0xF) as usize)
        };
        if spsr {
            self.spsr = (self.spsr & !mask) | (value & mask);
            self.bank_spsr[self.mode.bank()] = self.spsr;
        } else {
            self.write_cpsr(value, mask);
        }
        true
    }
}

fn add_with_carry(a: u32, b: u32, carry: bool) -> (u32, bool, bool) {
    let c = carry as u32;
    let sum = a as u64 + b as u64 + c as u64;
    let result = sum as u32;
    let carry_out = sum > u32::MAX as u64;
    let overflow = ((a ^ result) & (b ^ result) & 0x8000_0000) != 0;
    (result, carry_out, overflow)
}

fn sub_with_carry(a: u32, b: u32, carry: bool) -> (u32, bool, bool) {
    // a - b - !carry
    let borrow = !carry;
    let result = a.wrapping_sub(b).wrapping_sub(borrow as u32);
    let carry_out = (a as u64) >= (b as u64 + borrow as u64);
    let overflow = ((a ^ b) & (a ^ result) & 0x8000_0000) != 0;
    (result, carry_out, overflow)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::testbus::FlatBus;

    fn bus_with(code: &[u32]) -> FlatBus {
        let mut bus = FlatBus::new(0x10000);
        for (i, insn) in code.iter().enumerate() {
            bus.write_word(i as u32 * 4, *insn);
        }
        bus
    }

    #[test]
    fn mov_add_sub_flags() {
        // MOV r0, #5 ; ADD r1, r0, #3 ; SUBS r2, r1, #8 ; MOV r3, #0
        let mut bus = bus_with(&[0xE3A0_0005, 0xE280_1003, 0xE251_2008, 0xE3A0_3000]);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 4);
        assert_eq!(cpu.r[0], 5);
        assert_eq!(cpu.r[1], 8);
        assert_eq!(cpu.r[2], 0);
        assert!(cpu.cpsr & FLAG_Z != 0);
        assert!(cpu.cpsr & FLAG_C != 0); // 8 - 8 does not borrow
    }

    #[test]
    fn load_store_big_endian() {
        // MOV r0,#0x1000 ; MOV r1,#0x12345678 ; STR r1,[r0] ; LDR r2,[r0]
        let mut bus = bus_with(&[
            0xE3A0_0A01, // mov r0,#0x1000 (rotated immediate 1 -> 0x400? no) use literal below
        ]);
        // Write explicit instructions instead.
        bus.write_word(0, 0xE3A0_0B01); // MOV r0, #0x400
        bus.write_word(4, 0xE59F_100C); // LDR r1, [pc, #12] -> 24
        bus.write_word(8, 0xE580_1000); // STR r1, [r0]
        bus.write_word(12, 0xE590_2000); // LDR r2, [r0]
        bus.write_word(16, 0xEAFF_FFFE); // B .
        bus.write_word(24, 0x1234_5678); // literal
        let mut cpu = Arm60::new();
        cpu.r[15] = 0;
        cpu.run(&mut bus, 4);
        assert_eq!(cpu.r[0], 0x400);
        assert_eq!(cpu.r[2], 0x1234_5678);
        // Big-endian byte order in memory.
        assert_eq!(&bus.mem[0x400..0x404], &[0x12, 0x34, 0x56, 0x78]);
    }

    #[test]
    fn block_transfer_roundtrip() {
        // r0 = 0x800; r1..r3 = 1..3; STMIA r0!,{r1-r3}; r7 = 0x800; LDMIA r7,{r4-r6}
        let mut bus = bus_with(&[
            0xE3A0_0B02, // mov r0,#0x800
            0xE3A0_1001, // mov r1,#1
            0xE3A0_2002, // mov r2,#2
            0xE3A0_3003, // mov r3,#3
            0xE8A0_000E, // stmia r0!, {r1,r2,r3}
            0xE3A0_7B02, // mov r7,#0x800
            0xE897_0070, // ldmia r7, {r4,r5,r6}
        ]);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 7);
        assert_eq!(cpu.r[0], 0x80C);
        assert_eq!((cpu.r[4], cpu.r[5], cpu.r[6]), (1, 2, 3));
    }

    #[test]
    fn branch_and_link() {
        // BL at 0 -> target 8 (skips the instruction at 4), LR = 4
        let mut bus = bus_with(&[0xEB00_0000, 0xE3A0_0001, 0xE3A0_1002]);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 2);
        assert_eq!(cpu.r[14], 4);
        assert_eq!(cpu.r[15], 12);
        assert_eq!(cpu.r[0], 0, "instruction at 4 must be skipped");
        assert_eq!(cpu.r[1], 2);
    }

    #[test]
    fn multiply_and_long_multiply() {
        // r0=7; r1=6; MUL r2,r0,r1; UMULL r3,r4,r0,r1
        let mut bus = bus_with(&[
            0xE3A0_0007,
            0xE3A0_1006,
            0xE002_0190, // mul r2, r1, r0
            0xE0A3_4190, // umull r4, r3, r0, r1  (rdhi=3, rdlo=4)
        ]);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 4);
        assert_eq!(cpu.r[2], 42);
        assert_eq!(cpu.r[3], 0);
        assert_eq!(cpu.r[4], 42);
    }

    #[test]
    fn swi_enters_supervisor() {
        let mut bus = bus_with(&[0xEF00_0000]);
        let mut cpu = Arm60::new();
        // Start in user mode to check the exception.
        cpu.cpsr = MODE_USER_BITS;
        cpu.mode = Mode::User;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Supervisor);
        assert_eq!(cpu.r[15], VECTOR_SWI);
        assert_eq!(cpu.r[14], 4);
        assert!(cpu.cpsr & FLAG_I != 0);
    }

    #[test]
    fn exception_delivery_invalidates_the_last_instruction() {
        let mut bus = bus_with(&[0xE1A0_0000]);
        let mut cpu = Arm60::new();
        cpu.irq_line = true;
        cpu.cpsr &= !FLAG_I;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Irq);
        assert!(
            !cpu.last_insn_valid,
            "an exception entry is not an instruction"
        );
    }

    #[test]
    fn event_log_records_swi_entry_and_return() {
        let mut bus = bus_with(&[0xEF00_0042]);
        bus.write_word(VECTOR_SWI, 0xE1B0_F00E); // movs pc, lr
        let mut cpu = Arm60::new();
        cpu.cpsr = MODE_USER_BITS;
        cpu.mode = Mode::User;
        cpu.enable_event_log(16);
        cpu.step(&mut bus);
        let events = cpu.drain_events();
        assert_eq!(events.len(), 1);
        match events[0].kind {
            CpuEventKind::Exception {
                exception: ExceptionKind::Swi,
                swi_number: Some(0x42),
                from_mode: Mode::User,
                to_mode: Mode::Supervisor,
                ..
            } => {}
            other => panic!("unexpected event {other:?}"),
        }

        cpu.r[0] = 0x1234;
        cpu.step(&mut bus);
        let events = cpu.drain_events();
        assert_eq!(events.len(), 1);
        match events[0].kind {
            CpuEventKind::Return {
                from_mode: Mode::Supervisor,
                to_mode: Mode::User,
                pc: 4,
                ..
            } => {}
            other => panic!("unexpected event {other:?}"),
        }
    }

    #[test]
    fn event_log_is_bounded_and_disabled_by_default() {
        let mut bus = bus_with(&[0xEF00_0001]);
        let mut cpu = Arm60::new();
        cpu.step(&mut bus);
        assert!(cpu.drain_events().is_empty());
        cpu.enable_event_log(1);
        cpu.r[15] = 0;
        cpu.step(&mut bus);
        cpu.r[15] = 0;
        cpu.step(&mut bus);
        let events = cpu.drain_events();
        assert_eq!(events.len(), 1);
        match events[0].kind {
            CpuEventKind::Exception { swi_number, .. } => assert_eq!(swi_number, Some(1)),
            other => panic!("unexpected event {other:?}"),
        }
    }

    #[test]
    fn irq_and_return() {
        // At 0x100: SUBS pc, lr, #4  (exception return)
        let mut bus = FlatBus::new(0x10000);
        bus.write_word(0x100, 0xE25E_F004); // subs pc, lr, #4
        bus.write_word(VECTOR_IRQ, 0xEA00_0000); // b ...
        let mut cpu = Arm60::new();
        cpu.r[15] = 0x100;
        cpu.irq_line = true;
        cpu.cpsr &= !FLAG_I;
        let before = cpu.cpsr;
        cpu.step(&mut bus); // takes IRQ
        assert_eq!(cpu.mode, Mode::Irq);
        assert_eq!(cpu.r[15], VECTOR_IRQ);
        assert_eq!(cpu.r[14], 0x104);
        // Point LR back at a return instruction and execute it.
        cpu.r[14] = 0x104;
        cpu.r[15] = 0x100;
        cpu.irq_line = false;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Supervisor);
        assert_eq!(cpu.cpsr & 0xFF, before & 0xFF);
    }

    #[test]
    fn sbc_uses_carry_in() {
        // r0=0; r1=1; SUBS r2,r1,r0 (C=1); SBC r3,r1,r0 -> 1
        let mut bus = bus_with(&[
            0xE3A0_0000,
            0xE3A0_1001,
            0xE251_2000, // subs r2, r1, #0
            0xE0C1_3000, // sbc r3, r1, r0
        ]);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 4);
        assert_eq!(cpu.r[3], 1);
    }

    #[test]
    fn non_s_arithmetic_preserves_flags() {
        // CMP r0,r1 sets flags; ADD without S must not change CPSR.
        let mut bus = bus_with(&[
            0xE3A0_0000, // mov r0,#0
            0xE3A0_1001, // mov r1,#1
            0xE150_0001, // cmp r0,r1
            0xE3A0_3005, // mov r3,#5
            0xE3A0_4006, // mov r4,#6
            0xE083_2004, // add r2,r3,r4
        ]);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 3);
        let flags = cpu.cpsr & 0xF000_0000;
        cpu.run(&mut bus, 3);
        assert_eq!(cpu.cpsr & 0xF000_0000, flags);
        assert_eq!(cpu.r[2], 11);
    }

    fn run(code: &[u32]) -> (Arm60, FlatBus) {
        let mut bus = bus_with(code);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, code.len() as u64);
        (cpu, bus)
    }

    #[test]
    fn condition_codes_gate_execution() {
        // CMP r0,r1 sets Z (0 == 0); MOVEQ r2,#1 executes; MOVNE r3,#1 does not.
        let (cpu, _) = run(&[
            0xE3A0_0000, // mov r0,#0
            0xE3A0_1000, // mov r1,#0
            0xE150_0001, // cmp r0,r1
            0x03A0_2001, // moveq r2,#1
            0x13A0_3001, // movne r3,#1
        ]);
        assert_eq!(cpu.r[2], 1);
        assert_eq!(cpu.r[3], 0);
    }

    #[test]
    fn barrel_shifter_forms() {
        let (cpu, _) = run(&[
            0xE3A0_1004, // mov r1,#4
            0xE1A0_0101, // mov r0,r1,lsl #2 -> 16
            0xE1A0_0121, // mov r0,r1,lsr #2 -> 1
            0xE1A0_0141, // mov r0,r1,asr #2 -> 1
            0xE1A0_0161, // mov r0,r1,ror #2 -> 1
            0xE1A0_0061, // mov r0,r1,rrx -> 2 (C was set by ror? use value)
        ]);
        // After the sequence the last result is r1 rotated through carry.
        assert_eq!(cpu.r[1], 4);
        assert_eq!(cpu.r[0], 2);
    }

    #[test]
    fn shift_by_register_and_large_shift() {
        let (cpu, _) = run(&[
            0xE3A0_1020, // mov r1,#0x20
            0xE3A0_2020, // mov r2,#0x20
            0xE1A0_0211, // mov r0,r1,lsl r2 -> 0 (shift 32), carry = bit0
            0xE1A0_3012, // mov r3,r2,lsr r0 -> shift by 0: no-op
        ]);
        assert_eq!(cpu.r[0], 0);
        assert_eq!(cpu.r[3], 0x20);
    }

    #[test]
    fn adc_sbc_carry_chain() {
        // 0xFFFFFFFF + 0 -> C=0; ADC adds carry 0.
        let (cpu, _) = run(&[
            0xE3E0_0000, // mvn r0,#0 -> 0xFFFFFFFF
            0xE3A0_1000, // mov r1,#0
            0xE090_2001, // adds r2,r0,r1 -> 0xFFFFFFFF, C=0
            0xE0A0_3001, // adc r3,r0,r1 -> 0xFFFFFFFF + 0 + 0
        ]);
        assert_eq!(cpu.r[2], 0xFFFF_FFFF);
        assert_eq!(cpu.r[3], 0xFFFF_FFFF);
    }

    #[test]
    fn rsb_and_rsc() {
        let (cpu, _) = run(&[
            0xE3A0_0005, // mov r0,#5
            0xE3A0_1003, // mov r1,#3
            0xE061_2000, // rsb r2,r1,r0 -> r0 - r1 = 2
            0xE0E1_3000, // rsc r3,r1,r0 -> r0 - r1 - !C
        ]);
        assert_eq!(cpu.r[2], 2);
        // After RSB (no S) C is unchanged from MOV (C unchanged initially 0),
        // so RSC = 5 - 3 - 1 = 1.
        assert_eq!(cpu.r[3], 1);
    }

    #[test]
    fn test_opcodes_set_flags() {
        let (cpu, _) = run(&[
            0xE3A0_000F, // mov r0,#15
            0xE3A0_1003, // mov r1,#3
            0xE110_0001, // tst r0,r1 -> 3
            0xE130_0001, // teq r0,r1 -> 12
            0xE170_0001, // cmn r0,r1 -> 18
        ]);
        // CMN set V (15+3 has no signed overflow), N=0, Z=0, C=0.
        assert_eq!(cpu.cpsr & FLAG_V, 0);
        assert_eq!(cpu.cpsr & FLAG_N, 0);
    }

    #[test]
    fn single_transfer_addressing_modes() {
        let mut bus = bus_with(&[
            0xE3A0_1B01, // mov r1,#0x400
            0xE3A0_0042, // mov r0,#0x42
            0xE581_0000, // str r0,[r1]
            0xE281_1004, // add r1,r1,#4
            0xE501_0004, // str r0,[r1,#-4]
            0xE511_2004, // ldr r2,[r1,#-4]
            0xE5D1_3004, // ldrb r3,[r1,#-4]
            0xE1C1_50B0, // strh r5,[r1]
            0xE1D1_40B0, // ldrh r4,[r1]
        ]);
        let mut cpu = Arm60::new();
        cpu.r[5] = 0x1234;
        cpu.run(&mut bus, 9);
        assert_eq!(cpu.r[1], 0x404);
        assert_eq!(cpu.r[2], 0x42);
        assert_eq!(cpu.r[3], 0x00, "big-endian byte 0 of 0x00000042");
        assert_eq!(cpu.r[4], 0x1234);
        assert_eq!(bus.read16(0x404), 0x1234);
    }

    #[test]
    fn unaligned_ldr_rotates() {
        let mut bus = bus_with(&[
            0xE3A0_1B01, // mov r1,#0x400
            0xE591_2001, // ldr r2,[r1,#1]
        ]);
        bus.write_word(0x400, 0x1122_3344);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 2);
        assert_eq!(cpu.r[2], 0x4411_2233);
        assert_eq!(cpu.stats.unaligned, 1);
    }

    #[test]
    fn block_transfer_modes() {
        // STMIA and LDMIA plus STMDB/LDMDB roundtrip.
        let (cpu, _) = run(&[
            0xE3A0_0B02, // mov r0,#0x800
            0xE3A0_1001, // mov r1,#1
            0xE3A0_2002, // mov r2,#2
            0xE8A0_0006, // stmia r0!,{r1,r2}
            0xE3A0_0B02, // mov r0,#0x800
            0xE890_0018, // ldmia r0,{r3,r4}
            0xE3A0_0B03, // mov r0,#0xC00
            0xE920_0006, // stmdb r0!,{r1,r2}
            0xE890_0018, // ldmia r0,{r3,r4}
        ]);
        assert_eq!(cpu.r[3], 1);
        assert_eq!(cpu.r[4], 2);
    }

    #[test]
    fn swap_word_and_byte() {
        let mut bus = bus_with(&[
            0xE3A0_1B01, // mov r1,#0x400
            0xE3A0_3001, // mov r3,#1
            0xE3A0_2002, // mov r2,#2
            0xE102_0091, // swp r0,r1,[r2]  (addr 2 -> aligned 0)
            0xE142_1093, // swpb r1,r3,[r2]
        ]);
        bus.write_word(0, 0xDEAD_BEEF);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 5);
        assert_eq!(cpu.r[0], 0xDEAD_BEEF);
        assert_eq!(bus.mem[2], 1);
    }

    #[test]
    fn pc_reads_as_instruction_plus_eight() {
        let (cpu, _) = run(&[0xE1A0_000F]); // mov r0, pc
        assert_eq!(cpu.r[0], 8);
    }

    #[test]
    fn msr_banks_registers() {
        // Start in SVC, set r13, switch to IRQ, set r13, switch back.
        let (cpu, _) = run(&[
            0xE3A0_0000 | 0x13, // mov r0,#0x13 (svc)
            0xE129_F000,        // msr cpsr_c, r0
            0xE3A0_D001,        // mov sp,#1
            0xE3A0_0012,        // mov r0,#0x12 (irq)
            0xE129_F000,        // msr cpsr_c, r0
            0xE3A0_D002,        // mov sp,#2
            0xE3A0_0013,        // mov r0,#0x13
            0xE129_F000,        // msr cpsr_c, r0
        ]);
        assert_eq!(cpu.mode, Mode::Supervisor);
        assert_eq!(cpu.r[13], 1);
    }

    #[test]
    fn fiq_banks_r8_to_r12() {
        let (cpu, _) = run(&[
            0xE3A0_8001, // mov r8,#1 (user bank)
            0xE3A0_0011, // mov r0,#0x11 (fiq)
            0xE129_F000, // msr cpsr_c, r0
            0xE3A0_8002, // mov r8,#2 (fiq bank)
            0xE3A0_001F, // mov r0,#0x1F (system)
            0xE129_F000, // msr cpsr_c, r0
        ]);
        assert_eq!(cpu.r[8], 1, "user r8 restored after FIQ");
    }

    #[test]
    fn undefined_instruction_takes_exception() {
        let mut bus = bus_with(&[0xEE00_0010]);
        let mut cpu = Arm60::new();
        cpu.step(&mut bus);
        assert_eq!(cpu.r[15], VECTOR_UNDEFINED);
        assert_eq!(cpu.mode, Mode::Undefined);
        assert_eq!(cpu.stats.coprocessor, 1);
    }

    #[test]
    fn ldr_pc_branches() {
        let mut bus = bus_with(&[
            0xE3A0_0B01, // mov r0,#0x400
            0xE590_F000, // ldr pc,[r0]
        ]);
        bus.write_word(0x400, 0x200);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 2);
        assert_eq!(cpu.r[15], 0x200);
    }

    #[test]
    fn mla_and_signed_long_multiply() {
        let (cpu, _) = run(&[
            0xE3A0_0003, // mov r0,#3
            0xE3A0_1004, // mov r1,#4
            0xE3A0_2005, // mov r2,#5
            0xE025_2190, // mla r5,r1,r0,r2 -> 3*4+5 = 17
            0xE0C3_4190, // smull r4,r3,r1,r0 -> 12
        ]);
        assert_eq!(cpu.r[5], 17);
        assert_eq!(cpu.r[3], 0);
        assert_eq!(cpu.r[4], 12);
    }

    #[test]
    fn msr_mrs_roundtrip() {
        // MSR cpsr_c, r0 ; MRS r1, cpsr ; with r0 = IRQ mode bits
        let mut bus = bus_with(&[
            0xE3A0_0012, // mov r0,#0x12 (irq mode) - in supervisor this switches mode
            0xE129_F000, // msr cpsr_c, r0
            0xE10F_1000, // mrs r1, cpsr
        ]);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 3);
        assert_eq!(cpu.mode, Mode::Irq);
        assert_eq!(cpu.r[1] & 0x1F, MODE_IRQ_BITS);
    }

    #[test]
    fn irq_entry_banks_registers_and_saves_spsr() {
        let mut bus = bus_with(&[0xE1A0_0000]); // mov r0, r0
        let mut cpu = Arm60::new();
        cpu.r[13] = 0x1000;
        cpu.r[14] = 0x2000;
        cpu.cpsr &= !FLAG_I;
        cpu.irq_line = true;
        let before = cpu.cpsr;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Irq);
        assert_eq!(cpu.r[15], VECTOR_IRQ);
        assert_eq!(cpu.r[14], 4, "LR is the interrupted instruction");
        assert_eq!(cpu.spsr, before, "SPSR_irq holds the interrupted CPSR");
        assert_eq!(cpu.bank_spsr[Mode::Irq.bank()], before);
        assert_eq!(cpu.r[13], 0, "IRQ has its own stack pointer");
        assert_eq!(cpu.bank_r13[Mode::Supervisor.bank()], 0x1000);
        assert_eq!(cpu.bank_r14[Mode::Supervisor.bank()], 0x2000);
        assert!(cpu.cpsr & FLAG_I != 0, "IRQ entry masks IRQs");
        assert_eq!(
            cpu.cpsr & FLAG_F,
            before & FLAG_F,
            "IRQ entry leaves F alone"
        );
    }

    #[test]
    fn fiq_entry_masks_both_interrupts_and_swaps_r8_to_r12() {
        let mut bus = bus_with(&[0xE1A0_0000]);
        let mut cpu = Arm60::new();
        cpu.r[8] = 0xAA;
        cpu.r[12] = 0xCC;
        cpu.cpsr &= !(FLAG_I | FLAG_F);
        cpu.fiq_line = true;
        let before = cpu.cpsr;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Fiq);
        assert_eq!(cpu.r[15], VECTOR_FIQ);
        assert_eq!(cpu.r[14], 4);
        assert_eq!(cpu.spsr, before);
        assert!(cpu.cpsr & FLAG_I != 0 && cpu.cpsr & FLAG_F != 0);
        assert_eq!(cpu.r[8], 0, "FIQ has its own r8");
        assert_eq!(cpu.r[12], 0, "FIQ has its own r12");
        assert_eq!(cpu.user_r8_12[0], 0xAA);
        assert_eq!(cpu.user_r8_12[4], 0xCC);
    }

    #[test]
    fn fiq_has_priority_over_irq_and_masked_interrupts_are_ignored() {
        let mut bus = bus_with(&[0xE1A0_0000, 0xE1A0_0000]);
        let mut cpu = Arm60::new();
        cpu.cpsr &= !(FLAG_I | FLAG_F);
        cpu.fiq_line = true;
        cpu.irq_line = true;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Fiq, "FIQ wins when both are pending");

        let mut cpu = Arm60::new(); // reset masks I and F
        cpu.fiq_line = true;
        cpu.irq_line = true;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Supervisor);
        assert_eq!(cpu.r[15], 4, "the instruction executed normally");
    }

    #[test]
    fn swi_sets_i_but_leaves_f() {
        let mut bus = bus_with(&[0xEF00_0000]);
        let mut cpu = Arm60::new();
        cpu.cpsr &= !(FLAG_I | FLAG_F);
        cpu.step(&mut bus);
        assert!(cpu.cpsr & FLAG_I != 0);
        assert_eq!(cpu.cpsr & FLAG_F, 0);
        assert_eq!(cpu.r[14], 4);
    }

    #[test]
    fn prefetch_abort_link_and_return() {
        let mut bus = FlatBus::new(0x10000);
        bus.write_word(0x100, 0xE25E_F004); // subs pc, lr, #4
        let mut cpu = Arm60::new();
        cpu.r[15] = 0x100;
        cpu.take_prefetch_abort();
        assert_eq!(cpu.mode, Mode::Abort);
        assert_eq!(cpu.r[15], VECTOR_PREFETCH_ABORT);
        assert_eq!(cpu.r[14], 0x104);
        assert_eq!(cpu.spsr & 0x1F, MODE_SUPERVISOR_BITS);
        cpu.r[15] = 0x100;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Supervisor);
        assert_eq!(cpu.r[15], 0x100, "handler returns to the faulting fetch");
    }

    #[test]
    fn data_abort_link_and_retry() {
        let mut bus = FlatBus::new(0x10000);
        bus.write_word(0x200, 0xE25E_F008); // subs pc, lr, #8
        let mut cpu = Arm60::new();
        cpu.r[15] = 0x200;
        cpu.take_data_abort();
        assert_eq!(cpu.mode, Mode::Abort);
        assert_eq!(cpu.r[15], VECTOR_DATA_ABORT);
        assert_eq!(cpu.r[14], 0x208, "LR is the faulting instruction + 8");
        cpu.r[15] = 0x200;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Supervisor);
        assert_eq!(cpu.r[15], 0x200, "handler can retry the faulting access");
    }

    #[test]
    fn abort_entry_leaves_interrupt_masks_unchanged() {
        let mut cpu = Arm60::new();
        cpu.cpsr &= !(FLAG_I | FLAG_F);
        cpu.take_data_abort();
        assert_eq!(cpu.cpsr & (FLAG_I | FLAG_F), 0);
        assert_eq!(cpu.mode, Mode::Abort);
    }

    #[test]
    fn undefined_instruction_banks_and_returns() {
        let mut bus = FlatBus::new(0x10000);
        // Reserved multiply/swap space: bit 7 is set in a register-shift operand.
        bus.write_word(0, 0xE120_0090);
        bus.write_word(VECTOR_UNDEFINED, 0xE1B0_F00E); // movs pc, lr
        let mut cpu = Arm60::new();
        cpu.r[13] = 0x1234;
        let before = cpu.cpsr;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Undefined);
        assert_eq!(cpu.r[15], VECTOR_UNDEFINED);
        assert_eq!(cpu.r[14], 4);
        assert_eq!(cpu.spsr, before);
        assert_eq!(cpu.stats.undefined, 1);
        assert_eq!(cpu.stats.last_undefined, 0xE120_0090);
        assert_eq!(cpu.stats.coprocessor, 0);
        assert_eq!(cpu.r[13], 0, "undefined mode has its own stack pointer");
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Supervisor);
        assert_eq!(cpu.r[15], 4);
        assert_eq!(cpu.r[13], 0x1234);
    }

    #[test]
    fn coprocessor_instructions_are_undefined() {
        for insn in [
            0xEE00_0000,
            0xEE10_0010,
            0xEE00_0010,
            0xEC00_0000,
            0xEC10_0000,
        ] {
            let mut bus = bus_with(&[insn]);
            let mut cpu = Arm60::new();
            cpu.step(&mut bus);
            assert_eq!(cpu.mode, Mode::Undefined, "{insn:08X}");
            assert_eq!(cpu.r[15], VECTOR_UNDEFINED, "{insn:08X}");
            assert_eq!(cpu.r[14], 4, "{insn:08X}");
            assert_eq!(cpu.stats.coprocessor, 1, "{insn:08X}");
            assert_eq!(cpu.stats.undefined, 1, "{insn:08X}");
        }
    }

    #[test]
    fn msr_in_user_mode_only_writes_flags() {
        let mut bus = bus_with(&[0xE129_F000]); // msr cpsr_fc, r0
        let mut cpu = Arm60::new();
        cpu.mode = Mode::User;
        cpu.cpsr = MODE_USER_BITS;
        cpu.r[0] = 0x8000_00D2; // N set, IRQ mode bits, I and F set
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::User, "user mode cannot switch mode");
        assert_eq!(cpu.cpsr & 0x1F, MODE_USER_BITS);
        assert_eq!(
            cpu.cpsr & (FLAG_I | FLAG_F),
            0,
            "control field is read-only"
        );
        assert!(cpu.cpsr & FLAG_N != 0, "flag field is writable");
    }

    #[test]
    fn ldr_with_register_shifted_offset() {
        let mut bus = bus_with(&[
            0xE3A0_1B01, // mov r1,#0x400
            0xE3A0_2005, // mov r2,#5
            0xE3A0_3002, // mov r3,#2
            0xE791_0312, // ldr r0,[r1,r2,lsl r3] -> 0x400 + (5 << 2)
        ]);
        bus.write_word(0x414, 0xCAFE_BABE);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 4);
        assert_eq!(cpu.r[0], 0xCAFE_BABE);
    }

    #[test]
    fn add_with_carry_corner_cases() {
        // (result, carry out, signed overflow)
        assert_eq!(add_with_carry(0xFFFF_FFFF, 1, false), (0, true, false));
        assert_eq!(
            add_with_carry(0x7FFF_FFFF, 1, false),
            (0x8000_0000, false, true)
        );
        assert_eq!(
            add_with_carry(0x8000_0000, 0x8000_0000, false),
            (0, true, true)
        );
        assert_eq!(add_with_carry(0xFFFF_FFFF, 0, true), (0, true, false));
        assert_eq!(
            add_with_carry(0x7FFF_FFFF, 0x7FFF_FFFF, true),
            (0xFFFF_FFFF, false, true)
        );
        assert_eq!(add_with_carry(0, 0, false), (0, false, false));
    }

    #[test]
    fn sub_with_carry_corner_cases() {
        // carry_in is the ARM C flag: the result is a - b - !C.
        assert_eq!(sub_with_carry(0, 1, true), (0xFFFF_FFFF, false, false));
        assert_eq!(
            sub_with_carry(0x8000_0000, 1, true),
            (0x7FFF_FFFF, true, true)
        );
        assert_eq!(sub_with_carry(0, 0, true), (0, true, false));
        assert_eq!(sub_with_carry(0, 0, false), (0xFFFF_FFFF, false, false));
        assert_eq!(sub_with_carry(5, 3, false), (1, true, false));
        assert_eq!(
            sub_with_carry(0x7FFF_FFFF, 0xFFFF_FFFF, true),
            (0x8000_0000, false, true)
        );
    }

    #[test]
    fn shifter_carry_edge_cases() {
        let cpu = Arm60::new();
        // LSL: #0 keeps C, #32 gives 0 with C = bit 0.
        assert_eq!(cpu.shift_imm(0x8000_0001, 0, 0, true), (0x8000_0001, true));
        assert_eq!(cpu.shift_imm(0x8000_0001, 0, 32, false), (0, true));
        // LSR: #32 gives 0 with C = bit 31.
        assert_eq!(cpu.shift_imm(0x8000_0001, 1, 32, false), (0, true));
        assert_eq!(cpu.shift_imm(0x8000_0001, 1, 1, false), (0x4000_0000, true));
        // ASR: #32 and beyond replicate the sign, C = sign.
        assert_eq!(
            cpu.shift_imm(0x8000_0001, 2, 32, false),
            (0xFFFF_FFFF, true)
        );
        assert_eq!(
            cpu.shift_imm(0x8000_0001, 2, 33, false),
            (0xFFFF_FFFF, true)
        );
        assert_eq!(cpu.shift_imm(0x4000_0000, 2, 33, false), (0, false));
        // ROR: #0 is RRX.
        assert_eq!(cpu.shift_imm(0x8000_0001, 3, 0, true), (0xC000_0000, true));
        // Register-specified shifts: a zero amount leaves C alone.
        assert_eq!(cpu.shift_reg(0x8000_0001, 0, 0, true), (0x8000_0001, true));
        assert_eq!(cpu.shift_reg(0x8000_0001, 1, 32, false), (0, true));
        assert_eq!(
            cpu.shift_reg(0x8000_0001, 3, 32, false),
            (0x8000_0001, true)
        );
        assert_eq!(
            cpu.shift_reg(0x8000_0001, 3, 33, false),
            (0xC000_0000, true)
        );
    }

    #[test]
    fn banked_registers_are_preserved_per_mode() {
        let modes = [
            Mode::Fiq,
            Mode::Irq,
            Mode::Supervisor,
            Mode::Abort,
            Mode::Undefined,
            Mode::System,
        ];
        let mut cpu = Arm60::new();
        for (i, mode) in modes.iter().enumerate() {
            cpu.switch_mode(*mode);
            cpu.r[13] = 0x1000 + i as u32;
            cpu.r[14] = 0x2000 + i as u32;
        }
        for (i, mode) in modes.iter().enumerate() {
            cpu.switch_mode(*mode);
            assert_eq!(cpu.r[13], 0x1000 + i as u32, "sp for {}", mode.name());
            assert_eq!(cpu.r[14], 0x2000 + i as u32, "lr for {}", mode.name());
        }
    }

    #[test]
    fn user_and_system_share_one_bank() {
        let mut cpu = Arm60::new();
        cpu.switch_mode(Mode::User);
        cpu.r[13] = 0x1234;
        cpu.switch_mode(Mode::System);
        assert_eq!(cpu.r[13], 0x1234);
    }

    #[test]
    fn spsr_is_banked_per_mode() {
        let mut cpu = Arm60::new();
        cpu.switch_mode(Mode::Irq);
        cpu.spsr = 0xA000_0012;
        cpu.switch_mode(Mode::Supervisor);
        cpu.spsr = 0xA000_0013;
        cpu.switch_mode(Mode::Irq);
        assert_eq!(cpu.spsr, 0xA000_0012);
        cpu.switch_mode(Mode::Supervisor);
        assert_eq!(cpu.spsr, 0xA000_0013);
    }

    #[test]
    fn stm_with_s_bit_stores_user_bank_and_pipelined_pc() {
        let mut bus = FlatBus::new(0x10000);
        bus.write_word(0x100, 0xE8C0_8100); // stmia r0, {r8, pc}^
        let mut cpu = Arm60::new();
        cpu.r[8] = 0x22; // user-bank r8
        cpu.switch_mode(Mode::Fiq);
        cpu.r[8] = 0x11;
        cpu.switch_mode(Mode::Supervisor);
        cpu.r[0] = 0x800;
        cpu.r[15] = 0x100;
        cpu.step(&mut bus);
        assert_eq!(bus.read_word(0x800), 0x22, "S bit selects the user bank");
        assert_eq!(bus.read_word(0x804), 0x108, "R15 reads as instruction + 8");
        assert_eq!(cpu.r[8], 0x22, "the current bank is unchanged");
    }

    #[test]
    fn ldm_with_pc_and_s_bit_returns_from_exception() {
        let mut bus = FlatBus::new(0x10000);
        bus.write_word(0x800, 0x11);
        bus.write_word(0x804, 0x22);
        bus.write_word(0x808, 0x300);
        bus.write_word(VECTOR_IRQ, 0xE8DD_8003); // ldmia sp, {r0,r1,pc}^
        let mut cpu = Arm60::new();
        cpu.r[15] = 0x100;
        cpu.cpsr &= !FLAG_I;
        cpu.irq_line = true;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Irq);
        cpu.r[13] = 0x800;
        cpu.irq_line = false;
        cpu.step(&mut bus);
        assert_eq!(cpu.mode, Mode::Supervisor, "CPSR restored from SPSR");
        assert_eq!(cpu.r[0], 0x11);
        assert_eq!(cpu.r[1], 0x22);
        assert_eq!(cpu.r[15], 0x300);
        assert_eq!(cpu.bank_r13[Mode::Irq.bank()], 0x800);
    }

    #[test]
    fn partial_mode_write_uses_the_resulting_mode_bits() {
        // The MSR control field is a byte, so exercise the partial-field rule
        // of the CPSR writer directly: writing only CPSR[0] must select the
        // mode formed from the old mode bits plus the new bit (0x13 -> 0x12),
        // not the mode encoded by the operand alone (0x10 -> User).
        let mut cpu = Arm60::new();
        cpu.write_cpsr(0x10, 0x1);
        assert_eq!(cpu.mode, Mode::Irq);
        assert_eq!(cpu.cpsr & 0x1F, MODE_IRQ_BITS);
    }

    #[test]
    fn block_transfer_ignores_base_alignment() {
        let mut bus = bus_with(&[
            0xE3A0_0B02, // mov r0,#0x800
            0xE280_0001, // add r0,r0,#1 -> 0x801
            0xE3A0_1011, // mov r1,#0x11
            0xE3A0_2022, // mov r2,#0x22
            0xE880_0006, // stmia r0,{r1,r2}
            0xE3A0_3B02, // mov r3,#0x800
            0xE893_0030, // ldmia r3,{r4,r5}
        ]);
        let mut cpu = Arm60::new();
        cpu.run(&mut bus, 7);
        assert_eq!(bus.read_word(0x800), 0x11);
        assert_eq!(bus.read_word(0x804), 0x22);
        assert_eq!((cpu.r[4], cpu.r[5]), (0x11, 0x22));
    }

    #[test]
    fn s_bit_transfer_in_system_mode_uses_live_registers() {
        let mut bus = bus_with(&[0xE8C0_2000]); // stmia r0, {r13}^
        let mut cpu = Arm60::new();
        cpu.bank_r13[0] = 0x1000;
        cpu.switch_mode(Mode::System);
        assert_eq!(cpu.r[13], 0x1000);
        cpu.r[13] = 0x2000; // changed while bank 0 is the live bank
        cpu.r[0] = 0x800;
        cpu.step(&mut bus);
        assert_eq!(bus.read_word(0x800), 0x2000);
    }

    // S/I/N timing experiment (N=4): instruction_cycles() costs, excluding
    // extra fetch wait from the bus.
    #[test]
    fn instruction_cycles_alu_and_reg_shift() {
        let cpu = Arm60::new();
        assert_eq!(cpu.instruction_cycles(0xE1A0_0000), 1); // mov r0, r0
        assert_eq!(cpu.instruction_cycles(0xE081_1002), 1); // add r1, r1, r2
        assert_eq!(cpu.instruction_cycles(0xE1A0_0210), 2); // mov r0, r0, lsl r2
    }

    #[test]
    fn instruction_cycles_single_load_store() {
        let cpu = Arm60::new();
        assert_eq!(cpu.instruction_cycles(0xE590_1000), 6); // ldr r1, [r0]
        assert_eq!(cpu.instruction_cycles(0xE5D0_1000), 6); // ldrb r1, [r0]
        assert_eq!(cpu.instruction_cycles(0xE580_1000), 8); // str r1, [r0]
        assert_eq!(cpu.instruction_cycles(0xE5C0_1000), 8); // strb r1, [r0]
    }

    #[test]
    fn instruction_cycles_block_transfer() {
        let cpu = Arm60::new();
        assert_eq!(cpu.instruction_cycles(0xE890_0007), 8); // ldmia r0, {r0-r2}
        assert_eq!(cpu.instruction_cycles(0xE880_0007), 10); // stmia r0, {r0-r2}
    }

    #[test]
    fn instruction_cycles_branch_and_swi() {
        let cpu = Arm60::new();
        assert_eq!(cpu.instruction_cycles(0xEA00_0000), 6); // b .
        assert_eq!(cpu.instruction_cycles(0xEB00_0000), 6); // bl .
        assert_eq!(cpu.instruction_cycles(0xEF00_0000), 6); // swi
    }

    #[test]
    fn instruction_cycles_mul_bounds() {
        let mut cpu = Arm60::new();
        // mul r0, r2, r0; extra = min(16, ((CalcBits(r2)+5)>>1)-1), plus S=1.
        let mul = 0xE000_0290;
        for (rs, expected) in [(0u32, 2), (1, 3), (0xFF, 6), (0x8000_0000, 17)] {
            cpu.r[2] = rs;
            assert_eq!(cpu.instruction_cycles(mul), expected, "rs={rs:#x}");
        }
    }

    #[test]
    fn instruction_cycles_condition_fail_and_pc_write() {
        let cpu = Arm60::new();
        assert_eq!(cpu.instruction_cycles(0x03A0_0000), 1); // moveq r0, #0 with Z=0
        assert_eq!(cpu.instruction_cycles(0xE1A0_F000), 6); // mov pc, r0
    }
}
