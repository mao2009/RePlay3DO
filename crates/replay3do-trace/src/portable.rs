//! Trace Event v1 JSONL emitter (BiosDevKit-compatible).
//!
//! BiosDevKit defines a deliberately small, publication-safe trace schema:
//! `schema_version`, `run_id`, `stream_id`, `cpu`, `sequence`, `event`,
//! `registers`, `address` and `details`. Its validator rejects unknown fields
//! and a closed event vocabulary. RePlay3DO keeps its richer internal schema
//! for debugging and emits this portable projection when a trace must be
//! exchanged with other tools.
//!
//! Identifiers (`run_id`, `stream_id`, `cpu`) are supplied by the caller and
//! must be curated public tokens; this module only checks the character set.

use serde_json::{json, Map, Value};

use crate::event::{EventKind, TraceEvent};

/// Portable event vocabulary (the only values BiosDevKit accepts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortableEvent {
    BiosCall,
    BiosReturn,
    Interrupt,
    MemoryWrite,
    DeviceEvent,
}

impl PortableEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BiosCall => "bios_call",
            Self::BiosReturn => "bios_return",
            Self::Interrupt => "interrupt",
            Self::MemoryWrite => "memory_write",
            Self::DeviceEvent => "device_event",
        }
    }
}

/// Map a rich event to the portable vocabulary.
pub fn portable_event(kind: &EventKind) -> PortableEvent {
    match kind {
        EventKind::SwiCall { .. } => PortableEvent::BiosCall,
        EventKind::SwiReturn { .. } => PortableEvent::BiosReturn,
        EventKind::Irq { .. } | EventKind::Fiq { .. } => PortableEvent::Interrupt,
        EventKind::Mmio { op: 1, .. }
        | EventKind::MemoryWrite { .. }
        | EventKind::Watchpoint { .. } => PortableEvent::MemoryWrite,
        _ => PortableEvent::DeviceEvent,
    }
}

