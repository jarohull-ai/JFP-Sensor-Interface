//! JFP Sensor Interface primitives.
//!
//! This crate intentionally uses the existing JFP text-frame contract and the
//! existing JFP-Paradox `ProofLogger`. It does not claim to verify a
//! cryptographic signature: the signature format/key management is not defined
//! by the discovered contracts, so `Auth` preserves the supplied value and the
//! validator requires it to be non-empty.

use chrono::{DateTime, Utc};
use hashbrown::HashMap;
use jfp_contract::JfpMessage;
use jfp_paradox_core::ProofLogger;
use rustc_hash::FxHasher;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::hash::BuildHasherDefault;
use std::path::Path;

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
#[serde(tag = "kind", content = "data")]
pub enum AtomPayload {
    Spatial(SpatialPayload),
    Sonic(SonicPayload),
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
        let unsigned = (&timestamp, &payload, &metadata, &auth);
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
        Ok(())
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
    pub source_counters: SourceCounters,
}

impl ProofChain {
    pub fn new(path: impl AsRef<Path>, seed_hash: impl Into<String>) -> Self {
        Self {
            logger: ProofLogger::new(path.as_ref().to_path_buf(), seed_hash.into()),
            source_counters: SourceCounters::default(),
        }
    }

    pub fn append_atom(&mut self, atom: &Atom) -> Result<serde_json::Value, String> {
        let count = self
            .source_counters
            .entry(atom.metadata.source_id.clone())
            .or_default();
        *count += 1;
        self.logger.append(serde_json::json!({
            "event": "jfp_sensor_atom",
            "atom_id": atom.atom_id,
            "timestamp": atom.timestamp.to_rfc3339(),
            "source_id": atom.metadata.source_id,
            "confidence": atom.metadata.confidence,
            "source_count": *count,
        }))
    }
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
        Atom::new(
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
                signature: "00".repeat(32),
            },
        )
        .expect("dummy atom serializes")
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
        let detector = DummyDetector {
            outputs: VecDeque::from([DetectorOutput {
                timestamp: Utc::now(),
                payload: AtomPayload::Sonic(SonicPayload {
                    sample_rate_hz: 16_000,
                    channels: 1,
                    window_size: 1024,
                    hop_size: 256,
                    dominant_frequency_hz: 440.0,
                    rms: 0.4,
                    spectral_centroid_hz: 520.0,
                    event_label: "tone".into(),
                }),
                confidence: 0.91,
                source_id: "sound:dummy".into(),
                noise: 0.03,
                signature_hex: "11".repeat(32),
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
}
