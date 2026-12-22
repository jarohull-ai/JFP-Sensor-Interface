---
name: jfp-sensor-sense
description: Use the JFP-Sensor-Interface to turn a camera, CCTV stream, or video file into signed, confidence-gated JFP atoms that an agent can read without touching pixels. Use when the user asks to start/stop/query the sensor, check what the camera sees, stream atoms, verify signatures, or set up the laptop/PC camera pipeline.
---

# JFP Sensor Sense

Camera → signed typed atoms → agent. The agent never receives pixels; it receives atoms (what, where, when, from which camera, confidence, frame hash pointer) over a local Unix socket, each signed with Ed25519.

## One-time setup

Run once on a new machine (checks ffmpeg/camera, prepares the model, installs this skill for agent harnesses):

```bash
jfp-sensor setup
```

If `jfp-sensor` is not installed yet, build it from the repository root with `cargo install --path .` (binary name: `jfp-sensor`).

## Consent and safety

- A camera is a privacy-sensitive device. Only start `jfp-sensor` on a camera the user owns or has explicit permission to use. Never run it silently in the background without telling the user.
- Tell the user which device/source is being used before starting.
- Do not store or transmit frames; only atoms are served. Frames are discarded after processing.

## Commands

```bash
# Start the sensor in the background (prints pid, socket and log path)
jfp-sensor start --source /dev/video0 --camera-id cam-01
jfp-sensor status
jfp-sensor stop

# Or run in the foreground (auto-detects /dev/video*; works with no flags)
jfp-sensor

# Explicit settings (kept for power users)
jfp-sensor run --camera-id cam-01 --fps 2 --min-confidence 0.5
jfp-sensor run --source /dev/video0 --camera-id cam-01 --fps 2
jfp-sensor run --source rtsp://user:pass@192.168.1.50/stream1 --camera-id cam-02 --fps 2
jfp-sensor run --source testdata/bus.mp4 --camera-id cam-test --loop --realtime --fps 2

# Query recent atoms (signatures verified before printing)
jfp-sensor latest --seconds 5 --format text
jfp-sensor latest --seconds 10 --label person --camera cam-01 --format json
jfp-sensor sense  --seconds 5 --format text   # explicit verify-everything path

# Stream new atoms (Ctrl-C to stop)
jfp-sensor watch --label person --format text
```

`jfp-sensor start` backgrounds the same pipeline as `run`, writes a state file and log in the sensor data directory, and returns once the socket is ready (or reports the startup error from the log). Use `jfp-sensor status` to check it and `jfp-sensor stop` to stop it cleanly (socket removed, ffmpeg stopped). `jfp-sensor` and `jfp-sensor run` block in the foreground. The agent socket is `/tmp/jfp-sensor.sock` by default. Always tell the user before starting the camera, and stop the sensor when the user asks.

On first start, if no local model is present, the sensor downloads `yolov8n.onnx` once (12.8 MB, SHA-256 verified) into its data directory, or falls back to the built-in motion detector when offline. `--no-download` disables the download; `--detector motion` skips the model entirely.

## Human ↔ agent attention (wave)

The sensor runs a lightweight motion heuristic by default (capture at 8 fps, detection at `--fps`) and emits a signed atom with `event: "wave"`, `label: "wave"`, `detector_model: "motion-gesture@v1"` when a moving region oscillates left-right (a hand wave). It is a hint, not a calibrated gesture classifier: whole-frame lighting changes and linear movement are ignored, but false positives/negatives are possible.

- Ask for attention: `jfp-sensor sense --seconds 5 --label wave --format text` (or `latest --label wave`).
- Wait for a wave: `jfp-sensor watch --label wave --format text`.
- When the user waves in front of the camera, treat the `wave` atom as "notice me" and respond; when the user mentions "stop / don't do that", note that a dedicated stop-gesture classifier is not implemented yet (only `wave` is emitted).
- Disable the heuristic with `--no-gestures` (or `jfp-sensor start --no-gestures`) to save CPU.

## Verification

- Every atom carries an Ed25519 signature in `auth.signature` with `auth.key_id` = public key hex.
- `latest` and `sense` reject the whole batch if any signature fails. `watch` drops unverified atoms.

## MCP client

If the agent harness speaks MCP, run the read-only stdio server instead of shelling out:

```bash
jfp-sensor mcp
```

Tools: `sensor_sense` (`seconds`, `label`, `camera`, `min_confidence`; returns verified atom lines, never pixels) and `sensor_status`. The MCP server cannot start, stop, or reconfigure the camera — the user still starts it with `jfp-sensor start`.

## Notes

- Single camera per process; one process = one socket. Many agents can subscribe via `watch`.
- Requires `ffmpeg` in PATH (checked by `jfp-sensor setup`).
- Linux only (Unix socket, `/dev/video*`).
