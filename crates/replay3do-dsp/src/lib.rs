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
//! +/- 0x1000 rounding, NOT/AND/NAND/OR/NOR/XOR/XNOR), the full 32-position
//! barrel shifter, zero/negative/carry/overflow flags and writeback of the
//! result. The shifter selector is five bits wide: the four `BS` bits with
//! `ALU` bit 3 as the most significant bit, or an operand-supplied value when
//! `BS == 8`. See `Shift` for the position table.
//!
//! The ALU is modelled as a 32-bit two's-complement accumulator. 16-bit ALU and
//! multiplier registers are sign-extended into its high half. Carry is the
//! unsigned carry-out (no-borrow for subtraction) and overflow is signed
//! overflow, both derived from the mathematical definition of two's-complement
//! arithmetic. `zero` only inspects the high 16-bit integer field.
//!
//! # Provenance
//!
//! This is not a clean-room implementation, and this note does not claim legal
//! clearance. It records which claims are derived and which remain observed
//! data.
//!
//! * **Independently derived from mathematics**: the 32-bit two's-complement
//!   ALU arithmetic, carry/overflow, sign extension of 16-bit registers, the
//!   effect of each shifter operation once its position is known, the rule
//!   that a shifter half only changes right shifts from sign fill to zero
//!   fill, the saturation direction test, the feedback bit relocation, and
//!   signed 16x16 multiplication.
//! * **Interoperability data (`INTEROPERABILITY_REQUIRED_VALUE`)**: the
//!   numeric shift amounts assigned to shifter positions, the positive CLIP
//!   guard nibble `0xF000`, the feedback bit-16/guard-nibble layout, the ALU
//!   rounding constant `0x1000`, and the AIF/operand tag bit layout. A DSP
//!   program or the audio path depends on these exact values; they are kept
//!   as observed hardware behaviour and are not claimed as derived.
//! * **Observed assignment, `PROVENANCE_REVIEW_REQUIRED`**: the ALU
//!   code-to-operation assignment, the MUXA/MUXB source selection, the
//!   operand request order and the ACSBU carry-in behaviour. No in-repo
//!   hardware document describes these encodings, so they remain documented
//!   doubt rather than independent derivations.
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
///
/// Tags carry 10-bit addresses, so the DSP's own address space is 1024 words;
/// the audio register file is overlaid at the top of it (see
/// `REG_AUDIO_STATUS`). The backing array is [`DMEM_WORDS`] because the ARM
/// memory window addresses it with an 11-bit index.
pub const DMEM_MASK: u16 = 0x3FF;
/// Output sample rate of the 3DO audio DAC.
pub const SAMPLE_RATE: u32 = 44100;
/// Clock of the `ticks` passed to [`Dsp::tick`], in Hz.
///
/// The machine advances the DSP with ARM CPU cycles (12.5 MHz), so the DAC
/// cadence is defined against this clock. Which clock the DSP itself runs from
/// is still an open hardware question (HW-DSP-001); if it is later shown to be
/// the 25 MHz system clock, the doubling belongs at the caller that supplies
/// the ticks, not in this cadence.
pub const TICK_CLOCK_HZ: u32 = 12_500_000;
/// Exact sample period as the fraction `125000/441` of a [`TICK_CLOCK_HZ`]
/// tick: `12_500_000 / 44_100 = 283.4467...` reduced by 100.
const SAMPLE_PERIOD_TICKS_NUM: u64 = 125_000;
const SAMPLE_PERIOD_TICKS_DEN: u64 = 441;
/// Maximum number of tags executed per `tick` quantum to bound work.
pub const MAX_TAGS_PER_QUANTUM: u32 = 64;
/// Maximum number of samples buffered before the oldest are dropped.
pub const AUDIO_FIFO_CAPACITY: usize = SAMPLE_RATE as usize;

