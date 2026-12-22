//! 3DO DSP (audio processor) initial implementation.
//!
//! Implemented:
//! * instruction and data memories with the CLIO-visible register window,
//!   semaphore and start/stop control,
//! * the stereo DAC registers and a 44.1 kHz stereo sample FIFO,
//! * sample timing derived from the system clock,
//! * an interpreter skeleton that executes NOPs, follows the program counter
//!   and counts every unsupported instruction.
//!
//! Not implemented (tracked as a known issue): the full DSP instruction
//! semantics. Unsupported instructions are counted, never treated as success.
//! No fabricated audio is produced for them.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

/// Number of 16-bit instruction memory words (512 32-bit instructions).
pub const IMEM_WORDS: usize = 1024;
/// Number of 16-bit data memory words (1024 32-bit registers).
pub const DMEM_WORDS: usize = 2048;
/// Output sample rate of the 3DO audio DAC.
pub const SAMPLE_RATE: u32 = 44100;
/// System clock ticks per output sample (ceil(25000000 / 44100) + 1).
pub const SYSTEM_TICKS_PER_SAMPLE: u32 = 568;
/// Approximate DSP instructions retired per system tick.
pub const DSP_INSTRUCTIONS_PER_TICK: u32 = 1;
/// Maximum number of samples buffered before the oldest are dropped.
pub const AUDIO_FIFO_CAPACITY: usize = SAMPLE_RATE as usize;

/// DSP diagnostics.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DspStats {
    pub instructions: u64,
    pub unsupported: u64,
    pub samples: u64,
    pub last_unsupported: u32,
    pub fifo_overruns: u64,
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
            0x7FC => self.dac_left = value as i16,      // 0x3FE
            0x7FD => self.dac_right = value as i16,     // 0x3FF
            0x7D6 => self.audio_status = value,         // 0x3EB
            0x7DA => self.int = value,                  // 0x3EE
            0x7DE => self.program_count = value as i16, // 0x3EF
            _ => self.dmem[i] = value,
        }
    }

    pub fn set_running(&mut self, running: bool) {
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
            for _ in 0..DSP_INSTRUCTIONS_PER_TICK * SYSTEM_TICKS_PER_SAMPLE / 128 {
                self.execute_one();
            }
        }
    }

    /// Fetch and execute one DSP instruction.
    pub fn execute_one(&mut self) {
        if !self.running {
            return;
        }
        let addr = (self.pc as usize) % IMEM_WORDS;
        let lo = self.imem[addr];
        let hi = self.imem[(addr + 1) % IMEM_WORDS];
        let insn = ((hi as u32) << 16) | lo as u32;
        self.stats.instructions += 1;
        if insn == 0 {
            // NOP: advance to the next 32-bit slot.
            self.pc = ((self.pc + 2) % IMEM_WORDS as u16) & !1;
            return;
        }
        // The full instruction semantics are not implemented yet. Count and
        // advance instead of pretending the instruction did something.
        self.stats.unsupported += 1;
        self.stats.last_unsupported = insn;
        self.pc = ((self.pc + 2) % IMEM_WORDS as u16) & !1;
    }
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
        dsp.tick(SYSTEM_TICKS_PER_SAMPLE);
        assert_eq!(dsp.stats.samples, 1);
        let mut out = Vec::new();
        dsp.drain_samples(&mut out, 8);
        assert_eq!(out, vec![0x1234, -256]);
    }

    #[test]
    fn unsupported_instruction_is_counted() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.imem_write(0, 0xBEEF);
        dsp.imem_write(1, 0xDEAD);
        dsp.execute_one();
        assert_eq!(dsp.stats.unsupported, 1);
        assert_eq!(dsp.stats.last_unsupported, 0xDEAD_BEEF);
    }
}
