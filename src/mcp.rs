// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Read-only MCP (Model Context Protocol) server over stdio.
//!
//! Exposes the running sensor's verified atoms to MCP clients without adding
//! pixels or camera control: [`TOOL_SENSE`] queries recent atoms through the
//! existing Unix-socket client (Ed25519 signatures are verified before results
//! are returned) and [`TOOL_STATUS`] checks whether the socket answers.
//!
//! Transport: newline-delimited JSON-RPC 2.0 on stdin/stdout. Stdout is reserved
//! for protocol messages; diagnostics belong on stderr.

use crate::client::{self, Query, DEFAULT_SOCKET};
use crate::{Atom, AtomPayload};
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::PathBuf;

/// Protocol version advertised when the client does not request one.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const TOOL_SENSE: &str = "sensor_sense";
pub const TOOL_STATUS: &str = "sensor_status";

const MAX_SECONDS: f64 = 3600.0;

struct RpcError {
    code: i64,
    message: String,
}

impl RpcError {
    fn invalid_params(message: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: message.into(),
        }
    }
}

/// MCP request handler bound to one sensor socket.
pub struct McpServer {
    socket: PathBuf,
    expected_key_id: Option<String>,
}

impl McpServer {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self::with_key_id(socket, None)
    }

    pub fn with_key_id(socket: impl Into<PathBuf>, expected_key_id: Option<String>) -> Self {
        Self {
            socket: socket.into(),
            expected_key_id,
        }
    }

    pub fn default_socket() -> Self {
        Self::new(DEFAULT_SOCKET)
    }

    /// Handle one newline-delimited JSON message; returns `None` for
    /// notifications (which must not receive a response).
    pub fn handle_line(&self, line: &str) -> Option<Value> {
        let message: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => {
                return Some(error_response(
                    Value::Null,
                    -32700,
                    format!("Parse error: {error}"),
                ))
            }
        };
        self.handle_message(message)
    }

    pub fn handle_message(&self, message: Value) -> Option<Value> {
        let id = message.get("id").cloned();
        let method = match message.get("method").and_then(Value::as_str) {
            Some(method) => method,
            None => {
                return id.map(|id| error_response(id, -32600, "Invalid Request: missing method"))
            }
        };
        // Notifications (no id) must never receive a response.
        let id = id?;
        let params = message.get("params").cloned().unwrap_or(Value::Null);

        let result = match method {
            "initialize" => Ok(initialize_result(&params)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tools() })),
            "tools/call" => self.call_tool(&params),
            "notifications/initialized" => return None,
            other => Err(RpcError {
                code: -32601,
                message: format!("Method not found: {other}"),
            }),
        };
        Some(match result {
            Ok(result) => result_response(id, result),
            Err(error) => error_response(id, error.code, error.message),
        })
    }

    fn call_tool(&self, params: &Value) -> Result<Value, RpcError> {
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::invalid_params("tools/call requires a string 'name'"))?;
        let arguments = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(Value::Object(map)) => Value::Object(map.clone()),
            Some(_) => {
                return Err(RpcError::invalid_params(
                    "tools/call 'arguments' must be an object",
                ))
            }
        };
        match name {
            TOOL_SENSE => self.sense_tool(&arguments),
            TOOL_STATUS => self.status_tool(&arguments),
            other => Err(RpcError::invalid_params(format!("Unknown tool: {other}"))),
        }
    }

    fn sense_tool(&self, arguments: &Value) -> Result<Value, RpcError> {
        reject_unknown_args(arguments, &["seconds", "label", "camera", "min_confidence"])?;
        let seconds = optional_number(arguments, "seconds")?.unwrap_or(5.0);
        if !(0.0..=MAX_SECONDS).contains(&seconds) {
            return Err(RpcError::invalid_params(format!(
                "'seconds' must be between 0 and {MAX_SECONDS}"
            )));
        }
        let min_confidence = optional_number(arguments, "min_confidence")?;
        if let Some(value) = min_confidence {
            if !(0.0..=1.0).contains(&value) {
                return Err(RpcError::invalid_params(
                    "'min_confidence' must be between 0 and 1",
                ));
            }
        }
        let query = Query {
            label: optional_string(arguments, "label")?,
            camera: optional_string(arguments, "camera")?,
            min_confidence: min_confidence.map(|value| value as f32),
        };

        let socket = self.socket.to_string_lossy();
        match client::query_with_key(&socket, seconds, &query, self.expected_key_id.as_deref()) {
            Ok(atoms) if atoms.is_empty() => Ok(tool_text(
                format!(
                    "No matching verified atoms in the last {seconds} seconds (socket {}).",
                    self.socket.display()
                ),
                false,
            )),
            Ok(atoms) => Ok(tool_text(format_atoms_text(&atoms), false)),
            Err(error) => Ok(tool_text(
                format!("Sensor unavailable or query failed: {error}"),
                true,
            )),
        }
    }

    fn status_tool(&self, arguments: &Value) -> Result<Value, RpcError> {
        reject_unknown_args(arguments, &[])?;
        if !self.socket.exists() {
            return Ok(tool_text(
                format!(
                    "jfp-sensor is not running: socket {} does not exist. Start it with `jfp-sensor start`.",
                    self.socket.display()
                ),
                false,
            ));
        }
        match crate::daemon::query_status(&self.socket) {
            Ok(status) => {
                if let Some(expected) = self.expected_key_id.as_deref() {
                    let expected_norm = expected.trim().to_ascii_lowercase();
                    match status.key_id.as_deref() {
                        Some(actual) if actual.eq_ignore_ascii_case(&expected_norm) => {
                            return Ok(tool_text(
                                format!(
                                    "jfp-sensor is running and answering verified queries on {} (key_id {}).",
                                    self.socket.display(),
                                    actual
                                ),
                                false,
                            ));
                        }
                        Some(actual) => {
                            return Ok(tool_text(
                                format!(
                                    "jfp-sensor key_id mismatch on {}: expected {}, got {}",
                                    self.socket.display(),
                                    expected_norm,
                                    actual
                                ),
                                true,
                            ));
                        }
                        None => {
                            return Ok(tool_text(
                                format!(
                                    "jfp-sensor on {} did not report a key_id (expected {})",
                                    self.socket.display(),
                                    expected_norm
                                ),
                                true,
                            ));
                        }
                    }
                }
                let detail = match status.key_id {
                    Some(key_id) => format!(" (key_id {key_id})"),
                    None => String::new(),
                };
                Ok(tool_text(
                    format!(
                        "jfp-sensor is running and answering verified queries on {}{detail}.",
                        self.socket.display()
                    ),
                    false,
                ))
            }
            Err(error) => Ok(tool_text(
                format!(
                    "jfp-sensor socket {} exists but is not answering: {error}",
                    self.socket.display()
                ),
                false,
            )),
        }
    }
}

