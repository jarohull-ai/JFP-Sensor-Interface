// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

use chrono::Utc;
use clap::{Args, Parser, Subcommand, ValueEnum};
use jfp_sensor_interface::capture::detect_camera;
use jfp_sensor_interface::client;
use jfp_sensor_interface::config::{self, Config, Profile};
use jfp_sensor_interface::daemon::{query_status, watch_atoms_with_key, Filter};
use jfp_sensor_interface::pipeline::{run, RunConfig};
use jfp_sensor_interface::setup;
use jfp_sensor_interface::signing::SensorKey;
use jfp_sensor_interface::{Atom, AtomAuth, AtomMetadata, JfpBox, ProofChain, SpatialPayload};
use serde::Serialize;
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
    /// Generate a commented ~/.config/jfp-sensor/config.toml starter file.
    #[command(name = "init-config")]
    InitConfig(InitConfigArgs),
    /// Start the camera sensor in the background (same options as `run`).
    Start(RunArgs),
    /// Stop a background sensor started with `jfp-sensor start`.
    Stop,
    /// Report whether the background sensor is running.
    Status(StatusArgs),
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

#[derive(Clone, Copy, ValueEnum)]
enum ProfileArg {
    Observe,
    #[value(name = "desk-demo")]
    DeskDemo,
    Guard,
}

impl From<ProfileArg> for Profile {
    fn from(value: ProfileArg) -> Self {
        match value {
            ProfileArg::Observe => Profile::Observe,
            ProfileArg::DeskDemo => Profile::DeskDemo,
            ProfileArg::Guard => Profile::Guard,
        }
    }
}

