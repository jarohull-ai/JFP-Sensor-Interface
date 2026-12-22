// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

use chrono::Utc;
use clap::{Args, Parser, Subcommand, ValueEnum};
use jfp_sensor_interface::capture::detect_camera;
use jfp_sensor_interface::daemon::{query_status, watch_atoms_with_key, Filter};
use jfp_sensor_interface::pipeline::{run, RunConfig};
use jfp_sensor_interface::setup;
use jfp_sensor_interface::{Atom, AtomAuth, AtomMetadata, JfpBox, ProofChain, SpatialPayload};
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::time::{Duration, Instant};

#[derive(Parser)]
#[command(
    name = "jfp-sensor",
    version,
    about = "JFP Sensor Interface: camera frames -> signed typed atoms -> agent"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Check the environment, prepare the model and install the agent skill.
    Setup(SetupArgs),
    /// Start the camera sensor in the background (same options as `run`).
    Start(RunArgs),
    /// Stop a background sensor started with `jfp-sensor start`.
    Stop,
    /// Report whether the background sensor is running.
    Status,
    /// Capture frames, detect objects, emit signed atoms, serve the agent socket.
    /// This is also what runs when you start `jfp-sensor` with no arguments.
    Run(RunArgs),
    /// Ask the running sensor for recent atoms.
    Latest(LatestArgs),
    /// Stream new atoms from the running sensor.
    Watch(WatchArgs),
    /// Query the sensor, verify every signature, then print recent atoms.
    Sense(SenseArgs),
    /// Run a read-only MCP (Model Context Protocol) server over stdio.
    Mcp(McpArgs),
    /// Verify a proof-chain JSONL log (SHA-256 chain + Ed25519 signatures).
    Verify(VerifyArgs),
    /// Original dummy atom demo (no camera).
    Demo,
}

#[derive(Args)]
struct SetupArgs {
    /// Do not download the detector model (use a local copy or motion fallback).
    #[arg(long)]
    no_download: bool,
    /// Do not install the agent skill into the local agent harness.
    #[arg(long = "no-skill")]
    no_skill: bool,
}

#[derive(Args)]
struct RunArgs {
    /// Camera device (/dev/video0), RTSP URL, or video file. If omitted, the
    /// first /dev/video* device is auto-detected.
    #[arg(long)]
    source: Option<String>,
    #[arg(long, default_value = "cam-01")]
    camera_id: String,
    /// Detector: yolo (ONNX model) or motion (no model needed).
    #[arg(long, default_value = "yolo")]
    detector: String,
    /// Path to yolov8n.onnx (default: models/yolov8n.onnx or auto-download).
    #[arg(long)]
    model: Option<PathBuf>,
    /// Do not download the detector model automatically; use motion fallback.
    #[arg(long)]
    no_download: bool,
    #[arg(long, default_value_t = 2.0)]
    fps: f32,
    #[arg(long, default_value_t = 640)]
    width: u32,
    #[arg(long, default_value_t = 360)]
    height: u32,
    #[arg(long = "min-confidence", default_value_t = 0.7)]
    min_confidence: f32,
    /// Proof-chain JSONL log path (default: jfp-sensor-proof.jsonl for `run`,
    /// or `<data_dir>/jfp-sensor-proof.jsonl` for `start`).
    #[arg(long)]
    proof_log: Option<PathBuf>,
    /// Ed25519 sensor key file (default: sensor.key for `run`,
    /// or `<data_dir>/sensor.key` for `start`).
    #[arg(long)]
    key_file: Option<PathBuf>,
    #[arg(long, default_value = "/tmp/jfp-sensor.sock")]
    socket: PathBuf,
    /// Play a video file at real-time speed.
    #[arg(long)]
    realtime: bool,
    /// Loop a video file forever (useful for demos).
    #[arg(long = "loop")]
    loop_file: bool,
    /// Stop after N frames (0 = endless).
    #[arg(long, default_value_t = 0)]
    max_frames: u64,
    /// Do not print JFP frames to stdout or progress to stderr.
    #[arg(long)]
    quiet: bool,
    /// Disable the built-in wave/attention gesture heuristic.
    #[arg(long)]
    no_gestures: bool,
}

