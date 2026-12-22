# Technical Assessment — JFP-Sensor-Interface (v0.1.0 code / current v0.2.0)

**Reviewed commit:** `1120b0c` (branch `main`, code version `v0.1.0`)
**Review date:** 2026-12-22
**License note:** the reviewed code is unchanged in `v0.2.0`; the license transition happened at commit `c68ffb3` (see [`LICENSE-HISTORY.md`](../LICENSE-HISTORY.md)).
**Post-review update (2026-12-22):** first-run bootstrap (`src/setup.rs`), `jfp-sensor setup`, bare `jfp-sensor` = camera sensor, binary renamed to `jfp-sensor`, copyright holder name corrected. See APP-14 and COR-10. Follow-up minimal working slice: background `start`/`stop`/`status`, graceful shutdown (OPS-05 fixed), numeric camera sort (COR-02 partial), model-free `wave` attention atom (APP-11 partial), synthetic wave e2e. Test suite is now 28 tests (24 unit + 2 client + 2 e2e).
**Reviewer:** AI code review (full source read + `cargo test --all-targets`)
**Scope:** entire working tree (`src/`, `tests/`, `vendor/`, `.agents/skills/`, README, reports). Not reviewed: live camera hardware (no `/dev/video*` on the review machine), live RTSP streams, long-running stability.

This document is the authoritative review of the current vertical slice. Every finding has a stable ID (`SEC-*`, `OPS-*`, `COR-*`, `DOC-*`, `APP-*`) used by [ROADMAP.md](./ROADMAP.md). Update `Status` here when a finding is fixed, and record the fixing commit in the task entry.

**Verification run at review time:**

```
cargo test --all-targets
  15 unit + 2 client_verify + 1 e2e = 18 passed, 0 failed
  (e2e ran fully: testdata/bus.mp4 + models/yolov8n.onnx + ffmpeg present)
```

---

## 1. Verdict

A small, honest, deterministic sensor that turns video into signed typed events for agents. It is **not** a production "proof-of-perception" system yet: the biggest gap is trust identity (key pinning), followed by proof-chain verification/anchoring and missing event-level features (zones, state machine, evidence snapshots).

- **Concept:** strong and differentiated. Atom instead of frame + signature + hash chain is a real, cheap, private perception layer for agents. Runs on CPU, no GPU, no cloud.
- **Engineering quality:** good. Clean module boundaries, no dead stubs, meaningful tests, clippy-clean, fresh-clone build fixed by vendoring.
- **Main risk:** "trusted atom" currently means "atom signed by any process that can reach the socket" (SEC-01). "Certified atom" heading is one step ahead of the implementation until key pinning and chain verification exist.
- **Main product opportunity:** zones + event state machine + opt-in evidence snapshot turns "detection stream" into an "event system" that retail/security/automation actually buy.

---

## 2. What the code actually does

- `ffmpeg` child process reads `/dev/video*`, `rtsp(s)://`, or a file into raw RGB24 frames at fixed size/fps (`src/capture.rs`).
- Detector: YOLOv8n ONNX (640×480 letterbox, per-class NMS 0.45, 80 hardcoded COCO classes) or a model-free frame-difference `motion` fallback (`src/detector.rs`).
- Greedy IoU tracker assigns `track_id` and `appear` / `track_update` events (`src/tracker.rs`).
- Each detection becomes a `VisionPayload` atom, signed with Ed25519 over canonical `(timestamp, payload, metadata)` bytes (`src/signing.rs`).
- `JfpBox` gates confidence (default 0.7) and structural validity (`src/lib.rs:156`).
- Accepted atoms are appended to a SHA-256 JSONL proof chain with `fsync` and resume-on-restart (`src/lib.rs:294`), and published to an in-memory hub (500 atoms) on a Unix socket (`src/daemon.rs`).
- Clients query `latest` / stream `watch`; the client library verifies every Ed25519 signature before returning atoms (`src/client.rs:23`).

Detailed module map, atom schema, proof-chain format, socket protocol: [ARCHITECTURE.md](./ARCHITECTURE.md).

---

## 3. Applications

### 3.1 Confirmed (works in the current code)

| Application | Why it works |
|---|---|
| Local sensor for text-only agents (LLM or rules) | Atom JSON ~0.5–1 KB vs 691 KB raw frame; no VLM/vision API needed |
| Privacy-preserving perception | Frames live only in pipeline RAM; not stored, not sent |
| CCTV/RTSP → event stream | `ffmpeg -rtsp_transport tcp` supports RTSP sources |
| Offline video analysis | `--loop --realtime --max-frames`; demo clip in `testdata/` |
| Model-free / low-power detection | `--detector motion`, no ONNX, no model file |
| Multi-consumer fan-out on one camera | `AgentHub` subscriptions with `label`/`camera`/`min_confidence` filters |
| Tamper-evident local audit log | `ProofChain` with `prev_hash`, `counter`, full atom, `fsync`, resume after restart |
| Agent integration via skill | `.agents/skills/jfp-sensor-sense/SKILL.md` + `sense`/`latest`/`watch` CLI |
| Robotics/IoT over JFP frames | stdout JFP v5.4.0 frames via `to_jfp_frame()` |

### 3.2 Missing (gaps to close — see APP-* findings in §5.5)

