# Roadmap & Task Backlog

Working checklist for agents and contributors. Each task maps to a finding ID in [TECHNICAL-ASSESSMENT.md](./TECHNICAL-ASSESSMENT.md) (evidence, impact, fix direction) and to the trust rules in [SECURITY.md](./SECURITY.md).

**How to use:**
1. Pick the next unchecked task in the lowest incomplete phase (unless the owner prioritizes otherwise).
2. Read the linked finding in `docs/TECHNICAL-ASSESSMENT.md` and the relevant section of `docs/ARCHITECTURE.md`.
3. Write/update the failing test first where practical.
4. Implement, run the verification commands from `AGENTS.md`.
5. Update both this checklist (`[ ]` → `[x]`) and the finding status (with commit hash).

Status: `[ ]` open · `[~]` in progress · `[x]` done.

**Product direction:** see [VISION.md](./VISION.md) and [PROFILES.md](./PROFILES.md). Near-term owner focus: (1) laptop/PC camera as an agent tool with simple setup and human↔agent attention/gesture interaction; (2) ElderCare 24/7 monitoring (heartbeat "all ok", fall / breathing / immobility alarms, escalation) as the flagship. Broader domains (object security, personal protection, robotics, drones, defense) are future profiles — document switches, don't build yet.

---

## Phase 0 — Hardening (make "certified atom" true)

| Status | Task | Finding | Acceptance (must be testable) | Likely files |
|---|---|---|---|---|
| [x] | **T0.1** `--key-id` / key pinning for `latest`, `sense`, `watch`, `mcp` | SEC-01 | done 2026-12-22 (`7dde1c1`): `--key-id` wired across `signing`, `client`, `daemon`, `mcp`, and CLI; `atom_id` verified against canonical bytes; tests cover matching/mismatched/tampered keys | `src/signing.rs`, `src/client.rs`, `src/daemon.rs`, `src/mcp.rs`, `src/main.rs` |
| [x] | **T0.2** `jfp-sensor verify <log>` — recompute chain, check `counter`/`prev_hash`, verify atom signatures | SEC-02 | done 2026-12-22 (`a48897b`, float_roundtrip fix `3b9acb8`): streams JSONL, recomputes SHA-256 `entry_hash`, checks sequential `counter`/`prev_hash`, verifies `atom_id` + Ed25519 signatures (with optional `--key-id`), non-zero exit on tamper; unit + CLI + YOLO float regression tests | `src/verify.rs`, `src/lib.rs`, `src/main.rs`, `Cargo.toml` |
| [ ] | **T0.3** Signed tip/checkpoint for proof chain | SEC-02 | Truncated suffix is detected when a checkpoint exists; format documented; tests | `src/lib.rs`, `src/signing.rs` |
| [x] | **T0.4** Fail-closed `ProofChain::open` on corrupt/unparseable tail | SEC-03 | done 2026-12-22 (`7dde1c1`): `ProofChain::open` used by `pipeline::run` fails closed on truncated/corrupt tail; valid log resumes; unit test added | `src/lib.rs`, `src/pipeline.rs` |
| [x] | **T0.5** Gate verifies signatures or is renamed/split (`JfpBox` vs `VerifiedGate`) | SEC-04 | done 2026-12-22: `Atom::validate` / `JfpBox::accept` verifies Ed25519 signature + `atom_id`; `UniversalBridge` rejects forged signatures without writing to proof log; regression tests added | `src/lib.rs`, `src/signing.rs`, `src/main.rs` |
| [ ] | **T0.6** `REQUIRE_E2E=1` hard-fails when model/clip/ffmpeg missing; CI job sets it | OPS-07 | Local default stays convenient; CI fails if e2e skipped | `tests/e2e.rs`, `src/detector.rs`, `tests/*`, `.github/workflows/` |
| [ ] | **T0.7** Update or archive stale reports | DOC-01 | `reports/*` no longer contradict current code | `reports/executive_summary.md`, `reports/initialization.md` |
| [x] | **T0.8** Remove `Cargo.lock` from `.gitignore` (keep tracked) | DOC-02 | done 2026-12-22: `Cargo.lock` removed from `.gitignore`; lockfile tracked | `.gitignore` |
| [x] | **T0.9** Decide vendored license policy (keep MIT vs relicense upstream + re-vendor) | DOC-04 | `COMMERCIAL.md` matches owner decision | `COMMERCIAL.md`, `vendor/` — decision 2026-12-22: keep vendor MIT, root code PolyForm NC, documented in `NOTICE` |
| [x] | **T0.10** `cargo fmt --all` once (exclude vendor if needed) + format check in CI | DOC-06 | `cargo fmt --all -- --check` exits 0 | `src/`, `tests/`, `rustfmt.toml`, CI — done 2026-12-22: formatted `src/`, `tests/` and whitespace-only reformat of the two `vendor/jfp-paradox-core` files (kept vendor in the gate; `rustfmt.toml` `ignore` is nightly-only); `.github/workflows/ci.yml` runs fmt/clippy/tests |

