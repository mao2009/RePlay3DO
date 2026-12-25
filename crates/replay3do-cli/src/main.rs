//! `replay3do` command line interface.
//!
//! Every command runs headless and is scriptable: JSON output, explicit exit
//! codes (0 success, 1 failure, 2 usage, 3 timeout) and a wall-clock timeout.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand, ValueEnum};
use replay3do_core::debugger::WatchAccess;
use replay3do_core::SwapPolicy;
use replay3do_core::{
    Machine, MachineConfig, MachineError, PAD_A, PAD_B, PAD_C, PAD_DOWN, PAD_LEFT, PAD_RIGHT,
    PAD_START, PAD_UP,
};
use replay3do_trace::{diff_readers, DiffOptions, TraceFilter, TraceFormat};
use serde_json::json;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SwapPolicyArg {
    AutoReset,
    NoReset,
    ManualReset,
}

impl From<SwapPolicyArg> for SwapPolicy {
    fn from(value: SwapPolicyArg) -> Self {
        match value {
            SwapPolicyArg::AutoReset => SwapPolicy::AutoReset,
            SwapPolicyArg::NoReset => SwapPolicy::NoReset,
            SwapPolicyArg::ManualReset => SwapPolicy::ManualReset,
        }
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "replay3do",
    version,
    about = "RePlay3DO - Pure Rust 3DO emulator (alpha)",
    long_about = None
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run the emulator for a number of frames.
    Run(RunArgs),
    /// Inspect a disc image.
    Inspect(InspectArgs),
    /// Run and write a screenshot.
    Screenshot(ScreenshotArgs),
    /// Measure emulation speed.
    Benchmark(BenchmarkArgs),
    /// Run with debugger output.
    Debug(DebugArgs),
    /// Run the built-in verification suite.
    Verify(VerifyArgs),
    /// Serve the MCP stdio interface.
    Mcp(McpArgs),
    /// Run with structured event and instruction tracing.
    Trace(TraceArgs),
    /// Compare two traces and report the first meaningful divergence.
    #[command(name = "trace-diff")]
    TraceDiff(TraceDiffArgs),
    /// Disassemble a file or guest memory.
    Disasm(DisasmArgs),
    /// Parse an ARM Image Format (AIF) header from a file or guest memory.
    Aif(AifArgs),
}

#[derive(Args, Debug, Clone)]
struct CommonArgs {
    /// Path to the 3DO BIOS ROM (not bundled).
    #[arg(long)]
    bios: Option<PathBuf>,
    /// Disc image (cue/iso/chd/zmd/m3u).
    #[arg(long)]
    disc: Option<PathBuf>,
    /// NVRAM file (32 KiB).
    #[arg(long)]
    nvram: Option<PathBuf>,
    /// Disc swap policy.
    #[arg(long, value_enum, default_value_t = SwapPolicyArg::AutoReset)]
    swap_policy: SwapPolicyArg,
    /// Disable audio processing.
    #[arg(long)]
    no_audio: bool,
    /// Enable destructive debugger functions.
    #[arg(long)]
    debug: bool,
    /// Confinement root for media-referenced paths (set by the mcp command).
    #[arg(skip)]
    allowed_root: Option<PathBuf>,
}

impl CommonArgs {
    fn config(&self) -> MachineConfig {
        MachineConfig {
            bios_path: self.bios.clone(),
            disc_path: self.disc.clone(),
            nvram_path: self.nvram.clone(),
            swap_policy: self.swap_policy.into(),
            audio_enabled: !self.no_audio,
            debug: self.debug,
            allowed_root: self.allowed_root.clone(),
        }
    }
}

#[derive(Args, Debug)]
struct RunArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Number of frames to run.
    #[arg(long, default_value_t = 600)]
    frames: u64,
    /// Run a fixed number of CPU cycles instead of frames.
    #[arg(long)]
    cycles: Option<u64>,
    /// Write a screenshot at the end.
    #[arg(long)]
    screenshot: Option<PathBuf>,
    /// Save a save state at the end.
    #[arg(long)]
    save_state: Option<PathBuf>,
    /// Load a save state before running.
    #[arg(long)]
    load_state: Option<PathBuf>,
    /// Insert a disc at a frame: --insert-disc 120=/path/disc2.cue (repeatable).
    #[arg(long = "insert-disc", value_name = "FRAME=PATH")]
    insert_disc: Vec<String>,
    /// Dump main RAM to a file at the end.
    #[arg(long)]
    dump_ram: Option<PathBuf>,
    /// Input script: one `<frame> <button[,button...]>` per line.
    #[arg(long)]
    input_script: Option<PathBuf>,
    /// Emit a JSON summary.
    #[arg(long)]
    json: bool,
    /// Wall-clock timeout in seconds.
    #[arg(long)]
    timeout: Option<u64>,
    /// Record this many program counters for divergence analysis.
    #[arg(long)]
    trace_pc: Option<usize>,
    /// Where to write the PC trace.
    #[arg(long, default_value = "pc_trace.txt")]
    trace_file: PathBuf,
    /// Write the set of distinct PCs executed to this file.
    #[arg(long)]
    trace_unique: Option<PathBuf>,
    /// Write up to N MMIO data accesses (op address value pc) to this file.
    #[arg(long, value_name = "FILE")]
    trace_mmio: Option<PathBuf>,
    /// MMIO trace limit.
    #[arg(long, default_value_t = 200000)]
    trace_mmio_limit: usize,
}