1. **Zones, line crossings, dwell time** — "person entered zone X", "stayed >30 s", "crossed line". Only bbox exists today.
2. **Event state machine** — every detected track emits an atom every frame (`track_update`). Needs `appear`/`disappear`/`moved` with debounce, min-duration, dedup.
3. **Opt-in evidence snapshot** — `frame_sha256` cannot be verified after the frame is discarded. Optional JPEG + hash + retention is required for real audit.
4. **Source health / tamper** — no detection of frozen stream, covered lens, FPS drop, RTSP disconnect.
5. **Audio events** — `SonicPayload` exists but no capture/pipeline for audio (glass break, scream, alarm).
6. **Sensor fusion** — PIR, door contact, radar, temperature sensors into the same atom stream (`source_id` namespacing). `UniversalBridge` already anticipates this.
7. **Multi-camera aggregator** — 1 process = 1 camera = 1 socket; no shared hub, registry, or timebase across a camera fleet.
8. **Home automation / presence** — "someone is home" → lights, alarm; needs stable tracker + `disappear` state.
9. **PPE / fall / custom classes** — YOLOv8n is locked to 80 COCO classes; no custom model label loading.
10. **Replay** — `reports/executive_summary.md` claims "Replayability", but code cannot replay atoms from the proof log.

---

## 4. Strengths (verified in code)

- **Clean seams:** `ObjectDetector` trait, `Detector`/`UniversalBridge`, `Capture`, `AgentHub` are independently replaceable. `VisionPayload` was added without touching `Spatial`/`Sonic` or the bridge.
- **Real cryptography, not a placeholder:** Ed25519 (`src/signing.rs:70`), 32-byte seed key, mode `0600` key file, signature over canonical unsigned bytes; `atom_id` = SHA-256 of the same bytes and is independent of signature (test `atom_id_does_not_depend_on_signature`). `atom_id` alone never authenticates; verification is a separate step — correct design.
- **Client-side verification:** `client::query` verifies each signature before returning; `watch` rejects a bad atom; `latest`/`sense` reject the whole batch. Covered by `tests/client_verify.rs`.
- **Proof chain with meaningful semantics:** `prev_hash`, `counter`, full atom, `fsync` per entry (`src/lib.rs:336`), chain resume on restart (`src/lib.rs:294`), tests `chain_resumes_when_reopened`, `proof_entry_keeps_full_atom`.
- **Deterministic preprocessing:** letterbox 640×480 with fill 114, bilinear resize, per-class NMS 0.45, `[0,1]` clip, degenerate-box drop (`src/detector.rs`).
- **Model provenance:** `model_id` includes SHA-256 of the ONNX file → `detector_model` in every atom.
- **Resource discipline:** 1 process per camera, 500-atom in-memory ring, no frames persisted, socket `0600`, key `0600`, small code base (~2.6k lines) without async runtime.
- **Engineering hygiene:** clippy `-D warnings` clean; vendored crates make a fresh clone self-contained; 28 tests including a real-model e2e and a synthetic wave e2e; e2e actually ran during this review.

---

## 5. Findings (weaknesses, gaps, risks)

Severity scale: **P0** = trust/security/audit correctness, fix before calling the atom "certified"; **P1** = operational or data-correctness issue users will hit; **P2** = hygiene, scalability, docs.

Status legend: `OPEN` / `IN PROGRESS` / `FIXED` (include commit hash).

### 5.1 Trust & security

#### SEC-01 — Self-declared key: no key pinning or trust store (P0, OPEN)
- **Where:** `src/signing.rs:70` (`verify_atom_signature` takes the public key from `atom.auth.key_id`), `src/client.rs:23`.
- **Evidence:** any local process can sign an atom with its own key and the client will accept it. Protection today is only the `0600` socket.
- **Impact:** signature proves internal consistency, not sensor identity. A rogue same-user process can inject forged "sensor" events.
- **Direction:** expected public key per sensor (`--trusted-key <hex>` or config allowlist / `trusted_keys.json`); `verify_atom_signature` takes an expected key.
- **Acceptance:** a client configured with sensor key K rejects atoms signed with any other key; test covers it; README + skill document how to obtain `key_id` from `sensor.key`.

#### SEC-02 — No proof-chain verifier and no anchored tip (P0, OPEN)
- **Where:** no `verify` subcommand; `ProofChain` (`src/lib.rs:294`) writes entries, nothing checks them; no signed checkpoint.
- **Evidence:** truncating the last N lines of `jfp-sensor-proof.jsonl` is undetectable: the next start simply resumes from the new tail. Deleting a suffix or replacing the file with a shorter valid prefix cannot be detected by any code in the repo.
- **Impact:** "proof chain" gives tamper evidence only against mid-chain edits, not against truncation or log replacement. No one can audit a log with the shipped binary.
- **Direction:** `jfp-sensor verify --log <path> [--trusted-key <hex>]` that recomputes `entry_hash`, checks `prev_hash`/`counter` continuity, and verifies every atom signature; periodic signed tip/checkpoint (e.g. `tip.jsonl` or `checkpoint` field) anchored to a trusted key or external store.
- **Acceptance:** verifier detects modified line, removed middle line, truncated tail (with checkpoint), bad signature, wrong `counter`; unit + CLI tests; exit code non-zero on failure.

