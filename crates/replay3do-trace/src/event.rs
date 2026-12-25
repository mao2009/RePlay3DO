//! Rich trace event model.
//!
//! One event is one observable change in the machine: an exception entry or
//! return, a SWI call or return, an interrupt delivery, an MMIO access, a DMA,
//! a CD command, a module load or entry, or a debugger hit. Every event carries
//! the CPU context at the time it was recorded, the BIOS/media identity, and an
//! optional related address so that call/return pairs can be followed.

use serde::{Deserialize, Serialize};

/// Version of the rich JSONL trace schema.
pub const TRACE_SCHEMA_VERSION: u32 = 1;

/// What happened.
///
/// The enum is internally tagged (`"type": "swi_call"`), so readers can
/// dispatch on the event type without knowing every variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    /// The CPU took a SWI exception. `id` pairs the call with its return and
    /// `depth` is the nesting depth (1 = outermost).
    SwiCall {
        id: u64,
        number: u32,
        args: [u32; 4],
        depth: u32,
    },
    /// A SWI handler returned to the frame that called it.
    SwiReturn {
        id: u64,
        number: u32,
        value: u32,
        /// True only when a task/context identity confirmed the match.
        /// PC and mode alone give a context-unverified match.
        context_verified: bool,
    },
    /// A SWI frame was abandoned (reset, overflow, or an ambiguous return).
    SwiDiscarded {
        id: u64,
        number: u32,
        reason: String,
    },
    /// A Supervisor return matched no open SWI frame; nothing is invented.
    SwiUnmatched {
        return_pc: u32,
        to_mode: String,
        open_frames: u32,
    },
    /// Any exception entry (SWI/IRQ/FIQ/undefined/abort/reset).
    Exception {
        exception: String,
        vector: u32,
        from_mode: String,
        to_mode: String,
    },
    /// An exception handler restored CPSR from SPSR.
    ExceptionReturn { from_mode: String, to_mode: String },
    /// A guest MSR changed the CPU mode.
    ModeChange { from: String, to: String },
    /// IRQ delivery.
    Irq { cause: u32 },
    /// FIQ delivery.
    Fiq { cause: u32 },
    /// MMIO read (`op = 0`) or write (`op = 1`).
    Mmio { op: u8, address: u32, value: u32 },
    /// XBUS DMA transfer.
    Dma { address: u32, length: u32 },
    /// CD-ROM command byte accepted by the drive.
    CdCommand { command: u32 },
    /// CLIO timer interrupt.
    Timer { index: u8, cause: u32 },
    /// A component was loaded (AIF image discovered in memory).
    ModuleLoad {
        base: u32,
        entry: u32,
        name: Option<String>,
    },
    /// Control reached a registered module region (the instruction has not
    /// necessarily executed yet).
    ModuleEntry { base: u32, entry: u32 },
    /// The instruction at the module entry actually retired. This is not a
    /// claim that the module initialized or registered a folio.
    ModuleEntryExecuted { base: u32, entry: u32 },
    /// A module region was replaced, unloaded or invalidated.
    ModuleUnload { base: u32, id: u64, reason: String },
    /// Execution reached a watched PC.
    PcReach { target: u32 },
    /// A watched address was written. `old_value` is the pre-write RAM
    /// contents when captured (see BusEvent::Access); `None` for MMIO or
    /// when capture was unavailable. Registers are already in the event
    /// envelope and are not duplicated here.
    MemoryWrite {
        address: u32,
        value: u32,
        width: u8,
        old_value: Option<u32>,
    },
    /// A watched value appeared in a register or in memory.
    ValueSeen { value: u32, location: String },
    /// A breakpoint stopped the machine.
    Breakpoint { address: u32, reason: String },
    /// A watchpoint stopped the machine.
    Watchpoint {
        address: u32,
        value: u32,
        access: String,
    },
    /// Reset of the machine, the CPU, or a device. `scope` is `begin`,
    /// `machine`, `cpu`, `cd`, `xbus` or `complete`; `cause` names the trigger.
    /// `synthetic` is true when the event was derived from the single
    /// synchronous machine reset rather than recorded by the device itself.
    Reset {
        scope: String,
        cause: String,
        synthetic: bool,
    },
    /// Disc tray or media change.
    Disc {
        action: String,
        from: Option<String>,
        to: Option<String>,
        same_disc: bool,
        reset: bool,
    },
    /// NVRAM access or persistence action. Save data bytes are never logged.
    Nvram {
        op: String,
        address: u32,
        value: u32,
    },
    /// CD status byte read from the XBUS window (raw MMIO view).
    CdStatus { status: u32 },
    /// Semantic CD/XBUS event recorded at the device processing point.
    CdTrace {
        request: u64,
        event: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lba: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sectors: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sector_size: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queued_bytes: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remaining_sectors: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cause: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generation: Option<u64>,
    },
    /// XBUS device selection written by the guest.
    XbusSelect { device: u32 },
    /// Free-form annotation emitted by a front end or a script.
    Marker { label: String },
}

