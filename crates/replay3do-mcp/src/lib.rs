//! MCP (Model Context Protocol) stdio server for RePlay3DO.
//!
//! Transport: newline-delimited JSON-RPC 2.0 over stdin/stdout (the MCP stdio
//! transport). Every tool returns structured JSON in a text content block.
//! Screenshots are returned as base64 BMP image content.
//!
//! Safety:
//! * file path arguments must resolve inside the configured allowed root,
//! * `read_memory` is limited to the emulated address space and a bounded
//!   length,
//! * memory writes are only exposed in debug mode (not registered otherwise).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use base64::Engine;
use replay3do_core::{
    Machine, PAD_A, PAD_B, PAD_C, PAD_DOWN, PAD_LEFT, PAD_RIGHT, PAD_START, PAD_UP,
};
use serde_json::{json, Value};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const SERVER_NAME: &str = "replay3do";
pub const MAX_FRAMES_PER_CALL: u64 = 600;
pub const MAX_MEMORY_READ: usize = 65536;
/// Highest valid address in the 3DO memory map (ANVIL ROM alias + 1 MiB).
pub const ADDRESS_SPACE_LIMIT: u32 = 0x0800_0000;

/// A tool-level error returned to the MCP client.
#[derive(Debug, Clone)]
pub struct ToolError(pub String);

impl ToolError {
    fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl From<replay3do_core::MachineError> for ToolError {
    fn from(value: replay3do_core::MachineError) -> Self {
        Self(value.to_string())
    }
}

impl From<std::io::Error> for ToolError {
    fn from(value: std::io::Error) -> Self {
        Self(value.to_string())
    }
}

/// One MCP server instance bound to one emulated machine.
pub struct McpServer {
    pub machine: Machine,
    allowed_root: PathBuf,
    debug: bool,
    history: Vec<Value>,
}

impl McpServer {
    pub fn new(machine: Machine, allowed_root: PathBuf, debug: bool) -> Self {
        let allowed_root = allowed_root
            .canonicalize()
            .unwrap_or_else(|_| allowed_root.clone());
        Self {
            machine,
            allowed_root,
            debug,
            history: Vec::new(),
        }
    }

    pub fn history(&self) -> &[Value] {
        &self.history
    }

    fn check_path(&self, p: &str) -> Result<PathBuf, ToolError> {
        let raw = PathBuf::from(p);
        let abs = if raw.is_absolute() {
            raw
        } else {
            self.allowed_root.join(raw)
        };
        let canon = match abs.canonicalize() {
            Ok(c) => c,
            Err(_) => {
                let parent = abs.parent().unwrap_or(Path::new("."));
                let parent = parent
                    .canonicalize()
                    .map_err(|e| ToolError::new(format!("path not accessible: {e}")))?;
                parent.join(abs.file_name().unwrap_or_default())
            }
        };
        if !canon.starts_with(&self.allowed_root) {
            return Err(ToolError::new(format!(
                "path outside allowed root {}",
                self.allowed_root.display()
            )));
        }
        Ok(canon)
    }