#### SEC-03 — Corrupt tail silently resets the chain (P0, OPEN)
- **Where:** `src/lib.rs:294–311` (`ProofChain::new`).
- **Evidence:** if the last non-empty line is not valid JSON or lacks `entry_hash`, `prev_hash` stays `seed_hash` and `counter` stays 0; `append_atom` then writes `prev_hash = "0"*64`, silently starting a second chain in the same file instead of failing.
- **Impact:** a crash mid-write or disk corruption causes a silent fork of the audit log — worst possible behavior for a tamper-evidence feature.
- **Direction:** fail-closed: return `Result` from `ProofChain::new`; if file exists and non-empty tail cannot be parsed or has no `entry_hash`, return error (or explicitly require `--repair` to start a new chain file).
- **Acceptance:** test with truncated/corrupt last line → error, no append; valid log resumes normally.

#### SEC-04 — `JfpBox` validates signature syntax only; `UniversalBridge` logs unverified atoms (P0, OPEN)
- **Where:** `src/lib.rs:156` (`validate` checks non-empty + hex), `src/lib.rs:249` (`UniversalBridge::next_atom` passes `signature_hex` and empty `key_id`).
- **Evidence:** `UniversalBridge` accepts any non-empty hex signature (e.g. `"11"*32`) and appends the atom to the proof chain; the `DummyDetector` test does exactly this. `JfpBox` with a valid self-signed atom also passes without cryptographic check.
- **Impact:** the "validation gate" is not a trust gate; external detector output enters the proof log looking valid. The camera pipeline is safe only because it signs before the gate.
- **Direction:** split structural vs cryptographic validation; require key/signature verification in `JfpBox` (or rename it `ConfidenceGate` and add `VerifiedGate`); change `DetectorOutput` to own a key or a pre-built signed atom.
- **Acceptance:** bridge test with a forged signature fails; gate rejects tampered metadata.

#### SEC-05 — RTSP credentials exposed in `ffmpeg` argv (P1, OPEN)
- **Where:** `src/capture.rs:47–90` (`-i source` appended to command line).
- **Evidence:** `--source rtsp://user:pass@host/stream` puts the password in `/proc/<pid>/cmdline` and `ps`, visible to other local users.
- **Impact:** credential leak on multi-user hosts or shared monitoring; credentials also end up in shell history and `ffmpeg` error messages.
- **Direction:** accept RTSP URL from a `0600` config/env file; avoid passing credentials on argv (e.g. proxy/media server, or feed URL via a protected wrapper that reads stdin/config); at minimum document the risk and warn when a URL contains a password.
- **Acceptance:** `ps` while running does not show the RTSP password; docs updated; test for URL redaction in logs.

#### SEC-06 — Socket path and peer trust (P1, OPEN)
- **Where:** `src/daemon.rs:55–68` (default `/tmp/jfp-sensor.sock`, mode `0600`, stale unlink, no `SO_PEERCRED`), `src/main.rs:71`.
- **Evidence:** predictable path in world-writable `/tmp`; same-user processes only, but no credential check; any local process of the same user (including an untrusted one) can query the stream.
- **Impact:** low on single-user laptops; real on shared workstations or multi-service hosts. A stale socket is removed by path without checking ownership.
- **Direction:** default to `$XDG_RUNTIME_DIR/jfp-sensor.sock`; keep `0600`; optionally `SO_PEERCRED` check + allowlist of agent UIDs; use `O_NOFOLLOW`/atomic create semantics.
- **Acceptance:** default path uses XDG runtime dir; test verifies socket mode; docs updated.

#### SEC-07 — Single key, no rotation/revocation (P2, OPEN)
- **Where:** `src/signing.rs:20–52`; `sensor.key` single file.
- **Impact:** no key rotation, no revocation; key compromise requires replacing the key and restarting; old events remain "valid" under the old key forever.
- **Direction:** key ring in config with `key_id → active/retired/revoked`, optional key rotation command; verifier accepts retired keys for historical events but rejects revoked ones.
- **Acceptance:** documented rotation procedure; verifier honors revocation.

#### SEC-08 — Proof log file permissions follow umask (P2, OPEN)
- **Where:** `vendor/jfp-paradox-core/src/lib.rs:402` uses `OpenOptions::new().create(true).append(true)` without explicit mode.
- **Impact:** event history (`timestamp`, labels, camera IDs, confidence) may be world-readable on permissive umask setups.
- **Direction:** create proof log with mode `0600` (explicit `OpenOptionsExt::mode`), like the key and socket.
- **Acceptance:** new log file mode is `0600`.

### 5.2 Operations & reliability

#### OPS-01 — `watch` subscribers have unbounded queues (P1, OPEN)
- **Where:** `src/daemon.rs:167` (`mpsc::channel`).
- **Evidence:** `AgentHub::publish` clones and sends every matching atom to each subscriber; a slow or paused reader causes unbounded memory growth in the sensor process.
- **Impact:** one stuck agent can OOM the camera process.
- **Direction:** bounded queue (e.g. 256) per subscriber; drop-oldest or disconnect slow subscriber; emit a counter/metric.
- **Acceptance:** test with a non-reading subscriber proves memory stays bounded / subscriber is disconnected.

