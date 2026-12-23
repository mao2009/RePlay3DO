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

### Path confinement and TOCTOU

Threat model:

* **Local use** (default): the operator owns the machine and chooses
  `--allowed-root`. A local attacker who can already write inside that root is
  outside the intended sandbox boundary.
* **Exposed use** (untrusted MCP client, or a root writable by another user):
  the client controls path arguments, so path confinement and races matter.

`check_path` canonicalizes the requested path (or its parent when the last
component does not exist yet) and requires a strict descendant of the
canonical `--allowed-root`. This rejects `..`, absolute escapes and symlinks
that already point outside the root.

For `load_state`, confinement is verified **after** opening: on Linux the
server resolves `/proc/self/fd/<fd>` and rejects the descriptor unless its
target is inside the root. The descriptor, not the path, is authoritative, so a
symlink swapped between the check and the open is detected; the bytes are then
read from that same descriptor and bounded by `MAX_STATE_BYTES`. A round-trip
save/load test covers the normal path.

Residual risk (not claimed fixed):

* `save_state` still creates its atomic temp file through a path; a swapped
  parent directory could redirect the write. The file is exclusively created
  and renamed, so the final component is never followed as a symlink.
* `load_game` and disc references are opened by the media layer from paths;
  `allowed_root` is re-checked there, but there is no descriptor-identity check.
* On non-Linux platforms the post-open check falls back to the canonical path,
  so the race window is wider. Guarantees therefore differ by platform.
* No `openat2(RESOLVE_BENEATH)` / dirfd-relative access is used yet; that is the
  follow-up that would close the remaining window.

Recommendation: run the server with an `--allowed-root` that only the operator
can write, especially before exposing it to another process or network bridge.

## Example session

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"load_game","arguments":{"path":"game.cue"}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_frames","arguments":{"count":60}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"screenshot","arguments":{}}}
```
