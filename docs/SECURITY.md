# Security & Trust Model

This document describes what the current v0.1.0 implementation guarantees, what it does **not** guarantee, and the rules future changes must keep. Findings referenced by ID are detailed in [TECHNICAL-ASSESSMENT.md](./TECHNICAL-ASSESSMENT.md).

## Trust model (as implemented)

```
Untrusted camera/source
        │  ffmpeg → raw frames (RAM only)
        ▼
Sensor process  ── owns sensor.key (0600), proof log, socket (0600)
        │  signs every atom with Ed25519 over canonical unsigned bytes
        ▼
Local Unix socket  ── filesystem boundary: same user only
        │
        ▼
Agent / client  ── verifies Ed25519 signature, but takes the public key
                    from atom.auth.key_id (self-declared, NOT pinned)
```

### What is protected

- **Atom integrity in transit and at rest:** any change to `timestamp`, `payload`, or `metadata` changes `atom_id` and invalidates `auth.signature`. Clients verify signatures before returning atoms (`src/client.rs`), and `watch` drops invalid atoms.
- **Atom identity stability:** `atom_id = SHA-256(canonical unsigned bytes)`; `auth` is excluded, so re-signing does not change identity.
- **Key and socket permissions:** `sensor.key` and the Unix socket are created `0600` (key seed random 32 bytes from OS RNG).
- **Tamper-evident log (partial):** proof-chain entries include `prev_hash` and `counter` and are chained with SHA-256, `fsync`ed per entry. Editing or deleting a line in the middle breaks the chain.

### What is NOT protected (known gaps)

| Gap | Finding | Practical consequence |
|---|---|---|
| Signer identity is self-declared (`auth.key_id`) | SEC-01 | Any same-user process can generate a key, sign forged atoms, and clients accept them. |
| No chain verifier, no anchored tip | SEC-02 | Truncating or replacing the end of the proof log cannot be detected by anything in the repo. |
| Corrupt tail silently restarts chain | SEC-03 | A crash/corruption can fork the log without error. |
| Gate checks hex, not signature | SEC-04 | `UniversalBridge` can log unverified atoms that look valid. |
| RTSP credentials in `ffmpeg` argv | SEC-05 | Password visible in `ps` / `/proc/<pid>/cmdline`. |
| Socket in predictable `/tmp` path, no peer creds | SEC-06 | Any process of the same user can query the stream; shared-host risk. |
| No key rotation/revocation | SEC-07 | Compromised key cannot be retired cleanly. |
| Proof log permissions follow umask | SEC-08 | Event history may be readable by other local users on permissive umask. |
| Unbounded watch queues / threads | OPS-01, OPS-02 | Local DoS against the sensor process. |
| No snapshots | APP-03 | `frame_sha256` cannot be re-verified later because the frame is discarded. |
| Timestamps from wall clock | COR-01 | Event time can be skewed; not proof of source time. |

The README "Known limits" list is consistent with this table; this document adds the threat view.

## Threat scenarios

| Scenario | Current outcome | Required fix |
|---|---|---|
| Rogue local process publishes forged atoms on the socket | **Accepted** if it signed them with its own key | SEC-01 key pinning |
| Rogue process reads `jfp-sensor-proof.jsonl` | Likely possible (umask-dependent) | SEC-08 mode `0600` |
| Rogue process deletes last N log lines | **Undetected** | SEC-02 verifier + signed tip |
| Rogue process edits a middle atom in the log | Chain hash breaks, but **no shipped tool checks it** | SEC-02 verifier |
| Crash during append leaves partial last line | Next start silently starts a new chain | SEC-03 fail-closed |
| Agent receives atoms with tampered metadata over socket | Rejected by client signature verification | Already handled |
| Slow/malicious `watch` subscriber | Sensor memory grows without bound | OPS-01 bounded queue |
| Local process opens many socket connections | Thread/FD exhaustion | OPS-02 limits |
| Shoulder-surfing `ps` for RTSP URL | Password visible | SEC-05 |
| Camera shown a photo/print of a person | Detector emits `person` atom (no liveness check) | Out of scope; document as detector limitation |

## Design rules for future changes

1. **Never publish an unverified or unsigned atom.** Pipeline order is sign → gate → chain → publish; do not weaken it.
2. **Do not put `auth` into `atom_id` / canonical unsigned bytes** without a coordinated schema version bump; existing signatures and IDs depend on the exact canonical serialization `(timestamp, payload, metadata)`.
3. **Verification must be explicit about trust.** A function named `verify_atom_signature` proves the signature is valid for the key inside the atom; it does not prove the key belongs to the sensor. Pin keys against a configured trust anchor wherever the agent's decision depends on it.
4. **Fail closed on proof-log anomalies.** Missing/corrupt tail, broken `counter`, wrong `prev_hash`, unsupported schema version → error, not silent reset.
5. **Proof chain changes must stay verifiable offline** from the log plus trusted keys/checkpoints; no hidden state.
6. **Frames are private data.** Do not store or transmit them by default. Any snapshot/evidence feature must be opt-in, documented in this file, written with restrictive permissions, and have retention/TTL.
7. **Camera consent rule:** only start capture on a camera the owner has permission to use; tell the user which source is used; never run silently in the background.
8. **Secrets hygiene:** never commit `sensor.key`, `*.key`, proof logs, models, or test data; never print RTSP credentials in logs or errors; keep secrets out of argv where feasible.
9. **Local-only by default.** No network listeners (no TCP/HTTP) without explicit opt-in flag and documentation; the Unix socket is the trust boundary.
10. **Dependencies:** prefer std/minimal crates; keep `cargo clippy -- -D warnings` clean; check license compatibility with the dual-license model (`COMMERCIAL.md`).

## Reporting a vulnerability

This is a personal open-source project; there is no bug bounty or SLA. Report security issues privately by e-mail to <jarohull@gmail.com> or via GitHub to [@jarohull-ai](https://github.com/jarohull-ai). Do not open a public issue with exploit details for an unfixed vulnerability. Open a minimal public issue only if the report is not sensitive. Non-security bugs and commercial licensing questions: see [COMMERCIAL.md](../COMMERCIAL.md) or the issue tracker.

## Security checklist for reviews

- [ ] New input path (socket request, CLI flag, config, file) validated and bounded?
- [ ] Any new atom producer signs before gating and uses the shared canonical serializer?
- [ ] Any new key/secret file created with mode `0600`?
- [ ] New logs do not contain credentials or frame content?
- [ ] Failure paths fail closed (especially proof chain, signature, trust store)?
- [ ] Tests cover tamper/negative cases, not only happy path?