/// Audio register file addresses, in the same 10-bit word space as data
/// memory. The ARM reaches the same registers through CLIO at 0x3EB-0x3EF.
///
/// Reference-derived (`PROVENANCE_REVIEW_REQUIRED`): the layout comes from the
/// reference DSP's `dsp_read`/`dsp_write` decode, not from an in-repo hardware
/// document. The DAC registers are the ones a DSP program must write to make
/// any sound.
const REG_AUDIO_STATUS: u16 = 0x3EB;
/// DSP write acknowledges the ARM semaphore (sets status bit 0).
const REG_DSP_SEMAPHORE_STATUS: u16 = 0x3EC;
/// DSP-side semaphore data register.
const REG_DSP_SEMAPHORE_DATA: u16 = 0x3ED;
const REG_DSP_INT: u16 = 0x3EE;
const REG_PROGRAM_COUNT: u16 = 0x3EF;
const REG_DAC_LEFT: u16 = 0x3FE;
const REG_DAC_RIGHT: u16 = 0x3FF;
/// End of the register window. Addresses below it decode as registers; the
/// rest of the 11-bit data memory is plain memory, matching the ARM window.
const REG_WINDOW_WORDS: u16 = DMEM_MASK + 1;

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
    /// The DSP wrote its INT register, requesting an AudioFIQ (INT0 bit 11).
    /// Consumed by CLIO after the DSP quantum. Any write raises, including a
    /// write of 0 (the reference sets its request flag unconditionally), and
    /// writes before the next tick coalesce into one request because the INT0
    /// pending bit is level-like. Runtime only: a restored state starts with
    /// no request pending.
    #[serde(skip)]
    pub audio_fiq: bool,
    pub audio_status: u16,
    pub program_count: i16,
    pub program_reload: i16,
    /// Sample phase in units of `1 / SAMPLE_PERIOD_TICKS_NUM` tick; always
    /// below `SAMPLE_PERIOD_TICKS_NUM`.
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
    /// Check the invariants a decoded save state must satisfy.
    ///
    /// `tick` assumes the phase accumulator is already reduced; a crafted
    /// value above one sample period would make the normalisation loop run
    /// tens of thousands of times per call. The register-index fields are
    /// masked on use, but keeping them inside the data-memory window avoids
    /// silently aliasing a crafted value onto a different register.
    pub fn validate_state(&self) -> Result<(), String> {
        if self.imem.len() != IMEM_WORDS {
            return Err(format!(
                "imem has {} words, expected {IMEM_WORDS}",
                self.imem.len()
            ));
        }
        if self.dmem.len() != DMEM_WORDS {
            return Err(format!(
                "dmem has {} words, expected {DMEM_WORDS}",
                self.dmem.len()
            ));
        }
        if self.pc > DMEM_MASK {
            return Err(format!("pc {:#06x} is outside the data memory", self.pc));
        }
        if self.audio_fiq {
            // The request is runtime-only (serde skip). CLIO consumes it in
            // the same tick that the DSP sets it, so a pending request at a
            // save boundary would be silently lost; reject it instead.
            return Err("an AudioFIQ request must be consumed by CLIO before saving".into());
        }
        if self.tick_accumulator as u64 >= SAMPLE_PERIOD_TICKS_NUM {
            return Err(format!(
                "tick_accumulator {} is not below one sample period ({SAMPLE_PERIOD_TICKS_NUM})",
                self.tick_accumulator
            ));
        }
        // Register-index fields (`rbase`, `rmap`, `rbsr`) are masked on use
        // and `op_mask` is a bit mask, not an address, so any u16 value is
        // representable without breaking memory safety.
        Ok(())
    }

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
            audio_fiq: false,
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

    /// Raw data-memory read, as the ARM sees it through the DSP memory window.
    pub fn dmem_read(&self, addr: u16) -> u16 {
        self.dmem[(addr as usize) % DMEM_WORDS]
    }

    /// Raw data-memory write, as the ARM sees it through the DSP memory window.
    ///
    /// The audio register file is *not* decoded here: on hardware it is the DSP
    /// that addresses those registers, and the ARM window is plain memory.
    pub fn dmem_write(&mut self, addr: u16, value: u16) {
        let i = (addr as usize) % DMEM_WORDS;
        self.dmem[i] = value;
    }

    /// DSP-side read of the 11-bit data-memory space: the audio register file
    /// is overlaid only on the low [`REG_WINDOW_WORDS`] words, so the upper half
    /// reads plain memory exactly as the ARM window does.
    fn dsp_read(&self, addr: u16) -> u16 {
        let index = (addr as usize) % DMEM_WORDS;
        if addr >= REG_WINDOW_WORDS {
            return self.dmem[index];
        }
        match addr {
            REG_AUDIO_STATUS => self.audio_status,
            REG_DSP_SEMAPHORE_STATUS => self.semaphore_status(),
            REG_DSP_SEMAPHORE_DATA => self.dsp_semaphore as u16,
            REG_DSP_INT => self.int,
            REG_PROGRAM_COUNT => self.program_count as u16,
            REG_DAC_LEFT => self.dac_left as u16,
            REG_DAC_RIGHT => self.dac_right as u16,
            _ => self.dmem[index],
        }
    }

    /// DSP-side write of the 11-bit data-memory space. This is the only path
    /// that latches the DAC registers, and only inside the register window.
    fn dsp_write(&mut self, addr: u16, value: u16) {
        let index = (addr as usize) % DMEM_WORDS;
        if addr >= REG_WINDOW_WORDS {
            self.dmem[index] = value;
            return;
        }
        match addr {
            REG_AUDIO_STATUS => self.audio_status = value,
            // The DSP acknowledges the ARM's semaphore write by setting the
            // low status bit; the ARM sees it in the high half of its read.
            REG_DSP_SEMAPHORE_STATUS => {
                let status = self.semaphore_status() | 0x01;
                self.set_semaphore_status(status);
            }
            // The DSP publishing data replaces the status with 0x4.
            REG_DSP_SEMAPHORE_DATA => {
                self.dsp_semaphore = value as u32;
                self.set_semaphore_status(0x04);
            }
            REG_DSP_INT => {
                self.int = value;
                // The DSP requests the audio interrupt by writing its INT
                // register; CLIO raises INT0 bit 11 and the ARM acknowledges.
                self.audio_fiq = true;
            }
            REG_PROGRAM_COUNT => self.program_count = value as i16,
            REG_DAC_LEFT => self.dac_left = value as i16,
            REG_DAC_RIGHT => self.dac_right = value as i16,
            _ => self.dmem[index] = value,
        }
    }

    /// Semaphore status as the ARM observes it: the high half of
    /// [`Self::arm_semaphore_read`]. `arm_semaphore` holds `status << 16 |
    /// data`; `dsp_semaphore` is the data register the DSP and CLIO read.
    fn semaphore_status(&self) -> u16 {
        (self.arm_semaphore >> 16) as u16
    }

    fn set_semaphore_status(&mut self, status: u16) {
        self.arm_semaphore = ((status as u32) << 16) | (self.dsp_semaphore & 0xFFFF);
    }

    pub fn set_running(&mut self, running: bool) {
        if running && !self.running {
            self.accumulator = 0;
        }
        self.running = running;
    }

    /// ARM writes semaphore data (low 16 bits) and marks status 0x8.
    pub fn arm_semaphore_write(&mut self, value: u32) {
        self.dsp_semaphore = value & 0xFFFF;
        self.set_semaphore_status(0x08);
    }

    /// ARM reads `status << 16 | data`, matching the CLIO semaphore register.
    pub fn arm_semaphore_read(&self) -> u32 {
        self.arm_semaphore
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

    /// Advance the DSP by `ticks` cycles of [`TICK_CLOCK_HZ`].
    ///
    /// The phase accumulator keeps the exact `125000/441` sample period, so a
    /// frame of 208,333 ARM cycles produces 734-735 samples (735 per
    /// 44,100 Hz second) instead of the 367 a 25 MHz-derived period gives.
    pub fn tick(&mut self, ticks: u32) {
        let mut acc = self.tick_accumulator as u64 + ticks as u64 * SAMPLE_PERIOD_TICKS_DEN;
        while acc >= SAMPLE_PERIOD_TICKS_NUM {
            acc -= SAMPLE_PERIOD_TICKS_NUM;
            for _ in 0..MAX_TAGS_PER_QUANTUM {
                if !self.running {
                    break;
                }
                self.execute_one();
            }
            // The DAC is latched after the program has run for this period,
            // as in the reference (the sample is read after `opera_dsp_loop`).
            self.push_sample();
        }
        self.tick_accumulator = acc as u32;
    }

    fn fetch_tag(&mut self) -> u16 {
        let tag = self.dmem[(self.pc as usize) & DMEM_MASK as usize];
        self.pc = self.pc.wrapping_add(1) & DMEM_MASK;
        tag
    }

    /// Decode an operand tag into its value and optional writeback address.
    ///
    /// The tag layout is reference-derived (`PROVENANCE_REVIEW_REQUIRED`):
    /// type in bits 13-15, NROF address/indirect/writeback in bits 0-10, and a
    /// signed 13-bit immediate with a left-justify bit for types 6/7. The
    /// register-file formats (types 0-3 and 5) need `REGCONV`/`RMAP`, which are
    /// not modelled, so they are counted as unsupported rather than silently
    /// decoding to zero.
    fn operand(&mut self, tag: u16) -> (u16, Option<u16>) {
        match tag >> 13 {
            4 => {
                let addr = tag & DMEM_MASK;
                let mut value = self.dsp_read(addr);
                if tag & 0x400 != 0 {
                    value = self.dsp_read(value);
                }
                let writeback = if tag & 0x800 != 0 { Some(addr) } else { None };
                (value, writeback)
            }
            6 | 7 => {
                // 13-bit signed immediate, sign-extended from bit 12 like the
                // reference `int32_t IMMEDIATE:13` bitfield, then left-justified
                // by JUSTIFY.
                let immediate = (((tag & 0x1FFF) << 3) as i16 >> 3) as i32;
                let justify = (tag >> 13) & 1;
                (((immediate << justify) & 0xFFFF) as u16, None)
            }
            _ => {
                self.stats.unsupported += 1;
                self.stats.last_unsupported = tag as u32;
                (0, None)
            }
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
                // The destination field is an address, optionally indirect:
                // with DI set the memory word holds the real destination.
                let mut addr = addr;
                if tag & 0x400 != 0 {
                    addr = self.dsp_read(addr);
                }
                self.dsp_write(addr, value);
            }
            _ => {
                self.stats.unsupported += 1;
                self.stats.last_unsupported = tag as u32;
            }
        }
    }

    fn execute_alu(&mut self, aif: u16) {
        self.stats.alu_instructions += 1;
        // AIF field layout: reference-derived (`PROVENANCE_REVIEW_REQUIRED`).
        let bs = aif & 0xF;
        let alu = (aif >> 4) & 0xF;
        let muxb = (aif >> 8) & 3;
        let muxa = (aif >> 10) & 3;
        let m2sel = (aif >> 12) & 1;

        // Fetch the operands this instruction requests, in the fixed order
        // MULT1, MULT2, ALU1, ALU2, BS.
        let mut writeback = None;
        let mut shift_operand = None;
        for (slot, requested) in operand_requests(bs, muxa, muxb, m2sel).iter().enumerate() {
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
                _ => shift_operand = Some(value),
            }
            if wb.is_some() {
                writeback = wb;
            }
        }

        // The carry flag is both an input (carry-in forms of ADD/SUB) and an
        // output of this instruction, so snapshot it first.
        let carry_in = self.flags.carry;
        let (aop, bop) = self.alu_operands(alu, muxa, muxb, m2sel, carry_in);
        let (result, carry, overflow) = alu_result(alu, aop, bop);

        // Flags describe the 32-bit ALU result before the barrel shift.
        // `negative` is the sign bit and `zero` only looks at the 16-bit integer
        // field; the latter is reference-derived, not a standard zero test.
        self.flags.zero = (result as u32 & 0xFFFF_0000) == 0;
        self.flags.negative = result < 0;
        self.flags.carry = carry;
        self.flags.overflow = overflow;

        // Five-bit shifter selector: BS[3:0] plus ALU[3] as the MSB. A BS
        // field of 8 instead takes the selector from the operand stream. The
        // composition is reference-derived (`PROVENANCE_REVIEW_REQUIRED`).
        let selector = shift_operand.unwrap_or(bs | ((alu & 8) << 1));
        self.accumulator = self.barrel_shift(selector, result);
        if let Some(addr) = writeback {
            self.dsp_write(addr, (self.accumulator >> 16) as u16);
        }
    }

    /// Apply one barrel-shifter position to the ALU result.
    ///
    /// The 5-bit selector is decoded by [`shift_operation`]. Positions outside
    /// 0..=31 can only come from an operand-supplied selector; they are a
    /// documented no-op (provisional, since the hardware behaviour is
    /// unconfirmed).
    fn barrel_shift(&mut self, selector: u16, value: i32) -> i32 {
        match shift_operation(selector) {
            ShiftOp::Pass => value,
            ShiftOp::Left(amount) => value.wrapping_shl(amount),
            ShiftOp::Right { amount, logical } => {
                if logical {
                    ((value as u32) >> amount) as i32
                } else {
                    value >> amount
                }
            }
            ShiftOp::Saturate => self.saturate(value),
            ShiftOp::Feedback => {
                self.flags.carry = value < 0;
                feedback_shift(value)
            }
        }
    }

    /// Saturate an overflowing ALU result to the DSP's 16-bit sample range.
    ///
    /// Overflow means the exact result left the signed 32-bit range, so the
    /// wrapped result has the opposite sign of the exact one: a negative
    /// wrapped value came from a positive overflow and saturates to the
    /// largest sample, while a non-negative wrapped value came from a negative
    /// overflow and saturates to the smallest.
    fn saturate(&self, wrapped: i32) -> i32 {
        if !self.flags.overflow {
            return wrapped;
        }
        if wrapped < 0 {
            CLIP_POSITIVE
        } else {
            CLIP_NEGATIVE
        }
    }

    /// Select the two ALU operands from the MUX fields.
    ///
    /// MUXA/MUXB 0-2 pick the accumulator or a 16-bit register aligned to the
    /// high half. MUX 3 uses the multiplier path; with `M2SEL` clear the
    /// multiplier is scaled by the integer part of the accumulator, with
    /// `M2SEL` set it is `MULT1 * MULT2 * 2`.
    ///
    /// The MUX encoding is reference-derived (`PROVENANCE_REVIEW_REQUIRED`).
    /// The ACSBU carry-in behaviour for ALU 3/5 is a provisional model: the
    /// carry becomes the B operand at bit 16, and in the non-product
    /// multiplier mode (`M2SEL` clear) it also gates MULT1. `M2SEL` still
    /// selects the multiplier product when set; that is an internal
    /// consistency choice, not hardware-confirmed.
    fn alu_operands(
        &self,
        alu: u16,
        muxa: u16,
        muxb: u16,
        m2sel: u16,
        carry_in: bool,
    ) -> (i32, i32) {
        let aop = match muxa {
            1 => high_half(self.alu1),
            2 => high_half(self.alu2),
            3 => {
                if (alu == 3 || alu == 5) && m2sel == 0 {
                    // Provisional (ACSBU): in the non-product multiplier mode
                    // the carry-in gates MULT1.
                    if carry_in {
                        high_half(self.mult1)
                    } else {
                        0
                    }
                } else {
                    self.multiplier_path(m2sel, true)
                }
            }
            _ => self.accumulator,
        };
        let bop = if alu == 3 || alu == 5 {
            // Provisional (ACSBU): the carry-in enters at bit 16.
            if carry_in {
                1 << 16
            } else {
                0
            }
        } else {
            match muxb {
                1 => high_half(self.alu1),
                2 => high_half(self.alu2),
                3 => self.multiplier_path(m2sel, false),
                _ => self.accumulator,
            }
        };
        (aop, bop)
    }

    /// Multiplier operand for MUX 3.
    ///
    /// `mask_before_multiply` distinguishes the A path (`(Y >> 15) & !1`, the
    /// integer part rounded down to even, then multiplied) from the B path
    /// (`(MULT1 * (Y >> 15)) & !1`, the product cleared to even). The signed
    /// 16x16 product is arithmetic; the `& !1` rounding and the A/B asymmetry
    /// are reference-derived (`PROVENANCE_REVIEW_REQUIRED`).
    fn multiplier_path(&self, m2sel: u16, mask_before_multiply: bool) -> i32 {
        let m1 = self.mult1 as i16 as i32;
        if m2sel == 1 {
            return m1.wrapping_mul(self.mult2 as i16 as i32).wrapping_shl(1);
        }
        let integer = self.accumulator >> 15;
        if mask_before_multiply {
            m1.wrapping_mul(integer & !1)
        } else {
            m1.wrapping_mul(integer) & !1
        }
    }
}

