# Debugging and analysis

RePlay3DO exposes one observation layer used by the CLI, the MCP server and
external tooling. It records *what the machine already did* and never changes
guest state.

Everything is opt-in and bounded:

| Buffer | Bound | Option |
|---|---|---|
| Structured events | ring, default 65,536, max 1,000,000 | `--event-limit` |
| Retained event bytes | default 64 MiB, max 256 MiB | `TraceBuffer::set_byte_limit` |
| One input line (diff) | 1 MiB | fixed |
| Instruction records | ring, default 262,144, max 4,000,000 | `--instruction-limit` |
| Per-step bus accesses | 4,096 | fixed |
| Event budget | optional | `--event-budget` |
| MCP event query | 1,000 events | fixed |
| MCP disassembly | 256 instructions | fixed |

## Capturing a trace

```sh
replay3do trace \
  --bios boot-rom.bin --disc game.cue --frames 600 \
  --events events.jsonl --instructions insns.txt \
  --event-limit 400000 --instruction-limit 500000
```

Useful selectors:

```sh
# Only SWI and interrupt events.
replay3do trace ... --filter swi_call,swi_return,fiq,irq --events events.jsonl
# Only events touching the XBUS window.
replay3do trace ... --address-min 0x03400000 --address-max 0x0340ffff
# Stop when Operator's error family is produced.
replay3do trace ... --value 0xD13D1014 --events events.jsonl
# Stop at a PC, or on any exception.
replay3do trace ... --break-pc 0x2c588 --stop-on-exception
# Watch an address range for writes of a specific value.
replay3do trace ... --watch 0x400-0x4ff:w=0xD13D1014
# Register and watch a module image.
replay3do trace ... --module 0x36500:0x1390:0x38230:operamath
# Record every write to one field without stopping.
replay3do trace ... --write-trace 0x1f2a58-0x1f2a5b
# Narrow a value watch to r0 and disable the memory half.
replay3do trace ... --value 0xD13D1014 --value-register r0 --value-registers-only
# Dump guest memory after the stop.
replay3do trace ... --dump-addr 0x1f2a00 --dump-len 128
```

`--scan-modules` scans DRAM for AIF headers after the run.
`--portable out.jsonl` additionally writes the BiosDevKit Trace Event v1
projection (see `docs/trace-api.md`).

`-` as an output path writes to stdout.

## Instruction-level traces

`--instructions` writes one canonical line per executed instruction:

```
I pc=03004144 cpsr=000000d3 insn=e321f0d3 r0=... r15=03004144
```

`pc` and `cpsr` are the state *before* the instruction; the registers are the
state before the instruction as well. While the boot ROM overlay is active,
the PC is reported at its physical ROM address (`0x03000000 + offset`) so the
trace can be compared with emulators that report the ROM view.

## Differential comparison

```sh
replay3do trace-diff reference.txt replay3do.txt \
  --format instruction --context 5 --window 4096 \
  --ignore-field cpsr
```

* `--format instruction|event|auto` selects the dialect. Instruction input
  accepts 5DO's `PC CPSR INSN disassembly` lines, RePlay3DO canonical lines
  and RePlay3DO canonical lines with registers.
* Records are aligned by key (PC for instructions, event name plus address for
  events), with a bounded look-ahead window for insertions/deletions.
* A mismatch with the same key is reported as `changed` with the list of
  fields that differ.
* Fields one side does not record (5DO instruction lines carry no registers)
  are listed as `uncomparable`, not treated as differences.
* `--ignore-field cpsr` is useful for reference emulators whose first CPSR
  samples are stale.
* `--json` emits the full report; the exit code is 1 when the traces differ.

The comparison is streaming: only the context ring and the look-ahead window
are held in memory.

`scripts/compare-5do.sh` automates the whole cycle (5DO reference trace,
RePlay3DO trace, diff) when `BIOS`, `DISC` and `FIVE_DO` are set:

```sh
BIOS=boot-rom.bin DISC=game.cue FIVE_DO=/path/to/FiveDo.Cli \
  scripts/compare-5do.sh --ignore-field cpsr
```

It writes the traces to a temporary directory and deletes them on exit.

## Debugger

`debug` runs the machine, then prints the register snapshot and optional
views:

```sh
replay3do debug --bios boot-rom.bin --disc game.cue \
  --break-pc 0x2c588 --step 1000 --banked --memory-map \
  --disasm 0x2c500:24 --value 0xD13D1014
```

* `--step N` executes exactly N instructions (bounded to 1,000,000) and stops.
* `--break-pc` sets a PC breakpoint (repeatable).
* `--watch ADDR[-END][:r|w|rw][=VALUE]` sets a memory watchpoint.
* `--value` stops when the value appears in a register or a memory write;
  `--value-register` narrows the register set and `--value-registers-only`
  disables the memory half.
* `--write-trace ADDR[-END]` records writes as events without stopping.
* `--stop-on-exception` stops on the next delivered exception.
* `--banked` prints the banked r13/r14/SPSR per mode.
* `--memory-map` prints the modelled address map.

MCP exposes the same controls as `debugger_*` tools, including
`debugger_run_until` for a bounded run to a PC or the next stop.

