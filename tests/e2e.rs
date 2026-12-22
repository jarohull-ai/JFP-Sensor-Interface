// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

use jfp_sensor_interface::pipeline::{run, RunConfig};
use jfp_sensor_interface::signing::verify_atom_signature;
use jfp_sensor_interface::Atom;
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
        proof_log: proof_log.clone(),
        key_file: key_file.clone(),
        socket: None,
        realtime: false,
        loop_file: false,
        max_frames,
        quiet: true,
        emit_stdout: false,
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
