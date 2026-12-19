# JFP-Sensor-Interface

Initial Rust crate for a confidence-gated JFP Sensor Interface.

## Verified integrations

- `jfp-contract` from `/home/jaro/Projects/XcratesX/shared_contract` (`JFP v5.4.0`): atoms are serialized as JSON in a `JfpMessage::reply("ATOM", ...)` frame.
- `jfp-paradox-core` from `/home/jaro/src/jfp-paradox/rust-core`: proof entries are appended with the existing `ProofLogger` SHA-256 chain.

## Current contract

`Atom` contains:

- `atom_id`: SHA-256 of the serialized unsigned atom fields;
- `timestamp`: UTC `DateTime<Utc>`;
- `payload`: `{ pos: [f32; 3], vector: [f32; 3], label: String }`;
- `metadata`: `confidence`, `source_id`, and `noise`;
- `auth.signature`: a hex string.

`JfpBox` rejects confidence below `0.7`, missing source IDs, and empty signatures. The crate does **not** verify a cryptographic signature yet: the discovered JFP Header and JFP-Paradox contracts do not define a key, algorithm, or verification API. `auth.signature` is therefore preserved and required, not cryptographically validated.

`ProofChain` logs accepted atoms to the existing Paradox `ProofLogger`, including `atom_id`, source, confidence, counter, previous hash, and entry hash.

## Dummy camera run

```bash
cargo test --all-targets
cargo run
cargo clippy --all-targets --all-features -- -D warnings
```

The binary creates a dummy camera atom at confidence `0.92`, emits a JFP v5.4.0 frame, and appends one SHA-256 proof-chain entry under the system temporary directory.

`UniversalBridge<D>` adapts any detector implementing the local `Detector` trait. A detector returns a `DetectorOutput`; the bridge creates an Atom, applies `JfpBox`, and appends accepted atoms to `ProofChain`. This keeps MediaPipe/SoundSDK adapters outside the core and avoids coupling the crate to a specific inference runtime.

The current workspace uses local path dependencies for `jfp-contract` and `jfp-paradox-core`. `cargo package` verifies that `jfp-paradox-core` is not currently available in the crates.io index, so public publication requires publishing that dependency first or splitting the Paradox adapter into a separately published integration crate.

## Scope and next decision

This is an initialization slice, not a production sensor adapter. Before adding real camera input or claiming certified signatures, JFP must specify:

1. the exact spatial payload schema and coordinate frame;
2. the signature algorithm, key identifier, canonical signing bytes, and verification API;
3. whether JFP Header needs Atom-specific fields beyond `STATUS: ATOM`;
4. the Paradox log location/rotation and recovery semantics.
