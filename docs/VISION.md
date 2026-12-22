# Project Vision & Assumptions

This document captures the owner's long-term intent for JFP-Sensor-Interface. It explains **why** the project exists, what "universal sensor" means in practice, and which directions are near-term focus versus future phases. It is a direction document, not a commitment to ship every item listed here.

For implementation status and known gaps see [TECHNICAL-ASSESSMENT.md](./TECHNICAL-ASSESSMENT.md); for the task list see [ROADMAP.md](./ROADMAP.md); for planned settings/profile presets see [PROFILES.md](./PROFILES.md).

---

## 1. Universal sensor principle

**One core engine, many profiles.**

- A new user downloads the repository and gets a **working webcam sensor for their agent** with very simple setup: start the sensor (the camera is auto-detected), load the skill/tool, and the agent can query or subscribe to events. No model training, no cloud account, no GPU required.
- The same binary is **not a toy or a stripped demo**. Under the simple default it is a complete, professional perception engine: capture → detector → tracker → signed atom → confidence gate → proof chain → hub → verified client.
- Everything beyond that is **configuration**: detectors, models, sensors, zones, rules, event state machines, health checks, alarms, retention, integrations. Profiles/presets turn the same engine into specialised tools — see [PROFILES.md](./PROFILES.md).
- Defaults must be safe and private; advanced capabilities must be explicit switches, documented so a newcomer can discover them and an operator can rely on them.

**Litmus test for any feature:** if a user clones the repo and starts the camera, is it useful immediately? And can an operator enable a professional profile only through documented settings, without forking the code?

## 2. Near-term focus (now → Phase 1)

**A laptop / desktop / device camera that acts as an agent's eyes.**

- Source: laptop/PC webcam (auto-detected `/dev/video*`), with a simple config path; file/RTSP continue to work for tests and demos.
- Agent integration: the `jfp-sensor-sense` skill / tool plugin — the agent asks "what do you see", receives verified atoms, never pixels.
- Simple human ↔ agent interaction through the camera, for example:
  - user waves → agent notices (`attention` / `gesture` event, "zauważ mnie");
  - user gestures "stop / don't do that" → agent reacts (pauses an action, stops a plan);
  - agent uses presence/absence as context for conversation/automation.
- Current implementation covers capture, YOLO/motion detection, tracking, signing, proof chain, verified queries, first-run setup (`jfp-sensor setup`, model auto-download with motion fallback, skill install, bare `jfp-sensor` starts the camera), background control (`start`/`stop`/`status`), and wave attention (`wave` atoms from a motion heuristic; skill updated). **Not yet implemented:** stop gesture, calibrated gesture interaction loop, config file/profiles, ElderCare heartbeat/fall/immobility alarms, packaged installers (see APP-11, APP-12, APP-13, APP-14, T1.1, T1.15).

## 3. Flagship next step: 24/7 care supervision ("ElderCare")

The most valuable near-term development is **monitoring a person at home — for example an elderly person sitting on a couch who needs round-the-clock care**.

**Intended behaviour:**

1. **Normal state:** the person is present and active as expected. The system emits periodic, low-noise **confirmation/heartbeat atoms** ("all ok", e.g. `status_ok` / `presence_ok` every N seconds) so the agent/caregiver knows the sensor is alive and the person is fine. The default stream is calm, not an alarm feed.
2. **Anomaly state:** the person **falls**, **stops breathing / respiration abnormal**, or **does not move for longer than a threshold** → the sensor emits an **alarm event atom** (with timestamp, camera, evidence pointer, confidence) and triggers **notification/escalation** to the configured contacts (family, caregiver, institution/emergency service), with acknowledgement/retry so an alarm is not silently lost.
3. **Escalation ladder:** local alert → primary contact → secondary contact → institution/emergency, all configurable; log every step in the proof chain.
4. **Privacy and consent:** the monitored person (or legal guardian) must consent; pixels stay local; snapshots/evidence are **opt-in** (needed to verify an alarm, but must be documented, protected, and expire); no cloud by default.

**Honest status and safety requirements:**

- **No fall, breathing, or immobility detection exists in the code yet.** Today there is only object detection, a coarse motion fallback, and per-frame tracking. APP-12 tracks this work.
- Fall detection needs pose/body-orientation or temporal heuristics (not COCO bounding boxes alone).
- Breathing/respiration needs an appropriate modality — high-resolution vision of chest movement, audio, or a dedicated sensor (radar/mattress) via sensor fusion (APP-05/APP-06); modality is an open product decision.
- Immobility timeout can reuse tracking + state machine (APP-02/COR-06) + a rule engine (APP-01).
- **Not a medical device / not a substitute for emergency services.** Alarm delivery over consumer networks cannot be guaranteed; the system must fail loud (sensor offline / no heartbeat is itself an alarm condition), be tested before reliance, and keep a human in the loop. This disclaimer must be visible in the ElderCare profile docs and UI output.