#[derive(Args, Debug)]
struct InspectArgs {
    /// Disc image to inspect.
    disc: PathBuf,
    /// Emit JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct ScreenshotArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Frames to run before the screenshot.
    #[arg(long, default_value_t = 300)]
    frames: u64,
    /// Output path (.ppm).
    #[arg(long, default_value = "screenshot.ppm")]
    out: PathBuf,
    /// Emit JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct BenchmarkArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Frames to benchmark.
    #[arg(long, default_value_t = 300)]
    frames: u64,
    /// Emit JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct DebugArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Frames to run.
    #[arg(long, default_value_t = 60)]
    frames: u64,
    /// Address to dump (hex or decimal).
    #[arg(long, value_parser = parse_number)]
    dump_addr: Option<u32>,
    /// Number of bytes to dump.
    #[arg(long, default_value_t = 256)]
    dump_len: usize,
    /// Stop at this PC (repeatable, hex or decimal).
    #[arg(long = "break-pc", value_parser = parse_number)]
    break_pc: Vec<u32>,
    /// Memory watchpoint ADDR[-END][:r|w|rw][=VALUE] (repeatable).
    #[arg(long = "watch")]
    watch: Vec<String>,
    /// Record every write in ADDR[-END] as an event without stopping
    /// (repeatable).
    #[arg(long = "write-trace")]
    write_trace: Vec<String>,
    /// Watch for a value in registers and memory writes (repeatable).
    #[arg(long = "value", value_parser = parse_number)]
    value: Vec<u32>,
    /// Stop on the next exception.
    #[arg(long)]
    stop_on_exception: bool,
    /// Run exactly this many instructions instead of whole frames.
    #[arg(long)]
    step: Option<u64>,
    /// Disassemble ADDR[:COUNT] at the end.
    #[arg(long)]
    disasm: Option<String>,
    /// Print banked registers.
    #[arg(long)]
    banked: bool,
    /// Print the memory map.
    #[arg(long)]
    memory_map: bool,
}

#[derive(Args, Debug)]
struct VerifyArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Frames to execute during the run check.
    #[arg(long, default_value_t = 120)]
    frames: u64,
    /// Emit JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct McpArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Directory that MCP path arguments must stay inside.
    #[arg(long)]
    allowed_root: Option<PathBuf>,
}

#[derive(Args, Debug)]
struct TraceArgs {
    #[command(flatten)]
    common: CommonArgs,
    /// Frames to run.
    #[arg(long, default_value_t = 600)]
    frames: u64,
    /// Write structured events (JSONL) here ('-' = stdout).
    #[arg(long)]
    events: Option<PathBuf>,
    /// Write the normalized instruction trace here ('-' = stdout).
    #[arg(long)]
    instructions: Option<PathBuf>,
    /// Structured event ring size.
    #[arg(long, default_value_t = 65536)]
    event_limit: usize,
    /// Instruction ring size.
    #[arg(long, default_value_t = 262144)]
    instruction_limit: usize,
    /// Instruction ring byte budget in bytes (default: unchanged
    /// 64 MiB library default; capped by the core at 256 MiB).
    /// The effective record limit is the minimum of this budget
    /// (converted to records) and --instruction-limit, and is
    /// reported in the JSON summary.
    #[arg(long)]
    instruction_byte_limit: Option<usize>,
    /// Only keep these event kinds (comma separated, repeatable).
    #[arg(long = "filter", value_delimiter = ',')]
    filter: Vec<String>,
    /// Drop these event kinds.
    #[arg(long = "exclude", value_delimiter = ',')]
    exclude: Vec<String>,
    /// Only events with a related address at or above this value.
    #[arg(long, value_parser = parse_number)]
    address_min: Option<u32>,
    /// Only events with a related address at or below this value.
    #[arg(long, value_parser = parse_number)]
    address_max: Option<u32>,
    /// Only events at or above this PC.
    #[arg(long, value_parser = parse_number)]
    pc_min: Option<u32>,
    /// Only events at or below this PC.
    #[arg(long, value_parser = parse_number)]
    pc_max: Option<u32>,
    /// Stop at this PC (repeatable).
    #[arg(long = "break-pc", value_parser = parse_number)]
    break_pc: Vec<u32>,
    /// Memory watchpoint ADDR[-END][:r|w|rw][=VALUE] (repeatable).
    #[arg(long = "watch")]
    watch: Vec<String>,
    /// Record every write in ADDR[-END] as an event without stopping
    /// (repeatable).
    #[arg(long = "write-trace")]
    write_trace: Vec<String>,
    /// Watch for a value in registers and memory writes (repeatable).
    #[arg(long = "value", value_parser = parse_number)]
    value: Vec<u32>,
    /// Restrict --value register checks to these registers (r0, r1, ...).
    #[arg(long = "value-register", value_delimiter = ',')]
    value_register: Vec<String>,
    /// Watch --value only in registers, not in memory writes.
    #[arg(long)]
    value_registers_only: bool,
    /// Stop on the next exception.
    #[arg(long)]
    stop_on_exception: bool,
    /// Register a module region BASE:SIZE:ENTRY[:NAME] (repeatable).
    #[arg(long = "module")]
    module: Vec<String>,
    /// Scan DRAM for AIF modules after the run.
    #[arg(long)]
    scan_modules: bool,
    /// Stop after this many instructions.
    #[arg(long)]
    step: Option<u64>,
    /// Maximum number of events to emit.
    #[arg(long)]
    event_budget: Option<u64>,
    /// Also write BiosDevKit-portable Trace Event v1 JSONL here.
    #[arg(long)]
    portable: Option<PathBuf>,
    /// Public run identifier for the portable trace.
    #[arg(long, default_value = "replay3do")]
    run_id: String,
    /// Public stream identifier for the portable trace.
    #[arg(long, default_value = "cpu0")]
    stream_id: String,
    /// Wall-clock timeout in seconds.
    #[arg(long)]
    timeout: Option<u64>,
    /// Emit a JSON summary.
    #[arg(long)]
    json: bool,
    /// Dump this guest address after the run (for example the stack at a stop).
    #[arg(long, value_parser = parse_number)]
    dump_addr: Option<u32>,
    /// Number of bytes to dump.
    #[arg(long, default_value_t = 256)]
    dump_len: usize,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TraceFormatArg {
    Auto,
    Instruction,
    Event,
}

impl From<TraceFormatArg> for TraceFormat {
    fn from(value: TraceFormatArg) -> Self {
        match value {
            TraceFormatArg::Auto => TraceFormat::Auto,
            TraceFormatArg::Instruction => TraceFormat::Instruction,
            TraceFormatArg::Event => TraceFormat::EventJson,
        }
    }
}

#[derive(Args, Debug)]
struct TraceDiffArgs {
    /// Expected/reference trace.
    left: PathBuf,
    /// Actual trace.
    right: PathBuf,
    /// Input dialect.
    #[arg(long, value_enum, default_value_t = TraceFormatArg::Auto)]
    format: TraceFormatArg,
    /// Records of context kept before the divergence.
    #[arg(long, default_value_t = 3)]
    context: usize,
    /// Resynchronization look-ahead window.
    #[arg(long, default_value_t = 64)]
    window: usize,
    /// Maximum divergences to report.
    #[arg(long, default_value_t = 1)]
    max_divergences: usize,
    /// Restrict to records whose address/PC is at or above this value.
    #[arg(long, value_parser = parse_number)]
    address_min: Option<u32>,
    /// Restrict to records whose address/PC is at or below this value.
    #[arg(long, value_parser = parse_number)]
    address_max: Option<u32>,
    /// Restrict JSON events to these event names (comma separated).
    #[arg(long = "event", value_delimiter = ',')]
    event: Vec<String>,
    /// Do not compare register fields.
    #[arg(long)]
    no_registers: bool,
    /// Strict mode: one-sided fields are divergences, not partial matches.
    #[arg(long)]
    strict: bool,
    /// Ignore a field when comparing (repeatable, e.g. cpsr).
    #[arg(long = "ignore-field")]
    ignore_field: Vec<String>,
    /// Emit the report as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args, Debug)]
struct DisasmArgs {
    /// Raw file to disassemble (otherwise guest memory after --frames).
    file: Option<PathBuf>,
    #[command(flatten)]
    common: CommonArgs,
    /// Load address the first disassembled byte corresponds to.
    #[arg(long, value_parser = parse_number, default_value_t = 0)]
    address: u32,
    /// File offset to start reading from (file input only).
    #[arg(long, value_parser = parse_u64_number, default_value_t = 0)]
    offset: u64,
    /// Instructions to decode.
    #[arg(long, default_value_t = 16)]
    count: usize,
    /// Frames to run before disassembling guest memory.
    #[arg(long, default_value_t = 0)]
    frames: u64,
}

#[derive(Args, Debug)]
struct AifArgs {
    /// Raw AIF image to parse (otherwise guest memory after --frames).
    file: Option<PathBuf>,
    #[command(flatten)]
    common: CommonArgs,
    /// Load address of the AIF header.
    #[arg(long, value_parser = parse_number, default_value_t = 0)]
    address: u32,
    /// File offset of the AIF header (file input only).
    #[arg(long, value_parser = parse_u64_number, default_value_t = 0)]
    offset: u64,
    /// Frames to run before reading guest memory.
    #[arg(long, default_value_t = 0)]
    frames: u64,
}

fn parse_u64_number(s: &str) -> Result<u64, std::num::ParseIntError> {
    match s.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16),
        None => s.parse(),
    }
}

