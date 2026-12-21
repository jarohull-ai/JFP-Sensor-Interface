---
name: jfp-sensor-sense
description: Use the JFP-Sensor-Interface to turn a camera, CCTV stream, or video file into signed, confidence-gated JFP atoms that an agent can read without touching pixels. Use when the user asks to start/stop/query the sensor, check what the camera sees, stream atoms, verify signatures, or set up the laptop/PC camera pipeline.
---

# JFP Sensor Sense

Camera → signed typed atoms → agent. The agent never receives pixels; it receives atoms (what, where, when, from which camera, confidence, frame hash pointer) over a local Unix socket, each signed with Ed25519.

## Consent and safety

- A camera is a privacy-sensitive device. Only start `jfp-sensor run` on a camera the user owns or has explicit permission to use. Never run it silently in the background without telling the user.
- Tell the user which device/source is being used before starting.
- Do not store or transmit frames; only atoms are served. Frames are discarded after processing.

## Commands

```bash
# Start on the laptop camera (auto-detects /dev/video0 when --source is omitted)
jfp-sensor run --camera-id cam-01 --fps 2 --min-confidence 0.5

# Start on an explicit device / CCTV / file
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

## Verification

- Every atom carries an Ed25519 signature in `auth.signature` with `auth.key_id` = public key hex.
- `latest` and `sense` reject the whole batch if any signature fails. `watch` drops unverified atoms.
- `jfp-sensor-interface` binary name is `jfp-sensor-interface`; the `jfp-sensor` wrapper may not be installed — call the binary directly if needed.

## Notes

- Single camera per process; one process = one socket. Many agents can subscribe via `watch`.
- Requires `ffmpeg` in PATH and (for yolo) `models/yolov8n.onnx`.
- Linux only (Unix socket, `/dev/video*`).
