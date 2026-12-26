//! Debugger: structured event tracing, breakpoints, watchpoints and stepping.
//!
//! The debugger is an observation layer. It never writes guest memory or CPU
//! state: breakpoints and watchpoints only read, and tracing only records what
//! the machine already did. Memory writes require `MachineConfig::debug` and go
//! through [`crate::Machine::write_memory`], not through this module.
//!
//! Every buffer is bounded (event ring, instruction ring, per-step bus log) and
//! every option is off by default, so normal emulation pays no allocation cost.

use std::collections::VecDeque;

use replay3do_cpu::{Arm60, CpuEventKind, ExceptionKind, Mode};
use replay3do_trace::{
    AifHeader, EventKind, InstructionRecord, TraceBuffer, TraceEvent, TraceFilter,
};
use serde::Serialize;

use crate::bus::{BusEvent, DeviceBus, DRAM_SIZE, ROM_BASE};

/// Default number of retained structured events.
pub const DEFAULT_EVENT_LIMIT: usize = 65_536;
/// Hard cap on retained structured events.
pub const MAX_EVENT_LIMIT: usize = 1_000_000;
/// Default number of retained instruction records.
pub const DEFAULT_INSTRUCTION_LIMIT: usize = 262_144;
/// Hard cap on retained instruction records.
pub const MAX_INSTRUCTION_LIMIT: usize = 4_000_000;
/// Hard cap on a single step budget.
pub const MAX_STEP_BUDGET: u64 = 1_000_000;
/// Default byte budget for retained instruction records.
pub const DEFAULT_INSTRUCTION_BYTES: usize = 64 << 20;
/// Hard cap for the instruction-record byte budget.
pub const MAX_INSTRUCTION_BYTES: usize = 256 << 20;
/// Maximum instructions returned by one disassembly call.
pub const MAX_DISASSEMBLY: usize = 256;
/// Highest valid address in the 3DO memory map (ANVIL ROM alias + 1 MiB).
pub const ADDRESS_SPACE_LIMIT: u32 = 0x0800_0000;

/// Debugger input error. Nothing is truncated silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebuggerError {
    AddressRange { address: u32, length: u64 },
    Alignment { address: u32 },
    Count { count: usize, max: usize },
}

impl std::fmt::Display for DebuggerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AddressRange { address, length } => write!(
                f,
                "address range 0x{address:08x}+{length} leaves the address space (limit 0x{ADDRESS_SPACE_LIMIT:08x})"
            ),
            Self::Alignment { address } => {
                write!(f, "address 0x{address:08x} is not 4-byte aligned")
            }
            Self::Count { count, max } => write!(f, "count {count} exceeds the maximum {max}"),
        }
    }
}

impl std::error::Error for DebuggerError {}
/// Maximum bytes read for one AIF header.
const AIF_HEADER_WINDOW: u32 = 0x100;
/// Maximum simultaneously open SWI frames.
pub const MAX_SWI_FRAMES: usize = 256;
/// Maximum registered modules.
pub const MAX_MODULES: usize = 256;
/// Maximum registered breakpoints.
pub const MAX_BREAKPOINTS: usize = 256;
/// Maximum registered watchpoints.
pub const MAX_WATCHPOINTS: usize = 256;
/// Maximum registered value watches.
pub const MAX_VALUE_WATCHES: usize = 256;
/// Maximum registered write-trace ranges.
pub const MAX_WRITE_WATCHES: usize = 64;

/// Optional condition attached to a breakpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BreakCondition {
    RegisterEquals { register: u8, value: u32 },
    MemoryEquals { address: u32, value: u32 },
    ModeIs { mode: String },
}

/// A PC breakpoint.
#[derive(Debug, Clone, Serialize)]
pub struct Breakpoint {
    pub address: u32,
    pub condition: Option<BreakCondition>,
    pub enabled: bool,
    pub hits: u64,
}

/// Direction of a memory watchpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchAccess {
    Read,
    Write,
    ReadWrite,
}

impl WatchAccess {
    pub fn matches(self, op: u8) -> bool {
        match self {
            Self::Read => op == 0,
            Self::Write => op == 1,
            Self::ReadWrite => true,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::ReadWrite => "read_write",
        }
    }
}

/// A memory range watchpoint, optionally filtered by value.
#[derive(Debug, Clone, Serialize)]
pub struct Watchpoint {
    pub address: u32,
    pub end_address: u32,
    pub access: WatchAccess,
    pub value: Option<u32>,
    pub enabled: bool,
    pub hits: u64,
}

/// Watch for one value in registers or in memory writes.
#[derive(Debug, Clone, Serialize)]
pub struct ValueWatch {
    pub value: u32,
    pub registers: bool,
    /// Bit mask of registers to inspect (bit 0 = r0).
    pub register_mask: u32,
    pub memory: bool,
    pub hits: u64,
}

/// Outcome of [`Debugger::add_module`].
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ModuleRegistration {
    Added {
        module: ModuleRegion,
    },
    Replaced {
        old: ModuleRegion,
        new: ModuleRegion,
    },
    Rejected {
        base: u32,
        reason: String,
    },
}

/// A known executable module region (typically an AIF image).
#[derive(Debug, Clone, Serialize)]
pub struct ModuleRegion {
    /// Stable identity assigned at registration; a reload gets a new id.
    pub id: u64,
    /// Load generation (monotonic per debugger).
    pub generation: u64,
    pub base: u32,
    pub size: u32,
    pub entry: u32,
    pub name: Option<String>,
    /// Where the region came from (`aif_dma`, `aif_scan`, `registered`).
    pub source: String,
    /// True when the header was seen in a DMA target (loaded evidence) or
    /// explicitly registered; false for a passive scan.
    pub verified: bool,
    /// Whether the entry instruction has actually retired. Reaching the PC
    /// is not enough.
    pub entry_executed: bool,
    /// Number of times the entry instruction retired.
    pub entry_executions: u64,
}

/// Why the machine stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum StopReason {
    Breakpoint {
        address: u32,
    },
    Watchpoint {
        address: u32,
        value: u32,
        access: String,
    },
    Exception {
        exception: String,
    },
    StepLimit,
    ValueWatch {
        value: u32,
        location: String,
    },
}

/// One memory-mapped region of the 3DO address space.
#[derive(Debug, Clone, Serialize)]
pub struct MemoryRegion {
    pub name: &'static str,
    pub start: u32,
    pub end: u32,
    pub description: &'static str,
}

/// The static 3DO memory map as modelled by RePlay3DO.
pub fn memory_map() -> Vec<MemoryRegion> {
    vec![
        MemoryRegion {
            name: "dram",
            start: 0x0000_0000,
            end: 0x001F_FFFF,
            description: "2 MiB DRAM (also the BIOS overlay window until the first DRAM write)",
        },
        MemoryRegion {
            name: "vram",
            start: 0x0020_0000,
            end: 0x002F_FFFF,
            description: "1 MiB VRAM",
        },
        MemoryRegion {
            name: "bios",
            start: 0x0300_0000,
            end: 0x030F_FFFF,
            description: "1 MiB BIOS ROM",
        },
        MemoryRegion {
            name: "nvram",
            start: 0x0314_0000,
            end: 0x0317_FFFF,
            description: "32 KiB NVRAM window",
        },
        MemoryRegion {
            name: "diag",
            start: 0x0318_0000,
            end: 0x0318_0003,
            description: "Kernel diagnostic port",
        },
        MemoryRegion {
            name: "sport",
            start: 0x0320_0000,
            end: 0x032F_FFFF,
            description: "Controller ports",
        },
        MemoryRegion {
            name: "madam",
            start: 0x0330_0000,
            end: 0x0330_07FF,
            description: "MADAM registers",
        },
        MemoryRegion {
            name: "clio",
            start: 0x0340_0000,
            end: 0x0340_FFFF,
            description: "CLIO registers, timers and DSP window",
        },
        MemoryRegion {
            name: "xbus",
            start: 0x0340_0500,
            end: 0x0340_05FF,
            description: "XBUS CD-ROM and controller window",
        },
        MemoryRegion {
            name: "anvil",
            start: 0x0600_0000,
            end: 0x060F_FFFF,
            description: "ANVIL ROM alias",
        },
    ]
}

/// One SWI exception frame.
///
/// A frame records the identity needed to pair an exception return with the
/// call that created it. Pairing requires both the caller mode and the return
/// address to agree; a bare "returned from Supervisor" is not enough (the
/// Supervisor mode is shared by the SWI handler, nested SWIs, task switches
/// and non-SWI kernel returns).
#[derive(Debug, Clone)]
struct SwiFrame {
    id: u64,
    number: u32,
    /// PC of the SWI instruction (logical address, `lr - 4`).
    call_pc: u32,
    /// Expected return address (`lr` at entry).
    return_pc: u32,
    /// LR captured at entry (the handler's link register).
    lr: u32,
    cpsr: u32,
    spsr: u32,
    /// Mode that executed the SWI.
    caller_mode: Mode,
    /// Nesting depth at entry (1 for the outermost frame).
    depth: usize,
    /// Optional guest task identity at entry (set by the front end).
    task: Option<u64>,
    /// Trace session at entry.
    session: u64,
}

/// Serializable view of an open SWI frame.
#[derive(Debug, Clone, Serialize)]
pub struct SwiFrameInfo {
    pub id: u64,
    pub number: u32,
    pub call_pc: u32,
    pub return_pc: u32,
    pub lr: u32,
    pub cpsr: u32,
    pub spsr: u32,
    pub caller_mode: String,
    pub depth: usize,
    pub task: Option<u64>,
    pub session: u64,
}

/// Outcome counters for SWI frame management and return classification.
///
/// Frame counters and return counters have different denominators: one frame
/// produces at most one completed return, but unmatched returns do not belong
/// to any frame. `frames_pending` is `created - completed - discarded`.
#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct SwiPairingStats {
    pub frames_created: u64,
    pub frames_completed: u64,
    pub frames_discarded: u64,
    /// Unique PC/mode/task match with known task identity.
    pub returns_exact: u64,
    /// Unique PC/mode match, but no task identity was available.
    pub returns_context_unverified: u64,
    /// More than one frame could have matched.
    pub returns_ambiguous: u64,
    /// Return with no matching frame.
    pub returns_unmatched: u64,
    /// PC/mode candidates existed but every one had a different task.
    pub returns_task_mismatch: u64,
    pub discarded_reset: u64,
    pub discarded_state_restore: u64,
    pub discarded_session_boundary: u64,
    pub discarded_task_terminated: u64,
    pub discarded_capacity_limit: u64,
    pub discarded_other: u64,
}

impl SwiPairingStats {
    pub fn frames_pending(&self) -> u64 {
        self.frames_created
            .saturating_sub(self.frames_completed + self.frames_discarded)
    }
}

/// Debugger state owned by [`crate::Machine`].
pub struct Debugger {
    pub trace: TraceBuffer,
    pub instruction_trace: VecDeque<InstructionRecord>,
    pub instruction_limit: usize,
    /// Byte budget for retained instruction records.
    pub instruction_byte_limit: usize,
    pub instruction_trace_enabled: bool,
    /// Instruction records discarded when the ring was full.
    pub instructions_evicted: u64,
    pub breakpoints: Vec<Breakpoint>,
    pub watchpoints: Vec<Watchpoint>,
    pub value_watches: Vec<ValueWatch>,
    /// Address ranges whose writes are recorded as events without stopping.
    pub write_watches: Vec<(u32, u32)>,
    pub modules: Vec<ModuleRegion>,
    next_module_id: u64,
    /// Stop when an exception is delivered.
    pub stop_on_exception: bool,
    /// Detect AIF headers in DMA targets and register them as modules.
    pub auto_module_detect: bool,
    pub stop_reason: Option<StopReason>,
    /// Remaining instructions for a step request. `Some(0)` means "stop now".
    pub steps_remaining: Option<u64>,
    /// Breakpoint address ignored once, so a step can leave the breakpoint it
    /// started on without disabling it.
    ignore_breakpoint_once: Option<u32>,
    sequence: u64,
    pub events_emitted: u64,
    pub events_dropped: u64,
    /// Optional cap on emitted events; tracing then stops silently recording
    /// but keeps counting drops.
    pub event_budget: Option<u64>,
    swi_stack: Vec<SwiFrame>,
    next_swi_id: u64,
    /// Frames discarded (reset, restore, overflow, unmatched return).
    /// Cumulative, except that a new trace session restarts it.
    pub swi_frames_discarded: u64,
    /// Exception returns from Supervisor that matched no frame.
    pub swi_returns_unmatched: u64,
    /// Returns that matched a frame only partially (mode or PC mismatch).
    pub swi_returns_ambiguous: u64,
    /// Pairing outcome counters.
    pub swi_stats: SwiPairingStats,
    /// Guest task identity, when the front end can supply one.
    current_task: Option<u64>,
    /// Monotonic trace session, used to mark frames across boundaries.
    trace_session: u64,
    current_module: Option<usize>,
}

impl Default for Debugger {
    fn default() -> Self {
        Self::new()
    }
}

