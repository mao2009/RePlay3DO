//! `replay3do` command line interface.
//!
//! Every command runs headless and is scriptable: JSON output, explicit exit
//! codes (0 success, 1 failure, 2 usage, 3 timeout) and a wall-clock timeout.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand, ValueEnum};
use replay3do_core::SwapPolicy;
use replay3do_core::{
    Machine, MachineConfig, MachineError, PAD_A, PAD_B, PAD_C, PAD_DOWN, PAD_LEFT, PAD_RIGHT,
    PAD_START, PAD_UP,
};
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
        machine.run_frame()?;
        ran += 1;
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
    machine.run_frames(args.frames)?;
    let regs = machine.registers();
    println!("{}", serde_json::to_string_pretty(&regs).unwrap());
    if let Some(addr) = args.dump_addr {
        let bytes = machine.read_memory(addr, args.dump_len);
        for (i, chunk) in bytes.chunks(16).enumerate() {
            let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
            println!("{:08x}: {}", addr + (i * 16) as u32, hex.join(" "));
        }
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
