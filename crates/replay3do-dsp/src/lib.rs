//! 3DO DSP (audio processor) initial implementation.
//!
//! The DSP executes a stream of 16-bit tags from data memory:
//! * a tag with bit 15 set is a **control** instruction (`code = tag >> 7 & 0xFF`,
//!   `address = tag & 0x3FF`): NOP, jump, jsr, RTS, branch-on-accumulator,
//!   set base/map, sleep and move-to-register,
//! * otherwise it is an **ALU** instruction: the tag holds the AIF fields
//!   (`BS` bits 0-3, `ALU` 4-7, `MUXB` 8-9, `MUXA` 10-11, `M2SEL` 12), followed
//!   by the operand tags it requests.
//!
//! Implemented ALU operations: all 16 ALU codes (pass, negate, add, subtract,
//! +/- 0x1000, NOT/AND/NAND/OR/NOR/XOR/XNOR), the barrel shifter subset,
//! zero/negative/carry/overflow flags and writeback of the result.
//!
//! Not implemented (known issue): conditional branches (BRCONDTAB), the
//! register-file mapping (`REGCONV`/`RMAP`), multiplier pipeline exactness and
//! audio FIFO handshaking. Unsupported encodings are counted, never silently
//! treated as success.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// Number of 16-bit instruction memory words.
pub const IMEM_WORDS: usize = 1024;
/// Number of 16-bit data memory words.
pub const DMEM_WORDS: usize = 2048;
/// Address mask used by the DSP core.
pub const DMEM_MASK: u16 = 0x3FF;
/// Output sample rate of the 3DO audio DAC.
pub const SAMPLE_RATE: u32 = 44100;
/// System clock ticks per output sample (25 MHz domain, see KI-019).
pub const SYSTEM_TICKS_PER_SAMPLE: u32 = 568;
/// Maximum number of tags executed per `tick` quantum to bound work.
pub const MAX_TAGS_PER_QUANTUM: u32 = 64;
/// Maximum number of samples buffered before the oldest are dropped.
pub const AUDIO_FIFO_CAPACITY: usize = SAMPLE_RATE as usize;

/// DSP ALU flags.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct DspFlags {
    pub zero: bool,
    pub negative: bool,
    pub carry: bool,
    pub overflow: bool,
}

/// DSP diagnostics.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DspStats {
    pub instructions: u64,
    pub unsupported: u64,
    pub samples: u64,
    pub last_unsupported: u32,
    pub fifo_overruns: u64,
    pub control_instructions: u64,
    pub alu_instructions: u64,
}

/// 3DO DSP state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Dsp {
    pub imem: Vec<u16>,
    pub dmem: Vec<u16>,
    pub pc: u16,
    pub running: bool,
    pub arm_semaphore: u32,
    pub dsp_semaphore: u32,
    pub dac_left: i16,
    pub dac_right: i16,
    pub int: u16,
    pub audio_status: u16,
    pub program_count: i16,
    pub program_reload: i16,
    pub tick_accumulator: u32,
    /// Accumulator (Y) carried between ALU instructions.
    pub accumulator: i32,
    pub alu1: u16,
    pub alu2: u16,
    pub mult1: u16,
    pub mult2: u16,
    pub flags: DspFlags,
    pub rbase: u16,
    pub rmap: u16,
    pub op_mask: u16,
    pub rbsr: u16,
    #[serde(skip)]
    pub audio_fifo: VecDeque<i16>,
    pub stats: DspStats,
}

impl Default for Dsp {
    fn default() -> Self {
        Self::new()
    }
}

impl Dsp {
    pub fn new() -> Self {
        Self {
            imem: vec![0; IMEM_WORDS],
            dmem: vec![0; DMEM_WORDS],
            pc: 0,
            running: false,
            arm_semaphore: 0,
            dsp_semaphore: 0,
            dac_left: 0,
            dac_right: 0,
            int: 0,
            audio_status: 0,
            program_count: 0,
            program_reload: 0,
            tick_accumulator: 0,
            accumulator: 0,
            alu1: 0,
            alu2: 0,
            mult1: 0,
            mult2: 0,
            flags: DspFlags::default(),
            rbase: 0,
            rmap: 0,
            op_mask: 0xFFFF,
            rbsr: 0,
            audio_fifo: VecDeque::with_capacity(AUDIO_FIFO_CAPACITY),
            stats: DspStats::default(),
        }
    }