impl Debugger {
    pub fn new() -> Self {
        Self {
            trace: TraceBuffer::disabled(),
            instruction_trace: VecDeque::new(),
            instruction_limit: DEFAULT_INSTRUCTION_LIMIT,
            instruction_byte_limit: DEFAULT_INSTRUCTION_BYTES,
            instruction_trace_enabled: false,
            instructions_evicted: 0,
            breakpoints: Vec::new(),
            watchpoints: Vec::new(),
            value_watches: Vec::new(),
            write_watches: Vec::new(),
            modules: Vec::new(),
            next_module_id: 0,
            stop_on_exception: false,
            auto_module_detect: true,
            stop_reason: None,
            steps_remaining: None,
            ignore_breakpoint_once: None,
            sequence: 0,
            events_emitted: 0,
            events_dropped: 0,
            event_budget: None,
            swi_stack: Vec::new(),
            next_swi_id: 0,
            swi_frames_discarded: 0,
            swi_returns_unmatched: 0,
            swi_returns_ambiguous: 0,
            swi_stats: SwiPairingStats::default(),
            current_task: None,
            trace_session: 0,
            current_module: None,
        }
    }

    // ---- tracing -------------------------------------------------------

    /// Start structured event tracing with a bounded ring.
    pub fn start_event_trace(&mut self, limit: usize, filter: TraceFilter) {
        let limit = limit.min(MAX_EVENT_LIMIT);
        self.trace = TraceBuffer::new(limit);
        self.trace.set_filter(filter);
        self.sequence = 0;
        self.events_emitted = 0;
        self.events_dropped = 0;
        // A trace restart is a session boundary: frames opened in an older
        // session cannot be paired with the new session's returns.
        let stale: Vec<SwiFrame> = self.swi_stack.drain(..).collect();
        // Session-scoped legacy counters restart with the session; the
        // structured `swi_stats` counters stay cumulative.
        self.swi_frames_discarded = stale.len() as u64;
        self.swi_returns_ambiguous = 0;
        self.swi_returns_unmatched = 0;
        // Re-arm module entry detection for the new session.
        self.current_module = None;
        for _ in stale {
            self.swi_stats.frames_discarded += 1;
            self.swi_stats.discarded_session_boundary += 1;
        }
        self.trace_session = self.trace_session.wrapping_add(1);
    }

    pub fn stop_event_trace(&mut self) {
        self.trace.set_enabled(false);
    }

    pub fn event_trace_enabled(&self) -> bool {
        self.trace.is_enabled() && self.trace.limit() > 0
    }

    /// Start instruction-level tracing with a bounded ring.
    pub fn start_instruction_trace(&mut self, limit: usize) {
        let byte_cap =
            self.instruction_byte_limit / std::mem::size_of::<InstructionRecord>().max(1);
        self.instruction_limit = limit.min(MAX_INSTRUCTION_LIMIT).min(byte_cap);
        self.instruction_trace.clear();
        self.instruction_trace.shrink_to_fit();
        self.instructions_evicted = 0;
        self.instruction_trace_enabled = self.instruction_limit > 0;
    }

    /// Set the instruction-record byte budget (used by the next
    /// [`Self::start_instruction_trace`]).
    pub fn set_instruction_byte_limit(&mut self, bytes: usize) {
        self.instruction_byte_limit = bytes.min(MAX_INSTRUCTION_BYTES);
    }

    pub fn stop_instruction_trace(&mut self) {
        self.instruction_trace_enabled = false;
    }

    pub fn set_event_budget(&mut self, budget: Option<u64>) {
        self.event_budget = budget;
    }

    pub fn set_stop_on_exception(&mut self, stop: bool) {
        self.stop_on_exception = stop;
    }

    pub fn set_auto_module_detect(&mut self, detect: bool) {
        self.auto_module_detect = detect;
    }

    pub(crate) fn emit(
        &mut self,
        kind: EventKind,
        cpu: &Arm60,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
        pc: u32,
    ) {
        if self
            .event_budget
            .is_some_and(|budget| self.events_emitted >= budget)
        {
            self.events_dropped += 1;
            return;
        }
        let event = TraceEvent::new(
            self.sequence,
            kind,
            pc,
            cpu.stats.instructions,
            cpu.cycles,
            frame,
            cpu.mode.name().to_string(),
            cpu.cpsr,
            cpu.spsr,
            cpu.r,
            bios_crc32,
            media.clone(),
        );
        self.sequence += 1;
        self.events_emitted += 1;
        self.trace.push(event);
    }

    // ---- breakpoints and watchpoints -----------------------------------

    /// Add a breakpoint. Returns `None` when the cap is reached.
    pub fn add_breakpoint(
        &mut self,
        address: u32,
        condition: Option<BreakCondition>,
    ) -> Option<usize> {
        if self.breakpoints.len() >= MAX_BREAKPOINTS {
            return None;
        }
        self.breakpoints.push(Breakpoint {
            address,
            condition,
            enabled: true,
            hits: 0,
        });
        Some(self.breakpoints.len() - 1)
    }

    pub fn remove_breakpoint(&mut self, index: usize) -> bool {
        if index < self.breakpoints.len() {
            self.breakpoints.remove(index);
            true
        } else {
            false
        }
    }

    pub fn clear_breakpoints(&mut self) {
        self.breakpoints.clear();
    }

    /// Add a watchpoint. Returns `None` when the cap is reached.
    pub fn add_watchpoint(
        &mut self,
        address: u32,
        end_address: u32,
        access: WatchAccess,
        value: Option<u32>,
    ) -> Option<usize> {
        if self.watchpoints.len() >= MAX_WATCHPOINTS {
            return None;
        }
        self.watchpoints.push(Watchpoint {
            address,
            end_address: end_address.max(address),
            access,
            value,
            enabled: true,
            hits: 0,
        });
        Some(self.watchpoints.len() - 1)
    }

    pub fn remove_watchpoint(&mut self, index: usize) -> bool {
        if index < self.watchpoints.len() {
            self.watchpoints.remove(index);
            true
        } else {
            false
        }
    }

    pub fn clear_watchpoints(&mut self) {
        self.watchpoints.clear();
    }

    /// Add a value watch. Returns `None` when the cap is reached.
    pub fn add_value_watch(&mut self, value: u32, registers: bool, memory: bool) -> Option<usize> {
        self.add_value_watch_masked(value, registers, memory, 0xFFFF)
    }

    /// Add a value watch restricted to the registers selected by
    /// `register_mask` (bit 0 = r0).
    pub fn add_value_watch_masked(
        &mut self,
        value: u32,
        registers: bool,
        memory: bool,
        register_mask: u32,
    ) -> Option<usize> {
        if self.value_watches.len() >= MAX_VALUE_WATCHES {
            return None;
        }
        self.value_watches.push(ValueWatch {
            value,
            registers,
            register_mask: register_mask & 0xFFFF,
            memory,
            hits: 0,
        });
        Some(self.value_watches.len() - 1)
    }

    pub fn clear_value_watches(&mut self) {
        self.value_watches.clear();
    }

    /// Record (without stopping) every write in `[start, end]`.
    pub fn add_write_watch(&mut self, start: u32, end: u32) -> Option<usize> {
        if self.write_watches.len() >= MAX_WRITE_WATCHES {
            return None;
        }
        self.write_watches.push((start, end.max(start)));
        Some(self.write_watches.len() - 1)
    }

    pub fn clear_write_watches(&mut self) {
        self.write_watches.clear();
    }

    /// Register a module region.
    ///
    /// A module with the same base is replaced, but the replacement must not
    /// overlap any *other* registered region: the candidate is excluded from
    /// the overlap check and the replacement is committed atomically only
    /// after every check passes. A rejected registration leaves the old
    /// region untouched.
    pub fn add_module(
        &mut self,
        base: u32,
        size: u32,
        entry: u32,
        name: Option<String>,
        source: &str,
    ) -> ModuleRegistration {
        let span = size.max(4);
        let Some(base_end) = base.checked_add(span) else {
            return ModuleRegistration::Rejected {
                base,
                reason: "address overflow".to_string(),
            };
        };
        if entry < base || entry >= ADDRESS_SPACE_LIMIT {
            return ModuleRegistration::Rejected {
                base,
                reason: format!("entry 0x{entry:08x} is outside the module address space"),
            };
        }
        let candidate = self.modules.iter().position(|module| module.base == base);
        if let Some((_, other)) = self.modules.iter().enumerate().find(|(index, module)| {
            Some(*index) != candidate
                && base < module.base.saturating_add(module.size.max(4))
                && module.base < base_end
        }) {
            return ModuleRegistration::Rejected {
                base,
                reason: format!("overlaps module {} at 0x{:08x}", other.id, other.base),
            };
        }
        if candidate.is_none() && self.modules.len() >= MAX_MODULES {
            return ModuleRegistration::Rejected {
                base,
                reason: "module limit".to_string(),
            };
        }
        let id = self.next_module_id;
        self.next_module_id += 1;
        let module = ModuleRegion {
            id,
            generation: id,
            base,
            size,
            entry,
            name,
            source: source.to_string(),
            verified: source == "aif_dma" || source == "registered",
            entry_executed: false,
            entry_executions: 0,
        };
        match candidate {
            Some(index) => {
                let old = std::mem::replace(&mut self.modules[index], module.clone());
                self.current_module = None;
                ModuleRegistration::Replaced { old, new: module }
            }
            None => {
                self.modules.push(module.clone());
                ModuleRegistration::Added { module }
            }
        }
    }

    /// Remove the module registered at `base`.
    pub fn unload_module(&mut self, base: u32) -> Option<ModuleRegion> {
        let index = self.modules.iter().position(|module| module.base == base)?;
        Some(self.modules.remove(index))
    }

    /// Drop every module, reporting each unload. Used on reset and state
    /// restore, where the old regions may already have been overwritten.
    pub fn clear_modules_with_reason(
        &mut self,
        reason: &str,
        cpu: &Arm60,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
    ) {
        let modules: Vec<ModuleRegion> = std::mem::take(&mut self.modules);
        self.current_module = None;
        for module in modules {
            self.emit(
                EventKind::ModuleUnload {
                    base: module.base,
                    id: module.id,
                    reason: reason.to_string(),
                },
                cpu,
                frame,
                bios_crc32,
                media,
                module.entry,
            );
        }
    }

    pub fn clear_modules(&mut self) {
        self.modules.clear();
        self.current_module = None;
    }

    pub fn clear_stop(&mut self) {
        self.stop_reason = None;
    }

    pub fn stop_requested(&self) -> bool {
        self.stop_reason.is_some()
    }

    /// Number of SWI frames currently open.
    pub fn swi_frames_open(&self) -> usize {
        self.swi_stack.len()
    }

    /// Set the guest task identity used to disambiguate equal return PCs.
    /// Portfolio-specific task discovery belongs to the front end, not to the
    /// emulator: this is only the generic hook.
    pub fn set_task_identity(&mut self, task: Option<u64>) {
        self.current_task = task;
    }

    pub fn task_identity(&self) -> Option<u64> {
        self.current_task
    }

    pub fn trace_session(&self) -> u64 {
        self.trace_session
    }

    /// Discard every pending frame of a terminated task. A task switch alone
    /// must not discard frames; termination is an explicit event.
    pub fn terminate_task(&mut self, task: u64) {
        let mut index = 0;
        while index < self.swi_stack.len() {
            if self.swi_stack[index].task == Some(task) {
                self.swi_stack.remove(index);
                self.swi_stats.frames_discarded += 1;
                self.swi_stats.discarded_task_terminated += 1;
            } else {
                index += 1;
            }
        }
    }

    /// Snapshot of the open SWI frames (oldest first) for debugger clients.
    pub fn swi_frames(&self) -> Vec<SwiFrameInfo> {
        self.swi_stack
            .iter()
            .map(|swi| SwiFrameInfo {
                id: swi.id,
                number: swi.number,
                call_pc: swi.call_pc,
                return_pc: swi.return_pc,
                lr: swi.lr,
                cpsr: swi.cpsr,
                spsr: swi.spsr,
                caller_mode: swi.caller_mode.name().to_string(),
                depth: swi.depth,
                task: swi.task,
                session: swi.session,
            })
            .collect()
    }

    fn stop(&mut self, reason: StopReason) {
        if self.stop_reason.is_none() {
            self.stop_reason = Some(reason);
        }
    }

    /// Request exactly `count` more instructions (0 stops immediately).
    pub fn set_steps(&mut self, count: u64) {
        self.steps_remaining = Some(count.min(MAX_STEP_BUDGET));
        self.ignore_breakpoint_once = None;
        self.clear_stop();
    }

    /// Like [`Self::set_steps`], but the breakpoint at `pc` is ignored once.
    pub fn set_steps_at(&mut self, count: u64, pc: u32) {
        self.set_steps(count);
        self.ignore_breakpoint_once = Some(pc);
    }

    pub fn steps_remaining(&self) -> Option<u64> {
        self.steps_remaining
    }