fn parse_number(s: &str) -> Result<u32, std::num::ParseIntError> {
    match s.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => s.parse(),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Run(args) => cmd_run(args),
        Command::Inspect(args) => cmd_inspect(args),
        Command::Screenshot(args) => cmd_screenshot(args),
        Command::Benchmark(args) => cmd_benchmark(args),
        Command::Debug(args) => cmd_debug(args),
        Command::Verify(args) => cmd_verify(args),
        Command::Mcp(args) => cmd_mcp(args),
        Command::Trace(args) => cmd_trace(args),
        Command::TraceDiff(args) => cmd_trace_diff(args),
        Command::Disasm(args) => cmd_disasm(args),
        Command::Aif(args) => cmd_aif(args),
    };
    match result {
        Ok(code) => code,
        Err(Failure::Timeout) => {
            eprintln!("replay3do: timeout");
            ExitCode::from(3)
        }
        Err(Failure::Error(e)) => {
            eprintln!("replay3do: {e}");
            ExitCode::from(1)
        }
    }
}

#[derive(Debug)]
enum Failure {
    Error(String),
    Timeout,
}

impl From<MachineError> for Failure {
    fn from(value: MachineError) -> Self {
        Failure::Error(value.to_string())
    }
}

impl From<std::io::Error> for Failure {
    fn from(value: std::io::Error) -> Self {
        Failure::Error(value.to_string())
    }
}

impl From<replay3do_core::DebuggerError> for Failure {
    fn from(value: replay3do_core::DebuggerError) -> Self {
        Failure::Error(value.to_string())
    }
}

impl From<replay3do_core::MediaError> for Failure {
    fn from(value: replay3do_core::MediaError) -> Self {
        Failure::Error(value.to_string())
    }
}

fn build_machine(common: &CommonArgs) -> Result<Machine, Failure> {
    let machine = Machine::new(common.config())?;
    if !machine.bios_present() {
        eprintln!(
            "warning: no BIOS supplied; boot verification is BLOCKED_ENVIRONMENT (running anyway)"
        );
    }
    Ok(machine)
}

fn parse_insert_disc(specs: &[String]) -> Result<Vec<(u64, PathBuf)>, Failure> {
    let mut out = Vec::new();
    for spec in specs {
        let (frame, path) = spec.split_once('=').ok_or_else(|| {
            Failure::Error(format!(
                "invalid --insert-disc '{spec}' (expected FRAME=PATH)"
            ))
        })?;
        let frame: u64 = frame
            .parse()
            .map_err(|_| Failure::Error(format!("invalid frame number in '{spec}'")))?;
        out.push((frame, PathBuf::from(path)));
    }
    out.sort_by_key(|(f, _)| *f);
    Ok(out)
}

