//! The 3DO machine: CPU, bus, peripherals, media and execution control.

use std::path::{Path, PathBuf};

use replay3do_cpu::{Arm60, StepResult};
use replay3do_media::{DiscToc, MediaManager, ResetAction, SwapPolicy, SwapReport};
use serde::Serialize;

use crate::bios::BiosImage;
use crate::bus::{DeviceBus, ResetKind, RAM_SIZE};
use crate::nvram::Nvram;
use crate::savestate::{read_state, write_state, SaveState, StateError};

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
    pub paused: bool,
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
    last_frame_cycles: u64,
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
            last_frame_cycles: 0,
        };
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
        self.cpu.reset();
        self.bus.reset();
        self.log("machine reset".to_string());
    }

    pub fn insert_disc(&mut self, path: impl AsRef<Path>) -> Result<SwapReport, MachineError> {
        let report = self.bus.media.insert_path(path)?;
        if report.reset_action() == ResetAction::Reset && !report.same_disc {
            self.reset();
        }
        self.bus.cdrom.notify_disc_change(true);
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
        if report.reset_action() == ResetAction::Reset && !report.same_disc {
            self.reset();
        }
        self.bus.cdrom.notify_disc_change(true);
        Ok(report)
    }

    pub fn eject_disc(&mut self) -> SwapReport {
        let report = self.bus.media.eject();
        self.bus.cdrom.notify_disc_change(false);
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

    pub fn run_frame(&mut self) -> Result<FrameResult, MachineError> {
        if self.paused || !self.running {
            return Ok(FrameResult {
                frame: self.frames,
                paused: true,
                ..Default::default()
            });
        }
        let start = self.cpu.cycles;
        let mut target = start + CYCLES_PER_FRAME;
        let mut executed = 0u64;
        while self.cpu.cycles < target {
            if let Some(kind) = self.bus.reset_request.take() {
                self.log(format!("reset requested by CLIO ({kind:?})"));
                self.reset();
                target = self.cpu.cycles + CYCLES_PER_FRAME;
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
            if self.cpu.step(&mut self.bus) == StepResult::Halted {
                break;
            }
            executed += 1;
            if executed >= MAX_INSTRUCTIONS_PER_FRAME {
                self.log("frame instruction limit reached".to_string());
                break;
            }
        }
        self.end_frame();
        let cycles = self.cpu.cycles.saturating_sub(start);
        self.last_frame_cycles = cycles;
        Ok(FrameResult {
            frame: self.frames,
            cycles,
            instructions: executed,
            paused: false,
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

    pub fn run_cycles(&mut self, cycles: u64) -> u64 {
        let target = self.cpu.cycles + cycles;
        let mut executed = 0;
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
            if self.cpu.step(&mut self.bus) == StepResult::Halted {
                break;
            }
            executed += 1;
        }
        executed
    }

    pub fn step_instruction(&mut self) -> u64 {
        self.bus.current_pc = self.cpu.pc();
        self.update_interrupt_lines();
        self.cpu.step(&mut self.bus);
        1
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
        self.bus.nvram.save(path)?;
        Ok(())
    }

    pub fn save_nvram_if_dirty(&mut self) -> Result<(), MachineError> {
        self.bus.nvram.save_if_dirty()?;
        Ok(())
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
        SaveState::from_bus(&self.bus, &self.cpu, self.frames, self.bios.crc32).encode()
    }

    pub fn save_state(&self, path: impl AsRef<Path>) -> Result<(), MachineError> {
        let state = SaveState::from_bus(&self.bus, &self.cpu, self.frames, self.bios.crc32);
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
        self.bus.nvram = state.nvram;
        self.bus.nvram.path = nvram_path;
        self.bus.madam = state.madam;
        self.bus.clio = state.clio;
        self.bus.cdrom = state.cdrom;
        self.bus.reset_request = state.reset_request;
        self.bus.rom_overlay = state.rom_overlay;
        self.frames = state.frames;
        self.bus.input.ports[0].buttons = state.input_buttons[0];
        self.bus.input.ports[1].buttons = state.input_buttons[1];
        self.bus.input.selected = state.input_selected;
        self.bus.media = media;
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
