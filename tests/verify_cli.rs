// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

use chrono::Utc;
use jfp_sensor_interface::signing::SensorKey;
use jfp_sensor_interface::verify::DEFAULT_SEED_HASH;
use jfp_sensor_interface::{Atom, AtomAuth, AtomMetadata, ProofChain, SpatialPayload};
use std::fs;
use std::process::Command;

#[test]
fn cli_verify_exits_zero_on_valid_log_and_nonzero_on_tamper() {
    let dir = tempfile::tempdir().expect("tempdir");
    let log_path = dir.path().join("proof.jsonl");
    let key = SensorKey::load_or_create(dir.path().join("sensor.key")).expect("key");

    let mut chain = ProofChain::open(&log_path, DEFAULT_SEED_HASH).expect("chain");
    for label in ["person", "wave"] {
        let mut atom = Atom::new(
            Utc::now(),
            SpatialPayload {
                pos: [0.0, 0.0, 0.0],
                vector: [0.0, 0.0, 1.0],
                label: label.to_string(),
            },
            AtomMetadata {
                confidence: 0.9,
                source_id: "camera:cli-test".to_string(),
                noise: 0.0,
            },
            AtomAuth {
                signature: String::new(),
                key_id: String::new(),
            },
        )
        .expect("atom");
        key.sign_atom(&mut atom).expect("sign");
        chain.append_atom(&atom).expect("append");
    }

    let ok = Command::new(env!("CARGO_BIN_EXE_jfp-sensor"))
        .args(["verify", "--json", "--key-id", &key.public_key_hex()])
        .arg(&log_path)
        .output()
        .expect("run verify");
    assert!(
        ok.status.success(),
        "expected exit 0, stderr: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&ok.stdout).expect("valid JSON report");
    assert_eq!(parsed["entries"], 2);
    assert_eq!(parsed["last_counter"], 1);

    let tampered =
        fs::read_to_string(&log_path)
            .expect("read")
            .replacen("\"wave\"", "\"person\"", 1);
    fs::write(&log_path, tampered).expect("write");

    let fail = Command::new(env!("CARGO_BIN_EXE_jfp-sensor"))
        .arg("verify")
        .arg(&log_path)
        .output()
        .expect("run verify on tampered log");
    assert!(!fail.status.success(), "tampered log must exit non-zero");
    let stderr = String::from_utf8_lossy(&fail.stderr);
    assert!(stderr.contains("entry_hash mismatch"), "stderr: {stderr}");
}
