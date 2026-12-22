// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

use jfp_sensor_interface::pipeline::{run, RunConfig};
use jfp_sensor_interface::signing::verify_atom_signature;
use jfp_sensor_interface::Atom;
use std::collections::BTreeMap;
use std::path::Path;

#[test]
fn camera_pipeline_emits_signed_atoms_and_resumes_proof_chain() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let video = root.join("testdata/bus.mp4");
    let model = root.join("models/yolov8n.onnx");
    if !video.exists()
        || !model.exists()
        || std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_err()
    {
        eprintln!("skip: brak testdata/bus.mp4, models/yolov8n.onnx lub ffmpeg");
        return;
    }

    let directory = tempfile::tempdir().expect("tempdir");
    let proof_log = directory.path().join("proof.jsonl");
    let key_file = directory.path().join("sensor.key");
    let run_config = |max_frames: u64| RunConfig {
        source: video.to_string_lossy().into_owned(),
        camera_id: "cam-test".to_string(),
        model: Some(model.clone()),
        detector: "yolo".to_string(),
        fps: 2.0,
        width: 640,
        height: 360,
        min_confidence: 0.5,
        thresholds: BTreeMap::new(),
        heartbeat_seconds: 10,
        proof_log: proof_log.clone(),
        key_file: key_file.clone(),
        socket: None,
        realtime: false,
        loop_file: false,
        max_frames,
        quiet: true,
        emit_stdout: false,
        gestures: false,
        hands: false,
        hand_models: None,
        actions_enabled: false,
        actions: Vec::new(),
    };

    run(run_config(2)).expect("first pipeline run");
    run(run_config(1)).expect("second pipeline run resumes the chain");

    let content = std::fs::read_to_string(&proof_log).expect("proof log exists");
    let entries: Vec<serde_json::Value> = content
        .lines()
        .map(|line| serde_json::from_str(line).expect("valid log line"))
        .collect();
    assert!(
        entries.len() >= 2,
        "expected atoms from the bus video, got {}",
        entries.len()
    );

    for (index, entry) in entries.iter().enumerate() {
        assert_eq!(entry["counter"], index as u64);
        if index > 0 {
            assert_eq!(entry["prev_hash"], entries[index - 1]["entry_hash"]);
        }
        let atom: Atom = serde_json::from_value(entry["atom"].clone()).expect("logged atom parses");
        verify_atom_signature(&atom).expect("atom signature verifies");
        assert_eq!(atom.metadata.source_id, "camera:cam-test");
    }

    let labels: Vec<String> = entries
        .iter()
        .filter_map(|entry| {
            entry["atom"]["payload"]["data"]["label"]
                .as_str()
                .map(str::to_string)
        })
        .collect();
    assert!(
        labels
            .iter()
            .any(|label| label == "bus" || label == "person"),
        "expected bus or person labels, got: {labels:?}"
    );
}

#[test]
fn wave_gesture_emits_signed_atom() {
    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_err()
    {
        eprintln!("skip: brak ffmpeg");
        return;
    }

    let directory = tempfile::tempdir().expect("tempdir");
    let video = directory.path().join("wave.mp4");
    let generated = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=320x180:r=8:d=3",
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=32x60:r=8:d=3",
            "-filter_complex",
            "[0][1]overlay=x='W/2+W/4*sin(2*PI*t*2)-w/2':y='H/2-h/2'",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&video)
        .status()
        .expect("run ffmpeg");
    if !generated.success() {
        eprintln!("skip: ffmpeg nie potrafi wygenerować klipu testowego");
        return;
    }

    let proof_log = directory.path().join("proof.jsonl");
    let key_file = directory.path().join("sensor.key");
    run(RunConfig {
        source: video.to_string_lossy().into_owned(),
        camera_id: "cam-wave".to_string(),
        model: None,
        detector: "motion".to_string(),
        fps: 2.0,
        width: 320,
        height: 180,
        min_confidence: 0.5,
        thresholds: BTreeMap::new(),
        heartbeat_seconds: 10,
        proof_log: proof_log.clone(),
        key_file,
        socket: None,
        realtime: false,
        loop_file: false,
        max_frames: 0,
        quiet: true,
        emit_stdout: false,
        gestures: true,
        hands: false,
        hand_models: None,
        actions_enabled: false,
        actions: Vec::new(),
    })
    .expect("wave pipeline run");

    let content = std::fs::read_to_string(&proof_log).expect("proof log exists");
    let mut waves = Vec::new();
    for line in content.lines() {
        let entry: serde_json::Value = serde_json::from_str(line).expect("valid log line");
        let atom: Atom = serde_json::from_value(entry["atom"].clone()).expect("atom parses");
        verify_atom_signature(&atom).expect("wave atom signature verifies");
        if atom.payload.label() == "wave" {
            waves.push(atom);
        }
    }
    assert!(
        !waves.is_empty(),
        "expected at least one wave atom in the synthetic oscillating clip"
    );
    for wave in &waves {
        match &wave.payload {
            jfp_sensor_interface::AtomPayload::Vision(vision) => {
                assert_eq!(vision.event, "wave");
                assert_eq!(vision.label, "wave");
                assert_eq!(vision.detector_model, "motion-gesture@v1");
                assert!(vision.bbox[0] < vision.bbox[2] && vision.bbox[1] < vision.bbox[3]);
            }
            other => panic!("expected Vision payload, got {}", other.label()),
        }
    }
}
