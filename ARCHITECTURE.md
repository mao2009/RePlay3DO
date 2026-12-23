# RePlay3DO Architecture

## Goals

* Pure Rust, no C/C++ emulation core.
* One shared core for every front end (CLI, MCP, libretro, GUI).
* Linux first, cross platform where the toolchain exists.
* AI/MCP first interfaces.
* Honest partial emulation: unsupported behaviour is counted or reported,
  never silently reported as success.

## Workspace layout

```
crates/
  replay3do-cpu/      ARM60 (ARMv3) interpreter + Bus trait
  replay3do-media/    CUE/BIN, ISO, M3U, ZMD, disc swap policy
  replay3do-dsp/      DSP memories, DAC, sample timing
  replay3do-madam/    MADAM registers, VDL display, CEL blitter
  replay3do-clio/     CLIO registers, interrupts, timers, DSP window
  replay3do-trace/    trace events, normalization, disassembly, AIF, diffing
  replay3do-core/     machine, system bus, CD-ROM, input, NVRAM, save states,
                      debugger (breakpoints, watchpoints, structured trace)
  replay3do-cli/      `replay3do` command line interface
  replay3do-mcp/      MCP stdio server
  replay3do-libretro/ libretro C ABI core
  replay3do-gui/      minimal minifb desktop GUI
  replay3do-test/     integration tests
docs/                 progress and verification notes
scripts/              helper scripts
.github/workflows/    CI
```

Dependency direction is acyclic:

```
cpu
media
dsp
madam
clio -> dsp
trace (independent)
core -> cpu, media, dsp, madam, clio, trace
cli, mcp, libretro, gui -> core, trace
test -> core, media
```

## Machine model

`replay3do_core::Machine` owns:

* `Arm60` CPU state,
* `DeviceBus` (RAM, ROM, NVRAM, MADAM, CLIO, CD-ROM, controller input,
  `MediaManager`),
* frame/audio counters and logs.

The CPU talks to the bus through the `replay3do_cpu::Bus` trait, so the CPU
crate has no dependency on the machine.

### Execution

* One ARM instruction is one CPU cycle plus bus wait states.
* A field is `12_500_000 / 60 = 208_333` cycles (`CYCLES_PER_FRAME`).
* Every instruction calls `Bus::tick(1)`, which advances CLIO timers and the
  DSP sample clock.
* `run_frame` also honours CLIO reset requests and IRQ/FIQ lines.
* After each field the MADAM VDL walker renders the framebuffer and the DSP DAC
  samples are drained into the audio queue.

### Memory map

| Range | Device |
|---|---|
| `0x00000000..0x00300000` | 2 MiB DRAM + 1 MiB VRAM |
| `0x03000000..0x030FFFFF` | BIOS ROM (overlayed at 0 until a DRAM write) |
| `0x03100000..0x031FFFFF` | NVRAM window (`+0x40000`), diagnostic port |
| `0x03200000..0x032FFFFF` | SPORT controller ports |
| `0x03300000..0x033007FF` | MADAM registers |
| `0x03400000..0x034FFFFF` | CLIO; XBUS CD-ROM at `+0x500..0x600` |
| `0x06000000..0x060FFFFF` | ANVIL ROM alias |

The ARM60 is big-endian (BE-32); all multi-byte memory accesses use big-endian
byte order. While the ROM overlay is active, reads below `0x03000000` return
ROM; the first write to DRAM disables the overlay, matching the 3DO boot
sequence.

## Devices

### CPU (`replay3do-cpu`)

ARMv3 integer instruction set: data processing with shifts, multiplies (32 and
64 bit), swaps, halfword/signed transfers, single and block transfers,
branches, MRS/MSR, SWI and the seven ARM exceptions with banked registers
(including FIQ `r8-r12` banking). Coprocessor instructions raise the undefined
exception. PC reads apply the ARM pipeline offset (+8). Diagnostics counters
track undefined and coprocessor encodings.

### MADAM (`replay3do-madam`)

