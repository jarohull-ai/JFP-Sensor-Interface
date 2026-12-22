# Licensing

JFP-Sensor-Interface is **source-available under a dual-license model**:

| Use | License | Cost |
|---|---|---|
| Non-commercial (personal, research, evaluation, education, non-profits, public institutions, companies using it for non-commercial purposes) | [PolyForm Noncommercial 1.0.0](./LICENSE) | Free |
| Commercial (any use intended to produce revenue or commercial advantage) | Separate commercial license from the copyright holder | Contact the owner |

This file is a plain-language summary for orientation, not legal advice. The text of [`LICENSE`](./LICENSE) governs all non-commercial use. If the summary and the license text conflict, the license text wins.

## What is free

Under PolyForm Noncommercial 1.0.0 you may use, copy, modify, and distribute the software for **non-commercial purposes**, including:

- personal projects, study, experiments, and hobby use;
- research and testing for the benefit of public knowledge;
- use by charitable organizations, educational institutions, public research, public safety/health, environmental, and government institutions;
- **companies evaluating, researching, or prototyping with the software without commercial application**.

You must keep the `LICENSE` text and the `Required Notice:` line with any copy you distribute, and any modified version you distribute must carry the same license.

## What requires a commercial license

A separate paid commercial license is required for any use that is **not** a non-commercial purpose, in particular:

- deploying the software in production as part of a business, product, or paid service;
- embedding it in a commercial product or offering it as a hosted/SaaS service;
- internal business use that supports revenue or commercial operations (e.g. monitoring a commercial site, warehouse, store, or factory);
- reselling, sublicensing, or redistributing it as part of a commercial offering.

A commercial license can cover commercial use, redistribution, support, and relicensing terms agreed individually. Scope and price are negotiable.

## How to obtain a commercial license

Contact the copyright holder:

- GitHub: [@jarohull-ai](https://github.com/jarohull-ai)
- Open an issue titled **"Commercial license request"** (do not include confidential details in the issue; a private channel will be provided)
- Website: <https://shop.jfp-uk.uk>

Please include: organization name, intended use, deployment scale (number of cameras/instances), and whether you need redistribution rights.

## Contributions

By submitting a contribution (patch, pull request, issue text, or any other change) to this repository you agree that:

1. your contribution is licensed under PolyForm Noncommercial 1.0.0, and
2. you grant the copyright holder a perpetual, worldwide, royalty-free, irrevocable license to use, modify, distribute, and **relicense your contribution under other terms**, including commercial licenses.

If you cannot grant these rights, do not submit the contribution.

## Vendored components

The `vendor/` directory contains copies of `jfp-contract` and `jfp-paradox-core`. Their source files and `Cargo.toml` files carry their original **MIT** license headers, which are retained as required. Those vendored components remain available under their own terms; the rest of this repository is licensed under PolyForm Noncommercial 1.0.0 as described above.

## Third-party dependencies

Rust dependencies listed in `Cargo.lock` keep their own licenses. They are not relicensed by this project.