fn load_input_script(path: &Path) -> Result<Vec<(u64, u16)>, Failure> {
    let text = std::fs::read_to_string(path)?;
    let mut out = Vec::new();
    for (line_no, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let frame: u64 = parts.next().and_then(|s| s.parse().ok()).ok_or_else(|| {
            Failure::Error(format!("input script line {}: bad frame", line_no + 1))
        })?;
        let mut buttons = 0u16;
        for name in parts.next().unwrap_or("").split(',') {
            buttons |= match name.trim().to_ascii_lowercase().as_str() {
                "" => 0,
                "up" => PAD_UP,
                "down" => PAD_DOWN,
                "left" => PAD_LEFT,
                "right" => PAD_RIGHT,
                "a" => PAD_A,
                "b" => PAD_B,
                "c" => PAD_C,
                "start" => PAD_START,
                other => {
                    return Err(Failure::Error(format!(
                        "input script line {}: unknown button '{other}'",
                        line_no + 1
                    )))
                }
            };
        }
        out.push((frame, buttons));
    }
    Ok(out)
}

fn run_loop(
    machine: &mut Machine,
    frames: u64,
    timeout: Option<u64>,
    mut on_frame: impl FnMut(&mut Machine, u64) -> Result<(), Failure>,
) -> Result<u64, Failure> {
    let start = Instant::now();
    let limit = timeout.map(Duration::from_secs);
    let mut ran = 0;
    for frame in 0..frames {
        if let Some(limit) = limit {
            if start.elapsed() > limit {
                machine.save_nvram_if_dirty().ok();
                return Err(Failure::Timeout);
            }
        }
        on_frame(machine, frame)?;
        let result = machine.run_frame()?;
        ran += 1;
        if machine.is_paused() || result.halted {
            break;
        }
    }
    Ok(ran)
}