    fn condition_matches(
        &self,
        condition: &BreakCondition,
        cpu: &Arm60,
        bus: &mut DeviceBus,
    ) -> bool {
        match condition {
            BreakCondition::RegisterEquals { register, value } => {
                cpu.r.get(*register as usize).copied() == Some(*value)
            }
            BreakCondition::MemoryEquals { address, value } => {
                if *address as u64 + 4 > ADDRESS_SPACE_LIMIT as u64 {
                    return false;
                }
                let read = (0..4).fold(0u32, |acc, i| {
                    (acc << 8) | bus.peek8(address.wrapping_add(i)) as u32
                });
                read == *value
            }
            BreakCondition::ModeIs { mode } => cpu.mode.name() == mode,
        }
    }

    // ---- per-step hooks ------------------------------------------------

    /// Called before the CPU executes an instruction.
    pub fn before_step(
        &mut self,
        cpu: &Arm60,
        bus: &mut DeviceBus,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
    ) {
        // Mirror write-trace ranges into the bus so direct RAM writes
        // (XBUS DMA, DMA8, MADAM CEL) are observed at range granularity.
        // Only resync when the set changes, to keep the per-step path cheap.
        let monitor_ranges: &[(u32, u32)] = if self.event_trace_enabled() {
            &self.write_watches
        } else {
            &[]
        };
        if bus.direct_write_watches.len() != monitor_ranges.len()
            || bus
                .direct_write_watches
                .iter()
                .zip(monitor_ranges)
                .any(|(current, &(start, end))| *current != (start, end.max(start)))
        {
            bus.enable_direct_write_watches(monitor_ranges);
        }
        let pc = cpu.pc();

        // 1. Observation that never stops: module entry transitions are
        // recorded during stepping too.
        self.check_module_entry(pc, cpu, frame, bios_crc32, media);

        // 2. Stop conditions, in documented priority order:
        //    step budget exhausted > breakpoint > value watch.
        if self.steps_remaining == Some(0) {
            self.stop(StopReason::StepLimit);
            return;
        }

        let ignore = self.ignore_breakpoint_once.take();
        // Under the boot ROM overlay the CPU executes at logical PCs below
        // ROM_BASE, while after-step trace events (SWI calls, instructions)
        // are reported at the ROM-aliased PC (logical + ROM_BASE; see
        // Machine::step_hooked). Accept a breakpoint registered in either
        // namespace so an address taken from a trace event matches the
        // instruction it names. The emitted breakpoint PC stays logical.
        // The alias is only meaningful inside the 1 MiB ROM window the
        // overlay actually maps (bus ROM reads mask to 1 MiB); beyond it
        // the aliased address would collide with MMIO space.
        let aliased_pc = if bus.rom_overlay && pc < 0x0010_0000 {
            pc.wrapping_add(ROM_BASE)
        } else {
            pc
        };
        for index in 0..self.breakpoints.len() {
            let breakpoint = &self.breakpoints[index];
            let address_matches = breakpoint.address == pc || breakpoint.address == aliased_pc;
            let ignored = ignore == Some(pc) || ignore == Some(aliased_pc);
            if !breakpoint.enabled || !address_matches || ignored {
                continue;
            }
            let matches = match &breakpoint.condition {
                Some(condition) => self.condition_matches(condition, cpu, bus),
                None => true,
            };
            if matches {
                self.breakpoints[index].hits += 1;
                self.emit(
                    EventKind::Breakpoint {
                        address: pc,
                        reason: "pc".to_string(),
                    },
                    cpu,
                    frame,
                    bios_crc32,
                    media,
                    pc,
                );
                self.stop(StopReason::Breakpoint { address: pc });
                return;
            }
        }

        for index in 0..self.value_watches.len() {
            let watch = &self.value_watches[index];
            if !watch.registers {
                continue;
            }
            if let Some(register) = cpu.r.iter().enumerate().position(|(index, value)| {
                watch.register_mask & (1 << index) != 0 && *value == watch.value
            }) {
                let value = watch.value;
                let location = format!("r{register}");
                self.value_watches[index].hits += 1;
                self.emit(
                    EventKind::ValueSeen {
                        value,
                        location: location.clone(),
                    },
                    cpu,
                    frame,
                    bios_crc32,
                    media,
                    pc,
                );
                self.stop(StopReason::ValueWatch { value, location });
                return;
            }
        }

        // 3. Consume one instruction of the step budget only when no other
        // condition stopped us; a breakpoint hit preserves the budget.
        if let Some(remaining) = self.steps_remaining {
            if remaining > 0 {
                self.steps_remaining = Some(remaining - 1);
            }
        }
    }

    /// Record that the instruction at `pc` retired inside a module region.
    fn note_module_execution(
        &mut self,
        pc: u32,
        cpu: &Arm60,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
    ) {
        let Some(index) = self.modules.iter().position(|module| {
            pc == module.entry
                || (pc >= module.base && pc.wrapping_sub(module.base) < module.size.max(4))
        }) else {
            return;
        };
        let module = &mut self.modules[index];
        module.entry_executions += 1;
        if module.entry_executed {
            return;
        }
        module.entry_executed = true;
        let (base, entry) = (module.base, module.entry);
        self.emit(
            EventKind::ModuleEntryExecuted { base, entry },
            cpu,
            frame,
            bios_crc32,
            media,
            pc,
        );
    }

    fn check_module_entry(
        &mut self,
        pc: u32,
        cpu: &Arm60,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
    ) {
        // An entry point may lie outside the declared image size, so match it
        // explicitly as well as the loaded span.
        let current = self.modules.iter().position(|m| {
            pc == m.entry || (pc >= m.base && pc.wrapping_sub(m.base) < m.size.max(4))
        });
        if current == self.current_module {
            return;
        }
        self.current_module = current;
        if let Some(index) = current {
            let base = self.modules[index].base;
            let kind = EventKind::ModuleEntry { base, entry: pc };
            self.emit(kind, cpu, frame, bios_crc32, media, pc);
        }
    }

    /// Called immediately after the CPU executed one instruction.
    #[allow(clippy::too_many_arguments)]
    pub fn after_step(
        &mut self,
        cpu: &mut Arm60,
        bus: &mut DeviceBus,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
        pc_before: u32,
        cpsr_before: u32,
        registers_before: [u32; 16],
        insn: u32,
        insn_valid: bool,
    ) {
        if self.instruction_trace_enabled && insn_valid {
            if self.instruction_trace.len() == self.instruction_limit {
                self.instruction_trace.pop_front();
                self.instructions_evicted += 1;
            }
            self.instruction_trace.push_back(InstructionRecord::new(
                pc_before,
                cpsr_before,
                insn,
                registers_before,
            ));
        }

        let events: Vec<CpuEventKind> = cpu.drain_events().into_iter().map(|e| e.kind).collect();
        self.handle_cpu_events(&events, bus, cpu, frame, bios_crc32, media, pc_before);

        if insn_valid {
            self.note_module_execution(pc_before, cpu, frame, bios_crc32, media);
        }

        for event in bus.take_step_events() {
            match event {
                BusEvent::Access {
                    op,
                    address,
                    value,
                    width,
                    old_value,
                } => {
                    if address >= 0x0300_0000 {
                        self.emit(
                            EventKind::Mmio { op, address, value },
                            cpu,
                            frame,
                            bios_crc32,
                            media,
                            pc_before,
                        );
                        if op == 1 && (0x0340_0500..=0x0340_053F).contains(&address) {
                            self.emit(
                                EventKind::XbusSelect {
                                    device: value & 0x0F,
                                },
                                cpu,
                                frame,
                                bios_crc32,
                                media,
                                pc_before,
                            );
                        }
                        if (crate::bus::NVRAM_BASE..crate::bus::NVRAM_BASE + 0x4_0000)
                            .contains(&address)
                        {
                            self.emit(
                                EventKind::Nvram {
                                    op: if op == 0 { "read" } else { "write" }.to_string(),
                                    address,
                                    value,
                                },
                                cpu,
                                frame,
                                bios_crc32,
                                media,
                                pc_before,
                            );
                        }
                    }
                    // CR-R4-08: word accesses ignore address bits [1:0], so
                    // the bytes actually changed start at the effective
                    // address (same address `old_value` was captured from),
                    // not the requested address recorded in the bus event.
                    let effective = crate::bus::effective_access_address(address, width);
                    let access_end = effective.saturating_add(width.saturating_sub(1) as u32);
                    let mut watched = Vec::new();
                    for watch in &mut self.watchpoints {
                        if !watch.enabled
                            || access_end < watch.address
                            || effective > watch.end_address
                            || !watch.access.matches(op)
                        {
                            continue;
                        }
                        if let Some(value_filter) = watch.value {
                            if op == 1 && value_filter != value {
                                continue;
                            }
                        }
                        watch.hits += 1;
                        watched.push(watch.access.as_str().to_string());
                    }
                    if op == 1
                        && self
                            .write_watches
                            .iter()
                            .any(|(start, end)| effective <= *end && access_end >= *start)
                    {
                        self.emit(
                            EventKind::MemoryWrite {
                                address: effective,
                                value,
                                width,
                                old_value,
                            },
                            cpu,
                            frame,
                            bios_crc32,
                            media,
                            pc_before,
                        );
                        if effective != address {
                            self.emit(
                                EventKind::Marker {
                                    label: format!(
                                        "unaligned_write:requested=0x{address:08x}:effective=0x{effective:08x}"
                                    ),
                                },
                                cpu,
                                frame,
                                bios_crc32,
                                media,
                                pc_before,
                            );
                        }
                    }
                    for access in watched {
                        self.stop(StopReason::Watchpoint {
                            address: effective,
                            value,
                            access: access.clone(),
                        });
                        self.emit(
                            EventKind::Watchpoint {
                                address: effective,
                                value,
                                access,
                            },
                            cpu,
                            frame,
                            bios_crc32,
                            media,
                            pc_before,
                        );
                    }
                    if op == 1 {
                        let mut hits = 0u32;
                        for watch in &mut self.value_watches {
                            if watch.memory && watch.value == value {
                                watch.hits += 1;
                                hits += 1;
                            }
                        }
                        for _ in 0..hits {
                            let location = format!("memory@0x{effective:08x}");
                            self.stop(StopReason::ValueWatch {
                                value,
                                location: location.clone(),
                            });
                            self.emit(
                                EventKind::ValueSeen { value, location },
                                cpu,
                                frame,
                                bios_crc32,
                                media,
                                pc_before,
                            );
                        }
                        if width == 0 {
                            // Width is always recorded; keep the field used.
                        }
                    }
                }
                BusEvent::Dma { address, length } => {
                    self.emit(
                        EventKind::Dma { address, length },
                        cpu,
                        frame,
                        bios_crc32,
                        media,
                        pc_before,
                    );
                    if self.auto_module_detect {
                        self.scan_aif(bus, address, length, cpu, frame, bios_crc32, media);
                    }
                }
                BusEvent::DirectWrite {
                    source,
                    address,
                    length,
                } => {
                    // CR-R4-07: one narrow observation per overlapping
                    // monitored range, never one event per DMA byte.
                    // For precise DMA8/XBUS ranges, `MemoryWrite` keeps
                    // address-filtered tracing working. A MADAM CEL range is
                    // only a bounding box of scattered pixels, so emitting a
                    // concrete MemoryWrite there would claim a possibly
                    // untouched byte changed; its marker is the honest signal.
                    if source != "madam_cel_bbox" {
                        // Direct writes always target RAM; peek8 could read
                        // the boot ROM overlay instead.
                        let byte = bus.ram.get(address as usize).copied().unwrap_or(0) as u32;
                        self.emit(
                            EventKind::MemoryWrite {
                                address,
                                value: byte,
                                width: 1,
                                old_value: None,
                            },
                            cpu,
                            frame,
                            bios_crc32,
                            media,
                            pc_before,
                        );
                    }
                    self.emit(
                        EventKind::Marker {
                            label: format!(
                                "direct_ram_write:{source}@0x{address:08x}+0x{length:x}"
                            ),
                        },
                        cpu,
                        frame,
                        bios_crc32,
                        media,
                        pc_before,
                    );
                }
            }
        }

        for event in bus.cdrom.take_events() {
            let kind = cd_trace_kind(event);
            self.emit(kind, cpu, frame, bios_crc32, media, pc_before);
        }

        if self.steps_remaining == Some(0) {
            self.stop(StopReason::StepLimit);
        }
    }

    /// Discard debugger continuity across a machine reset.
    ///
    /// Open SWI frames can never return after a reset, so they are reported as
    /// discarded instead of being paired with a later return.
    pub fn on_reset(
        &mut self,
        cpu: &Arm60,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
        reason: &str,
    ) {
        self.discard_swi_frames(&format!("reset ({reason})"), cpu, frame, bios_crc32, media);
        self.clear_modules_with_reason("reset", cpu, frame, bios_crc32, media);
        self.stop_reason = None;
        self.steps_remaining = None;
    }