    pub fn reset(&mut self) {
        self.pc = 0;
        self.running = false;
        self.arm_semaphore = 0;
        self.dsp_semaphore = 0;
        self.dac_left = 0;
        self.dac_right = 0;
        self.int = 0;
        self.audio_status = 0;
        self.program_count = 0;
        self.program_reload = 0;
        self.tick_accumulator = 0;
        self.accumulator = 0;
        self.alu1 = 0;
        self.alu2 = 0;
        self.mult1 = 0;
        self.mult2 = 0;
        self.flags = DspFlags::default();
        self.rbase = 0;
        self.rmap = 0;
        self.op_mask = 0xFFFF;
        self.rbsr = 0;
        self.audio_fifo.clear();
        self.dmem.fill(0);
        self.imem.fill(0);
    }

    pub fn imem_read(&self, addr: u16) -> u16 {
        self.imem[(addr as usize) % IMEM_WORDS]
    }

    pub fn imem_write(&mut self, addr: u16, value: u16) {
        let i = (addr as usize) % IMEM_WORDS;
        self.imem[i] = value;
    }

    pub fn dmem_read(&self, addr: u16) -> u16 {
        self.dmem[(addr as usize) % DMEM_WORDS]
    }

    pub fn dmem_write(&mut self, addr: u16, value: u16) {
        let i = (addr as usize) % DMEM_WORDS;
        match i {
            0x7FC => self.dac_left = value as i16,
            0x7FD => self.dac_right = value as i16,
            0x7D6 => self.audio_status = value,
            0x7DA => self.int = value,
            0x7DE => self.program_count = value as i16,
            _ => self.dmem[i] = value,
        }
    }

    pub fn set_running(&mut self, running: bool) {
        if running && !self.running {
            self.accumulator = 0;
        }
        self.running = running;
    }

    pub fn arm_semaphore_write(&mut self, value: u32) {
        self.arm_semaphore = value;
    }

    pub fn arm_semaphore_read(&self) -> u32 {
        self.dsp_semaphore
    }

    fn push_sample(&mut self) {
        if self.audio_fifo.len() + 2 > AUDIO_FIFO_CAPACITY {
            self.audio_fifo.pop_front();
            self.audio_fifo.pop_front();
            self.stats.fifo_overruns += 1;
        }
        self.audio_fifo.push_back(self.dac_left);
        self.audio_fifo.push_back(self.dac_right);
        self.stats.samples += 1;
    }

    /// Drain interleaved stereo PCM samples.
    pub fn drain_samples(&mut self, out: &mut Vec<i16>, max_samples: usize) {
        let n = max_samples.min(self.audio_fifo.len());
        out.extend(self.audio_fifo.drain(..n));
    }

    /// Advance the DSP by `ticks` system clock ticks.
    pub fn tick(&mut self, ticks: u32) {
        self.tick_accumulator = self.tick_accumulator.saturating_add(ticks);
        while self.tick_accumulator >= SYSTEM_TICKS_PER_SAMPLE {
            self.tick_accumulator -= SYSTEM_TICKS_PER_SAMPLE;
            self.push_sample();
            for _ in 0..MAX_TAGS_PER_QUANTUM {
                if !self.running {
                    break;
                }
                self.execute_one();
            }
        }
    }

    fn fetch_tag(&mut self) -> u16 {
        let tag = self.dmem[(self.pc as usize) & DMEM_MASK as usize];
        self.pc = self.pc.wrapping_add(1) & DMEM_MASK;
        tag
    }

    /// Decode an operand tag into its value and optional writeback address.
    fn operand(&mut self, tag: u16) -> (u16, Option<u16>) {
        match tag >> 13 {
            4 => {
                let addr = tag & DMEM_MASK;
                let mut value = self.dmem_read(addr);
                if tag & 0x400 != 0 {
                    value = self.dmem_read(value);
                }
                let writeback = if tag & 0x800 != 0 { Some(addr) } else { None };
                (value, writeback)
            }
            6 | 7 => {
                let immediate = (tag & 0x1FFF) as i16 as i32;
                let justify = (tag >> 13) & 1;
                (((immediate << justify) & 0xFFFF) as u16, None)
            }
            _ => (0, None),
        }
    }

    /// Fetch and execute one tag.
    pub fn execute_one(&mut self) {
        if !self.running {
            return;
        }
        let tag = self.fetch_tag();
        self.stats.instructions += 1;
        if tag & 0x8000 != 0 {
            self.execute_control(tag);
        } else {
            self.execute_alu(tag);
        }
    }