#### OPS-02 — Thread per connection, no limit (P1, OPEN)
- **Where:** `src/daemon.rs:78–95`.
- **Impact:** local process can open thousands of connections and exhaust threads/FDs; no idle timeout.
- **Direction:** connection cap, read/write timeout, or small worker pool / async runtime if justified.
- **Acceptance:** configured connection limit rejects excess connections cleanly; test covers it.

#### OPS-03 — No RTSP reconnect or timeouts (P1, OPEN)
- **Where:** `src/capture.rs:47–116`.
- **Evidence:** only `UnexpectedEof` exits cleanly; other read errors and ffmpeg exits end the whole process; no `-timeout`/`-stimeout`, no backoff/restart.
- **Impact:** a dropped RTSP stream kills the sensor; needs manual/systemd restart.
- **Direction:** supervised capture loop with exponential backoff, connect/read timeouts, health state; emit a `camera`/`source` health atom or metric on reconnect.
- **Acceptance:** simulated stream drop reconnects and resumes atoms; clean shutdown on SIGTERM.

#### OPS-04 — No metrics, health, or structured logs (P2, OPEN)
- **Where:** `src/pipeline.rs` (final stderr summary only), `src/daemon.rs` (`eprintln!`).
- **Direction:** counters (frames, detections, atoms, skipped, FPS, subscriber count), periodic health line/atom, optional `--metrics-addr` Prometheus endpoint; structured JSON logs.
- **Acceptance:** health visible without attaching a debugger; documented fields.

#### OPS-05 — No SIGTERM handling; stale socket until next start (FIXED 2026-12-22)
- **Where:** `src/main.rs`, `src/pipeline.rs`, `src/capture.rs`, `src/daemon.rs`.
- **Resolution:** `run` installs SIGINT/SIGTERM handlers that set a stop flag; the capture loop exits, `AgentHub` drop removes the socket, `Capture` drop kills/wait `ffmpeg`, and `jfp-sensor stop` sends TERM to the process group, falls back to KILL, and cleans up tracked children. Verified manually: foreground SIGTERM exits 0; `start`/`stop` leaves no socket, state file, or orphan `ffmpeg`.
- **Acceptance:** `SIGTERM` removes socket and exits cleanly; no orphan `ffmpeg` (manual check done; automated process-level test remains a nice-to-have).

#### OPS-06 — Proof log unbounded; `fsync` per atom (P2, OPEN)
- **Where:** `src/lib.rs:319–340`.
- **Impact:** at higher FPS/cameras, log grows forever and per-atom fsync bottlenecks.
- **Direction:** rotation by size/date, retention policy, optional batch fsync interval; keep chain continuity across rotated files.
- **Acceptance:** configured rotation works and verifier follows the chain.

#### OPS-07 — Tests skip silently without model/footage (P1, OPEN)
- **Where:** `tests/e2e.rs`, `src/capture.rs` tests, `src/detector.rs` yolo test (`eprintln!("skip: ...")`).
- **Impact:** CI can be green without exercising the real pipeline.
- **Direction:** `REQUIRE_E2E=1` (or `--features e2e`) makes missing deps a hard failure; CI job downloads model/clip and sets it.
- **Acceptance:** CI runs e2e for real; local run still convenient.

### 5.3 Correctness & data quality

#### COR-01 — Timestamps are wall clock at pipe read, not source PTS (P1, OPEN)
- **Where:** `src/capture.rs:122` (`capture_ts: Utc::now()`).
- **Impact:** for files the event time is processing time; under load, timestamps skew; cross-camera ordering is unreliable.
- **Direction:** parse ffmpeg PTS (e.g. `-vf showinfo` or output PTS metadata) and carry source time + receive time; expose clock source in payload; document for live cameras.
- **Acceptance:** file playback atoms carry media timestamps; tests verify monotonic PTS.

#### COR-02 — `detect_camera` picks the wrong device (P1, PARTIAL — numeric sort fixed 2026-12-22)
- **Where:** `src/capture.rs` (`detect_camera`, `pick_camera_device`).
- **Evidence:** sorted names lexicographically: `/dev/video10` < `/dev/video2`; may select a metadata node or an infrared/aux stream instead of the main capture node.
- **Resolution (partial):** names are now parsed as `videoN` and sorted numerically; unit test `camera_detection_sorts_numerically_and_ignores_non_video_names` covers `/dev/video0`, `video2` before `video10`, and non-numeric names.
- **Remaining:** prefer nodes whose V4L2 capabilities include video capture (not metadata); allow explicit device/index selection (already possible via `--source /dev/videoN`).

#### COR-03 — Confidence is raw score; `noise` hardcoded 0.0 (P1, OPEN)
- **Where:** `src/pipeline.rs:106`, `src/detector.rs` (`score`), `src/lib.rs`.
- **Impact:** 0.7 gate is a policy threshold, not calibrated probability; `metadata.noise` is meaningless (always 0.0).
- **Direction:** calibration on small labeled set (per-class thresholds or temperature scaling); either compute `noise` meaningfully or remove the field in a schema version bump.
- **Acceptance:** calibration report; per-class thresholds configurable; noise either populated or deprecated.