impl Default for RunArgs {
    fn default() -> Self {
        Self {
            source: None,
            camera_id: "cam-01".to_string(),
            detector: "yolo".to_string(),
            model: None,
            no_download: false,
            fps: 2.0,
            width: 640,
            height: 360,
            min_confidence: 0.7,
            proof_log: None,
            key_file: None,
            socket: PathBuf::from(jfp_sensor_interface::client::DEFAULT_SOCKET),
            realtime: false,
            loop_file: false,
            max_frames: 0,
            quiet: false,
            no_gestures: false,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum OutputFormat {
    Json,
    Jfp,
    Text,
}

#[derive(Args)]
struct LatestArgs {
    #[arg(long, default_value = "/tmp/jfp-sensor.sock")]
    socket: PathBuf,
    #[arg(long, default_value_t = 10.0)]
    seconds: f64,
    #[arg(long)]
    label: Option<String>,
    #[arg(long)]
    camera: Option<String>,
    #[arg(long = "min-confidence")]
    min_confidence: Option<f32>,
    /// Pin verification to a specific sensor Ed25519 public key (64 hex chars).
    #[arg(long = "key-id")]
    key_id: Option<String>,
    #[arg(long, value_enum, default_value_t = OutputFormat::Json)]
    format: OutputFormat,
}

#[derive(Args)]
struct WatchArgs {
    #[arg(long, default_value = "/tmp/jfp-sensor.sock")]
    socket: PathBuf,
    #[arg(long)]
    label: Option<String>,
    #[arg(long)]
    camera: Option<String>,
    #[arg(long = "min-confidence")]
    min_confidence: Option<f32>,
    /// Pin verification to a specific sensor Ed25519 public key (64 hex chars).
    #[arg(long = "key-id")]
    key_id: Option<String>,
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,
}

#[derive(Args)]
struct SenseArgs {
    /// Socket to query.
    #[arg(long, default_value = "/tmp/jfp-sensor.sock")]
    socket: PathBuf,
    /// How far back to look, in seconds.
    #[arg(long, default_value_t = 10.0)]
    seconds: f64,
    #[arg(long)]
    label: Option<String>,
    #[arg(long)]
    camera: Option<String>,
    #[arg(long = "min-confidence")]
    min_confidence: Option<f32>,
    /// Pin verification to a specific sensor Ed25519 public key (64 hex chars).
    #[arg(long = "key-id")]
    key_id: Option<String>,
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,
}

#[derive(Args)]
struct McpArgs {
    /// Sensor Unix socket to query.
    #[arg(long, default_value = "/tmp/jfp-sensor.sock")]
    socket: PathBuf,
    /// Pin verification to a specific sensor Ed25519 public key (64 hex chars).
    #[arg(long = "key-id")]
    key_id: Option<String>,
}

#[derive(Args)]
struct VerifyArgs {
    /// Path to the JSONL proof log to verify.
    #[arg(default_value = "jfp-sensor-proof.jsonl")]
    log: PathBuf,
    /// Pin verification to a specific sensor Ed25519 public key (64 hex chars).
    #[arg(long = "key-id")]
    key_id: Option<String>,
    /// Expected initial seed hash (64 hex chars).
    #[arg(
        long = "seed-hash",
        default_value = jfp_sensor_interface::verify::DEFAULT_SEED_HASH
    )]
    seed_hash: String,
    /// Emit the verification summary as JSON.
    #[arg(long)]
    json: bool,
}

/// Install SIGINT/SIGTERM handlers that request a clean pipeline stop.
fn install_signal_handlers() {
    extern "C" fn handle_signal(_signum: i32) {
        jfp_sensor_interface::pipeline::request_stop();
    }
    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }
    unsafe {
        // SIGINT = 2, SIGTERM = 15 on Linux.
        signal(2, handle_signal as *const () as usize);
        signal(15, handle_signal as *const () as usize);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli
        .command
        .unwrap_or_else(|| Command::Run(RunArgs::default()))
    {
        Command::Demo => run_demo(),
        Command::Setup(args) => run_setup(args),
        Command::Start(args) => run_start(args),
        Command::Stop => run_stop(),
        Command::Status => run_status(),
        Command::Run(args) => {
            install_signal_handlers();
            let source = args.source.clone().or_else(detect_camera).ok_or_else(|| {
                "no camera found (/dev/video*). Connect a webcam, or pass \
                     --source <device|video file|rtsp://...>; run `jfp-sensor setup` \
                     to check your environment"
                    .to_string()
            })?;
            let (detector, model) = if args.detector == "yolo" {
                match &args.model {
                    Some(path) => ("yolo".to_string(), Some(path.clone())),
                    None => match setup::resolve_model(None, !args.no_download)? {
                        Some(path) => ("yolo".to_string(), Some(path)),
                        None => ("motion".to_string(), None),
                    },
                }
            } else {
                (args.detector.clone(), args.model.clone())
            };
            let proof_log = args
                .proof_log
                .unwrap_or_else(|| PathBuf::from("jfp-sensor-proof.jsonl"));
            let key_file = args.key_file.unwrap_or_else(|| PathBuf::from("sensor.key"));
            let socket = args.socket.clone();
            let _ = write_state(std::process::id(), &socket);
            let result = run(RunConfig {
                source,
                camera_id: args.camera_id,
                model,
                detector,
                fps: args.fps,
                width: args.width,
                height: args.height,
                min_confidence: args.min_confidence,
                proof_log,
                key_file,
                socket: Some(socket),
                realtime: args.realtime,
                loop_file: args.loop_file,
                max_frames: args.max_frames,
                quiet: args.quiet,
                emit_stdout: !args.quiet,
                gestures: !args.no_gestures,
            });
            remove_state_if_owned();
            result?;
            Ok(())
        }
        Command::Latest(args) => {
            let query = jfp_sensor_interface::client::Query {
                label: args.label,
                camera: args.camera,
                min_confidence: args.min_confidence,
            };
            let atoms = jfp_sensor_interface::client::query_with_key(
                &args.socket.display().to_string(),
                args.seconds,
                &query,
                args.key_id.as_deref(),
            )?;
            print_atoms(&atoms, args.format)?;
            Ok(())
        }
        Command::Watch(args) => {
            let filter = Filter {
                label: args.label,
                camera: args.camera,
                min_confidence: args.min_confidence,
            };
            watch_atoms_with_key(&args.socket, &filter, args.key_id.as_deref(), |atom| {
                let _ = print_atoms(std::slice::from_ref(atom), args.format);
            })?;
            Ok(())
        }
        Command::Sense(args) => {
            let query = jfp_sensor_interface::client::Query {
                label: args.label,
                camera: args.camera,
                min_confidence: args.min_confidence,
            };
            let atoms = jfp_sensor_interface::client::query_with_key(
                &args.socket.display().to_string(),
                args.seconds,
                &query,
                args.key_id.as_deref(),
            )?;
            print_atoms(&atoms, args.format)?;
            Ok(())
        }
        Command::Mcp(args) => {
            jfp_sensor_interface::mcp::serve_with_key(args.socket, args.key_id)?;
            Ok(())
        }
        Command::Verify(args) => {
            let report = jfp_sensor_interface::verify::verify_proof_log(
                &args.log,
                &args.seed_hash,
                args.key_id.as_deref(),
            )?;
            if args.json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "OK: {} verified entries (counters {}..={}, tip={}, keys={})",
                    report.entries,
                    report.first_counter,
                    report.last_counter,
                    report.tip_hash,
                    report.key_ids.join(",")
                );
            }
            Ok(())
        }
    }
}

