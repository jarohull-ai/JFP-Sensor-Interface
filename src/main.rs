// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

use chrono::Utc;
use clap::{Args, Parser, Subcommand, ValueEnum};
use jfp_sensor_interface::capture::detect_camera;
use jfp_sensor_interface::daemon::{watch_atoms, Filter};
use jfp_sensor_interface::pipeline::{run, RunConfig};
use jfp_sensor_interface::setup;
use jfp_sensor_interface::{
    Atom, AtomAuth, AtomMetadata, AtomPayload, JfpBox, ProofChain, SpatialPayload,
};
use std::path::{Path, PathBuf};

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
    /// Capture frames, detect objects, emit signed atoms, serve the agent socket.
    /// This is also what runs when you start `jfp-sensor` with no arguments.
    Run(RunArgs),
    /// Ask the running sensor for recent atoms.
    Latest(LatestArgs),
    /// Stream new atoms from the running sensor.
    Watch(WatchArgs),
    /// Query the sensor, verify every signature, then print recent atoms.
    Sense(SenseArgs),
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
    #[arg(long, default_value = "jfp-sensor-proof.jsonl")]
    proof_log: PathBuf,
    #[arg(long, default_value = "sensor.key")]
    key_file: PathBuf,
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
            proof_log: PathBuf::from("jfp-sensor-proof.jsonl"),
            key_file: PathBuf::from("sensor.key"),
            socket: PathBuf::from(jfp_sensor_interface::client::DEFAULT_SOCKET),
            realtime: false,
            loop_file: false,
            max_frames: 0,
            quiet: false,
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
    #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
    format: OutputFormat,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli
        .command
        .unwrap_or_else(|| Command::Run(RunArgs::default()))
    {
        Command::Demo => run_demo(),
        Command::Setup(args) => run_setup(args),
        Command::Run(args) => {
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
            run(RunConfig {
                source,
                camera_id: args.camera_id,
                model,
                detector,
                fps: args.fps,
                width: args.width,
                height: args.height,
                min_confidence: args.min_confidence,
                proof_log: args.proof_log,
                key_file: args.key_file,
                socket: Some(args.socket),
                realtime: args.realtime,
                loop_file: args.loop_file,
                max_frames: args.max_frames,
                quiet: args.quiet,
                emit_stdout: !args.quiet,
            })?;
            Ok(())
        }
        Command::Latest(args) => {
            let query = jfp_sensor_interface::client::Query {
                label: args.label,
                camera: args.camera,
                min_confidence: args.min_confidence,
            };
            let atoms = jfp_sensor_interface::client::query(
                &args.socket.display().to_string(),
                args.seconds,
                &query,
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
            watch_atoms(&args.socket, &filter, |atom| {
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
            let atoms = jfp_sensor_interface::client::query(
                &args.socket.display().to_string(),
                args.seconds,
                &query,
            )?;
            print_atoms(&atoms, args.format)?;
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
                let line = match &atom.payload {
                    AtomPayload::Vision(vision) => format!(
                        "{} {} {} {} track={} conf={:.2} bbox=[{:.3},{:.3},{:.3},{:.3}] frame={} atom={}",
                        atom.timestamp.to_rfc3339(),
                        vision.camera_id,
                        vision.label,
                        vision.event,
                        vision.track_id,
                        atom.metadata.confidence,
                        vision.bbox[0],
                        vision.bbox[1],
                        vision.bbox[2],
                        vision.bbox[3],
                        vision.frame_id,
                        atom.atom_id
                    ),
                    other => format!(
                        "{} {} {} conf={:.2} atom={}",
                        atom.timestamp.to_rfc3339(),
                        atom.metadata.source_id,
                        other.label(),
                        atom.metadata.confidence,
                        atom.atom_id
                    ),
                };
                emit_line(&line);
            }
            Ok(())
        }
    }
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
    println!("  1. Start the sensor:   jfp-sensor");
    println!(
        "  2. Ask your agent:     \"What does the camera see?\"  (it runs `jfp-sensor sense --seconds 5`)"
    );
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