#[derive(Args)]
struct InitConfigArgs {
    /// Starter profile to write (observe, desk-demo, or guard).
    #[arg(long, value_enum, default_value_t = ProfileArg::Observe)]
    profile: ProfileArg,
    /// Overwrite an existing config.toml.
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct StatusArgs {
    /// Emit sensor status as JSON (for scripts and shell plugins).
    #[arg(long)]
    json: bool,
}

#[derive(Args, Default)]
struct RunArgs {
    /// Optional TOML config file (default: ~/.config/jfp-sensor/config.toml if present).
    #[arg(long)]
    config: Option<PathBuf>,
    /// Camera device (/dev/video0), RTSP URL, or video file. If omitted, the
    /// first /dev/video* device is auto-detected.
    #[arg(long)]
    source: Option<String>,
    /// Camera identifier (default: cam-01).
    #[arg(long)]
    camera_id: Option<String>,
    /// Detector: yolo (ONNX model) or motion (no model needed; default: yolo).
    #[arg(long)]
    detector: Option<String>,
    /// Path to yolov8n.onnx (default: models/yolov8n.onnx or auto-download).
    #[arg(long)]
    model: Option<PathBuf>,
    /// Do not download the detector model automatically; use motion fallback.
    #[arg(long)]
    no_download: bool,
    /// Detection frame rate in FPS (default: 2.0).
    #[arg(long)]
    fps: Option<f32>,
    /// Capture frame width (default: 640).
    #[arg(long)]
    width: Option<u32>,
    /// Capture frame height (default: 360).
    #[arg(long)]
    height: Option<u32>,
    /// Minimum confidence threshold in [0.0, 1.0] (default: 0.7).
    #[arg(long = "min-confidence")]
    min_confidence: Option<f32>,
    /// Stationary track_update heartbeat interval in seconds (default: 10).
    #[arg(long = "heartbeat-seconds")]
    heartbeat_seconds: Option<u64>,
    /// Proof-chain JSONL log path (default: jfp-sensor-proof.jsonl for `run`,
    /// or `<data_dir>/jfp-sensor-proof.jsonl` for `start`).
    #[arg(long)]
    proof_log: Option<PathBuf>,
    /// Ed25519 sensor key file (default: sensor.key for `run`,
    /// or `<data_dir>/sensor.key` for `start`).
    #[arg(long)]
    key_file: Option<PathBuf>,
    /// Agent Unix socket path (default: $XDG_RUNTIME_DIR/jfp-sensor.sock or /tmp/jfp-sensor.sock).
    #[arg(long)]
    socket: Option<PathBuf>,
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
    /// Enable the MediaPipe 21-landmark ONNX hand gesture detector.
    #[arg(long, conflicts_with = "no_hands")]
    hands: bool,
    /// Disable the ONNX hand gesture detector even if enabled in config.toml.
    #[arg(long = "no-hands")]
    no_hands: bool,
    /// Enable [[actions]] rules even if disabled in config.toml.
    #[arg(long, conflicts_with = "no_actions")]
    actions: bool,
    /// Disable all [[actions]] rules even if enabled in config.toml.
    #[arg(long = "no-actions")]
    no_actions: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum OutputFormat {
    Json,
    Jfp,
    Text,
}

#[derive(Args)]
struct LatestArgs {
    /// Sensor Unix socket (default: config.toml or $XDG_RUNTIME_DIR/jfp-sensor.sock).
    #[arg(long)]
    socket: Option<PathBuf>,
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
    /// Sensor Unix socket (default: config.toml or $XDG_RUNTIME_DIR/jfp-sensor.sock).
    #[arg(long)]
    socket: Option<PathBuf>,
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
    /// Socket to query (default: config.toml or $XDG_RUNTIME_DIR/jfp-sensor.sock).
    #[arg(long)]
    socket: Option<PathBuf>,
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
    /// Sensor Unix socket to query (default: config.toml or $XDG_RUNTIME_DIR/jfp-sensor.sock).
    #[arg(long)]
    socket: Option<PathBuf>,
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
        Command::InitConfig(args) => run_init_config(args),
        Command::Start(args) => run_start(args),
        Command::Stop => run_stop(),
        Command::Status(args) => run_status(args),
        Command::Run(args) => {
            install_signal_handlers();
            let cfg = load_run_config(args.config.as_deref())?;
            let resolved = resolve_run_settings(&args, &cfg, None);
            let source = resolved.source.or_else(detect_camera).ok_or_else(|| {
                "no camera found (/dev/video*). Connect a webcam, or pass \
                     --source <device|video file|rtsp://...>; run `jfp-sensor setup` \
                     to check your environment"
                    .to_string()
            })?;
            let (detector, model) = if resolved.detector == "yolo" {
                match &resolved.model {
                    Some(path) => ("yolo".to_string(), Some(path.clone())),
                    None => match setup::resolve_model(None, !args.no_download)? {
                        Some(path) => ("yolo".to_string(), Some(path)),
                        None => ("motion".to_string(), None),
                    },
                }
            } else {
                (resolved.detector, resolved.model)
            };
            let hand_models = if resolved.hands {
                match setup::resolve_hand_models(!args.no_download) {
                    Ok(models) => models,
                    Err(error) => {
                        eprintln!(
                            "jfp-sensor: hand models unavailable ({error}); continuing without hands"
                        );
                        None
                    }
                }
            } else {
                None
            };
            let socket = resolved.socket;
            let _ = write_state(std::process::id(), &socket);
            let result = run(RunConfig {
                source,
                camera_id: resolved.camera_id,
                model,
                detector,
                fps: resolved.fps,
                width: resolved.width,
                height: resolved.height,
                min_confidence: resolved.min_confidence,
                thresholds: cfg.thresholds,
                heartbeat_seconds: resolved.heartbeat_seconds,
                proof_log: resolved.proof_log,
                key_file: resolved.key_file,
                socket: Some(socket),
                realtime: args.realtime,
                loop_file: args.loop_file,
                max_frames: args.max_frames,
                quiet: args.quiet,
                emit_stdout: !args.quiet,
                gestures: resolved.gestures,
                hands: resolved.hands,
                hand_models,
                actions_enabled: resolved.actions_enabled,
                actions: cfg.actions,
            });
            remove_state_if_owned();
            result?;
            Ok(())
        }
        Command::Latest(args) => {
            let socket = resolve_client_socket(args.socket)?;
            let query = jfp_sensor_interface::client::Query {
                label: args.label,
                camera: args.camera,
                min_confidence: args.min_confidence,
            };
            let atoms = jfp_sensor_interface::client::query_with_key(
                &socket.display().to_string(),
                args.seconds,
                &query,
                args.key_id.as_deref(),
            )?;
            print_atoms(&atoms, args.format)?;
            Ok(())
        }
        Command::Watch(args) => {
            let socket = resolve_client_socket(args.socket)?;
            let filter = Filter {
                label: args.label,
                camera: args.camera,
                min_confidence: args.min_confidence,
            };
            watch_atoms_with_key(&socket, &filter, args.key_id.as_deref(), |atom| {
                let _ = print_atoms(std::slice::from_ref(atom), args.format);
            })?;
            Ok(())
        }
        Command::Sense(args) => {
            let socket = resolve_client_socket(args.socket)?;
            let query = jfp_sensor_interface::client::Query {
                label: args.label,
                camera: args.camera,
                min_confidence: args.min_confidence,
            };
            let atoms = jfp_sensor_interface::client::query_with_key(
                &socket.display().to_string(),
                args.seconds,
                &query,
                args.key_id.as_deref(),
            )?;
            print_atoms(&atoms, args.format)?;
            Ok(())
        }
        Command::Mcp(args) => {
            let socket = resolve_client_socket(args.socket)?;
            jfp_sensor_interface::mcp::serve_with_key(socket, args.key_id)?;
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

#[derive(Debug, PartialEq)]
struct ResolvedRunSettings {
    source: Option<String>,
    camera_id: String,
    detector: String,
    model: Option<PathBuf>,
    fps: f32,
    width: u32,
    height: u32,
    min_confidence: f32,
    heartbeat_seconds: u64,
    gestures: bool,
    hands: bool,
    actions_enabled: bool,
    proof_log: PathBuf,
    key_file: PathBuf,
    socket: PathBuf,
}

fn load_run_config(explicit: Option<&Path>) -> Result<Config, String> {
    match explicit {
        Some(path) => config::load_from_path(path),
        None => config::load_default(),
    }
}

fn resolve_client_socket(explicit: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(socket) = explicit {
        return Ok(socket);
    }
    let cfg = config::load_default()?;
    Ok(cfg
        .sensor
        .socket
        .unwrap_or_else(client::default_socket_path))
}

fn resolve_run_settings(
    args: &RunArgs,
    cfg: &Config,
    start_data_dir: Option<&Path>,
) -> ResolvedRunSettings {
    let default_proof = start_data_dir
        .map(|dir| dir.join("jfp-sensor-proof.jsonl"))
        .unwrap_or_else(|| PathBuf::from("jfp-sensor-proof.jsonl"));
    let default_key = start_data_dir
        .map(|dir| dir.join("sensor.key"))
        .unwrap_or_else(|| PathBuf::from("sensor.key"));
    let gestures = if args.no_gestures {
        false
    } else {
        cfg.sensor.gestures.unwrap_or(true)
    };
    let hands = if args.hands {
        true
    } else if args.no_hands {
        false
    } else {
        cfg.sensor.hands.unwrap_or(false)
    };
    let actions_enabled = if args.actions {
        true
    } else if args.no_actions {
        false
    } else {
        cfg.sensor.actions_enabled.unwrap_or(false)
    };
    ResolvedRunSettings {
        source: args.source.clone().or_else(|| cfg.sensor.source.clone()),
        camera_id: args
            .camera_id
            .clone()
            .or_else(|| cfg.sensor.camera_id.clone())
            .unwrap_or_else(|| "cam-01".to_string()),
        detector: args
            .detector
            .clone()
            .or_else(|| cfg.sensor.detector.clone())
            .unwrap_or_else(|| "yolo".to_string()),
        model: args.model.clone().or_else(|| cfg.sensor.model.clone()),
        fps: args.fps.or(cfg.sensor.fps).unwrap_or(2.0),
        width: args.width.or(cfg.sensor.width).unwrap_or(640),
        height: args.height.or(cfg.sensor.height).unwrap_or(360),
        min_confidence: args
            .min_confidence
            .or(cfg.sensor.min_confidence)
            .unwrap_or(0.7),
        heartbeat_seconds: args
            .heartbeat_seconds
            .or(cfg.sensor.heartbeat_seconds)
            .unwrap_or(10),
        gestures,
        hands,
        actions_enabled,
        proof_log: args
            .proof_log
            .clone()
            .or_else(|| cfg.sensor.proof_log.clone())
            .unwrap_or(default_proof),
        key_file: args
            .key_file
            .clone()
            .or_else(|| cfg.sensor.key_file.clone())
            .unwrap_or(default_key),
        socket: args
            .socket
            .clone()
            .or_else(|| cfg.sensor.socket.clone())
            .unwrap_or_else(client::default_socket_path),
    }
}

fn append_run_args(command: &mut ProcessCommand, args: &RunArgs, resolved: &ResolvedRunSettings) {
    if let Some(cfg) = &args.config {
        command.arg("--config").arg(cfg);
    }
    if let Some(source) = &resolved.source {
        command.arg("--source").arg(source);
    }
    command.arg("--camera-id").arg(&resolved.camera_id);
    command.arg("--detector").arg(&resolved.detector);
    if let Some(model) = &resolved.model {
        command.arg("--model").arg(model);
    }
    if args.no_download {
        command.arg("--no-download");
    }
    command.arg("--fps").arg(resolved.fps.to_string());
    command.arg("--width").arg(resolved.width.to_string());
    command.arg("--height").arg(resolved.height.to_string());
    command
        .arg("--min-confidence")
        .arg(resolved.min_confidence.to_string());
    command
        .arg("--heartbeat-seconds")
        .arg(resolved.heartbeat_seconds.to_string());
    command.arg("--proof-log").arg(&resolved.proof_log);
    command.arg("--key-file").arg(&resolved.key_file);
    command.arg("--socket").arg(&resolved.socket);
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
    if !resolved.gestures {
        command.arg("--no-gestures");
    }
    if resolved.hands {
        command.arg("--hands");
    } else {
        command.arg("--no-hands");
    }
    if resolved.actions_enabled {
        command.arg("--actions");
    } else {
        command.arg("--no-actions");
    }
}

fn run_init_config(args: InitConfigArgs) -> Result<(), Box<dyn std::error::Error>> {
    let path = config::config_path()?;
    let profile: Profile = args.profile.into();
    config::write_init_config(&path, profile, args.force)?;
    println!("Wrote config to {}", path.display());
    println!("Edit it to customize [sensor] or [thresholds]; CLI flags always override it.");
    Ok(())
}

fn run_start(args: RunArgs) -> Result<(), Box<dyn std::error::Error>> {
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

    let cfg = load_run_config(args.config.as_deref())?;
    let data_dir = setup::data_dir()?;
    std::fs::create_dir_all(&data_dir).map_err(|error| {
        format!(
            "cannot create data directory {}: {error}",
            data_dir.display()
        )
    })?;
    let resolved = resolve_run_settings(&args, &cfg, Some(&data_dir));
    if resolved.socket.exists() {
        let _ = std::fs::remove_file(&resolved.socket);
    }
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
    append_run_args(&mut command, &args, &resolved);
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
    write_state(pid, &resolved.socket)?;

    let deadline = Instant::now() + Duration::from_secs(15);
    while process_alive(pid) && !resolved.socket.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    if !process_alive(pid) {
        let _ = std::fs::remove_file(&resolved.socket);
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
    println!("  socket: {}", resolved.socket.display());
    println!("  proof:  {}", resolved.proof_log.display());
    println!("  key:    {}", resolved.key_file.display());
    if resolved.socket.exists() {
        if let Ok(status) = query_status(&resolved.socket) {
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

#[derive(Debug, Serialize)]
struct StatusJson {
    running: bool,
    pid: Option<u32>,
    socket: String,
    key_id: Option<String>,
    proof_log: Option<String>,
    buffered_atoms: Option<usize>,
    detector: Option<String>,
    camera_id: Option<String>,
    actions_enabled: Option<bool>,
    actions_count: Option<usize>,
    hands_enabled: Option<bool>,
}

fn run_status(args: StatusArgs) -> Result<(), Box<dyn std::error::Error>> {
    let default_socket = resolve_client_socket(None)
        .unwrap_or_else(|_| client::default_socket_path())
        .display()
        .to_string();

    let state = state_path().and_then(|path| read_state(&path));
    match state {
        Some((pid, socket)) if sensor_process_alive(pid) => {
            let live = if socket.exists() {
                query_status(&socket).ok()
            } else {
                None
            };
            if args.json {
                let report = StatusJson {
                    running: true,
                    pid: Some(pid),
                    socket: socket.display().to_string(),
                    key_id: live.as_ref().and_then(|s| s.key_id.clone()),
                    proof_log: live.as_ref().and_then(|s| s.proof_log.clone()),
                    buffered_atoms: live.as_ref().map(|s| s.buffered_atoms),
                    detector: live.as_ref().and_then(|s| s.detector.clone()),
                    camera_id: live.as_ref().and_then(|s| s.camera_id.clone()),
                    actions_enabled: live.as_ref().map(|s| s.actions_enabled),
                    actions_count: live.as_ref().map(|s| s.actions_count),
                    hands_enabled: live.as_ref().map(|s| s.hands_enabled),
                };
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            let socket_state = if socket.exists() {
                format!("socket {}", socket.display())
            } else {
                format!("socket not ready ({})", socket.display())
            };
            println!("jfp-sensor is running (pid {pid}, {socket_state})");
            if let Some(status) = live {
                if let Some(key_id) = status.key_id {
                    println!("  key_id:    {key_id}");
                }
                if let Some(proof_log) = status.proof_log {
                    println!("  proof_log: {proof_log}");
                }
                if let Some(detector) = status.detector {
                    println!("  detector:  {detector}");
                }
                if let Some(camera_id) = status.camera_id {
                    println!("  camera_id: {camera_id}");
                }
                println!(
                    "  hands:     {}",
                    if status.hands_enabled { "on" } else { "off" }
                );
                if status.actions_enabled {
                    println!("  actions:   enabled ({} rule(s))", status.actions_count);
                } else {
                    println!("  actions:   off");
                }
            }
        }
        Some((_, socket)) => {
            if args.json {
                let report = StatusJson {
                    running: false,
                    pid: None,
                    socket: socket.display().to_string(),
                    key_id: None,
                    proof_log: None,
                    buffered_atoms: None,
                    detector: None,
                    camera_id: None,
                    actions_enabled: None,
                    actions_count: None,
                    hands_enabled: None,
                };
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            println!(
                "jfp-sensor is not running (stale state for socket {})",
                socket.display()
            );
        }
        None => {
            if args.json {
                let report = StatusJson {
                    running: false,
                    pid: None,
                    socket: default_socket,
                    key_id: None,
                    proof_log: None,
                    buffered_atoms: None,
                    detector: None,
                    camera_id: None,
                    actions_enabled: None,
                    actions_count: None,
                    hands_enabled: None,
                };
                println!("{}", serde_json::to_string_pretty(&report)?);
                return Ok(());
            }
            println!("jfp-sensor is not running");
        }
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
    let key = SensorKey::generate_ephemeral();
    let mut atom = Atom::new(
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
            signature: String::new(),
            key_id: String::new(),
        },
    )?;
    key.sign_atom(&mut atom)?;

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
    use super::{is_sensor_cmdline, resolve_run_settings, RunArgs};
    use jfp_sensor_interface::config::{Config, SensorConfig};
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
        let empty = Config::default();

        let defaults = resolve_run_settings(&RunArgs::default(), &empty, Some(data_dir));
        assert_eq!(defaults.proof_log, data_dir.join("jfp-sensor-proof.jsonl"));
        assert_eq!(defaults.key_file, data_dir.join("sensor.key"));

        let explicit_args = RunArgs {
            proof_log: Some(PathBuf::from("/custom/proof.jsonl")),
            key_file: Some(PathBuf::from("/custom/sensor.key")),
            ..RunArgs::default()
        };
        let explicit = resolve_run_settings(&explicit_args, &empty, Some(data_dir));
        assert_eq!(explicit.proof_log, PathBuf::from("/custom/proof.jsonl"));
        assert_eq!(explicit.key_file, PathBuf::from("/custom/sensor.key"));
    }

    #[test]
    fn cli_flags_override_config_toml_values() {
        let cfg = Config {
            sensor: SensorConfig {
                source: Some("/dev/video2".to_string()),
                camera_id: Some("desk-cam".to_string()),
                detector: Some("motion".to_string()),
                fps: Some(4.0),
                min_confidence: Some(0.8),
                gestures: Some(false),
                hands: Some(true),
                heartbeat_seconds: Some(30),
                actions_enabled: Some(true),
                socket: Some(PathBuf::from("/tmp/from-config.sock")),
                ..SensorConfig::default()
            },
            ..Config::default()
        };

        let from_cfg = resolve_run_settings(&RunArgs::default(), &cfg, None);
        assert_eq!(from_cfg.source.as_deref(), Some("/dev/video2"));
        assert_eq!(from_cfg.camera_id, "desk-cam");
        assert_eq!(from_cfg.detector, "motion");
        assert_eq!(from_cfg.fps, 4.0);
        assert_eq!(from_cfg.min_confidence, 0.8);
        assert!(!from_cfg.gestures);
        assert!(from_cfg.hands);
        assert_eq!(from_cfg.heartbeat_seconds, 30);
        assert!(from_cfg.actions_enabled);
        assert_eq!(from_cfg.socket, PathBuf::from("/tmp/from-config.sock"));

        let cli_override = resolve_run_settings(
            &RunArgs {
                source: Some("/dev/video0".to_string()),
                camera_id: Some("cli-cam".to_string()),
                fps: Some(1.0),
                heartbeat_seconds: Some(5),
                no_hands: true,
                no_actions: true,
                socket: Some(PathBuf::from("/tmp/from-cli.sock")),
                ..RunArgs::default()
            },
            &cfg,
            None,
        );
        assert_eq!(cli_override.source.as_deref(), Some("/dev/video0"));
        assert_eq!(cli_override.camera_id, "cli-cam");
        assert_eq!(cli_override.fps, 1.0);
        assert_eq!(cli_override.heartbeat_seconds, 5);
        assert!(!cli_override.hands);
        assert!(!cli_override.actions_enabled);
        assert_eq!(cli_override.socket, PathBuf::from("/tmp/from-cli.sock"));
    }
}
