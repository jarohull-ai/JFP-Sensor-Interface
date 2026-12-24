# JFP-Sensor-Interface

<p align="center">
  <a href="https://github.com/jarohull-ai/JFP-Sensor-Interface/actions/workflows/ci.yml"><img src="https://github.com/jarohull-ai/JFP-Sensor-Interface/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <img src="https://img.shields.io/badge/tests-77%20passing-brightgreen" alt="Tests: 77 passing">
  <img src="https://img.shields.io/badge/Rust-2021-orange?logo=rust" alt="Rust 2021">
  <img src="https://img.shields.io/badge/license-PolyForm%20Noncommercial%201.0.0-blue" alt="License: PolyForm Noncommercial 1.0.0">
  <img src="https://img.shields.io/badge/MCP-stdio-purple" alt="MCP stdio">
  <img src="https://img.shields.io/badge/platform-Linux-lightgrey" alt="Platform: Linux">
  <img src="https://img.shields.io/badge/version-0.3.0-blue" alt="Version 0.3.0">
  <img src="https://img.shields.io/badge/gestures-13%20local%20ONNX-brightgreen" alt="13 local ONNX gestures">
  <img src="https://img.shields.io/badge/local--only-yes-brightgreen" alt="Local only">
  <img src="https://img.shields.io/badge/no%20cloud-yes-brightgreen" alt="No cloud">
  <img src="https://img.shields.io/badge/self--hosted-yes-brightgreen" alt="Self-hosted">
  <img src="https://img.shields.io/badge/Ed25519-signed-blueviolet" alt="Ed25519 signed atoms">
  <img src="https://img.shields.io/badge/no%20pixels-sent-informational" alt="No pixels sent">
  <img src="https://img.shields.io/badge/no%20LLMs-required-brightgreen" alt="No LLMs required">
  <img src="https://img.shields.io/badge/runtime-single%20binary%20%2B%20ffmpeg-blue" alt="Single binary + ffmpeg">
  <img src="https://img.shields.io/badge/no%20Docker-yes-brightgreen" alt="No Docker">
  <img src="https://img.shields.io/badge/no%20Python%20runtime-yes-brightgreen" alt="No Python runtime">
  <img src="https://img.shields.io/badge/proof%20chain-built--in%20SHA--256-blueviolet" alt="Built-in proof chain SHA-256">
  <img src="https://img.shields.io/badge/agent--ready-CLI%20%2B%20skill%20%2B%20MCP-purple" alt="Agent-ready: CLI + skill + MCP">
  <img src="https://img.shields.io/badge/zero--config-camera%20auto--detect-brightgreen" alt="Zero-config, camera auto-detect">
</p>

<p align="center">
  <img src="assets/powered-by-jfp.png" alt="Powered by JFP" width="360">
</p>

<p align="center">
  <img src="assets/demo.gif" alt="JFP Sensor Demo: 13 local gestures, Ed25519 signed atoms, Omarchy plugin" width="840">
</p>

**No hands on deck.** *Seen, not watched.*

Camera → signed typed atoms → agent & desktop actions. A single-binary local sensor for Linux laptops and desktops: `ffmpeg` reads frames from a camera, RTSP stream, or video file; YOLOv8n ONNX (or motion fallback) finds objects; an optional local MediaPipe 21-landmark ONNX hand detector recognizes 13 gestures; a tracker emits clean `appear` / throttled `track_update` / `disappear` lifecycles; every event becomes a JFP atom signed with Ed25519, cryptographically gated, logged to a `0600` SHA-256 proof chain (`jfp-sensor verify`), served over `$XDG_RUNTIME_DIR/jfp-sensor.sock` (CLI & MCP with `--key-id` pinning), and optionally triggers opt-in local desktop actions (`[[actions]]` in `config.toml`).

The agent never receives pixels. It receives verified atoms: what, where, when, from which camera, with what confidence, and a pointer to the frame hash.