fn emit_line(line: &str) {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = writeln!(stdout, "{line}") {
        if error.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!("cannot write to stdout: {error}");
        }
    }
}

fn print_atoms(atoms: &[Atom], format: OutputFormat) -> Result<(), String> {
    match format {
        OutputFormat::Json => match serde_json::to_string_pretty(atoms) {
            Ok(text) => {
                emit_line(&text);
                Ok(())
            }
            Err(error) => Err(format!("cannot serialize atoms: {error}")),
        },
        OutputFormat::Jfp => {
            for atom in atoms {
                let frame = atom
                    .to_jfp_frame()
                    .map_err(|error| format!("cannot format JFP frame: {error}"))?;
                emit_line(&frame);
            }
            Ok(())
        }
        OutputFormat::Text => {
            for atom in atoms {
                emit_line(&jfp_sensor_interface::mcp::format_atom_text(atom));
            }
            Ok(())
        }
    }
}

fn state_path() -> Option<PathBuf> {
    setup::data_dir().ok().map(|dir| dir.join("jfp-sensor.pid"))
}

fn read_state(path: &Path) -> Option<(u32, PathBuf)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    let pid = lines.next()?.trim().parse().ok()?;
    let socket = lines.next()?.trim();
    if socket.is_empty() {
        return None;
    }
    Some((pid, PathBuf::from(socket)))
}