**Phase 0 exit criteria:** key pinning works, chain verifier + truncation detection exist, corrupt tail fails closed, gate cannot log forged atoms, CI exercises real e2e.

---

## Phase 1 — Product (event system)

| Status | Task | Finding | Acceptance | Likely files |
|---|---|---|---|---|
| [x] | **T1.1** Config file (TOML) for source, detector, thresholds, zones, retention | — | done 2026-12-22: optional `~/.config/jfp-sensor/config.toml` (`[sensor]` + `[thresholds]`), CLI flags always override, strict validation, `init-config` starter templates, tests | `src/config.rs`, `src/main.rs`, `src/pipeline.rs` |
| [ ] | **T1.2** Zones + rules: `zone_enter`, `zone_exit`, `dwell`, `line_cross` | APP-01 | Synthetic clip + zone config emits events with zone id and timestamps; edge-case tests | new `src/zones.rs`/`src/rules.rs`, `src/pipeline.rs`, `src/lib.rs` |
| [x] | **T1.3** Event state machine: `appear` / throttled `track_update` / `disappear`, min duration, hysteresis | APP-02, COR-06 | done 2026-12-22 (`81e99db` + `heartbeat_seconds`): pre-tracker confidence filtering, `appear`, motion/heartbeat-throttled `track_update`, `disappear` after `max_age`; unit tests + live camera verification | `src/tracker.rs`, `src/pipeline.rs` |
| [ ] | **T1.4** Opt-in evidence snapshot (JPEG + hash, TTL, lookup by `atom_id`) | APP-03 | Disabled by default; snapshot verifies against stored hash; expires; tests; SECURITY.md updated | new `src/snapshots.rs`, `src/pipeline.rs`, `src/daemon.rs`, `src/main.rs` |
| [ ] | **T1.5** RTSP reconnect with backoff + timeouts | OPS-03 | Simulated drop reconnects and resumes atoms; clean shutdown | `src/capture.rs`, `src/pipeline.rs` |
| [ ] | **T1.6** Source PTS timestamps (carry media time + receive time) | COR-01 | File playback atoms carry monotonically increasing media timestamps; tests | `src/capture.rs`, `src/lib.rs` |
| [~] | **T1.7** Numeric camera detection; prefer capture-capable V4L2 nodes | COR-02 | Numeric sort + unit test done 2026-12-22 (`/dev/video2` before `/dev/video10`); V4L2 capture-capability preference and `--camera-index` remain; docs note how to choose explicitly | `src/capture.rs` |
| [ ] | **T1.8** Confidence calibration / per-class thresholds; noise field honest or removed | COR-03, COR-04 | Calibration note; thresholds configurable; no hardcoded mismatch | `src/detector.rs`, `src/pipeline.rs`, docs |
| [x] | **T1.9** Bounded `watch` queues + subscriber disconnect policy | OPS-01 | done 2026-12-22 (`7dde1c1`): `sync_channel(256)` + `try_send` disconnects lagging subscribers instead of growing memory | `src/daemon.rs` |
| [x] | **T1.10** Connection cap + idle timeouts on socket | OPS-02 | done 2026-12-22 (`7dde1c1`): `MAX_CONNECTIONS=64`, `MAX_REQUEST_BYTES=64 KiB`, 5s I/O timeouts; oversized request test added | `src/daemon.rs` |
| [x] | **T1.11** SIGTERM/SIGINT graceful shutdown (remove socket, kill ffmpeg) | OPS-05 | done 2026-12-22: signal handler sets stop flag; loop exits, `AgentHub`/`Capture` drop remove socket and kill ffmpeg; `start`/`stop` kills the process group and stale children; manual check: clean exit, no orphan ffmpeg, socket removed | `src/main.rs`, `src/pipeline.rs`, `src/daemon.rs`, `src/capture.rs` |
| [x] | **T1.12** Move socket default to `$XDG_RUNTIME_DIR`; consider peer creds | SEC-06 | done 2026-12-22: default socket resolves to `$XDG_RUNTIME_DIR/jfp-sensor.sock` with `/tmp/jfp-sensor.sock` fallback (mode `0600`) across CLI and MCP; unit test | `src/client.rs`, `src/daemon.rs`, `src/main.rs`, `src/mcp.rs` |
| [ ] | **T1.13** RTSP credential handling: warn/redact; avoid argv exposure where feasible | SEC-05 | Password absent from `ps` or documented mitigation; redaction test | `src/capture.rs` |
| [x] | **T1.14** Proof log mode `0600` | SEC-08 | done 2026-12-22 (`81e99db`): newly created proof logs are created with mode `0600` on Unix; unit test | `src/lib.rs` |
| [~] | **T1.15** Agent interaction events: attention/wave ("notice me") and stop gesture ("don't do that") as signed atoms + skill/tool flow | APP-11 | Partial 2026-12-22 (`3b9acb8`, `81e99db`): `WaveDetector` with `MIN_MOTION_CELLS`, area-scaled confidence, and `span_x > span_y * 1.2` stand/sit guard; skill + `--no-gestures`. Remaining: dedicated stop gesture, sensitivity config, agent reaction loop | `src/gesture.rs`, `src/pipeline.rs`, `.agents/skills/jfp-sensor-sense/SKILL.md` |
| [ ] | **T1.16** ElderCare MVP: heartbeat `status_ok` atoms, immobility timer, fall rule, respiration rule (modality per VISION §7), alarm escalation with retry/ack, opt-in snapshot, consent + non-medical disclaimer | APP-12 | Scripted scenarios emit heartbeat / immobility / fall / missing-heartbeat alarm; mock escalation endpoint retry+ack; docs + disclaimer; negative tests | new `src/eldercare.rs`/rules, `src/pipeline.rs`, notification adapter, `docs/profiles/eldercare.md` |
| [x] | **T1.17** Profile/preset system (`--profile`, config TOML, precedence + validation) | APP-13 | done 2026-12-22: `jfp-sensor init-config --profile observe|desk-demo|guard [--force]` generates validated TOML presets; zero-config default preserved; CLI overrides config; tests | `src/config.rs`, `src/main.rs` |
| [x] | **T1.18** First-run layperson UX: bare `jfp-sensor` starts the camera, model auto-download with SHA-256 + motion fallback, `jfp-sensor setup` (ffmpeg/camera check + agent skill install), friendly startup/error text, RTSP credential redaction in logs, binary renamed to `jfp-sensor` | APP-14, COR-10 | done 2026-12-22: unit tests for data dir/model lookup/skill install/redaction; manual first-run check; e2e green | `src/setup.rs`, `src/main.rs`, `src/pipeline.rs`, `src/capture.rs`, `Cargo.toml`, `SKILL.md`, README |
| [x] | **T1.19** Background service controls: `start` / `stop` / `status`, pid+socket state file and log in data dir, process-group shutdown with stale-child cleanup | APP-14, OPS-05 | done 2026-12-22: manual `start` → `status` → query → duplicate-start guard → `stop`; socket/state removed, no orphan ffmpeg | `src/main.rs`, `src/pipeline.rs` |

