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
# Start on the laptop camera (auto-detects /dev/video*; works with no flags)
jfp-sensor

# Same with explicit settings (kept for power users)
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

`jfp-sensor` (and `jfp-sensor run`) blocks in the foreground: start it in a background terminal/process when you need to query it, and stop it when the user asks. The agent socket is `/tmp/jfp-sensor.sock` by default.

On first start, if no local model is present, the sensor downloads `yolov8n.onnx` once (12.8 MB, SHA-256 verified) into its data directory, or falls back to the built-in motion detector when offline. `--no-download` disables the download; `--detector motion` skips the model entirely.

## Verification

- Every atom carries an Ed25519 signature in `auth.signature` with `auth.key_id` = public key hex.
- `latest` and `sense` reject the whole batch if any signature fails. `watch` drops unverified atoms.

## Notes

- Single camera per process; one process = one socket. Many agents can subscribe via `watch`.
- Requires `ffmpeg` in PATH (checked by `jfp-sensor setup`).
- Linux only (Unix socket, `/dev/video*`).