impl EventKind {
    /// Stable short name used by filters and differential alignment.
    pub fn name(&self) -> &'static str {
        match self {
            Self::SwiCall { .. } => "swi_call",
            Self::SwiReturn { .. } => "swi_return",
            Self::SwiDiscarded { .. } => "swi_discarded",
            Self::SwiUnmatched { .. } => "swi_unmatched",
            Self::Exception { .. } => "exception",
            Self::ExceptionReturn { .. } => "exception_return",
            Self::ModeChange { .. } => "mode_change",
            Self::Irq { .. } => "irq",
            Self::Fiq { .. } => "fiq",
            Self::Mmio { .. } => "mmio",
            Self::Dma { .. } => "dma",
            Self::CdCommand { .. } => "cd_command",
            Self::Timer { .. } => "timer",
            Self::ModuleLoad { .. } => "module_load",
            Self::ModuleEntry { .. } => "module_entry",
            Self::ModuleEntryExecuted { .. } => "module_entry_executed",
            Self::ModuleUnload { .. } => "module_unload",
            Self::PcReach { .. } => "pc_reach",
            Self::MemoryWrite { .. } => "memory_write",
            Self::ValueSeen { .. } => "value_seen",
            Self::Breakpoint { .. } => "breakpoint",
            Self::Watchpoint { .. } => "watchpoint",
            Self::Reset { .. } => "reset",
            Self::Disc { .. } => "disc",
            Self::Nvram { .. } => "nvram",
            Self::CdStatus { .. } => "cd_status",
            Self::CdTrace { .. } => "cd_trace",
            Self::XbusSelect { .. } => "xbus_select",
            Self::Marker { .. } => "marker",
        }
    }

    /// Heap bytes held by the payload strings.
    pub fn heap_bytes(&self) -> usize {
        match self {
            Self::SwiDiscarded { reason, .. } => reason.len(),
            Self::SwiUnmatched { to_mode, .. } => to_mode.len(),
            Self::Exception {
                exception,
                from_mode,
                to_mode,
                ..
            } => exception.len() + from_mode.len() + to_mode.len(),
            Self::ExceptionReturn { from_mode, to_mode } => from_mode.len() + to_mode.len(),
            Self::ModeChange { from, to } => from.len() + to.len(),
            Self::ModuleLoad { name, .. } => name.as_ref().map(String::len).unwrap_or(0),
            Self::ModuleUnload { reason, .. } => reason.len(),
            Self::ValueSeen { location, .. } => location.len(),
            Self::Breakpoint { reason, .. } => reason.len(),
            Self::Watchpoint { access, .. } => access.len(),
            Self::Marker { label } => label.len(),
            Self::Reset { scope, cause, .. } => scope.len() + cause.len(),
            Self::Disc {
                action, from, to, ..
            } => {
                action.len()
                    + from.as_ref().map(String::len).unwrap_or(0)
                    + to.as_ref().map(String::len).unwrap_or(0)
            }
            Self::Nvram { op, .. } => op.len(),
            Self::CdTrace { event, .. } => event.len(),
            _ => 0,
        }
    }

    /// Address this event is about, if any (used for range filters and for
    /// aligning two traces).
    pub fn address(&self) -> Option<u32> {
        match self {
            Self::Exception { vector, .. } => Some(*vector),
            Self::Mmio { address, .. }
            | Self::Dma { address, .. }
            | Self::MemoryWrite { address, .. }
            | Self::Watchpoint { address, .. }
            | Self::Breakpoint { address, .. } => Some(*address),
            Self::ModuleLoad { base, .. }
            | Self::ModuleEntry { base, .. }
            | Self::ModuleEntryExecuted { base, .. }
            | Self::ModuleUnload { base, .. } => Some(*base),
            Self::PcReach { target } => Some(*target),
            Self::Nvram { address, .. } => Some(*address),
            Self::CdStatus { .. } | Self::CdTrace { .. } | Self::XbusSelect { .. } => None,
            _ => None,
        }
    }
}

