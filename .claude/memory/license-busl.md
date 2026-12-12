---
name: license-busl
description: "The project's own code and text are under the Business Source License 1.1 on FerroEHR's and FerroTERM's terms (owner decision 2026-09-04, #12), replacing the 2026-09-03 Apache 2.0 choice; Apache 2.0 is the Change License four years after each version; ten open library crates are MIT OR Apache-2.0 from 2026-12-12"
metadata:
  node_type: memory
  type: project
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

The owner decided on 2026-09-04 (#12, merged in #13) that FerroBRIDGE's own
code and text are under the **Business Source License 1.1**, on the terms
FerroEHR and FerroTERM use. This replaced the Apache License 2.0 chosen on
2026-09-03 when the repository was created; that earlier choice is history,
not a second licence.

The terms, as `LICENSE` and `NOTICE` state them:

- Free to read, build, modify, and redistribute.
- Free for every non-production use and for non-commercial production use.
- A commercial licence from the Licensor for any other production use, always
  for a hosted, managed, or embedded service and for for-fee distribution.
  Since 2026-10-05 Cadasto B.V., the Licensor, handles the business side: a
  commercial licence or any business question goes to info@cadasto.com or
  <https://www.cadasto.com/contact/>, and `LICENSE` names that contact. The
  maintainer (MAINTAINERS.md) handles only the technical side.
- The Change License is Apache License 2.0, four years after each version.
- Contribution is inbound equals outbound under the same licence. There is no
  contributor licence agreement and no copyright assignment.

**The open library crates (owner decision 2026-12-12, #2768):** `eehrxf`,
`fhirconnect`, `openehr-mapping-core`, `fhir-search`, `ferrobridge-fhirpath`,
`ferrobridge-validator`, `ferrobridge-hl7v2`, `ferrobridge-term`, `fhir-types`
and `hl7v2-types` are **MIT OR Apache-2.0** for every version after that date;
earlier releases stay as published (BUSL-1.1, or Apache-2.0 alone for the two
generated crates). The same decision moved the open crates of the sibling
repositories; the servers, the `ferrohealth-*` platform crates and the rest of
this workspace (`omocl`, `omop-cdm`, `ferrobridge-operator-api`, the server,
the console, the tools) stay BUSL-1.1. A contribution to an open crate is
under the dual licence; the relicensing grant to the Licensor in
CONTRIBUTING.md stays.

**How to apply:**

- Every first-party file carries `SPDX-FileCopyrightText: Cadasto B.V.` and
  `SPDX-License-Identifier: BUSL-1.1` in its header, and in an open crate
  `SPDX-License-Identifier: MIT OR Apache-2.0` (generated files through
  `tools/fhir-codegen`). The pin-matrix guard (#15, `OPEN_CRATES` in
  `scripts/checks/versions.sh`) fails on an MIT or Apache-2.0 claim outside the
  open crates and on a BUSL-1.1 claim, a missing `LICENSE-MIT` or
  `LICENSE-APACHE`, or another manifest licence inside one.
- `LICENSE` names Apache 2.0 as the Change License. Nowhere else describes the
  project as a whole as Apache-licensed.
- `deny.toml` (#20) lists BUSL-1.1 exceptions for the workspace's BUSL crates
  only; the open crates pass on the global allow list.
- Vendored specifications and third-party material keep their upstream terms,
  recorded in a `PROVENANCE.md` beside each vendored tree
  (`.claude/rules/vendored-inputs.md`).
- The licence is decided per repository by the owner and never assumed from a
  sibling (see `sibling-projects.md`).
