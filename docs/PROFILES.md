# Profiles & Switches (planned configuration)

> **Status:** planning document. The profile system is **not implemented yet** — this file defines the intended switches and presets so agents can build toward them (T1.1 config, T1.17 profiles, APP-13). Current CLI flags and defaults are documented in the README and [ARCHITECTURE.md](./ARCHITECTURE.md). See [VISION.md](./VISION.md) for the product intent behind each profile.

## Concept

A **profile** is a named, documented preset of the same sensor engine:

- source(s) and capture settings,
- detector/model and thresholds,
- tracker/event state machine settings,
- zones/rules and health checks,
- alarm and notification policy,
- snapshot/evidence policy and retention,
- outputs (socket hub, JFP stdout, webhooks, etc.).

No profile is a separate binary or fork. The default profile is `laptop-agent`: simple, safe, private, useful out of the box. Professional profiles are additive switches and are labelled `implemented` / `planned` / `research` in documentation.

## Planned config shape (illustrative — not final schema)

```toml
# ~/.config/jfp-sensor/config.toml (planned, T1.1)
profile = "laptop-agent"          # default when omitted

[sensor]
source = "auto"                    # auto | /dev/video0 | rtsp://... | file
fps = 2
width = 640
height = 360

[detector]
kind = "yolo"                      # yolo | motion | future custom models
model = "models/yolov8n.onnx"
min_confidence = 0.7               # gate threshold; detector threshold separate (COR-04)

[trust]
trusted_keys = ["<sensor public key hex>"]   # SEC-01

[events]
state_machine = true               # appear / throttled update / disappear (APP-02)
emit_heartbeat_seconds = 10        # "all ok" confirmation atom when configured

[rules]
# zones, line crossings, dwell, custom conditions (APP-01)

[alarms]
# escalation ladder, acknowledgement/retry, contacts (APP-12)

[evidence]
snapshots_enabled = false          # opt-in (APP-03)
ttl_seconds = 3600
```

CLI flags override config values; config is validated and errors are explicit. Existing flags (`--source`, `--detector`, `--fps`, `--min-confidence`, `--trusted-key`, ...) remain valid.

## Profile catalog

| Profile | Purpose | Required switches | Status | Tasks |
|---|---|---|---|---|
| `laptop-agent` *(default)* | Laptop/PC/device webcam for agent tool/skill; simple start, verified atoms, gestures/attention | auto-camera, COCO or motion detector, skill/tool integration | Core available; wave attention implemented; stop gesture/config planned | APP-11, T1.15 |
| `eldercare` | 24/7 home care supervision: "all ok" heartbeat, fall/breathing/immobility alarms, escalation, consent + opt-in evidence | presence heartbeat, immobility timer, fall detector, respiration modality, alarm escalation, snapshot policy | Planned (flagship) | APP-12, T1.16 |
| `object-security` | Facility/object protection from webcam/RTSP/CCTV | zones, line crossing, dwell/loitering, tamper/health atoms, alarm | Planned | APP-01, APP-04 |
| `personal-protection` | Personal safety events (duress gesture, anomaly) | gesture/anomaly detection, alert escalation | Research | APP-11 |
| `robotics` | Robot perception events | depth/3D payload, transforms, obstacle events | Research | APP-08 + future payloads |
| `drone` | Lightweight onboard events | low-power detector, compact atoms, offline | Research | APP-08 |
| `audio` | Sound events (glass break, scream, alarms) | audio capture, `SonicPayload` features, gate/chain | Planned | APP-05 |
| `defense` *(restricted)* | Defense/security perception events only | same engine, strict legal/export/commercial constraints; no weapons/targeting | Not in scope | — |

## What makes a "professional sensor" under the simple default

The default `laptop-agent` setup already must ship a complete engine, not a stripped demo:

- verified Ed25519 atoms with identity pinning (SEC-01) — required for any profile;
- verifiable, anchored proof chain (SEC-02/SEC-03) — required for any profile;
- bounded resource usage, graceful shutdown, reconnect (OPS-01..03, OPS-05);
- real e2e in CI (OPS-07);
- deterministic preprocessing, model provenance (`detector_model` hash), normalized coordinates;
- simple first-run: clone/build → `run` → camera auto-detected → `sense`/`latest`/`watch` + skill/tool plugin.

Advanced profiles (ElderCare, security) add rules, state machines, health, alarms, evidence, and integrations on top of that base.

## Profile-specific requirements (acceptance-level)

### `laptop-agent` (default)
- Works after minimal setup; camera auto-detected; clear error when no camera.
- Agent tool/skill can start/stop/query/stream and verify atoms.
- Gesture/attention events (`wave` / "notice me", `stop` / "don't do that") are exposed as signed atoms, documented, and tested.
- No snapshots by default; local-only.

### `eldercare` (flagship)
- Consent notice and "assistive, non-medical, human-in-the-loop" disclaimer documented and surfaced.
- `emit_heartbeat_seconds`: periodic `status_ok` atom while person present and within normal activity; **missing heartbeat** is detectable by the consumer as an alarm condition.
- Immobility rule: person present, no movement > threshold seconds → alarm atom.
- Fall rule: fall event with confidence and evidence pointer; false-positive mitigation/delay configurable.
- Respiration rule: modality chosen (camera/audio/sensor fusion); abnormal/absent breathing → alarm.
- Alarm escalation: ordered contacts, retry, acknowledgement, local log; failure to deliver is loud.
- Opt-in snapshot/evidence with TTL and restrictive permissions.
- Never claim medical-device status or sole safety coverage.

### `object-security`
- Zones/line crossing/dwell/loitering atoms.
- Camera health atoms (frozen/covered/FPS drop/reconnect).
- Alarm policy/retention; multi-camera aggregator later (APP-07).

## Documentation duties for profiles

When a profile is implemented:

1. Update its row here (`status`, exact config keys, sample config).
2. Add a config example under `examples/` or `docs/profiles/<name>.md`.
3. Update `VISION.md` status labels, `ROADMAP.md` task, `TECHNICAL-ASSESSMENT.md` finding.
4. Add tests covering the profile's rules and negative/tamper cases.
5. If the profile is safety-relevant (eldercare), include the disclaimer and a manual verification checklist.