    /// Handle one JSON-RPC message. Returns the response, or `None` for
    /// notifications.
    pub fn handle_message(&mut self, msg: Value) -> Option<Value> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
        id.as_ref()?;
        let id = id.unwrap();
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": self.tool_definitions()})),
            "tools/call" => {
                let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                self.call_tool(name, &args)
            }
            _ => {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": format!("method not found: {method}")},
                }))
            }
        };
        Some(match result {
            Ok(value) => json!({"jsonrpc": "2.0", "id": id, "result": value}),
            Err(ToolError(message)) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32602, "message": message},
            }),
        })
    }

    fn tool_definitions(&self) -> Vec<Value> {
        let mut tools = vec![
            tool(
                "emulator_status",
                "Current machine state, registers and performance counters.",
                json!({"type": "object", "properties": {}}),
            ),
            tool(
                "load_game",
                "Insert a disc image (cue/iso/chd/zmd/m3u) from the allowed root.",
                json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}),
            ),
            tool(
                "start",
                "Start or resume emulation.",
                json!({"type": "object", "properties": {}}),
            ),
            tool(
                "pause",
                "Pause emulation.",
                json!({"type": "object", "properties": {}}),
            ),
            tool(
                "resume",
                "Resume emulation.",
                json!({"type": "object", "properties": {}}),
            ),
            tool(
                "reset",
                "Reset the emulated machine.",
                json!({"type": "object", "properties": {}}),
            ),
            tool(
                "stop",
                "Stop emulation.",
                json!({"type": "object", "properties": {}}),
            ),
            tool(
                "step_frame",
                "Run exactly one frame.",
                json!({"type": "object", "properties": {}}),
            ),
            tool(
                "run_frames",
                "Run a bounded number of frames.",
                json!({"type": "object", "properties": {"count": {"type": "integer", "minimum": 1, "maximum": MAX_FRAMES_PER_CALL}}, "required": ["count"]}),
            ),
            tool(
                "controller_input",
                "Press, release or set controller buttons.",
                json!({"type": "object", "properties": {"port": {"type": "integer"}, "buttons": {"type": "array", "items": {"type": "string"}}, "press": {"type": "array", "items": {"type": "string"}}, "release": {"type": "array", "items": {"type": "string"}}}}),
            ),
            tool(
                "screenshot",
                "Capture the current frame as image content.",
                json!({"type": "object", "properties": {}}),
            ),
            tool(
                "insert_disc",
                "Insert a disc by index or path.",
                json!({"type": "object", "properties": {"index": {"type": "integer"}, "path": {"type": "string"}}}),
            ),
            tool(
                "eject_disc",
                "Eject the current disc.",
                json!({"type": "object", "properties": {}}),
            ),
        ];
        tools.extend([
            tool("save_state", "Write a save state to a path inside the allowed root.", json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]})),
            tool("load_state", "Load a save state from a path inside the allowed root.", json!({"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]})),
            tool("read_memory", "Read emulated memory (bounded).", json!({"type": "object", "properties": {"address": {"type": "integer"}, "length": {"type": "integer", "minimum": 1, "maximum": MAX_MEMORY_READ}}, "required": ["address", "length"]})),
            tool("read_registers", "Read ARM60 registers.", json!({"type": "object", "properties": {}})),
            tool("get_nvram_info", "NVRAM path, size and checksum.", json!({"type": "object", "properties": {}})),
            tool("get_logs", "Recent machine log lines.", json!({"type": "object", "properties": {"limit": {"type": "integer"}}})),
            tool("get_performance", "Performance counters.", json!({"type": "object", "properties": {}})),
        ]);
        if self.debug {
            tools.push(tool(
                "write_memory",
                "DEBUG MODE ONLY: write bytes to emulated memory.",
                json!({"type": "object", "properties": {"address": {"type": "integer"}, "data": {"type": "array", "items": {"type": "integer"}}}, "required": ["address", "data"]}),
            ));
        }
        tools
    }

    fn call_tool(&mut self, name: &str, args: &Value) -> Result<Value, ToolError> {
        let result = self.dispatch_tool(name, args);
        self.history.push(json!({
            "tool": name,
            "arguments": args,
            "ok": result.is_ok(),
        }));
        if self.history.len() > 200 {
            self.history.remove(0);
        }
        result
    }

    fn dispatch_tool(&mut self, name: &str, args: &Value) -> Result<Value, ToolError> {
        match name {
            "emulator_status" => Ok(text_content(json!({
                "running": self.machine.is_running(),
                "paused": self.machine.is_paused(),
                "frames": self.machine.frames,
                "bios_present": self.machine.bios_present(),
                "disc": self.machine.current_disc(),
                "disc_count": self.machine.disc_count(),
                "swap_policy": self.machine.swap_policy().as_str(),
                "registers": self.machine.registers(),
                "performance": self.machine.performance(),
                "nvram": self.machine.nvram_info(),
                "debug_mode": self.debug,
                "history": self.history.iter().rev().take(10).collect::<Vec<_>>(),
            }))),
            "load_game" | "insert_disc" => {
                if let Some(path) = args.get("path").and_then(|p| p.as_str()) {
                    let path = self.check_path(path)?;
                    let report = self.machine.insert_disc(&path)?;
                    Ok(text_content(json!({
                        "inserted": report.to,
                        "previous": report.from,
                        "same_disc": report.same_disc,
                        "reset": format!("{:?}", report.reset_action()),
                        "manual_reset_required": report.manual_reset_required,
                    })))
                } else if let Some(index) = args.get("index").and_then(|i| i.as_u64()) {
                    let report = self.machine.insert_disc_index(index as usize)?;
                    Ok(text_content(json!({
                        "inserted": report.to,
                        "previous": report.from,
                        "same_disc": report.same_disc,
                        "reset": format!("{:?}", report.reset_action()),
                    })))
                } else {
                    Err(ToolError::new("insert_disc requires 'index' or 'path'"))
                }
            }
            "eject_disc" => {
                let report = self.machine.eject_disc();
                Ok(text_content(json!({"ejected": report.from})))
            }
            "start" => {
                self.machine.start();
                Ok(text_content(json!({"running": true})))
            }
            "pause" => {
                self.machine.pause();
                Ok(text_content(json!({"paused": true})))
            }
            "resume" => {
                self.machine.resume();
                Ok(text_content(json!({"paused": false})))
            }
            "stop" => {
                self.machine.stop();
                Ok(text_content(json!({"running": false})))
            }
            "reset" => {
                self.machine.reset();
                Ok(text_content(json!({"reset": true})))
            }
            "step_frame" => {
                let r = self.machine.run_frame()?;
                Ok(text_content(
                    json!({"frame": r.frame, "cycles": r.cycles, "instructions": r.instructions}),
                ))
            }
            "run_frames" => {
                let count = args
                    .get("count")
                    .and_then(|c| c.as_u64())
                    .ok_or_else(|| ToolError::new("run_frames requires 'count'"))?;
                if count == 0 || count > MAX_FRAMES_PER_CALL {
                    return Err(ToolError::new(format!(
                        "count must be between 1 and {MAX_FRAMES_PER_CALL}"
                    )));
                }
                let r = self.machine.run_frames(count)?;
                Ok(text_content(json!({
                    "frames": count,
                    "last_frame": r.frame,
                    "cycles": r.cycles,
                    "instructions": r.instructions,
                })))
            }
            "controller_input" => {
                let port = args.get("port").and_then(|p| p.as_u64()).unwrap_or(0) as usize;
                let parse = |key: &str| -> Result<u16, ToolError> {
                    let mut mask = 0;
                    if let Some(list) = args.get(key).and_then(|v| v.as_array()) {
                        for item in list {
                            let name = item.as_str().unwrap_or("");
                            mask |= button_mask(name).ok_or_else(|| {
                                ToolError::new(format!("unknown button '{name}'"))
                            })?;
                        }
                    }
                    Ok(mask)
                };
                if args.get("buttons").is_some() {
                    let mask = parse("buttons")?;
                    self.machine.bus.input.set_buttons(port, mask);
                }
                let press = parse("press")?;
                let release = parse("release")?;
                self.machine.bus.input.press(port, press);
                self.machine.bus.input.release(port, release);
                Ok(text_content(json!({
                    "port": port,
                    "buttons": self.machine.bus.input.ports.get(port).map(|p| p.buttons).unwrap_or(0),
                })))
            }
            "screenshot" => {
                let bmp = self.machine.bmp_bytes();
                let data = base64::engine::general_purpose::STANDARD.encode(bmp);
                Ok(json!({
                    "content": [
                        {"type": "text", "text": "screenshot XRGB8888 1024x480 rendered to 24-bit BMP"},
                        {"type": "image", "data": data, "mimeType": "image/bmp"}
                    ],
                    "isError": false
                }))
            }
            "save_state" => {
                let path = args
                    .get("path")
                    .and_then(|p| p.as_str())
                    .ok_or_else(|| ToolError::new("save_state requires 'path'"))?;
                let path = self.check_path(path)?;
                self.machine.save_state(&path)?;
                Ok(text_content(json!({"saved": path})))
            }
            "load_state" => {
                let path = args
                    .get("path")
                    .and_then(|p| p.as_str())
                    .ok_or_else(|| ToolError::new("load_state requires 'path'"))?;
                let path = self.check_path(path)?;
                self.machine.load_state(&path)?;
                Ok(text_content(json!({"loaded": path})))
            }
            "read_memory" => {
                let address = u32::try_from(
                    args.get("address")
                        .and_then(|a| a.as_u64())
                        .ok_or_else(|| ToolError::new("read_memory requires 'address'"))?,
                )
                .map_err(|_| ToolError::new("address must fit in 32 bits"))?;
                let length = args
                    .get("length")
                    .and_then(|a| a.as_u64())
                    .ok_or_else(|| ToolError::new("read_memory requires 'length'"))?
                    as usize;
                if length == 0 || length > MAX_MEMORY_READ {
                    return Err(ToolError::new(format!(
                        "length must be between 1 and {MAX_MEMORY_READ}"
                    )));
                }
                if address >= ADDRESS_SPACE_LIMIT
                    || address as u64 + length as u64 > ADDRESS_SPACE_LIMIT as u64
                {
                    return Err(ToolError::new(format!(
                        "address range must stay below 0x{ADDRESS_SPACE_LIMIT:08x}"
                    )));
                }
                let bytes = self.machine.read_memory(address, length);
                Ok(text_content(json!({
                    "address": address,
                    "length": length,
                    "hex": hex(&bytes),
                    "base64": base64::engine::general_purpose::STANDARD.encode(&bytes),
                })))
            }
            "read_registers" => Ok(text_content(json!(self.machine.registers()))),
            "get_nvram_info" => Ok(text_content(json!(self.machine.nvram_info()))),
            "get_logs" => {
                let limit = args.get("limit").and_then(|l| l.as_u64()).unwrap_or(50) as usize;
                let logs: Vec<_> = self
                    .machine
                    .logs
                    .iter()
                    .rev()
                    .take(limit)
                    .cloned()
                    .collect();
                Ok(text_content(json!({"logs": logs})))
            }
            "get_performance" => Ok(text_content(json!(self.machine.performance()))),
            "write_memory" if self.debug => {
                let address = u32::try_from(
                    args.get("address")
                        .and_then(|a| a.as_u64())
                        .ok_or_else(|| ToolError::new("write_memory requires 'address'"))?,
                )
                .map_err(|_| ToolError::new("address must fit in 32 bits"))?;
                let data: Vec<u8> = args
                    .get("data")
                    .and_then(|d| d.as_array())
                    .map(|a| a.iter().map(|v| v.as_u64().unwrap_or(0) as u8).collect())
                    .unwrap_or_default();
                let end = address as u64 + data.len() as u64;
                if address >= ADDRESS_SPACE_LIMIT || end > ADDRESS_SPACE_LIMIT as u64 {
                    return Err(ToolError::new(format!(
                        "address range must stay below 0x{ADDRESS_SPACE_LIMIT:08x}"
                    )));
                }
                self.machine.write_memory(address, &data)?;
                Ok(text_content(
                    json!({"address": address, "written": data.len()}),
                ))
            }
            _ => Err(ToolError::new(format!("unknown tool '{name}'"))),
        }
    }
}