/// Serve MCP over stdio until stdin closes (one JSON-RPC message per line).
pub fn serve(socket: impl Into<PathBuf>) -> Result<(), String> {
    serve_with_key(socket, None)
}

/// Serve MCP over stdio, optionally pinning verified atoms to `expected_key_id`.
pub fn serve_with_key(
    socket: impl Into<PathBuf>,
    expected_key_id: Option<String>,
) -> Result<(), String> {
    let server = McpServer::with_key_id(socket, expected_key_id);
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.map_err(|error| format!("cannot read MCP input: {error}"))?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(response) = server.handle_line(line) else {
            continue;
        };
        serde_json::to_writer(&mut stdout, &response)
            .map_err(|error| format!("cannot encode MCP response: {error}"))?;
        stdout
            .write_all(b"\n")
            .map_err(|error| format!("cannot write MCP response: {error}"))?;
        stdout
            .flush()
            .map_err(|error| format!("cannot flush MCP response: {error}"))?;
    }
    Ok(())
}

/// One-line human/agent-readable text representation, matching `sense --format text`.
pub fn format_atom_text(atom: &Atom) -> String {
    match &atom.payload {
        AtomPayload::Vision(vision) => format!(
            "{} {} {} {} track={} conf={:.2} bbox=[{:.3},{:.3},{:.3},{:.3}] frame={} atom={}",
            atom.timestamp.to_rfc3339(),
            vision.camera_id,
            vision.label,
            vision.event,
            vision.track_id,
            atom.metadata.confidence,
            vision.bbox[0],
            vision.bbox[1],
            vision.bbox[2],
            vision.bbox[3],
            vision.frame_id,
            atom.atom_id
        ),
        other => format!(
            "{} {} {} conf={:.2} atom={}",
            atom.timestamp.to_rfc3339(),
            atom.metadata.source_id,
            other.label(),
            atom.metadata.confidence,
            atom.atom_id
        ),
    }
}