`replay3do disasm` decodes a raw file or guest memory, and
`replay3do aif` parses an ARM Image Format header:

```sh
replay3do disasm boot-rom.bin --address 0x03000000 --count 32
replay3do aif module.bin --address 0x36500
```

## Event kinds

| Kind | Meaning |
|---|---|
| `swi_call` | SWI delivered, with number and r0-r3 arguments |
| `swi_return` | SWI handler returned, with the r0 return value |
| `exception` | Other exception entry (undefined, abort, reset) |
| `exception_return` | CPSR restored from SPSR |
| `mode_change` | Guest MSR changed the CPU mode |
| `irq` / `fiq` | Interrupt delivered, with the CLIO pending cause |
| `mmio` | MMIO read/write with address and value |
| `dma` | XBUS DMA into RAM |
| `cd_command` | CD command byte accepted by the drive (raw MMIO view) |
| `cd_trace` | Device-level CD/XBUS event with request id and explicit units |
| `fifo_drained` | CD data FIFO for a READ emptied (not OS I/O completion) |
| `timer` | CLIO timer event |
| `module_load` | AIF header discovered at a DMA target or by scan |
| `module_entry` | PC reached a registered module region |
| `module_entry_executed` | The entry instruction actually retired |
| `module_unload` | Module region replaced, unloaded or invalidated |
| `swi_unmatched` | Supervisor return with no matching frame |
| `pc_reach` | Watched PC reached |
| `memory_write` | Watched memory write |
| `value_seen` | Watched value appeared in a register or memory write |
| `breakpoint` / `watchpoint` | Debugger stop |
| `reset` | Reset scope and cause |
| `disc` | Disc insert/eject/swap with media identity |
| `nvram` | NVRAM access and persistence (checksum, never contents) |
| `cd_status` | CD status byte read |
| `xbus_select` | XBUS device selection |
| `swi_discarded` | SWI frame abandoned (reset, limit or ambiguous return) |
| `marker` | Free-form annotation |

SWI calls and returns are paired by frame id. A return only closes a frame when
its caller mode and return address match; IRQ/FIQ returns and unrelated
Supervisor returns do not. Mismatches are reported as `swi_discarded` and a
reset discards every open frame.

## Operator analysis workflow

1. Trace with `--events` and `--value 0xD13D1014` (exact watched value).
2. If the exact value never appears, widen to the error family: watch
   `0xD13D1000` in memory, or filter `swi_return` and inspect the returned
   values.
3. Register the loaded module with `--module` (or let `--scan-modules` find
   it) and check whether `module_entry` is emitted.
4. Compare a reference emulator's instruction trace with
   `trace-diff --format instruction`.

OS-specific interpretation lives in this workflow and in the trace consumer,
not in the emulator: the machine only reports architectural events.

## Round 19 B real-ROM results

Environment: oss-3do-bios pinned build (commit `72caebf`, sha256
`22a16ce73206568b008cdfdd826147fdd6c6f9f9189d9cfada27b5724b1cd7dc`) and
Psychic Detective Disc 1. Neither the BIOS nor the disc image is stored in
this repository, and no trace or memory dump is committed (traces contain
BIOS instruction words and RAM contents).

Commands (paths abbreviated):

```sh
5DO:      FiveDo.Cli trace game.cue --bios oss-3do-bios.bin \
            --frames 0 --trace-frames 10 --ring 3000000 --out ref.txt
RePlay3DO: replay3do trace --bios oss-3do-bios.bin --disc game.cue \
            --frames 10 --instructions r3do.txt --instruction-limit 3000000 \
            --events events.jsonl --event-limit 300000
Compare:  replay3do trace-diff ref.txt r3do.txt --format instruction \
            --context 4 --window 4096 --ignore-field cpsr
```

Observed (aggregate only):

* 61,274 instructions matched by PC across the first ten frames.
* The first meaningful control-flow divergence is at BIOS wait code around
  `0x03003664`/`0x03003688`: the reference takes the `cmp r3,#0x108` fall-through
  path, while RePlay3DO branches with `r3 = 0`. This points at a CD status/data
  value difference, not at CPU semantics.
* The reset-vector CPSR differs (`0x13` in the reference for the first two
  samples, `0xD3` in RePlay3DO). The ARM60 reset value is SVC with I and F set
  (`0xD3`); the reference's first samples appear stale, and both agree from the
  third instruction on.
* In 600 frames RePlay3DO records 158 SWI calls and returns, 660 FIQ
  deliveries (CLIO causes `0xB`, `0x109`, `0x209`, `0xD`), 9 XBUS DMAs, and one
  AIF module load (`operamath`, base `0x36500`, entry `0x38230`) with **no**
  module-entry event.
* One SWI (`0x10000`, from PC `0x2c588`, frame 330) returns `0xD13D1019`, a
  member of the Operator error family. The exact watched value `0xD13D1014`
  was not produced in this run.

Interpretation: the infrastructure is usable for Operator analysis, and it
already isolates two concrete leads (the `r3` CD wait divergence and the
loaded-but-never-entered operamath module). It does not by itself prove a root
cause.