/// Largest 16-bit sample, in the integer half of the accumulator.
const SAMPLE_MAX: i32 = i16::MAX as i32;
/// Smallest 16-bit sample, in the integer half of the accumulator.
const SAMPLE_MIN: i32 = i16::MIN as i32;

/// Low fraction bits of the positive saturation value.
///
/// INTEROPERABILITY_REQUIRED_VALUE: the 16-bit sample range explains the
/// integer half, but not the `0xF000` fraction. It is the value the audio path
/// expects, so it is kept as observed hardware data.
const CLIP_POSITIVE_GUARD: i32 = 0xF000;
/// Positive CLIP saturation: the largest 16-bit sample plus the guard nibble.
const CLIP_POSITIVE: i32 = (SAMPLE_MAX << 16) | CLIP_POSITIVE_GUARD;
/// Negative CLIP saturation: the smallest 16-bit sample, with a zero fraction.
const CLIP_NEGATIVE: i32 = SAMPLE_MIN << 16;
/// Rounding constant used by ALU codes 6 (add) and 7 (subtract).
///
/// INTEROPERABILITY_REQUIRED_VALUE: the exact rounding step is observed
/// hardware behaviour, not derivable from 16-bit fixed-point arithmetic alone.
const ALU_ROUND: i32 = 0x1000;

/// One barrel-shifter position, described by the arithmetic it performs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShiftOp {
    /// Pass the value through unchanged.
    Pass,
    /// Left shift by the given amount, discarding bits above bit 31.
    Left(u32),
    /// Right shift by `amount`; `logical` selects zero fill instead of the
    /// sign fill of an arithmetic shift.
    Right { amount: u32, logical: bool },
    /// Saturate when the ALU overflow flag is set.
    Saturate,
    /// Shift left by one, feeding the old sign back at bit 16.
    Feedback,
}

/// Left-shift amounts for selector positions 0..=6.
///
/// INTEROPERABILITY_REQUIRED_VALUE: the amount assigned to each position is
/// the hardware's shifter encoding, not an arithmetic derivation. DSP programs
/// and the behavioural tests depend on the exact scaling.
const LEFT_SHIFT_AMOUNTS: [u32; 7] = [0, 1, 2, 3, 4, 5, 8];
/// Right-shift amounts for selector positions 9..=15 (and their 25..=31
/// mirrors).
///
/// INTEROPERABILITY_REQUIRED_VALUE, as `LEFT_SHIFT_AMOUNTS`.
const RIGHT_SHIFT_AMOUNTS: [u32; 7] = [16, 8, 5, 4, 3, 2, 1];

/// The operation of one 5-bit shifter selector.
///
/// Derived structure: the low nibble selects the operation, and bit 4 only
/// changes a right shift from arithmetic (sign fill) to logical (zero fill).
/// Positions 0 and 16 pass through, 7 and 23 saturate, 8 and 24 feed the sign
/// back, 1..=6 shift left and 9..=15 shift right. Selectors outside 0..=31 can
/// only be operand-supplied and are a documented no-op.
///
/// The numeric amounts are interoperability data (`LEFT_SHIFT_AMOUNTS`,
/// `RIGHT_SHIFT_AMOUNTS`); each operation's arithmetic is applied in
/// [`Dsp::barrel_shift`].
fn shift_operation(selector: u16) -> ShiftOp {
    if selector >= 32 {
        return ShiftOp::Pass;
    }
    let position = (selector & 0xF) as usize;
    let logical = selector & 0x10 != 0;
    match position {
        0 => ShiftOp::Pass,
        1..=6 => ShiftOp::Left(LEFT_SHIFT_AMOUNTS[position]),
        7 => ShiftOp::Saturate,
        8 => ShiftOp::Feedback,
        _ => ShiftOp::Right {
            amount: RIGHT_SHIFT_AMOUNTS[position - 9],
            logical,
        },
    }
}

/// Bits 16..30 of the pre-shift value: the part that survives a left shift
/// into the accumulator's upper half.
const FEEDBACK_HIGH_MASK: u32 = 0x7FFF_0000;
/// The 32-bit sign bit, relocated to bit 16 by [`feedback_shift`].
const SIGN_BIT: u32 = 0x8000_0000;
/// Guard nibble preserved across the feedback shift.
///
/// INTEROPERABILITY_REQUIRED_VALUE: the hardware keeps bits 12-15 of the
/// pre-shift value; that field layout is observed, not derived.
const FEEDBACK_GUARD_MASK: u32 = 0xF000;

/// Left shift with sign feedback.
///
/// Derived bit relocation: the upper 15 bits move one place left (bit 31
/// leaves the accumulator), the old sign bit is placed at bit 16, and the
/// guard nibble is carried through; bits 0-11 are cleared. The choice of bit
/// 16 for the feedback and bits 12-15 for the guard is interoperability data
/// (`FEEDBACK_GUARD_MASK`), not arithmetic.
fn feedback_shift(value: i32) -> i32 {
    let bits = value as u32;
    (((bits & FEEDBACK_HIGH_MASK) << 1) | ((bits & SIGN_BIT) >> 15) | (bits & FEEDBACK_GUARD_MASK))
        as i32
}

/// Operand slots requested by an ALU instruction, in fetch order
/// MULT1, MULT2, ALU1, ALU2, BS.
///
/// The slot order and the MUX-to-slot mapping are reference-derived
/// (`PROVENANCE_REVIEW_REQUIRED`); what follows from the encoding is that a
/// slot is requested at most once even when both MUX fields select it.
fn operand_requests(bs: u16, muxa: u16, muxb: u16, m2sel: u16) -> [bool; 5] {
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
    req
}

/// Sign-extend a 16-bit register into the high half of the accumulator.
fn high_half(register: u16) -> i32 {
    (register as i16 as i32) << 16
}

/// Operation selected by the four-bit ALU code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AluOp {
    PassA,
    NegateB,
    Add,
    Subtract,
    AddRound,
    SubtractRound,
    NotA,
    And,
    Nand,
    Or,
    Nor,
    Xor,
    Xnor,
}

