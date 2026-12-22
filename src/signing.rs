// Copyright (c) 2026 Jarosław Kuchta (jarohull@gmail.com). All rights reserved.
// Licensed under the PolyForm Noncommercial License 1.0.0 (see LICENSE).
// Commercial use requires a separate written commercial license (see COMMERCIAL.md).

//! Ed25519 signing of sensor atoms.
//!
//! The signing key is a 32-byte seed stored as hex in a local key file (created
//! with mode 0600 on Unix if missing). `auth.key_id` is the hex-encoded Ed25519
//! public key, and `auth.signature` signs the canonical unsigned atom bytes
//! (the same bytes `atom_id` hashes).

use crate::Atom;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::RngCore;
use std::fs;
use std::path::Path;

pub struct SensorKey {
    signing: SigningKey,
}

impl SensorKey {
    pub fn load_or_create(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        if path.exists() {
            let text = fs::read_to_string(path)
                .map_err(|error| format!("cannot read key file {}: {error}", path.display()))?;
            let bytes = hex::decode(text.trim())
                .map_err(|error| format!("key file {} is not hex: {error}", path.display()))?;
            let seed: [u8; 32] = bytes.try_into().map_err(|_| {
                format!(
                    "key file {} must contain 32 bytes (64 hex chars)",
                    path.display()
                )
            })?;
            return Ok(Self {
                signing: SigningKey::from_bytes(&seed),
            });
        }

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|error| {
                    format!("cannot create key directory {}: {error}", parent.display())
                })?;
            }
        }
        let mut seed = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut seed);
        fs::write(path, format!("{}\n", hex::encode(seed)))
            .map_err(|error| format!("cannot write key file {}: {error}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
        Ok(Self {
            signing: SigningKey::from_bytes(&seed),
        })
    }

    pub fn public_key_hex(&self) -> String {
        hex::encode(self.signing.verifying_key().to_bytes())
    }

    pub fn sign_atom(&self, atom: &mut Atom) -> Result<(), String> {
        let bytes = atom
            .canonical_unsigned_bytes()
            .map_err(|error| format!("cannot serialize atom: {error}"))?;
        let signature = self.signing.sign(&bytes);
        atom.auth.signature = hex::encode(signature.to_bytes());
        atom.auth.key_id = self.public_key_hex();
        Ok(())
    }
}

pub fn verify_atom_signature(atom: &Atom) -> Result<(), String> {
    if atom.auth.key_id.is_empty() {
        return Err("auth.key_id is empty".to_string());
    }
    let key_bytes: [u8; 32] = hex::decode(atom.auth.key_id.trim())
        .map_err(|error| format!("auth.key_id is not hex: {error}"))?
        .try_into()
        .map_err(|_| "auth.key_id must be a 32-byte Ed25519 public key".to_string())?;
    let verifying_key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|error| format!("invalid public key: {error}"))?;

    let signature_bytes: [u8; 64] = hex::decode(atom.auth.signature.trim())
        .map_err(|error| format!("auth.signature is not hex: {error}"))?
        .try_into()
        .map_err(|_| "auth.signature must be a 64-byte Ed25519 signature".to_string())?;
    let signature = Signature::from_bytes(&signature_bytes);

    let bytes = atom
        .canonical_unsigned_bytes()
        .map_err(|error| format!("cannot serialize atom: {error}"))?;
    verifying_key
        .verify(&bytes, &signature)
        .map_err(|error| format!("signature verification failed: {error}"))
}