/// One fully attributed trace event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceEvent {
    pub schema_version: u32,
    /// Monotonic event number within this trace.
    pub sequence: u64,
    pub kind: EventKind,
    /// Program counter of the instruction that produced the event.
    pub pc: u32,
    /// Retired instruction count at the time of the event.
    pub instruction: u64,
    /// CPU cycle count at the time of the event.
    pub cycle: u64,
    /// Emulated frame number.
    pub frame: u64,
    /// CPU mode name (`svc`, `irq`, ...).
    pub mode: String,
    pub cpsr: u32,
    pub spsr: u32,
    /// Live register file r0..r15 at the time of the event.
    pub registers: [u32; 16],
    /// Address related to the event (vector, MMIO register, module base...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<u32>,
    /// CRC32 of the loaded BIOS, or 0 when no BIOS is loaded.
    pub bios_crc32: u32,
    /// Current disc label, if a disc is inserted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
}

impl TraceEvent {
    /// Build an event with the schema version filled in.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        sequence: u64,
        kind: EventKind,
        pc: u32,
        instruction: u64,
        cycle: u64,
        frame: u64,
        mode: String,
        cpsr: u32,
        spsr: u32,
        registers: [u32; 16],
        bios_crc32: u32,
        media: Option<String>,
    ) -> Self {
        let address = kind.address();
        Self {
            schema_version: TRACE_SCHEMA_VERSION,
            sequence,
            kind,
            pc,
            instruction,
            cycle,
            frame,
            mode,
            cpsr,
            spsr,
            registers,
            address,
            bios_crc32,
            media,
        }
    }

    /// Serialize as one JSONL line (without the trailing newline).
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|e| format!(r#"{{"error":"{e}"}}"#))
    }

    /// Parse one JSONL line.
    pub fn from_json(line: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(line)
    }

    /// Heap bytes held by this event (used by the bounded trace buffer).
    pub fn estimated_size(&self) -> usize {
        std::mem::size_of::<TraceEvent>()
            + self.mode.len()
            + self.media.as_ref().map(String::len).unwrap_or(0)
            + self.kind.heap_bytes()
    }

    /// Named registers as a map, for differential comparison.
    pub fn register_map(&self) -> std::collections::BTreeMap<String, u32> {
        let mut map = std::collections::BTreeMap::new();
        for (i, value) in self.registers.iter().enumerate() {
            map.insert(format!("r{i}"), *value);
        }
        map.insert("cpsr".into(), self.cpsr);
        map.insert("spsr".into(), self.spsr);
        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: EventKind) -> TraceEvent {
        TraceEvent::new(
            7,
            kind,
            0x0000_1234,
            99,
            1234,
            3,
            "svc".into(),
            0x6000_0013,
            0x10,
            [0; 16],
            0xABCD_1234,
            Some("disc.cue".into()),
        )
    }

    #[test]
    fn round_trips_json() {
        let original = event(EventKind::SwiCall {
            id: 1,
            number: 0x42,
            args: [1, 2, 3, 4],
            depth: 1,
        });
        let parsed = TraceEvent::from_json(&original.to_json()).unwrap();
        assert_eq!(original, parsed);
        assert_eq!(parsed.kind.name(), "swi_call");
    }

    #[test]
    fn address_is_derived_from_the_kind() {
        assert_eq!(
            event(EventKind::Mmio {
                op: 1,
                address: 0x0340_0010,
                value: 5
            })
            .address,
            Some(0x0340_0010)
        );
        assert_eq!(event(EventKind::Marker { label: "x".into() }).address, None);
    }

    #[test]
    fn register_map_contains_all_registers_and_status() {
        let map = event(EventKind::Marker { label: "x".into() }).register_map();
        assert_eq!(map.len(), 18);
        assert!(map.contains_key("r15"));
        assert!(map.contains_key("cpsr"));
    }
}