/// Decode an ALU code into its operation.
///
/// The code-to-operation assignment is hardware interoperability data, not a
/// derivation. Codes 3 and 5 share the arithmetic of 2 and 4 but additionally
/// take the ACSBU carry-in operand (see [`Dsp::alu_operands`]).
fn alu_operation(code: u16) -> AluOp {
    match code {
        0 | 8 => AluOp::PassA,
        1 => AluOp::NegateB,
        2 | 3 => AluOp::Add,
        4 | 5 => AluOp::Subtract,
        6 => AluOp::AddRound,
        7 => AluOp::SubtractRound,
        9 => AluOp::NotA,
        10 => AluOp::And,
        11 => AluOp::Nand,
        12 => AluOp::Or,
        13 => AluOp::Nor,
        14 => AluOp::Xor,
        _ => AluOp::Xnor,
    }
}

/// Execute one ALU code, returning the 32-bit result and the carry/overflow
/// flags. Bitwise codes clear both flags.
///
/// The arithmetic of each operation (two's-complement add/subtract and the
/// bitwise truth tables) is mathematical; only the code assignment in
/// [`alu_operation`] is observed data.
fn alu_result(alu: u16, aop: i32, bop: i32) -> (i32, bool, bool) {
    match alu_operation(alu) {
        AluOp::PassA => (aop, false, false),
        AluOp::NegateB => sub_result(0, bop),
        AluOp::Add => add_result(aop, bop),
        AluOp::Subtract => sub_result(aop, bop),
        AluOp::AddRound => add_result(aop, ALU_ROUND),
        AluOp::SubtractRound => sub_result(aop, ALU_ROUND),
        AluOp::NotA => (!aop, false, false),
        AluOp::And => (aop & bop, false, false),
        AluOp::Nand => (!(aop & bop), false, false),
        AluOp::Or => (aop | bop, false, false),
        AluOp::Nor => (!(aop | bop), false, false),
        AluOp::Xor => (aop ^ bop, false, false),
        AluOp::Xnor => (!(aop ^ bop), false, false),
    }
}

/// 32-bit addition with its carry and overflow flags.
fn add_result(a: i32, b: i32) -> (i32, bool, bool) {
    let y = a.wrapping_add(b);
    let (carry, overflow) = add_flags(a, b, y);
    (y, carry, overflow)
}

/// 32-bit subtraction with its carry (no borrow) and overflow flags.
fn sub_result(a: i32, b: i32) -> (i32, bool, bool) {
    let y = a.wrapping_sub(b);
    let (carry, overflow) = sub_flags(a, b, y);
    (y, carry, overflow)
}

/// Carry-out and signed overflow of the 32-bit addition `a + b = y`.
///
/// Both follow from the mathematical definition of two's-complement addition:
/// the carry is whether the unsigned sum exceeds 32 bits, and the overflow is
/// whether the result sign contradicts both operand signs.
fn add_flags(a: i32, b: i32, y: i32) -> (bool, bool) {
    let carry = u64::from(a as u32) + u64::from(b as u32) > u64::from(u32::MAX);
    let overflow = ((a ^ y) & (b ^ y)) < 0;
    (carry, overflow)
}

