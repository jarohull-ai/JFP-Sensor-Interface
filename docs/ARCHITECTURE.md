# Architecture

JFP-Sensor-Interface turns camera frames into signed, typed events ("atoms") and serves them to local agents over a Unix socket. Agents never receive pixels.

This document is the map of the code for agents and contributors. For the critical review of the current implementation see [TECHNICAL-ASSESSMENT.md](./TECHNICAL-ASSESSMENT.md); for the trust model see [SECURITY.md](./SECURITY.md); for planned work see [ROADMAP.md](./ROADMAP.md).

## Pipeline

```
ffmpeg child process (V4L2 / RTSP / file)
        │  raw RGB24 frames, fixed size + fps
        ▼
Capture (src/capture.rs)  ──►  Frame { width, height, rgb, seq, capture_ts }
        │
        ▼
ObjectDetector (src/detector.rs)
        ├── YoloDetector: YOLOv8n ONNX, 640x480 letterbox, per-class NMS 0.45, 80 COCO classes
        └── MotionDetector: frame-difference fallback, label "motion", no model
        │  Vec<Detection { label, score, bbox[4] }>
        ▼
Tracker (src/tracker.rs)  ──►  TrackedDetection { detection, track_id, event: "appear" | "track_update" }
        │
        ▼
Atom builder (src/pipeline.rs)  VisionPayload + metadata + frame_sha256
        │
        ▼
SensorKey::sign_atom (src/signing.rs)  Ed25519 over canonical unsigned bytes
        │
        ▼
JfpBox::accept (src/lib.rs)  confidence gate + structural validation
        │
        ├──► ProofChain::append_atom (src/lib.rs)  JSONL SHA-256 hash chain + fsync
        │
        └──► AgentHub::publish (src/daemon.rs)  in-memory ring (500) + live watch subscribers
                    │
                    ▼
             Unix socket (mode 0600)  latest / watch
                    │
                    ▼
        client::query / daemon::watch_atoms (src/client.rs, src/daemon.rs)
        verifies every Ed25519 signature before returning atoms
```

There is a second, model-agnostic path used by library consumers and tests: `UniversalBridge<D: Detector>` (`src/lib.rs`) accepts arbitrary `DetectorOutput` (Spatial, Sonic, Vision), builds an atom, applies `JfpBox`, and appends it to a `ProofChain`.

## Modules

| File | Responsibility | Key items |
|---|---|---|
| `src/lib.rs` | Core data model, atom identity, validation gate, proof chain | `Atom`, `AtomPayload` (`Vision`/`Spatial`/`Sonic`), `AtomMetadata`, `AtomAuth`, `JfpBox`, `UniversalBridge`, `ProofChain` |
| `src/signing.rs` | Sensor key loading/creation and Ed25519 signing/verification | `SensorKey::load_or_create`, `sign_atom`, `verify_atom_signature` |
| `src/capture.rs` | `ffmpeg` child process and frame reading | `Capture::open`, `next_frame`, `detect_camera` |
| `src/detector.rs` | Object detectors + preprocessing/NMS | `ObjectDetector` trait, `YoloDetector`, `MotionDetector` |
| `src/tracker.rs` | Greedy IoU multi-object tracker | `Tracker::update`, `TrackedDetection` |
| `src/gesture.rs` | Model-free wave/attention heuristic | `WaveDetector::update`, `GestureDetection` |
| `src/pipeline.rs` | Wires capture → detect → track → sign → gate → chain → hub (plus gesture branch) | `RunConfig`, `run`, `request_stop` |
| `src/setup.rs` | First-run bootstrap: data dir, model lookup/download with SHA-256, ffmpeg check, agent skill install | `resolve_model`, `download_default_model`, `install_skill`, `ffmpeg_available` |
| `src/daemon.rs` | Local socket hub and server-side client helpers | `AgentHub`, `Filter`, `query_latest`, `watch_atoms` |
| `src/client.rs` | Verified client query helper | `Query`, `query`, `verify` |
| `src/main.rs` | CLI; bare `jfp-sensor` starts the camera sensor | `setup`, `start`/`stop`/`status`, `run` (default), `latest`, `watch`, `sense`, `demo` |
| `vendor/jfp-contract` | JFP v5.4.0 text frame format | `JfpMessage` |
| `vendor/jfp-paradox-core` | SHA-256 JSONL proof logger | `ProofLogger` |
| `.agents/skills/jfp-sensor-sense/SKILL.md` | Agent skill describing how to start/query/verify the sensor | — |

