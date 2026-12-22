// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn mcp_stdio_handshake_lists_tools_and_reports_missing_sensor() {
    let directory = tempfile::tempdir().expect("tempdir");
    let socket = directory.path().join("missing.sock");

    let mut child = Command::new(env!("CARGO_BIN_EXE_jfp-sensor"))
        .arg("mcp")
        .arg("--socket")
        .arg(&socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn jfp-sensor mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    let messages = [
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "mcp-stdio-test", "version": "1" }
            }
        }),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "sensor_sense", "arguments": { "seconds": 1 } }
        }),
    ];
    for message in &messages {
        writeln!(stdin, "{}", serde_json::to_string(message).expect("json")).expect("write");
    }
    drop(stdin);

    let output = child.wait_with_output().expect("wait");
    assert!(
        output.status.success(),
        "mcp exited with {}; stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    let responses: Vec<Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON-RPC line"))
        .collect();
    assert_eq!(responses.len(), 3, "notification must not get a response");

    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "jfp-sensor");

    let tools = responses[1]["result"]["tools"]
        .as_array()
        .expect("tools array");
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(names.contains(&"sensor_sense"), "tools: {names:?}");
    assert!(names.contains(&"sensor_status"), "tools: {names:?}");

    assert_eq!(responses[2]["id"], 3);
    assert_eq!(responses[2]["result"]["isError"], true);
    let text = responses[2]["result"]["content"][0]["text"]
        .as_str()
        .expect("text content");
    assert!(text.contains("cannot connect"), "text: {text}");
}
