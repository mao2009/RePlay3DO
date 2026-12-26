//! The 3DO machine: CPU, bus, peripherals, media and execution control.

use std::path::{Path, PathBuf};

use replay3do_cpu::{Arm60, StepResult};
use replay3do_media::{DiscToc, MediaManager, ResetAction, SwapPolicy, SwapReport};
use serde::Serialize;

use crate::bios::BiosImage;
use crate::bus::{DeviceBus, ResetKind, DRAM_SIZE, RAM_SIZE};
use crate::debugger::{memory_map, BreakCondition, Debugger, MemoryRegion, WatchAccess};
use crate::nvram::Nvram;
use crate::savestate::{read_state, write_state, SaveState, StateError};
use replay3do_trace::{AifHeader, TraceEvent, TraceFilter};

/// ARM60 clock in the NTSC 3DO (25 MHz master / 2).
pub const ARM_CLOCK_HZ: u64 = 12_500_000;
/// NTSC field rate.
pub const FRAME_RATE_HZ: u64 = 60;
/// Approximate ARM cycles per field.
pub const CYCLES_PER_FRAME: u64 = ARM_CLOCK_HZ / FRAME_RATE_HZ;
/// Safety limit for a single frame.
pub const MAX_INSTRUCTIONS_PER_FRAME: u64 = 4_000_000;
/// Maximum number of retained log lines.
pub const MAX_LOG_LINES: usize = 2000;

