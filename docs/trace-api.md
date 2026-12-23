# Trace and debugger API

This is the specification of the analysis interfaces added in round 19 B. The
implementation lives in `replay3do-trace` (machine independent) and
`replay3do-core::debugger` (machine integration).

## Versioning

* Rich event schema: `schema_version = 1` (`replay3do.trace.v1`).
* Portable event schema: Trace Event v1 (BiosDevKit).
* Save state version: **v5** (partial-frame progress included). v4 states are
  explicitly rejected: the CD device gained serialized fields after v4 and
  postcard has no field boundaries, so an old payload cannot be mapped safely.
  Debugger state (breakpoints, watches, trace rings, SWI frames, CD request
  IDs) is **not** part of a save state; a restore starts a new trace session.

Breaking changes to either trace schema require a new version and a migration
note in this document.

## Rust API

```rust
use replay3do_trace::{
    AifHeader, DiffOptions, InstructionRecord, TraceBuffer, TraceEvent, TraceFilter,
};
```

| Type | Purpose |
|---|---|
| `EventKind` | Tagged event payload (see below) |
| `TraceEvent` | Event plus CPU context, BIOS/media identity and sequence |
| `TraceFilter` | Kind, address-range and PC-range selection |
| `TraceBuffer` | Bounded ring with `dropped()` accounting |
| `InstructionRecord` | Normalized instruction record (5DO or RePlay3DO) |
| `TraceHeader` | Register header of a 5DO trace |
| `AifHeader` | Parsed ARM Image Format header |
| `DiffOptions` / `DiffReport` | Streaming differential comparison |
| `disasm::disassemble` | ARMv3 disassembly of one word |
| `portable::to_portable` | Trace Event v1 projection |

Machine integration:

```rust
machine.start_event_trace(limit, TraceFilter::default());
machine.start_instruction_trace(limit);
machine.set_breakpoint(0x2c588, None);
machine.set_watchpoint(0x400, 0x4ff, WatchAccess::Write, Some(0xD13D1014));
machine.add_value_watch(0xD13D1014, true, true);
machine.debugger_step(1000);
machine.run_frames(600)?;
let text = machine.trace_jsonl();
let insns = machine.instruction_trace_text();
let counts = machine.trace_counts();
```

## Rich event JSONL

One event per line:

```json
{
  "schema_version": 1,
  "sequence": 42,
  "kind": {"type": "swi_call", "number": 65536, "args": [0, 1, 2, 3]},
  "pc": 181640,
  "instruction": 123456,
  "cycle": 987654,
  "frame": 330,
  "mode": "svc",
  "cpsr": 536871187,
  "spsr": 16,
  "registers": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
  "address": 8,
  "bios_crc32": 1022852650,
  "media": "game.cue"
}
```

* `sequence` is monotonic per trace.
* `instruction` and `cycle` are the CPU counters at capture time.
* `registers` is r0..r15; `cpsr`/`spsr` are separate.
* `address` is present when the event is about an address.
* `media` is the disc path label; it is omitted when no disc is inserted.
* Paths and register values are local debugging data. Do not publish traces
  from copyrighted media without review.

## Event kinds

`kind.type` is one of:

`swi_call`, `swi_return`, `swi_discarded`, `swi_unmatched`, `exception`, `exception_return`,
`mode_change`, `irq`, `fiq`, `mmio`, `dma`, `cd_command`, `cd_status`, `timer`,
`module_load`, `module_entry`, `module_entry_executed`, `module_unload`,
`cd_trace`, `pc_reach`, `memory_write`, `value_seen`,
`breakpoint`, `watchpoint`, `reset`, `disc`, `nvram`, `xbus_select`, `marker`.

SWI frames carry an `id` and a `depth`. A `swi_return` is emitted only when the
exception return matches a frame's caller mode *and* return address (and task
identity when both sides know it). A unique PC/mode match without task identity
is reported as `context_verified: false` (CONTEXT_UNVERIFIED_MATCH), never as
an exact match. Returns with no candidate are `swi_unmatched`; several
candidates are counted as ambiguous. Frames are matched non-LIFO and other
tasks' frames are kept. A reset or trace-session restart discards open frames
with `swi_discarded`/session-boundary accounting. IRQ/FIQ returns never pop a
SWI frame.

`reset` events carry a `scope` (`begin`, `machine`, `cpu`, `cd`, `xbus`,
`complete`) and a `cause` (`explicit`, `clio`, `disc_swap`). `disc` events
carry the action, the media labels, the same-disc flag and whether a reset was
performed. `nvram` events carry an op (`read`, `write`, `flush_ok`,
`flush_error`, `flush_skipped`, `restore`), an address and, for persistence
events, the NVRAM CRC32 - never the save data itself.

Payload fields are documented by `EventKind` in
`crates/replay3do-trace/src/event.rs`.

## Portable Trace Event v1

`portable::to_portable(event, run_id, stream_id, cpu)` maps the rich event to
the BiosDevKit schema:

| Rich kind | Portable `event` |
|---|---|
| `swi_call` | `bios_call` |
| `swi_return` | `bios_return` |
| `irq`, `fiq` | `interrupt` |
| `mmio` write, `memory_write`, `watchpoint` | `memory_write` |
| everything else | `device_event` |

`schema_version`, `run_id`, `stream_id`, `cpu`, `sequence`, `event`,
`registers` (string values), `address` (string) and `details` (numeric
details) are the only emitted fields. Invalid identifiers (not a public token,
or a digest-looking token) are rejected with `None`.

BiosDevKit's own differential tool reports only a sanitized first difference
(lane index, record index, event kinds), not register values or context. Use
RePlay3DO's `trace-diff` for debugging; use the portable projection when a
trace must be exchanged.

## Differential comparison

`DiffOptions`:

| Field | Meaning |
|---|---|
| `format` | `Auto` (per line), `Instruction`, `EventJson` |
| `context` | matched records kept before the divergence, and read after it |
| `window` | bounded resynchronization look-ahead |
| `max_divergences` | stop after this many |
| `address_min` / `address_max` | restrict records by related address or PC |
| `event_filter` | restrict JSON events by event name |
| `compare_registers` | include register fields |
| `ignore_fields` | field names excluded from comparison (for example `cpsr`) |
| `strict` | one-sided fields are divergences instead of partial matches |

`DiffReport` contains an overall `MatchStatus`, record counts consumed, skipped
lines, matched records, strict/partial counts, comparable and one-sided field
counts, missing records, unparsable lines, the divergences, context
before/after, a truncation flag and `identical`.

`MatchStatus` is `STRICT_MATCH`, `PARTIAL_MATCH`, `DIVERGED`, `UNCOMPARABLE`,
`INCOMPLETE` or `INPUT_ERROR`. Input failures are returned as a typed
`DiffError` (`Io`, `LineTooLong`, `InvalidUtf8`, `InvalidOptions`); they are
never reported as a match. The CLI prints `INPUT_ERROR` JSON and exits non-zero
on failure.

Field values are typed (`CanonicalValue`: integer, float, string, boolean,
null, array, object), so `1`, `"1"`, `true` and `null` are distinct. Numeric
strings are only normalized for schema-defined numeric fields (the portable
`address` and `registers` values); a general string is never reinterpreted.

Value watches can be restricted to registers with
`add_value_watch_masked(value, registers, memory, register_mask)` (bit 0 =
r0). Write watches (`add_write_watch(start, end)`) record `memory_write`
events for a range without stopping.

Limits: 1 MiB per input line, 4096 bytes per retained string, look-ahead window
<= 65536, context <= 10000, divergences <= 10000.

A `Divergence` has `kind` (`missing`, `extra`, `changed`, `ambiguous`), the
aligned index, source line numbers, both raw records, `changed_fields` and
`uncomparable_fields`.

## MCP tools

Always available (observation only):

| Tool | Arguments |
|---|---|
| `debugger_status` | - |
| `debugger_get_registers` | - (live + banked) |
| `debugger_get_memory_map` | - |
| `debugger_disassemble` | `address`, `count` (1..=256) |
| `debugger_get_events` | `limit` (1..=1000), `after_sequence`, `kind[]`, `address_min`, `address_max` |
| `debugger_trace_query` | `limit`, `kind[]`, `address_min`, `address_max`, `pc_min`, `pc_max` |

Available only with `--debug` (they change debugger state or stop execution):

`debugger_pause`, `debugger_resume`, `debugger_step` (`count` <= 1,000,000),
`debugger_set_breakpoint` (`address`, optional `condition`),
`debugger_clear_breakpoints`, `debugger_set_watchpoint`
(`address`, `end_address?`, `access?`, `value?`), `debugger_clear_watchpoints`,
`debugger_add_value_watch` (`value`, `registers?`, `memory?`),
`debugger_trace_start` (`limit` <= 1,000,000, filters),
`debugger_trace_stop`, `debugger_scan_modules` (mutates debugger state only),
`debugger_run_until` (`address?`, `max_instructions` <= 10,000,000).

Breakpoint conditions are objects:

```json
{"type": "register_equals", "register": 0, "value": 353769492}
{"type": "memory_equals", "address": 1024, "value": 16}
{"type": "mode_is", "mode": "svc"}
```

## Safety properties

* Observation never writes guest memory or CPU state (tested by comparing two
  machines, one traced and watchpointed, after the same run).
* All buffers are bounded (event count and retained bytes) and report drops;
  single oversized events are rejected and counted.
* SWI frames, modules, breakpoints, watchpoints and value watches are capped
  (256 each; SWI frames 256 deep).
* Address arguments must stay below the 3DO address space limit
  (`0x08000000`) and be 32-bit.
* MCP path arguments stay inside `--allowed-root`; the debugger tools take no
  paths.
* Memory writes remain debug-only and outside the debugger.