fn token_ok(token: &str) -> bool {
    !token.is_empty()
        && token.len() <= 64
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && !(matches!(token.len(), 40 | 64) && token.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn hex(value: u32) -> String {
    format!("0x{value:X}")
}

fn registers(event: &TraceEvent) -> Map<String, Value> {
    let mut map = Map::new();
    for (index, value) in event.registers.iter().enumerate() {
        map.insert(format!("r{index}"), Value::String(hex(*value)));
    }
    map.insert("cpsr".into(), Value::String(hex(event.cpsr)));
    map.insert("spsr".into(), Value::String(hex(event.spsr)));
    map
}

fn details(event: &TraceEvent) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("pc".into(), Value::String(hex(event.pc)));
    map.insert("mode".into(), Value::String(event.mode.clone()));
    match &event.kind {
        EventKind::SwiCall {
            id,
            number,
            args,
            depth,
        } => {
            map.insert("swi_id".into(), json!(id));
            map.insert("swi_number".into(), json!(number));
            map.insert("depth".into(), json!(depth));
            for (index, arg) in args.iter().enumerate() {
                map.insert(format!("arg{index}"), json!(arg));
            }
        }
        EventKind::SwiReturn {
            id,
            number,
            value,
            context_verified,
        } => {
            map.insert("swi_id".into(), json!(id));
            map.insert("swi_number".into(), json!(number));
            map.insert("return_value".into(), json!(value));
            map.insert("context_verified".into(), json!(context_verified));
        }
        EventKind::SwiDiscarded { id, number, reason } => {
            map.insert("swi_id".into(), json!(id));
            map.insert("swi_number".into(), json!(number));
            map.insert("reason".into(), json!(reason));
        }
        EventKind::SwiUnmatched {
            return_pc,
            to_mode,
            open_frames,
        } => {
            map.insert("return_pc".into(), json!(return_pc));
            map.insert("to_mode".into(), json!(to_mode));
            map.insert("open_frames".into(), json!(open_frames));
        }
        EventKind::Exception { vector, .. } => {
            map.insert("vector".into(), json!(vector));
        }
        EventKind::Irq { cause } | EventKind::Fiq { cause } => {
            map.insert("cause".into(), json!(cause));
        }
        EventKind::Mmio { op, address, value } => {
            map.insert("op".into(), json!(op));
            map.insert("mmio_address".into(), json!(address));
            map.insert("value".into(), json!(value));
        }
        EventKind::Dma { address, length } => {
            map.insert("dma_address".into(), json!(address));
            map.insert("length".into(), json!(length));
        }
        EventKind::CdCommand { command } => {
            map.insert("command".into(), json!(command));
        }
        EventKind::Timer { index, cause } => {
            map.insert("timer".into(), json!(index));
            map.insert("cause".into(), json!(cause));
        }
        EventKind::ModuleUnload { base, id, .. } => {
            map.insert("module_base".into(), json!(base));
            map.insert("module_id".into(), json!(id));
        }
        EventKind::ModuleLoad { base, entry, .. }
        | EventKind::ModuleEntry { base, entry }
        | EventKind::ModuleEntryExecuted { base, entry } => {
            map.insert("module_base".into(), json!(base));
            map.insert("module_entry".into(), json!(entry));
        }
        EventKind::PcReach { target } => {
            map.insert("target".into(), json!(target));
        }
        EventKind::MemoryWrite {
            address,
            value,
            width,
            old_value,
        } => {
            map.insert("memory_address".into(), json!(address));
            map.insert("value".into(), json!(value));
            map.insert("width".into(), json!(width));
            map.insert("old_value".into(), json!(old_value));
        }
        EventKind::ValueSeen { value, .. } => {
            map.insert("value".into(), json!(value));
        }
        EventKind::Breakpoint { address, .. } => {
            map.insert("breakpoint".into(), json!(address));
        }
        EventKind::Watchpoint {
            address,
            value,
            access,
        } => {
            map.insert("memory_address".into(), json!(address));
            map.insert("value".into(), json!(value));
            map.insert("access".into(), json!(access));
        }
        EventKind::Marker { label } => {
            map.insert("label".into(), json!(label));
        }
        EventKind::Reset {
            scope,
            cause,
            synthetic,
        } => {
            map.insert("scope".into(), json!(scope));
            map.insert("cause".into(), json!(cause));
            map.insert("synthetic".into(), json!(synthetic));
        }
        EventKind::Disc {
            action,
            same_disc,
            reset,
            ..
        } => {
            map.insert("action".into(), json!(action));
            map.insert("same_disc".into(), json!(same_disc));
            map.insert("reset".into(), json!(reset));
        }
        EventKind::Nvram { op, address, value } => {
            map.insert("op".into(), json!(op));
            map.insert("nvram_address".into(), json!(address));
            map.insert("value".into(), json!(value));
        }
        EventKind::CdStatus { status } => {
            map.insert("status".into(), json!(status));
        }
        EventKind::CdTrace {
            request,
            event,
            command,
            lba,
            sectors,
            sector_size,
            queued_bytes,
            remaining_sectors,
            status,
            cause,
            generation,
        } => {
            map.insert("request".into(), json!(request));
            map.insert("cd_event".into(), json!(event));
            for (key, value) in [
                ("command", *command),
                ("lba", *lba),
                ("sectors", *sectors),
                ("sector_size", *sector_size),
                ("queued_bytes", *queued_bytes),
                ("remaining_sectors", *remaining_sectors),
                ("status", *status),
                ("cause", *cause),
            ] {
                if let Some(value) = value {
                    map.insert(key.into(), json!(value));
                }
            }
            if let Some(generation) = generation {
                map.insert("generation".into(), json!(generation));
            }
        }
        EventKind::XbusSelect { device } => {
            map.insert("device".into(), json!(device));
        }
        EventKind::ModeChange { .. } | EventKind::ExceptionReturn { .. } => {}
    }
    map
}

/// Project one rich event onto Trace Event v1.
///
/// Returns `None` when an identifier is not a valid public token, so invalid
/// metadata is rejected instead of being written into a shared trace.
pub fn to_portable(event: &TraceEvent, run_id: &str, stream_id: &str, cpu: &str) -> Option<String> {
    if !token_ok(run_id) || !token_ok(stream_id) || !token_ok(cpu) {
        return None;
    }
    let mut value = json!({
        "schema_version": 1,
        "run_id": run_id,
        "stream_id": stream_id,
        "cpu": cpu,
        "sequence": event.sequence,
        "event": portable_event(&event.kind).as_str(),
        "registers": registers(event),
        "details": details(event),
    });
    if let Some(address) = event.address {
        value["address"] = Value::String(hex(address));
    }
    Some(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::EventKind;

    fn event(kind: EventKind) -> TraceEvent {
        TraceEvent::new(
            3,
            kind,
            0x100,
            10,
            20,
            0,
            "svc".into(),
            0x13,
            0,
            [0; 16],
            0,
            None,
        )
    }

    fn check_portable(line: &str) {
        let value: Value = serde_json::from_str(line).unwrap();
        for field in value.as_object().unwrap().keys() {
            assert!(
                [
                    "schema_version",
                    "sequence",
                    "cpu",
                    "event",
                    "registers",
                    "address",
                    "details",
                    "run_id",
                    "stream_id"
                ]
                .contains(&field.as_str()),
                "unknown field {field}"
            );
        }
        assert_eq!(value["schema_version"], 1);
        assert!(value["registers"]
            .as_object()
            .unwrap()
            .values()
            .all(|v| v.is_string()));
        assert!(value["details"].is_object());
        assert!(matches!(
            value["event"].as_str().unwrap(),
            "bios_call" | "bios_return" | "interrupt" | "memory_write" | "device_event"
        ));
    }

    #[test]
    fn swi_maps_to_bios_call() {
        let line = to_portable(
            &event(EventKind::SwiCall {
                id: 1,
                number: 0x42,
                args: [1, 2, 3, 4],
                depth: 1,
            }),
            "run1",
            "cpu0",
            "arm60",
        )
        .unwrap();
        check_portable(&line);
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["event"], "bios_call");
        assert_eq!(value["details"]["swi_number"], 0x42);
    }

    #[test]
    fn mmio_write_has_an_address() {
        let line = to_portable(
            &event(EventKind::Mmio {
                op: 1,
                address: 0x0340_0010,
                value: 7,
            }),
            "run1",
            "cpu0",
            "arm60",
        )
        .unwrap();
        check_portable(&line);
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["event"], "memory_write");
        assert_eq!(value["address"], "0x3400010");
    }

    #[test]
    fn invalid_identifiers_are_rejected() {
        let event = event(EventKind::Marker { label: "x".into() });
        assert!(to_portable(&event, "run 1", "cpu0", "arm60").is_none());
        assert!(to_portable(&event, "run1", "cpu/0", "arm60").is_none());
    }
}
