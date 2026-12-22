// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Camera pipeline: ffmpeg frames -> detector -> tracker -> signed atom ->
//! JFP-Box gate -> proof chain -> agent hub.

use crate::actions::ActionRunner;
use crate::capture::{redact_source, Capture, CaptureConfig};
use crate::config::ActionRule;
use crate::daemon::{AgentHub, HubInfo};
use crate::detector::{MotionDetector, ObjectDetector, YoloDetector};
use crate::gesture::WaveDetector;
use crate::hands::{HandGestureDetector, HANDS_MODEL_ID};
use crate::signing::SensorKey;
use crate::tracker::Tracker;
use crate::{
    Atom, AtomAuth, AtomMetadata, AtomPayload, JfpBox, ProofChain, ValidationError, VisionPayload,
};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set by the CLI signal handler (SIGINT/SIGTERM) to stop the pipeline cleanly:
/// ffmpeg is killed, the socket removed and the proof chain left consistent.
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

pub fn request_stop() {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
}

pub fn stop_requested() -> bool {
    STOP_REQUESTED.load(Ordering::SeqCst)
}

/// Capture rate used when wave detection is enabled. Detection itself still
/// runs at the configured `--fps` (every Nth frame), while the gesture
/// heuristic needs enough temporal samples to see left-right oscillation.
pub const GESTURE_CAPTURE_FPS: f32 = 8.0;
pub const HANDS_TARGET_FPS: f32 = 4.0;
pub const GESTURE_MODEL_ID: &str = "motion-gesture@v1";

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
    pub thresholds: BTreeMap<String, f32>,
    pub heartbeat_seconds: u64,
    pub proof_log: PathBuf,
    pub key_file: PathBuf,
    pub socket: Option<PathBuf>,
    pub realtime: bool,
    pub loop_file: bool,
    pub max_frames: u64,
    pub quiet: bool,
    pub emit_stdout: bool,
    pub gestures: bool,
    pub hands: bool,
    pub hand_models: Option<(PathBuf, PathBuf)>,
    pub actions_enabled: bool,
    pub actions: Vec<ActionRule>,
}