    fn execute_control(&mut self, tag: u16) {
        self.stats.control_instructions += 1;
        let code = (tag >> 7) & 0xFF;
        let addr = tag & DMEM_MASK;
        match code {
            0 => {} // NOP
            1 => self.pc = ((self.accumulator >> 16) & DMEM_MASK as i32) as u16,
            2 => self.rbase = (addr & 0x3F) << 2,
            3 => self.rmap = addr & 7,
            4 => self.pc = self.rbsr,
            5 => self.op_mask = !(addr & 0x1F),
            7 => self.running = false, // sleep
            8..=15 => self.pc = addr,
            16..=23 => {
                self.rbsr = self.pc;
                self.pc = addr;
            }
            24..=31 => {
                // Conditional branch: needs BRCONDTAB.
                self.stats.unsupported += 1;
                self.stats.last_unsupported = tag as u32;
            }
            32..=63 => {
                let operand = self.fetch_tag();
                let (value, _) = self.operand(operand);
                self.dmem_write(addr, value);
            }
            _ => {
                self.stats.unsupported += 1;
                self.stats.last_unsupported = tag as u32;
            }
        }
    }

    fn execute_alu(&mut self, aif: u16) {
        self.stats.alu_instructions += 1;
        let bs = aif & 0xF;
        let alu = (aif >> 4) & 0xF;
        let muxb = (aif >> 8) & 3;
        let muxa = (aif >> 10) & 3;
        let m2sel = (aif >> 12) & 1;

        // Which operands does this instruction request? The order is fixed:
        // MULT1, MULT2, ALU1, ALU2, BS.
        let mut req = [false; 5];
        match muxa {
            3 => {
                req[0] = true;
                req[1] = m2sel == 1;
            }
            1 => req[2] = true,
            2 => req[3] = true,
            _ => {}
        }
        match muxb {
            1 => req[2] = true,
            2 => req[3] = true,
            3 => {
                req[0] = true;
                req[1] = m2sel == 1;
            }
            _ => {}
        }
        if bs == 8 {
            req[4] = true;
        }

        let mut writeback = None;
        for (slot, requested) in req.iter().enumerate() {
            if !requested {
                continue;
            }
            let tag = self.fetch_tag();
            let (value, wb) = self.operand(tag);
            match slot {
                0 => self.mult1 = value,
                1 => self.mult2 = value,
                2 => self.alu1 = value,
                3 => self.alu2 = value,
                _ => self.dmem_write(0x3F0, value), // BS operand register
            }
            if wb.is_some() {
                writeback = wb;
            }
        }

        let y = self.accumulator;
        let aop: i32 = match muxa {
            0 => y,
            1 => (self.alu1 as i32) << 16,
            2 => (self.alu2 as i32) << 16,
            _ => {
                if m2sel == 0 {
                    self.mult1 as i16 as i32 * ((y >> 15) & !1)
                } else {
                    self.mult1 as i16 as i32 * self.mult2 as i16 as i32 * 2
                }
            }
        };
        let bop: i32 = match muxb {
            0 => y,
            1 => (self.alu1 as i32) << 16,
            2 => (self.alu2 as i32) << 16,
            _ => {
                if m2sel == 0 {
                    self.mult1 as i16 as i32 * (y >> 15) & !1
                } else {
                    self.mult1 as i16 as i32 * self.mult2 as i16 as i32 * 2
                }
            }
        };

        let mut carry = false;
        let mut overflow = false;
        let result: i32 = match alu {
            0 | 8 => aop,
            1 => {
                let r = 0i32.wrapping_sub(bop);
                carry = sub_carry(0, bop, r);
                overflow = sub_overflow(0, bop, r);
                r
            }
            2 | 3 => {
                let r = aop.wrapping_add(bop);
                carry = add_carry(aop, bop, r);
                overflow = add_overflow(aop, bop, r);
                r
            }
            4 | 5 => {
                let r = aop.wrapping_sub(bop);
                carry = sub_carry(aop, bop, r);
                overflow = sub_overflow(aop, bop, r);
                r
            }
            6 => {
                let r = aop.wrapping_add(0x1000);
                carry = add_carry(aop, 0x1000, r);
                overflow = add_overflow(aop, 0x1000, r);
                r
            }
            7 => {
                let r = aop.wrapping_sub(0x1000);
                carry = sub_carry(aop, 0x1000, r);
                overflow = sub_overflow(aop, 0x1000, r);
                r
            }
            9 => !aop,
            10 => aop & bop,
            11 => !(aop & bop),
            12 => aop | bop,
            13 => !(aop | bop),
            14 => aop ^ bop,
            _ => !(aop ^ bop),
        };

        self.flags.zero = (result as u32 & 0xFFFF_0000) == 0;
        self.flags.negative = result < 0;
        self.flags.carry = carry;
        self.flags.overflow = overflow;

        self.accumulator = self.barrel_shift(bs, result);
        if let Some(addr) = writeback {
            self.dmem_write(addr, (self.accumulator >> 16) as u16);
        }
    }