* 2048-register window, PLUT, framebuffer (ARGB8888, max 1024x480).
* VDL walking with 16 bpp direct and 8 bpp CLUT line rendering.
* CEL engine: walks the CCoB list, blits 1/2/4/6/8/16 bpp cels with PLUT
  lookup, axis-aligned nearest-neighbour scaling, clipping and skip/last
  flags. Rotated/sheared/surface-mapped cels are counted as unsupported.
* All addresses are offsets into the full 3 MiB RAM window, so CCoB and cel
  data may live in DRAM or VRAM.

### Tracing and debugging (`replay3do-trace`, `replay3do-core::debugger`)

* `replay3do-trace` is machine independent: rich event model, bounded
  buffers and filters, instruction-record normalization (5DO and RePlay3DO),
  ARMv3 disassembler, AIF header parser, streaming differential comparison,
  and the BiosDevKit Trace Event v1 projection.
* The CPU keeps an optional bounded event log (exception entry/return, SWI
  number, mode changes). The machine drains it after every instruction and
  enriches it with the register snapshot, cycle/instruction counters,
  BIOS/media identity and the CLIO interrupt cause.
* The bus keeps an optional per-step access log (reads, writes, XBUS DMA) that
  feeds MMIO events, memory watchpoints, value watches and CD command events.
* The debugger owns PC breakpoints (optional register/memory/mode condition),
  memory watchpoints, value watches, module regions with entry detection,
  step budgets and stop reasons. It only reads; it never writes guest state.
* All buffers are bounded and disabled by default. See `docs/debugging.md` and
  `docs/trace-api.md`.

### CLIO (`replay3do-clio`)

* 64 KiB register window.
* Two interrupt pending/mask pairs; IRQ from pair 1, FIQ from pair 0.
* Eight down-counters with reload and interrupt.
* DSP window routing (data/instruction memory, semaphore, start/stop, reset).

### DSP (`replay3do-dsp`)

Instruction/data memory, DAC registers, a 44.1 kHz stereo sample FIFO and
sample timing. The interpreter executes the 16 ALU operations, the barrel
shifter subset, flags, operand fetch/writeback and basic control flow (jump,
jsr, RTS, branch-on-accumulator, sleep). Conditional branches and the exact
register-file mapping are not implemented and are counted.

### CD-ROM (`replay3do-core::cdrom`)

XBUS FIFO interface speaking the 3DO drive protocol: 7-byte command packets
written to `0x580`, response bytes read from `0x580`, sector data from `0x5C0`.
Drive identification commands (`0x82`, `0x8B`, `0x8C`, `0x8D`) and the
MSF-addressed read command (`0x10`) are implemented. Unsupported commands are
counted and never answered as success.

### Media (`replay3do-media`)

`DiscBackend` trait with CUE/BIN, ISO, ZMD and CHD (`chd-rs`) implementations.
`MediaManager` owns all known discs, the inserted disc, the swap policy and the
ZMD media selection. ZMD support uses the `zmd-core` crate and enumerates every
media object in the manifest. CHD reads raw frames directly from the archive
but does not parse the embedded track table yet.

### Save states (`replay3do-core::savestate`)

`R3DOS` magic + format version + bincode payload containing CPU, RAM, NVRAM,
MADAM, CLIO/DSP, CD-ROM, reset request, overlay flag, media paths/index, ZMD
media selection, swap policy, input state and frame count. The payload is
byte-limited and every restored buffer is size-validated before use. Media is
stored by path and reopened before any machine state is replaced, so a failed
load leaves the machine untouched; disc data is never embedded.

## Front ends

* **CLI** - `run`, `inspect`, `screenshot`, `benchmark`, `debug`, `verify`,
  `mcp`; JSON output, exit codes (0/1/2/3) and wall-clock timeouts.
* **MCP** - newline-delimited JSON-RPC over stdio, 20 tools, path sandboxing,
  bounded frame runs and memory reads, debug-only memory writes.
* **libretro** - full core lifecycle, video/audio/input callbacks, save states,
  memory interface, disk control (basic and extended), core options and BIOS
  search in the system directory.
* **GUI** - minifb window, in-window disc browser, keyboard input, pause,
  reset, disc swap, save/load state and volume setting. No audio output or
  gamepad backend yet.