/// Carry (no borrow) and signed overflow of the 32-bit subtraction
/// `a - b = y`.
///
/// `carry` is the complement of the unsigned borrow, matching the addition
/// convention; `overflow` is whether the exact difference leaves the signed
/// 32-bit range.
fn sub_flags(a: i32, b: i32, y: i32) -> (bool, bool) {
    let carry = (a as u32) >= (b as u32);
    let overflow = ((a ^ b) & (a ^ y)) < 0;
    (carry, overflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Immediate operand tag (13-bit sign-extended value, JUSTIFY = 0).
    fn imm(value: u16) -> u16 {
        (6 << 13) | (value & 0x1FFF)
    }

    /// NROF operand tag addressing `addr` directly.
    fn nrof(addr: u16) -> u16 {
        (4 << 13) | (addr & 0x3FF)
    }

    /// Write one ALU instruction (AIF at dmem[0], operands after it) and run it.
    fn run_alu(
        dsp: &mut Dsp,
        alu: u16,
        muxa: u16,
        muxb: u16,
        m2sel: u16,
        bs: u16,
        operands: &[u16],
    ) {
        let aif = bs | (alu << 4) | (muxb << 8) | (muxa << 10) | (m2sel << 12);
        dsp.dmem_write(0, aif);
        for (i, &tag) in operands.iter().enumerate() {
            dsp.dmem_write(1 + i as u16, tag);
        }
        dsp.pc = 0;
        dsp.execute_one();
    }

    #[test]
    fn dsp_int_write_requests_one_audio_fiq() {
        let mut dsp = Dsp::new();
        assert!(!dsp.audio_fiq);
        dsp.dsp_write(REG_DSP_INT, 0x1234);
        assert_eq!(dsp.int, 0x1234);
        assert!(dsp.audio_fiq, "the INT write requests audio service");
    }

    #[test]
    fn pending_audio_fiq_is_not_a_valid_saved_state() {
        let mut dsp = Dsp::new();
        dsp.dsp_write(REG_DSP_INT, 1);
        assert!(
            dsp.validate_state().is_err(),
            "a pending request is not saved"
        );
        dsp.audio_fiq = false;
        assert!(dsp.validate_state().is_ok());
    }

    #[test]
    fn dsp_int_writes_coalesce_and_zero_still_requests() {
        let mut dsp = Dsp::new();
        dsp.dsp_write(REG_DSP_INT, 0);
        assert_eq!(dsp.int, 0);
        assert!(
            dsp.audio_fiq,
            "a zero write still requests, like the reference"
        );
        // The flag is a latch: later writes before CLIO consumes it coalesce.
        dsp.dsp_write(REG_DSP_INT, 1);
        dsp.dsp_write(REG_DSP_INT, 2);
        assert_eq!(dsp.int, 2);
        assert!(dsp.audio_fiq);
    }

    #[test]
    fn dac_registers_are_dsp_side_registers_not_arm_window_memory() {
        let mut dsp = Dsp::new();
        // The ARM memory window is plain data memory: it must not latch the
        // DAC, or guest data writes at 0x3FE/0x3FF would be mistaken for audio.
        dsp.dmem_write(REG_DAC_LEFT, 0x1111);
        dsp.dmem_write(REG_DAC_RIGHT, 0x2222);
        assert_eq!((dsp.dac_left, dsp.dac_right), (0, 0));
        assert_eq!(dsp.dmem_read(REG_DAC_LEFT), 0x1111);
        // The DSP-side decode latches them.
        dsp.dsp_write(REG_DAC_LEFT, 0x1234);
        dsp.dsp_write(REG_DAC_RIGHT, 0xFF00);
        assert_eq!(dsp.dac_left, 0x1234);
        assert_eq!(dsp.dac_right, -256);
        assert_eq!(dsp.dsp_read(REG_DAC_LEFT), 0x1234);
        assert_eq!(dsp.dsp_read(REG_DAC_RIGHT), 0xFF00);
    }

    #[test]
    fn upper_half_addresses_are_plain_dmem_on_the_dsp_side_too() {
        let mut dsp = Dsp::new();
        // 0x7EB is REG_AUDIO_STATUS mirrored by the old 10-bit mask, but it is
        // outside the register window and must alias the ARM view: dmem[0x7EB].
        dsp.dmem_write(0x7EB, 0x1234);
        assert_eq!(dsp.dsp_read(0x7EB), 0x1234);
        assert_eq!(dsp.audio_status, 0);

        dsp.dsp_write(0x7EB, 0x5678);
        assert_eq!(dsp.dmem_read(0x7EB), 0x5678);
        assert_eq!(
            dsp.audio_status, 0,
            "must not latch the audio-status register"
        );

        // The register window itself still decodes.
        dsp.dsp_write(REG_AUDIO_STATUS, 0x9ABC);
        assert_eq!(dsp.dsp_read(REG_AUDIO_STATUS), 0x9ABC);
        assert_eq!(dsp.dmem_read(REG_AUDIO_STATUS), 0);
    }

    #[test]
    fn dsp_program_writes_reach_the_dac_and_the_audio_fifo() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        // move imm 0x0123 -> DAC left, move imm 0x0456 -> DAC right, sleep.
        dsp.dmem_write(0, 0x8000 | (32 << 7) | REG_DAC_LEFT);
        dsp.dmem_write(1, imm(0x0123));
        dsp.dmem_write(2, 0x8000 | (32 << 7) | REG_DAC_RIGHT);
        dsp.dmem_write(3, imm(0x0456));
        dsp.dmem_write(4, 0x8000 | (7 << 7)); // sleep

        // Just over one sample period (125000/441 = 283.45 ticks).
        dsp.tick(284);
        assert_eq!((dsp.dac_left, dsp.dac_right), (0x0123, 0x0456));
        let mut out = Vec::new();
        dsp.drain_samples(&mut out, 8);
        assert_eq!(out, vec![0x0123, 0x0456]);
    }

    #[test]
    fn dac_is_latched_after_the_program_runs_for_the_period() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0, 0x8000 | (32 << 7) | REG_DAC_LEFT);
        dsp.dmem_write(1, imm(0x0123));
        dsp.dmem_write(2, 0x8000 | (7 << 7)); // sleep
        dsp.dsp_write(REG_DAC_LEFT, 0x0100);
        dsp.tick(284);
        let mut out = Vec::new();
        dsp.drain_samples(&mut out, 8);
        assert_eq!(
            out,
            vec![0x0123, 0],
            "the sample latched for this period must include this period's DAC write"
        );
    }

    #[test]
    fn sample_cadence_is_44100_hz_in_the_arm_clock_domain() {
        let mut dsp = Dsp::new();
        dsp.tick(TICK_CLOCK_HZ);
        assert_eq!(dsp.stats.samples, SAMPLE_RATE as u64);

        // One NTSC frame is 12,500,000 / 60 = 208,333 ARM cycles, so the
        // exact phase gives 734 then 735 samples: 44,100/60 = 735 expected.
        // The old 568-tick (25 MHz) period gave 208,333 / 568 = 366.8.
        let mut dsp = Dsp::new();
        let frame = TICK_CLOCK_HZ / 60;
        dsp.tick(frame);
        let first = dsp.stats.samples;
        dsp.tick(frame);
        let second = dsp.stats.samples - first;
        assert_eq!((first, second), (734, 735));
    }

    #[test]
    fn immediate_operands_sign_extend_from_bit_12() {
        let mut dsp = Dsp::new();
        assert_eq!(dsp.operand((6 << 13) | 0x1FFF), (0xFFFF, None), "-1");
        assert_eq!(dsp.operand((7 << 13) | 0x1FFF), (0xFFFE, None), "-1 << 1");
        assert_eq!(dsp.operand((6 << 13) | 0x0800), (0x0800, None), "+2048");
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

    #[test]
    fn barrel_shifter_matches_derived_table() {
        // Expected values are derived from the mathematical definition of each
        // operation (the position-to-operation assignment itself is
        // reference-observed):
        //   Left(n)            = x * 2^n  (mod 2^32)
        //   ArithmeticRight(n) = floor(x / 2^n)  (i.e. x >> n on i32)
        //   LogicalRight(n)    = (x as u32) >> n  (zero fill)
        let cases: &[(u16, u32, u32, &str)] = &[
            (0, 0x1234_5678, 0x1234_5678, "position 0 is identity"),
            (16, 0x1234_5678, 0x1234_5678, "position 16 is identity"),
            (1, 0x4000_0001, 0x8000_0002, "left 1 doubles"),
            (17, 0x4000_0001, 0x8000_0002, "position 17 repeats left 1"),
            (1, 0x8000_0000, 0, "left 1 discards bit 31"),
            (5, 1, 0x20, "left 5 multiplies by 32"),
            (21, 1, 0x20, "position 21 repeats left 5"),
            (6, 0x0100_0000, 0, "left 8 shifts bit 24 out"),
            (9, 0x8765_4321, 0xFFFF_8765, "arithmetic >>16 sign-extends"),
            (10, 0x8765_4321, 0xFF87_6543, "arithmetic >>8 sign-extends"),
            (
                15,
                0x8000_0001,
                0xC000_0000,
                "arithmetic >>1 replicates the sign",
            ),
            (25, 0x8765_4321, 0x0000_8765, "logical >>16 zero-fills"),
            (26, 0x8765_4321, 0x0087_6543, "logical >>8 zero-fills"),
            (31, 0x8000_0001, 0x4000_0000, "logical >>1 clears the sign"),
        ];
        let mut dsp = Dsp::new();
        for &(selector, input, expected, why) in cases {
            dsp.flags = DspFlags::default();
            assert_eq!(
                dsp.barrel_shift(selector, input as i32),
                expected as i32,
                "{why} (position {selector}, input {input:#010x})"
            );
        }
    }

    #[test]
    fn clip_saturates_only_when_overflow_is_set() {
        let mut dsp = Dsp::new();
        dsp.flags = DspFlags {
            overflow: false,
            negative: true,
            ..DspFlags::default()
        };
        assert_eq!(
            dsp.barrel_shift(7, 0x1234_5678),
            0x1234_5678,
            "CLIP passes through without overflow"
        );
        assert_eq!(
            dsp.barrel_shift(23, 0x1234_5678),
            0x1234_5678,
            "position 23 is the logical-half CLIP"
        );

        // Overflow means the wrapped result has the wrong sign, so a negative
        // wrapped result came from a positive overflow and saturates high.
        dsp.flags = DspFlags {
            overflow: true,
            negative: true,
            ..DspFlags::default()
        };
        assert_eq!(
            dsp.barrel_shift(7, 0x8000_0001u32 as i32),
            CLIP_POSITIVE,
            "overflow with a negative wrapped result saturates to 0x7FFF_F000"
        );

        // A positive wrapped result came from a negative overflow.
        dsp.flags = DspFlags {
            overflow: true,
            negative: false,
            ..DspFlags::default()
        };
        assert_eq!(
            dsp.barrel_shift(7, 0x7000_0000),
            CLIP_NEGATIVE,
            "overflow with a positive wrapped result saturates to 0x8000_0000"
        );
    }

    #[test]
    fn left_feedback_shift_injects_the_old_sign_and_keeps_the_guard_nibble() {
        let mut dsp = Dsp::new();
        // Positive value: sign 0, so bit 16 is clear. (0x4000_1234 << 1) &
        // 0xFFFE_0000 = 0x8000_0000; the guard nibble 0x1000 is preserved.
        assert_eq!(dsp.barrel_shift(8, 0x4000_1234), 0x8000_1000u32 as i32);
        assert!(!dsp.flags.carry, "old sign bit was clear");
        // Negative value: sign 1, so bit 16 is set. (0x8000_1234 << 1) is
        // 0x0000_2468, which the mask clears.
        assert_eq!(dsp.barrel_shift(8, 0x8000_1234u32 as i32), 0x0001_1000);
        assert!(dsp.flags.carry, "old sign bit was set");
        // Position 24 is the logical-half spelling of the same operation.
        assert_eq!(dsp.barrel_shift(24, 0x8000_1234u32 as i32), 0x0001_1000);
    }

    #[test]
    fn shift_zero_passes_every_value_through() {
        let mut dsp = Dsp::new();
        for selector in [0u16, 16] {
            for value in [0, 1, -1, i32::MIN, i32::MAX, 0x8000_1234u32 as i32] {
                assert_eq!(
                    dsp.barrel_shift(selector, value),
                    value,
                    "selector {selector}, value {value:#010x}"
                );
            }
        }
    }

    #[test]
    fn right_shifts_fill_with_the_sign_arithmetically_and_with_zero_logically() {
        let mut dsp = Dsp::new();
        let value = 0x8000_1234u32 as i32;
        // Position 15 is arithmetic >>1, position 31 logical >>1.
        assert_eq!(dsp.barrel_shift(15, value), 0xC000_091A_u32 as i32);
        assert_eq!(dsp.barrel_shift(31, value), 0x4000_091A);
        // Position 9 is arithmetic >>16, position 25 logical >>16.
        assert_eq!(dsp.barrel_shift(9, value), 0xFFFF_8000_u32 as i32);
        assert_eq!(dsp.barrel_shift(25, value), 0x0000_8000);
    }

    #[test]
    fn feedback_relocates_the_sign_instead_of_rotating_the_low_bits() {
        let mut dsp = Dsp::new();
        let value = 0x8000_1234u32 as i32;
        let feedback = dsp.barrel_shift(8, value);
        assert_eq!(feedback, 0x0001_1000);
        assert!(dsp.flags.carry, "the old sign becomes the carry flag");
        assert_ne!(
            feedback,
            (value as u32).rotate_left(1) as i32,
            "the fraction is not rotated in: only the guard nibble survives"
        );
    }

    #[test]
    fn saturation_spans_the_16_bit_sample_range() {
        assert_eq!(CLIP_POSITIVE, 0x7FFF_F000);
        assert_eq!(CLIP_NEGATIVE, i32::MIN);
        assert_eq!(CLIP_POSITIVE >> 16, i16::MAX as i32);
        assert_eq!(CLIP_NEGATIVE >> 16, i16::MIN as i32);

        let mut dsp = Dsp::new();
        dsp.flags.overflow = true;
        // A negative wrapped result came from positive overflow.
        for value in [-1, i32::MIN] {
            assert_eq!(dsp.barrel_shift(7, value), CLIP_POSITIVE);
        }
        // A non-negative wrapped result came from negative overflow.
        for value in [0, i32::MAX] {
            assert_eq!(dsp.barrel_shift(23, value), CLIP_NEGATIVE);
        }
    }

    #[test]
    fn feedback_composes_the_high_bits_sign_and_guard_nibble() {
        let mut dsp = Dsp::new();
        // Positive: no carry, bit 16 clear, guard nibble kept, low bits clear.
        let positive = dsp.barrel_shift(8, 0x1234_FEDC);
        assert!(!dsp.flags.carry);
        assert_eq!(positive, 0x2468_F000);
        assert_eq!(positive & 0xFFFF, 0xF000, "only the guard nibble survives");
        // Negative: carry set and the old sign placed at bit 16.
        let negative = dsp.barrel_shift(24, 0xF234_5678u32 as i32);
        assert!(dsp.flags.carry);
        assert_eq!(negative, 0xE469_5000_u32 as i32);
        assert_eq!(negative & (1 << 16), 1 << 16);
        assert_eq!(negative & 0xFFFF, 0x5000);
    }

    #[test]
    fn out_of_range_selector_is_a_documented_noop() {
        let mut dsp = Dsp::new();
        for selector in [32, 33, 0xFFFF] {
            assert_eq!(
                dsp.barrel_shift(selector, 0x1234_5678),
                0x1234_5678,
                "selector {selector:#x}"
            );
        }
    }

    #[test]
    fn operand_requests_follow_mult1_mult2_alu1_alu2_bs_order() {
        // MUXA=3 requests MULT1 and, when M2SEL, MULT2; MUXB=2 requests ALU2;
        // BS=8 requests the dynamic BS operand.
        assert_eq!(
            operand_requests(8, 3, 2, 1),
            [true, true, false, true, true]
        );
        // MUXA=2 -> ALU2, MUXB=1 -> ALU1, BS != 8 -> no BS operand.
        assert_eq!(
            operand_requests(0, 2, 1, 0),
            [false, false, true, true, false]
        );
        // Both muxes selecting the multiplier request MULT1 only once.
        assert_eq!(
            operand_requests(0, 3, 3, 0),
            [true, false, false, false, false]
        );
    }

    #[test]
    fn alu_bitwise_codes_match_truth_tables() {
        let a = 0xF0F0_00FFu32 as i32;
        let b = 0x0FF0_0F0Fu32 as i32;
        let cases: &[(u16, i32, &str)] = &[
            (0, a, "0: pass A"),
            (8, a, "8: pass A (mirror)"),
            (9, !a, "9: NOT A"),
            (10, a & b, "10: A AND B"),
            (11, !(a & b), "11: A NAND B"),
            (12, a | b, "12: A OR B"),
            (13, !(a | b), "13: A NOR B"),
            (14, a ^ b, "14: A XOR B"),
            (15, !(a ^ b), "15: A XNOR B"),
        ];
        for &(alu, expected, why) in cases {
            let (result, carry, overflow) = alu_result(alu, a, b);
            assert_eq!(result, expected, "{why}");
            assert!(!carry && !overflow, "{why} must clear carry and overflow");
        }
    }

    #[test]
    fn alu_add_sub_flags_match_carry_and_overflow_definitions() {
        // carry = unsigned carry-out (for subtraction: no borrow, i.e. a >= b).
        // overflow = signed overflow (the result sign contradicts the operands).
        let cases: &[(u16, i32, i32, i32, bool, bool, &str)] = &[
            (
                2,
                0x0001_0000,
                0x0002_0000,
                0x0003_0000,
                false,
                false,
                "small add",
            ),
            (
                2,
                -1,
                1,
                0,
                true,
                false,
                "unsigned wrap sets carry, not overflow",
            ),
            (
                2,
                i32::MAX,
                1,
                i32::MIN,
                false,
                true,
                "positive + positive overflows into the sign bit",
            ),
            (
                4,
                i32::MIN,
                1,
                i32::MAX,
                true,
                true,
                "min - 1 borrows and overflows",
            ),
            (
                4,
                5 << 16,
                3 << 16,
                2 << 16,
                true,
                false,
                "5 - 3 = 2 without borrow",
            ),
            (
                4,
                3 << 16,
                5 << 16,
                -2 << 16,
                false,
                false,
                "3 - 5 borrows, no overflow",
            ),
            (
                1,
                0,
                1 << 16,
                0xFFFF_0000u32 as i32,
                false,
                false,
                "negate 1.0 borrows",
            ),
            (
                6,
                0xFFFF_F000u32 as i32,
                0,
                0,
                true,
                false,
                "add rounding constant wraps with carry",
            ),
            (
                7,
                0x0000_1000,
                0,
                0,
                true,
                false,
                "subtract rounding constant",
            ),
        ];
        for &(alu, a, b, expected, carry, overflow, why) in cases {
            let (result, got_carry, got_overflow) = alu_result(alu, a, b);
            assert_eq!(result, expected, "{why}: result");
            assert_eq!(got_carry, carry, "{why}: carry");
            assert_eq!(got_overflow, overflow, "{why}: overflow");
        }
    }

    #[test]
    fn alu_bit3_extends_the_barrel_shift_selector() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 0x8765);
        // ALU=0 (pass), MUXA=1 (ALU1), BS=9 -> selector 9: arithmetic >>16.
        run_alu(&mut dsp, 0, 1, 0, 0, 9, &[nrof(0x10)]);
        assert_eq!(dsp.accumulator, 0xFFFF_8765u32 as i32);
        assert!(
            dsp.flags.negative,
            "flags describe the ALU result before the shift"
        );
        // ALU=8 (pass mirror), same BS=9 -> selector 25: logical >>16.
        run_alu(&mut dsp, 8, 1, 0, 0, 9, &[nrof(0x10)]);
        assert_eq!(dsp.accumulator, 0x0000_8765);
        assert!(dsp.flags.negative, "the pre-shift result is still negative");
    }

    #[test]
    fn bs_operand_overrides_the_shift_selector() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 0x4000);
        // BS field 8 requests a dynamic selector; ALU=0 passes ALU1.
        run_alu(&mut dsp, 0, 1, 0, 0, 8, &[nrof(0x10), imm(1)]);
        assert_eq!(
            dsp.accumulator, 0x8000_0000u32 as i32,
            "selector 1 shifts left by one"
        );
        run_alu(&mut dsp, 0, 1, 0, 0, 8, &[nrof(0x10), imm(15)]);
        assert_eq!(
            dsp.accumulator, 0x2000_0000,
            "selector 15 shifts arithmetically right by one"
        );
    }

    #[test]
    fn writeback_stores_the_shifted_high_half() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 5);
        // ADD ALU1 + ALU2 = 12 << 16; BS=1 doubles it to 24 << 16; WB1 -> 0x10.
        run_alu(&mut dsp, 2, 1, 2, 0, 1, &[nrof(0x10) | 0x800, imm(7)]);
        assert_eq!(dsp.accumulator, 24 << 16);
        assert_eq!(
            dsp.dmem_read(0x10),
            24,
            "writeback uses the shifted high half"
        );
    }

    #[test]
    fn alu_registers_are_sign_extended_into_the_high_half() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 0x8000);
        run_alu(&mut dsp, 0, 1, 0, 0, 0, &[nrof(0x10)]);
        assert_eq!(dsp.accumulator, 0x8000_0000u32 as i32);
        assert!(dsp.flags.negative);
        assert!(!dsp.flags.zero, "the integer field is non-zero");
    }

    #[test]
    fn multiplier_paths_use_signed_16bit_operands() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.accumulator = 5 << 15; // Y >> 15 == 5
        dsp.dmem_write(0x10, 3); // MULT1 = 3
                                 // MUXA=3, M2SEL=0: AOP = MULT1 * ((Y >> 15) & !1) = 3 * 4 = 12.
        run_alu(&mut dsp, 0, 3, 0, 0, 0, &[nrof(0x10)]);
        assert_eq!(dsp.accumulator, 12);

        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.accumulator = 5 << 15;
        dsp.dmem_write(0x10, 3);
        // MUXB=3, M2SEL=0: BOP = (MULT1 * (Y >> 15)) & !1 = (3 * 5) & !1 = 14.
        run_alu(&mut dsp, 2, 0, 3, 0, 0, &[nrof(0x10)]);
        assert_eq!(dsp.accumulator, (5 << 15) + 14);

        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 2); // MULT1
        dsp.dmem_write(0x11, 3); // MULT2
                                 // MUXA=3, M2SEL=1: AOP = MULT1 * MULT2 * 2 = 12.
        run_alu(&mut dsp, 0, 3, 0, 1, 0, &[nrof(0x10), nrof(0x11)]);
        assert_eq!(dsp.accumulator, 12);
    }

    #[test]
    fn add_sub_carry_forms_inject_the_carry_at_bit_16() {
        // Provisional ACSBU model: ALU 3/5 are the carry-in forms of ADD/SUB.
        // The incoming carry is added as bit 16, and when A comes from the
        // multiplier path it gates MULT1.
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.accumulator = 0x0001_0000;
        dsp.flags.carry = true;
        run_alu(&mut dsp, 3, 0, 0, 0, 0, &[]);
        assert_eq!(dsp.accumulator, 0x0002_0000, "ADD + carry");

        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.accumulator = 0x0003_0000;
        dsp.flags.carry = true;
        run_alu(&mut dsp, 5, 0, 0, 0, 0, &[]);
        assert_eq!(dsp.accumulator, 0x0002_0000, "SUB - carry");

        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 0x4000);
        dsp.flags.carry = false;
        run_alu(&mut dsp, 3, 3, 0, 0, 0, &[nrof(0x10)]);
        assert_eq!(dsp.accumulator, 0, "carry clear gates MULT1 to zero");
        dsp.flags.carry = true;
        run_alu(&mut dsp, 3, 3, 0, 0, 0, &[nrof(0x10)]);
        assert_eq!(
            dsp.accumulator, 0x4001_0000,
            "carry set adds MULT1 and the carry bit"
        );
    }

    #[test]
    fn zero_flag_ignores_the_fractional_half() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 0xFFFF);
        dsp.dmem_write(0x11, 1);
        // 0xFFFF_0000 + 0x0001_0000 wraps to zero with carry, no overflow.
        run_alu(&mut dsp, 2, 1, 2, 0, 0, &[nrof(0x10), nrof(0x11)]);
        assert_eq!(dsp.accumulator, 0);
        assert!(dsp.flags.zero && dsp.flags.carry && !dsp.flags.overflow);
    }

    #[test]
    fn add_sub_flags_match_wide_integer_models() {
        // Independent model: compute the exact result in 64 bits and compare
        // with the unsigned carry / signed overflow definitions.
        let values = [
            0,
            1,
            -1,
            0x7FFF_FFFF,
            i32::MIN,
            0x0001_0000,
            0xFFFF_0000u32 as i32,
            0x1234_5678,
            0x8765_4321u32 as i32,
        ];
        for &a in &values {
            for &b in &values {
                let y = a.wrapping_add(b);
                let (carry, overflow) = add_flags(a, b, y);
                let exact = a as i64 + b as i64;
                assert_eq!(
                    carry,
                    u64::from(a as u32) + u64::from(b as u32) > u64::from(u32::MAX),
                    "add carry {a:#010x} + {b:#010x}"
                );
                assert_eq!(
                    overflow,
                    exact < i32::MIN as i64 || exact > i32::MAX as i64,
                    "add overflow {a:#010x} + {b:#010x}"
                );

                let y = a.wrapping_sub(b);
                let (carry, overflow) = sub_flags(a, b, y);
                let exact = a as i64 - b as i64;
                assert_eq!(
                    carry,
                    (a as u32) >= (b as u32),
                    "sub carry {a:#010x} - {b:#010x}"
                );
                assert_eq!(
                    overflow,
                    exact < i32::MIN as i64 || exact > i32::MAX as i64,
                    "sub overflow {a:#010x} - {b:#010x}"
                );
            }
        }
    }

    #[test]
    fn every_barrel_position_implements_its_assigned_operation() {
        // The position assignment is reference-derived; this checks the
        // implementation of each assigned operation against its mathematical
        // definition.
        let values = [
            0,
            1,
            -1,
            0x1234_5678,
            0x8765_4321u32 as i32,
            i32::MIN,
            i32::MAX,
        ];
        let mut dsp = Dsp::new();
        for selector in 0..32u16 {
            for &x in &values {
                dsp.flags = DspFlags::default();
                let got = dsp.barrel_shift(selector, x);
                let expected = match shift_operation(selector) {
                    ShiftOp::Pass => x,
                    ShiftOp::Left(n) => x.wrapping_mul(1i32 << n),
                    ShiftOp::Right {
                        amount,
                        logical: false,
                    } => (x as i64 >> amount) as i32,
                    ShiftOp::Right {
                        amount,
                        logical: true,
                    } => ((x as u32) >> amount) as i32,
                    // Overflow is clear, so SATURATE passes the value through.
                    ShiftOp::Saturate => x,
                    ShiftOp::Feedback => {
                        let sign = x < 0;
                        let mut expected = ((x as u32) << 1) & 0xFFFE_0000;
                        if sign {
                            expected |= 1 << 16;
                        }
                        expected |= (x as u32) & 0xF000;
                        assert_eq!(
                            dsp.flags.carry, sign,
                            "feedback carry at position {selector}"
                        );
                        expected as i32
                    }
                };
                assert_eq!(got, expected, "position {selector}, input {x:#010x}");
            }
        }
    }

    #[test]
    fn shifter_halves_pair_left_clip_and_feedback_and_differ_only_on_right_shifts() {
        // This pairing is observed in the reference-derived position map; the
        // test records it so a later independent source can confirm or refute it.
        for n in 0..16u16 {
            let low = shift_operation(n);
            let high = shift_operation(n + 16);
            match low {
                ShiftOp::Right {
                    amount,
                    logical: false,
                } => assert_eq!(
                    high,
                    ShiftOp::Right {
                        amount,
                        logical: true
                    },
                    "position {n} pairs with {}",
                    n + 16
                ),
                other => assert_eq!(high, other, "position {n} pairs with {}", n + 16),
            }
        }
    }

    #[test]
    fn operand_requests_cover_every_aif_combination() {
        for bs in 0..16u16 {
            for muxa in 0..4u16 {
                for muxb in 0..4u16 {
                    for m2sel in 0..2u16 {
                        let req = operand_requests(bs, muxa, muxb, m2sel);
                        assert_eq!(req[0], muxa == 3 || muxb == 3, "MULT1");
                        assert_eq!(req[1], m2sel == 1 && (muxa == 3 || muxb == 3), "MULT2");
                        assert_eq!(req[2], muxa == 1 || muxb == 1, "ALU1");
                        assert_eq!(req[3], muxa == 2 || muxb == 2, "ALU2");
                        assert_eq!(req[4], bs == 8, "BS");
                    }
                }
            }
        }
    }

    #[test]
    fn alu_operand_selection_covers_every_mux_combination() {
        let mut dsp = Dsp::new();
        dsp.accumulator = 5 << 15; // Y >> 15 == 5
        dsp.mult1 = 3;
        dsp.mult2 = 7;
        dsp.alu1 = 0x8001;
        dsp.alu2 = 0x7FFF;
        let acc = dsp.accumulator;
        let hh = |r: u16| (r as i16 as i32) << 16;
        for muxa in 0..4u16 {
            for muxb in 0..4u16 {
                for m2sel in 0..2u16 {
                    let (a, b) = dsp.alu_operands(0, muxa, muxb, m2sel, false);
                    let expected_a = match muxa {
                        0 => acc,
                        1 => hh(0x8001),
                        2 => hh(0x7FFF),
                        _ => {
                            if m2sel == 1 {
                                3 * 7 * 2
                            } else {
                                3 * ((acc >> 15) & !1)
                            }
                        }
                    };
                    let expected_b = match muxb {
                        0 => acc,
                        1 => hh(0x8001),
                        2 => hh(0x7FFF),
                        _ => {
                            if m2sel == 1 {
                                3 * 7 * 2
                            } else {
                                (3 * (acc >> 15)) & !1
                            }
                        }
                    };
                    assert_eq!(a, expected_a, "A mux {muxa} m2sel {m2sel}");
                    assert_eq!(b, expected_b, "B mux {muxb} m2sel {m2sel}");
                }
            }
        }
    }

    #[test]
    fn acsbu_carry_forms_keep_the_m2sel_multiplier_selection() {
        // ACSBU model (provisional): the carry is the B operand at bit 16 and
        // gates MULT1 only in the non-product multiplier mode. With M2SEL set
        // the multiplier product is selected regardless of the carry.
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 3); // MULT1
        dsp.dmem_write(0x11, 5); // MULT2
        dsp.flags.carry = false;
        run_alu(&mut dsp, 3, 3, 0, 1, 0, &[nrof(0x10), nrof(0x11)]);
        assert_eq!(dsp.accumulator, 30, "product without carry-in");
        dsp.flags.carry = true;
        run_alu(&mut dsp, 3, 3, 0, 1, 0, &[nrof(0x10), nrof(0x11)]);
        assert_eq!(dsp.accumulator, 30 + (1 << 16), "product plus carry-in");
    }

    #[test]
    fn unmodelled_operand_formats_are_counted_not_silently_zero() {
        let mut dsp = Dsp::new();
        // Register-file formats need REGCONV/RMAP, which are not modelled.
        for tag_type in [0u16, 1, 2, 3, 5] {
            let before = dsp.stats.unsupported;
            let (value, writeback) = dsp.operand(tag_type << 13);
            assert_eq!((value, writeback), (0, None), "type {tag_type}");
            assert_eq!(
                dsp.stats.unsupported,
                before + 1,
                "type {tag_type} must be counted"
            );
        }
        // NROF and immediate formats still decode without an unsupported count.
        let before = dsp.stats.unsupported;
        assert_eq!(dsp.operand(4 << 13 | 0x10), (0, None));
        assert_eq!(dsp.operand(6 << 13 | 5), (5, None));
        assert_eq!(dsp.stats.unsupported, before);
    }

    #[test]
    fn every_alu_code_is_implemented_without_unsupported_accounting() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        for alu in 0..16u16 {
            let before = dsp.stats.unsupported;
            run_alu(&mut dsp, alu, 0, 0, 0, 0, &[]);
            assert_eq!(dsp.stats.unsupported, before, "ALU code {alu}");
            assert_eq!(dsp.stats.alu_instructions, u64::from(alu) + 1);
        }
    }

    #[test]
    fn alu_program_sets_flags_and_truncates_writeback_to_16_bits() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 0x7FFF);
        dsp.dmem_write(0x11, 0x0001);
        // ADD ALU1 + ALU2, write the shifted result back to 0x10.
        run_alu(&mut dsp, 2, 1, 2, 0, 0, &[nrof(0x10) | 0x800, nrof(0x11)]);
        assert_eq!(
            dsp.accumulator, 0x8000_0000u32 as i32,
            "the accumulator keeps all 32 result bits"
        );
        assert!(
            dsp.flags.negative && dsp.flags.overflow && !dsp.flags.carry && !dsp.flags.zero,
            "pos + pos -> negative sets overflow, not carry: {:?}",
            dsp.flags
        );
        assert_eq!(
            dsp.dmem_read(0x10),
            0x8000,
            "writeback stores only the high 16 bits"
        );

        dsp.dmem_write(0x12, 0x8000);
        dsp.dmem_write(0x13, 0x0001);
        // SUB ALU1 - ALU2.
        run_alu(&mut dsp, 4, 1, 2, 0, 0, &[nrof(0x12), nrof(0x13)]);
        assert_eq!(dsp.accumulator, 0x7FFF_0000);
        assert!(
            dsp.flags.carry && dsp.flags.overflow && !dsp.flags.negative && !dsp.flags.zero,
            "no borrow, but signed overflow: {:?}",
            dsp.flags
        );
    }

    #[test]
    fn nrof_operand_is_10_bit_with_indirect_reads_and_pointer_writeback() {
        let mut dsp = Dsp::new();
        dsp.dmem_write(0x10, 0x20);
        dsp.dmem_write(0x20, 0x1234);
        assert_eq!(
            dsp.operand((4 << 13) | 0x800 | 0x400 | 0x10),
            (0x1234, Some(0x10)),
            "DI reads through the pointer; writeback targets the pointer"
        );

        // The NROF address field is 10 bits, so tag address 0x7E0 decodes as
        // 0x3E0 with DI set (bit 10 is DI, not an address bit): it reads
        // dmem[0x3E0] = 0x55 and then dmem[0x55], never dmem[0x7E0].
        dsp.dmem_write(0x3E0, 0x0055);
        dsp.dmem_write(0x0055, 0x0099);
        dsp.dmem_write(0x7E0, 0x0066);
        assert_eq!(dsp.operand(4 << 13 | 0x7E0), (0x0099, None));
        assert_eq!(dsp.dmem_read(0x3E0), 0x0055);
        assert_eq!(dsp.dmem_read(0x7E0), 0x0066);

        // Both backing arrays wrap at their documented widths.
        dsp.dmem_write(0x801, 0x0077);
        assert_eq!(dsp.dmem_read(0x001), 0x0077, "11-bit data memory");
        dsp.imem_write(0x401, 0x0099);
        assert_eq!(dsp.imem_read(0x001), 0x0099, "10-bit instruction memory");
    }

    #[test]
    fn control_move_honours_the_indirect_destination() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x20, 0x30);
        dsp.dmem_write(0, 0x8000 | (32 << 7) | 0x400 | 0x20);
        dsp.dmem_write(1, imm(0x0234));
        dsp.execute_one();
        assert_eq!(dsp.dmem_read(0x30), 0x0234);
        assert_eq!(
            dsp.dmem_read(0x20),
            0x30,
            "the pointer itself is not overwritten"
        );

        // Without DI the address field is the destination.
        dsp.dmem_write(2, 0x8000 | (32 << 7) | 0x20);
        dsp.dmem_write(3, imm(0x0456));
        dsp.pc = 2;
        dsp.execute_one();
        assert_eq!(dsp.dmem_read(0x20), 0x0456);
    }

    #[test]
    fn semaphore_handshake_carries_status_and_data_between_arm_and_dsp() {
        let mut dsp = Dsp::new();
        assert_eq!(dsp.arm_semaphore_read(), 0);

        dsp.arm_semaphore_write(0x1234_ABCD);
        assert_eq!(
            dsp.dsp_semaphore, 0xABCD,
            "the ARM write publishes data to the DSP"
        );
        assert_eq!(
            dsp.arm_semaphore_read(),
            0x0008_ABCD,
            "status 0x8 is the high half of the ARM read"
        );
        assert_eq!(dsp.dsp_read(REG_DSP_SEMAPHORE_STATUS), 0x0008);
        assert_eq!(dsp.dsp_read(REG_DSP_SEMAPHORE_DATA), 0xABCD);

        dsp.dsp_write(REG_DSP_SEMAPHORE_STATUS, 0);
        assert_eq!(
            dsp.dsp_read(REG_DSP_SEMAPHORE_STATUS),
            0x0009,
            "the DSP acknowledge sets status bit 0"
        );

        dsp.dsp_write(REG_DSP_SEMAPHORE_DATA, 0x5678);
        assert_eq!(dsp.dsp_read(REG_DSP_SEMAPHORE_DATA), 0x5678);
        assert_eq!(
            dsp.arm_semaphore_read(),
            0x0004_5678,
            "a DSP data write publishes status 0x4"
        );
    }

    #[test]
    fn start_stop_clears_the_accumulator_only_on_a_stopped_to_running_edge() {
        let mut dsp = Dsp::new();
        assert!(!dsp.running);
        dsp.accumulator = 0x1234_0000;
        dsp.set_running(false);
        assert_eq!(
            dsp.accumulator, 0x1234_0000,
            "a stop does not touch the accumulator"
        );
        dsp.set_running(true);
        assert!(dsp.running);
        assert_eq!(dsp.accumulator, 0, "start clears the accumulator");
        dsp.accumulator = 7;
        dsp.set_running(true);
        assert_eq!(dsp.accumulator, 7, "already running keeps it");
        dsp.set_running(false);
        assert!(!dsp.running);
    }

    #[test]
    fn stopped_dsp_emits_silent_samples_at_the_same_cadence() {
        let mut dsp = Dsp::new();
        dsp.tick(284 * 4);
        let mut out = Vec::new();
        dsp.drain_samples(&mut out, 16);
        assert_eq!(out, vec![0; 8], "four stereo frames of silence");
        assert_eq!(dsp.stats.samples, 4);
        assert_eq!(dsp.stats.instructions, 0, "no program is fabricated");
    }

    #[test]
    fn the_sample_phase_does_not_drift_when_ticked_in_small_steps() {
        let mut dsp = Dsp::new();
        for _ in 0..1000 {
            dsp.tick(TICK_CLOCK_HZ / 1000);
        }
        assert_eq!(
            dsp.stats.samples, SAMPLE_RATE as u64,
            "exact rational period: no truncation drift over a second"
        );
    }

    #[test]
    fn looping_program_produces_non_silent_stereo_pcm_that_changes_over_time() {
        let mut dsp = Dsp::new();
        dsp.running = true;
        dsp.dmem_write(0x10, 0); // left counter
        dsp.dmem_write(0x11, 0x0100); // fixed right value

        let move_left = 0x8000 | (32 << 7) | REG_DAC_LEFT;
        let move_right = 0x8000 | (32 << 7) | REG_DAC_RIGHT;
        let add_alu1_alu2 = (2 << 4) | (2 << 8) | (1 << 10); // ADD ALU1 + ALU2
        let jump0 = 0x8000 | (8 << 7);
        let program = [
            move_left,
            nrof(0x10),
            move_right,
            nrof(0x11),
            add_alu1_alu2,
            nrof(0x10) | 0x800, // ALU1 = counter, write result back
            imm(1),             // ALU2 = 1 << 16
            jump0,
        ];
        for (i, &tag) in program.iter().enumerate() {
            dsp.dmem_write(i as u16, tag);
        }

        // Eight sample periods: 64 tags each is exactly eight passes of the
        // eight-tag loop, so the counter advances by eight per sample.
        dsp.tick(284 * 8);
        let mut out = Vec::new();
        dsp.drain_samples(&mut out, 64);
        assert_eq!(out.len(), 16, "eight stereo frames");
        let left: Vec<i16> = out.iter().step_by(2).copied().collect();
        let right: Vec<i16> = out.iter().skip(1).step_by(2).copied().collect();
        assert!(
            left.iter().all(|&s| s != 0),
            "left channel is not silent: {left:?}"
        );
        assert!(
            left.windows(2).all(|w| w[1] > w[0]),
            "left channel changes over time: {left:?}"
        );
        assert_eq!(right, vec![0x0100; 8], "right channel holds its DAC write");
    }
}