fn write_state(pid: u32, socket: &Path) -> Result<(), String> {
    let path = state_path().ok_or_else(|| {
        "cannot determine a data directory: set HOME or JFP_SENSOR_DATA_DIR".to_string()
    })?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            format!("cannot create data directory {}: {error}", parent.display())
        })?;
    }
    std::fs::write(&path, format!("{pid}\n{}\n", socket.display()))
        .map_err(|error| format!("cannot write state file {}: {error}", path.display()))
}

fn remove_state_if_owned() {
    if let Some(path) = state_path() {
        if let Some((pid, _)) = read_state(&path) {
            if pid == std::process::id() {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn process_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn is_sensor_cmdline(cmdline: &[u8]) -> bool {
    let Some(argv0) = cmdline.split(|&byte| byte == 0).next() else {
        return false;
    };
    let exe = Path::new(std::str::from_utf8(argv0).unwrap_or_default());
    exe.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == "jfp-sensor")
}

fn sensor_process_alive(pid: u32) -> bool {
    if !process_alive(pid) {
        return false;
    }
    std::fs::read(format!("/proc/{pid}/cmdline"))
        .map(|cmdline| is_sensor_cmdline(&cmdline))
        .unwrap_or(false)
}

fn child_pids(pid: u32) -> Vec<u32> {
    std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
        .ok()
        .map(|text| {
            text.split_whitespace()
                .filter_map(|value| value.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn last_log_line(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().to_string())
}

fn append_run_args(command: &mut ProcessCommand, args: &RunArgs) {
    if let Some(source) = &args.source {
        command.arg("--source").arg(source);
    }
    command.arg("--camera-id").arg(&args.camera_id);
    command.arg("--detector").arg(&args.detector);
    if let Some(model) = &args.model {
        command.arg("--model").arg(model);
    }
    if args.no_download {
        command.arg("--no-download");
    }
    command.arg("--fps").arg(args.fps.to_string());
    command.arg("--width").arg(args.width.to_string());
    command.arg("--height").arg(args.height.to_string());
    command
        .arg("--min-confidence")
        .arg(args.min_confidence.to_string());
    if let Some(proof_log) = &args.proof_log {
        command.arg("--proof-log").arg(proof_log);
    }
    if let Some(key_file) = &args.key_file {
        command.arg("--key-file").arg(key_file);
    }
    command.arg("--socket").arg(&args.socket);
    if args.realtime {
        command.arg("--realtime");
    }
    if args.loop_file {
        command.arg("--loop");
    }
    command.arg("--max-frames").arg(args.max_frames.to_string());
    if args.quiet {
        command.arg("--quiet");
    }
    if args.no_gestures {
        command.arg("--no-gestures");
    }
}

fn resolve_start_paths(args: &mut RunArgs, data_dir: &Path) {
    if args.proof_log.is_none() {
        args.proof_log = Some(data_dir.join("jfp-sensor-proof.jsonl"));
    }
    if args.key_file.is_none() {
        args.key_file = Some(data_dir.join("sensor.key"));
    }
}

fn run_start(mut args: RunArgs) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(path) = state_path() {
        if let Some((pid, socket)) = read_state(&path) {
            if sensor_process_alive(pid) {
                println!(
                    "jfp-sensor is already running (pid {pid}, socket {})",
                    socket.display()
                );
                return Ok(());
            }
            let _ = std::fs::remove_file(&path);
        }
    }
    if args.socket.exists() {
        let _ = std::fs::remove_file(&args.socket);
    }

    let data_dir = setup::data_dir()?;
    std::fs::create_dir_all(&data_dir).map_err(|error| {
        format!(
            "cannot create data directory {}: {error}",
            data_dir.display()
        )
    })?;
    resolve_start_paths(&mut args, &data_dir);
    let log_path = data_dir.join("jfp-sensor.log");
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| format!("cannot open log {}: {error}", log_path.display()))?;
    let log_errors = log
        .try_clone()
        .map_err(|error| format!("cannot clone log handle: {error}"))?;
    let exe = std::env::current_exe()
        .map_err(|error| format!("cannot locate jfp-sensor binary: {error}"))?;

    let mut command = ProcessCommand::new(exe);
    command.arg("run");
    append_run_args(&mut command, &args);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_errors));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let child = command
        .spawn()
        .map_err(|error| format!("cannot start sensor in background: {error}"))?;
    let pid = child.id();
    write_state(pid, &args.socket)?;

    let deadline = Instant::now() + Duration::from_secs(15);
    while process_alive(pid) && !args.socket.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    if !process_alive(pid) {
        let _ = std::fs::remove_file(&args.socket);
        if let Some(path) = state_path() {
            let _ = std::fs::remove_file(path);
        }
        let detail = last_log_line(&log_path)
            .map(|line| format!(": {line}"))
            .unwrap_or_default();
        return Err(format!(
            "sensor exited during startup{detail} (log: {})",
            log_path.display()
        )
        .into());
    }

    println!("jfp-sensor started in background (pid {pid})");
    println!("  socket: {}", args.socket.display());
    if let Some(proof_log) = &args.proof_log {
        println!("  proof:  {}", proof_log.display());
    }
    if let Some(key_file) = &args.key_file {
        println!("  key:    {}", key_file.display());
    }
    if args.socket.exists() {
        if let Ok(status) = query_status(&args.socket) {
            if let Some(key_id) = status.key_id {
                println!("  key_id: {key_id}");
            }
        }
        println!("  query:  jfp-sensor sense --seconds 5");
    } else {
        println!("  still starting — check log: {}", log_path.display());
    }
    println!("  log:    {}", log_path.display());
    println!("  stop:   jfp-sensor stop");
    Ok(())
}

fn run_stop() -> Result<(), Box<dyn std::error::Error>> {
    let Some(path) = state_path() else {
        println!("jfp-sensor is not running (no data directory)");
        return Ok(());
    };
    let Some((pid, socket)) = read_state(&path) else {
        println!("jfp-sensor is not running");
        return Ok(());
    };
    if !sensor_process_alive(pid) {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&socket);
        println!("jfp-sensor is not running (removed stale state)");
        return Ok(());
    }

    let children = child_pids(pid);
    let group = format!("-{pid}");
    let mut sent = ProcessCommand::new("kill")
        .args(["-TERM", "--", &group])
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if !sent {
        sent = ProcessCommand::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
    }
    if !sent {
        return Err(format!("could not stop process {pid} (kill failed)").into());
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while process_alive(pid) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    if process_alive(pid) {
        let _ = ProcessCommand::new("kill")
            .args(["-KILL", "--", &group])
            .status();
        let grace = Instant::now() + Duration::from_secs(2);
        while process_alive(pid) && Instant::now() < grace {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    // Clean up any child (e.g. ffmpeg) that outlived the sensor process.
    for child in children {
        if process_alive(child) {
            let _ = ProcessCommand::new("kill")
                .args(["-KILL", &child.to_string()])
                .status();
        }
    }
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&socket);
    println!("jfp-sensor stopped (pid {pid})");
    Ok(())
}

fn run_status() -> Result<(), Box<dyn std::error::Error>> {
    let Some(path) = state_path() else {
        println!("jfp-sensor is not running");
        return Ok(());
    };
    match read_state(&path) {
        Some((pid, socket)) if sensor_process_alive(pid) => {
            let socket_state = if socket.exists() {
                format!("socket {}", socket.display())
            } else {
                format!("socket not ready ({})", socket.display())
            };
            println!("jfp-sensor is running (pid {pid}, {socket_state})");
            if socket.exists() {
                if let Ok(status) = query_status(&socket) {
                    if let Some(key_id) = status.key_id {
                        println!("  key_id:    {key_id}");
                    }
                    if let Some(proof_log) = status.proof_log {
                        println!("  proof_log: {proof_log}");
                    }
                }
            }
        }
        Some((_, socket)) => println!(
            "jfp-sensor is not running (stale state for socket {})",
            socket.display()
        ),
        None => println!("jfp-sensor is not running"),
    }
    Ok(())
}

fn run_setup(args: SetupArgs) -> Result<(), Box<dyn std::error::Error>> {
    println!("jfp-sensor setup");
    if setup::ffmpeg_available() {
        println!("[ok] ffmpeg found");
    } else {
        println!("[!] ffmpeg not found — install it first (e.g. `sudo apt install ffmpeg`)");
    }

    match detect_camera() {
        Some(camera) => println!("[ok] camera detected: {camera}"),
        None => println!(
            "[!] no /dev/video* camera found — connect a webcam, or pass \
             --source <device|video file|rtsp://...> to `jfp-sensor run`"
        ),
    }

    match setup::resolve_model(None, !args.no_download) {
        Ok(Some(path)) => println!("[ok] detector model ready: {}", path.display()),
        Ok(None) => println!(
            "[ok] detector model not installed — the sensor will use the built-in \
             motion detector (works without a download; object names need the model)"
        ),
        Err(error) => println!("[!] detector model problem: {error}"),
    }

    if !args.no_skill {
        match std::env::var_os("HOME") {
            Some(home) => {
                for line in setup::install_skill(Path::new(&home))? {
                    println!("[ok] {line}");
                }
            }
            None => println!("[!] HOME is not set — cannot install the agent skill automatically"),
        }
    }

    println!();
    println!("Next steps:");
    println!(
        "  1. Start the sensor:   jfp-sensor start   (background; stop with `jfp-sensor stop`)"
    );
    println!(
        "  2. Ask your agent:     \"What does the camera see?\"  (it runs `jfp-sensor sense --seconds 5`)"
    );
    println!("     Wave at the camera: the agent can query `jfp-sensor sense --label wave`");
    Ok(())
}

fn run_demo() -> Result<(), Box<dyn std::error::Error>> {
    let atom = Atom::new(
        Utc::now(),
        SpatialPayload {
            pos: [12.5, -4.0, 1.25],
            vector: [0.0, 0.0, 1.0],
            label: "camera:dummy-frame-001".into(),
        },
        AtomMetadata {
            confidence: 0.92,
            source_id: "camera:dummy".into(),
            noise: 0.03,
        },
        AtomAuth {
            signature: "00".repeat(32),
            key_id: String::new(),
        },
    )?;

    let accepted = JfpBox::default().accept(atom)?;
    let proof_path = std::env::temp_dir().join("jfp-sensor-interface-proof.jsonl");
    let mut chain = ProofChain::new(&proof_path, "0".repeat(64));
    let proof = chain.append_atom(&accepted)?;

    println!("JFP frame:\n{}", accepted.to_jfp_frame()?);
    println!("proof entry: {}", serde_json::to_string_pretty(&proof)?);
    println!("proof log: {}", proof_path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{is_sensor_cmdline, resolve_start_paths, RunArgs};
    use std::path::{Path, PathBuf};

    #[test]
    fn sensor_cmdline_matches_only_jfp_sensor_binary() {
        assert!(is_sensor_cmdline(b"/usr/local/bin/jfp-sensor\0run\0"));
        assert!(is_sensor_cmdline(b"jfp-sensor\0run\0"));
        assert!(!is_sensor_cmdline(b"/usr/bin/python3\0script.py\0"));
        assert!(!is_sensor_cmdline(b"/usr/bin/jfp-sensor-other\0"));
        assert!(!is_sensor_cmdline(b""));
    }

    #[test]
    fn start_defaults_key_and_proof_log_into_data_dir_unless_explicit() {
        let data_dir = Path::new("/tmp/jfp-test-data");
        let mut defaults = RunArgs::default();
        resolve_start_paths(&mut defaults, data_dir);
        assert_eq!(
            defaults.proof_log,
            Some(data_dir.join("jfp-sensor-proof.jsonl"))
        );
        assert_eq!(defaults.key_file, Some(data_dir.join("sensor.key")));

        let mut explicit = RunArgs {
            proof_log: Some(PathBuf::from("/custom/proof.jsonl")),
            key_file: Some(PathBuf::from("/custom/sensor.key")),
            ..RunArgs::default()
        };
        resolve_start_paths(&mut explicit, data_dir);
        assert_eq!(
            explicit.proof_log,
            Some(PathBuf::from("/custom/proof.jsonl"))
        );
        assert_eq!(explicit.key_file, Some(PathBuf::from("/custom/sensor.key")));
    }
}