## Atom contract

```json
{
  "atom_id": "<sha256 hex>",
  "timestamp": "2026-12-22T06:31:00Z",
  "payload": {
    "kind": "Vision",
    "data": {
      "camera_id": "cam-01",
      "frame_id": "cam-01:f-000042",
      "frame_sha256": "<sha256 hex of raw RGB24 frame>",
      "track_id": 7,
      "event": "appear | track_update",
      "label": "person",
      "bbox": [0.1, 0.2, 0.3, 0.8],
      "raw_score": 0.91,
      "detector_model": "yolov8n@sha256:<model sha256>"
    }
  },
  "metadata": { "confidence": 0.91, "source_id": "camera:cam-01", "noise": 0.0 },
  "auth": { "signature": "<128 hex>", "key_id": "<64 hex public key>" }
}
```

Rules that define atom identity:

- **Canonical unsigned bytes** = `serde_json::to_vec(&(timestamp, payload, metadata))`, i.e. a JSON array of those three fields in that order (`Atom::canonical_unsigned_bytes`).
- **`atom_id`** = hex SHA-256 of canonical unsigned bytes. It does **not** include `auth`, so re-signing does not change the atom ID.
- **`auth.signature`** = Ed25519 signature over the same canonical unsigned bytes.
- **`auth.key_id`** = hex-encoded 32-byte Ed25519 public key of the signing sensor key (self-declared; not pinned anywhere yet).
- `payload` is a serde tagged enum: `{"kind": "Vision"|"Spatial"|"Sonic", "data": {...}}`.
- `bbox` is normalized `[x1, y1, x2, y2]` in `[0, 1]` relative to the frame.
- `JfpBox::accept` enforces `metadata.confidence >= minimum_confidence`, non-empty `source_id`, non-empty hex signature. It does **not** verify the signature cryptographically; the pipeline signs before the gate, clients verify before use.
- `timestamp` is `Utc::now()` at frame read time (not the source PTS).

### Payload variants

- `VisionPayload` — used by the camera pipeline (fields above).
- `SpatialPayload` — `{ pos: [x,y,z], vector: [x,y,z], label }`, legacy/demo contract.
- `SonicPayload` — `{ sample_rate_hz, channels, window_size, hop_size, dominant_frequency_hz, rms, spectral_centroid_hz, event_label }`, no producer in this repo yet.

## Proof chain

Log format: one JSON object per line (`jfp-sensor-proof.jsonl` by default).

```json
{"event":"jfp_sensor_atom","atom_id":"...","timestamp":"...","source_id":"camera:cam-01","confidence":0.91,"source_count":3,"atom":{...},"counter":12,"prev_hash":"<previous entry_hash>","entry_hash":"<sha256>"}
```

- `entry_hash = sha256(prev_hash_hex + compact_json(record_without_entry_hash))` (`vendor/jfp-paradox-core/src/lib.rs:379`).
- First entry uses seed `prev_hash = "0" * 64`; `counter` starts at 0 and increments by 1.
- `ProofChain::new` (`src/lib.rs:294`) reads the last non-empty line and resumes `prev_hash` and `counter` from it.
- `append_atom` stores the full atom, increments a per-`source_id` counter, appends the line, then `fsync`s the log file.
- The chain is a local tamper-evident log, not an external anchor: there is no signed tip/checkpoint and no verifier command yet (see SEC-02/SEC-03 in the assessment).

## Socket protocol

Socket path: `--socket`, default `/tmp/jfp-sensor.sock`, mode `0600`. One JSON request per connection line; responses are one JSON line (for `latest`) or a stream of lines (for `watch`).

Request fields (all optional except `op`):

