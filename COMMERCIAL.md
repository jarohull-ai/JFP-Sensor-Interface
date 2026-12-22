# Licensing

JFP-Sensor-Interface is **source-available under a dual-license model**:

| Use | License | Cost |
|---|---|---|
| Non-commercial (personal, research, evaluation, education, non-profits, public institutions) | [PolyForm Noncommercial 1.0.0](./LICENSE) | Free |
| Commercial (any use intended to produce revenue or commercial advantage) | Separate written commercial license from the copyright holder | Paid — contact the owner |

This file explains the policy in plain language. It is **not legal advice** and not itself a license or an offer. The text of [`LICENSE`](./LICENSE) governs all non-commercial use; if this summary and the license text conflict, the license text wins. Commercial rights exist only under a separate written agreement signed by the copyright holder.

Copyright holder: **Jarosław Kuchta** — <jarohull@gmail.com> — [github.com/jarohull-ai](https://github.com/jarohull-ai)

> **Version boundary:** from `v0.2.0` (commit `c68ffb3`, 2026-12-22) this repository is licensed under PolyForm Noncommercial 1.0.0 + commercial license. The earlier `v0.1.0` (up to commit `1120b0c`) was published under MIT **only for copies obtained before the transition** — see [LICENSE-HISTORY.md](./LICENSE-HISTORY.md). Vendored crates remain MIT.

## What is free (non-commercial)

Under PolyForm Noncommercial 1.0.0 you may use, copy, modify, and distribute the software for **non-commercial purposes**, including:

- personal projects, study, experiments, and hobby use;
- research and testing for the benefit of public knowledge;
- use by charitable organizations, educational institutions, public research, public safety/health, environmental, and government institutions;
- limited evaluation, research, or prototyping by a company **without any commercial application** (no production deployment, no revenue, no commercial advantage).

Companies are **not** granted a free license for business operations, production, or any revenue-generating or commercially advantageous use just because they are evaluating or internally testing the software. When in doubt: if the use supports a business, a product, a paid service, or a commercial decision, it needs a commercial license.

You must keep the `LICENSE` text and the `Required Notice:` line with any copy you distribute, and any modified version you distribute must carry the same license.

## What requires a commercial license (not permitted for free)

Without a separate written commercial license you may **not**:

- deploy the software in production as part of a business, product, or paid service;
- use it in internal business operations (e.g. monitoring a commercial site, office, warehouse, store, factory, or any business asset);
- embed or integrate it into a commercial product, appliance, SDK, or platform;
- offer it as a hosted/SaaS/managed service or as a paid API;
- resell, sublicense, redistribute, white-label, or bundle it in a commercial offering;
- provide paid consulting, integration, or monitoring services to third parties using the software;
- use the software, its source code, or its outputs to train, fine-tune, benchmark, or develop commercial machine-learning models or commercial derivative products without a license (non-commercial research is allowed under PolyForm Noncommercial);
- use it in any other way intended to produce monetary compensation or commercial advantage.

## How to obtain a commercial license

Contact the copyright holder:

- **E-mail (preferred):** <jarohull@gmail.com>
- GitHub: [@jarohull-ai](https://github.com/jarohull-ai) — open an issue titled **"Commercial license request"** (do not include confidential details in a public issue; a private channel will be provided)
- Website: <https://shop.jfp-uk.uk>

Please include: organization name and country, intended use, deployment scale (number of cameras/instances/sites), whether you need redistribution/white-label rights, and desired term.

## Commercial license — standard conditions

Every commercial license is a separate written agreement. Unless explicitly agreed otherwise in writing, the standard conditions are:

1. **Scope:** non-exclusive, non-transferable, non-sublicensable, limited to the named licensee, use case, deployment scale, and territory stated in the agreement.
2. **Term and fees:** fixed term (typically 12 months, prepaid), priced by deployment scale (number of cameras/instances/sites) and scope; renewal and price escalation terms stated in the agreement.
3. **No redistribution:** no source-code redistribution, resale, sublicensing, or white-labeling unless a separate redistribution/OEM license is purchased. Employees and contractors may access source only under written confidentiality obligations.
4. **Updates and support:** included only if the agreement says so; major versions, custom features, and SLA support are separate.
5. **Usage verification:** the licensee provides reasonable usage reports on request and permits a lightweight audit (remote or documentary) to confirm compliance with the licensed scope. Under-licensed use must be trued up at the applicable rate.
6. **Termination:** immediate termination for non-payment or material breach; on termination the licensee stops all use and deletes all copies, and confirms deletion in writing.
7. **IP and feedback:** the copyright holder retains all intellectual property rights. Any feedback or contribution provided by the licensee may be used by the copyright holder without restriction or payment.
8. **Warranty and liability:** software is provided "as is" without warranty; the copyright holder's aggregate liability is capped at the fees paid in the 12 months preceding the claim, with no liability for indirect or consequential damages, unless a separate negotiated agreement says otherwise.
9. **No implied rights:** no rights are granted except those expressly stated in the signed agreement. No trademark, branding, or endorsement rights are granted.
10. **Governing law and disputes:** set in the signed agreement (default: the copyright holder's jurisdiction).

This outline is **not an offer** and does not create any commercial rights. Pricing and final terms are agreed individually in a written agreement.

## Contributions

By submitting a contribution (patch, pull request, issue text, design, or any other change) to this repository you agree that:

1. your contribution is licensed under PolyForm Noncommercial 1.0.0;
2. you are the author of the contribution or have all rights necessary to grant these licenses, and the contribution does not infringe third-party rights;
3. you grant the copyright holder a perpetual, worldwide, royalty-free, irrevocable, sublicensable license to use, modify, distribute, and **relicense your contribution under any terms, including commercial licenses**, and to waive moral rights to the extent permitted by law;
4. you are not entitled to compensation for the contribution unless separately agreed in writing, and the copyright holder is not obliged to use or merge it.

If you cannot grant these rights, do not submit the contribution.

## Trademarks and branding

"JFP", "JFP-Sensor-Interface", and the owner's names/logos are not licensed for commercial use, endorsement, or promotion. You may refer to the project factually (e.g. "built on JFP-Sensor-Interface") but may not imply partnership, certification, or endorsement without written permission.

## Vendored components

The `vendor/` directory contains copies of `jfp-contract` and `jfp-paradox-core`. Their source files and `Cargo.toml` files retain their original **MIT** license headers, and the upstream `jfp-paradox` repository is publicly available under MIT. They remain under MIT as required by their own terms; the sensor application code in this repository (everything outside `vendor/`) is licensed under PolyForm Noncommercial 1.0.0 as described above. MIT copies already published upstream remain available under MIT; this does not grant any rights to the sensor application code.

## Third-party dependencies

Rust dependencies listed in `Cargo.lock` keep their own licenses. They are not relicensed by this project. Do not add dependencies whose licenses are incompatible with this dual-license model.

## Reporting license violations or asking questions

Not sure whether your use is commercial? Ask before deploying: <jarohull@gmail.com>. Unauthorized commercial use terminates the non-commercial license under PolyForm Noncommercial 1.0.0 and may be pursued for infringement. If you discover unauthorized commercial use of this repository, please report it to <jarohull@gmail.com>.