**Phase 1 exit criteria:** simple default laptop→agent sensor works out of the box (capture + verified atoms + `start`/`stop`/`status` + wave attention done; remaining: stop gesture, profiles/config, ElderCare); profiles/config documented and validated; events/state machine/zones/rules; ElderCare MVP alarms proven by tests and not reliant on unpinned keys/unverifiable logs.

---

## Phase 2 — Scale & quality

| Status | Task | Finding | Acceptance | Likely files |
|---|---|---|---|---|
| [ ] | **T2.1** Camera health atoms: frozen stream, covered lens, FPS drop, reconnect/recovery | APP-04 | Synthetic frozen/dark frames emit health events; documented payload | `src/capture.rs`, `src/pipeline.rs`, `src/lib.rs` |
| [ ] | **T2.2** Multi-camera aggregator (one hub, camera registry, shared timebase) | APP-07 | Two cameras on one socket with filters; one camera failure isolated | new crate/module, `src/daemon.rs`, README |
| [ ] | **T2.3** Custom ONNX models: label loading (sidecar/metadata), input shape config | APP-08, COR-09 | Custom N-class model produces correct labels; test | `src/detector.rs`, `src/pipeline.rs`, docs |
| [ ] | **T2.4** Tracker upgrade (Kalman/ByteTrack-style, class-aware, ID persistence option) | COR-05 | Crossing test keeps identities; behavior documented | `src/tracker.rs` |
| [ ] | **T2.5** Versioned atom schema + migration/verifier support | COR-08 | Old/new logs parse; version field documented | `src/lib.rs`, verifier, docs |
| [ ] | **T2.6** Metrics/health endpoint + structured logs | OPS-04 | Counters exposed without debugger; fields documented | `src/pipeline.rs`, `src/daemon.rs`, `src/main.rs` |
| [ ] | **T2.7** Proof log rotation + retention + batch fsync option | OPS-06 | Rotation preserves chain; verifier follows; configurable retention | `src/lib.rs`, verifier, config |
| [ ] | **T2.8** `latest` truncation flag + consistent camera filter semantics | COR-07 | Response says truncated; filter tests; docs | `src/daemon.rs`, `src/client.rs` |
| [x] | **T2.9** Bare invocation policy | COR-10 | done 2026-12-22: bare `jfp-sensor` starts the camera sensor (simple default); `demo` explicit; help still via `--help` | `src/main.rs` |
| [ ] | **T2.10** Key rotation / revocation procedure | SEC-07 | Documented; verifier honors revoked/retired keys; test | `src/signing.rs`, config, docs |
| [ ] | **T2.11** Vendor drift check (CI or script) | DOC-05 | Drift vs pinned upstream reported | `scripts/`, CI |

