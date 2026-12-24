# Differential Analysis Framework - Reuse Notes

This document records which pieces of RePlay3DO's differential-analysis
tooling are machine independent and could later be shared with RePlaySS,
RePlayPSX, compatible-BIOS projects or other OSS emulators. No new repository
or shared crate was created in this round (Owner restriction).

## What exists today

| Piece | Location | Machine-specific? |
|---|---|---|
| PC trace `(pc, sp, lr)` | `Machine::enable_pc_trace` | no (fields are generic) |
| Distinct-PC set | `Machine::enable_pc_set` | no |
| PC-tagged MMIO trace `(op, addr, value, pc)` | `DeviceBus::enable_mmio_trace` | partly (address classification) |
| Ring buffer / bounded trace | `Machine` | no |
| Reference instrumentation pattern | isolated copy + env-gated logging | no |
| Memory image dump and comparison | `--dump-ram`, save states | partly (memory layout) |
| Save-state comparison | `SaveState` (bincode) | partly (device set) |
| Trace normalization (collapse repeated polls) | ad-hoc scripts in this round | no |
| First-divergence search | ad-hoc scripts in this round | no |
| PC-set difference | ad-hoc scripts in this round | no |

## Recommended shared model

### Trace event schema (machine neutral)

```
kind    u8     P=pc, R=mmio read, W=mmio write, D=dma, I=irq, F=frame
addr    u32    pc or bus address
value   u32    read/write value or dma length
aux     u32    pc for MMIO events, spare otherwise
```

Text wire format (one event per line, hexadecimal, order fixed):

```
P 00000000 00000000 00000000
R 03400034 0000000a 03001a24
W 03400580 00000012 030005c4
D 00200000 00002048 00000000
F 00000001 00000000 00000000
```

JSONL is an optional alternative for tools that prefer structure
(`{"k":"R","a":"0x3400034","v":"0xa","p":"0x3001a24"}`). Both are trivial to
emit from any language, including non-Rust reference emulators.

### Machine profile (the only machine-specific part)

```rust
pub trait MachineProfile {
    /// Classify an address: ram, rom, mmio, unmapped, ...
    fn region(&self, addr: u32) -> &'static str;
    /// Human name of a register or source file for reports.
    fn describe(&self, addr: u32) -> String;
    /// Nominal frame boundary in cycles (for aligning traces).
    fn cycles_per_frame(&self) -> u64;
    /// Memory regions exposed by save states.
    fn memory_regions(&self) -> &[(&'static str, u32, u32)];
}
```

A non-Rust reference emulator only needs to emit the text trace; it does not
need the trait.

### Operations to share

1. **Normalize**: collapse consecutive events with the same `(kind, addr)`
   keeping the last value (removes poll-loop length differences).
2. **Align**: longest common prefix of normalized traces.
3. **First divergence**: report the first differing event with N context
   events on both sides.
4. **PC-set diff**: set difference, grouped into contiguous ranges (finds code
   the candidate never executes).
5. **Region histogram**: count events per classified region.
6. **Memory diff**: compare two images of the same region, report runs of
   differing bytes and the first offset.
7. **Replay**: re-run with a recorded input script for reproducibility.

### Proposed interfaces (future)

* CLI `trace-tools normalize|diff|pcs|regions|memdiff` operating on the text
  format.
* MCP tools `trace_diff` and `memory_diff` returning the same JSON report.
* Per-machine adapter crate providing `MachineProfile`.

## Reuse assessment

| Feature | Reusable | Notes |
|---|---|---|
| Text trace schema | yes | language independent |
| Normalize / align / diff algorithms | yes | pure data processing |
| PC-set range grouping | yes | |
| Memory image diff | yes | needs region descriptors |
| Input replay | yes | script format is generic |
| Address classification | no | per machine (3DO map here) |
| Register naming | no | per machine |
| Media/disc handling | no | per machine |
| Save-state format | partly | each machine's device set differs |

## What was not done

No shared crate was extracted, no new repository was created and no MCP tool
was added this round. The ad-hoc comparison scripts are kept in the development
record only; extracting them is a candidate for a later round.


## Round 19 B implementation

The ad-hoc pieces listed above are now a crate: `replay3do-trace` provides the
machine-neutral event model, bounded buffers, instruction normalization
(including the 5DO dialect), ARMv3 disassembly, AIF parsing, streaming
first-divergence comparison, and a BiosDevKit Trace Event v1 projection.
`replay3do-core::debugger` binds it to the machine (CPU event log, bus access
log, breakpoints, watchpoints, value watches, module entry detection).

See `docs/debugging.md` for the CLI workflow and `docs/trace-api.md` for the
schema and MCP tools. The machine-specific parts stay in core; every other
piece can be lifted into another OSS emulator unchanged.