/// Join text atom lines with newlines; one atom per line.
pub fn format_atoms_text(atoms: &[Atom]) -> String {
    atoms
        .iter()
        .map(format_atom_text)
        .collect::<Vec<_>>()
        .join("\n")
}

fn initialize_result(params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let protocol_version = requested.unwrap_or(PROTOCOL_VERSION);
    json!({
        "protocolVersion": protocol_version,
        "capabilities": {
            "tools": { "listChanged": false }
        },
        "serverInfo": {
            "name": "jfp-sensor",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "Read-only local camera sensor. Agents receive signed JFP atoms, never pixels. Use sensor_sense to query verified recent atoms (label 'wave' means a user is waving / asking for attention); use sensor_status to check whether the sensor is running. The sensor must be started separately (`jfp-sensor start`); this MCP server cannot start, stop, or reconfigure the camera."
    })
}

fn tools() -> Value {
    json!([
        {
            "name": TOOL_SENSE,
            "description": "Query recent verified JFP sensor atoms from the running local sensor (no pixels, no frames). Every returned atom has its Ed25519 signature verified before results are returned. Use label='wave' to check whether someone waved at the camera ('notice me'). Requires the sensor to be running (`jfp-sensor start`).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "seconds": {
                        "type": "number",
                        "description": "Lookback window in seconds (default 5, max 3600).",
                        "minimum": 0,
                        "maximum": MAX_SECONDS,
                        "default": 5.0
                    },
                    "label": {
                        "type": "string",
                        "description": "Only atoms with this label, e.g. 'person', 'bus', 'motion', 'wave'."
                    },
                    "camera": {
                        "type": "string",
                        "description": "Only atoms from this camera_id."
                    },
                    "min_confidence": {
                        "type": "number",
                        "description": "Minimum confidence in [0, 1].",
                        "minimum": 0,
                        "maximum": 1
                    }
                },
                "additionalProperties": false
            }
        },
        {
            "name": TOOL_STATUS,
            "description": "Report whether the local jfp-sensor is running and answering verified queries on the configured socket. Read-only: does not start or stop the camera.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }
    ])
}

fn result_response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error_response(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() }
    })
}

fn tool_text(text: String, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error
    })
}

fn reject_unknown_args(arguments: &Value, allowed: &[&str]) -> Result<(), RpcError> {
    let Some(map) = arguments.as_object() else {
        return Err(RpcError::invalid_params("arguments must be an object"));
    };
    if let Some(key) = map.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(RpcError::invalid_params(format!("Unknown argument: {key}")));
    }
    Ok(())
}

fn optional_string(arguments: &Value, key: &str) -> Result<Option<String>, RpcError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(Some(value.clone())),
        Some(Value::String(_)) => Err(RpcError::invalid_params(format!(
            "'{key}' must be a non-empty string"
        ))),
        Some(_) => Err(RpcError::invalid_params(format!(
            "'{key}' must be a string"
        ))),
    }
}

