# RePlay3DO MCP Server

RePlay3DO is MCP-first: the MCP server exposes the same `Machine` API as the
CLI and libretro core.

## Transport

Newline-delimited JSON-RPC 2.0 over stdio (the MCP stdio transport). Start it
with:

```sh
replay3do mcp --bios panafz10.bin --disc game.cue [--allowed-root DIR] [--debug]
```

`--allowed-root` (default: current directory) sandboxes every path argument.
`--debug` enables destructive debugger tools such as `write_memory`; they are
not registered otherwise.

## Protocol

* `initialize` -> protocol version `2025-06-18`, `tools` capability,
  `serverInfo {name: "replay3do", version}`.
* `notifications/initialized` is accepted (no response).
* `ping`, `tools/list`, `tools/call` are implemented.

## Tools

| Tool | Arguments | Notes |
|---|---|---|
| `emulator_status` | - | state, registers, performance, NVRAM |
| `load_game` | `path` | insert a disc image |
| `start`, `pause`, `resume`, `reset`, `stop` | - | execution control |
| `step_frame` | - | exactly one field |
| `run_frames` | `count` | 1..=600 |
| `controller_input` | `port`, `buttons`/`press`/`release` | button names |
| `screenshot` | - | base64 BMP image content |
| `insert_disc` | `index` or `path` | swap policy applies |
| `eject_disc` | - | |
| `save_state` / `load_state` | `path` | inside allowed root |
| `read_memory` | `address`, `length` | bounded, emulated address space only |
| `read_registers` | - | ARM60 registers |
| `get_nvram_info` | - | path, size, CRC32 |
| `get_logs` | `limit` | recent log lines |
| `get_performance` | - | counters |
| `write_memory` | `address`, `data` | **debug mode only** |
| `debugger_status` | - | pause state, stop reason, breakpoints, watchpoints, modules, trace counters |
| `debugger_get_registers` | - | live r0-r15, CPSR/SPSR and banked r13/r14/SPSR per mode |
| `debugger_get_memory_map` | - | modelled 3DO address map |
| `debugger_disassemble` | `address`, `count` | 1..=256 instructions, read-only |
| `debugger_get_events` | `limit`, `after_sequence`, `kind[]`, `address_min`, `address_max` | retained structured events |
| `debugger_trace_query` | `limit`, `kind[]`, `address_min`, `address_max`, `pc_min`, `pc_max` | counts plus filtered events |
| `debugger_scan_modules` | - | **debug mode only**, scan DRAM for AIF headers |
| `debugger_run_until` | `address?`, `max_instructions` | **debug mode only**, bounded run |
| `debugger_pause` / `debugger_resume` | - | **debug mode only** |
| `debugger_step` | `count` | **debug mode only**, at most 1,000,000 instructions |
| `debugger_set_breakpoint` | `address`, `condition?` | **debug mode only** |
| `debugger_clear_breakpoints` | - | **debug mode only** |
| `debugger_set_watchpoint` | `address`, `end_address?`, `access?`, `value?` | **debug mode only** |
| `debugger_clear_watchpoints` | - | **debug mode only** |
| `debugger_add_value_watch` | `value`, `registers?`, `memory?` | **debug mode only** |
| `debugger_trace_start` / `debugger_trace_stop` | `limit?`, filters | **debug mode only** |

## Safety rules

* Paths must resolve inside `--allowed-root`.
* `read_memory` is limited to `0x00000000..0x08000000` and 64 KiB per call.
* `run_frames` is limited to 600 frames per call.
* Memory writes and debugger controls require explicit debug mode; observation
  and disassembly tools are always available.
* Debugger queries return at most 1000 events and disassemble at most 256
  instructions per call.
* Every call is recorded in the server history (last 200).
* ROM/BIOS/NVRAM contents are only reachable through the emulated address
  space and the sandboxed paths.

### Path confinement and TOCTOU (residual risk)

`check_path` canonicalizes the requested path (or its parent when the last
component does not exist yet) and requires a strict descendant of the
canonical `--allowed-root`. This rejects `..`, absolute escapes and symlinks
that point outside the root at check time.

Residual risk: between the check and the actual open/write, another process
that can write inside the allowed root could replace a path component with a
symlink (classic time-of-check/time-of-use). The server does not yet use
`openat2(RESOLVE_BENEATH)` or dirfd-relative opens, which would close this
window atomically. Current mitigations:

* `--allowed-root` is an operator choice; do not point it at a directory
  writable by untrusted users.
* Save states are written through an exclusively created random temp file in
  the destination directory and renamed, so the final component is never
  followed as a symlink.
* Disc images are opened through the media crate's `allowed_root`
  confinement, which re-checks CUE/M3U references.

Closing the race fully (openat2 on Linux, `O_NOFOLLOW` plus directory handles
elsewhere) is tracked as follow-up work; it is not claimed as fixed.

## Example session

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"load_game","arguments":{"path":"game.cue"}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_frames","arguments":{"count":60}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"screenshot","arguments":{}}}
```
