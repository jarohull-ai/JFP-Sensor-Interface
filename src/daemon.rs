// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Local Unix-socket hub for agents: `latest` (recent atoms) and `watch`
//! (streaming new atoms). The socket is created with mode 0600 on Unix.

use crate::{signing::verify_atom_signature, Atom, AtomPayload};
use chrono::Duration;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};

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
    tx: Sender<String>,
}

struct HubState {
    atoms: VecDeque<Atom>,
    capacity: usize,
    next_subscription: u64,
    subscriptions: Vec<Subscription>,
}

pub struct AgentHub {
    state: Arc<Mutex<HubState>>,
    socket_path: PathBuf,
}

impl AgentHub {
    pub fn start(socket_path: impl AsRef<Path>) -> Result<Self, String> {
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
        }));
        let listener_state = Arc::clone(&state);
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                match connection {
                    Ok(stream) => {
                        let connection_state = Arc::clone(&listener_state);
                        std::thread::spawn(move || {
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
            if subscription.tx.send(line).is_ok() {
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
    let mut writer = stream
        .try_clone()
        .map_err(|error| format!("cannot clone socket: {error}"))?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|error| format!("cannot read request: {error}"))?;
    if line.trim().is_empty() {
        return Ok(());
    }
    let request: Request =
        serde_json::from_str(line.trim()).map_err(|error| format!("bad request JSON: {error}"))?;

    match request.op.as_str() {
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
            let (tx, rx) = channel::<String>();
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

pub fn query_latest(
    socket: &Path,
    seconds: Option<f64>,
    filter: &Filter,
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
    Ok(atoms)
}

pub fn watch_atoms<F>(socket: &Path, filter: &Filter, mut on_atom: F) -> Result<(), String>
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
        match verify_atom_signature(&atom) {
            Ok(()) => on_atom(&atom),
            Err(error) => eprintln!("jfp-sensor: rejected atom with invalid signature: {error}"),
        }
    }
    Ok(())
}