fn tool(name: &str, description: &str, input_schema: Value) -> Value {
    json!({"name": name, "description": description, "inputSchema": input_schema})
}

fn text_content(value: Value) -> Value {
    json!({
        "content": [{"type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_default()}],
        "isError": false,
        "structuredContent": value,
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn button_mask(name: &str) -> Option<u16> {
    Some(match name.to_ascii_lowercase().as_str() {
        "up" => PAD_UP,
        "down" => PAD_DOWN,
        "left" => PAD_LEFT,
        "right" => PAD_RIGHT,
        "a" => PAD_A,
        "b" => PAD_B,
        "c" => PAD_C,
        "start" => PAD_START,
        _ => return None,
    })
}

/// Serve MCP over stdin/stdout until EOF.
pub fn serve_stdio(machine: Machine, allowed_root: PathBuf, debug: bool) -> std::io::Result<()> {
    let mut server = McpServer::new(machine, allowed_root, debug);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let resp = json!({"jsonrpc":"2.0","id":Value::Null,"error":{"code":-32700,"message":format!("parse error: {e}")}});
                writeln!(stdout, "{resp}")?;
                stdout.flush()?;
                continue;
            }
        };
        if let Some(resp) = server.handle_message(msg) {
            writeln!(stdout, "{resp}")?;
            stdout.flush()?;
        }
    }
    let _ = server.machine.save_nvram_if_dirty();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use replay3do_core::MachineConfig;

    fn server() -> McpServer {
        server_with_debug(false)
    }

    fn server_with_debug(debug: bool) -> McpServer {
        let machine = Machine::new(MachineConfig {
            audio_enabled: true,
            ..Default::default()
        })
        .unwrap();
        McpServer::new(machine, std::env::current_dir().unwrap(), debug)
    }

    #[test]
    fn initialize_and_list_tools() {
        let mut s = server();
        let resp = s
            .handle_message(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
            .unwrap();
        assert_eq!(resp["result"]["serverInfo"]["name"], SERVER_NAME);
        let resp = s
            .handle_message(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
            .unwrap();
        let names: Vec<&str> = resp["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        for required in [
            "emulator_status",
            "load_game",
            "run_frames",
            "screenshot",
            "insert_disc",
            "read_memory",
        ] {
            assert!(names.contains(&required), "missing tool {required}");
        }
        assert!(
            !names.contains(&"write_memory"),
            "write_memory must be debug-only"
        );
    }

    #[test]
    fn notification_has_no_response() {
        let mut s = server();
        assert!(s
            .handle_message(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .is_none());
    }

    #[test]
    fn run_frames_tool_respects_limit() {
        let mut s = server();
        let resp = s
            .handle_message(json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_frames","arguments":{"count":2}}}))
            .unwrap();
        assert_eq!(resp["result"]["isError"], false);
        assert_eq!(s.machine.frames, 2);
        let resp = s
            .handle_message(json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"run_frames","arguments":{"count":100000}}}))
            .unwrap();
        assert!(resp["error"]["message"].as_str().unwrap().contains("count"));
    }

    #[test]
    fn path_outside_root_is_rejected() {
        let mut s = server();
        let resp = s
            .handle_message(json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"save_state","arguments":{"path":"/etc/passwd"}}}))
            .unwrap();
        assert!(resp["error"]["message"]
            .as_str()
            .unwrap()
            .contains("allowed root"));
    }

    #[test]
    fn read_memory_rejects_address_above_u32() {
        let mut s = server();
        let resp = s
            .handle_message(json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"read_memory","arguments":{"address":4294967296u64,"length":1}}}))
            .unwrap();
        assert!(resp["error"]["message"]
            .as_str()
            .unwrap()
            .contains("32 bits"));
    }

    #[test]
    fn write_memory_rejects_address_above_u32() {
        let mut s = server_with_debug(true);
        let resp = s
            .handle_message(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"write_memory","arguments":{"address":4294967296u64,"data":[1]}}}))
            .unwrap();
        assert!(resp["error"]["message"]
            .as_str()
            .unwrap()
            .contains("32 bits"));
    }

    #[test]
    fn write_memory_rejects_range_past_address_space() {
        let mut s = server_with_debug(true);
        let resp = s
            .handle_message(json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"write_memory","arguments":{"address":ADDRESS_SPACE_LIMIT - 1,"data":[1,2]}}}))
            .unwrap();
        assert!(resp["error"]["message"]
            .as_str()
            .unwrap()
            .contains("address range"));
    }
}