    /// Discard every open SWI frame, reporting each one as `swi_discarded`.
    ///
    /// Used wherever execution is discontinuous (reset, save-state restore):
    /// a frame from before the discontinuity can never return, and pairing it
    /// with a later return would attribute another context's number/value.
    ///
    /// The emitted event's register snapshot is `cpu`, the state at the
    /// discontinuity. On restore that is the restored state, not the state
    /// the discarded frame ran in; `call_pc` and the frame fields identify
    /// the old context.
    pub fn discard_swi_frames(
        &mut self,
        reason: &str,
        cpu: &Arm60,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
    ) {
        let frames: Vec<SwiFrame> = std::mem::take(&mut self.swi_stack);
        self.trace_session = self.trace_session.wrapping_add(1);
        for swi in frames {
            self.swi_frames_discarded += 1;
            self.swi_stats.frames_discarded += 1;
            if reason == "state restore" {
                self.swi_stats.discarded_state_restore += 1;
            } else if reason.starts_with("reset") {
                self.swi_stats.discarded_reset += 1;
            } else {
                self.swi_stats.discarded_other += 1;
            }
            self.emit(
                EventKind::SwiDiscarded {
                    id: swi.id,
                    number: swi.number,
                    reason: format!("session boundary ({reason})"),
                },
                cpu,
                frame,
                bios_crc32,
                media,
                swi.call_pc,
            );
        }
    }

    /// Apply CPU events (exception entry/return, mode changes) to the trace.
    ///
    /// Public so tooling and tests can feed a reconstructed event stream; the
    /// machine calls it from [`Debugger::after_step`].
    #[allow(clippy::too_many_arguments)]
    pub fn handle_cpu_events(
        &mut self,
        events: &[CpuEventKind],
        bus: &DeviceBus,
        cpu: &Arm60,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
        pc_before: u32,
    ) {
        for event in events {
            match *event {
                CpuEventKind::Exception {
                    exception,
                    vector,
                    from_mode,
                    to_mode,
                    lr,
                    spsr,
                    swi_number,
                } => {
                    let kind = match exception {
                        ExceptionKind::Swi => {
                            let number = swi_number.unwrap_or(0);
                            let args = [cpu.r[0], cpu.r[1], cpu.r[2], cpu.r[3]];
                            let id = self.next_swi_id;
                            self.next_swi_id += 1;
                            if self.swi_stack.len() >= MAX_SWI_FRAMES {
                                if let Some(old) = self.swi_stack.first().cloned() {
                                    self.swi_stack.remove(0);
                                    self.swi_frames_discarded += 1;
                                    self.swi_stats.frames_discarded += 1;
                                    self.swi_stats.discarded_capacity_limit += 1;
                                    self.emit(
                                        EventKind::SwiDiscarded {
                                            id: old.id,
                                            number: old.number,
                                            reason: "frame limit".to_string(),
                                        },
                                        cpu,
                                        frame,
                                        bios_crc32,
                                        media,
                                        pc_before,
                                    );
                                }
                            }
                            self.swi_stats.frames_created += 1;
                            let depth = self.swi_stack.len() as u32 + 1;
                            self.swi_stack.push(SwiFrame {
                                id,
                                number,
                                call_pc: lr.wrapping_sub(4),
                                return_pc: lr,
                                lr,
                                cpsr: spsr,
                                spsr,
                                caller_mode: from_mode,
                                depth: depth as usize,
                                task: self.current_task,
                                session: self.trace_session,
                            });
                            EventKind::SwiCall {
                                id,
                                number,
                                args,
                                depth,
                            }
                        }
                        ExceptionKind::Irq => EventKind::Irq {
                            cause: interrupt_cause(bus),
                        },
                        ExceptionKind::Fiq => EventKind::Fiq {
                            cause: interrupt_cause(bus),
                        },
                        other => EventKind::Exception {
                            exception: other.name().to_string(),
                            vector,
                            from_mode: from_mode.name().to_string(),
                            to_mode: to_mode.name().to_string(),
                        },
                    };
                    let cause = match &kind {
                        EventKind::Irq { cause } | EventKind::Fiq { cause } => Some(*cause),
                        _ => None,
                    };
                    self.emit(kind, cpu, frame, bios_crc32, media, pc_before);
                    if let Some(cause) = cause {
                        // VINT0/VINT1 are the CLIO timer interrupts; the
                        // pending bits identify which one fired.
                        for (index, bit) in [
                            (0u8, replay3do_clio::INT_VINT0),
                            (1u8, replay3do_clio::INT_VINT1),
                        ] {
                            if cause & bit != 0 {
                                self.emit(
                                    EventKind::Timer { index, cause },
                                    cpu,
                                    frame,
                                    bios_crc32,
                                    media,
                                    pc_before,
                                );
                            }
                        }
                    }
                    if self.stop_on_exception {
                        self.stop(StopReason::Exception {
                            exception: exception.name().to_string(),
                        });
                    }
                }
                CpuEventKind::Return {
                    from_mode,
                    to_mode,
                    pc,
                    ..
                } => {
                    self.emit(
                        EventKind::ExceptionReturn {
                            from_mode: from_mode.name().to_string(),
                            to_mode: to_mode.name().to_string(),
                        },
                        cpu,
                        frame,
                        bios_crc32,
                        media,
                        pc_before,
                    );
                    if from_mode == Mode::Supervisor {
                        let open = self.swi_stack.len();
                        let mut candidates: Vec<usize> = (0..open)
                            .filter(|index| {
                                let swi = &self.swi_stack[*index];
                                swi.return_pc == pc && swi.caller_mode == to_mode
                            })
                            .collect();
                        if self.current_task.is_some() {
                            let before = candidates.len();
                            candidates.retain(|index| {
                                match (self.swi_stack[*index].task, self.current_task) {
                                    (Some(frame_task), Some(task)) => frame_task == task,
                                    _ => true,
                                }
                            });
                            if candidates.is_empty() && before > 0 {
                                self.swi_stats.returns_task_mismatch += before as u64;
                            }
                        }
                        if candidates.len() == 1 {
                            let index = candidates[0];
                            let swi = self.swi_stack.remove(index);
                            let context_verified =
                                self.current_task.is_some() && swi.task.is_some();
                            if context_verified {
                                self.swi_stats.returns_exact += 1;
                            } else {
                                self.swi_stats.returns_context_unverified += 1;
                            }
                            self.swi_stats.frames_completed += 1;
                            self.emit(
                                EventKind::SwiReturn {
                                    id: swi.id,
                                    number: swi.number,
                                    value: cpu.r[0],
                                    context_verified,
                                },
                                cpu,
                                frame,
                                bios_crc32,
                                media,
                                pc,
                            );
                        } else {
                            if candidates.len() > 1 {
                                self.swi_stats.returns_ambiguous += 1;
                                self.swi_returns_ambiguous += 1;
                            } else {
                                self.swi_stats.returns_unmatched += 1;
                                self.swi_returns_unmatched += 1;
                            }
                            self.emit(
                                EventKind::SwiUnmatched {
                                    return_pc: pc,
                                    to_mode: to_mode.name().to_string(),
                                    open_frames: open as u32,
                                },
                                cpu,
                                frame,
                                bios_crc32,
                                media,
                                pc,
                            );
                        }
                    }
                }
                CpuEventKind::ModeChange { from, to } => {
                    self.emit(
                        EventKind::ModeChange {
                            from: from.name().to_string(),
                            to: to.name().to_string(),
                        },
                        cpu,
                        frame,
                        bios_crc32,
                        media,
                        pc_before,
                    );
                }
            }
        }
    }

    /// Look for an AIF header inside a DMA target range and register it.
    #[allow(clippy::too_many_arguments)]
    fn scan_aif(
        &mut self,
        bus: &mut DeviceBus,
        address: u32,
        length: u32,
        cpu: &Arm60,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
    ) {
        // XBUS DMA targets are word-aligned DRAM addresses. Reject anything
        // outside that window before arithmetic, so no wrap can reach a read.
        const MAX_SCAN_BYTES: u32 = 0x10_0000;
        if !(0x14..=MAX_SCAN_BYTES).contains(&length) {
            return;
        }
        if !address.is_multiple_of(4) || address >= DRAM_SIZE as u32 {
            return;
        }
        let Some(end) = address.checked_add(length) else {
            return;
        };
        let end = end.min(DRAM_SIZE as u32);
        if end.saturating_sub(address) < 0x14 {
            return;
        }
        let Some(mut candidate) = address.checked_add(0x10) else {
            return;
        };
        let max_candidates = MAX_SCAN_BYTES / 4;
        let mut scanned = 0u32;
        while candidate.checked_add(4).is_some_and(|next| next <= end) && scanned < max_candidates {
            scanned += 1;
            let base = candidate - 0x10;
            // The whole AIF header must be readable inside DRAM.
            let header_fits = base
                .checked_add(AIF_HEADER_WINDOW)
                .is_some_and(|header_end| header_end <= DRAM_SIZE as u32);
            if header_fits {
                let word = (0..4).fold(0u32, |acc, i| (acc << 8) | bus.peek8(candidate + i) as u32);
                if word == replay3do_trace::AIF_MAGIC {
                    self.register_aif(bus, base, end, cpu, frame, bios_crc32, media);
                }
            }
            candidate = match candidate.checked_add(4) {
                Some(next) => next,
                None => break,
            };
        }
    }

    /// Validate and register one AIF header, rejecting duplicates and
    /// overlapping images.
    fn register_aif(
        &mut self,
        bus: &mut DeviceBus,
        base: u32,
        limit_end: u32,
        cpu: &Arm60,
        frame: u64,
        bios_crc32: u32,
        media: &Option<String>,
    ) {
        if self.modules.len() >= MAX_MODULES {
            return;
        }
        let mut header = Vec::with_capacity(AIF_HEADER_WINDOW as usize);
        for i in 0..AIF_HEADER_WINDOW {
            header.push(bus.peek8(base + i));
        }
        let Some(parsed) = AifHeader::parse(base, &header) else {
            return;
        };
        // Structural sanity: a real image contains its header and entry.
        if parsed.image_size < replay3do_trace::aif::AIF_HEADER_SIZE
            || parsed.image_size > DRAM_SIZE as u32
        {
            return;
        }
        let Some(image_end) = base.checked_add(parsed.image_size) else {
            return;
        };
        if image_end > DRAM_SIZE as u32 {
            return;
        }
        // The declared image must fit in the DMA range that produced it.
        // A one-sector staging copy in front of a multi-sector module would
        // otherwise be registered as a complete module and emit a false
        // module-entry event for an entry that belongs to the final copy.
        if image_end > limit_end {
            return;
        }
        // The declared image size does not always cover the entry point
        // (observed with the 3DO operamath module, whose entry lies beyond
        // +0x14). The entry must be a plausible DRAM address instead.
        if !parsed.entry.is_multiple_of(4)
            || parsed.entry < base
            || parsed.entry >= DRAM_SIZE as u32
        {
            return;
        }
        match self.add_module(
            base,
            parsed.image_size,
            parsed.entry,
            parsed.name.clone(),
            "aif_dma",
        ) {
            ModuleRegistration::Added { module } => {
                self.emit(
                    EventKind::ModuleLoad {
                        base: module.base,
                        entry: module.entry,
                        name: module.name,
                    },
                    cpu,
                    frame,
                    bios_crc32,
                    media,
                    base,
                );
            }
            ModuleRegistration::Replaced { old, new } => {
                self.emit(
                    EventKind::ModuleUnload {
                        base: old.base,
                        id: old.id,
                        reason: "reloaded".to_string(),
                    },
                    cpu,
                    frame,
                    bios_crc32,
                    media,
                    old.base,
                );
                self.emit(
                    EventKind::ModuleLoad {
                        base: new.base,
                        entry: new.entry,
                        name: new.name,
                    },
                    cpu,
                    frame,
                    bios_crc32,
                    media,
                    new.base,
                );
            }
            ModuleRegistration::Rejected { .. } => {}
        }
    }

    // ---- queries -------------------------------------------------------

    /// Retained structured events matching an optional filter.
    pub fn query_events(
        &self,
        filter: &TraceFilter,
        limit: usize,
        after_sequence: Option<u64>,
    ) -> Vec<&TraceEvent> {
        self.trace
            .iter()
            .filter(|event| after_sequence.is_none_or(|seq| event.sequence > seq))
            .filter(|event| filter.allows(event))
            .take(limit)
            .collect()
    }

    /// Read and disassemble guest memory without changing device state.
    ///
    /// The whole requested range is validated before any read: alignment,
    /// 32-bit overflow, address-space limit and the 256-instruction cap.
    /// Reads use [`DeviceBus::peek8`], which never consumes FIFOs or changes
    /// device registers.
    pub fn disassemble(
        &mut self,
        bus: &mut DeviceBus,
        address: u32,
        count: usize,
    ) -> Result<Vec<String>, DebuggerError> {
        if count == 0 || count > MAX_DISASSEMBLY {
            return Err(DebuggerError::Count {
                count,
                max: MAX_DISASSEMBLY,
            });
        }
        if !address.is_multiple_of(4) {
            return Err(DebuggerError::Alignment { address });
        }
        let length = (count as u64) * 4;
        let end = address as u64 + length;
        if end > ADDRESS_SPACE_LIMIT as u64 {
            return Err(DebuggerError::AddressRange { address, length });
        }
        let mut bytes = Vec::with_capacity(length as usize);
        for i in 0..length as u32 {
            bytes.push(bus.peek8(address + i));
        }
        Ok(replay3do_trace::disasm::disassemble_block(&bytes, address))
    }
}

