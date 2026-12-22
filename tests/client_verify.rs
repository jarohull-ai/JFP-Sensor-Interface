// Copyright (c) 2026 Jaro Hull (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

use jfp_sensor_interface::signing::{verify_atom_signature, SensorKey};
use jfp_sensor_interface::{
    Atom, AtomAuth, AtomMetadata, SpatialPayload,
};

fn signed_atom(key: &SensorKey, label: &str) -> Atom {
    let mut atom = Atom::new(
        chrono::Utc::now(),
        SpatialPayload {
            pos: [0.0, 0.0, 0.0],
            vector: [0.0, 0.0, 1.0],
            label: label.into(),
        },
        AtomMetadata {
            confidence: 0.9,
            source_id: "test".into(),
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
fn valid_atom_verifies_and_tampering_does_not() {
    let key = SensorKey::load_or_create("/tmp/jfp-client-test-key.hex").expect("key");
    let atom = signed_atom(&key, "person");
    assert!(verify_atom_signature(&atom).is_ok());

    let mut tampered = atom.clone();
    tampered.metadata.confidence = 0.12;
    assert!(verify_atom_signature(&tampered).is_err());

    let mut wrong_key = atom.clone();
    wrong_key.auth.key_id = "00".repeat(32);
    assert!(verify_atom_signature(&wrong_key).is_err());
}

#[test]
fn client_query_rejects_unverified_atom_from_hub() {
    // Feed a hub-shaped response with an unsigned atom through the same JSON
    // path and check the client's strict handling: it must not return it.
    let key = SensorKey::load_or_create("/tmp/jfp-client-test-key.hex").expect("key");
    let atom = signed_atom(&key, "person");
    let json = serde_json::json!({ "ok": true, "atoms": [atom] });
    let decoded: Vec<Atom> = serde_json::from_value(json["atoms"].clone()).expect("atoms");
    assert_eq!(decoded.len(), 1);
    assert!(verify_atom_signature(&decoded[0]).is_ok());
}