fn cmd_run(args: RunArgs) -> Result<ExitCode, Failure> {
    let mut machine = build_machine(&args.common)?;
    if let Some(path) = &args.load_state {
        machine.load_state(path)?;
    }
    let disc_events = parse_insert_disc(&args.insert_disc)?;
    let script = match &args.input_script {
        Some(p) => load_input_script(p)?,
        None => Vec::new(),
    };
    if let Some(limit) = args.trace_pc {
        machine.enable_pc_trace(limit);
    }
    if args.trace_unique.is_some() {
        machine.enable_pc_set();
    }
    if args.trace_mmio.is_some() {
        machine.enable_mmio_trace(args.trace_mmio_limit);
    }
    let mut disc_iter = disc_events.into_iter().peekable();
    let mut script_iter = script.into_iter().peekable();
    let start = Instant::now();

    let ran = if let Some(cycles) = args.cycles {
        machine.run_cycles(cycles);
        args.frames
    } else {
        run_loop(&mut machine, args.frames, args.timeout, |m, frame| {
            while let Some((f, _)) = disc_iter.peek() {
                if *f <= frame {
                    let (_, path) = disc_iter.next().unwrap();
                    m.insert_disc(&path)?;
                } else {
                    break;
                }
            }
            while let Some((f, buttons)) = script_iter.peek() {
                if *f <= frame {
                    let buttons = *buttons;
                    script_iter.next();
                    m.bus.input.set_buttons(0, buttons);
                } else {
                    break;
                }
            }
            Ok(())
        })?
    };
    let elapsed = start.elapsed();

    if let Some(path) = &args.screenshot {
        machine.write_ppm(path)?;
    }
    if let Some(path) = &args.save_state {
        machine.save_state(path)?;
    }
    if let Some(path) = &args.dump_ram {
        std::fs::write(path, &machine.bus.ram)?;
    }
    machine.save_nvram_if_dirty()?;
    if let Some(path) = &args.trace_mmio {
        let mut text = String::new();
        for (op, addr, value, pc) in &machine.bus.mmio_log {
            text.push_str(&format!(
                "{} {addr:08x} {value:08x} {pc:08x}\n",
                if *op == 0 { 'R' } else { 'W' }
            ));
        }
        std::fs::write(path, text)?;
    }
    if let Some(path) = &args.trace_unique {
        let mut text = String::new();
        for pc in &machine.pc_set {
            text.push_str(&format!("{pc:08x}\n"));
        }
        std::fs::write(path, text)?;
    }
    if args.trace_pc.is_some() {
        let mut text = String::with_capacity(machine.pc_trace.len() * 26);
        for (pc, sp, lr) in &machine.pc_trace {
            text.push_str(&format!("{pc:08x} {sp:08x} {lr:08x}\n"));
        }
        std::fs::write(&args.trace_file, text)?;
    }

    let perf = machine.performance();
    let summary = json!({
        "frames_requested": ran,
        "frames_emulated": machine.frames,
        "elapsed_ms": elapsed.as_millis(),
        "fps": if elapsed.as_secs_f64() > 0.0 { machine.frames as f64 / elapsed.as_secs_f64() } else { 0.0 },
        "bios_present": machine.bios_present(),
        "disc": machine.current_disc(),
        "swap_policy": machine.swap_policy().as_str(),
        "cpu_cycles": perf.cpu_cycles,
        "cpu_instructions": perf.cpu_instructions,
        "cpu_undefined": perf.cpu_undefined,
        "cpu_coprocessor": perf.cpu_coprocessor,
        "cpu_swi": perf.cpu_swi,
        "cpu_irq": perf.cpu_irq,
        "cpu_fiq": perf.cpu_fiq,
        "dsp_unsupported": perf.dsp_unsupported,
        "audio_samples": perf.audio_samples,
        "cel_pixels": perf.cel_pixels,
        "unmapped_reads": perf.unmapped_reads,
        "unmapped_writes": perf.unmapped_writes,
        "cdrom_commands": perf.cdrom_commands,
        "cdrom_sectors": perf.cdrom_sectors,
        "cdrom_last_command": perf.cdrom_last_command,
        "cdrom_unsupported": perf.cdrom_unsupported,
        "xbus_dmas": perf.xbus_dmas,
        "xbus_dma_underruns": perf.xbus_dma_underruns,
        "registers": machine.registers(),
        "logs": machine.logs.iter().rev().take(10).collect::<Vec<_>>(),
        "diag": String::from_utf8_lossy(&machine.bus.diag_out),
    });
    if args.json {
        println!("{}", serde_json::to_string_pretty(&summary).unwrap());
    } else {
        println!(
            "ran {} frames in {:.2}s ({:.1} fps), {} instructions, {} unmapped reads",
            machine.frames,
            elapsed.as_secs_f64(),
            if elapsed.as_secs_f64() > 0.0 {
                machine.frames as f64 / elapsed.as_secs_f64()
            } else {
                0.0
            },
            perf.cpu_instructions,
            perf.unmapped_reads
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_inspect(args: InspectArgs) -> Result<ExitCode, Failure> {
    let disc = replay3do_core::open_disc(&args.disc)?;
    let toc = disc.toc().clone();
    if args.json {
        let tracks: Vec<_> = toc
            .tracks
            .iter()
            .map(|t| {
                json!({
                    "number": t.number,
                    "kind": format!("{}", t.kind),
                    "form": format!("{:?}", t.form),
                    "start_lba": t.start_lba,
                    "sectors": t.sectors,
                    "file": t.file,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "label": disc.label(),
                "source": disc.source_path(),
                "leadout_lba": toc.leadout_lba,
                "tracks": tracks,
            }))
            .unwrap()
        );
    } else {
        println!("{} ({})", disc.label(), args.disc.display());
        println!("lead-out LBA: {}", toc.leadout_lba);
        for t in &toc.tracks {
            println!(
                "  track {:02}: {} {:?} LBA {}..{} ({} sectors)",
                t.number,
                t.kind,
                t.form,
                t.start_lba,
                t.end_lba(),
                t.sectors
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_screenshot(args: ScreenshotArgs) -> Result<ExitCode, Failure> {
    let mut machine = build_machine(&args.common)?;
    machine.run_frames(args.frames)?;
    machine.write_ppm(&args.out)?;
    let perf = machine.performance();
    if args.json {
        println!(
            "{}",
            json!({
                "out": args.out,
                "frames": machine.frames,
                "cel_pixels": perf.cel_pixels,
                "bios_present": machine.bios_present(),
            })
        );
    } else {
        println!(
            "wrote {} after {} frames",
            args.out.display(),
            machine.frames
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_benchmark(args: BenchmarkArgs) -> Result<ExitCode, Failure> {
    let mut machine = build_machine(&args.common)?;
    let start = Instant::now();
    machine.run_frames(args.frames)?;
    let elapsed = start.elapsed();
    let fps = if elapsed.as_secs_f64() > 0.0 {
        machine.frames as f64 / elapsed.as_secs_f64()
    } else {
        0.0
    };
    let perf = machine.performance();
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "frames": machine.frames,
                "elapsed_ms": elapsed.as_millis(),
                "fps": fps,
                "performance": perf,
            }))
            .unwrap()
        );
    } else {
        println!(
            "{} frames in {:.3}s = {:.1} fps ({} instructions)",
            machine.frames,
            elapsed.as_secs_f64(),
            fps,
            perf.cpu_instructions
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_debug(args: DebugArgs) -> Result<ExitCode, Failure> {
    let mut common = args.common.clone();
    common.debug = true;
    let mut machine = build_machine(&common)?;
    for pc in &args.break_pc {
        machine.set_breakpoint(*pc, None);
    }
    for spec in &args.watch {
        let (start, end, access, value) = parse_watch_spec(spec)?;
        machine.set_watchpoint(start, end, access, value);
    }
    for spec in &args.write_trace {
        let (start, end) = match spec.split_once('-') {
            Some((start, end)) => (
                parse_number(start).map_err(|_| {
                    Failure::Error(format!("invalid write-trace address in '{spec}'"))
                })?,
                parse_number(end).map_err(|_| {
                    Failure::Error(format!("invalid write-trace address in '{spec}'"))
                })?,
            ),
            None => {
                let address = parse_number(spec).map_err(|_| {
                    Failure::Error(format!("invalid write-trace address in '{spec}'"))
                })?;
                (address, address)
            }
        };
        if end < start {
            return Err(Failure::Error(format!(
                "write-trace range end is below its start in '{spec}'"
            )));
        }
        machine.add_write_trace(start, end);
    }
    for value in &args.value {
        machine.add_value_watch(*value, true, true);
    }
    if args.stop_on_exception {
        machine.debugger.set_stop_on_exception(true);
    }
    if let Some(step) = args.step {
        machine.debugger_step(step);
        while !machine.is_paused() {
            machine.step_instruction();
        }
    } else {
        machine.run_frames(args.frames)?;
    }
    let regs = machine.registers();
    println!("{}", serde_json::to_string_pretty(&regs).unwrap());
    if args.banked {
        println!(
            "{}",
            serde_json::to_string_pretty(&machine.banked_registers()).unwrap()
        );
    }
    if args.memory_map {
        println!(
            "{}",
            serde_json::to_string_pretty(&machine.memory_map()).unwrap()
        );
    }
    if let Some(addr) = args.dump_addr {
        let bytes = machine.read_memory(addr, args.dump_len);
        for (i, chunk) in bytes.chunks(16).enumerate() {
            let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
            println!("{:08x}: {}", addr + (i * 16) as u32, hex.join(" "));
        }
    }
    if let Some(spec) = &args.disasm {
        let (address, count) = match spec.split_once(':') {
            Some((address, count)) => (
                parse_number(address)
                    .map_err(|_| Failure::Error(format!("invalid address in '{spec}'")))?,
                count.parse::<usize>().map_err(|_| {
                    Failure::Error(format!("invalid instruction count in '{spec}'"))
                })?,
            ),
            None => (
                parse_number(spec)
                    .map_err(|_| Failure::Error(format!("invalid address in '{spec}'")))?,
                16,
            ),
        };
        for line in machine.disassemble(address, count)? {
            println!("{line}");
        }
    }
    if let Some(reason) = machine.stop_reason() {
        println!("stop reason: {}", serde_json::to_string(reason).unwrap());
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&machine.performance()).unwrap()
    );
    Ok(ExitCode::SUCCESS)
}

fn cmd_verify(args: VerifyArgs) -> Result<ExitCode, Failure> {
    let mut checks: Vec<serde_json::Value> = Vec::new();
    let mut failures = 0;

    let mut machine = build_machine(&args.common)?;
    checks.push(json!({
        "name": "bios",
        "status": if machine.bios_present() { "PASS" } else { "BLOCKED_ENVIRONMENT" },
        "detail": machine.bios.describe(),
    }));
    if let Some(disc) = &args.common.disc {
        match replay3do_core::open_disc(disc) {
            Ok(d) => checks.push(json!({
                "name": "media",
                "status": "PASS",
                "detail": format!("{} tracks={} leadout={}", d.label(), d.toc().tracks.len(), d.toc().leadout_lba),
            })),
            Err(e) => {
                failures += 1;
                checks.push(json!({"name":"media","status":"FAIL","detail":e.to_string()}));
            }
        }
    } else {
        checks.push(
            json!({"name":"media","status":"BLOCKED_ENVIRONMENT","detail":"no disc supplied"}),
        );
    }

    let start = Instant::now();
    let run = machine.run_frames(args.frames);
    match run {
        Ok(_) => checks.push(json!({
            "name": "run",
            "status": "PASS",
            "detail": format!("{} frames in {:.2}s", machine.frames, start.elapsed().as_secs_f64()),
        })),
        Err(e) => {
            failures += 1;
            checks.push(json!({"name":"run","status":"FAIL","detail":e.to_string()}));
        }
    }

    // Save-state roundtrip in memory.
    let state = machine.state_bytes();
    match machine.load_state_bytes(&state) {
        Ok(()) => checks.push(json!({
            "name": "save_state_roundtrip",
            "status": "PASS",
            "detail": format!("{} bytes", state.len()),
        })),
        Err(e) => {
            failures += 1;
            checks.push(
                json!({"name":"save_state_roundtrip","status":"FAIL","detail":e.to_string()}),
            );
        }
    }

    let perf = machine.performance();
    checks.push(json!({
        "name": "diagnostics",
        "status": if perf.unmapped_reads > 0
            || perf.cpu_undefined > 0
            || perf.cpu_coprocessor > 0
        { "WARN" } else { "PASS" },
        "detail": {
            "cpu_instructions": perf.cpu_instructions,
            "cpu_undefined": perf.cpu_undefined,
            "cpu_coprocessor": perf.cpu_coprocessor,
            "cpu_swi": perf.cpu_swi,
            "cpu_irq": perf.cpu_irq,
            "cpu_fiq": perf.cpu_fiq,
            "dsp_unsupported": perf.dsp_unsupported,
            "audio_samples": perf.audio_samples,
            "cel_pixels": perf.cel_pixels,
            "unmapped_reads": perf.unmapped_reads,
            "unmapped_writes": perf.unmapped_writes,
        "cdrom_commands": perf.cdrom_commands,
        "cdrom_sectors": perf.cdrom_sectors,
        "cdrom_last_command": perf.cdrom_last_command,
        "cdrom_unsupported": perf.cdrom_unsupported,
        "xbus_dmas": perf.xbus_dmas,
        "xbus_dma_underruns": perf.xbus_dma_underruns,
        },
    }));

    let verdict = if failures > 0 {
        "FAIL"
    } else if checks.iter().any(|c| c["status"] == "BLOCKED_ENVIRONMENT") {
        "PASS_WITH_BLOCKED_ENVIRONMENT"
    } else {
        "PASS"
    };
    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"verdict": verdict, "checks": checks})).unwrap()
        );
    } else {
        println!("verdict: {verdict}");
        for c in &checks {
            println!(
                "  {:<24} {}",
                c["name"].as_str().unwrap_or("?"),
                c["status"]
            );
            if let Some(d) = c.get("detail") {
                println!("      {d}");
            }
        }
    }
    Ok(if failures > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    })
}

fn parse_watch_spec(spec: &str) -> Result<(u32, u32, WatchAccess, Option<u32>), Failure> {
    let (range, value) = match spec.split_once('=') {
        Some((range, value)) => (
            range,
            Some(
                parse_number(value)
                    .map_err(|_| Failure::Error(format!("invalid watch value in '{spec}'")))?,
            ),
        ),
        None => (spec, None),
    };
    let (range, access) = match range.split_once(':') {
        Some((range, access)) => (
            range,
            match access {
                "r" => WatchAccess::Read,
                "w" => WatchAccess::Write,
                "rw" | "wr" => WatchAccess::ReadWrite,
                other => {
                    return Err(Failure::Error(format!(
                        "invalid watch access '{other}' (expected r, w or rw)"
                    )))
                }
            },
        ),
        None => (range, WatchAccess::ReadWrite),
    };
    let (start, end) = match range.split_once('-') {
        Some((start, end)) => (
            parse_number(start)
                .map_err(|_| Failure::Error(format!("invalid watch address in '{spec}'")))?,
            parse_number(end)
                .map_err(|_| Failure::Error(format!("invalid watch address in '{spec}'")))?,
        ),
        None => {
            let address = parse_number(range)
                .map_err(|_| Failure::Error(format!("invalid watch address in '{spec}'")))?;
            (address, address)
        }
    };
    if end < start {
        return Err(Failure::Error(format!(
            "watch range end is below its start in '{spec}'"
        )));
    }
    Ok((start, end, access, value))
}

fn parse_module_spec(spec: &str) -> Result<(u32, u32, u32, Option<String>), Failure> {
    let parts: Vec<&str> = spec.split(':').collect();
    if parts.len() < 3 {
        return Err(Failure::Error(format!(
            "invalid module '{spec}' (expected BASE:SIZE:ENTRY[:NAME])"
        )));
    }
    let number = |text: &str| {
        parse_number(text)
            .map_err(|_| Failure::Error(format!("invalid number '{text}' in '{spec}'")))
    };
    Ok((
        number(parts[0])?,
        number(parts[1])?,
        number(parts[2])?,
        parts.get(3).map(|name| name.to_string()),
    ))
}

fn write_output(path: &Path, text: &str) -> Result<(), Failure> {
    if path == Path::new("-") {
        print!("{text}");
        Ok(())
    } else {
        std::fs::write(path, text)?;
        Ok(())
    }
}

fn cmd_trace(args: TraceArgs) -> Result<ExitCode, Failure> {
    let mut machine = build_machine(&args.common)?;
    let filter = TraceFilter {
        include: args.filter.clone(),
        exclude: args.exclude.clone(),
        address_min: args.address_min,
        address_max: args.address_max,
        pc_min: args.pc_min,
        pc_max: args.pc_max,
    };
    machine.start_event_trace(args.event_limit, filter);
    if let Some(bytes) = args.instruction_byte_limit {
        machine.debugger.set_instruction_byte_limit(bytes);
    }
    machine.start_instruction_trace(args.instruction_limit);
    for pc in &args.break_pc {
        machine.set_breakpoint(*pc, None);
    }
    for spec in &args.watch {
        let (start, end, access, value) = parse_watch_spec(spec)?;
        machine.set_watchpoint(start, end, access, value);
    }
    for spec in &args.write_trace {
        let (start, end) = match spec.split_once('-') {
            Some((start, end)) => (
                parse_number(start).map_err(|_| {
                    Failure::Error(format!("invalid write-trace address in '{spec}'"))
                })?,
                parse_number(end).map_err(|_| {
                    Failure::Error(format!("invalid write-trace address in '{spec}'"))
                })?,
            ),
            None => {
                let address = parse_number(spec).map_err(|_| {
                    Failure::Error(format!("invalid write-trace address in '{spec}'"))
                })?;
                (address, address)
            }
        };
        if end < start {
            return Err(Failure::Error(format!(
                "write-trace range end is below its start in '{spec}'"
            )));
        }
        machine.add_write_trace(start, end);
    }
    let value_mask = if args.value_register.is_empty() {
        0xFFFF
    } else {
        let mut mask = 0u32;
        for name in &args.value_register {
            let index = name
                .strip_prefix('r')
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| *n < 16)
                .ok_or_else(|| Failure::Error(format!("invalid register '{name}'")))?;
            mask |= 1 << index;
        }
        mask
    };
    for value in &args.value {
        machine.add_value_watch_masked(*value, true, !args.value_registers_only, value_mask);
    }
    for spec in &args.module {
        let (base, size, entry, name) = parse_module_spec(spec)?;
        machine.add_module(base, size, entry, name);
    }
    if args.stop_on_exception {
        machine.debugger.set_stop_on_exception(true);
    }
    if let Some(budget) = args.event_budget {
        machine.debugger.set_event_budget(Some(budget));
    }

    let start = Instant::now();
    if let Some(step) = args.step {
        machine.debugger_step(step);
        let limit = args.timeout.map(Duration::from_secs);
        while !machine.is_paused() {
            if limit.is_some_and(|limit| start.elapsed() > limit) {
                return Err(Failure::Timeout);
            }
            machine.step_instruction();
        }
    } else {
        run_loop(&mut machine, args.frames, args.timeout, |_, _| Ok(()))?;
    }
    let elapsed = start.elapsed();

    if args.scan_modules {
        machine.scan_modules();
    }
    machine.save_nvram_if_dirty()?;

    if let Some(path) = &args.events {
        write_output(path, &machine.trace_jsonl())?;
    }
    if let Some(path) = &args.instructions {
        write_output(path, &machine.instruction_trace_text())?;
    }
    if let Some(path) = &args.portable {
        let mut text = String::new();
        for event in machine.debugger.trace.iter() {
            if let Some(line) = replay3do_trace::portable::to_portable(
                event,
                &args.run_id,
                &args.stream_id,
                "arm60",
            ) {
                text.push_str(&line);
                text.push('\n');
            }
        }
        std::fs::write(path, text)?;
    }

    let dump = match args.dump_addr {
        Some(address) => {
            let length = args.dump_len.min(65536);
            let bytes = machine.read_memory(address, length);
            let hex: Vec<String> = bytes
                .chunks(16)
                .enumerate()
                .map(|(i, chunk)| {
                    let values: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
                    format!("{:08x}: {}", address + (i * 16) as u32, values.join(" "))
                })
                .collect();
            Some(json!({"address": address, "length": length, "hex": hex}))
        }
        None => None,
    };
    let counts = machine.trace_counts();
    let summary = json!({
        "frames": machine.frames,
        "elapsed_ms": elapsed.as_millis(),
        "paused": machine.is_paused(),
        "stop_reason": machine.stop_reason(),
        "events": counts,
        "events_emitted": machine.debugger.events_emitted,
        "events_dropped": machine.debugger.events_dropped,
        "events_retained": machine.debugger.trace.len(),
        "instructions_retained": machine.debugger.instruction_trace.len(),
        "instructions_evicted": machine.debugger.instructions_evicted,
        "instructions_limit": machine.debugger.instruction_limit,
        "instruction_byte_limit": machine.debugger.instruction_byte_limit,
        "modules": machine.debugger.modules,
        "swi_pairing": machine.debugger.swi_stats,
        "performance": machine.performance(),
        "registers": machine.registers(),
        "dump": dump,
    });
    if args.json {
        println!("{}", serde_json::to_string_pretty(&summary).unwrap());
    } else {
        println!(
            "ran {} frames in {:.2}s, {} events retained ({} dropped), {} instructions retained",
            machine.frames,
            elapsed.as_secs_f64(),
            machine.debugger.trace.len(),
            machine.debugger.events_dropped,
            machine.debugger.instruction_trace.len()
        );
        if let Some(reason) = machine.stop_reason() {
            println!(
                "stopped: {}",
                serde_json::to_string(reason).unwrap_or_default()
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_trace_diff(args: TraceDiffArgs) -> Result<ExitCode, Failure> {
    let left = std::fs::File::open(&args.left)?;
    let right = std::fs::File::open(&args.right)?;
    let options = DiffOptions {
        format: args.format.into(),
        context: args.context,
        window: args.window,
        max_divergences: args.max_divergences,
        address_min: args.address_min,
        address_max: args.address_max,
        event_filter: args.event.clone(),
        compare_registers: !args.no_registers,
        ignore_fields: args.ignore_field.clone(),
        strict: args.strict,
    };
    let report = match diff_readers(
        std::io::BufReader::new(left),
        std::io::BufReader::new(right),
        options,
    ) {
        Ok(report) => report,
        Err(error) => {
            let usage = matches!(error, replay3do_trace::DiffError::InvalidOptions { .. });
            if args.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "status": "INPUT_ERROR",
                        "error": error.to_string(),
                    }))
                    .unwrap()
                );
            } else {
                eprintln!("trace-diff: {error}");
            }
            return Ok(ExitCode::from(if usage { 2 } else { 1 }));
        }
    };
    if args.json {
        println!("{}", report.to_json());
    } else {
        println!(
            "status: {:?}{}",
            report.status,
            if report.identical { " (identical)" } else { "" }
        );
        println!(
            "left {} records, right {} records, {} matched ({} strict, {} partial)",
            report.left_consumed,
            report.right_consumed,
            report.matched,
            report.strict_matches,
            report.partial_matches
        );
        println!(
            "fields: {} comparable, {} one-sided; records missing/extra: {}; unparsable lines: {}",
            report.comparable_fields,
            report.uncomparable_fields,
            report.missing_records,
            report.unparsable_lines
        );
        for line in &report.context_before {
            println!("  | {line}");
        }
        for divergence in &report.divergences {
            println!(
                "divergence at aligned index {}: {:?} ({:?})",
                divergence.index, divergence.kind, divergence.status
            );
            if let Some(line) = &divergence.left {
                println!("  left  : {line}");
            }
            if let Some(line) = &divergence.right {
                println!("  right : {line}");
            }
            for change in &divergence.changed_fields {
                println!(
                    "  changed {} ({} vs {}): {} -> {}",
                    change.field, change.left_type, change.right_type, change.left, change.right
                );
            }
            if !divergence.uncomparable_fields.is_empty() {
                println!(
                    "  only one side has: {}",
                    divergence.uncomparable_fields.join(", ")
                );
            }
        }
        for line in &report.context_after_left {
            println!("  > {line}");
        }
        if !report.context_after_right.is_empty() {
            println!("  (right context)");
            for line in &report.context_after_right {
                println!("  > {line}");
            }
        }
        if report.truncated {
            println!("comparison is incomplete (record limit or bounded alignment)");
        }
    }
    Ok(match report.status {
        replay3do_trace::MatchStatus::StrictMatch | replay3do_trace::MatchStatus::PartialMatch => {
            ExitCode::SUCCESS
        }
        _ => ExitCode::from(1),
    })
}

