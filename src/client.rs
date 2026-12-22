// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

use crate::signing::verify_atom_signature_with_key;
use crate::Atom;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

pub const DEFAULT_SOCKET: &str = "/tmp/jfp-sensor.sock";

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub label: Option<String>,
    pub camera: Option<String>,
    pub min_confidence: Option<f32>,
}

pub enum Reply {
    Atoms(Vec<Atom>),
    Failed(String),
}

/// Ask the running sensor for atoms from the last `seconds` seconds and verify
/// every signature before returning them: agents never hand back an unverified
/// atom, even though the hub trusts its own publisher.
pub fn query(socket: &str, seconds: f64, query: &Query) -> Result<Vec<Atom>, String> {
    query_with_key(socket, seconds, query, None)
}

/// Same as [`query`], optionally pinning every returned atom to `expected_key_id`.
pub fn query_with_key(
    socket: &str,
    seconds: f64,
    query: &Query,
    expected_key_id: Option<&str>,
) -> Result<Vec<Atom>, String> {
    let mut stream = UnixStream::connect(socket).map_err(|error| {
        format!("cannot connect to {socket}: {error} (is `jfp-sensor run` running?)")
    })?;

    let request = serde_json::json!({
        "op": "latest",
        "seconds": seconds,
        "label": query.label,
        "camera": query.camera,
        "min_confidence": query.min_confidence,
    });
    writeln!(stream, "{request}").map_err(|error| format!("cannot send request: {error}"))?;
    stream
        .flush()
        .map_err(|error| format!("cannot flush request: {error}"))?;

    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|error| format!("cannot read response: {error}"))?;
    let value: serde_json::Value =
        serde_json::from_str(line.trim()).map_err(|error| format!("bad response JSON: {error}"))?;
    if value.get("ok") != Some(&serde_json::Value::Bool(true)) {
        return Err(value
            .get("error")
            .and_then(|error| error.as_str())
            .unwrap_or("sensor returned an error")
            .to_string());
    }
    let atoms: Vec<crate::Atom> = serde_json::from_value(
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
                eprintln!("jfp-sense: rejected atom {}: {error}", atom.atom_id);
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

/// Verify a single atom before printing it (used by `look`/single-atom outputs).
pub fn verify(atom: &Atom) -> Result<(), String> {
    verify_with_key(atom, None)
}

/// Verify a single atom, optionally requiring `expected_key_id`.
pub fn verify_with_key(atom: &Atom, expected_key_id: Option<&str>) -> Result<(), String> {
    verify_atom_signature_with_key(atom, expected_key_id)
        .map_err(|error| format!("atom {}: {error}", atom.atom_id))
}