#[allow(clippy::too_many_arguments)]
fn process_vision(
    payload: VisionPayload,
    timestamp: DateTime<Utc>,
    confidence: f32,
    source_id: &str,
    key: &SensorKey,
    default_min_confidence: f32,
    thresholds: &BTreeMap<String, f32>,
    chain: &mut ProofChain,
    hub: Option<&AgentHub>,
    action_runner: &mut ActionRunner,
    emit_stdout: bool,
    atoms: &mut u64,
    skipped: &mut u64,
) -> Result<(), String> {
    let min_confidence = thresholds
        .get(&payload.label)
        .copied()
        .unwrap_or(default_min_confidence);
    let gate = JfpBox {
        minimum_confidence: min_confidence,
    };
    let mut atom = Atom::from_payload(
        timestamp,
        AtomPayload::Vision(payload),
        AtomMetadata {
            confidence,
            source_id: source_id.to_string(),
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
            if emit_stdout {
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
            if let Some(hub) = hub {
                hub.publish(&accepted);
            }
            action_runner.handle_atom(&accepted);
            *atoms += 1;
        }
        Err(ValidationError::ConfidenceTooLow { .. }) => {
            *skipped += 1;
        }
        Err(error) => {
            *skipped += 1;
            eprintln!("jfp-sensor: atom rejected: {error}");
        }
    }
    Ok(())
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

    let capture_fps = if config.gestures {
        config.fps.max(GESTURE_CAPTURE_FPS)
    } else if config.hands {
        config.fps.max(HANDS_TARGET_FPS)
    } else {
        config.fps
    };
    let detection_stride = (capture_fps / config.fps).round().max(1.0) as u64;
    let hands_stride = (capture_fps / HANDS_TARGET_FPS).round().max(1.0) as u64;
    let hands_fps = capture_fps / hands_stride as f32;

    let mut capture = Capture::open(&CaptureConfig {
        source: config.source.clone(),
        fps: capture_fps,
        width: config.width,
        height: config.height,
        realtime: config.realtime,
        loop_file: config.loop_file,
    })?;
    let mut chain = ProofChain::open(&config.proof_log, "0".repeat(64))?;
    let mut tracker = Tracker::with_update_interval_secs(config.heartbeat_seconds.max(1));
    let mut wave_detector = config.gestures.then(|| WaveDetector::new(capture_fps));
    let mut hand_detector = if config.hands {
        match &config.hand_models {
            Some((palm, handpose)) => match HandGestureDetector::new(palm, handpose, hands_fps) {
                Ok(det) => Some(det),
                Err(error) => {
                    eprintln!(
                        "jfp-sensor: hand gesture detector unavailable ({error}); continuing without hands"
                    );
                    None
                }
            },
            None => {
                eprintln!(
                    "jfp-sensor: hand gesture models unavailable; continuing without hand gestures"
                );
                None
            }
        }
    } else {
        None
    };
    let mut action_runner = ActionRunner::new(config.actions_enabled, config.actions.clone());
    let hub = match &config.socket {
        Some(path) => Some(AgentHub::start_with_metadata(
            path,
            HubInfo {
                key_id: Some(key.public_key_hex()),
                proof_log: Some(config.proof_log.clone()),
                detector: Some(model_id.clone()),
                camera_id: Some(config.camera_id.clone()),
                actions_enabled: action_runner.is_enabled(),
                actions_count: action_runner.active_rule_count(),
                hands_enabled: hand_detector.is_some(),
            },
        )?),
        None => None,
    };
    if !config.quiet {
        eprintln!(
            "jfp-sensor: camera ready (camera={} source={} detector={} gestures={} hands={})",
            config.camera_id,
            redact_source(&config.source),
            model_id,
            if config.gestures { "wave" } else { "off" },
            if hand_detector.is_some() { "on" } else { "off" }
        );
        if let Some(socket) = &config.socket {
            eprintln!("jfp-sensor: agent socket ready: {}", socket.display());
            eprintln!("jfp-sensor: ask your agent to run: jfp-sensor sense --seconds 5");
        }
        eprintln!(
            "jfp-sensor: proof log {} | key {} | key_id {}",
            config.proof_log.display(),
            config.key_file.display(),
            key.public_key_hex()
        );
        eprintln!("jfp-sensor: press Ctrl-C to stop");
    }
    let source_id = format!("camera:{}", config.camera_id);

    let hand_wave_suppress_frames = (capture_fps * 1.5).round().max(1.0) as u64;
    let mut last_hand_seen_frame: Option<u64> = None;

    let (mut frames, mut atoms, mut skipped) = (0u64, 0u64, 0u64);
    while !stop_requested() {
        let Some(frame) = capture.next_frame()? else {
            break;
        };
        action_runner.reap_children();
        frames += 1;
        let frame_sha256 = frame.sha256_hex();
        let frame_id = format!("{}:f-{:06}", config.camera_id, frame.seq);

        let run_hands = (frames - 1) % hands_stride == 0;
        if run_hands {
            if let Some(detector) = hand_detector.as_mut() {
                match detector.update(&frame) {
                    Ok(hand_gestures) => {
                        if detector.last_frame_had_hand() {
                            last_hand_seen_frame = Some(frames);
                        }
                        for gesture in hand_gestures {
                            let payload = VisionPayload {
                                camera_id: config.camera_id.clone(),
                                frame_id: frame_id.clone(),
                                frame_sha256: frame_sha256.clone(),
                                track_id: 0,
                                event: gesture.event.to_string(),
                                label: gesture.label.to_string(),
                                bbox: gesture.bbox,
                                raw_score: gesture.confidence,
                                detector_model: HANDS_MODEL_ID.to_string(),
                            };
                            process_vision(
                                payload,
                                frame.capture_ts,
                                gesture.confidence,
                                &source_id,
                                &key,
                                config.min_confidence,
                                &config.thresholds,
                                &mut chain,
                                hub.as_ref(),
                                &mut action_runner,
                                config.emit_stdout,
                                &mut atoms,
                                &mut skipped,
                            )?;
                        }
                    }
                    Err(error) => {
                        eprintln!("jfp-sensor: hand inference error: {error}");
                    }
                }
            }
        }

        let hand_active = last_hand_seen_frame
            .is_some_and(|seen| frames.saturating_sub(seen) <= hand_wave_suppress_frames);

        if let Some(detector) = wave_detector.as_mut() {
            if let Some(wave) = detector.update(&frame) {
                // Suppress motion-diff `wave` while MediaPipe hands is actively
                // tracking a hand so horizontal swipes never collide with `wave`;
                // `cover_lens` always stays active.
                if !(wave.label == "wave" && hand_active) {
                    let payload = VisionPayload {
                        camera_id: config.camera_id.clone(),
                        frame_id: frame_id.clone(),
                        frame_sha256: frame_sha256.clone(),
                        track_id: 0,
                        event: wave.event.to_string(),
                        label: wave.label.to_string(),
                        bbox: wave.bbox,
                        raw_score: wave.confidence,
                        detector_model: GESTURE_MODEL_ID.to_string(),
                    };
                    process_vision(
                        payload,
                        frame.capture_ts,
                        wave.confidence,
                        &source_id,
                        &key,
                        config.min_confidence,
                        &config.thresholds,
                        &mut chain,
                        hub.as_ref(),
                        &mut action_runner,
                        config.emit_stdout,
                        &mut atoms,
                        &mut skipped,
                    )?;
                }
            }
        }

        let run_detection =
            !(config.gestures || config.hands) || (frames - 1) % detection_stride == 0;
        if run_detection {
            let raw_detections = detector.detect(&frame)?;
            let raw_count = raw_detections.len();
            let detections: Vec<_> = raw_detections
                .into_iter()
                .filter(|det| {
                    let threshold = config
                        .thresholds
                        .get(&det.label)
                        .copied()
                        .unwrap_or(config.min_confidence);
                    det.score.is_finite() && det.score >= threshold
                })
                .collect();
            skipped += (raw_count - detections.len()) as u64;
            let tracked = tracker.update_at(detections, frame.capture_ts);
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
                process_vision(
                    payload,
                    frame.capture_ts,
                    tracked_detection.detection.score,
                    &source_id,
                    &key,
                    config.min_confidence,
                    &config.thresholds,
                    &mut chain,
                    hub.as_ref(),
                    &mut action_runner,
                    config.emit_stdout,
                    &mut atoms,
                    &mut skipped,
                )?;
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