#### COR-04 — Hardcoded detector threshold 0.25 vs gate 0.7 (P2, OPEN)
- **Where:** `src/pipeline.rs:44` (`YoloDetector::new(&model, 0.25)`), `src/main.rs:58` (gate default 0.7).
- **Impact:** confusing tuning surface; changing `--min-confidence` does not affect NMS candidate set.
- **Direction:** single detector threshold config + explicit gate; document relationship.
- **Acceptance:** CLI/config controls both with clear defaults.

#### COR-05 — Tracker is basic and resets on restart (P1, OPEN)
- **Where:** `src/tracker.rs:37–38` (`max_age: 5`, `min_iou: 0.3`), `src/pipeline.rs` (`Tracker::new()` each run).
- **Impact:** ID switches under occlusion/crossing; track IDs restart at 1 after restart; no class-agnostic re-identification.
- **Direction:** Kalman motion model or ByteTrack-style matching, class-aware matching, ID persistence option, min track length / confirmation.
- **Acceptance:** synthetic crossing test keeps identities; restart persistence documented or implemented.

#### COR-06 — Per-frame atom emission floods the stream (P1, OPEN)
- **Where:** `src/tracker.rs:43–95` emits `track_update` for every matched track each frame; `src/pipeline.rs` signs/logs/publishes each.
- **Impact:** 1 person @ 2 fps = 2 atoms/s; at 10 fps and 10 people = 100 atoms/s, plus fsync per atom.
- **Direction:** event state machine: emit `appear` once, `track_update` on movement > threshold or every N seconds, `disappear` after `max_age`; configurable coalescing.
- **Acceptance:** stationary object produces one `appear` + one `disappear`, not N updates; tests cover.

#### COR-07 — Hub 500-atom ring truncates silently; camera filter excludes non-vision (P2, OPEN)
- **Where:** `src/daemon.rs:73` (capacity), `src/daemon.rs:210–232` (`matches`).
- **Impact:** `--seconds` window may return fewer atoms than requested with no indication; with `camera` filter set, Sonic/Spatial atoms are excluded.
- **Direction:** include `truncated`/`oldest_timestamp` in `latest` response; document filter semantics or apply camera filter by `source_id` for non-vision payloads.
- **Acceptance:** response indicates truncation; tests cover filter semantics.

#### COR-08 — No atom schema version (P2, OPEN)
- **Where:** `src/lib.rs` (`Atom`, `AtomPayload`).
- **Impact:** future field changes break old logs/clients with no negotiation.
- **Direction:** add `schema_version` (or `v`) to atom or envelope in a coordinated versioned change; verifier accepts known versions.
- **Acceptance:** old and new logs parse; migration note.

#### COR-09 — Fixed input size and hardcoded 80 COCO labels (P2, OPEN)
- **Where:** `src/detector.rs:36–37`, `COCO_LABELS`.
- **Impact:** custom models (PPE, weapons, fall) cannot be loaded; 640×480 letterbox hardcoded.
- **Direction:** read class labels from model metadata or sidecar file; configurable input shape; ONNX dynamic shape support.
- **Acceptance:** custom model with N labels produces correct labels; test with a small ONNX or mock.

#### COR-10 — Default subcommand was `demo` (FIXED)
- **Where:** `src/main.rs`.
- **Impact:** running the binary with no args wrote a demo atom to a temp proof log — surprising for new users/agents.
- **Resolution (2026-12-22):** bare `jfp-sensor` now starts the camera sensor with defaults (auto-detect camera, model bootstrap or motion fallback); `demo` must be requested explicitly. This is the deliberate "simplest start" UX for a layperson (see APP-14). The original "print help, exit non-zero" direction was rejected as hostile to first-run users.
- **Acceptance:** bare `jfp-sensor` starts `run`; `jfp-sensor demo` still emits the dummy atom.

### 5.4 Documentation & repository hygiene

#### DOC-01 — Reports are stale (P2, OPEN — partially addressed)
- **Where:** `reports/executive_summary.md` (claims "Replayability", focuses on `SpatialPayload`/`SonicPayload`, omits Vision pipeline), `reports/initialization.md` (says signature verification is not claimed — it now exists).
- **Status:** a status banner was added pointing to this assessment; full rewrite still OPEN.
- **Direction:** either update reports to match reality or move them to `docs/history/` as historical artifacts.
- **Acceptance:** reports no longer contradict current code.

#### DOC-02 — `Cargo.lock` is both gitignored and tracked (P2, OPEN)
- **Where:** `.gitignore:2` vs `git ls-files`.
- **Impact:** inconsistent; a fresh contributor may delete/modify it wrongly. For a binary crate the lockfile should be tracked.
- **Direction:** remove `Cargo.lock` from `.gitignore`; keep tracked.
- **Acceptance:** `.gitignore` no longer lists `Cargo.lock`.

#### DOC-03 — License was MIT in metadata with no LICENSE file (FIXED)
- **Where:** `Cargo.toml`, root `LICENSE`, `COMMERCIAL.md`, `NOTICE`, per-file headers in `src/` and `tests/`.
- **Resolution:** root `LICENSE` = PolyForm Noncommercial 1.0.0 with `Required Notice` incl. contact (<jarohull@gmail.com>); commercial licensing and standard protective terms in `COMMERCIAL.md`; `Cargo.toml` uses `license-file = "LICENSE"`; `NOTICE` + per-file headers establish ownership; README has a Licensing section. Version boundary (`v0.1.0` up to `1120b0c` MIT for pre-transition copies; `v0.2.0` from `c68ffb3` PolyForm NC) documented in `LICENSE-HISTORY.md`. Vendored crates keep their MIT headers (see DOC-04).

