# AGENTS.md — working agreement for AI agents and contributors

Read this first if you are picking up work on this repository without prior context.

## Project in one paragraph

JFP-Sensor-Interface turns camera/RTSP/video frames into signed, typed events ("atoms") for local agents. `ffmpeg` → detector (YOLOv8n ONNX or motion fallback) → tracker → `VisionPayload` atom → Ed25519 signature → confidence gate → SHA-256 proof chain → Unix socket (`latest`/`watch`). Agents never receive pixels. Written in Rust, Linux-focused, no GPU or cloud dependency.

## Current state

- Version `0.2.0`, branch `main`, reviewed at commit `1120b0c` (2026-12-22; v0.1.0 code, identical code to v0.2.0; license transitioned at `c68ffb3`).
- Tests: `cargo test --all-targets` → 28 passed (24 unit + 2 client_verify + 2 e2e) when `models/yolov8n.onnx`, `testdata/bus.mp4`, `ffmpeg` are present. `cargo clippy --all-targets --all-features -- -D warnings` is clean. `cargo fmt --all -- --check` is clean (DOC-06 / T0.10).
- This is a working vertical slice, **not production-ready**: open P0 findings (key pinning, chain verifier/anchoring, corrupt-tail reset, gate doesn't verify crypto) are listed in `docs/TECHNICAL-ASSESSMENT.md`.
- **Working minimal version (2026-12-22):** `setup` → `start` (background; `status`/`stop`) or foreground `jfp-sensor`, bare run auto-detects camera, wave attention emits signed `wave` atoms (`sense`/`watch --label wave`), clean shutdown removes socket and kills ffmpeg. Stop gesture, config profiles, and ElderCare alarms are not implemented yet.
- **Near-term product focus:** laptop/PC webcam as a simple agent tool (attention/gesture interaction) + **ElderCare** monitoring as flagship (heartbeat "all ok", fall/breathing/immobility alarms with escalation). Default experience must stay simple while the engine is professional; advanced domains are documented profiles (`docs/VISION.md`, `docs/PROFILES.md`).
- License: dual model — free for non-commercial use under PolyForm Noncommercial 1.0.0 (`LICENSE`), commercial license on request (`COMMERCIAL.md`). Version boundary: `v0.1.0` (≤ `1120b0c`) was MIT for copies obtained before 2026-12-22; `v0.2.0`+ (`c68ffb3` onward) is PolyForm NC — see `LICENSE-HISTORY.md`.

## Read order (before editing)

1. `AGENTS.md` (this file)
2. `docs/VISION.md` — project intent, universal-sensor principle, near-term focus (laptop agent + ElderCare), long-term domains
3. `docs/PROFILES.md` — planned profile/switch catalog and simple-default requirements
4. `docs/ARCHITECTURE.md` — module map, atom schema, proof-chain format, socket protocol
5. `docs/TECHNICAL-ASSESSMENT.md` — findings with IDs, evidence, acceptance criteria, open questions
6. `docs/SECURITY.md` — trust model, known gaps, design rules
7. `docs/ROADMAP.md` — prioritized checklist with task IDs
8. `README.md` — user-facing quick start and CLI
9. `.agents/skills/jfp-sensor-sense/SKILL.md` — how an agent operates the sensor

## Build, test, verify

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets
cargo build --release
```

**Gotcha:** `tests/e2e.rs` and the capture/yolo unit tests **skip silently** (print `skip: ...` and pass) when `models/yolov8n.onnx`, `testdata/bus.mp4`, or `ffmpeg` is missing. A green run does not prove the pipeline ran. To run e2e for real, fetch the model and demo clip per README "Quick start". `REQUIRE_E2E=1` hard-fail is task T0.6 (not implemented yet).

Model download (12.8 MB, sha256 `fa2c856b0effedce4f49fffd121f438247a64c8f633bf0e6d5e5960e869ccc5a`) is automatic on first `jfp-sensor`/`jfp-sensor setup` (with motion fallback), and demo clip generation instructions are in `README.md`.

## Repository map

| Path | Responsibility |
|---|---|
| `src/lib.rs` | Atom model, canonical serialization, `JfpBox` gate, `UniversalBridge`, `ProofChain` |
| `src/signing.rs` | `SensorKey` (Ed25519, `sensor.key` mode 0600), `sign_atom`, `verify_atom_signature` |
| `src/capture.rs` | `ffmpeg` child process, frame reading, `detect_camera` |
| `src/detector.rs` | `YoloDetector` (ONNX, letterbox, NMS), `MotionDetector` |
| `src/tracker.rs` | Greedy IoU tracker, `appear`/`track_update` |
| `src/gesture.rs` | Model-free wave/attention heuristic (`wave` atom, `motion-gesture@v1`) |
| `src/pipeline.rs` | Wires capture → detect → track → sign → gate → chain → hub; gesture branch; stop flag |
| `src/setup.rs` | First-run bootstrap: data dir, model lookup/download (SHA-256), ffmpeg check, agent skill install |
| `src/daemon.rs` | Unix socket hub (`latest`/`watch`), filters, server helpers |
| `src/client.rs` | Verified client query (`query`, `verify`) |
| `src/main.rs` | CLI (`setup`, `start`, `stop`, `status`, `run`, `latest`, `watch`, `sense`, `demo`); bare `jfp-sensor` = `run`; signal handlers + background state/log |
| `vendor/` | Vendored `jfp-contract` (JFP v5.4.0 frames) and `jfp-paradox-core` (`ProofLogger`) — MIT licensed |
| `tests/` | `client_verify.rs`, `e2e.rs` |
| `docs/` | Architecture, assessment, security, roadmap (this repo's working memory) |
| `reports/` | Older project reports; stale — see DOC-01 |

## Hard invariants — do not break

1. **Canonical bytes:** `atom_id = sha256(serde_json::to_vec(&(timestamp, payload, metadata)))`; `auth.signature` = Ed25519 over the same bytes. `auth` is **not** part of the hash. Changing this requires a schema version bump (COR-08) and migration.
2. **Pipeline order:** sign → gate → proof chain → publish. Never publish or log an unsigned/unverified atom.
3. **Client verification:** `latest`/`sense` fail the whole query on a bad signature; `watch` drops only the bad atom. Keep this behavior.
4. **Proof chain:** append-only; include `prev_hash`, `counter`, full atom; `fsync` each entry; resume from last valid entry. Never rewrite or reorder history. Fail closed on corruption (T0.4).
5. **Privacy:** frames live in RAM only and are discarded after processing. Do not store or transmit frames by default. Any snapshot feature must be opt-in and documented in `docs/SECURITY.md`.
6. **Camera consent:** start capture only on a camera the user owns or has permission to use; tell the user which source is used; never start silently in the background.
7. **Permissions:** `sensor.key` and the socket stay `0600`. Never print RTSP credentials or secrets in logs.
8. **No secrets in git:** `sensor.key`, `*.key`, `*.jsonl` proof logs, `models/`, `testdata/`, `target/` are gitignored — do not `git add -f` them.

## Working rules for agent tasks

- **Pick work from `docs/ROADMAP.md`** (lowest incomplete phase first unless the owner says otherwise). Read the linked finding for context and acceptance criteria.
- **One task per change** where possible; keep diffs minimal and consistent with surrounding code style. No dead stubs, no no-op placeholders.
- **Tests first where practical.** Add positive and negative/tamper tests. If a test needs the model/clip, keep the skip path but exercise it manually with the real files.
- **Verify** with the commands above; report actual results (tests passed, warnings, blockers) — never claim a check that did not run.
- **Update the docs in the same commit:** tick the task in `docs/ROADMAP.md`, set the finding `Status` (and commit hash) in `docs/TECHNICAL-ASSESSMENT.md`, update `docs/ARCHITECTURE.md` / `docs/SECURITY.md` if behavior/schema/protocol/trust changed, update `README.md` and the skill if user-facing CLI changed.
- **New finding?** Add it under §5 of `docs/TECHNICAL-ASSESSMENT.md` with the next free ID (`SEC-*`, `OPS-*`, `COR-*`, `DOC-*`, `APP-*`), evidence (`file:line`), and acceptance criteria; add a matching roadmap task.
- **Dependencies:** prefer std and existing crates. Do not add crates casually; check license compatibility with `COMMERCIAL.md`; keep `Cargo.lock` updated and tracked.
- **Vendored crates:** do not edit `vendor/` unless the task is about vendoring/sync; upstream is outside this repo. If you must change a vendor file, note it in the commit and docs (DOC-05).
- **Git:** do not rewrite history or force-push `main` without explicit owner approval. Do not commit untracked local artifacts (proof log, key, models, test data).
- **Docs language:** English, concise, actionable. Keep `file:line` references accurate.
- **License:** by contributing you agree to the contribution terms in `COMMERCIAL.md`; keep the `Required Notice:` line in `LICENSE` intact.

## Definition of done

- [ ] Task acceptance criteria from `docs/ROADMAP.md` met and testable
- [ ] `cargo fmt --all -- --check` clean
- [ ] `cargo clippy --all-targets --all-features -- -D warnings` clean
- [ ] `cargo test --all-targets` passes (ideally with model/clip present)
- [ ] Findings/roadmap/docs updated; no stale claims left behind
- [ ] No secrets, frames, keys, proof logs, or user-specific absolute paths committed
- [ ] Commit message states task/finding ID and what changed (e.g. `fix(sec): pin sensor key (T0.1, SEC-01)`)

## Known traps (short list; details in assessment)

- `verify_atom_signature` trusts `auth.key_id` from the atom itself (SEC-01) — signature valid ≠ sensor trusted.
- `ProofChain::new` silently restarts from seed if the last line is unparseable (SEC-03).
- `JfpBox` checks signature hex only; `UniversalBridge` can log unverified atoms (SEC-04).
- `detect_camera` sorts lexicographically (`video10` before `video2`) (COR-02).
- YOLO internal threshold `0.25` is hardcoded in `pipeline.rs`; the CLI gate default is `0.7` (COR-04).
- `metadata.noise` is always `0.0` (COR-03).
- Default subcommand with no args starts the camera sensor (`run`); `demo` is explicit (COR-10 resolved 2026-12-22).
- Default socket is `/tmp/jfp-sensor.sock` (SEC-06); `watch` subscriber queues are unbounded (OPS-01).
- RTSP URL with password goes into `ffmpeg` argv (SEC-05).
- Timestamps are wall clock at pipe read, not media PTS (COR-01).
- Tests skip silently without model/clip/ffmpeg (OPS-07).
- `reports/` are stale historical documents (DOC-01); `docs/` is the source of truth.

## Contact

- Owner: Jarosław Kuchta — <jarohull@gmail.com> ([@jarohull-ai](https://github.com/jarohull-ai))
- Commercial licensing: [COMMERCIAL.md](./COMMERCIAL.md) (written agreement only; contact <jarohull@gmail.com>)
- Security reports: [docs/SECURITY.md](./docs/SECURITY.md#reporting-a-vulnerability)