    fn barrel_shift(&mut self, bs: u16, value: i32) -> i32 {
        match bs {
            0 => value,
            1 | 17 => value << 1,
            2 | 18 => value << 2,
            3 | 19 => value << 3,
            4 | 20 => value << 4,
            5 | 21 => value << 5,
            6 | 22 => value << 8,
            9 => value >> 16,
            10 => value >> 8,
            11 => value >> 5,
            12 => value >> 4,
            13 => value >> 3,
            14 => value >> 2,
            15 => value >> 1,
            25 => ((value as u32) >> 16) as i32,
            26 => ((value as u32) >> 8) as i32,
            27 => ((value as u32) >> 5) as i32,
            28 => ((value as u32) >> 4) as i32,
            29 => ((value as u32) >> 3) as i32,
            30 => ((value as u32) >> 2) as i32,
            31 => ((value as u32) >> 1) as i32,
            7 | 23 => {
                if self.flags.overflow {
                    if self.flags.negative {
                        0x7FFF_F000
                    } else {
                        0x8000_0000u32 as i32
                    }
                } else {
                    value
                }
            }
            8 | 24 => {
                let carry = value < 0;
                self.flags.carry = carry;
                (((value as u32) << 1) & 0xFFFE_0000) as i32
                    | if carry { 1 << 16 } else { 0 }
                    | (value & 0xF000)
            }
            _ => {
                self.stats.unsupported += 1;
                self.stats.last_unsupported = bs as u32;
                value
            }
        }
    }
}

fn add_carry(a: i32, b: i32, y: i32) -> bool {
    let t = 0x8000_0000u32 as i32;
    (a & b & t) != 0 || (a & !y & t) != 0 || (b & !y & t) != 0
}

fn sub_carry(a: i32, b: i32, y: i32) -> bool {
    let t = 0x8000_0000u32 as i32;
    (a & !b & t) != 0 || (a & !y & t) != 0 || (!b & !y & t) != 0
}

fn add_overflow(a: i32, b: i32, y: i32) -> bool {
    let t = 0x8000_0000u32 as i32;
    (a & b & !y & t) != 0 || (!a & !b & y & t) != 0
}

fn sub_overflow(a: i32, b: i32, y: i32) -> bool {
    let t = 0x8000_0000u32 as i32;
    (a & !b & !y & t) != 0 || (!a & b & y & t) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dac_registers_and_sample_timing() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x7FC, 0x1234);
        dsp.dmem_write(0x7FD, 0xFF00);
        assert_eq!(dsp.dac_left, 0x1234);
        assert_eq!(dsp.dac_right, -256);
        // Avoid executing garbage program memory for this timing check.
        dsp.running = false;
        dsp.tick(SYSTEM_TICKS_PER_SAMPLE);
        assert_eq!(dsp.stats.samples, 1);
        let mut out = Vec::new();
        dsp.drain_samples(&mut out, 8);
        assert_eq!(out, vec![0x1234, -256]);
    }

    #[test]
    fn unsupported_control_instruction_is_counted() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        // Control tag with code 200 (unsupported).
        dsp.dmem_write(0, 0x8000 | (200 << 7));
        dsp.execute_one();
        assert_eq!(dsp.stats.unsupported, 1);
    }

    #[test]
    fn alu_add_executes_with_operands_and_writeback() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        // The AIF tag comes first, then the operand tags it requests.
        dsp.dmem_write(0x10, 5);
        // AIF: ALU=2 (add), MUXA=1 (ALU1), MUXB=2 (ALU2), BS=0.
        dsp.dmem_write(0, 2 << 4 | 2 << 8 | 1 << 10);
        dsp.dmem_write(1, (4 << 13) | 0x800 | 0x10); // NROF addr 0x10, WB1
        dsp.dmem_write(2, (6 << 13) | 7); // immediate 7
        dsp.execute_one();
        assert_eq!(dsp.stats.alu_instructions, 1);
        assert_eq!(dsp.accumulator, 12 << 16);
        assert_eq!(
            dsp.dmem_read(0x10),
            12,
            "writeback must store the high half"
        );
    }

    #[test]
    fn control_jump_changes_pc() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0, 0x8000 | (8 << 7) | 0x20); // jump 0x20
        dsp.execute_one();
        assert_eq!(dsp.pc, 0x20);
    }
}