/// Project a device-level CD event onto the structured trace model.
///
/// Units are explicit: sector counts are never bytes and FIFO occupancy is
/// never a sector count.
fn cd_trace_kind(event: crate::cdrom::CdEvent) -> EventKind {
    use crate::cdrom::CdEvent;
    let mut kind = EventKind::CdTrace {
        request: 0,
        event: event.name().to_string(),
        command: None,
        lba: None,
        sectors: None,
        sector_size: None,
        queued_bytes: None,
        remaining_sectors: None,
        status: None,
        cause: None,
        generation: None,
    };
    let EventKind::CdTrace {
        request,
        command,
        lba,
        sectors,
        sector_size,
        queued_bytes,
        remaining_sectors,
        status,
        cause,
        generation,
        ..
    } = &mut kind
    else {
        unreachable!()
    };
    match event {
        CdEvent::CommandByte { request: id, value } => {
            *request = id;
            *command = Some(value as u32);
        }
        CdEvent::PacketComplete {
            request: id,
            command: c,
        } => {
            *request = id;
            *command = Some(c as u32);
        }
        CdEvent::CommandAccepted {
            request: id,
            command: c,
            ..
        } => {
            *request = id;
            *command = Some(c as u32);
        }
        CdEvent::ReadBegin {
            request: id,
            lba: l,
            sectors: n,
            sector_size: sz,
        } => {
            *request = id;
            *command = Some(0x10);
            *lba = Some(l);
            *sectors = Some(n);
            *sector_size = Some(sz);
        }
        CdEvent::SectorReady {
            request: id,
            lba: l,
            queued_bytes: q,
            remaining_sectors: rem,
        } => {
            *request = id;
            *command = Some(0x10);
            *lba = Some(l);
            *queued_bytes = Some(q);
            *remaining_sectors = Some(rem);
            *sector_size = Some(crate::cdrom::SECTOR_SIZE);
        }
        CdEvent::FifoDrained {
            request: id,
            lba: l,
        } => {
            *request = id;
            *command = Some(0x10);
            *lba = Some(l);
        }
        CdEvent::ReadError {
            request: id,
            status: st,
        } => {
            *request = id;
            *status = Some(st);
        }
        CdEvent::Abort { request: id } => {
            *request = id;
        }
        CdEvent::Interrupt {
            request: id,
            cause: ca,
            ..
        } => {
            *request = id;
            *cause = Some(ca);
        }
        CdEvent::MaskChanged { request: id, poll } => {
            *request = id;
            *status = Some(poll);
        }
        CdEvent::Reset { generation: g } => {
            *generation = Some(g);
        }
        CdEvent::DiscChange {
            inserted,
            generation: g,
        } => {
            *generation = Some(g);
            *status = Some(inserted as u32);
        }
    }
    kind
}