---

## Phase 3 — Ecosystem

| Status | Task | Finding | Acceptance | Likely files |
|---|---|---|---|---|
| [ ] | **T3.1** Audio pipeline → `SonicPayload` atoms (3 RAM-only switches: `events`, `wake-word`, `gated-stt`; see notes below) | APP-05 | Generated tone yields correct dominant frequency atom; RAM-only PCM (no disk recording); e2e | new `src/audio.rs`, `src/pipeline.rs` |
| [ ] | **T3.2** Sensor fusion adapter(s) (file, MQTT, HTTP, PIR/door) | APP-06 | Non-camera source produces signed atoms through hub; docs | adapters, `src/lib.rs` |
| [ ] | **T3.3** Replay from verified proof log | APP-09 | Replay reproduces atoms in order; tampered log rejected | new code in `src/main.rs`/`src/lib.rs` |
| [ ] | **T3.4** Integration examples/recipes (presence, zone alert, occupancy, robot obstacle) | APP-10 | `examples/` with runnable consumer scripts + docs | `examples/`, README |
| [ ] | **T3.5** Publish `jfp-contract` / `jfp-paradox-core` or formalize vendoring | DOC-05 | Fresh clone + publish story documented | `Cargo.toml`, docs |

---

## Backlog notes

- **Future desktop / Omarchy gesture control (design note, separate plugin — not scheduled yet):** keep `jfp-sensor` itself a neutral, OS-agnostic atom engine; an optional desktop plugin (e.g. Omarchy shell bar widget + popup + Hyprland keybindings) consumes `status --json` / `watch` and lets each user map gestures to their own actions in config (no hardcoded desktop actions):
  - **Visual wake-word gate (anti-Midas-Touch):** directional gestures stay disarmed during normal desk work; a `wave` atom opens a short configurable arming window (e.g. 5 s, indicated on the bar) that accepts one gesture command and then disarms again.
  - **Planned simple gesture vocabulary (future ONNX hand-landmarks detector + low-light check):** `swipe_left` / `swipe_right` (e.g. switch Hyprland workspaces `e+1`/`e-1`), `raise_slow` / `lower_slow` (e.g. volume or brightness), `open_palm_hold` (e.g. media play/pause or mic mute), `cover_lens` (dark-frame privacy/mute/lock trigger, no ML required).
- **Future audio sensing switches (T3.1 — design only, not scheduled yet):** follows the exact same "no raw media to agent / no disk recording" contract as vision (`ffmpeg` PCM chunks in RAM, immediately overwritten/zeroed):
  1. **Switch 1 — Ambient events + VAD (`--audio events`, default when audio is enabled):** local DSP (RMS, dominant frequency, spectral centroid) + lightweight ONNX models (Silero VAD ~2 MB, YAMNet ~15 MB) emitting signed `SonicPayload` atoms (`knock`, `doorbell`, `alarm_tone`, `clap`, `glass_break`, `speech_start`/`speech_end`). Zero speech transcription.
  2. **Switch 2 — Wake-word / fixed commands (`--audio wake-word`):** local ONNX wake-word detector (e.g. openWakeWord ~2–5 MB) listening in RAM only for a small fixed set of phrases; all non-matching audio is discarded without processing.
  3. **Switch 3 — Gated micro-STT (`--audio gated-stt`, opt-in):** local CPU speech-to-text (e.g. Sherpa-ONNX / Whisper.cpp / Vosk) that **never** runs continuously — opened only for a short RAM-only window when triggered by a wake word or a camera `wave` gesture, emits a signed text/intent atom, and immediately zeroes the PCM buffer.
- **Owner decisions pending** — see "Open questions" in `docs/TECHNICAL-ASSESSMENT.md` §8 and `docs/VISION.md` §7 (snapshots opt-in, ElderCare breathing modality, alarm channels, regulatory wording, when to productise object-security). License contact and vendor policy are resolved (2026-12-22); near-term target (laptop agent + ElderCare) is resolved.
- **Non-goals for v0.x:** cloud/network transmission of atoms, face recognition/identity, GPU dependency, GUI. Revisit only on explicit owner request.
- **Documentation rule:** new findings get a new ID in §5 of the assessment, and a matching task here; do not silently change semantics documented in `ARCHITECTURE.md` or `SECURITY.md`.