#### DOC-04 — Vendored crates carry MIT headers (DECIDED — keep MIT)
- **Where:** `vendor/jfp-contract`, `vendor/jfp-paradox-core` sources and manifests say MIT; upstream `jarohull-ai/jfp-paradox` is public under MIT.
- **Decision:** keep the vendored copies under MIT (required notice retained; upstream copies are already distributed under MIT and cannot be revoked). The sensor application code outside `vendor/` is PolyForm Noncommercial 1.0.0; this is stated in `COMMERCIAL.md` and `NOTICE`.
- **Direction if policy ever changes:** relicense the upstream crates first in a new release, then re-vendor; do not strip MIT notices from already-distributed copies.
- **Acceptance:** done — `COMMERCIAL.md`, `NOTICE`, and vendor headers are consistent.

#### DOC-05 — Vendored crates can drift from upstream (P2, OPEN)
- **Where:** `vendor/` (907 lines copied from `shared_contract` / `jfp-paradox`).
- **Impact:** bug fixes upstream don't propagate; no sync check.
- **Direction:** script/CI check comparing vendored files with pinned upstream refs; or publish upstream crates to crates.io and drop vendoring.
- **Acceptance:** CI step reports drift.

#### DOC-06 — Repository is not `cargo fmt` clean (FIXED in T0.10)
- **Where:** `cargo fmt --all -- --check` reported 25 diffs across `src/`, `tests/`, and `vendor/` at commit `1120b0c`.
- **Resolution:** ran `cargo fmt --all` (2026-12-22); `cargo fmt --all -- --check` now exits 0. `rustfmt.toml` `ignore` is nightly-only, so the two `vendor/jfp-paradox-core` files were reformatted as well — whitespace only, no semantic change (noted per DOC-05). `.github/workflows/ci.yml` runs the format check (plus clippy and tests) on push/PR.
- **Acceptance:** `cargo fmt --all -- --check` exits 0 — met.

### 5.5 Application gaps

#### APP-01 — Zones, line crossing, dwell time (P1, OPEN)
- **Goal:** declarative zones (polygons/normalized rects) + rules producing atoms (`zone_enter`, `zone_exit`, `dwell`, `line_cross`).
- **Touch:** `src/pipeline.rs`, new `src/zones.rs` or `src/rules.rs`, `RunConfig`/config file, atom payload extension (needs COR-08).
- **Acceptance:** config defines a zone; a synthetic clip produces enter/exit/dwell atoms with timestamps and zone id; tests cover inside/outside/edge cases.

#### APP-02 — Event state machine / debounce (P1, OPEN)
- **Goal:** emit `appear`, `track_update` (throttled), `disappear`; minimum duration and confidence hysteresis.
- **Touch:** `src/tracker.rs`, `src/pipeline.rs`.
- **Acceptance:** stationary object → minimal atoms; brief flicker < min frames suppressed; disappear emitted after `max_age`.

#### APP-03 — Opt-in evidence snapshot + TTL (P1, OPEN)
- **Goal:** optional JPEG snapshot per event, stored with hash; lookup by `atom_id`; retention/TTL; disabled by default for privacy.
- **Touch:** new `src/snapshots.rs`, `run` flags, socket op or CLI `snapshot <atom_id>`, proof log extension.
- **Acceptance:** snapshot verifies against `frame_sha256` (or stored hash); files expire; off by default; security doc updated.

#### APP-04 — Camera health / tamper atoms (P2, OPEN)
- **Goal:** detect frozen stream (identical frames), covered lens (dark/uniform frame), FPS drop, reconnect events; emit health atoms/metrics.
- **Touch:** `src/capture.rs`, `src/pipeline.rs`, payload variant (e.g. `HealthPayload`).
- **Acceptance:** synthetic frozen frames produce health events; reconnect emits recovery event.

#### APP-05 — Audio pipeline using `SonicPayload` (P2, OPEN)
- **Goal:** audio capture (ALSA/PipeWire/ffmpeg) → features (RMS, dominant frequency, spectral centroid) → `SonicPayload` atoms.
- **Touch:** new `src/audio.rs`; reuse signing/gate/chain/hub.
- **Acceptance:** tone test produces `SonicPayload` atom with correct dominant frequency; e2e on generated WAV.

#### APP-06 — Sensor fusion (P2, OPEN)
- **Goal:** ingest PIR/door/radar/other sources via same atom contract; `source_id` namespace; optional correlation windows.
- **Touch:** `UniversalBridge` path, new adapters, docs.
- **Acceptance:** at least one non-camera adapter (e.g. file/MQTT/HTTP) feeds signed atoms through the hub.

#### APP-07 — Multi-camera aggregator (P2, OPEN)
- **Goal:** one hub over N camera processes; shared timebase; camera registry; per-camera health.
- **Touch:** new aggregator binary/crate or daemon mode; socket protocol extension.
- **Acceptance:** two cameras visible on one socket with filters; camera isolation (one crash does not stop the hub).

