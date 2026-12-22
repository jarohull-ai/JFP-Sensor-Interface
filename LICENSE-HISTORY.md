# License History and Version Boundary

This document records when the license of JFP-Sensor-Interface changed and which copies fall under which terms. It is a factual policy record, not legal advice, and it does not extend or create rights beyond the applicable license text.

## Summary

| Version / commits | Date | License | Applies to |
|---|---|---|---|
| `v0.1.0` — commits up to and including `1120b0c` | up to 2026-12-22 | **MIT** (declared in `Cargo.toml`) | Copies obtained **before** the license transition (before commit `c68ffb3`, 2026-12-22) |
| `v0.2.0` — commit `c68ffb3` and everything after it | from 2026-12-22 | **PolyForm Noncommercial 1.0.0** + commercial license on request (`LICENSE`, `COMMERCIAL.md`) | All copies obtained from the transition onward |
| `vendor/` (`jfp-contract`, `jfp-paradox-core`) | all versions | **MIT** (as stated in their own files; upstream `jfp-paradox` is public MIT) | All copies |

Transition commit: **`c68ffb3`** (2026-12-22) — "docs: add agent handoff, assessment, security and roadmap; switch to dual non-commercial/commercial license".

## Old versions (v0.1.0, up to `1120b0c`)

- `v0.1.0` was published with `license = "MIT"` in `Cargo.toml` (no separate `LICENSE` file existed in the repository at that time).
- MIT rights apply **only to copies that were actually obtained before the license transition**.
- Anyone claiming rights under MIT for an old version must be able to demonstrate that their copy was obtained **before** the transition — for example:
  - a clone, fork, archive, or download dated before 2026-12-22 / before commit `c68ffb3`,
  - git history/reflog or hosted-repository fork timestamps showing the copy predates the transition,
  - a dated release artifact, mirror snapshot, package cache, or CI log referencing `1120b0c` or earlier,
  - file hashes matching the pre-transition tree.
- A copy obtained from `c68ffb3` or any later commit is licensed under PolyForm Noncommercial 1.0.0, even if it is based on or contains old v0.1.0 code.
- MIT rights that were validly granted for a specific pre-transition copy cannot be revoked retroactively for that copy. They do not cover new versions, new features, or code introduced after the transition.

## New versions (v0.2.0+, from `c68ffb3` onward)

- All versions from `v0.2.0` (commit `c68ffb3` and later) are source-available under **PolyForm Noncommercial 1.0.0** for non-commercial use, and require a **separate written commercial license** for any commercial use — see [`COMMERCIAL.md`](./COMMERCIAL.md).
- The sensor application code (everything outside `vendor/`) in these versions is **not** MIT.
- Vendored components in `vendor/` remain MIT under their own headers and upstream license.

## How to verify which license applies to your copy

1. Check the commit or version you obtained:
   - commit `c68ffb3` or later, or version `0.2.0`+ → PolyForm Noncommercial 1.0.0 + commercial license required for commercial use;
   - commit `1120b0c` or earlier, obtained **before** 2026-12-22 → MIT (be ready to evidence the date of your copy).
2. Check the `LICENSE` file and `Cargo.toml` metadata in that copy (`license = "MIT"` for v0.1.0; `license-file = "LICENSE"` for v0.2.0+).
3. If you are unsure or cannot evidence a pre-transition copy, treat your use as governed by the current license and contact <jarohull@gmail.com> before any commercial use.
