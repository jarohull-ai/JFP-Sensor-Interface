// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! JFP Sensor Interface primitives.
//!
//! The crate uses the existing JFP text-frame contract and the existing
//! JFP-Paradox `ProofLogger`. `atom_id` is the SHA-256 of the canonical
//! unsigned atom fields (timestamp, payload, metadata); `auth.signature` is an
//! Ed25519 signature over those same bytes, with the public key hex carried in
//! `auth.key_id` (see [`signing`]).

pub mod actions;
pub mod capture;
pub mod client;
pub mod config;
pub mod daemon;
pub mod detector;
pub mod gesture;
pub mod hands;
pub mod mcp;
pub mod pipeline;
pub mod setup;
pub mod signing;
pub mod tracker;
pub mod verify;

use chrono::{DateTime, Utc};
use hashbrown::HashMap;
use jfp_contract::JfpMessage;
use jfp_paradox_core::ProofLogger;
use rustc_hash::FxHasher;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::hash::BuildHasherDefault;
use std::path::{Path, PathBuf};

pub type SourceCounters = HashMap<String, u64, BuildHasherDefault<FxHasher>>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SpatialPayload {
    pub pos: [f32; 3],
    pub vector: [f32; 3],
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SonicPayload {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub window_size: u32,
    pub hop_size: u32,
    pub dominant_frequency_hz: f32,
    pub rms: f32,
    pub spectral_centroid_hz: f32,
    pub event_label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct VisionPayload {
    pub camera_id: String,
    pub frame_id: String,
    pub frame_sha256: String,
    pub track_id: u64,
    pub event: String,
    pub label: String,
    pub bbox: [f32; 4],
    pub raw_score: f32,
    pub detector_model: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", content = "data")]
pub enum AtomPayload {
    Spatial(SpatialPayload),
    Sonic(SonicPayload),
    Vision(VisionPayload),
}

impl AtomPayload {
    pub fn label(&self) -> &str {
        match self {
            Self::Spatial(payload) => &payload.label,
            Self::Sonic(payload) => &payload.event_label,
            Self::Vision(payload) => &payload.label,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AtomMetadata {
    pub confidence: f32,
    pub source_id: String,
    pub noise: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AtomAuth {
    pub signature: String,
    #[serde(default)]
    pub key_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Atom {
    pub atom_id: String,
    pub timestamp: DateTime<Utc>,
    pub payload: AtomPayload,
    pub metadata: AtomMetadata,
    pub auth: AtomAuth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidationError {
    ConfidenceTooLow { actual: u32, minimum: u32 },
    MissingSignature,
    InvalidSignatureEncoding,
    InvalidSignature(String),
    EmptySourceId,
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ConfidenceTooLow { actual, minimum } => {
                write!(
                    f,
                    "confidence {actual}/1000 is below JFP-Box minimum {minimum}/1000"
                )
            }
            Self::MissingSignature => write!(f, "auth.signature is empty"),
            Self::InvalidSignatureEncoding => write!(f, "auth.signature is not valid hex"),
            Self::InvalidSignature(reason) => {
                write!(f, "signature verification failed: {reason}")
            }
            Self::EmptySourceId => write!(f, "metadata.source_id is empty"),
        }
    }
}

impl std::error::Error for ValidationError {}

impl Atom {
    pub fn new(
        timestamp: DateTime<Utc>,
        payload: SpatialPayload,
        metadata: AtomMetadata,
        auth: AtomAuth,
    ) -> Result<Self, serde_json::Error> {
        Self::from_payload(timestamp, AtomPayload::Spatial(payload), metadata, auth)
    }

    pub fn from_payload(
        timestamp: DateTime<Utc>,
        payload: AtomPayload,
        metadata: AtomMetadata,
        auth: AtomAuth,
    ) -> Result<Self, serde_json::Error> {
        let unsigned = (&timestamp, &payload, &metadata);
        let canonical = serde_json::to_vec(&unsigned)?;
        let atom_id = hex::encode(Sha256::digest(canonical));
        Ok(Self {
            atom_id,
            timestamp,
            payload,
            metadata,
            auth,
        })
    }

    pub fn validate(&self, minimum_confidence: f32) -> Result<(), ValidationError> {
        let minimum = (minimum_confidence.clamp(0.0, 1.0) * 1000.0).round() as u32;
        if !self.metadata.confidence.is_finite() {
            return Err(ValidationError::ConfidenceTooLow { actual: 0, minimum });
        }
        let actual = (self.metadata.confidence.clamp(0.0, 1.0) * 1000.0).round() as u32;
        if actual < minimum {
            return Err(ValidationError::ConfidenceTooLow { actual, minimum });
        }
        if self.metadata.source_id.trim().is_empty() {
            return Err(ValidationError::EmptySourceId);
        }
        if self.auth.signature.trim().is_empty() {
            return Err(ValidationError::MissingSignature);
        }
        if hex::decode(self.auth.signature.trim()).is_err() {
            return Err(ValidationError::InvalidSignatureEncoding);
        }
        crate::signing::verify_atom_signature(self).map_err(ValidationError::InvalidSignature)?;
        Ok(())
    }

    pub fn canonical_unsigned_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(&(&self.timestamp, &self.payload, &self.metadata))
    }

    pub fn to_jfp_frame(&self) -> Result<String, serde_json::Error> {
        let body = serde_json::to_string(self)?;
        Ok(JfpMessage::reply("ATOM", body).to_jfp_string())
    }
}

pub struct JfpBox {
    pub minimum_confidence: f32,
}

impl Default for JfpBox {
    fn default() -> Self {
        Self {
            minimum_confidence: 0.7,
        }
    }
}

impl JfpBox {
    pub fn accept(&self, atom: Atom) -> Result<Atom, ValidationError> {
        atom.validate(self.minimum_confidence)?;
        Ok(atom)
    }
}

#[derive(Debug)]
pub enum BridgeError {
    Detector(String),
    AtomSerialization(serde_json::Error),
    Validation(ValidationError),
    Proof(String),
}

impl std::fmt::Display for BridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Detector(message) => write!(f, "detector error: {message}"),
            Self::AtomSerialization(error) => write!(f, "atom serialization error: {error}"),
            Self::Validation(error) => write!(f, "atom validation error: {error}"),
            Self::Proof(error) => write!(f, "proof-chain error: {error}"),
        }
    }
}

impl std::error::Error for BridgeError {}

#[derive(Clone, Debug)]
pub struct DetectorOutput {
    pub timestamp: DateTime<Utc>,
    pub payload: AtomPayload,
    pub confidence: f32,
    pub source_id: String,
    pub noise: f32,
    pub signature_hex: String,
    pub key_id: String,
}

pub trait Detector {
    fn detector_id(&self) -> &str;
    fn next_output(&mut self) -> Result<Option<DetectorOutput>, String>;
}

pub struct UniversalBridge<D> {
    detector: D,
    gate: JfpBox,
    proof_chain: ProofChain,
}

impl<D: Detector> UniversalBridge<D> {
    pub fn new(detector: D, gate: JfpBox, proof_chain: ProofChain) -> Self {
        Self {
            detector,
            gate,
            proof_chain,
        }
    }

    pub fn detector_id(&self) -> &str {
        self.detector.detector_id()
    }

    pub fn next_atom(&mut self) -> Result<Option<Atom>, BridgeError> {
        let Some(output) = self.detector.next_output().map_err(BridgeError::Detector)? else {
            return Ok(None);
        };
        let atom = Atom::from_payload(
            output.timestamp,
            output.payload,
            AtomMetadata {
                confidence: output.confidence,
                source_id: output.source_id,
                noise: output.noise,
            },
            AtomAuth {
                signature: output.signature_hex,
                key_id: output.key_id,
            },
        )
        .map_err(BridgeError::AtomSerialization)?;
        let atom = self.gate.accept(atom).map_err(BridgeError::Validation)?;
        self.proof_chain
            .append_atom(&atom)
            .map_err(BridgeError::Proof)?;
        Ok(Some(atom))
    }
}

pub struct ProofChain {
    logger: ProofLogger,
    path: PathBuf,
    pub source_counters: SourceCounters,
}

impl ProofChain {
    /// Opens (or creates) the proof log and resumes the hash chain from its last
    /// entry. Fails closed if an existing non-empty proof log has a corrupted
    /// last line instead of silently restarting from `seed_hash`.
    pub fn open(path: impl AsRef<Path>, seed_hash: impl Into<String>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        let mut prev_hash = seed_hash.into();
        let mut counter = 0u64;
        if path.exists() {
            let content = std::fs::read_to_string(&path)
                .map_err(|error| format!("cannot read proof log {}: {error}", path.display()))?;
            if let Some(last) = content.lines().rev().find(|line| !line.trim().is_empty()) {
                let entry: serde_json::Value = serde_json::from_str(last).map_err(|error| {
                    format!(
                        "proof log {} has a corrupted last entry: {error}",
                        path.display()
                    )
                })?;
                let hash = entry
                    .get("entry_hash")
                    .and_then(|value| value.as_str())
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        format!(
                            "proof log {} last entry is missing entry_hash",
                            path.display()
                        )
                    })?;
                let last_counter = entry
                    .get("counter")
                    .and_then(|value| value.as_u64())
                    .ok_or_else(|| {
                        format!("proof log {} last entry is missing counter", path.display())
                    })?;
                prev_hash = hash.to_owned();
                counter = last_counter
                    .checked_add(1)
                    .ok_or_else(|| "proof log counter overflow".to_string())?;
            }
        }
        let mut logger = ProofLogger::new(path.clone(), prev_hash);
        logger.counter = counter;
        Ok(Self {
            logger,
            path,
            source_counters: SourceCounters::default(),
        })
    }

    /// Opens (or creates) the proof log and resumes the hash chain from its last
    /// entry, so restarting the process continues the chain instead of starting
    /// a second one from the seed hash.
    pub fn new(path: impl AsRef<Path>, seed_hash: impl Into<String>) -> Self {
        let path = path.as_ref().to_path_buf();
        let seed_hash = seed_hash.into();
        Self::open(&path, seed_hash.clone()).unwrap_or_else(|_| Self {
            logger: ProofLogger::new(path.clone(), seed_hash),
            path,
            source_counters: SourceCounters::default(),
        })
    }

    pub fn append_atom(&mut self, atom: &Atom) -> Result<serde_json::Value, String> {
        ensure_private_proof_log(&self.path)?;
        let count = self
            .source_counters
            .entry(atom.metadata.source_id.clone())
            .or_default();
        *count += 1;
        let entry = self.logger.append(serde_json::json!({
            "event": "jfp_sensor_atom",
            "atom_id": atom.atom_id,
            "timestamp": atom.timestamp.to_rfc3339(),
            "source_id": atom.metadata.source_id,
            "confidence": atom.metadata.confidence,
            "source_count": *count,
            "atom": atom,
        }))?;
        std::fs::File::open(&self.path)
            .and_then(|file| file.sync_all())
            .map_err(|error| format!("cannot sync proof log: {error}"))?;
        Ok(entry)
    }
}

fn ensure_private_proof_log(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "cannot create proof log directory {}: {error}",
                    parent.display()
                )
            })?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        match std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)
        {
            Ok(file) => {
                file.set_permissions(std::fs::Permissions::from_mode(0o600))
                    .map_err(|error| {
                        format!(
                            "cannot set 0600 permissions on proof log {}: {error}",
                            path.display()
                        )
                    })?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(format!(
                    "cannot create proof log {}: {error}",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::fs;

    struct DummyDetector {
        outputs: VecDeque<DetectorOutput>,
    }

    impl Detector for DummyDetector {
        fn detector_id(&self) -> &str {
            "dummy-camera"
        }

        fn next_output(&mut self) -> Result<Option<DetectorOutput>, String> {
            Ok(self.outputs.pop_front())
        }
    }

    fn camera_atom(confidence: f32) -> Atom {
        let key = signing::SensorKey::generate_ephemeral();
        let mut atom = Atom::new(
            Utc::now(),
            SpatialPayload {
                pos: [1.0, 2.0, 3.0],
                vector: [0.1, 0.2, 0.3],
                label: "camera-dummy-001".into(),
            },
            AtomMetadata {
                confidence,
                source_id: "camera:dummy".into(),
                noise: 0.02,
            },
            AtomAuth {
                signature: String::new(),
                key_id: String::new(),
            },
        )
        .expect("dummy atom serializes");
        key.sign_atom(&mut atom).expect("sign dummy atom");
        atom
    }

    #[test]
    fn jfp_box_rejects_low_confidence() {
        let result = JfpBox::default().accept(camera_atom(0.699));
        assert!(matches!(
            result,
            Err(ValidationError::ConfidenceTooLow { .. })
        ));
    }

    #[test]
    fn rejects_non_hex_signature() {
        let mut atom = camera_atom(0.8);
        atom.auth.signature = "not-hex".into();
        assert_eq!(
            JfpBox::default().accept(atom),
            Err(ValidationError::InvalidSignatureEncoding)
        );
    }

    #[test]
    fn dummy_camera_atom_round_trips_through_jfp_header() {
        let atom = JfpBox::default().accept(camera_atom(0.91)).unwrap();
        let frame = atom.to_jfp_frame().unwrap();
        let message = JfpMessage::parse(&frame).expect("JFP frame parses");
        assert_eq!(message.status, "ATOM");
        assert!(message.body.contains("camera:dummy"));
    }

    #[test]
    fn universal_bridge_gates_and_proves_external_output() {
        let dir = tempfile::tempdir().unwrap();
        let key = signing::SensorKey::generate_ephemeral();
        let timestamp = Utc::now();
        let payload = AtomPayload::Sonic(SonicPayload {
            sample_rate_hz: 16_000,
            channels: 1,
            window_size: 1024,
            hop_size: 256,
            dominant_frequency_hz: 440.0,
            rms: 0.4,
            spectral_centroid_hz: 520.0,
            event_label: "tone".into(),
        });
        let mut signed = Atom::from_payload(
            timestamp,
            payload.clone(),
            AtomMetadata {
                confidence: 0.91,
                source_id: "sound:dummy".into(),
                noise: 0.03,
            },
            AtomAuth {
                signature: String::new(),
                key_id: String::new(),
            },
        )
        .unwrap();
        key.sign_atom(&mut signed).unwrap();

        let detector = DummyDetector {
            outputs: VecDeque::from([DetectorOutput {
                timestamp,
                payload,
                confidence: 0.91,
                source_id: "sound:dummy".into(),
                noise: 0.03,
                signature_hex: signed.auth.signature,
                key_id: signed.auth.key_id,
            }]),
        };
        let mut bridge = UniversalBridge::new(
            detector,
            JfpBox::default(),
            ProofChain::new(dir.path().join("proof.jsonl"), "0".repeat(64)),
        );
        let atom = bridge.next_atom().unwrap().unwrap();
        assert!(matches!(atom.payload, AtomPayload::Sonic(_)));
        assert_eq!(bridge.next_atom().unwrap(), None);
    }

    #[test]
    fn jfp_box_rejects_forged_hex_signature() {
        let mut atom = camera_atom(0.9);
        atom.auth.signature = "11".repeat(64);
        assert!(matches!(
            JfpBox::default().accept(atom),
            Err(ValidationError::InvalidSignature(_))
        ));
    }

    #[test]
    fn universal_bridge_rejects_forged_signature_and_does_not_log() {
        let dir = tempfile::tempdir().unwrap();
        let proof_path = dir.path().join("proof.jsonl");
        let key = signing::SensorKey::generate_ephemeral();
        let detector = DummyDetector {
            outputs: VecDeque::from([DetectorOutput {
                timestamp: Utc::now(),
                payload: AtomPayload::Spatial(SpatialPayload {
                    pos: [1.0, 2.0, 3.0],
                    vector: [0.0, 0.0, 1.0],
                    label: "forged".into(),
                }),
                confidence: 0.95,
                source_id: "camera:forged".into(),
                noise: 0.0,
                signature_hex: "aa".repeat(64),
                key_id: key.public_key_hex(),
            }]),
        };
        let mut bridge = UniversalBridge::new(
            detector,
            JfpBox::default(),
            ProofChain::new(&proof_path, "0".repeat(64)),
        );
        let err = bridge.next_atom().unwrap_err();
        assert!(
            matches!(
                err,
                BridgeError::Validation(ValidationError::InvalidSignature(_))
            ),
            "unexpected error: {err}"
        );
        assert!(
            !proof_path.exists(),
            "forged atom must never be written to the proof log"
        );
    }

    #[test]
    fn accepted_atom_is_logged_to_paradox_chain() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proof.jsonl");
        let mut chain = ProofChain::new(&path, "0".repeat(64));
        let atom = JfpBox::default().accept(camera_atom(0.8)).unwrap();
        let entry = chain.append_atom(&atom).unwrap();
        assert_eq!(entry["counter"], 0);
        assert_eq!(entry["prev_hash"], "0".repeat(64));
        let lines = fs::read_to_string(path).unwrap();
        assert_eq!(lines.lines().count(), 1);
        assert!(entry["entry_hash"].as_str().unwrap().len() == 64);
    }

    #[test]
    fn atom_id_does_not_depend_on_signature() {
        let atom = camera_atom(0.8);
        let mut re_signed = atom.clone();
        re_signed.auth.signature = "11".repeat(64);
        assert_eq!(atom.atom_id, re_signed.atom_id);
        assert_eq!(
            atom.canonical_unsigned_bytes().unwrap(),
            re_signed.canonical_unsigned_bytes().unwrap()
        );
    }

    #[test]
    fn chain_resumes_when_reopened() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proof.jsonl");
        let atom = JfpBox::default().accept(camera_atom(0.8)).unwrap();

        let mut first = ProofChain::new(&path, "0".repeat(64));
        let e1 = first.append_atom(&atom).unwrap();
        drop(first);

        let mut second = ProofChain::new(&path, "0".repeat(64));
        let e2 = second.append_atom(&atom).unwrap();

        assert_eq!(e1["counter"], 0);
        assert_eq!(e2["counter"], 1);
        assert_eq!(e2["prev_hash"], e1["entry_hash"]);
        let lines = fs::read_to_string(&path).unwrap();
        assert_eq!(lines.lines().count(), 2);
    }

    #[test]
    fn proof_entry_keeps_full_atom() {
        let dir = tempfile::tempdir().unwrap();
        let mut chain = ProofChain::new(dir.path().join("proof.jsonl"), "0".repeat(64));
        let atom = JfpBox::default().accept(camera_atom(0.8)).unwrap();
        let entry = chain.append_atom(&atom).unwrap();
        let logged: Atom = serde_json::from_value(entry["atom"].clone()).unwrap();
        assert_eq!(logged, atom);
    }

    #[test]
    fn ed25519_signature_roundtrip_and_tamper_detection() {
        let dir = tempfile::tempdir().unwrap();
        let key = signing::SensorKey::load_or_create(dir.path().join("sensor.key")).unwrap();
        let mut atom = camera_atom(0.8);
        key.sign_atom(&mut atom).unwrap();
        assert!(signing::verify_atom_signature(&atom).is_ok());

        let mut tampered = atom.clone();
        tampered.metadata.confidence = 0.99;
        assert!(signing::verify_atom_signature(&tampered).is_err());
    }

    #[test]
    fn reopened_key_is_stable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sensor.key");
        let first = signing::SensorKey::load_or_create(&path).unwrap();
        let second = signing::SensorKey::load_or_create(&path).unwrap();
        assert_eq!(first.public_key_hex(), second.public_key_hex());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn verify_rejects_tampered_atom_id_and_wrong_pinned_key() {
        let dir = tempfile::tempdir().unwrap();
        let key = signing::SensorKey::load_or_create(dir.path().join("sensor.key")).unwrap();
        let mut atom = camera_atom(0.85);
        key.sign_atom(&mut atom).unwrap();

        assert!(
            signing::verify_atom_signature_with_key(&atom, Some(&key.public_key_hex())).is_ok()
        );
        assert!(signing::verify_atom_signature_with_key(&atom, Some(&"aa".repeat(32))).is_err());

        let mut tampered_id = atom.clone();
        tampered_id.atom_id = "ff".repeat(32);
        let err = signing::verify_atom_signature(&tampered_id).unwrap_err();
        assert!(err.contains("atom_id mismatch"), "unexpected error: {err}");
    }

    #[test]
    fn jfp_box_rejects_non_finite_confidence() {
        assert!(matches!(
            JfpBox::default().accept(camera_atom(f32::NAN)),
            Err(ValidationError::ConfidenceTooLow { .. })
        ));
    }

    #[test]
    fn proof_chain_open_rejects_corrupted_tail() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("proof.jsonl");
        fs::write(&path, "{\"counter\":0,\"entry_hash\":\"abc\"}\n{truncated").unwrap();
        let err = ProofChain::open(&path, "0".repeat(64)).err().unwrap();
        assert!(
            err.contains("corrupted last entry"),
            "unexpected error: {err}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn new_proof_log_has_0600_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("jfp-sensor-proof.jsonl");
        let mut chain = ProofChain::open(&path, "0".repeat(64)).unwrap();
        let atom = JfpBox::default().accept(camera_atom(0.9)).unwrap();
        chain.append_atom(&atom).unwrap();

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "expected proof log mode 0600, got {:o}", mode);
    }
}