#[derive(Debug, thiserror::Error)]
pub enum MachineError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("media error: {0}")]
    Media(#[from] replay3do_media::MediaError),
    #[error("save state error: {0}")]
    State(#[from] StateError),
    #[error("no disc inserted")]
    NoDisc,
    #[error("debug mode is required for: {0}")]
    DebugRequired(&'static str),
    #[error("invalid argument: {0}")]
    Invalid(String),
}

/// Machine configuration.
#[derive(Debug, Clone, Default)]
pub struct MachineConfig {
    pub bios_path: Option<PathBuf>,
    pub disc_path: Option<PathBuf>,
    pub nvram_path: Option<PathBuf>,
    pub swap_policy: SwapPolicy,
    pub audio_enabled: bool,
    pub debug: bool,
    /// Confine paths referenced inside media files (MCP sandbox).
    pub allowed_root: Option<PathBuf>,
}

/// Result of running one frame.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct FrameResult {
    pub frame: u64,
    pub cycles: u64,
    pub instructions: u64,
    /// A debugger stop interrupted the frame; it resumes later.
    pub paused: bool,
    /// The CPU halted; no further guest time can advance.
    pub halted: bool,
}

/// Register snapshot for debuggers and MCP clients.
#[derive(Debug, Clone, Serialize)]
pub struct RegisterSnapshot {
    pub r: [u32; 16],
    pub pc: u32,
    pub cpsr: u32,
    pub spsr: u32,
    pub mode: String,
    pub irq_line: bool,
    pub fiq_line: bool,
    pub cycles: u64,
}

/// NVRAM information.
#[derive(Debug, Clone, Serialize)]
pub struct NvramInfo {
    pub path: Option<PathBuf>,
    pub size: usize,
    pub dirty: bool,
    pub crc32: u32,
}

/// Performance counters.
#[derive(Debug, Clone, Serialize)]
pub struct Performance {
    pub frames: u64,
    pub cpu_cycles: u64,
    pub cpu_instructions: u64,
    /// Instructions that raised the undefined exception (an unimplemented
    /// encoding is a bug or an unsupported feature, never silent success).
    pub cpu_undefined: u64,
    /// Coprocessor instructions (the ARM60 has no coprocessors).
    pub cpu_coprocessor: u64,
    /// Exception deliveries since reset (SWI/IRQ/FIQ diagnostics).
    pub cpu_swi: u64,
    pub cpu_irq: u64,
    pub cpu_fiq: u64,
    pub arm_clock_hz: u64,
    pub cycles_per_frame: u64,
    pub dsp_instructions: u64,
    pub dsp_unsupported: u64,
    pub audio_samples: u64,
    pub cel_pixels: u64,
    pub unmapped_reads: u64,
    pub unmapped_writes: u64,
    pub cdrom_commands: u64,
    pub cdrom_sectors: u64,
    pub cdrom_last_command: u8,
    pub cdrom_unsupported: u64,
    pub xbus_dmas: u64,
    pub xbus_dma_underruns: u64,
}

/// The emulated 3DO.
pub struct Machine {
    pub cpu: Arm60,
    pub bus: DeviceBus,
    pub config: MachineConfig,
    pub frames: u64,
    pub paused: bool,
    pub running: bool,
    pub audio: Vec<i16>,
    pub logs: Vec<String>,
    pub bios: BiosImage,
    /// Bounded PC trace, used to find the first divergence.
    /// (pc, sp, lr) trace; a ring buffer once the limit is reached.
    pub pc_trace: std::collections::VecDeque<(u32, u32, u32)>,
    pub pc_trace_limit: usize,
    /// Every distinct PC executed (bounded by the address space).
    pub pc_set: std::collections::BTreeSet<u32>,
    pub pc_set_enabled: bool,
    /// Structured tracing, breakpoints and watchpoints (observation only).
    pub debugger: Debugger,
    last_frame_cycles: u64,
    /// Partial frame in progress: (frame start cycle, frame target cycle,
    /// instructions executed in the frame). The target is always
    /// `start + CYCLES_PER_FRAME`. Every execution API services this clock, so
    /// frame completion events are never skipped; a debugger stop keeps the
    /// progress. It is saved in save state v5.
    frame_progress: Option<(u64, u64, u64)>,
}

impl Machine {
    pub fn new(config: MachineConfig) -> Result<Self, MachineError> {
        let bios = match config.bios_path.as_ref() {
            Some(p) => BiosImage::load(p)?,
            None => BiosImage::absent(),
        };
        let nvram = match config.nvram_path.as_ref() {
            Some(p) => Nvram::load(p)?,
            None => Nvram::new(),
        };
        let mut media = MediaManager::new(config.swap_policy);
        media.set_allowed_root(config.allowed_root.clone());
        if let Some(disc) = config.disc_path.as_ref() {
            media.open(disc)?;
        }
        let bus = DeviceBus::new(bios.clone(), media, nvram);
        let mut machine = Self {
            cpu: Arm60::new(),
            bus,
            config,
            frames: 0,
            paused: false,
            running: true,
            audio: Vec::new(),
            logs: Vec::new(),
            bios,
            pc_trace: std::collections::VecDeque::new(),
            pc_trace_limit: 0,
            pc_set: std::collections::BTreeSet::new(),
            pc_set_enabled: false,
            debugger: Debugger::new(),
            last_frame_cycles: 0,
            frame_progress: None,
        };
        // A small CPU event log lets the debugger see exceptions and mode
        // changes even when structured tracing is off (it is drained every
        // step). Standalone CPU users keep it disabled by default.
        machine.cpu.enable_event_log(64);
        machine.log(format!("RePlay3DO {}", env!("CARGO_PKG_VERSION")));
        machine.log(machine.bios.describe());
        if machine.bus.media.has_disc() {
            machine.log(format!(
                "disc inserted: {}",
                machine.bus.media.current_label().unwrap_or_default()
            ));
        } else {
            machine.log("no disc inserted".to_string());
        }
        Ok(machine)
    }

    /// Record up to `limit` upcoming program counters.
    pub fn enable_pc_trace(&mut self, limit: usize) {
        self.pc_trace.clear();
        self.pc_trace_limit = limit;
    }

    /// Record up to `limit` MMIO accesses.
    pub fn enable_mmio_trace(&mut self, limit: usize) {
        self.bus.enable_mmio_trace(limit);
    }

    /// Record the set of distinct program counters from now on.
    pub fn enable_pc_set(&mut self) {
        self.pc_set.clear();
        self.pc_set_enabled = true;
    }

    // ---- debugger ------------------------------------------------------

    /// Start bounded structured event tracing.
    ///
    /// The per-step bus log is sized for one instruction's accesses; the
    /// event ring itself is bounded by `limit` (see [`crate::debugger`]).
    pub fn start_event_trace(&mut self, limit: usize, filter: TraceFilter) {
        self.debugger.start_event_trace(limit, filter);
        self.debugger.set_auto_module_detect(true);
        self.bus.enable_step_events(4096);
        // Device-level CD events are the semantic source; the raw MMIO
        // events remain available separately.
        self.bus.cdrom.enable_events(4096);
    }

    /// Start structured tracing with the default filter.
    pub fn enable_event_trace(&mut self, limit: usize) {
        self.start_event_trace(limit, TraceFilter::default());
    }

    pub fn stop_event_trace(&mut self) {
        self.debugger.stop_event_trace();
        self.bus.enable_step_events(0);
        self.bus.cdrom.enable_events(0);
    }

    pub fn start_instruction_trace(&mut self, limit: usize) {
        self.debugger.start_instruction_trace(limit);
    }

    pub fn stop_instruction_trace(&mut self) {
        self.debugger.stop_instruction_trace();
    }

    /// Canonical text of the retained instruction trace (one line each).
    pub fn instruction_trace_text(&self) -> String {
        let mut text = String::new();
        for record in &self.debugger.instruction_trace {
            text.push_str(&record.to_canonical());
            text.push('\n');
        }
        text
    }

    /// Rich JSONL for every retained structured event.
    pub fn trace_jsonl(&self) -> String {
        let mut text = String::new();
        for event in self.debugger.trace.iter() {
            text.push_str(&event.to_json());
            text.push('\n');
        }
        text
    }

    pub fn trace_counts(&self) -> std::collections::BTreeMap<String, u64> {
        self.debugger.trace.counts()
    }

    pub fn query_events(
        &self,
        filter: &TraceFilter,
        limit: usize,
        after_sequence: Option<u64>,
    ) -> Vec<&TraceEvent> {
        self.debugger.query_events(filter, limit, after_sequence)
    }

    pub fn set_breakpoint(
        &mut self,
        address: u32,
        condition: Option<BreakCondition>,
    ) -> Option<usize> {
        self.debugger.add_breakpoint(address, condition)
    }

    pub fn clear_breakpoints(&mut self) {
        self.debugger.clear_breakpoints();
    }

    pub fn set_watchpoint(
        &mut self,
        address: u32,
        end_address: u32,
        access: WatchAccess,
        value: Option<u32>,
    ) -> Option<usize> {
        self.debugger
            .add_watchpoint(address, end_address, access, value)
    }

    pub fn clear_watchpoints(&mut self) {
        self.debugger.clear_watchpoints();
    }

    /// Record (without stopping) every write in an address range.
    pub fn add_write_trace(&mut self, start: u32, end: u32) -> Option<usize> {
        self.debugger.add_write_watch(start, end)
    }

    pub fn add_value_watch(&mut self, value: u32, registers: bool, memory: bool) -> Option<usize> {
        self.debugger.add_value_watch(value, registers, memory)
    }

    /// Value watch restricted to selected registers (bit 0 = r0).
    pub fn add_value_watch_masked(
        &mut self,
        value: u32,
        registers: bool,
        memory: bool,
        register_mask: u32,
    ) -> Option<usize> {
        self.debugger
            .add_value_watch_masked(value, registers, memory, register_mask)
    }

    /// Run exactly `count` instructions, stopping on the last one even if a
    /// breakpoint is at the current PC.
    pub fn debugger_step(&mut self, count: u64) {
        self.debugger.set_steps_at(count, self.cpu.pc());
        self.resume();
    }

    pub fn stop_reason(&self) -> Option<&crate::debugger::StopReason> {
        self.debugger.stop_reason.as_ref()
    }

    pub fn clear_stop(&mut self) {
        self.debugger.clear_stop();
    }

    /// Register a module region for entry detection.
    pub fn add_module(&mut self, base: u32, size: u32, entry: u32, name: Option<String>) {
        self.debugger
            .add_module(base, size, entry, name, "registered");
    }

    /// Scan DRAM for AIF headers and register the modules found.
    ///
    /// This reads RAM directly (no device access) and is meant to be called at
    /// a stop point, not every frame.
    pub fn scan_modules(&mut self) -> usize {
        let ram = &self.bus.ram[..DRAM_SIZE];
        let mut found = Vec::new();
        let mut base = 0usize;
        while base + 0x100 <= ram.len() {
            let magic = u32::from_be_bytes(ram[base + 0x10..base + 0x14].try_into().unwrap());
            if magic == replay3do_trace::AIF_MAGIC {
                if let Some(header) = AifHeader::parse(base as u32, &ram[base..base + 0x100]) {
                    if header.image_size > 0
                        && (base as u32).saturating_add(header.image_size) <= RAM_SIZE as u32
                    {
                        found.push(header);
                    }
                }
            }
            base += 4;
        }
        let count = found.len();
        for header in found {
            self.debugger.add_module(
                header.base,
                header.image_size,
                header.entry,
                header.name,
                "aif_scan",
            );
        }
        count
    }

    /// Disassemble guest memory without changing device state.
    pub fn disassemble(
        &mut self,
        address: u32,
        count: usize,
    ) -> Result<Vec<String>, crate::debugger::DebuggerError> {
        self.debugger.disassemble(&mut self.bus, address, count)
    }

    /// Banked r13/r14/SPSR per mode plus the FIQ r8-r12 bank.
    pub fn banked_registers(&self) -> Vec<(String, u32)> {
        self.cpu.banked_registers()
    }

    pub fn memory_map(&self) -> Vec<MemoryRegion> {
        memory_map()
    }

    /// Update an instruction trace PC filter while running, without
    /// reallocating the ring.
    pub fn set_trace_filter(&mut self, filter: TraceFilter) {
        self.debugger.trace.set_filter(filter);
    }

    pub fn log(&mut self, message: String) {
        if self.logs.len() >= MAX_LOG_LINES {
            self.logs.remove(0);
        }
        self.logs.push(message);
    }

    pub fn bios_present(&self) -> bool {
        self.bios.present()
    }

    pub fn reset(&mut self) {
        self.reset_with_cause("explicit");
    }

    /// Reset and record why it happened (`explicit`, `clio`, `disc_swap`).
    pub fn reset_with_cause(&mut self, cause: &str) {
        self.frame_progress = None;
        self.record_event(replay3do_trace::EventKind::Reset {
            scope: "begin".to_string(),
            cause: cause.to_string(),
            synthetic: true,
        });
        self.cpu.reset();
        self.bus.reset();
        let media = self.bus.media.current_label();
        let bios_crc32 = self.bios.crc32;
        let frame = self.frames;
        self.debugger
            .on_reset(&self.cpu, frame, bios_crc32, &media, cause);
        // Every reset is the same synchronous path in this model; the scopes
        // make the affected units explicit for trace consumers.
        for scope in ["machine", "cpu", "cd", "xbus", "complete"] {
            self.record_event(replay3do_trace::EventKind::Reset {
                scope: scope.to_string(),
                cause: cause.to_string(),
                synthetic: true,
            });
        }
        self.log(format!("machine reset ({cause})"));
    }

    /// Record an out-of-band event (no instruction executed).
    fn record_event(&mut self, kind: replay3do_trace::EventKind) {
        let media = self.bus.media.current_label();
        let pc = self.cpu.pc();
        self.debugger
            .emit(kind, &self.cpu, self.frames, self.bios.crc32, &media, pc);
    }

    pub fn insert_disc(&mut self, path: impl AsRef<Path>) -> Result<SwapReport, MachineError> {
        let report = self.bus.media.insert_path(path)?;
        let reset = report.reset_action() == ResetAction::Reset && !report.same_disc;
        if reset {
            self.reset_with_cause("disc_swap");
        }
        self.bus.cdrom.notify_disc_change(true);
        self.record_event(replay3do_trace::EventKind::Disc {
            action: if report.same_disc { "reinsert" } else { "swap" }.to_string(),
            from: report.from.clone(),
            to: report.to.clone(),
            same_disc: report.same_disc,
            reset,
        });
        self.log(format!(
            "disc insert: {} -> {} (policy {}, reset {:?})",
            report.from.clone().unwrap_or_else(|| "none".into()),
            report.to.clone().unwrap_or_else(|| "none".into()),
            self.bus.media.policy().as_str(),
            report.reset_action()
        ));
        Ok(report)
    }

    pub fn insert_disc_index(&mut self, index: usize) -> Result<SwapReport, MachineError> {
        let report = self.bus.media.insert_index(index)?;
        let reset = report.reset_action() == ResetAction::Reset && !report.same_disc;
        if reset {
            self.reset_with_cause("disc_swap");
        }
        self.bus.cdrom.notify_disc_change(true);
        self.record_event(replay3do_trace::EventKind::Disc {
            action: if report.same_disc { "reinsert" } else { "swap" }.to_string(),
            from: report.from.clone(),
            to: report.to.clone(),
            same_disc: report.same_disc,
            reset,
        });
        Ok(report)
    }

    pub fn eject_disc(&mut self) -> SwapReport {
        let report = self.bus.media.eject();
        self.bus.cdrom.notify_disc_change(false);
        self.record_event(replay3do_trace::EventKind::Disc {
            action: "eject".to_string(),
            from: report.from.clone(),
            to: report.to.clone(),
            same_disc: false,
            reset: false,
        });
        report
    }

    pub fn set_swap_policy(&mut self, policy: SwapPolicy) {
        self.bus.media.set_policy(policy);
        self.config.swap_policy = policy;
    }

    pub fn swap_policy(&self) -> SwapPolicy {
        self.bus.media.policy()
    }

    pub fn disc_count(&self) -> usize {
        self.bus.media.disc_count()
    }

    pub fn current_disc(&self) -> Option<String> {
        self.bus.media.current_label()
    }

    pub fn toc(&self) -> Option<DiscToc> {
        self.bus.media.toc()
    }

    /// Execute one instruction with the debugger hooks.
    ///
    /// Returns `None` when a breakpoint/watchpoint stopped the machine before
    /// the instruction ran. The caller decides whether to end the frame.
    fn step_hooked(&mut self, media: &Option<String>) -> Option<StepResult> {
        let pc_before = self.cpu.pc();
        // Trace addresses use the physical ROM address while the boot overlay
        // maps the BIOS at 0, so traces line up with reference emulators that
        // report the ROM view. Breakpoints and memory access still use the
        // logical address the CPU sees.
        let trace_pc = if self.bus.rom_overlay && pc_before < crate::bus::ROM_BASE {
            pc_before + crate::bus::ROM_BASE
        } else {
            pc_before
        };
        let cpsr_before = self.cpu.cpsr;
        let registers_before = if self.debugger.instruction_trace_enabled {
            self.cpu.r
        } else {
            [0u32; 16]
        };
        if self.debugger.event_trace_enabled() {
            self.bus.clear_step_events();
        }
        self.debugger.before_step(
            &self.cpu,
            &mut self.bus,
            self.frames,
            self.bios.crc32,
            media,
        );
        if self.debugger.stop_requested() {
            self.paused = true;
            return None;
        }
        let result = self.cpu.step(&mut self.bus);
        let insn = self.cpu.last_insn;
        let insn_valid = self.cpu.last_insn_valid;
        self.debugger.after_step(
            &mut self.cpu,
            &mut self.bus,
            self.frames,
            self.bios.crc32,
            media,
            trace_pc,
            cpsr_before,
            registers_before,
            insn,
            insn_valid,
        );
        // Frame completion is part of executing the instruction: service it
        // even when a breakpoint stops us right after.
        self.service_frame_boundary();
        if self.debugger.stop_requested() {
            self.paused = true;
        }
        Some(result)
    }

    /// Advance the frame clock after an executed instruction.
    ///
    /// Every API (`run_frame`, `run_cycles`, `step_instruction`, debugger step,
    /// libretro) goes through `step_hooked`, so `end_frame` runs exactly once
    /// per `CYCLES_PER_FRAME` of guest time regardless of how execution was
    /// driven. A single instruction can overshoot the target but cannot span
    /// more than one frame.
    fn service_frame_boundary(&mut self) {
        loop {
            let (start, target, instructions) = match self.frame_progress {
                Some(progress) => progress,
                None => {
                    let start = self.cpu.cycles;
                    (start, start.saturating_add(CYCLES_PER_FRAME), 0)
                }
            };
            if self.cpu.cycles < target {
                self.frame_progress = Some((start, target, instructions));
                return;
            }
            self.end_frame();
            let start = target;
            self.frame_progress = Some((start, start.saturating_add(CYCLES_PER_FRAME), 0));
        }
    }

    pub fn run_frame(&mut self) -> Result<FrameResult, MachineError> {
        if self.paused || !self.running {
            return Ok(FrameResult {
                frame: self.frames,
                paused: true,
                ..Default::default()
            });
        }
        let start_frames = self.frames;
        let start_cycles = self.cpu.cycles;
        let mut executed = 0u64;
        let media = if self.debugger.event_trace_enabled() {
            self.current_disc()
        } else {
            None
        };
        let mut stopped = false;
        let mut halted = false;
        while self.frames == start_frames {
            if let Some(kind) = self.bus.reset_request.take() {
                self.log(format!("reset requested by CLIO ({kind:?})"));
                self.reset_with_cause("clio");
            }
            if self.pc_set_enabled {
                self.pc_set.insert(self.cpu.pc());
            }
            if self.pc_trace_limit > 0 {
                self.pc_trace
                    .push_back((self.cpu.pc(), self.cpu.r[13], self.cpu.r[14]));
                while self.pc_trace.len() > self.pc_trace_limit {
                    self.pc_trace.pop_front();
                }
            }
            self.bus.current_pc = self.cpu.pc();
            self.update_interrupt_lines();
            match self.step_hooked(&media) {
                None => {
                    stopped = true;
                    break;
                }
                Some(StepResult::Halted) => {
                    halted = true;
                    break;
                }
                Some(StepResult::Executed) => executed += 1,
            }
            if self.debugger.stop_requested() {
                stopped = true;
                break;
            }
            if executed >= MAX_INSTRUCTIONS_PER_FRAME {
                self.log("frame instruction limit reached".to_string());
                break;
            }
        }
        let cycles = self.cpu.cycles.saturating_sub(start_cycles);
        self.last_frame_cycles = cycles;
        Ok(FrameResult {
            frame: self.frames,
            cycles,
            instructions: executed,
            paused: stopped,
            halted,
        })
    }

    /// Deliver peripheral interrupts to the CLIO controller and the CPU.
    ///
    /// The CD-ROM device exposes an edge flag; CLIO latches it in INT0 bit 2
    /// until the guest acknowledges it through the 0x44 clear register.
    fn update_interrupt_lines(&mut self) {
        if self.bus.cdrom.take_interrupt() {
            self.bus.clio.raise_cdrom_interrupt();
        }
        self.cpu.irq_line = self.bus.clio.irq_line();
        self.cpu.fiq_line = self.bus.clio.fiq_line();
    }

    fn end_frame(&mut self) {
        {
            let DeviceBus { madam, ram, .. } = &mut self.bus;
            madam.render_frame(&ram[..RAM_SIZE]);
        }
        // Refill the player-bus FIFO for the next frame from the latest pad
        // state (the reference rebuilds the pbus packet on every frame poll).
        self.bus.input.refresh_pbus();
        self.frames += 1;
        if self.config.audio_enabled {
            let mut samples = Vec::new();
            self.bus.clio.dsp.drain_samples(&mut samples, 8192);
            self.audio.extend(samples);
            let max = replay3do_dsp::SAMPLE_RATE as usize * 2;
            if self.audio.len() > max {
                let excess = self.audio.len() - max;
                self.audio.drain(..excess);
            }
        }
    }

    pub fn run_frames(&mut self, count: u64) -> Result<FrameResult, MachineError> {
        let mut last = FrameResult::default();
        for _ in 0..count {
            last = self.run_frame()?;
        }
        Ok(last)
    }

    /// Execute at most `cycles` additional CPU cycles.
    ///
    /// Contract: every execution API drives the same frame clock, so
    /// `end_frame` runs exactly once per `CYCLES_PER_FRAME` of guest time and
    /// frame events are never skipped when `run_cycles` crosses a boundary.
    /// Mixing APIs is allowed and never counts a frame twice.
    pub fn run_cycles(&mut self, cycles: u64) -> u64 {
        let target = self.cpu.cycles + cycles;
        let mut executed = 0;
        let media = if self.debugger.event_trace_enabled() {
            self.current_disc()
        } else {
            None
        };
        while self.cpu.cycles < target {
            if let Some(_kind) = self.bus.reset_request.take() {
                self.reset();
                break;
            }
            if self.pc_set_enabled {
                self.pc_set.insert(self.cpu.pc());
            }
            if self.pc_trace_limit > 0 {
                self.pc_trace
                    .push_back((self.cpu.pc(), self.cpu.r[13], self.cpu.r[14]));
                while self.pc_trace.len() > self.pc_trace_limit {
                    self.pc_trace.pop_front();
                }
            }
            self.bus.current_pc = self.cpu.pc();
            self.update_interrupt_lines();
            match self.step_hooked(&media) {
                None | Some(StepResult::Halted) => break,
                Some(StepResult::Executed) => executed += 1,
            }
            if self.debugger.stop_requested() {
                break;
            }
        }
        executed
    }

    pub fn step_instruction(&mut self) -> u64 {
        self.bus.current_pc = self.cpu.pc();
        self.update_interrupt_lines();
        let media = if self.debugger.event_trace_enabled() {
            self.current_disc()
        } else {
            None
        };
        match self.step_hooked(&media) {
            Some(StepResult::Executed) => 1,
            _ => 0,
        }
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
        self.running = true;
    }

    pub fn stop(&mut self) {
        self.running = false;
    }

    pub fn start(&mut self) {
        self.running = true;
        self.paused = false;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn registers(&self) -> RegisterSnapshot {
        RegisterSnapshot {
            r: self.cpu.r,
            pc: self.cpu.pc(),
            cpsr: self.cpu.cpsr,
            spsr: self.cpu.spsr,
            mode: self.cpu.mode.name().to_string(),
            irq_line: self.cpu.irq_line,
            fiq_line: self.cpu.fiq_line,
            cycles: self.cpu.cycles,
        }
    }

    /// Read memory bytes. Reads are non-destructive and allowed outside debug
    /// mode, but MCP servers restrict the address range separately.
    pub fn read_memory(&mut self, address: u32, length: usize) -> Vec<u8> {
        // Side-effect free: MMIO FIFOs are not consumed by a debug read.
        (0..length)
            .map(|i| self.bus.peek8(address.wrapping_add(i as u32)))
            .collect()
    }

    /// Write memory bytes. Only allowed in debug mode.
    pub fn write_memory(&mut self, address: u32, data: &[u8]) -> Result<(), MachineError> {
        if !self.config.debug {
            return Err(MachineError::DebugRequired("memory write"));
        }
        use replay3do_cpu::Bus;
        for (i, b) in data.iter().enumerate() {
            self.bus.write8(address.wrapping_add(i as u32), *b as u32);
        }
        Ok(())
    }

    pub fn nvram_info(&self) -> NvramInfo {
        NvramInfo {
            path: self.bus.nvram.path.clone(),
            size: self.bus.nvram.data.len(),
            dirty: self.bus.nvram.dirty,
            crc32: crc32fast::hash(&self.bus.nvram.data),
        }
    }

    pub fn save_nvram(&mut self, path: impl AsRef<Path>) -> Result<(), MachineError> {
        let result = self.bus.nvram.save(path);
        self.record_nvram_persistence(if result.is_ok() {
            "flush_ok"
        } else {
            "flush_error"
        });
        result?;
        Ok(())
    }

    pub fn save_nvram_if_dirty(&mut self) -> Result<(), MachineError> {
        if !self.bus.nvram.dirty {
            return Ok(());
        }
        if self.bus.nvram.path.is_none() {
            self.record_nvram_persistence("flush_skipped");
            return Ok(());
        }
        let result = self.bus.nvram.save_if_dirty();
        self.record_nvram_persistence(if result.is_ok() {
            "flush_ok"
        } else {
            "flush_error"
        });
        result?;
        Ok(())
    }

    fn record_nvram_persistence(&mut self, op: &str) {
        // The checksum identifies the image without disclosing its contents.
        let hash = crc32fast::hash(&self.bus.nvram.data);
        self.record_event(replay3do_trace::EventKind::Nvram {
            op: op.to_string(),
            address: 0,
            value: hash,
        });
    }

    pub fn performance(&self) -> Performance {
        Performance {
            frames: self.frames,
            cpu_cycles: self.cpu.cycles,
            cpu_instructions: self.cpu.stats.instructions,
            cpu_undefined: self.cpu.stats.undefined,
            cpu_coprocessor: self.cpu.stats.coprocessor,
            cpu_swi: self.cpu.exceptions.swi,
            cpu_irq: self.cpu.exceptions.irq,
            cpu_fiq: self.cpu.exceptions.fiq,
            arm_clock_hz: ARM_CLOCK_HZ,
            cycles_per_frame: CYCLES_PER_FRAME,
            dsp_instructions: self.bus.clio.dsp.stats.instructions,
            dsp_unsupported: self.bus.clio.dsp.stats.unsupported,
            audio_samples: self.bus.clio.dsp.stats.samples,
            cel_pixels: self.bus.madam.stats.cel_pixels,
            unmapped_reads: self.bus.stats.unmapped_reads,
            unmapped_writes: self.bus.stats.unmapped_writes,
            cdrom_commands: self.bus.cdrom.stats.commands,
            cdrom_sectors: self.bus.cdrom.stats.sectors_read,
            cdrom_last_command: self.bus.cdrom.stats.last_command,
            cdrom_unsupported: self.bus.cdrom.stats.unsupported_commands,
            xbus_dmas: self.bus.stats.xbus_dmas,
            xbus_dma_underruns: self.bus.stats.xbus_dma_underruns,
        }
    }

    pub fn screenshot(&self) -> (&[u32], u32, u32) {
        (
            &self.bus.madam.framebuffer,
            replay3do_madam::MAX_WIDTH as u32,
            replay3do_madam::MAX_HEIGHT as u32,
        )
    }

    /// RGB24 PPM (P6) screenshot.
    pub fn write_ppm(&self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let (fb, w, h) = self.screenshot();
        let mut out = Vec::with_capacity(15 + (w * h * 3) as usize);
        out.extend_from_slice(format!("P6\n{w} {h}\n255\n").as_bytes());
        for px in fb.iter() {
            out.push((px >> 16) as u8);
            out.push((px >> 8) as u8);
            out.push(*px as u8);
        }
        std::fs::write(path, out)
    }

    /// 24-bit BMP screenshot (used by MCP image content).
    pub fn bmp_bytes(&self) -> Vec<u8> {
        let (fb, w, h) = self.screenshot();
        let row_bytes = (w * 3).div_ceil(4) * 4;
        let image_size = row_bytes * h;
        let file_size = 54 + image_size;
        let mut out = Vec::with_capacity(file_size as usize);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&file_size.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&(w as i32).to_le_bytes());
        out.extend_from_slice(&(h as i32).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&24u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&image_size.to_le_bytes());
        out.extend_from_slice(&2835i32.to_le_bytes());
        out.extend_from_slice(&2835i32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        for y in (0..h).rev() {
            let mut row = Vec::with_capacity(row_bytes as usize);
            for x in 0..w {
                let px = fb[(y * w + x) as usize];
                row.push(px as u8);
                row.push((px >> 8) as u8);
                row.push((px >> 16) as u8);
            }
            row.resize(row_bytes as usize, 0);
            out.extend_from_slice(&row);
        }
        out
    }

    pub fn state_bytes(&self) -> Vec<u8> {
        SaveState::from_bus(
            &self.bus,
            &self.cpu,
            self.frames,
            self.bios.crc32,
            self.frame_progress,
        )
        .encode()
    }

    pub fn save_state(&self, path: impl AsRef<Path>) -> Result<(), MachineError> {
        let state = SaveState::from_bus(
            &self.bus,
            &self.cpu,
            self.frames,
            self.bios.crc32,
            self.frame_progress,
        );
        write_state(path.as_ref(), &state)?;
        Ok(())
    }

    pub fn load_state(&mut self, path: impl AsRef<Path>) -> Result<(), MachineError> {
        let state = read_state(path.as_ref())?;
        self.apply_state(state)
    }

    pub fn load_state_bytes(&mut self, bytes: &[u8]) -> Result<(), MachineError> {
        let state = SaveState::decode(bytes)?;
        self.apply_state(state)
    }

    fn apply_state(&mut self, state: SaveState) -> Result<(), MachineError> {
        // Reopen media first: it is the only fallible step, so a failure
        // leaves the current machine untouched.
        let policy = SwapPolicy::parse(&state.swap_policy).unwrap_or(SwapPolicy::AutoReset);
        // `select_media` needs a live disc backend, so reopen the saved image
        // when a media selection must be restored even though the tray was
        // open at save time. The tray is ejected again below so the restored
        // manager keeps the saved state.
        let restore_selection = state.media_selection > 0;
        let mut media = MediaManager::from_paths(
            state.media_paths.clone(),
            state.media_index,
            state.media_ejected && !restore_selection,
            policy,
            self.bus.media.allowed_root().cloned(),
        )?;
        if restore_selection {
            // Restore the ZMD media selection before touching the machine so
            // a failure leaves the current state intact.
            media.select_media(state.media_selection)?;
            if state.media_ejected {
                media.eject();
            }
        }

        if state.rom_crc32 != self.bios.crc32 {
            self.log("warning: save state was created with a different BIOS".to_string());
        }
        self.cpu = state.cpu;
        self.bus.ram = state.ram;
        let nvram_path = self.bus.nvram.path.clone();
        let nvram_oversized = self.bus.nvram.source_oversized();
        self.bus.nvram = state.nvram;
        self.bus.nvram.path = nvram_path;
        // CR23-01: the oversized-source association is not carried in the
        // savestate wire format; preserve it alongside the path so a
        // same-path save after restore still protects bytes beyond 32 KiB.
        self.bus.nvram.set_source_oversized(nvram_oversized);
        self.bus.madam = state.madam;
        self.bus.clio = state.clio;
        self.bus.cdrom = state.cdrom;
        self.bus.cdrom.resync_after_restore();
        self.bus.reset_request = state.reset_request;
        self.bus.rom_overlay = state.rom_overlay;
        self.frames = state.frames;
        self.bus.input.ports[0].buttons = state.input_buttons[0];
        self.bus.input.ports[1].buttons = state.input_buttons[1];
        self.bus.input.ports[0].connected = state.input_connected[0];
        self.bus.input.ports[1].connected = state.input_connected[1];
        self.bus.input.selected = state.input_selected;
        // CR-R6-01: v9 states carry the exact unconsumed FIFO remainder
        // (a mid-frame save may sit between DMA8 transfers); migrated
        // v6/v7/v8 states have no remainder (`None`) and rebuild the
        // FIFO from the pad state, as before v9.
        match &state.pbus_fifo {
            Some(bytes) => {
                self.bus.input.pbus_fifo.clear();
                self.bus.input.pbus_fifo.extend(bytes.iter().copied());
            }
            None => self.bus.input.refresh_pbus(),
        }
        self.frame_progress = state.frame_progress;
        self.bus.media = media;
        let media_label = self.bus.media.current_label();
        let bios_crc32 = self.bios.crc32;
        let frame = self.frames;
        self.debugger.discard_swi_frames(
            "state restore",
            &self.cpu,
            frame,
            bios_crc32,
            &media_label,
        );
        self.debugger.clear_modules_with_reason(
            "state restore",
            &self.cpu,
            frame,
            bios_crc32,
            &media_label,
        );
        self.record_nvram_persistence("restore");
        self.log("save state loaded".to_string());
        Ok(())
    }

    pub fn last_frame_cycles(&self) -> u64 {
        self.last_frame_cycles
    }

    /// Whether a reset was requested by the emulated hardware.
    pub fn pending_reset(&self) -> Option<ResetKind> {
        self.bus.reset_request
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use replay3do_clio::{INT_CDROM, REG_INT0_CLEAR, REG_INT0_MASK, REG_INT0_PENDING};
    use replay3do_cpu::{Mode, FLAG_F, VECTOR_FIQ};

    fn machine() -> Machine {
        Machine::new(MachineConfig::default()).unwrap()
    }

    #[test]
    fn state_restore_discards_pending_swi_frames() {
        let mut m = machine();
        m.start_event_trace(64, replay3do_trace::TraceFilter::default());
        // A SWI frame is pending in the debugger when the state is restored.
        let swi = replay3do_cpu::CpuEventKind::Exception {
            exception: replay3do_cpu::ExceptionKind::Swi,
            vector: 0x08,
            from_mode: Mode::User,
            to_mode: Mode::Supervisor,
            lr: 0x104,
            spsr: 0x10,
            swi_number: Some(0x42),
        };
        m.debugger
            .handle_cpu_events(&[swi], &m.bus, &m.cpu, 0, 0, &None, 0x100);
        assert_eq!(m.debugger.swi_frames_open(), 1);
        let state = m.state_bytes();
        m.load_state_bytes(&state).unwrap();
        // The restored machine is a different execution: the frame can never
        // return and must be reported as discarded.
        assert_eq!(m.debugger.swi_frames_open(), 0);
        assert_eq!(m.debugger.swi_frames_discarded, 1);
    }

    #[test]
    fn ejected_state_still_restores_the_media_selection() {
        let dir = tempfile::tempdir().unwrap();
        let iso = dir.path().join("disc.iso");
        std::fs::write(&iso, vec![0u8; 2048 * 20]).unwrap();
        let mut m = Machine::new(MachineConfig {
            disc_path: Some(iso),
            ..MachineConfig::default()
        })
        .unwrap();
        m.eject_disc();
        // The ISO has one media object: restoring selection 1 must be
        // attempted even with the tray open and fail on the disc backend.
        // Before the fix the ejected branch skipped the selection and loaded.
        let mut state = SaveState::decode(&m.state_bytes()).unwrap();
        state.media_selection = 1;
        let before = m.state_bytes();
        assert!(matches!(
            m.load_state_bytes(&state.encode()),
            Err(MachineError::Media(_))
        ));
        // A failed restore must leave the machine untouched.
        assert_eq!(before, m.state_bytes());
    }

    #[test]
    fn multi_disc_state_restores_the_selected_disc() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("disc1.iso");
        let second = dir.path().join("disc2.iso");
        std::fs::write(&first, vec![0u8; 2048 * 20]).unwrap();
        std::fs::write(&second, vec![1u8; 2048 * 20]).unwrap();
        let mut m = Machine::new(MachineConfig {
            disc_path: Some(first.clone()),
            ..MachineConfig::default()
        })
        .unwrap();
        let mut state = SaveState::decode(&m.state_bytes()).unwrap();
        // The selection belongs to the disc at media_index, not to the
        // playlist length.
        state.media_paths = vec![first, second];
        state.media_index = Some(1);
        state.media_ejected = false;
        state.media_selection = 0;
        m.load_state_bytes(&state.encode()).unwrap();
        assert_eq!(m.bus.media.current_index(), Some(1));
        assert!(m.bus.media.has_disc());
    }

    #[test]
    fn reset_records_every_affected_scope() {
        let mut m = machine();
        m.enable_event_trace(100);
        m.reset();
        let scopes: Vec<String> = m
            .debugger
            .trace
            .iter()
            .filter_map(|event| match &event.kind {
                replay3do_trace::EventKind::Reset { scope, .. } => Some(scope.clone()),
                _ => None,
            })
            .collect();
        for scope in ["begin", "machine", "cpu", "cd", "xbus", "complete"] {
            assert!(scopes.contains(&scope.to_string()), "missing {scope}");
        }
    }

    #[test]
    fn disc_insert_and_eject_record_media_events() {
        let dir = tempfile::tempdir().unwrap();
        let iso = dir.path().join("disc.iso");
        std::fs::write(&iso, vec![0u8; 2048 * 4]).unwrap();
        let mut m = machine();
        m.enable_event_trace(100);
        m.insert_disc(&iso).unwrap();
        m.eject_disc();
        let actions: Vec<String> = m
            .debugger
            .trace
            .iter()
            .filter_map(|event| match &event.kind {
                replay3do_trace::EventKind::Disc { action, .. } => Some(action.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(actions, vec!["swap".to_string(), "eject".to_string()]);
    }

    #[test]
    fn nvram_persistence_records_a_checksum_not_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("save.nvram");
        let mut m = Machine::new(MachineConfig {
            nvram_path: Some(path),
            ..MachineConfig::default()
        })
        .unwrap();
        m.enable_event_trace(100);
        m.bus.nvram.write(0, 0x42);
        m.save_nvram_if_dirty().unwrap();
        let event = m
            .debugger
            .trace
            .iter()
            .find(|event| matches!(event.kind, replay3do_trace::EventKind::Nvram { .. }))
            .unwrap();
        match &event.kind {
            replay3do_trace::EventKind::Nvram { op, address, value } => {
                assert_eq!(op, "flush_ok");
                assert_eq!(*address, 0);
                assert_eq!(*value, crc32fast::hash(&m.bus.nvram.data));
                assert_ne!(*value, 0x42);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn oversized_nvram_tail_survives_savestate_restore_and_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("oversized.nvram");
        let tail_start = crate::nvram::NVRAM_SIZE;
        let mut image: Vec<u8> = (0..tail_start + 128).map(|i| (i % 251) as u8).collect();
        image[10] = 0xAA;
        std::fs::write(&path, &image).unwrap();
        let config = || MachineConfig {
            nvram_path: Some(path.clone()),
            ..MachineConfig::default()
        };
        let mut m = Machine::new(config()).unwrap();
        let state = m.state_bytes();
        let mut restored = Machine::new(config()).unwrap();
        restored.load_state_bytes(&state).unwrap();
        restored.bus.nvram.write(20, 0x5C);
        restored.save_nvram_if_dirty().unwrap();
        let saved = std::fs::read(&path).unwrap();
        assert_eq!(saved.len(), image.len(), "tail must not be truncated");
        assert_eq!(saved[10], 0xAA, "pre-existing byte preserved");
        assert_eq!(saved[20], 0x5C, "guest write persisted");
        assert_eq!(&saved[tail_start..], &image[tail_start..], "tail preserved");
    }

    #[test]
    fn stopping_and_resuming_mid_frame_is_deterministic() {
        let mut normal = machine();
        normal.run_frames(3).unwrap();
        let normal_snapshot = (
            normal.cpu.r,
            normal.cpu.cpsr,
            normal.cpu.cycles,
            normal.cpu.stats.instructions,
            normal.frames,
            normal.bus.clio.vcnt,
            normal.bus.cdrom.stats.commands,
            normal.bus.ram.clone(),
        );

        let mut stopped = machine();
        stopped.set_breakpoint(0x10, None);
        let mut completed = 0;
        while completed < 3 {
            let result = stopped.run_frame().unwrap();
            if result.paused {
                stopped.clear_stop();
                stopped.debugger.clear_breakpoints();
                stopped.resume();
            } else {
                completed += 1;
            }
        }
        let stopped_snapshot = (
            stopped.cpu.r,
            stopped.cpu.cpsr,
            stopped.cpu.cycles,
            stopped.cpu.stats.instructions,
            stopped.frames,
            stopped.bus.clio.vcnt,
            stopped.bus.cdrom.stats.commands,
            stopped.bus.ram.clone(),
        );
        assert_eq!(normal_snapshot, stopped_snapshot);
    }

    type Snapshot = (
        [u32; 16],
        u32,
        u32,
        u64,
        u64,
        u64,
        u16,
        u32,
        u64,
        u64,
        u32,
        Vec<u8>,
    );

    fn snapshot(m: &Machine) -> Snapshot {
        (
            m.cpu.r,
            m.cpu.cpsr,
            m.cpu.spsr,
            m.cpu.cycles,
            m.cpu.stats.instructions,
            m.frames,
            m.bus.clio.vcnt,
            m.bus.madam.framebuffer[0],
            m.bus.clio.dsp.stats.instructions,
            m.bus.cdrom.stats.commands,
            crc32fast::hash(&m.bus.nvram.data),
            m.bus.ram.clone(),
        )
    }

    #[test]
    fn mid_frame_save_and_restore_is_deterministic() {
        let mut normal = machine();
        normal.run_frames(2).unwrap();
        let expected = snapshot(&normal);

        let mut stopped = machine();
        stopped.set_breakpoint(0x10, None);
        let result = stopped.run_frame().unwrap();
        assert!(result.paused);
        assert!(stopped.frame_progress.is_some());
        let state = stopped.state_bytes();

        let mut restored = machine();
        restored.load_state_bytes(&state).unwrap();
        assert!(restored.frame_progress.is_some());
        restored.clear_stop();
        restored.resume();
        while restored.frames < 2 {
            let result = restored.run_frame().unwrap();
            assert!(!result.paused);
        }
        assert_eq!(snapshot(&restored), expected);
    }

    #[test]
    fn cd_read_pacing_survives_save_and_restore() {
        use crate::cdrom::SECTOR_CYCLES_2X;
        let dir = tempfile::tempdir().unwrap();
        let iso = dir.path().join("disc.iso");
        let mut data = vec![0u8; 2048 * 8];
        for (i, b) in data.iter_mut().enumerate() {
            *b = (i & 0xFF) as u8;
        }
        std::fs::write(&iso, data).unwrap();
        let config = || MachineConfig {
            disc_path: Some(iso.clone()),
            ..MachineConfig::default()
        };
        let mut running = Machine::new(config()).unwrap();
        let mut restored = Machine::new(config()).unwrap();
        // READ 4 sectors from LBA 0, then advance into the paced transfer.
        running
            .bus
            .cdrom
            .write_command(&[0x10, 0, 2, 0, 0, 0, 4], &mut running.bus.media);
        running.bus.cdrom.tick(3 * SECTOR_CYCLES_2X as u32 + 123);
        let _ = running.bus.cdrom.read_data_byte(&mut running.bus.media);
        restored.load_state_bytes(&running.state_bytes()).unwrap();

        let mut a_out = Vec::new();
        let mut b_out = Vec::new();
        for _ in 0..(SECTOR_CYCLES_2X / 1000 + 3) {
            running.bus.cdrom.tick(1000);
            restored.bus.cdrom.tick(1000);
            while running.bus.cdrom.has_data() {
                a_out.push(running.bus.cdrom.read_data_byte(&mut running.bus.media));
            }
            while restored.bus.cdrom.has_data() {
                b_out.push(restored.bus.cdrom.read_data_byte(&mut restored.bus.media));
            }
        }
        assert!(!a_out.is_empty(), "the read produced data");
        assert_eq!(a_out, b_out, "restored pacing delivers the same bytes");
    }

    #[test]
    fn repeated_mid_frame_save_and_restore_is_stable() {
        let mut machine_instance = machine();
        machine_instance.set_breakpoint(0x8, None);
        let _ = machine_instance.run_frame().unwrap();
        let mut bytes = machine_instance.state_bytes();
        for _ in 0..3 {
            let mut restored = machine();
            restored.load_state_bytes(&bytes).unwrap();
            restored.clear_stop();
            restored.resume();
            let _ = restored.run_frame().unwrap();
            bytes = restored.state_bytes();
        }
        let mut final_machine = machine();
        final_machine.load_state_bytes(&bytes).unwrap();
        let mut uninterrupted = machine();
        uninterrupted.run_frames(4).unwrap();
        // The saved state is mid-frame; finishing the current frame plus the
        // remaining completed frames must match a plain run.
        final_machine.clear_stop();
        final_machine.resume();
        while final_machine.frames < uninterrupted.frames {
            final_machine.run_frame().unwrap();
        }
        assert_eq!(snapshot(&final_machine), snapshot(&uninterrupted));
    }

    #[test]
    fn invalid_frame_progress_is_rejected_on_load() {
        let mut m = machine();
        m.set_breakpoint(0x10, None);
        let _ = m.run_frame().unwrap();
        let before = snapshot(&m);
        let cases = [
            (100, 50, 0),
            (0, u64::MAX, 0),
            (u64::MAX - 8, u64::MAX, 0),
            (0, CYCLES_PER_FRAME, MAX_INSTRUCTIONS_PER_FRAME + 1),
        ];
        for (start, target, instructions) in cases {
            let mut state = SaveState::decode(&m.state_bytes()).unwrap();
            state.frame_progress = Some((start, target, instructions));
            assert!(
                matches!(
                    m.load_state_bytes(&state.encode()),
                    Err(MachineError::State(_))
                ),
                "accepted {start} {target} {instructions}"
            );
            assert_eq!(snapshot(&m), before, "machine changed on failed load");
        }
        // A start in the future is rejected too.
        let mut state = SaveState::decode(&m.state_bytes()).unwrap();
        state.frame_progress = Some((m.cpu.cycles + 4, m.cpu.cycles + CYCLES_PER_FRAME, 0));
        assert!(matches!(
            m.load_state_bytes(&state.encode()),
            Err(MachineError::State(_))
        ));
    }

    #[test]
    fn mixed_execution_apis_do_not_double_count_frames() {
        let mut m = machine();
        m.set_breakpoint(0x10, None);
        let result = m.run_frame().unwrap();
        assert!(result.paused);
        let frames = m.frames;
        m.clear_stop();
        m.debugger.clear_breakpoints();
        m.resume();
        m.run_cycles(100);
        m.step_instruction();
        let result = m.run_frame().unwrap();
        assert!(!result.paused);
        assert_eq!(m.frames, frames + 1, "the partial frame completes once");
        let cycles = m.cpu.cycles;
        let result = m.run_frame().unwrap();
        assert!(!result.paused);
        assert!(m.cpu.cycles > cycles);
        assert_eq!(m.frames, frames + 2);
    }

    #[test]
    fn halted_cpu_is_not_counted_as_progress() {
        let mut m = machine();
        m.cpu.halted = true;
        let result = m.run_frame().unwrap();
        assert_eq!(result.instructions, 0);
        assert!(result.halted);
        assert_eq!(m.frames, 0, "a halted CPU cannot complete guest time");
    }

    #[test]
    fn event_trace_enables_and_disables_cd_device_events() {
        let mut m = machine();
        assert_eq!(m.bus.cdrom.event_limit, 0);
        m.enable_event_trace(100);
        assert_eq!(m.bus.cdrom.event_limit, 4096);
        m.stop_event_trace();
        assert_eq!(m.bus.cdrom.event_limit, 0);
        assert!(m.bus.cdrom.events.is_empty());
    }

    #[test]
    fn breakpoint_pauses_before_executing() {
        let mut m = machine();
        m.set_breakpoint(0, None);
        let result = m.run_frame().unwrap();
        assert!(result.paused);
        assert_eq!(m.cpu.stats.instructions, 0);
    }

    #[test]
    fn breakpoint_accepts_rom_aliased_pc_under_overlay() {
        // After-step trace events report the ROM-aliased PC (logical +
        // ROM_BASE) while breakpoints are matched against the logical CPU
        // PC. A breakpoint registered with the aliased address taken from a
        // trace event must still stop before the instruction executes.
        let mut m = machine();
        assert!(m.bus.rom_overlay);
        m.cpu.r[15] = 0x1000;
        m.cpu.r[0] = 8;
        m.set_breakpoint(
            crate::bus::ROM_BASE + 0x1000,
            Some(crate::debugger::BreakCondition::RegisterEquals {
                register: 0,
                value: 8,
            }),
        );
        assert_eq!(m.step_instruction(), 0);
        assert!(m.is_paused());
        assert_eq!(m.cpu.pc(), 0x1000);
        assert_eq!(
            m.stop_reason(),
            Some(&crate::debugger::StopReason::Breakpoint { address: 0x1000 })
        );
    }

    #[test]
    fn logical_breakpoint_matches_under_rom_overlay() {
        let mut m = machine();
        assert!(m.bus.rom_overlay);
        m.cpu.r[15] = 0x1000;
        m.set_breakpoint(0x1000, None);
        assert_eq!(m.step_instruction(), 0);
        assert!(m.is_paused());
        assert_eq!(
            m.stop_reason(),
            Some(&crate::debugger::StopReason::Breakpoint { address: 0x1000 })
        );
    }

    #[test]
    fn ignore_once_crosses_logical_and_rom_alias_namespaces() {
        let mut m = machine();
        assert!(m.bus.rom_overlay);
        m.cpu.r[15] = 0x1000;
        m.set_breakpoint(crate::bus::ROM_BASE + 0x1000, None);
        m.debugger_step(1);
        assert_eq!(m.step_instruction(), 1);
        assert_eq!(
            m.stop_reason(),
            Some(&crate::debugger::StopReason::StepLimit),
            "the aliased breakpoint must be ignored for the initial logical PC"
        );

        m.clear_stop();
        // Clear the completed one-instruction budget without ignoring the
        // breakpoint again; the next step should hit the registered alias.
        m.debugger.set_steps(1);
        m.cpu.r[15] = 0x1000;
        assert_eq!(m.step_instruction(), 0);
        assert_eq!(
            m.stop_reason(),
            Some(&crate::debugger::StopReason::Breakpoint { address: 0x1000 }),
            "ignore-once must leave the registered breakpoint active"
        );
    }

    #[test]
    fn rom_alias_breakpoint_matches_last_word_in_one_mib_window() {
        let mut m = machine();
        assert!(m.bus.rom_overlay);
        m.cpu.r[15] = 0x000f_fffc;
        m.set_breakpoint(crate::bus::ROM_BASE + 0x000f_fffc, None);
        assert_eq!(m.step_instruction(), 0);
        assert!(m.is_paused());
        assert_eq!(
            m.stop_reason(),
            Some(&crate::debugger::StopReason::Breakpoint {
                address: 0x000f_fffc
            })
        );
    }

    #[test]
    fn rom_alias_breakpoint_does_not_cross_one_mib_boundary() {
        let mut m = machine();
        assert!(m.bus.rom_overlay);
        m.cpu.r[15] = 0x0010_0000;
        m.set_breakpoint(crate::bus::ROM_BASE + 0x0010_0000, None);
        assert_eq!(m.step_instruction(), 1);
        assert!(!m.is_paused());
    }

    #[test]
    fn rom_alias_breakpoint_observes_overlay_state_at_each_stop() {
        let mut m = machine();
        m.cpu.r[15] = 0x1000;
        m.set_breakpoint(crate::bus::ROM_BASE + 0x1000, None);

        m.bus.rom_overlay = false;
        assert_eq!(m.step_instruction(), 1);
        assert!(!m.is_paused());
        assert_eq!(m.stop_reason(), None);

        m.cpu.r[15] = 0x1000;
        m.bus.rom_overlay = true;
        assert_eq!(m.step_instruction(), 0);
        assert!(m.is_paused());
        assert_eq!(
            m.stop_reason(),
            Some(&crate::debugger::StopReason::Breakpoint { address: 0x1000 })
        );
    }

    #[test]
    fn rom_aliased_breakpoint_does_not_match_without_overlay() {
        let mut m = machine();
        m.bus.rom_overlay = false;
        m.cpu.r[15] = 0x1000;
        m.cpu.r[0] = 8;
        m.set_breakpoint(
            crate::bus::ROM_BASE + 0x1000,
            Some(crate::debugger::BreakCondition::RegisterEquals {
                register: 0,
                value: 8,
            }),
        );
        // Without the overlay there is no aliasing: the instruction at the
        // logical PC executes and the aliased breakpoint does not fire.
        assert_eq!(m.step_instruction(), 1);
        assert!(!m.is_paused());
    }

    #[test]
    fn normal_ram_breakpoint_still_hits_without_rom_overlay() {
        let mut m = machine();
        m.bus.rom_overlay = false;
        m.cpu.r[15] = 0x0010_0000;
        m.set_breakpoint(0x0010_0000, None);
        assert_eq!(m.step_instruction(), 0);
        assert!(m.is_paused());
        assert_eq!(
            m.stop_reason(),
            Some(&crate::debugger::StopReason::Breakpoint {
                address: 0x0010_0000
            })
        );
    }

    #[test]
    fn step_executes_exactly_the_requested_instructions() {
        let mut m = machine();
        m.debugger_step(3);
        m.run_cycles(10_000);
        assert_eq!(m.cpu.stats.instructions, 3);
        assert!(m.is_paused());
        assert_eq!(
            m.stop_reason(),
            Some(&crate::debugger::StopReason::StepLimit)
        );
    }

    #[test]
    fn instruction_trace_is_bounded() {
        let mut m = machine();
        m.start_instruction_trace(5);
        m.run_cycles(1000);
        assert_eq!(m.debugger.instruction_trace.len(), 5);
        assert!(m.instruction_trace_text().lines().count() == 5);
    }

    #[test]
    fn tracing_and_watchpoints_do_not_change_guest_state() {
        let mut traced = machine();
        let mut plain = machine();
        traced.enable_event_trace(1000);
        traced.start_instruction_trace(1000);
        traced.set_watchpoint(0x100, 0x200, crate::debugger::WatchAccess::ReadWrite, None);
        for _ in 0..2 {
            traced.run_frame().unwrap();
            plain.run_frame().unwrap();
        }
        assert_eq!(traced.cpu.r, plain.cpu.r);
        assert_eq!(traced.cpu.cycles, plain.cpu.cycles);
        assert_eq!(traced.cpu.stats.instructions, plain.cpu.stats.instructions);
        assert_eq!(traced.bus.ram, plain.bus.ram);
    }

    #[test]
    fn mmio_accesses_become_structured_events() {
        let mut m = machine();
        m.enable_event_trace(100);
        // One MMIO word read through the bus interface.
        use replay3do_cpu::Bus;
        m.bus.current_pc = 0x1234;
        m.bus.clear_step_events();
        let _ = m.bus.read32(crate::bus::CLIO_BASE);
        let events = m.bus.take_step_events();
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn different_bios_is_a_warning_not_a_restore_failure() {
        let mut m = machine();
        let mut state = SaveState::decode(&m.state_bytes()).unwrap();
        state.rom_crc32 = state.rom_crc32.wrapping_add(1);
        m.load_state_bytes(&state.encode()).unwrap();
        assert!(m.logs.iter().any(|line| line.contains("different BIOS")));
    }

    #[test]
    fn restore_rejects_media_outside_the_allowed_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let inside = root.join("disc.iso");
        std::fs::write(&inside, vec![0u8; 2048 * 20]).unwrap();
        let outside = dir.path().join("outside.iso");
        std::fs::write(&outside, vec![0u8; 2048 * 20]).unwrap();
        let mut m = Machine::new(MachineConfig {
            disc_path: Some(inside),
            allowed_root: Some(root),
            ..MachineConfig::default()
        })
        .unwrap();
        let mut state = SaveState::decode(&m.state_bytes()).unwrap();
        state.media_paths = vec![outside];
        state.media_index = Some(0);
        state.media_ejected = false;
        let before = m.state_bytes();
        assert!(matches!(
            m.load_state_bytes(&state.encode()),
            Err(MachineError::Media(_))
        ));
        assert_eq!(before, m.state_bytes());
    }

    #[test]
    fn restore_rejects_missing_media_and_keeps_the_machine() {
        let dir = tempfile::tempdir().unwrap();
        let iso = dir.path().join("disc.iso");
        std::fs::write(&iso, vec![0u8; 2048 * 20]).unwrap();
        let mut m = Machine::new(MachineConfig {
            disc_path: Some(iso),
            ..MachineConfig::default()
        })
        .unwrap();
        let mut state = SaveState::decode(&m.state_bytes()).unwrap();
        state.media_paths = vec![dir.path().join("gone.iso")];
        state.media_index = Some(0);
        state.media_ejected = false;
        let before = m.state_bytes();
        assert!(m.load_state_bytes(&state.encode()).is_err());
        assert_eq!(before, m.state_bytes());
    }

    #[cfg(unix)]
    #[test]
    fn restore_rejects_a_symlink_escaping_the_allowed_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let inside = root.join("disc.iso");
        std::fs::write(&inside, vec![0u8; 2048 * 20]).unwrap();
        let outside = dir.path().join("outside.iso");
        std::fs::write(&outside, vec![0u8; 2048 * 20]).unwrap();
        let link = root.join("link.iso");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let mut m = Machine::new(MachineConfig {
            disc_path: Some(inside),
            allowed_root: Some(root),
            ..MachineConfig::default()
        })
        .unwrap();
        let mut state = SaveState::decode(&m.state_bytes()).unwrap();
        state.media_paths = vec![link];
        state.media_index = Some(0);
        state.media_ejected = false;
        let before = m.state_bytes();
        assert!(matches!(
            m.load_state_bytes(&state.encode()),
            Err(MachineError::Media(_))
        ));
        assert_eq!(before, m.state_bytes());
    }

    #[test]
    fn cdrom_interrupt_reaches_the_cpu_as_fiq() {
        let mut m = machine();
        m.cpu.cpsr &= !FLAG_F;
        m.bus.clio.poke(REG_INT0_MASK, INT_CDROM);
        m.bus.cdrom.interrupt_pending = true;
        m.step_instruction();
        assert!(m.bus.clio.fiq_line());
        assert_eq!(m.cpu.mode, Mode::Fiq);
        assert_eq!(m.cpu.r[15], VECTOR_FIQ);
    }

    #[test]
    fn int1_source_reaches_the_cpu_as_fiq_not_irq() {
        let mut m = machine();
        m.cpu.cpsr &= !(FLAG_F | replay3do_cpu::FLAG_I);
        m.bus.clio.poke(replay3do_clio::REG_INT1_MASK, 0x1);
        m.bus.clio.poke(replay3do_clio::REG_INT1_PENDING, 0x1);
        m.step_instruction();
        assert!(m.bus.clio.fiq_line());
        assert!(!m.bus.clio.irq_line());
        assert!(!m.cpu.irq_line);
        assert_eq!(m.cpu.mode, Mode::Fiq);
    }

    #[test]
    fn masked_cdrom_interrupt_is_latched_but_not_taken() {
        let mut m = machine();
        m.cpu.cpsr &= !FLAG_F;
        m.bus.cdrom.interrupt_pending = true;
        m.step_instruction();
        assert_eq!(m.bus.clio.peek_raw(REG_INT0_PENDING) & INT_CDROM, INT_CDROM);
        assert!(!m.bus.clio.fiq_line());
        assert_ne!(m.cpu.mode, Mode::Fiq);
        // Unmasking lets the latched request through.
        m.bus.clio.poke(REG_INT0_MASK, INT_CDROM);
        m.step_instruction();
        assert_eq!(m.cpu.mode, Mode::Fiq);
    }

    #[test]
    fn acknowledging_cdrom_interrupt_clears_the_clio_line() {
        let mut m = machine();
        m.bus.clio.poke(REG_INT0_MASK, INT_CDROM);
        m.bus.cdrom.interrupt_pending = true;
        m.update_interrupt_lines();
        assert!(m.bus.clio.fiq_line());
        assert!(
            !m.bus.cdrom.interrupt_pending,
            "device flag consumed on delivery"
        );
        m.bus.clio.poke(REG_INT0_CLEAR, INT_CDROM);
        assert!(!m.bus.clio.fiq_line());
    }
}
