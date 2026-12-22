// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Local Unix-socket hub for agents: `latest` (recent atoms) and `watch`
//! (streaming new atoms). The socket is created with mode 0600 on Unix.

use crate::{signing::verify_atom_signature_with_key, Atom, AtomPayload};
use chrono::Duration;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};

const MAX_CONNECTIONS: usize = 64;
const MAX_REQUEST_BYTES: usize = 64 * 1024;
const WATCH_CHANNEL_CAPACITY: usize = 256;
const CLIENT_IO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Filter {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub camera: Option<String>,
    #[serde(default)]
    pub min_confidence: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct Request {
    op: String,
    #[serde(default)]
    seconds: Option<f64>,
    #[serde(flatten)]
    filter: Filter,
}

struct Subscription {
    id: u64,
    filter: Filter,
    tx: SyncSender<String>,
}

struct ConnectionGuard {
    active: Arc<AtomicUsize>,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}

struct HubState {
    atoms: VecDeque<Atom>,
    capacity: usize,
    next_subscription: u64,
    subscriptions: Vec<Subscription>,
    key_id: Option<String>,
    proof_log: Option<String>,
    detector: Option<String>,
    camera_id: Option<String>,
    actions_enabled: bool,
    actions_count: usize,
    hands_enabled: bool,
}

#[derive(Clone, Debug, Default)]
pub struct HubInfo {
    pub key_id: Option<String>,
    pub proof_log: Option<PathBuf>,
    pub detector: Option<String>,
    pub camera_id: Option<String>,
    pub actions_enabled: bool,
    pub actions_count: usize,
    pub hands_enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SensorStatus {
    pub key_id: Option<String>,
    pub proof_log: Option<String>,
    pub buffered_atoms: usize,
    pub detector: Option<String>,
    pub camera_id: Option<String>,
    pub actions_enabled: bool,
    pub actions_count: usize,
    pub hands_enabled: bool,
}

pub struct AgentHub {
    state: Arc<Mutex<HubState>>,
    socket_path: PathBuf,
}

impl AgentHub {
    pub fn start(socket_path: impl AsRef<Path>) -> Result<Self, String> {
        Self::start_with_metadata(socket_path, HubInfo::default())
    }

    pub fn start_with_info(
        socket_path: impl AsRef<Path>,
        key_id: Option<String>,
        proof_log: Option<PathBuf>,
    ) -> Result<Self, String> {
        Self::start_with_metadata(
            socket_path,
            HubInfo {
                key_id,
                proof_log,
                detector: None,
                camera_id: None,
                actions_enabled: false,
                actions_count: 0,
                hands_enabled: false,
            },
        )
    }

    pub fn start_with_metadata(
        socket_path: impl AsRef<Path>,
        info: HubInfo,
    ) -> Result<Self, String> {
        let socket_path = socket_path.as_ref().to_path_buf();
        if socket_path.exists() {
            std::fs::remove_file(&socket_path).map_err(|error| {
                format!(
                    "cannot remove stale socket {}: {error}",
                    socket_path.display()
                )
            })?;
        }
        let listener = UnixListener::bind(&socket_path).map_err(|error| {
            format!(
                "cannot bind agent socket {}: {error}",
                socket_path.display()
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600));
        }

        let state = Arc::new(Mutex::new(HubState {
            atoms: VecDeque::new(),
            capacity: 500,
            next_subscription: 1,
            subscriptions: Vec::new(),
            key_id: info.key_id,
            proof_log: info.proof_log.map(|path| path.display().to_string()),
            detector: info.detector,
            camera_id: info.camera_id,
            actions_enabled: info.actions_enabled,
            actions_count: info.actions_count,
            hands_enabled: info.hands_enabled,
        }));
        let listener_state = Arc::clone(&state);
        let active_connections = Arc::new(AtomicUsize::new(0));
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                match connection {
                    Ok(mut stream) => {
                        let current = active_connections.fetch_add(1, Ordering::AcqRel);
                        if current >= MAX_CONNECTIONS {
                            active_connections.fetch_sub(1, Ordering::AcqRel);
                            let _ = writeln!(
                                stream,
                                "{{\"ok\":false,\"error\":\"too many concurrent connections\"}}"
                            );
                            let _ = stream.flush();
                            continue;
                        }
                        let guard = ConnectionGuard {
                            active: Arc::clone(&active_connections),
                        };
                        let connection_state = Arc::clone(&listener_state);
                        std::thread::spawn(move || {
                            let _guard = guard;
                            if let Err(error) = handle_connection(stream, connection_state) {
                                eprintln!("jfp-sensor socket: {error}");
                            }
                        });
                    }
                    Err(error) => eprintln!("jfp-sensor socket accept: {error}"),
                }
            }
        });

        Ok(Self { state, socket_path })
    }

    pub fn publish(&self, atom: &Atom) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.atoms.len() >= state.capacity {
            state.atoms.pop_front();
        }
        state.atoms.push_back(atom.clone());

        let subscriptions = std::mem::take(&mut state.subscriptions);
        let mut kept = Vec::with_capacity(subscriptions.len());
        for subscription in subscriptions {
            if !matches(atom, &subscription.filter) {
                kept.push(subscription);
                continue;
            }
            let Ok(atom_json) = serde_json::to_string(atom) else {
                continue;
            };
            let line = format!("{{\"event\":\"atom\",\"atom\":{atom_json}}}");
            if subscription.tx.try_send(line).is_ok() {
                kept.push(subscription);
            }
        }
        state.subscriptions = kept;
    }
}