> **Omarchy Desktop Plugin:** A standalone native Omarchy shell bar widget (`jarohull.jfp-sensor`) with live status `PopupCard`, gesture indicator, and `config.toml` controls is available at [`jarohull-ai/omarchy-jfp-sensor`](https://github.com/jarohull-ai/omarchy-jfp-sensor) (and mirrored in [`omarchy-plugin/`](omarchy-plugin/README.md)).

## Why one process instead of a stack

Instead of wiring separate containers, message brokers, Python services, and a database, `jfp-sensor` runs the whole pipeline in a single Rust binary (with `ffmpeg` spawned as a child process for capture):

`camera (/dev/video* / RTSP / file) → detector (YOLOv8n ONNX or motion) → IoU tracker → JfpBox confidence gate → Ed25519 signature → SHA-256 proof chain (fsync) → Unix socket → agent`

The same `jfp-sensor` binary also ships the agent-facing CLI (`latest`, `sense`, `watch`), the skill installer (`setup` → `jfp-sensor-sense`), and the read-only MCP stdio server (`jfp-sensor mcp`). One binary on disk, no Docker, no Python runtime, and no configuration file required to start (`/dev/video*` is auto-detected).

Current boundaries (explicitly):

- **One camera per process** — multi-camera aggregation is not built yet.
- **No ElderCare today** — fall, immobility, and heartbeat alarms are planned, not implemented.
- **Confidence is the raw detector score** — it is not a calibrated probability.
- **Frames are not saved** — only `frame_sha256` is recorded in the atom and proof chain; raw pixels are discarded after processing.

## What is in the box

| Module | What it does |
|---|---|
| `src/lib.rs` | `Atom`, `VisionPayload`, `JfpBox` cryptographic confidence + Ed25519 gate, `UniversalBridge`, `ProofChain` (`open()` fail-closed on corrupt tail, mode `0600`, `fsync`s full atom) |
| `src/signing.rs` | Atomic `0600` Ed25519 sensor key (`sensor.key`), `verify_atom_signature_with_key` (checks `atom_id`, signature, and optional pinned `--key-id`) |
| `src/verify.rs` | Streaming offline verifier (`jfp-sensor verify`) checking SHA-256 hash chain, sequential `counter`/`prev_hash`, `atom_id`, and Ed25519 signatures |
| `src/config.rs` | Optional `~/.config/jfp-sensor/config.toml` (`[sensor]`, `[thresholds]`, `[[actions]]`) + `init-config --profile observe\|desk-demo\|guard` |
| `src/actions.rs` | Opt-in local action runner (`exec` `argv` arrays without `sh -c`, per-rule cooldowns, zombie reaping, safe `JFP_*` env vars) |
| `src/capture.rs` | `ffmpeg` child process: `/dev/video*` (V4L2, numeric auto-detect), `rtsp://`, or video file → raw RGB24 frames |
| `src/detector.rs` | `YoloDetector` (YOLOv8n ONNX, 80 COCO classes, NMS) and `MotionDetector` (frame difference, no model) |
| `src/hands.rs` | Local ONNX MediaPipe Palm + HandPose (21 landmarks, 4 fps) recognizing 11 hand gestures (`open_palm`, `closed_fist`, `thumbs_up`, `thumbs_down`, `pointing_up`, `victory`, `finger_gun`, `swipe_left`, `swipe_right`, `move_up`, `move_down`) |
| `src/tracker.rs` | Greedy IoU tracker with `appear`, throttled `track_update` (motion delta or heartbeat), and `disappear` |
| `src/gesture.rs` | Model-free `wave` oscillation heuristic and calibrated `cover_lens` dark-frame privacy trigger |
| `src/pipeline.rs` | capture → detect → hands/gestures → track → sign → gate → proof chain → agent hub → opt-in actions |
| `src/setup.rs` | First-run bootstrap: data directory, SHA-256-verified ONNX downloads (YOLO + MediaPipe hands), agent skill install, ffmpeg check |
| `src/daemon.rs` | `$XDG_RUNTIME_DIR/jfp-sensor.sock` hub (`latest`, `watch`, `status`) with connection caps, request limits, timeouts, and bounded channels |
| `src/client.rs` | Signed-atom client with optional `--key-id` pinning (fail-closed) |
| `src/mcp.rs` | Read-only MCP stdio server (`sensor_sense`, `sensor_status` with `--key-id` verification) |
| `src/main.rs` | CLI: `setup`, `init-config`, `start`, `stop`, `status [--json]`, `run`, `latest`, `watch`, `sense`, `verify`, `mcp`, `demo` |
| `omarchy-plugin/` | Native Omarchy shell bar widget (`jarohull.jfp-sensor`, `en`/`pl`) |
| `assets/` | Project badge used in the README |
| `vendor/` | Vendored copies of `jfp-contract` and `jfp-paradox-core` so a fresh clone builds with no sibling repositories |

## Documentation

- [`AGENTS.md`](AGENTS.md) — start here: working rules, invariants, verification commands for agents and contributors.
- [`docs/VISION.md`](docs/VISION.md) — project assumptions: universal sensor by settings, near-term laptop/agent focus, ElderCare flagship, long-term domains.
- [`docs/PROFILES.md`](docs/PROFILES.md) — planned profiles and switches (laptop-agent default, eldercare, object-security, ...), simple-default requirements.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — modules, data flow, atom schema, proof-chain format, socket protocol.
- [`docs/TECHNICAL-ASSESSMENT.md`](docs/TECHNICAL-ASSESSMENT.md) — code review findings (`SEC-*`, `OPS-*`, `COR-*`, `DOC-*`, `APP-*`), strengths, gaps, open questions.
- [`docs/SECURITY.md`](docs/SECURITY.md) — trust model, known gaps, design rules.
- [`docs/ROADMAP.md`](docs/ROADMAP.md) — phased task backlog with acceptance criteria.

## Quick start

### Simplest start (recommended)

Prerequisites: Linux, a Rust toolchain, and `ffmpeg` (e.g. `sudo apt install ffmpeg`).

```bash
cd ~/Projects/JFP-Sensor-Interface

# 1. Install the `jfp-sensor` command once
cargo install --path .

# 2. Check the machine, fetch the detector model once, install the agent skill
jfp-sensor setup

# 3. Start the camera sensor in the background (no flags; /dev/video* is auto-detected)
jfp-sensor start
```

`jfp-sensor start` returns once the agent socket is ready and prints the socket path, log path, and query command; `jfp-sensor status` checks it and `jfp-sensor stop` shuts it down cleanly. Prefer `jfp-sensor start` (or `jfp-sensor` for a foreground run) after asking the owner — the camera is privacy-sensitive.

Ask your AI agent to look through the camera, or query it yourself from another terminal:

```bash
jfp-sensor sense --seconds 5 --format text

# Wave at the camera: the sensor emits a signed `wave` atom ("notice me")
jfp-sensor sense --seconds 5 --label wave --format text
jfp-sensor watch --label wave --format text
```

### Hand gestures, `config.toml`, and opt-in `[[actions]]`

`jfp-sensor` supports **13 live-verified gestures** on CPU (~60% of 1 core, ~115 MB RSS):
- **2 model-free gestures** (`motion-gesture@v1`): `wave` (attention oscillation) and `cover_lens` (hand over lens privacy trigger).
- **11 ONNX hand gestures** (`mediapipe-hands@v1`, enabled via `--hands` or `[sensor].hands = true`): `open_palm`, `closed_fist`, `thumbs_up`, `thumbs_down`, `pointing_up`, `victory`, `finger_gun` (1- or 2-finger), `swipe_left`, `swipe_right`, `move_up`, `move_down`.

Generate a starter config with commented desktop action recipes (`observe`, `desk-demo`, or `guard`):

```bash
jfp-sensor init-config --profile desk-demo
jfp-sensor start --hands
jfp-sensor status --json
jfp-sensor verify ~/.local/share/jfp-sensor/jfp-sensor-proof.jsonl --key-id <key_id>
```

Actions in `[[actions]]` are **strictly opt-in** (`actions_enabled = false` by default, `--no-actions` overrides), execute explicit `argv` arrays (no `sh -c`), enforce per-rule cooldowns, and pass event metadata safely via `JFP_LABEL`, `JFP_EVENT`, `JFP_CONFIDENCE`, `JFP_CAMERA_ID`, and `JFP_ATOM_ID`.

On first start the sensor downloads `yolov8n.onnx` (12.8 MB, SHA-256 verified) and, when `--hands` is enabled, the Apache-2.0 OpenCV Zoo MediaPipe Palm + HandPose ONNX models (~7.8 MB total, SHA-256 verified) into its data directory (`~/.local/share/jfp-sensor/models/`). If download is unavailable it falls back cleanly without crashing. `jfp-sensor setup` installs the agent skill into `~/.agents/skills/jfp-sensor-sense/` and links it into existing `~/.claude/skills`, `~/.codex/skills`, and `~/.hermes/skills` directories.

### Build and test from source

```bash
cd ~/Projects/JFP-Sensor-Interface

# 1. Build and run tests (OFFLINE for model tests if models/ and testdata/ are missing)
cargo test --all-targets

# 2. Optional: pre-fetch the detector model (otherwise `jfp-sensor` downloads it
#    on first start; 12.8 MB, YOLOv8n static 1x3x480x640, 80 COCO classes)
mkdir -p models testdata
curl -L -o models/yolov8n.onnx \
  https://huggingface.co/unileon-robotics/YOLO8-ONNX/resolve/main/yolov8n.onnx
# sha256: fa2c856b0effedce4f49fffd121f438247a64c8f633bf0e6d5e5960e869ccc5a

# 3. Optional demo footage for the e2e test (a still image turned into a 4 s, 2 fps clip)
curl -L -o testdata/bus.jpg \
  https://raw.githubusercontent.com/ultralytics/ultralytics/main/ultralytics/assets/bus.jpg
ffmpeg -y -loop 1 -i testdata/bus.jpg -t 4 -r 2 \
  -vf "scale=640:360:force_original_aspect_ratio=decrease,pad=640:360:(ow-iw)/2:(oh-ih)/2" \
  -pix_fmt yuv420p testdata/bus.mp4
```

### Run on a real camera

```bash
# Bare command: first /dev/video* device, defaults, model auto-resolved
jfp-sensor

# Explicit settings (kept for power users)
jfp-sensor run --source /dev/video0 --camera-id cam-01 \
  --fps 2 --min-confidence 0.5

# IP camera / CCTV over RTSP
jfp-sensor run --source rtsp://user:pass@192.168.1.50/stream1 \
  --camera-id cam-02 --fps 2 --min-confidence 0.5

# From a source checkout without installing: cargo run --release -- ...
cargo run --release -- run --source /dev/video0 --camera-id cam-01 --fps 2
```

`start` runs the same pipeline in the background (log and state in the sensor data directory, e.g. `~/.local/share/jfp-sensor/`); `run` keeps working in the foreground: it prints JFP frames to stdout, appends to `jfp-sensor-proof.jsonl`, and serves `/tmp/jfp-sensor.sock`. `Ctrl-C` / `SIGTERM` stops cleanly: the socket is removed and `ffmpeg` is terminated.

On a fresh clone, `vendor/` makes the crate self-contained; `models/` and `testdata/` are gitignored. The model is optional (auto-downloaded on first start, or motion fallback); `testdata/` is only needed for the e2e test. The installed binary name is `jfp-sensor`.

### Run on a video file (no camera attached)

```bash
# --loop repeats the file; --realtime plays at 2 fps wall-clock speed
cargo run --release -- run --source testdata/bus.mp4 --camera-id cam-test \
  --loop --realtime --fps 2 --min-confidence 0.5
```

### Run without a model (motion detector)

```bash
cargo run --release -- run --source /dev/video0 --detector motion --min-confidence 0.3
```

### Query from an agent

Any agent that can run a shell command can use the CLI. It reads atoms from the Unix socket and verifies each Ed25519 signature before printing.

```bash
# "What did the camera see in the last 5 seconds?"
jfp-sensor latest --seconds 5 --format text

# Only people, only this camera
jfp-sensor latest --seconds 10 --label person --camera cam-01 --format text

# Same verified query via the explicit `sense` command (default output: text)
jfp-sensor sense --seconds 10 --label person --camera cam-01

# Stream new atoms as they appear (Ctrl-C to stop)
jfp-sensor watch --label person --format text

# Machine-readable JSON (default for latest) or raw JFP v5.4.0 frames
jfp-sensor latest --seconds 5 --format json
jfp-sensor latest --seconds 5 --format jfp
```

### Use from an MCP client

`jfp-sensor mcp` runs a read-only Model Context Protocol server over stdio (newline-delimited JSON-RPC 2.0). It exposes two tools: `sensor_sense` (query recent verified atoms with optional `seconds`, `label`, `camera`, `min_confidence`) and `sensor_status`. It never returns pixels and never starts, stops, or reconfigures the camera; start the sensor separately with `jfp-sensor start`.

Example client config (Claude Desktop / Codex / Cursor style):

```json
{
  "mcpServers": {
    "jfp-sensor": {
      "command": "jfp-sensor",
      "args": ["mcp"]
    }
  }
}
```

Pass `--socket /path/to/sensor.sock` if the sensor uses a non-default socket. Stdout is reserved for protocol messages; diagnostics go to stderr.

From a source checkout without `cargo install`, prefix the same commands with `cargo run --release --`.

Example `--format text` line:

```
2026-12-21T14:52:03.123+00:00 cam-01 person appear track=7 conf=0.91 bbox=[0.128,0.302,0.221,0.804] frame=cam-01:f-000042 atom=4b1c...
```

An example atom (inside a `STATUS: ATOM` JFP frame or the JSON `atoms` array):

```json
{
  "atom_id": "4b1c…",
  "timestamp": "2026-12-21T14:52:03.123Z",
  "payload": {
    "kind": "Vision",
    "data": {
      "camera_id": "cam-01",
      "frame_id": "cam-01:f-000042",
      "frame_sha256": "…",
      "track_id": 7,
      "event": "appear",
      "label": "person",
      "bbox": [0.128, 0.302, 0.221, 0.804],
      "raw_score": 0.91,
      "detector_model": "yolov8n@sha256:…"
    }
  },
  "metadata": { "confidence": 0.91, "source_id": "camera:cam-01", "noise": 0.0 },
  "auth": { "signature": "…", "key_id": "…" }
}
```

`bbox` is normalized `[x1, y1, x2, y2]` in `[0, 1]` relative to the frame. `frame_sha256` is the SHA-256 of the raw RGB24 frame that produced the atom; the frame itself is **not** stored yet.

## What changed in the core

- `atom_id` is computed over `(timestamp, payload, metadata)` only — the signature does not feed the ID.
- `AtomAuth` now carries `key_id`; `auth.signature` is a real Ed25519 signature over the same canonical bytes that `atom_id` hashes. `verify_atom_signature` verifies it and rejects tampered atoms.
- `ProofChain::new` resumes `prev_hash` and `counter` from the last line of an existing log instead of restarting from the zero seed; `append_atom` includes the full atom and `fsync`s the log.
- `VisionPayload` was added to `AtomPayload`; existing `Spatial`/`Sonic` variants and the `UniversalBridge` are unchanged.
- First-run bootstrap (`src/setup.rs`): bare `jfp-sensor` starts the camera, resolves the model (`./models/`, data dir, or one-time SHA-256-verified download) with a motion fallback, and `jfp-sensor setup` checks ffmpeg/camera and installs the agent skill. The binary is now `jfp-sensor` (no more `jfp-sensor-interface` mismatch).
- Background controls: `start` / `stop` / `status` manage a background sensor with a pid/socket state file and log in the data directory; `SIGINT`/`SIGTERM` stop the pipeline cleanly (socket removed, no orphan `ffmpeg`).
- Wave attention: `src/gesture.rs` emits signed `wave` atoms (motion-oscillation heuristic, no extra model); enabled by default, disable with `--no-gestures`; agent queries `sense --label wave` or `watch --label wave`. Numbered camera detection sorts `/dev/videoN` numerically.
- 35 tests total (30 unit + 2 signed-client tests + 2 end-to-end + 1 MCP stdio test). The e2e tests run the pipeline on `testdata/bus.mp4` (YOLO, signatures, resumed chain, `bus`/`person` labels) and on a synthetic oscillating clip (motion detector + `wave` atom), and skip when `testdata/bus.mp4`, `models/yolov8n.onnx`, or `ffmpeg` are missing.
- Read-only MCP server (`jfp-sensor mcp`): stdio JSON-RPC 2.0, `sensor_sense` and `sensor_status` tools, no new dependencies, no camera control, no pixels.
- `jfp-sensor-sense` agent skill lives in `.agents/skills/jfp-sensor-sense/SKILL.md`; `jfp-sensor setup` installs it into `~/.agents/skills/` and links it into existing harness directories (`~/.claude/skills/`, `~/.codex/skills/`, `~/.hermes/skills/`).
- `latest`, `sense`, and `watch` all verify each atom's Ed25519 signature before printing; a bad signature fails the `latest`/`sense` query and is dropped by `watch`.

## Known limits (honest list)

- **Confidence is the detector score, not calibrated probability.** The 0.7 default gate is a policy threshold; it is not a calibrated decision. Per-label `[thresholds]` can be tuned in `config.toml`.
- **No evidence frames are stored.** The atom carries `frame_sha256` and `frame_id`, but the raw frame is discarded after processing. Storing a snapshot/TTL vault is a future step for real audit.
- **Single camera per process**; the socket hub is in-memory (last 500 atoms) and the proof log has no rotation or external anchor/checkpoint yet (`jfp-sensor verify` detects edits, missing lines, broken counters, and bad signatures, but cannot detect truncation at the tail without a signed checkpoint).
- **Linux only** (Unix socket in `$XDG_RUNTIME_DIR/jfp-sensor.sock`, `/dev/video*`, `ffmpeg` in `PATH`).
- **ONNX Runtime is downloaded at build time** by the `ort` crate (`download-binaries`); prebuilt Linux `x86_64` binaries are published via GitHub Releases.
- **YOLOv8n** is a small general-purpose COCO model; ElderCare alarms and zones are planned in [`docs/ROADMAP.md`](docs/ROADMAP.md), not implemented yet.

## Next steps

1. Store evidence (frame JPEG + hash, short TTL) and let the agent request a snapshot for a given `atom_id` through a separate, logged tool.
2. Calibrate detector scores on a small labeled set and report per-class thresholds; add abstain/`uncertain` atoms.
3. Pin the sensor public key in the agent config and sign periodic checkpoints of the proof chain.
4. Multi-camera: ONVIF metadata ingest, camera health atoms, and shared site coordinates.
5. Robot expansion later: add depth/3D payload and joint frame transforms on top of the same atom contract.

## Licensing

Dual-licensed, source-available:

- **Non-commercial use is free** under the [PolyForm Noncommercial License 1.0.0](LICENSE) — personal projects, research, evaluation, education, non-profit/public institutions, and companies using it for non-commercial purposes.
- **Commercial use requires a separate written commercial license** from the copyright holder — e-mail <jarohull@gmail.com>, see [COMMERCIAL.md](COMMERCIAL.md) for what counts as commercial and standard terms.
- **Version boundary:** this applies from `v0.2.0` (commit `c68ffb3`, 2026-12-22). The earlier `v0.1.0` (up to commit `1120b0c`) was MIT-licensed only for copies obtained before the transition — see [LICENSE-HISTORY.md](LICENSE-HISTORY.md). Vendored crates in `vendor/` remain MIT.