fn interrupt_cause(bus: &DeviceBus) -> u32 {
    use replay3do_clio::{REG_INT0_PENDING, REG_INT1_PENDING};
    bus.clio.peek_raw(REG_INT0_PENDING) | (bus.clio.peek_raw(REG_INT1_PENDING) << 8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bios::BiosImage;
    use crate::nvram::Nvram;
    use replay3do_clio::Clio;
    use replay3do_media::MediaManager;

    fn bus() -> DeviceBus {
        DeviceBus::new(
            BiosImage::absent(),
            MediaManager::new(replay3do_media::SwapPolicy::AutoReset),
            Nvram::new(),
        )
    }

    fn cpu() -> Arm60 {
        let mut cpu = Arm60::new();
        cpu.r[0] = 0x1234;
        cpu.r[15] = 0x100;
        cpu
    }

    #[test]
    fn memory_map_is_ordered_and_non_overlapping_in_the_main_regions() {
        let map = memory_map();
        for region in &map {
            assert!(region.start <= region.end, "{region:?}");
        }
        let dram = map.iter().find(|r| r.name == "dram").unwrap();
        let vram = map.iter().find(|r| r.name == "vram").unwrap();
        assert_eq!(dram.end + 1, vram.start);
    }

    #[test]
    fn breakpoint_stops_on_pc() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let cpu = cpu();
        debugger.add_breakpoint(0x100, None);
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert_eq!(
            debugger.stop_reason,
            Some(StopReason::Breakpoint { address: 0x100 })
        );
    }

    #[test]
    fn conditional_breakpoint_checks_a_register() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let cpu = cpu();
        debugger.add_breakpoint(
            0x100,
            Some(BreakCondition::RegisterEquals {
                register: 0,
                value: 0x1234,
            }),
        );
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert!(debugger.stop_requested());
        debugger.clear_stop();
        debugger.breakpoints[0].condition = Some(BreakCondition::RegisterEquals {
            register: 0,
            value: 0x9999,
        });
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert!(!debugger.stop_requested());
    }

    #[test]
    fn step_budget_ignores_the_starting_breakpoint_then_stops() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.add_breakpoint(0x100, None);
        debugger.set_steps_at(2, 0x100);
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert!(!debugger.stop_requested(), "stepping off a breakpoint");
        assert_eq!(debugger.steps_remaining(), Some(1));
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        assert!(!debugger.stop_requested());
        // The same breakpoint still fires on a later visit.
        let mut cpu2 = Arm60::new();
        cpu2.r[15] = 0x100;
        debugger.before_step(&cpu2, &mut bus, 0, 0, &None);
        assert!(matches!(
            debugger.stop_reason,
            Some(StopReason::Breakpoint { .. })
        ));
        assert_eq!(debugger.steps_remaining(), Some(1), "budget preserved");
        debugger.clear_stop();
        debugger.ignore_breakpoint_once = Some(0x100);
        debugger.before_step(&cpu2, &mut bus, 0, 0, &None);
        debugger.after_step(
            &mut cpu2, &mut bus, 0, 0, &None, 0x104, 0x13, [0; 16], 0, true,
        );
        assert_eq!(debugger.stop_reason, Some(StopReason::StepLimit));
    }

    #[test]
    fn watchpoint_matches_range_access_and_value() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        bus.enable_step_events(16);
        debugger.add_watchpoint(0x200, 0x2FF, WatchAccess::Write, Some(0xAB));
        bus.step_events.push(BusEvent::Access {
            op: 1,
            address: 0x210,
            value: 0xAB,
            width: 4,
            old_value: None,
        });
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        assert_eq!(
            debugger.stop_reason,
            Some(StopReason::Watchpoint {
                address: 0x210,
                value: 0xAB,
                access: "write".into()
            })
        );
    }

    #[test]
    fn watchpoint_matches_an_overlapping_multi_byte_access() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        bus.enable_step_events(16);
        debugger.add_watchpoint(0x202, 0x203, WatchAccess::Write, None);
        bus.step_events.push(BusEvent::Access {
            op: 1,
            address: 0x200,
            value: 0x11223344,
            width: 4,
            old_value: None,
        });
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        assert!(matches!(
            debugger.stop_reason,
            Some(StopReason::Watchpoint { address: 0x200, .. })
        ));
    }

    #[test]
    fn write_watch_records_without_stopping() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.start_event_trace(64, TraceFilter::default());
        debugger.add_write_watch(0x300, 0x3FF);
        bus.enable_step_events(16);
        bus.step_events.push(BusEvent::Access {
            op: 1,
            address: 0x304,
            value: 0xAB,
            width: 4,
            old_value: Some(0x12345678),
        });
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        assert!(!debugger.stop_requested());
        let event = debugger
            .trace
            .iter()
            .find(|event| matches!(event.kind, EventKind::MemoryWrite { .. }))
            .unwrap();
        match event.kind {
            EventKind::MemoryWrite {
                address,
                value,
                old_value,
                ..
            } => {
                assert_eq!(address, 0x304);
                assert_eq!(value, 0xAB);
                assert_eq!(old_value, Some(0x12345678));
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn unaligned_word_write_matches_effective_range_and_reports_requested() {
        // CR-R4-08: write32(0x2002) changes [0x2000..0x2004), which is also
        // where old_value comes from. Watch matching and the MemoryWrite event
        // must use that effective range, with a marker for the requested one.
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.start_event_trace(64, TraceFilter::default());
        debugger.add_write_watch(0x2000, 0x2003);
        debugger.add_write_watch(0x360c0, 0x360cf);
        debugger.add_watchpoint(0x2000, 0x2003, WatchAccess::Write, None);
        debugger.add_value_watch(0x1122_3344, false, true);
        bus.enable_step_events(16);
        bus.step_events.push(BusEvent::Access {
            op: 1,
            address: 0x2002,
            value: 0x1122_3344,
            width: 4,
            old_value: Some(0xCAFE_BABE),
        });
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        let writes: Vec<_> = debugger
            .trace
            .iter()
            .filter(|e| matches!(e.kind, EventKind::MemoryWrite { .. }))
            .collect();
        assert_eq!(writes.len(), 1);
        match writes[0].kind {
            EventKind::MemoryWrite {
                address,
                value,
                width,
                old_value,
            } => {
                assert_eq!(address, 0x2000);
                assert_eq!(value, 0x1122_3344);
                assert_eq!(width, 4);
                assert_eq!(old_value, Some(0xCAFE_BABE));
            }
            _ => unreachable!(),
        }
        assert!(debugger.trace.iter().any(|e| matches!(
            &e.kind,
            EventKind::Marker { label }
                if label == "unaligned_write:requested=0x00002002:effective=0x00002000"
        )));
        assert_eq!(
            debugger.stop_reason,
            Some(StopReason::Watchpoint {
                address: 0x2000,
                value: 0x1122_3344,
                access: "write".into(),
            })
        );
        assert!(debugger.trace.iter().any(|e| matches!(
            &e.kind,
            EventKind::ValueSeen { location, .. }
                if location == "memory@0x00002000"
        )));

        // A watch on bytes beyond the effective range (but inside the
        // requested unaligned word range) must not be notified.
        debugger.clear_stop();
        debugger.trace.clear();
        debugger.clear_watchpoints();
        debugger.clear_write_watches();
        debugger.add_write_watch(0x2004, 0x2005);
        bus.step_events.push(BusEvent::Access {
            op: 1,
            address: 0x2002,
            value: 0x1122_3344,
            width: 4,
            old_value: Some(0xCAFE_BABE),
        });
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        assert!(!debugger
            .trace
            .iter()
            .any(|e| matches!(e.kind, EventKind::MemoryWrite { .. })));
    }

    #[test]
    fn direct_ram_write_observation_reports_source_and_range_without_stopping() {
        // CR-R4-07: direct writes (DMA8 / XBUS / MADAM) overlapping a
        // write-trace range are observed once per overlap, without stopping
        // the machine or logging every byte.
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.start_event_trace(64, TraceFilter::default());
        debugger.add_write_watch(0x26bc0, 0x26bcf);
        debugger.add_write_watch(0x360c0, 0x360cf);
        bus.enable_step_events(16);
        bus.enable_direct_write_watches(&[(0x26bc0, 0x26bcf), (0x360c0, 0x360cf)]);
        bus.ram[0x26bc0] = 0x5A;
        bus.step_events.push(BusEvent::DirectWrite {
            source: "dma8",
            address: 0x26bc0,
            length: 0x10,
        });
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        assert!(!debugger.stop_requested());
        let writes: Vec<_> = debugger
            .trace
            .iter()
            .filter(|e| matches!(e.kind, EventKind::MemoryWrite { .. }))
            .collect();
        assert_eq!(writes.len(), 1);
        match writes[0].kind {
            EventKind::MemoryWrite {
                address,
                value,
                width,
                ..
            } => {
                assert_eq!(address, 0x26bc0);
                assert_eq!(value, 0x5A, "post-write byte at overlap start");
                assert_eq!(width, 1);
            }
            _ => unreachable!(),
        }
        assert!(debugger.trace.iter().any(|e| matches!(
            &e.kind,
            EventKind::Marker { label }
                if label == "direct_ram_write:dma8@0x00026bc0+0x10"
        )));

        debugger.clear_stop();
        debugger.trace.clear();
        bus.step_events.push(BusEvent::DirectWrite {
            source: "madam_cel_bbox",
            address: 0x26bc0,
            length: 0x10,
        });
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        assert!(!debugger
            .trace
            .iter()
            .any(|e| matches!(e.kind, EventKind::MemoryWrite { .. })));
        assert!(debugger.trace.iter().any(|e| matches!(
            &e.kind,
            EventKind::Marker { label }
                if label == "direct_ram_write:madam_cel_bbox@0x00026bc0+0x10"
        )));
    }

    #[test]
    fn step_zero_one_and_many() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let cpu = cpu();

        debugger.set_steps(0);
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert_eq!(debugger.stop_reason, Some(StopReason::StepLimit));

        debugger.clear_stop();
        debugger.set_steps(1);
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert!(!debugger.stop_requested());
        assert_eq!(debugger.steps_remaining(), Some(0));
        debugger.after_step(
            &mut cpu.clone(),
            &mut bus,
            0,
            0,
            &None,
            0,
            0,
            [0; 16],
            0,
            true,
        );
        assert_eq!(debugger.stop_reason, Some(StopReason::StepLimit));

        debugger.clear_stop();
        debugger.set_steps(3);
        for _ in 0..3 {
            debugger.before_step(&cpu, &mut bus, 0, 0, &None);
            let mut stepped = cpu.clone();
            debugger.after_step(&mut stepped, &mut bus, 0, 0, &None, 0, 0, [0; 16], 0, true);
        }
        assert_eq!(debugger.stop_reason, Some(StopReason::StepLimit));
    }

    #[test]
    fn module_entry_is_observed_while_stepping() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.start_event_trace(16, TraceFilter::default());
        debugger.add_module(0x1000, 0x100, 0x1040, None, "test");
        cpu.r[15] = 0x1040;
        debugger.set_steps(5);
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert!(!debugger.stop_requested());
        assert!(debugger
            .trace
            .iter()
            .any(|event| matches!(event.kind, EventKind::ModuleEntry { .. })));
    }

    #[test]
    fn value_watch_still_fires_while_stepping() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let cpu = cpu();
        debugger.add_value_watch(0x1234, true, false);
        debugger.set_steps(5);
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert!(matches!(
            debugger.stop_reason,
            Some(StopReason::ValueWatch { .. })
        ));
        assert_eq!(debugger.steps_remaining(), Some(5), "budget preserved");
    }

    #[test]
    fn cd_packet_produces_request_correlated_semantic_events() {
        use replay3do_cpu::Bus;
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.start_event_trace(128, TraceFilter::default());
        bus.cdrom.enable_events(256);
        for byte in [0u8, 0, 0, 0, 0, 0, 0] {
            bus.write8(crate::bus::CLIO_BASE + 0x580, byte as u32);
        }
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        let traces: Vec<(u64, String)> = debugger
            .trace
            .iter()
            .filter_map(|event| match &event.kind {
                EventKind::CdTrace { request, event, .. } => Some((*request, event.clone())),
                _ => None,
            })
            .collect();
        assert!(!traces.is_empty());
        assert!(traces.iter().all(|(request, _)| *request == 1));
        assert!(traces.iter().any(|(_, event)| event == "packet_complete"));
        assert!(traces.iter().any(|(_, event)| event == "command_accepted"));
    }

    #[test]
    fn module_reload_replaces_and_overlap_is_rejected() {
        let mut debugger = Debugger::new();
        let first = debugger.add_module(0x1000, 0x100, 0x1040, Some("a".into()), "aif_dma");
        assert!(matches!(first, ModuleRegistration::Added { .. }));
        let second = debugger.add_module(0x1000, 0x200, 0x1080, Some("b".into()), "aif_dma");
        match second {
            ModuleRegistration::Replaced { old, new } => {
                assert_eq!(old.id, 0);
                assert_eq!(new.id, 1);
                assert_eq!(new.entry, 0x1080);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(debugger.modules.len(), 1);
        let overlap = debugger.add_module(0x1100, 0x100, 0x1140, None, "aif_dma");
        assert!(matches!(overlap, ModuleRegistration::Rejected { .. }));
        assert_eq!(debugger.modules.len(), 1);
        assert!(debugger.unload_module(0x1000).is_some());
        assert!(debugger.modules.is_empty());
    }

    #[test]
    fn module_entry_is_executed_only_after_the_instruction_retires() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.start_event_trace(64, TraceFilter::default());
        debugger.add_module(0x1000, 0x100, 0x1040, None, "aif_dma");
        cpu.r[15] = 0x1040;
        debugger.add_breakpoint(0x1040, None);
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert!(debugger.stop_requested());
        assert!(debugger
            .trace
            .iter()
            .any(|event| matches!(event.kind, EventKind::ModuleEntry { .. })));
        assert!(!debugger
            .trace
            .iter()
            .any(|event| matches!(event.kind, EventKind::ModuleEntryExecuted { .. })));

        debugger.clear_stop();
        debugger.clear_breakpoints();
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x1040, 0x13, [0; 16], 0, true,
        );
        assert!(debugger
            .trace
            .iter()
            .any(|event| matches!(event.kind, EventKind::ModuleEntryExecuted { .. })));
        assert_eq!(debugger.modules[0].entry_executions, 1);

        // A second execution counts but is not reported again.
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x1040, 0x13, [0; 16], 0, true,
        );
        assert_eq!(debugger.modules[0].entry_executions, 2);
    }

    #[test]
    fn module_expansion_cannot_overlap_a_neighbour() {
        let mut debugger = Debugger::new();
        assert!(matches!(
            debugger.add_module(0x1000, 0x100, 0x1040, None, "aif_dma"),
            ModuleRegistration::Added { .. }
        ));
        assert!(matches!(
            debugger.add_module(0x2000, 0x100, 0x2040, None, "aif_dma"),
            ModuleRegistration::Added { .. }
        ));
        // Expanding 0x1000 over 0x2000 must fail and keep both modules.
        let result = debugger.add_module(0x1000, 0x2000, 0x1040, None, "aif_dma");
        assert!(matches!(result, ModuleRegistration::Rejected { .. }));
        assert_eq!(debugger.modules.len(), 2);
        assert_eq!(debugger.modules[0].entry, 0x1040);
        // Shrinking and replacing the same base is fine.
        let result = debugger.add_module(0x1000, 0x80, 0x1020, None, "aif_dma");
        assert!(matches!(result, ModuleRegistration::Replaced { .. }));
        assert_eq!(debugger.modules.len(), 2);
        // Adjacent (end == next base) is not an overlap.
        let result = debugger.add_module(0x1100, 0xF00, 0x1140, None, "aif_dma");
        assert!(matches!(result, ModuleRegistration::Added { .. }));
    }

    #[test]
    fn module_registration_rejects_bad_ranges() {
        let mut debugger = Debugger::new();
        assert!(matches!(
            debugger.add_module(0xFFFF_FF00, 0x200, 0xFFFF_FF40, None, "aif_dma"),
            ModuleRegistration::Rejected { .. }
        ));
        assert!(matches!(
            debugger.add_module(0x1000, 0x100, 0, None, "aif_dma"),
            ModuleRegistration::Rejected { .. }
        ));
        assert!(matches!(
            debugger.add_module(0x1000, 0x100, ADDRESS_SPACE_LIMIT, None, "aif_dma"),
            ModuleRegistration::Rejected { .. }
        ));
        assert!(debugger.modules.is_empty());
    }

    #[test]
    fn module_registration_order_does_not_matter() {
        fn build(order: [(u32, u32); 2]) -> Vec<(u32, u32)> {
            let mut debugger = Debugger::new();
            for (base, size) in order {
                let _ = debugger.add_module(base, size, base, None, "aif_dma");
            }
            let mut modules: Vec<(u32, u32)> = debugger
                .modules
                .iter()
                .map(|module| (module.base, module.size))
                .collect();
            modules.sort_unstable();
            modules
        }
        let a = (0x1000, 0x100);
        let b = (0x2000, 0x100);
        assert_eq!(build([a, b]), build([b, a]));
        // Overlapping registrations resolve in favour of the first one in
        // both orders (the second is rejected), which is the documented rule.
        let overlapping = (0x1080, 0x100);
        assert_eq!(build([a, overlapping]), vec![a]);
        assert_eq!(build([overlapping, a]), vec![overlapping]);
    }

    #[test]
    fn reset_reports_module_unloads() {
        let mut debugger = Debugger::new();
        let cpu = cpu();
        debugger.start_event_trace(64, TraceFilter::default());
        debugger.add_module(0x1000, 0x100, 0x1040, None, "aif_dma");
        debugger.on_reset(&cpu, 1, 0, &None, "test");
        assert!(debugger.modules.is_empty());
        assert!(debugger
            .trace
            .iter()
            .any(|event| matches!(event.kind, EventKind::ModuleUnload { .. })));
    }

    #[test]
    fn instruction_trace_respects_its_byte_budget() {
        let mut debugger = Debugger::new();
        debugger.set_instruction_byte_limit(std::mem::size_of::<InstructionRecord>() * 3);
        debugger.start_instruction_trace(100);
        assert_eq!(debugger.instruction_limit, 3);
        let mut cpu = cpu();
        let mut bus = bus();
        for i in 0..10 {
            debugger.after_step(&mut cpu, &mut bus, 0, 0, &None, i, 0, [0; 16], 0, true);
        }
        assert_eq!(debugger.instruction_trace.len(), 3);
        assert_eq!(debugger.instructions_evicted, 7);
        // Restart clears the ring and resets the eviction counter, and the
        // new effective limit applies from the first push.
        debugger.start_instruction_trace(100);
        assert_eq!(debugger.instruction_trace.len(), 0);
        assert_eq!(debugger.instructions_evicted, 0);
        for i in 0..5 {
            debugger.after_step(&mut cpu, &mut bus, 0, 0, &None, i, 0, [0; 16], 0, true);
        }
        assert_eq!(debugger.instruction_trace.len(), 3);
        assert_eq!(debugger.instructions_evicted, 2);
        debugger.set_instruction_byte_limit(0);
        debugger.start_instruction_trace(100);
        assert!(!debugger.instruction_trace_enabled);
    }

    #[test]
    fn instruction_byte_limit_default_raise_and_cap() {
        let recsize = std::mem::size_of::<InstructionRecord>().max(1);

        // Default effective limit is derived from the default byte budget.
        let mut debugger = Debugger::new();
        debugger.start_instruction_trace(MAX_INSTRUCTION_LIMIT);
        assert_eq!(debugger.instruction_byte_limit, DEFAULT_INSTRUCTION_BYTES);
        assert_eq!(
            debugger.instruction_limit,
            DEFAULT_INSTRUCTION_BYTES / recsize
        );
        assert!(debugger.instruction_trace_enabled);

        // Raising the byte limit raises the effective limit for the same requested count.
        let raised = DEFAULT_INSTRUCTION_BYTES + recsize * 16;
        debugger.set_instruction_byte_limit(raised);
        debugger.start_instruction_trace(MAX_INSTRUCTION_LIMIT);
        assert_eq!(debugger.instruction_byte_limit, raised);
        assert_eq!(debugger.instruction_limit, raised / recsize);

        // Exceeding the maximum byte budget caps the effective limit.
        debugger.set_instruction_byte_limit(MAX_INSTRUCTION_BYTES + recsize * 128);
        debugger.start_instruction_trace(MAX_INSTRUCTION_LIMIT);
        assert_eq!(debugger.instruction_byte_limit, MAX_INSTRUCTION_BYTES);
        assert_eq!(debugger.instruction_limit, MAX_INSTRUCTION_BYTES / recsize);

        // A zero byte budget disables instruction tracing.
        debugger.set_instruction_byte_limit(0);
        debugger.start_instruction_trace(MAX_INSTRUCTION_LIMIT);
        assert_eq!(debugger.instruction_byte_limit, 0);
        assert_eq!(debugger.instruction_limit, 0);
        assert!(!debugger.instruction_trace_enabled);
    }

    #[test]
    fn registration_caps_are_enforced() {
        let mut debugger = Debugger::new();
        for i in 0..MAX_BREAKPOINTS {
            assert!(debugger.add_breakpoint(i as u32, None).is_some());
        }
        assert_eq!(debugger.add_breakpoint(0, None), None);
        for i in 0..MAX_WATCHPOINTS {
            assert!(debugger
                .add_watchpoint(i as u32, i as u32, WatchAccess::Read, None)
                .is_some());
        }
        assert_eq!(debugger.add_watchpoint(0, 0, WatchAccess::Read, None), None);
        for _ in 0..MAX_VALUE_WATCHES {
            assert!(debugger.add_value_watch(1, true, true).is_some());
        }
        assert_eq!(debugger.add_value_watch(1, true, true), None);
        for i in 0..MAX_MODULES {
            debugger.add_module(i as u32 * 0x1000, 0x100, i as u32 * 0x1000, None, "test");
        }
        assert_eq!(debugger.modules.len(), MAX_MODULES);
        debugger.add_module(0xFFFF_0000, 0x100, 0xFFFF_0000, None, "test");
        assert_eq!(debugger.modules.len(), MAX_MODULES);
    }

    #[test]
    fn value_watch_matches_register_and_memory() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.add_value_watch(0x1234, true, true);
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert_eq!(
            debugger.stop_reason,
            Some(StopReason::ValueWatch {
                value: 0x1234,
                location: "r0".into()
            })
        );

        debugger.clear_stop();
        debugger.clear_value_watches();
        debugger.add_value_watch(0xD13D_1014, false, true);
        bus.enable_step_events(16);
        bus.step_events.push(BusEvent::Access {
            op: 1,
            address: 0x400,
            value: 0xD13D_1014,
            width: 4,
            old_value: None,
        });
        debugger.after_step(
            &mut cpu, &mut bus, 0, 0, &None, 0x100, 0x13, [0; 16], 0, true,
        );
        assert!(matches!(
            debugger.stop_reason,
            Some(StopReason::ValueWatch { .. })
        ));
    }

    #[test]
    fn module_entry_is_emitted_once_per_entry() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.start_event_trace(16, TraceFilter::default());
        debugger.add_module(0x1000, 0x100, 0x1040, Some("kernel".into()), "test");
        cpu.r[15] = 0x1040;
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        let count_entries = |d: &Debugger| {
            d.trace
                .iter()
                .filter(|e| matches!(e.kind, EventKind::ModuleEntry { .. }))
                .count()
        };
        assert_eq!(count_entries(&debugger), 1);
        // A new session re-arms the entry cursor: the same PC reports again.
        debugger.start_event_trace(16, TraceFilter::default());
        debugger.before_step(&cpu, &mut bus, 0, 0, &None);
        assert_eq!(count_entries(&debugger), 1);
    }

    #[test]
    fn disabled_tracing_allocates_nothing_and_records_nothing() {
        let mut debugger = Debugger::new();
        assert!(!debugger.trace.is_enabled());
        assert_eq!(debugger.trace.len(), 0);
        let mut bus = bus();
        let mut cpu = cpu();
        debugger.after_step(&mut cpu, &mut bus, 0, 0, &None, 0, 0, [0; 16], 0, true);
        assert_eq!(debugger.trace.len(), 0);
    }

    #[test]
    fn event_budget_drops_instead_of_growing() {
        let mut debugger = Debugger::new();
        let cpu = cpu();
        debugger.start_event_trace(16, TraceFilter::default());
        debugger.set_event_budget(Some(1));
        debugger.emit(
            EventKind::Marker { label: "a".into() },
            &cpu,
            0,
            0,
            &None,
            0,
        );
        debugger.emit(
            EventKind::Marker { label: "b".into() },
            &cpu,
            0,
            0,
            &None,
            0,
        );
        assert_eq!(debugger.trace.len(), 1);
        assert_eq!(debugger.events_dropped, 1);
    }

    #[test]
    fn swi_call_and_return_are_paired() {
        let mut debugger = Debugger::new();
        let bus = bus();
        let cpu = cpu();
        debugger.start_event_trace(16, TraceFilter::default());
        // Simulate the CPU event log entries the machine drains.
        let events = vec![
            CpuEventKind::Exception {
                exception: ExceptionKind::Swi,
                vector: 0x08,
                from_mode: Mode::Supervisor,
                to_mode: Mode::Supervisor,
                lr: 0x104,
                spsr: 0x13,
                swi_number: Some(0x42),
            },
            CpuEventKind::Return {
                from_mode: Mode::Supervisor,
                to_mode: Mode::Supervisor,
                pc: 0x104,
                spsr: 0x13,
            },
        ];
        debugger.handle_cpu_events(&events, &bus, &cpu, 0, 0, &None, 0x100);
        let names: Vec<&str> = debugger.trace.iter().map(|e| e.kind.name()).collect();
        assert_eq!(names, vec!["swi_call", "exception_return", "swi_return"]);
        let third = debugger.trace.iter().nth(2).unwrap();
        match &third.kind {
            EventKind::SwiReturn { number, value, .. } => {
                assert_eq!(*number, 0x42);
                assert_eq!(*value, 0x1234);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    fn swi_event(number: u32, from: Mode, lr: u32) -> CpuEventKind {
        CpuEventKind::Exception {
            exception: ExceptionKind::Swi,
            vector: 0x08,
            from_mode: from,
            to_mode: Mode::Supervisor,
            lr,
            spsr: 0x13,
            swi_number: Some(number),
        }
    }

    fn return_event(from: Mode, to: Mode, pc: u32) -> CpuEventKind {
        CpuEventKind::Return {
            from_mode: from,
            to_mode: to,
            pc,
            spsr: 0x10,
        }
    }

    fn trace_names(debugger: &Debugger) -> Vec<&str> {
        debugger
            .trace
            .iter()
            .map(|event| event.kind.name())
            .collect()
    }

    fn paired_swi_test(events: &[CpuEventKind]) -> Debugger {
        let mut debugger = Debugger::new();
        let bus = bus();
        let cpu = cpu();
        debugger.start_event_trace(64, TraceFilter::default());
        debugger.handle_cpu_events(events, &bus, &cpu, 0, 0, &None, 0x100);
        debugger
    }

    #[test]
    fn a_new_trace_session_resets_session_counters() {
        let mut debugger = Debugger::new();
        let bus = bus();
        let cpu = cpu();
        // The machine drains CPU events even while tracing is off, so a frame
        // can be pending before the session starts.
        debugger.handle_cpu_events(
            &[swi_event(0x42, Mode::User, 0x104)],
            &bus,
            &cpu,
            0,
            0,
            &None,
            0x100,
        );
        assert_eq!(debugger.swi_frames_open(), 1);
        // Counters from an earlier session are not carried over.
        debugger.swi_frames_discarded = 7;
        debugger.swi_returns_ambiguous = 3;
        debugger.swi_returns_unmatched = 2;
        debugger.start_event_trace(16, TraceFilter::default());
        assert_eq!(debugger.swi_frames_open(), 0);
        assert_eq!(debugger.swi_frames_discarded, 1);
        assert_eq!(debugger.swi_returns_ambiguous, 0);
        assert_eq!(debugger.swi_returns_unmatched, 0);
        // The matching return must not resurrect the pre-session call.
        debugger.handle_cpu_events(
            &[return_event(Mode::Supervisor, Mode::User, 0x104)],
            &bus,
            &cpu,
            0,
            0,
            &None,
            0x100,
        );
        // Integration round 26: the round-23 B model reports an unmatched
        // supervisor return explicitly; the pre-session frame is gone, so it
        // is not resurrected, but the return is still counted unmatched.
        assert_eq!(
            trace_names(&debugger),
            vec!["exception_return", "swi_unmatched"]
        );
    }

    #[test]
    fn a_state_restore_discards_pending_swi_frames() {
        let mut debugger = Debugger::new();
        let bus = bus();
        let cpu = cpu();
        debugger.start_event_trace(16, TraceFilter::default());
        debugger.handle_cpu_events(
            &[swi_event(0x42, Mode::User, 0x104)],
            &bus,
            &cpu,
            0,
            0,
            &None,
            0x100,
        );
        assert_eq!(debugger.swi_frames_open(), 1);
        // A restored machine is a different execution: the frame can never
        // return, and a later return to the same PC must not claim it.
        debugger.discard_swi_frames("state restore", &cpu, 0, 0, &None);
        assert_eq!(debugger.swi_frames_open(), 0);
        assert_eq!(debugger.swi_frames_discarded, 1);
        assert_eq!(debugger.swi_stats.discarded_state_restore, 1);
        assert_eq!(
            debugger.swi_stats.discarded_reset, 0,
            "a restore is not a reset"
        );
        debugger.handle_cpu_events(
            &[return_event(Mode::Supervisor, Mode::User, 0x104)],
            &bus,
            &cpu,
            0,
            0,
            &None,
            0x100,
        );
        assert!(!trace_names(&debugger).contains(&"swi_return"));
    }

    #[test]
    fn nested_swi_returns_pair_in_lifo_order() {
        let debugger = paired_swi_test(&[
            swi_event(0x10, Mode::User, 0x104),
            swi_event(0x20, Mode::Supervisor, 0x204),
            return_event(Mode::Supervisor, Mode::Supervisor, 0x204),
            return_event(Mode::Supervisor, Mode::User, 0x104),
        ]);
        let returns: Vec<(u64, u32)> = debugger
            .trace
            .iter()
            .filter_map(|event| match event.kind {
                EventKind::SwiReturn { id, number, .. } => Some((id, number)),
                _ => None,
            })
            .collect();
        assert_eq!(returns, vec![(1, 0x20), (0, 0x10)]);
        assert!(debugger.swi_stack.is_empty());
        assert_eq!(debugger.swi_frames_discarded, 0);
        assert_eq!(
            debugger.swi_returns_ambiguous, 0,
            "an exact pair is unambiguous"
        );
    }

    #[test]
    fn out_of_order_swi_return_pairs_by_index_and_keeps_other_frames() {
        let debugger = paired_swi_test(&[
            swi_event(0x10, Mode::User, 0x100),
            swi_event(0x11, Mode::User, 0x200),
            swi_event(0x12, Mode::User, 0x300),
            // The oldest frame returns first: two frames above it are stale.
            return_event(Mode::Supervisor, Mode::User, 0x100),
        ]);
        let returns: Vec<u32> = debugger
            .trace
            .iter()
            .filter_map(|event| match event.kind {
                EventKind::SwiReturn { number, .. } => Some(number),
                _ => None,
            })
            .collect();
        assert_eq!(returns, vec![0x10]);
        // Integration round 26: the round-23 B frame model pairs a return
        // with the unique matching frame by index and keeps the other
        // tasks' frames (non-LIFO). The round-21 C expectation that the
        // frames above the match are discarded is superseded.
        assert_eq!(debugger.swi_returns_ambiguous, 0);
        assert_eq!(debugger.swi_frames_discarded, 0);
        assert_eq!(debugger.swi_frames_open(), 2);
    }

    #[test]
    fn irq_and_fiq_returns_do_not_pop_a_swi_frame() {
        let debugger = paired_swi_test(&[
            swi_event(0x10, Mode::User, 0x104),
            return_event(Mode::Irq, Mode::Supervisor, 0x1000),
            return_event(Mode::Fiq, Mode::Supervisor, 0x1004),
            return_event(Mode::Supervisor, Mode::User, 0x104),
        ]);
        let names = trace_names(&debugger);
        assert_eq!(names.iter().filter(|n| **n == "swi_return").count(), 1);
        assert!(debugger.swi_stack.is_empty());
    }

    #[test]
    fn non_swi_supervisor_return_is_not_paired() {
        let debugger = paired_swi_test(&[
            swi_event(0x10, Mode::User, 0x104),
            return_event(Mode::Supervisor, Mode::User, 0x9999),
        ]);
        let names = trace_names(&debugger);
        assert!(!names.contains(&"swi_return"), "{names:?}");
        assert!(names.contains(&"swi_unmatched"));
        assert_eq!(debugger.swi_stats.returns_unmatched, 1);
        assert_eq!(
            debugger.swi_stack.len(),
            1,
            "the frame is kept, not invented"
        );
    }

    #[test]
    fn context_switch_return_is_ambiguous() {
        let debugger = paired_swi_test(&[
            swi_event(0x10, Mode::User, 0x104),
            // The kernel returns to another task/mode: same Supervisor mode
            // but a different return address.
            return_event(Mode::Supervisor, Mode::System, 0x8000),
        ]);
        assert_eq!(debugger.swi_stats.returns_unmatched, 1);
        assert_eq!(debugger.swi_stack.len(), 1);
        assert!(trace_names(&debugger).contains(&"swi_unmatched"));
    }

    #[test]
    fn non_lifo_return_pairs_the_matching_frame_and_keeps_others() {
        let debugger = paired_swi_test(&[
            swi_event(0x10, Mode::User, 0x104),
            swi_event(0x20, Mode::Supervisor, 0x204),
            // The outer frame returns first: the inner frame belongs to a
            // task that switched away.
            return_event(Mode::Supervisor, Mode::User, 0x104),
        ]);
        assert_eq!(debugger.swi_stats.returns_context_unverified, 1);
        assert_eq!(debugger.swi_stats.frames_discarded, 0);
        assert_eq!(debugger.swi_stack.len(), 1, "the inner task frame is kept");
        let returns: Vec<u32> = debugger
            .trace
            .iter()
            .filter_map(|event| match event.kind {
                EventKind::SwiReturn { number, .. } => Some(number),
                _ => None,
            })
            .collect();
        assert_eq!(returns, vec![0x10]);
    }

    #[test]
    fn task_switches_keep_each_tasks_pending_frames() {
        let mut debugger = Debugger::new();
        let bus = bus();
        let cpu = cpu();
        debugger.start_event_trace(64, TraceFilter::default());
        let step = |debugger: &mut Debugger, event: CpuEventKind| {
            debugger.handle_cpu_events(&[event], &bus, &cpu, 0, 0, &None, 0x100);
        };
        debugger.set_task_identity(Some(1));
        step(&mut debugger, swi_event(0xA, Mode::User, 0x104));
        debugger.set_task_identity(Some(2));
        step(&mut debugger, swi_event(0xB, Mode::User, 0x204));
        debugger.set_task_identity(Some(1));
        step(
            &mut debugger,
            return_event(Mode::Supervisor, Mode::User, 0x104),
        );
        assert_eq!(debugger.swi_stats.returns_exact, 1);
        assert_eq!(debugger.swi_stack.len(), 1, "task B frame survives");
        debugger.set_task_identity(Some(2));
        step(
            &mut debugger,
            return_event(Mode::Supervisor, Mode::User, 0x204),
        );
        assert_eq!(debugger.swi_stats.returns_exact, 2);
        assert_eq!(debugger.swi_stats.frames_completed, 2);
        assert_eq!(debugger.swi_stats.frames_discarded, 0);
        assert!(debugger.swi_stack.is_empty());
    }

    #[test]
    fn pc_mode_only_match_is_context_unverified() {
        let debugger = paired_swi_test(&[
            swi_event(0x10, Mode::User, 0x104),
            return_event(Mode::Supervisor, Mode::User, 0x104),
        ]);
        assert_eq!(debugger.swi_stats.returns_context_unverified, 1);
        assert_eq!(debugger.swi_stats.returns_exact, 0);
    }

    #[test]
    fn task_mismatch_is_reported_and_does_not_pair() {
        let mut debugger = Debugger::new();
        let bus = bus();
        let cpu = cpu();
        debugger.start_event_trace(64, TraceFilter::default());
        debugger.set_task_identity(Some(1));
        debugger.handle_cpu_events(
            &[swi_event(0x10, Mode::User, 0x104)],
            &bus,
            &cpu,
            0,
            0,
            &None,
            0x100,
        );
        debugger.set_task_identity(Some(2));
        debugger.handle_cpu_events(
            &[return_event(Mode::Supervisor, Mode::User, 0x104)],
            &bus,
            &cpu,
            0,
            0,
            &None,
            0x104,
        );
        assert_eq!(debugger.swi_stats.returns_task_mismatch, 1);
        assert_eq!(debugger.swi_stats.returns_exact, 0);
        assert_eq!(debugger.swi_stack.len(), 1);
    }

    #[test]
    fn return_without_a_frame_is_counted_but_not_invented() {
        let debugger = paired_swi_test(&[return_event(Mode::Supervisor, Mode::User, 0x104)]);
        assert_eq!(debugger.swi_returns_unmatched, 1);
        let names = trace_names(&debugger);
        assert!(!names.contains(&"swi_return"));
        assert!(!names.contains(&"swi_discarded"));
    }

    #[test]
    fn reset_discards_open_frames() {
        let mut debugger = Debugger::new();
        let bus = bus();
        let cpu = cpu();
        debugger.start_event_trace(64, TraceFilter::default());
        debugger.handle_cpu_events(
            &[swi_event(0x10, Mode::User, 0x104)],
            &bus,
            &cpu,
            0,
            0,
            &None,
            0x100,
        );
        debugger.on_reset(&cpu, 1, 0, &None, "test reset");
        assert!(debugger.swi_stack.is_empty());
        assert_eq!(debugger.swi_frames_discarded, 1);
        let discarded = debugger
            .trace
            .iter()
            .any(|event| matches!(&event.kind, EventKind::SwiDiscarded { reason, .. } if reason.contains("reset")));
        assert!(discarded);
    }

    fn write_aif(bus: &mut DeviceBus, base: u32, image_size: u32, entry: u32) {
        bus.rom_overlay = false;
        let mut header = [0u8; 0x100];
        let offset = ((entry as i64 - (base as i64 + 8)) / 4) as u32 & 0x00FF_FFFF;
        header[0..4].copy_from_slice(&(0xEA00_0000 | offset).to_be_bytes());
        header[0x10..0x14].copy_from_slice(&replay3do_trace::AIF_MAGIC.to_be_bytes());
        header[0x14..0x18].copy_from_slice(&image_size.to_be_bytes());
        header[0x94] = 24;
        header[0xC0..0xC4].copy_from_slice(b"test");
        let start = base as usize;
        bus.ram[start..start + 0x100].copy_from_slice(&header);
    }

    fn scan(debugger: &mut Debugger, bus: &mut DeviceBus, address: u32, length: u32) {
        let cpu = cpu();
        debugger.scan_aif(bus, address, length, &cpu, 0, 0, &None);
    }

    #[test]
    fn scan_aif_rejects_a_partial_staging_copy() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        write_aif(&mut bus, 0x1000, 0x400, 0x1040);
        // The DMA delivered the header and only part of the declared image.
        scan(&mut debugger, &mut bus, 0x1000, 0x200);
        assert!(
            debugger.modules.is_empty(),
            "a partial staging copy is not a loaded module"
        );
        // The same header with the full image range is accepted.
        scan(&mut debugger, &mut bus, 0x1000, 0x400);
        assert_eq!(debugger.modules.len(), 1);
    }

    #[test]
    fn scan_aif_rejects_wrapping_and_huge_ranges() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        scan(&mut debugger, &mut bus, 0xFFFF_FFFC, 0x100);
        assert!(debugger.modules.is_empty());
        scan(&mut debugger, &mut bus, 0x1000, u32::MAX);
        assert!(debugger.modules.is_empty());
        scan(&mut debugger, &mut bus, 0x1000, 4);
        assert!(debugger.modules.is_empty());
    }

    #[test]
    fn scan_aif_rejects_a_truncated_header_at_the_dram_end() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let base = DRAM_SIZE as u32 - 0x20;
        let mut header = [0u8; 0x100];
        header[0x10..0x14].copy_from_slice(&replay3do_trace::AIF_MAGIC.to_be_bytes());
        bus.ram[base as usize..base as usize + 0x100].copy_from_slice(&header);
        scan(&mut debugger, &mut bus, base, 0x20);
        assert!(debugger.modules.is_empty());
    }

    #[test]
    fn scan_aif_accepts_an_entry_beyond_the_declared_image_size() {
        // Real 3DO modules can have an entry outside the +0x14 image size.
        let mut debugger = Debugger::new();
        let mut bus = bus();
        write_aif(&mut bus, 0x2000, 0x100, 0x2400);
        scan(&mut debugger, &mut bus, 0x2000, 0x200);
        assert_eq!(debugger.modules.len(), 1);
        assert_eq!(debugger.modules[0].entry, 0x2400);
    }

    #[test]
    fn scan_aif_rejects_an_entry_outside_dram() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        write_aif(&mut bus, 0x2000, 0x100, 0x2004);
        scan(&mut debugger, &mut bus, 0x2000, 0x200);
        assert_eq!(debugger.modules.len(), 1, "in-image entry is accepted");
        debugger.clear_modules();
        write_aif(&mut bus, 0x3000, 0x100, 0x2000);
        scan(&mut debugger, &mut bus, 0x3000, 0x200);
        assert!(debugger.modules.is_empty(), "entry below base");
    }

    #[test]
    fn scan_aif_registers_a_valid_header_once() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        write_aif(&mut bus, 0x2000, 0x200, 0x2040);
        scan(&mut debugger, &mut bus, 0x2000, 0x200);
        assert_eq!(debugger.modules.len(), 1);
        assert_eq!(debugger.modules[0].entry, 0x2040);
        assert_eq!(debugger.modules[0].name.as_deref(), Some("test"));
        scan(&mut debugger, &mut bus, 0x2000, 0x200);
        assert_eq!(debugger.modules.len(), 1, "duplicate registration");
    }

    #[test]
    fn scan_aif_rejects_an_overlapping_module() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        debugger.add_module(0x1000, 0x400, 0x1040, None, "test");
        write_aif(&mut bus, 0x1100, 0x200, 0x1140);
        scan(&mut debugger, &mut bus, 0x1100, 0x200);
        assert_eq!(debugger.modules.len(), 1);
    }

    #[test]
    fn scan_aif_clamps_the_range_to_dram() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        let base = DRAM_SIZE as u32 - 0x400;
        write_aif(&mut bus, base, 0x200, base + 0x40);
        scan(&mut debugger, &mut bus, base, 0x10_0000);
        assert_eq!(debugger.modules.len(), 1);
    }

    #[test]
    fn a_new_trace_session_drops_pending_swi_frames() {
        let mut debugger = Debugger::new();
        let bus = bus();
        let cpu = cpu();
        // The machine drains CPU events even while tracing is off, so a SWI
        // frame can be pending before the session starts.
        debugger.handle_cpu_events(
            &[CpuEventKind::Exception {
                exception: ExceptionKind::Swi,
                vector: 0x08,
                from_mode: Mode::User,
                to_mode: Mode::Supervisor,
                lr: 0x104,
                spsr: 0x10,
                swi_number: Some(0x42),
            }],
            &bus,
            &cpu,
            0,
            0,
            &None,
            0x100,
        );
        debugger.start_event_trace(16, TraceFilter::default());
        debugger.handle_cpu_events(
            &[CpuEventKind::Return {
                from_mode: Mode::Supervisor,
                to_mode: Mode::User,
                pc: 0x104,
                spsr: 0x10,
            }],
            &bus,
            &cpu,
            0,
            0,
            &None,
            0x100,
        );
        let names: Vec<&str> = debugger.trace.iter().map(|e| e.kind.name()).collect();
        assert_eq!(names, vec!["exception_return", "swi_unmatched"]);
        assert!(debugger.swi_stack.is_empty());
        assert_eq!(debugger.swi_stats.discarded_session_boundary, 1);
    }

    #[test]
    fn swi_return_is_not_paired_across_a_task_switch() {
        let mut debugger = Debugger::new();
        let bus = bus();
        let cpu = cpu();
        debugger.start_event_trace(16, TraceFilter::default());
        let events = vec![
            CpuEventKind::Exception {
                exception: ExceptionKind::Swi,
                vector: 0x08,
                from_mode: Mode::User,
                to_mode: Mode::Supervisor,
                lr: 0x104,
                spsr: 0x10,
                swi_number: Some(0x42),
            },
            // Another task resumes from the supervisor: not this SWI's return.
            CpuEventKind::Return {
                from_mode: Mode::Supervisor,
                to_mode: Mode::User,
                pc: 0x200,
                spsr: 0x10,
            },
            // The original task finally returns to the instruction after its SWI.
            CpuEventKind::Return {
                from_mode: Mode::Supervisor,
                to_mode: Mode::User,
                pc: 0x104,
                spsr: 0x10,
            },
        ];
        debugger.handle_cpu_events(&events, &bus, &cpu, 0, 0, &None, 0x100);
        let names: Vec<&str> = debugger.trace.iter().map(|e| e.kind.name()).collect();
        // Integration round 26: the round-23 B model matches a supervisor
        // return against every open frame by PC/mode (non-LIFO). The 0x200
        // return matches no frame and is counted unmatched; the original
        // task's 0x104 return then pairs with the still-open frame.
        assert_eq!(
            names,
            vec![
                "swi_call",
                "exception_return",
                "swi_unmatched",
                "exception_return",
                "swi_return"
            ]
        );
        match &debugger.trace.iter().nth(4).unwrap().kind {
            EventKind::SwiReturn { number, .. } => assert_eq!(*number, 0x42),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(debugger.swi_returns_ambiguous, 0);
        assert_eq!(debugger.swi_frames_discarded, 0);
        assert_eq!(debugger.swi_returns_unmatched, 1);
        assert!(debugger.swi_stack.is_empty());
    }

    #[test]
    fn disassembly_reads_memory_without_changing_state() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        bus.rom_overlay = false;
        bus.ram[0..4].copy_from_slice(&0xE1A0_0080u32.to_be_bytes());
        let clio_regs = bus.clio.peek_raw(0);
        let lines = debugger.disassemble(&mut bus, 0, 2).unwrap();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("mov r0, r0, lsl #1"));
        assert_eq!(bus.clio.peek_raw(0), clio_regs);
    }

    #[test]
    fn disassembly_validates_the_whole_range() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        assert!(matches!(
            debugger.disassemble(&mut bus, 0x0800_0000, 1),
            Err(DebuggerError::AddressRange { .. })
        ));
        assert!(matches!(
            debugger.disassemble(&mut bus, 0x07FF_FFFC, 2),
            Err(DebuggerError::AddressRange { .. })
        ));
        assert!(matches!(
            debugger.disassemble(&mut bus, 2, 1),
            Err(DebuggerError::Alignment { .. })
        ));
        assert!(matches!(
            debugger.disassemble(&mut bus, 0, MAX_DISASSEMBLY + 1),
            Err(DebuggerError::Count { .. })
        ));
        assert!(debugger
            .disassemble(&mut bus, ADDRESS_SPACE_LIMIT - 4, 1)
            .is_ok());
        assert!(debugger.disassemble(&mut bus, 0, MAX_DISASSEMBLY).is_ok());
    }

    #[test]
    fn disassembly_at_mmio_does_not_touch_device_state() {
        let mut debugger = Debugger::new();
        let mut bus = bus();
        bus.cdrom.interrupt_pending = true;
        bus.cdrom.pending_sectors = 3;
        bus.cdrom.disc_changed = true;
        let queued = bus.cdrom.queued_bytes();
        let commands = bus.cdrom.stats.commands;
        let _ = debugger.disassemble(&mut bus, 0x0340_0500, 4).unwrap();
        let _ = debugger.disassemble(&mut bus, 0x0340_0580, 4).unwrap();
        let _ = debugger.disassemble(&mut bus, 0x0340_05C0, 4).unwrap();
        assert!(bus.cdrom.interrupt_pending);
        assert_eq!(bus.cdrom.pending_sectors, 3);
        assert!(bus.cdrom.disc_changed);
        assert_eq!(bus.cdrom.queued_bytes(), queued);
        assert_eq!(bus.cdrom.stats.commands, commands);
    }

    #[test]
    fn clio_is_constructible_for_tests() {
        // Keeps the import used and documents that the cause helper reads raw
        // pending registers without side effects.
        let mut clio = Clio::new();
        clio.raise_interrupt(replay3do_clio::INT_CDROM);
        assert_ne!(clio.peek_raw(replay3do_clio::REG_INT0_PENDING), 0);
    }
}