fn cmd_disasm(args: DisasmArgs) -> Result<ExitCode, Failure> {
    if let Some(file) = &args.file {
        if !args.address.is_multiple_of(4) {
            return Err(Failure::Error(format!(
                "address 0x{:08x} is not 4-byte aligned",
                args.address
            )));
        }
        if args.count == 0 || args.count > replay3do_core::debugger::MAX_DISASSEMBLY {
            return Err(Failure::Error(format!(
                "count must be between 1 and {}",
                replay3do_core::debugger::MAX_DISASSEMBLY
            )));
        }
        let length = (args.count as u64) * 4;
        let end = args
            .offset
            .checked_add(length)
            .ok_or_else(|| Failure::Error("file offset range overflows".to_string()))?;
        let mut handle = std::fs::File::open(file)?;
        let file_len = handle.metadata()?.len();
        if end > file_len {
            return Err(Failure::Error(format!(
                "file range 0x{:x}..0x{end:x} is past the end of {} ({} bytes)",
                args.offset,
                file.display(),
                file_len
            )));
        }
        handle.seek(SeekFrom::Start(args.offset))?;
        let mut bytes = vec![0u8; length as usize];
        handle.read_exact(&mut bytes)?;
        for line in replay3do_trace::disasm::disassemble_block(&bytes, args.address) {
            println!("{line}");
        }
        return Ok(ExitCode::SUCCESS);
    }
    let mut machine = build_machine(&args.common)?;
    if args.frames > 0 {
        machine.run_frames(args.frames)?;
    }
    for line in machine.disassemble(args.address, args.count)? {
        println!("{line}");
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_aif(args: AifArgs) -> Result<ExitCode, Failure> {
    const HEADER: usize = 0x100;
    let bytes = if let Some(file) = &args.file {
        // --address is the load address; --offset selects the header in the
        // file. Only the header window is read.
        let mut handle = std::fs::File::open(file)?;
        let file_len = handle.metadata()?.len();
        if args.offset >= file_len {
            return Err(Failure::Error(format!(
                "offset 0x{:x} is past the end of {} ({} bytes)",
                args.offset,
                file.display(),
                file_len
            )));
        }
        handle.seek(SeekFrom::Start(args.offset))?;
        let available = (file_len - args.offset) as usize;
        let mut data = vec![0u8; HEADER.min(available)];
        handle.read_exact(&mut data)?;
        data
    } else {
        let mut machine = build_machine(&args.common)?;
        if args.frames > 0 {
            machine.run_frames(args.frames)?;
        }
        machine.read_memory(args.address, HEADER)
    };
    match replay3do_trace::AifHeader::parse(args.address, &bytes) {
        Some(header) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "base": header.base,
                    "entry": header.entry,
                    "image_size": header.image_size,
                    "zero_init_size": header.zero_init_size,
                    "debug_size": header.debug_size,
                    "image_base": header.image_base,
                    "zero_init_base": header.zero_init_base,
                    "debug_base": header.debug_base,
                    "three_do_major": header.three_do_major,
                    "name": header.name,
                }))
                .unwrap()
            );
            Ok(ExitCode::SUCCESS)
        }
        None => Err(Failure::Error(format!(
            "no AIF header at 0x{:08x}",
            args.address
        ))),
    }
}

fn cmd_mcp(args: McpArgs) -> Result<ExitCode, Failure> {
    let root = args
        .allowed_root
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let mut common = args.common.clone();
    common.allowed_root = Some(root.clone());
    let machine = build_machine(&common)?;
    replay3do_mcp::serve_stdio(machine, root, args.common.debug)?;
    Ok(ExitCode::SUCCESS)
}