fn optional_number(arguments: &Value, key: &str) -> Result<Option<f64>, RpcError> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(number)) => number
            .as_f64()
            .filter(|value| value.is_finite())
            .map(Some)
            .ok_or_else(|| RpcError::invalid_params(format!("'{key}' must be a number"))),
        Some(_) => Err(RpcError::invalid_params(format!(
            "'{key}' must be a number"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::AgentHub;
    use crate::signing::SensorKey;
    use crate::{AtomAuth, AtomMetadata, VisionPayload};
    use chrono::Utc;

    fn request(id: i64, method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
    }

    fn vision_atom(key: &SensorKey, label: &str, event: &str) -> Atom {
        let mut atom = Atom::from_payload(
            Utc::now(),
            AtomPayload::Vision(VisionPayload {
                camera_id: "cam-01".to_string(),
                frame_id: "cam-01:f-000001".to_string(),
                frame_sha256: "ab".repeat(32),
                track_id: 0,
                event: event.to_string(),
                label: label.to_string(),
                bbox: [0.1, 0.2, 0.5, 0.6],
                raw_score: 0.9,
                detector_model: "motion-gesture@v1".to_string(),
            }),
            AtomMetadata {
                confidence: 0.9,
                source_id: "camera:cam-01".to_string(),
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

    #[test]
    fn initialize_and_tools_list_advertise_read_only_tools() {
        let server = McpServer::default_socket();
        let response = server
            .handle_message(request(
                1,
                "initialize",
                json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"} }),
            ))
            .expect("response");
        assert_eq!(response["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(response["result"]["serverInfo"]["name"], "jfp-sensor");
        assert!(response["result"]["capabilities"]["tools"].is_object());

        let response = server
            .handle_message(request(2, "tools/list", json!({})))
            .expect("response");
        let tools = response["result"]["tools"].as_array().expect("tools array");
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        assert!(names.contains(&TOOL_SENSE));
        assert!(names.contains(&TOOL_STATUS));
        for tool in tools {
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        }
    }

    #[test]
    fn notifications_get_no_response_and_ping_works() {
        let server = McpServer::default_socket();
        let notification = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(server.handle_message(notification).is_none());

        let response = server
            .handle_message(request(7, "ping", json!({})))
            .expect("ping response");
        assert_eq!(response["id"], 7);
        assert_eq!(response["result"], json!({}));
    }

    #[test]
    fn malformed_and_unknown_requests_return_jsonrpc_errors() {
        let server = McpServer::default_socket();
        let parse_error = server
            .handle_line("{not json")
            .expect("parse error response");
        assert_eq!(parse_error["error"]["code"], -32700);
        assert!(parse_error["id"].is_null());

        let unknown_method = server
            .handle_message(request(1, "does/not/exist", json!({})))
            .expect("error");
        assert_eq!(unknown_method["error"]["code"], -32601);

        let unknown_tool = server
            .handle_message(request(
                2,
                "tools/call",
                json!({ "name": "camera_start", "arguments": {} }),
            ))
            .expect("error");
        assert_eq!(unknown_tool["error"]["code"], -32602);
        assert!(unknown_tool["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Unknown tool"));
    }

    #[test]
    fn invalid_tool_arguments_are_rejected() {
        let server = McpServer::default_socket();
        for arguments in [
            json!({ "seconds": -1 }),
            json!({ "seconds": 99999 }),
            json!({ "min_confidence": 1.5 }),
            json!({ "label": 5 }),
            json!({ "unexpected": true }),
        ] {
            let response = server
                .handle_message(request(
                    1,
                    "tools/call",
                    json!({ "name": TOOL_SENSE, "arguments": arguments }),
                ))
                .expect("error response");
            assert_eq!(
                response["error"]["code"], -32602,
                "arguments {arguments} should be rejected"
            );
        }
    }

    #[test]
    fn sense_reports_unavailable_sensor_as_tool_error() {
        let directory = tempfile::tempdir().expect("tempdir");
        let socket = directory.path().join("missing.sock");
        let server = McpServer::new(&socket);
        let response = server
            .handle_message(request(
                1,
                "tools/call",
                json!({ "name": TOOL_SENSE, "arguments": { "seconds": 1 } }),
            ))
            .expect("tool response");
        assert_eq!(response["result"]["isError"], true);
        let text = response["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        assert!(text.contains("cannot connect"), "text: {text}");
    }

    #[test]
    fn sense_and_status_work_against_a_running_hub() {
        let directory = tempfile::tempdir().expect("tempdir");
        let socket = directory.path().join("sensor.sock");
        let hub = AgentHub::start(&socket).expect("hub");
        let key = SensorKey::load_or_create(directory.path().join("sensor.key")).expect("key");
        let wave = vision_atom(&key, "wave", "wave");
        hub.publish(&wave);

        let server = McpServer::new(&socket);
        let response = server
            .handle_message(request(
                1,
                "tools/call",
                json!({ "name": TOOL_SENSE, "arguments": { "seconds": 10, "label": "wave", "min_confidence": 0.5 } }),
            ))
            .expect("tool response");
        assert_eq!(response["result"]["isError"], false);
        let text = response["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        assert!(text.contains("wave"), "text: {text}");
        assert!(text.contains("cam-01"), "text: {text}");
        assert!(text.contains(&wave.atom_id), "text: {text}");

        let status = server
            .handle_message(request(
                2,
                "tools/call",
                json!({ "name": TOOL_STATUS, "arguments": {} }),
            ))
            .expect("status response");
        let status_text = status["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        assert!(status_text.contains("is running"), "text: {status_text}");

        drop(hub);
        let stopped = server
            .handle_message(request(
                3,
                "tools/call",
                json!({ "name": TOOL_STATUS, "arguments": {} }),
            ))
            .expect("status response");
        let stopped_text = stopped["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        assert!(
            stopped_text.contains("is not running"),
            "text: {stopped_text}"
        );
    }

    #[test]
    fn mcp_with_pinned_key_accepts_matching_and_rejects_mismatched_key() {
        let directory = tempfile::tempdir().expect("tempdir");
        let socket = directory.path().join("sensor.sock");
        let hub = AgentHub::start(&socket).expect("hub");
        let key = SensorKey::load_or_create(directory.path().join("sensor.key")).expect("key");
        let wave = vision_atom(&key, "wave", "wave");
        hub.publish(&wave);

        let matching = McpServer::with_key_id(&socket, Some(key.public_key_hex()));
        let ok_response = matching
            .handle_message(request(
                1,
                "tools/call",
                json!({ "name": TOOL_SENSE, "arguments": { "seconds": 10 } }),
            ))
            .expect("tool response");
        assert_eq!(ok_response["result"]["isError"], false);

        let wrong = McpServer::with_key_id(&socket, Some("bb".repeat(32)));
        let err_response = wrong
            .handle_message(request(
                2,
                "tools/call",
                json!({ "name": TOOL_SENSE, "arguments": { "seconds": 10 } }),
            ))
            .expect("tool response");
        assert_eq!(err_response["result"]["isError"], true);
        let text = err_response["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        assert!(
            text.contains("failed signature verification"),
            "text: {text}"
        );

        let status_ok = matching
            .handle_message(request(
                3,
                "tools/call",
                json!({ "name": TOOL_STATUS, "arguments": {} }),
            ))
            .expect("status response");
        assert_eq!(status_ok["result"]["isError"], false);
        let status_ok_text = status_ok["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        assert!(
            status_ok_text.contains(&key.public_key_hex()),
            "text: {status_ok_text}"
        );

        let status_err = wrong
            .handle_message(request(
                4,
                "tools/call",
                json!({ "name": TOOL_STATUS, "arguments": {} }),
            ))
            .expect("status error response");
        assert_eq!(status_err["result"]["isError"], true);
        let status_err_text = status_err["result"]["content"][0]["text"]
            .as_str()
            .expect("text");
        assert!(
            status_err_text.contains("key_id mismatch"),
            "text: {status_err_text}"
        );
    }
}
