// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Camera pipeline: ffmpeg frames -> detector -> tracker -> signed atom ->
//! JFP-Box gate -> proof chain -> agent hub.

use crate::capture::{redact_source, Capture, CaptureConfig};
use crate::daemon::AgentHub;
use crate::detector::{MotionDetector, ObjectDetector, YoloDetector};
use crate::signing::SensorKey;
use crate::tracker::Tracker;
use crate::{
    Atom, AtomAuth, AtomMetadata, AtomPayload, JfpBox, ProofChain, ValidationError, VisionPayload,
};
use std::io::Write;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct RunConfig {
    pub source: String,
    pub camera_id: String,
    pub model: Option<PathBuf>,
    pub detector: String,
    pub fps: f32,
    pub width: u32,
    pub height: u32,
    pub min_confidence: f32,
    pub proof_log: PathBuf,
    pub key_file: PathBuf,
    pub socket: Option<PathBuf>,
    pub realtime: bool,
    pub loop_file: bool,
    pub max_frames: u64,
    pub quiet: bool,
    pub emit_stdout: bool,
}

pub fn run(config: RunConfig) -> Result<(), String> {
    let key = SensorKey::load_or_create(&config.key_file)?;
    let mut detector: Box<dyn ObjectDetector> = match config.detector.as_str() {
        "yolo" => {
            let model = config
                .model
                .clone()
                .unwrap_or_else(|| PathBuf::from("models/yolov8n.onnx"));
            Box::new(YoloDetector::new(&model, 0.25)?)
        }
        "motion" => Box::new(MotionDetector::new()),
        other => {
            return Err(format!(
                "unknown detector '{other}' (use 'yolo' or 'motion')"
            ))
        }
    };
    let model_id = detector.model_id();

    let mut capture = Capture::open(&CaptureConfig {
        source: config.source.clone(),
        fps: config.fps,
        width: config.width,
        height: config.height,
        realtime: config.realtime,
        loop_file: config.loop_file,
    })?;
    let mut chain = ProofChain::new(&config.proof_log, "0".repeat(64));
    let mut tracker = Tracker::new();
    let hub = match &config.socket {
        Some(path) => Some(AgentHub::start(path)?),
        None => None,
    };
    if !config.quiet {
        eprintln!(
            "jfp-sensor: camera ready (camera={} source={} detector={})",
            config.camera_id,
            redact_source(&config.source),
            model_id
        );
        if let Some(socket) = &config.socket {
            eprintln!("jfp-sensor: agent socket ready: {}", socket.display());
            eprintln!("jfp-sensor: ask your agent to run: jfp-sensor sense --seconds 5");
        }
        eprintln!(
            "jfp-sensor: proof log {} | key {}",
            config.proof_log.display(),
            config.key_file.display()
        );
        eprintln!("jfp-sensor: press Ctrl-C to stop");
    }
    let gate = JfpBox {
        minimum_confidence: config.min_confidence,
    };
    let source_id = format!("camera:{}", config.camera_id);

    let (mut frames, mut atoms, mut skipped) = (0u64, 0u64, 0u64);
    while let Some(frame) = capture.next_frame()? {
        frames += 1;
        let detections = detector.detect(&frame)?;
        let tracked = tracker.update(detections);
        let frame_sha256 = frame.sha256_hex();
        let frame_id = format!("{}:f-{:06}", config.camera_id, frame.seq);

        for tracked_detection in tracked {
            let payload = VisionPayload {
                camera_id: config.camera_id.clone(),
                frame_id: frame_id.clone(),
                frame_sha256: frame_sha256.clone(),
                track_id: tracked_detection.track_id,
                event: tracked_detection.event.to_string(),
                label: tracked_detection.detection.label.clone(),
                bbox: tracked_detection.detection.bbox,
                raw_score: tracked_detection.detection.score,
                detector_model: model_id.clone(),
            };
            let mut atom = Atom::from_payload(
                frame.capture_ts,
                AtomPayload::Vision(payload),
                AtomMetadata {
                    confidence: tracked_detection.detection.score,
                    source_id: source_id.clone(),
                    noise: 0.0,
                },
                AtomAuth {
                    signature: String::new(),
                    key_id: String::new(),
                },
            )
            .map_err(|error| format!("cannot build atom: {error}"))?;
            key.sign_atom(&mut atom)?;

            match gate.accept(atom) {
                Ok(accepted) => {
                    chain
                        .append_atom(&accepted)
                        .map_err(|error| format!("proof chain error: {error}"))?;
                    if config.emit_stdout {
                        let frame_text = accepted
                            .to_jfp_frame()
                            .map_err(|error| format!("cannot format JFP frame: {error}"))?;
                        let mut stdout = std::io::stdout().lock();
                        if let Err(error) = writeln!(stdout, "{frame_text}") {
                            if error.kind() != std::io::ErrorKind::BrokenPipe {
                                eprintln!("jfp-sensor: cannot write frame to stdout: {error}");
                            }
                        }
                    }
                    if let Some(hub) = &hub {
                        hub.publish(&accepted);
                    }
                    atoms += 1;
                }
                Err(ValidationError::ConfidenceTooLow { .. }) => {
                    skipped += 1;
                }
                Err(error) => {
                    skipped += 1;
                    eprintln!("jfp-sensor: atom rejected: {error}");
                }
            }
        }

        if config.max_frames > 0 && frames >= config.max_frames {
            break;
        }
    }

    if !config.quiet {
        eprintln!(
            "jfp-sensor: done frames={frames} atoms={atoms} skipped={skipped} proof_log={}",
            config.proof_log.display()
        );
    }
    Ok(())
}