#### APP-08 — Custom model support (P2, OPEN)
- **Goal:** class label sidecar / ONNX metadata; input shape config; per-class thresholds.
- **Touch:** `src/detector.rs`, `src/pipeline.rs`.
- **Acceptance:** model with N classes and labels produces correct atom labels; test.

#### APP-09 — Replay from proof log (P2, OPEN)
- **Goal:** `jfp-sensor replay <proof.jsonl>` emits atoms (with original timestamps) to stdout/socket for debugging or agent backfill; requires chain verification (SEC-02).
- **Acceptance:** replay of a verified log reproduces the same atoms in order; tampered log rejected.

#### APP-10 — Integrations / automation (P3, idea)
- **Goal:** example recipes: presence → home automation, person in restricted zone → alert, retail occupancy counts, robot obstacle events.
- **Acceptance:** documented examples under `examples/` with a tiny consumer script per platform.

#### APP-11 — Agent interaction events: attention / gestures (P1, PARTIAL 2026-12-22)
- **Goal (near-term focus):** human ↔ agent interaction through the laptop/PC camera: user waves → agent notices ("zauważ mnie"); user signals "stop / don't do that" → agent pauses/stops an action. Exposed as signed atoms (e.g. `wave`, `stop`) via the same hub, documented in the skill/tool layer.
- **Implemented (wave attention):** `src/gesture.rs` (`WaveDetector`) stores a 32×18 luminance grid per frame, tracks the centroid of changing cells, rejects whole-frame flicker (>40% cells changed) and linear movement, and emits a signed `VisionPayload` atom with `event: "wave"`, `label: "wave"`, `track_id: 0`, `bbox`, confidence 0.72–0.95, `detector_model: "motion-gesture@v1"`, 2 s cooldown. `pipeline.rs` captures at 8 fps when gestures are on and runs detection at `--fps`; enabled by default, `--no-gestures` disables. Unit tests cover wave recognition/box/confidence, static + linear pan rejection, whole-frame flicker rejection; e2e test synthesizes an oscillating clip and verifies the signed `wave` atom. Skill documents `sense`/`watch --label wave`.
- **Remaining:** dedicated "stop / don't do that" gesture, sensitivity/cooldown configuration, calibrated classifier or pose model for fewer false positives, explicit agent reaction loop (e.g. pause/ack policy), and live-camera tuning. The `wave` atom is a heuristic hint, not a calibrated gesture classifier.
- **Acceptance:** synthetic/demo clip produces `wave` atoms with timestamps and confidence (done); stop gesture atoms + skill flow remain.
- **See:** [VISION.md](./VISION.md) §2.

#### APP-12 — ElderCare monitoring profile (P1, OPEN — flagship)
- **Goal:** 24/7 home supervision for an elderly/person at risk: (a) nominal state emits periodic "all ok" heartbeat/confirmation atoms (`status_ok` / `presence_ok`) when the person is present and normally active; (b) anomalies — **fall**, **breathing/respiration abnormal or absent**, **no movement for longer than a threshold** — emit an alarm atom and trigger **notification/escalation** (family, caregiver, institution/emergency) with retries and acknowledgement; (c) missing heartbeat/sensor offline is itself an alarm condition; (d) opt-in snapshot/evidence for verification; (e) consent and "assistive, non-medical, human-in-the-loop" disclaimer.
- **Where:** depends on T1.1 config/profiles, APP-01 rules, APP-02 state machine, APP-03 snapshots, APP-04 health, OPS-03 reconnect, APP-05/APP-06 (respiration modality), new `src/eldercare.rs` or rules/alarm modules, notification adapters.
- **Safety requirements:** not a medical device; never sole safety coverage; alarm delivery failure must be loud; false-positive/false-negative behavior documented and tested; manual verification checklist required before relying on it.
- **Acceptance:** scripted scenario (person present → heartbeat atoms; simulated fall → alarm atom; no motion > threshold → alarm; missing heartbeat → consumer-detectable alarm); escalation adapter with retry + ack tested with a mock endpoint; docs + disclaimer; negative tests for suppressed alarms/unacknowledged delivery.
- **See:** [VISION.md](./VISION.md) §3, [PROFILES.md](./PROFILES.md).

#### APP-13 — Profile/preset system (`--profile`, config TOML) (P1, OPEN)
- **Goal:** one engine, documented presets: default `laptop-agent` (simple webcam agent sensor) and switches for `eldercare`, `object-security`, `personal-protection`, `audio`, etc. Settings override CLI flags > profile > defaults; invalid combinations rejected with clear errors.
- **Where:** new `src/config.rs`, profile definitions, `src/main.rs`, `docs/PROFILES.md`, README quick start.
- **Acceptance:** fresh user runs default with zero config and gets working camera sensor; selecting a profile enables its documented switches; tests for precedence/validation; profile list and status documented.
- **See:** [PROFILES.md](./PROFILES.md).