impl Drop for AgentHub {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

fn handle_connection(stream: UnixStream, state: Arc<Mutex<HubState>>) -> Result<(), String> {
    let _ = stream.set_read_timeout(Some(CLIENT_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CLIENT_IO_TIMEOUT));
    let mut writer = stream
        .try_clone()
        .map_err(|error| format!("cannot clone socket: {error}"))?;
    let mut reader = BufReader::new(stream.take((MAX_REQUEST_BYTES + 1) as u64));
    let mut line = String::new();
    let bytes_read = reader
        .read_line(&mut line)
        .map_err(|error| format!("cannot read request: {error}"))?;
    if bytes_read > MAX_REQUEST_BYTES {
        let response = serde_json::json!({ "ok": false, "error": "request too large" }).to_string();
        let _ = writeln!(writer, "{response}");
        let _ = writer.flush();
        return Err("request exceeded size limit".to_string());
    }
    if line.trim().is_empty() {
        return Ok(());
    }
    let request: Request =
        serde_json::from_str(line.trim()).map_err(|error| format!("bad request JSON: {error}"))?;

    match request.op.as_str() {
        "status" => {
            let status = {
                let state = state.lock().map_err(|_| "hub state poisoned".to_string())?;
                let key_id = state.key_id.clone().or_else(|| {
                    state
                        .atoms
                        .back()
                        .filter(|atom| !atom.auth.key_id.is_empty())
                        .map(|atom| atom.auth.key_id.clone())
                });
                SensorStatus {
                    key_id,
                    proof_log: state.proof_log.clone(),
                    buffered_atoms: state.atoms.len(),
                    detector: state.detector.clone(),
                    camera_id: state.camera_id.clone(),
                    actions_enabled: state.actions_enabled,
                    actions_count: state.actions_count,
                    hands_enabled: state.hands_enabled,
                }
            };
            let response = serde_json::json!({
                "ok": true,
                "key_id": status.key_id,
                "proof_log": status.proof_log,
                "buffered_atoms": status.buffered_atoms,
                "detector": status.detector,
                "camera_id": status.camera_id,
                "actions_enabled": status.actions_enabled,
                "actions_count": status.actions_count,
                "hands_enabled": status.hands_enabled,
            })
            .to_string();
            writeln!(writer, "{response}").map_err(|error| format!("cannot reply: {error}"))?;
            writer
                .flush()
                .map_err(|error| format!("cannot flush: {error}"))?;
        }
        "latest" => {
            let seconds = request.seconds.unwrap_or(10.0).max(0.0);
            let cutoff = chrono::Utc::now() - Duration::milliseconds((seconds * 1000.0) as i64);
            let atoms: Vec<Atom> = {
                let state = state.lock().map_err(|_| "hub state poisoned".to_string())?;
                state
                    .atoms
                    .iter()
                    .filter(|atom| atom.timestamp >= cutoff && matches(atom, &request.filter))
                    .cloned()
                    .collect()
            };
            let response = serde_json::json!({ "ok": true, "atoms": atoms }).to_string();
            writeln!(writer, "{response}").map_err(|error| format!("cannot reply: {error}"))?;
            writer
                .flush()
                .map_err(|error| format!("cannot flush: {error}"))?;
        }
        "watch" => {
            let (tx, rx) = sync_channel::<String>(WATCH_CHANNEL_CAPACITY);
            let subscription_id = {
                let mut state = state.lock().map_err(|_| "hub state poisoned".to_string())?;
                let id = state.next_subscription;
                state.next_subscription += 1;
                state.subscriptions.push(Subscription {
                    id,
                    filter: request.filter.clone(),
                    tx,
                });
                id
            };
            loop {
                match rx.recv_timeout(std::time::Duration::from_millis(500)) {
                    Ok(line) => {
                        if writeln!(writer, "{line}")
                            .and_then(|_| writer.flush())
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            if let Ok(mut state) = state.lock() {
                state
                    .subscriptions
                    .retain(|subscription| subscription.id != subscription_id);
            }
        }
        other => {
            let response =
                serde_json::json!({ "ok": false, "error": format!("unknown op: {other}") })
                    .to_string();
            let _ = writeln!(writer, "{response}");
            let _ = writer.flush();
        }
    }
    Ok(())
}

fn matches(atom: &Atom, filter: &Filter) -> bool {
    if let Some(label) = &filter.label {
        if atom.payload.label() != label {
            return false;
        }
    }
    if let Some(camera) = &filter.camera {
        match &atom.payload {
            AtomPayload::Vision(payload) if &payload.camera_id == camera => {}
            _ => return false,
        }
    }
    if let Some(minimum) = filter.min_confidence {
        if atom.metadata.confidence < minimum {
            return false;
        }
    }
    true
}

fn request_json(op: &str, seconds: Option<f64>, filter: &Filter) -> String {
    let mut request = serde_json::Map::new();
    request.insert("op".to_string(), serde_json::Value::String(op.to_string()));
    if let Some(seconds) = seconds {
        request.insert("seconds".to_string(), serde_json::json!(seconds));
    }
    if let Some(label) = &filter.label {
        request.insert("label".to_string(), serde_json::json!(label));
    }
    if let Some(camera) = &filter.camera {
        request.insert("camera".to_string(), serde_json::json!(camera));
    }
    if let Some(minimum) = filter.min_confidence {
        request.insert("min_confidence".to_string(), serde_json::json!(minimum));
    }
    serde_json::Value::Object(request).to_string()
}

pub fn query_status(socket: &Path) -> Result<SensorStatus, String> {
    let mut stream = UnixStream::connect(socket).map_err(|error| {
        format!(
            "cannot connect to sensor socket {}: {error} (is `jfp-sensor run` running?)",
            socket.display()
        )
    })?;
    let _ = stream.set_read_timeout(Some(CLIENT_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CLIENT_IO_TIMEOUT));
    writeln!(stream, "{{\"op\":\"status\"}}")
        .map_err(|error| format!("cannot send status request: {error}"))?;
    stream
        .flush()
        .map_err(|error| format!("cannot flush status request: {error}"))?;

    let mut reader = BufReader::new(stream);
    let mut response = String::new();
    reader
        .read_line(&mut response)
        .map_err(|error| format!("cannot read status response: {error}"))?;
    let value: serde_json::Value = serde_json::from_str(response.trim())
        .map_err(|error| format!("bad status response JSON: {error}"))?;
    if value.get("ok") != Some(&serde_json::Value::Bool(true)) {
        return Err(value
            .get("error")
            .and_then(|error| error.as_str())
            .unwrap_or("sensor returned an error")
            .to_string());
    }
    let key_id = value
        .get("key_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let proof_log = value
        .get("proof_log")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let buffered_atoms = value
        .get("buffered_atoms")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let detector = value
        .get("detector")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let camera_id = value
        .get("camera_id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let actions_enabled = value
        .get("actions_enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let actions_count = value
        .get("actions_count")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as usize;
    let hands_enabled = value
        .get("hands_enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Ok(SensorStatus {
        key_id,
        proof_log,
        buffered_atoms,
        detector,
        camera_id,
        actions_enabled,
        actions_count,
        hands_enabled,
    })
}

pub fn query_latest(
    socket: &Path,
    seconds: Option<f64>,
    filter: &Filter,
) -> Result<Vec<Atom>, String> {
    query_latest_with_key(socket, seconds, filter, None)
}

pub fn query_latest_with_key(
    socket: &Path,
    seconds: Option<f64>,
    filter: &Filter,
    expected_key_id: Option<&str>,
) -> Result<Vec<Atom>, String> {
    let mut stream = UnixStream::connect(socket).map_err(|error| {
        format!(
            "cannot connect to sensor socket {}: {error} (is `jfp-sensor run` running?)",
            socket.display()
        )
    })?;
    writeln!(stream, "{}", request_json("latest", seconds, filter))
        .map_err(|error| format!("cannot send request: {error}"))?;
    stream
        .flush()
        .map_err(|error| format!("cannot flush request: {error}"))?;

    let mut reader = BufReader::new(stream);
    let mut response = String::new();
    reader
        .read_line(&mut response)
        .map_err(|error| format!("cannot read response: {error}"))?;
    let value: serde_json::Value = serde_json::from_str(response.trim())
        .map_err(|error| format!("bad response JSON: {error}"))?;
    if value.get("ok") != Some(&serde_json::Value::Bool(true)) {
        return Err(value
            .get("error")
            .and_then(|error| error.as_str())
            .unwrap_or("sensor returned an error")
            .to_string());
    }
    let atoms: Vec<Atom> = serde_json::from_value(
        value
            .get("atoms")
            .cloned()
            .unwrap_or_else(|| serde_json::Value::Array(Vec::new())),
    )
    .map_err(|error| format!("bad atoms JSON: {error}"))?;
    let mut verified = Vec::with_capacity(atoms.len());
    let mut rejected = 0usize;
    for atom in atoms {
        match verify_atom_signature_with_key(&atom, expected_key_id) {
            Ok(()) => verified.push(atom),
            Err(error) => {
                rejected += 1;
                eprintln!("jfp-sensor: rejected atom {}: {error}", atom.atom_id);
            }
        }
    }
    if rejected > 0 {
        return Err(format!(
            "{rejected} atom(s) failed signature verification; no unverified atoms returned"
        ));
    }
    Ok(verified)
}

pub fn watch_atoms<F>(socket: &Path, filter: &Filter, on_atom: F) -> Result<(), String>
where
    F: FnMut(&Atom),
{
    watch_atoms_with_key(socket, filter, None, on_atom)
}

pub fn watch_atoms_with_key<F>(
    socket: &Path,
    filter: &Filter,
    expected_key_id: Option<&str>,
    mut on_atom: F,
) -> Result<(), String>
where
    F: FnMut(&Atom),
{
    let mut stream = UnixStream::connect(socket).map_err(|error| {
        format!(
            "cannot connect to sensor socket {}: {error} (is `jfp-sensor run` running?)",
            socket.display()
        )
    })?;
    writeln!(stream, "{}", request_json("watch", None, filter))
        .map_err(|error| format!("cannot send request: {error}"))?;
    stream
        .flush()
        .map_err(|error| format!("cannot flush request: {error}"))?;

    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let line = line.map_err(|error| format!("socket read error: {error}"))?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let Some(atom_value) = value.get("atom") else {
            continue;
        };
        let Ok(atom) = serde_json::from_value::<Atom>(atom_value.clone()) else {
            continue;
        };
        match verify_atom_signature_with_key(&atom, expected_key_id) {
            Ok(()) => on_atom(&atom),
            Err(error) => eprintln!("jfp-sensor: rejected atom with invalid signature: {error}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signing::SensorKey;
    use crate::{AtomAuth, AtomMetadata, SpatialPayload};
    use chrono::Utc;

    fn sample_atom(key: Option<&SensorKey>) -> Atom {
        let mut atom = Atom::new(
            Utc::now(),
            SpatialPayload {
                pos: [0.0, 0.0, 0.0],
                vector: [0.0, 0.0, 1.0],
                label: "person".into(),
            },
            AtomMetadata {
                confidence: 0.9,
                source_id: "camera:test".into(),
                noise: 0.0,
            },
            AtomAuth {
                signature: String::new(),
                key_id: String::new(),
            },
        )
        .expect("atom");
        if let Some(key) = key {
            key.sign_atom(&mut atom).expect("sign");
        }
        atom
    }

    #[test]
    fn query_latest_verifies_signatures_and_rejects_unsigned() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("sensor.sock");
        let hub = AgentHub::start(&socket).expect("hub");
        let key = SensorKey::load_or_create(dir.path().join("sensor.key")).expect("key");

        hub.publish(&sample_atom(Some(&key)));
        let atoms = query_latest_with_key(
            &socket,
            Some(10.0),
            &Filter::default(),
            Some(&key.public_key_hex()),
        )
        .expect("signed atoms with pinned key");
        assert_eq!(atoms.len(), 1);

        let wrong_key_err = query_latest_with_key(
            &socket,
            Some(10.0),
            &Filter::default(),
            Some(&"cc".repeat(32)),
        )
        .unwrap_err();
        assert!(
            wrong_key_err.contains("failed signature verification"),
            "unexpected error: {wrong_key_err}"
        );

        hub.publish(&sample_atom(None));
        let err = query_latest(&socket, Some(10.0), &Filter::default()).unwrap_err();
        assert!(
            err.contains("failed signature verification"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn oversized_request_is_rejected_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("sensor.sock");
        let _hub = AgentHub::start(&socket).expect("hub");

        let mut stream = UnixStream::connect(&socket).expect("connect");
        let payload = "a".repeat(MAX_REQUEST_BYTES + 128);
        writeln!(stream, "{payload}").expect("write");
        stream.flush().expect("flush");

        let mut response = String::new();
        BufReader::new(stream)
            .read_line(&mut response)
            .expect("read response");
        assert!(
            response.contains("request too large"),
            "unexpected response: {response}"
        );
    }

    #[test]
    fn status_op_reports_active_key_id_and_proof_log() {
        let dir = tempfile::tempdir().expect("tempdir");
        let socket = dir.path().join("sensor.sock");
        let proof = dir.path().join("proof.jsonl");
        let key = SensorKey::load_or_create(dir.path().join("sensor.key")).expect("key");
        let hub = AgentHub::start_with_metadata(
            &socket,
            HubInfo {
                key_id: Some(key.public_key_hex()),
                proof_log: Some(proof.clone()),
                detector: Some("yolov8n@sha256:test".to_string()),
                camera_id: Some("cam-01".to_string()),
                actions_enabled: true,
                actions_count: 2,
                hands_enabled: true,
            },
        )
        .expect("hub");

        let status = query_status(&socket).expect("status");
        assert_eq!(
            status.key_id.as_deref(),
            Some(key.public_key_hex().as_str())
        );
        assert_eq!(
            status.proof_log.as_deref(),
            Some(proof.to_string_lossy().as_ref())
        );
        assert_eq!(status.detector.as_deref(), Some("yolov8n@sha256:test"));
        assert_eq!(status.camera_id.as_deref(), Some("cam-01"));
        assert!(status.actions_enabled);
        assert_eq!(status.actions_count, 2);
        assert!(status.hands_enabled);
        assert_eq!(status.buffered_atoms, 0);

        hub.publish(&sample_atom(Some(&key)));
        let status = query_status(&socket).expect("status after publish");
        assert_eq!(status.buffered_atoms, 1);
    }
}
