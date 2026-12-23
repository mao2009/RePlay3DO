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

## Safety rules

* Paths must resolve inside `--allowed-root`.
* `read_memory` is limited to `0x00000000..0x08000000` and 64 KiB per call.
* `run_frames` is limited to 600 frames per call.
* Memory writes require explicit debug mode.
* Every call is recorded in the server history (last 200).
* ROM/BIOS/NVRAM contents are only reachable through the emulated address
  space and the sandboxed paths.

## Example session

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"load_game","arguments":{"path":"game.cue"}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_frames","arguments":{"count":60}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"screenshot","arguments":{}}}
```