#### APP-14 — First-run layperson experience (P1, FIXED 2026-12-22)
- **Goal:** clone → install → start camera → agent can query, with no flags and no manual model setup. The simple default must still be the full engine, not a demo.
- **Implemented:** bare `jfp-sensor` starts the camera sensor (auto-detects `/dev/video*`); `src/setup.rs` resolves `./models/yolov8n.onnx`, then the data dir, then performs a one-time SHA-256-verified download, and falls back to the motion detector when unavailable; `jfp-sensor setup` checks ffmpeg/camera, prepares the model and installs the agent skill into `~/.agents/skills/` plus existing `~/.claude/skills`, `~/.codex/skills`, `~/.hermes/skills`; startup prints the socket path and the agent query command; RTSP credentials are redacted in printed sources; the binary target is now `jfp-sensor`.
- **Acceptance:** covered by unit tests for data dir/model lookup/skill install/redaction and manual first-run checks; e2e still passes.
- **Remaining (not blocking):** first-run wizard/TUI, config file/profiles (APP-13), stop gesture and richer interaction (APP-11), packaging (`.deb`/AUR/Homebrew) and systemd user unit.
- **See:** [VISION.md](./VISION.md) §1–2, [PROFILES.md](./PROFILES.md).

---

## 6. Development directions (recommended order)

Product intent and target profiles: [VISION.md](./VISION.md), [PROFILES.md](./PROFILES.md). Near-term focus per owner: laptop/PC camera as agent tool (APP-11) + ElderCare foundations (APP-12), with Phase 0 hardening first because safety-critical alarms cannot rest on unpinned keys or unverifiable logs.

| Phase | Focus | Findings / tasks | Definition of done |
|---|---|---|---|
| **0 — Hardening** (days) | Make "certified atom" true | SEC-01, SEC-02, SEC-03, SEC-04, OPS-07, DOC-02, DOC-01 | Pin keys, verify chain, fail-closed resume, gate verifies or is renamed, CI fails when e2e skipped, docs consistent |
| **1 — Product** (1–2 weeks) | Laptop agent + ElderCare event system | APP-14 (done), APP-13, APP-11 (wave done), APP-01, APP-02, APP-03, APP-12, OPS-03, COR-01, COR-02 (partial), COR-03, OPS-01, OPS-02, OPS-05 (done) | Zero-config laptop→agent start, profiles/config TOML, gesture/attention events (wave done; stop remaining), zones/rules, state machine, opt-in snapshots, ElderCare heartbeat/alarm/escalation MVP, RTSP reconnect, PTS timestamps, bounded queues |
| **2 — Scale & quality** | Fleet and custom models | APP-04, APP-07, APP-08, COR-05, COR-06, COR-08, COR-09, OPS-04, OPS-06 | Multi-camera hub, custom ONNX labels, better tracker, versioned schema, metrics/rotation |
| **3 — Ecosystem** | Platform | APP-05, APP-06, APP-09, APP-10, DOC-05 | Audio, sensor fusion, replay, upstream crates published/CI drift check |

Each task's concrete acceptance criteria live with its finding above; [ROADMAP.md](./ROADMAP.md) is the working checklist.

---

## 7. Quick wins (under an hour each)

1. `SEC-01` (minimal): add `--trusted-key` to `latest`/`sense`/`watch`; default = pin key from config.
2. `SEC-03`: make `ProofChain::new` return `Result` and fail on unparseable non-empty tail.
3. `SEC-02` (minimal): `jfp-sensor verify <log>` recomputing `entry_hash` and checking `counter`/`prev_hash` continuity.
4. `OPS-07`: `REQUIRE_E2E=1` env switch in tests.
5. ~~`COR-02`: numeric sort in `detect_camera`.~~ Done 2026-12-22; V4L2 capability preference remains.
6. ~~`COR-10`: require explicit subcommand.~~ Resolved differently: bare `jfp-sensor` starts the camera (APP-14).
7. `DOC-02`: drop `Cargo.lock` from `.gitignore`.
8. ~~`SIGTERM` cleanup (`OPS-05`).~~ Done 2026-12-22: signal handler, clean stop, no orphan ffmpeg.

---

## 8. Open questions for the owner

1. ~~**Commercial license contact details**~~ — **resolved 2026-12-22:** contact is <jarohull@gmail.com> (also GitHub `@jarohull-ai` and `shop.jfp-uk.uk`), set in `COMMERCIAL.md`, `LICENSE`, `NOTICE`, `README.md`, `docs/SECURITY.md`, `AGENTS.md`.
2. ~~**Vendored crate licenses**~~ — **resolved 2026-12-22:** keep `vendor/` under MIT (upstream `jfp-paradox` is public MIT; existing MIT copies cannot be revoked); sensor application code outside `vendor/` is PolyForm Noncommercial 1.0.0, documented in `COMMERCIAL.md` + `NOTICE`.
3. **Evidence snapshots** — is storing frame JPEGs acceptable as an opt-in feature, or should the design stay atoms-only forever? (Recommended: opt-in + TTL, because ElderCare alarm verification needs evidence; see VISION.md §3/§7.)
4. ~~**Tracking target**~~ — **resolved 2026-12-22:** near-term target is laptop/PC/device webcam as an agent tool + ElderCare monitoring as flagship; broader domains (security, robotics, drones, defense) are documented future profiles — see [VISION.md](./VISION.md) and [PROFILES.md](./PROFILES.md).
5. **ElderCare specifics** — breathing modality (high-res vision / audio / radar / mattress fusion), alarm channels + escalation contacts, regulatory wording ("assistive, non-medical") — see VISION.md §7.