```json
{ "op": "latest", "seconds": 10.0, "label": "person", "camera": "cam-01", "min_confidence": 0.7 }
{ "op": "watch",  "label": "person", "camera": "cam-01", "min_confidence": 0.7 }
```

- `latest` → `{"ok": true, "atoms": [ ... ]}` filtered by timestamp window, `label`, `camera` (Vision payloads only), and `min_confidence`. The hub keeps the last 500 atoms in memory; older atoms are not served.
- `watch` → blocks; each matching newly published atom arrives as `{"event":"atom","atom":{...}}` until the client disconnects.
- Unknown `op` → `{"ok": false, "error": "unknown op: ..."}`.
- The hub trusts its own publisher: it does not verify atom signatures on publish. The **client** (`client::query`, `daemon::watch_atoms`) verifies each Ed25519 signature; `latest`/`sense` fail the whole query on a bad atom and `watch` drops the bad atom.
- Each connection gets its own thread; there is no connection limit and each `watch` subscriber has an unbounded queue (OPS-01/OPS-02).

## CLI

| Command | Purpose |
|---|---|
| *(no command)* | Starts the camera sensor: same as `run` with defaults (auto-detect camera, model auto-resolved or motion fallback) |
| `setup` | Check ffmpeg/camera, prepare/download the model once, install the agent skill into local harness dirs |
| `start` | Same options as `run`, but runs in the background; waits for the socket and prints pid/log/socket; state file + log in the data dir |
| `stop` | Stop the background sensor cleanly (removes state + socket, terminates `ffmpeg`) |
| `status` | Report whether the background sensor is running and its socket |
| `run` | Start capture → detect → track → sign → gate → chain → hub (foreground) |
| `latest` | Verified query of recent atoms (`json` default, `jfp`, `text`) |
| `sense` | Same verified query as `latest`, `text` default (explicit agent-facing command) |
| `watch` | Verified streaming of new atoms (`text` default) |
| `demo` | Emit one dummy Spatial atom to a temp proof log (explicit only) |

`run` auto-detects the first `/dev/video*` when `--source` is omitted. Detector choices: `yolo` (default; resolves `./models/yolov8n.onnx`, then the data dir, then a one-time SHA-256-verified download; falls back to `motion` when unavailable) and `motion` (no model). `--no-download` disables the automatic download.

By default `run`/`start` also enable the model-free wave heuristic: capture runs at `max(--fps, 8)` fps, detection runs every Nth frame at `--fps`, and an oscillating moving region emits a signed `VisionPayload` atom with `event: "wave"`, `label: "wave"`, `track_id: 0`, `detector_model: "motion-gesture@v1"`. Disable with `--no-gestures` (capture then runs at `--fps`). `SIGINT`/`SIGTERM` on `run` sets a stop flag, exits the loop cleanly, drops `AgentHub` (removes socket) and `Capture` (kills `ffmpeg`).

## Trust boundaries

1. **Camera / source** — untrusted input; detected and normalized into atoms; frames are discarded after processing.
2. **Sensor process** — owns `sensor.key` (mode 0600) and the proof log; signs atoms.
3. **Local socket** — same-user boundary via filesystem permissions (0600). Any same-user process can query or subscribe. There is no peer credential check.
4. **Agent / client** — verifies Ed25519 signatures, but currently trusts the key embedded in `auth.key_id` (no pinning, SEC-01).
5. **Proof log** — local file; tamper-evident by hash chain, but no external anchor and no verifier yet (SEC-02/SEC-03).

## Runtime and resources

- One process = one camera = one socket.
- Frames are held in memory only; no frame snapshots are written.
- Hub holds up to 500 atoms in a `VecDeque`.
- `ProofChain` grows without bound; `fsync` per accepted atom.
- Test suite: 28 tests (`cargo test --all-targets`): 24 unit, 2 signed-client tests, 2 end-to-end (`testdata/bus.mp4` with YOLO, synthetic wave clip with motion + gesture). E2E and capture tests skip silently when `testdata/bus.mp4`, `models/yolov8n.onnx`, or `ffmpeg` is missing.
