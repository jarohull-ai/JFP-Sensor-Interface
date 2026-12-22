// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Offline verifier for `jfp-sensor-proof.jsonl` hash chains and atom signatures.
//!
//! Streams the proof log line by line, recomputes every SHA-256 `entry_hash`
//! from `prev_hash` and the canonical JSON entry without `entry_hash`, checks
//! strictly sequential `counter` and `prev_hash` linkage, and verifies every
//! logged atom's `atom_id` and Ed25519 signature (with optional key pinning).

use crate::signing::verify_atom_signature_with_key;
use crate::Atom;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

pub const DEFAULT_SEED_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct VerifyReport {
    pub entries: u64,
    pub first_counter: u64,
    pub last_counter: u64,
    pub tip_hash: String,
    pub key_ids: Vec<String>,
}

/// Verify an entire JSONL proof log from `seed_hash`, optionally pinning every
/// atom signature to `expected_key_id`.
pub fn verify_proof_log(
    path: impl AsRef<Path>,
    seed_hash: &str,
    expected_key_id: Option<&str>,
) -> Result<VerifyReport, String> {
    let path = path.as_ref();
    let file = File::open(path)
        .map_err(|error| format!("cannot open proof log {}: {error}", path.display()))?;
    let reader = BufReader::new(file);

    let mut expected_prev_hash = seed_hash.to_string();
    let mut expected_counter = 0u64;
    let mut entries = 0u64;
    let mut key_ids = BTreeSet::new();

    for (index, raw_line) in reader.lines().enumerate() {
        let line_no = index + 1;
        let line = raw_line.map_err(|error| {
            format!("cannot read line {line_no} of {}: {error}", path.display())
        })?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let mut value: Value = serde_json::from_str(trimmed)
            .map_err(|error| format!("line {line_no}: invalid JSON: {error}"))?;
        let object = value
            .as_object_mut()
            .ok_or_else(|| format!("line {line_no}: entry must be a JSON object"))?;

        let entry_hash = object
            .remove("entry_hash")
            .and_then(|v| match v {
                Value::String(s) if !s.is_empty() => Some(s),
                _ => None,
            })
            .ok_or_else(|| format!("line {line_no}: missing or empty entry_hash"))?;

        let counter = object
            .get("counter")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("line {line_no}: missing or invalid counter"))?;
        if counter != expected_counter {
            return Err(format!(
                "line {line_no}: counter mismatch (expected {expected_counter}, got {counter})"
            ));
        }

        let prev_hash = object
            .get("prev_hash")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("line {line_no}: missing prev_hash"))?
            .to_string();
        if prev_hash != expected_prev_hash {
            return Err(format!(
                "line {line_no}: prev_hash mismatch (expected {expected_prev_hash}, got {prev_hash})"
            ));
        }

        let canonical_str = serde_json::to_string(&value)
            .map_err(|error| format!("line {line_no}: cannot serialize entry: {error}"))?;
        let mut hasher = Sha256::new();
        hasher.update(prev_hash.as_bytes());
        hasher.update(canonical_str.as_bytes());
        let computed_hash = format!("{:x}", hasher.finalize());
        if computed_hash != entry_hash {
            return Err(format!(
                "line {line_no}: entry_hash mismatch (expected {computed_hash}, got {entry_hash})"
            ));
        }

        let atom_value = value
            .get("atom")
            .ok_or_else(|| format!("line {line_no}: missing atom payload"))?;
        let atom: Atom = serde_json::from_value(atom_value.clone())
            .map_err(|error| format!("line {line_no}: invalid atom JSON: {error}"))?;
        if let Some(outer_id) = value.get("atom_id").and_then(Value::as_str) {
            if outer_id != atom.atom_id {
                return Err(format!(
                    "line {line_no}: outer atom_id ({outer_id}) does not match atom.atom_id ({})",
                    atom.atom_id
                ));
            }
        }
        verify_atom_signature_with_key(&atom, expected_key_id)
            .map_err(|error| format!("line {line_no}: {error}"))?;

        key_ids.insert(atom.auth.key_id);
        expected_prev_hash = entry_hash;
        expected_counter = counter
            .checked_add(1)
            .ok_or_else(|| format!("line {line_no}: counter overflow"))?;
        entries += 1;
    }

    if entries == 0 {
        return Err(format!("proof log {} is empty", path.display()));
    }

    Ok(VerifyReport {
        entries,
        first_counter: 0,
        last_counter: expected_counter - 1,
        tip_hash: expected_prev_hash,
        key_ids: key_ids.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signing::SensorKey;
    use crate::{AtomAuth, AtomMetadata, ProofChain, SpatialPayload};
    use chrono::Utc;
    use std::fs;

    fn make_signed_atom(key: &SensorKey, label: &str) -> Atom {
        let mut atom = Atom::new(
            Utc::now(),
            SpatialPayload {
                pos: [1.0, 2.0, 3.0],
                vector: [0.0, 0.0, 1.0],
                label: label.to_string(),
            },
            AtomMetadata {
                confidence: 0.9,
                source_id: "camera:test".to_string(),
                noise: 0.0,
            },
            AtomAuth {
                signature: String::new(),
                key_id: String::new(),
            },
        )
        .expect("atom");
        key.sign_atom(&mut atom).expect("sign");
        atom
    }

    fn build_sample_log(dir: &Path) -> (std::path::PathBuf, SensorKey) {
        let log_path = dir.join("proof.jsonl");
        let key = SensorKey::load_or_create(dir.join("sensor.key")).expect("key");
        let mut chain = ProofChain::open(&log_path, DEFAULT_SEED_HASH).expect("chain");
        for label in ["person", "bus", "wave"] {
            let atom = make_signed_atom(&key, label);
            chain.append_atom(&atom).expect("append");
        }
        (log_path, key)
    }

    #[test]
    fn valid_proof_log_verifies_and_honors_pinned_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (log_path, key) = build_sample_log(dir.path());

        let report = verify_proof_log(&log_path, DEFAULT_SEED_HASH, Some(&key.public_key_hex()))
            .expect("valid log");
        assert_eq!(report.entries, 3);
        assert_eq!(report.first_counter, 0);
        assert_eq!(report.last_counter, 2);
        assert_eq!(report.key_ids, vec![key.public_key_hex()]);
        assert_eq!(report.tip_hash.len(), 64);

        let wrong_key =
            verify_proof_log(&log_path, DEFAULT_SEED_HASH, Some(&"aa".repeat(32))).unwrap_err();
        assert!(wrong_key.contains("key_id mismatch"), "err: {wrong_key}");
    }

    #[test]
    fn detects_edited_line_in_proof_log() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (log_path, _) = build_sample_log(dir.path());

        let content = fs::read_to_string(&log_path).expect("read");
        let tampered = content.replacen("\"bus\"", "\"car\"", 1);
        fs::write(&log_path, tampered).expect("write");

        let err = verify_proof_log(&log_path, DEFAULT_SEED_HASH, None).unwrap_err();
        assert!(err.contains("line 2"), "err: {err}");
        assert!(err.contains("entry_hash mismatch"), "err: {err}");
    }

    #[test]
    fn detects_removed_middle_line_and_broken_counter() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (log_path, _) = build_sample_log(dir.path());

        let content = fs::read_to_string(&log_path).expect("read");
        let lines: Vec<&str> = content.lines().collect();
        fs::write(&log_path, format!("{}\n{}\n", lines[0], lines[2])).expect("write");

        let err = verify_proof_log(&log_path, DEFAULT_SEED_HASH, None).unwrap_err();
        assert!(err.contains("line 2"), "err: {err}");
        assert!(err.contains("counter mismatch"), "err: {err}");
    }

    #[test]
    fn detects_forged_signature_even_with_recomputed_chain() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log_path = dir.path().join("proof.jsonl");
        let key = SensorKey::load_or_create(dir.path().join("sensor.key")).expect("key");
        let mut atom = make_signed_atom(&key, "person");
        atom.auth.signature = "00".repeat(64);

        let mut chain = ProofChain::open(&log_path, DEFAULT_SEED_HASH).expect("chain");
        chain.append_atom(&atom).expect("append");

        let err = verify_proof_log(&log_path, DEFAULT_SEED_HASH, None).unwrap_err();
        assert!(err.contains("line 1"), "err: {err}");
        assert!(err.contains("signature verification failed"), "err: {err}");
    }

    #[test]
    fn rejects_empty_proof_log() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log_path = dir.path().join("empty.jsonl");
        fs::write(&log_path, "").expect("write");

        let err = verify_proof_log(&log_path, DEFAULT_SEED_HASH, None).unwrap_err();
        assert!(err.contains("is empty"), "err: {err}");
    }

    #[test]
    fn verifies_yolo_f32_floats_without_ulp_drift() {
        use crate::{AtomPayload, VisionPayload};

        // Real YOLOv8n f32 outputs whose f64 JSON representation (e.g.
        // 0.9872716069221497) drifts by 1 ULP under serde_json::from_str
        // unless serde_json's `float_roundtrip` feature is enabled.
        let yolo_samples: &[([f32; 4], f32)] = &[
            ([0.25709552, 0.27269083, 0.8628751, 0.9853195], 0.8143058),
            ([0.25000447, 0.2711021, 0.8664721, 0.98727363], 0.8805762),
            ([0.25301903, 0.27694792, 0.86707574, 0.9872716], 0.8862113),
            ([0.2501729, 0.27839524, 0.86538374, 0.98856676], 0.89003515),
        ];

        let dir = tempfile::tempdir().expect("tempdir");
        let log_path = dir.path().join("yolo-proof.jsonl");
        let key = SensorKey::load_or_create(dir.path().join("sensor.key")).expect("key");
        let mut chain = ProofChain::open(&log_path, DEFAULT_SEED_HASH).expect("chain");

        for (index, &(bbox, score)) in yolo_samples.iter().enumerate() {
            let mut atom = Atom::from_payload(
                Utc::now(),
                AtomPayload::Vision(VisionPayload {
                    camera_id: "cam-01".to_string(),
                    frame_id: format!("cam-01:f-{:06}", index + 1),
                    frame_sha256: format!("{:064x}", index + 1),
                    track_id: 1,
                    event: if index == 0 {
                        "appear".to_string()
                    } else {
                        "track_update".to_string()
                    },
                    label: "person".to_string(),
                    bbox,
                    raw_score: score,
                    detector_model: "yolov8n@sha256:test".to_string(),
                }),
                AtomMetadata {
                    confidence: score,
                    source_id: "camera:cam-01".to_string(),
                    noise: 0.0,
                },
                AtomAuth {
                    signature: String::new(),
                    key_id: String::new(),
                },
            )
            .expect("vision atom");
            key.sign_atom(&mut atom).expect("sign");
            chain.append_atom(&atom).expect("append");
        }

        let report = verify_proof_log(&log_path, DEFAULT_SEED_HASH, Some(&key.public_key_hex()))
            .expect("YOLO f32 proof log must verify without float ULP drift");
        assert_eq!(report.entries, yolo_samples.len() as u64);
        assert_eq!(report.last_counter, (yolo_samples.len() - 1) as u64);
    }
}