## 4. Long-term application directions (profiles, later phases)

These are **directions**, not current scope. All are configurations/profiles over the same atom engine. Status labels: implemented / planned / research / restricted.

| Domain | Profile (planned) | Key switches / capabilities | Status |
|---|---|---|---|
| Laptop/PC agent perception | `laptop-agent` (default) | Webcam auto-detect, COCO objects, motion fallback, skill/tool integration, gesture/attention events | Core works; wave attention implemented; stop gesture/config planned |
| Elderly / home care | `eldercare` | Presence heartbeat, immobility timer, fall detection, breathing/respiration, alarm escalation, opt-in snapshots | Planned (flagship) |
| Object / facility protection | `object-security` | RTSP/CCTV, zones, line crossing, dwell/loitering, tamper/health atoms, alerts | Planned |
| Personal protection | `personal-protection` | Duress gestures, anomaly events, local alert, (future) wearable/phone sources | Research |
| Robotics | `robotics` | Depth/3D payload, coordinate transforms, obstacle/object events | Research |
| Drones / UAV | `drone` | Lightweight onboard events, low-power detector, no cloud | Research |
| Audio / environment | `audio` | Glass break, scream, alarm tones via `SonicPayload` | Planned (APP-05) |
| Defense / military | `defense` *(restricted)* | Perception-only events (object/zone/health), no autonomous targeting or weapons control; subject to applicable law/export rules and a separate commercial agreement | Not in current scope |

**Boundaries for military/defense use:** the project provides perception events only; it is not a weapon system and must not be used for autonomous targeting. Such use requires a commercial license, may be restricted by law/export controls, and is not part of the near-term roadmap.

## 5. Product principles

1. **Simple by default, professional under the hood.** One command → camera runs; full engine always present; advanced features via documented switches.
2. **Agent-first interface.** Atoms (what/where/when/confidence/pointer) over a local socket; agent never needs pixels, GPU, or a VLM.
3. **Privacy by default.** Frames stay in RAM; snapshots/evidence are opt-in and expire; local-only unless explicitly configured otherwise.
4. **Trust is explicit.** Signatures are verified; identity must be pinned (SEC-01); audit logs must be verifiable and anchored (SEC-02/SEC-03). "Certified atom" requires these.
5. **Fail loud, fail safe.** No silent chain reset, no silent loss of an alarm, no silent test skips in CI. For safety-related profiles, absence of heartbeat is an alarm.
6. **Documented switches.** Every profile, setting, and limitation appears in docs with status (`implemented` / `planned` / `research`) and acceptance criteria.
7. **Deterministic and testable.** Each new event type/rule gets tests; safety-critical features get negative/tamper tests and a manual verification checklist.
8. **Honest scope.** Near-term focus is the laptop camera + agent + ElderCare foundations; everything else is later phases.

## 6. How this maps to the roadmap

| Vision item | Tasks / findings |
|---|---|
| Simple setup, config, profiles | T1.1 (config TOML), T1.17 (profiles), APP-13 |
| Laptop camera + agent interaction | APP-11, T1.15 (gesture/attention events), existing skill + CLI |
| ElderCare MVP | APP-12, T1.16; depends on APP-01 (rules/zones), APP-02 (state machine), APP-03 (snapshots), APP-04 (health), OPS-03 (reconnect) |
| Object/facility protection | APP-01, APP-04, APP-07 (multi-camera aggregator) |
| Audio / fusion | APP-05, APP-06 |
| Custom models / robotics / drones | APP-08, future depth/pose payloads |
| Trust hardening before any safety-critical use | SEC-01..04, OPS-01..03, OPS-07 |

## 7. Open product decisions

1. **ElderCare breathing detection modality:** high-res camera (chest motion), audio, or fusion with a dedicated sensor (radar/mattress/PIR)? Affects profile config and cost.
2. **Alarm delivery channels:** webhook/local siren/Telegram/SMS/e-mail — which integrations are acceptable for the first release, and what acknowledgement/retry semantics?
3. **Snapshots for evidence:** confirm opt-in snapshot storage with TTL is the intended design (recommended for verifying alarms).
4. **Regulatory positioning:** explicitly "assistive, non-medical, human-in-the-loop" — confirm no medical-device claims; document disclaimers in the ElderCare profile.
5. **When to productise `object-security`:** after ElderCare MVP or in parallel once zones/alarms exist?
