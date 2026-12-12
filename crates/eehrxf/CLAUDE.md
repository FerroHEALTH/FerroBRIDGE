<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# eehrxf

The European interoperability software component of an EHR system under
Regulation (EU) 2025/327 (Art 2(2)(n), Art 25(1)), hand-written over
`fhir-types`, `fhirconnect` and the openEHR crates. It moved here from
FerroFED with #1314 (FerroFED commit
`3d5fd9c525ad0c79eb95fed89e211c396b72d717`, where it was built up to 0.0.40
and never published); every component change is made here, and FerroFED
depends on the published crate by exact version.

The oracles are the Regulation, the draft Art 15 implementing act of
2026-11-23 (`docs/specs/ehds-eehrxf-draft/`), which leads for the data sets
and their metadata, the published proxies it builds on (the Xt-EHR EHDS
Logical Information Models, crosswalked to the draft by `draft`, and the
HL7 Europe guides vendored under `docs/specs/eu-*`), FHIR R4 and openEHR. Cite the section for every
conformance-relevant decision.

## Boundaries

- One feature per Art 14(1) category and one per serialisation: `fhir-r4`
  compiles no openEHR crate, and `openehr` turns on `fhir-r4`. Every feature
  and every pair of features builds and lints
  (`cargo hack --feature-powerset --depth 2`).
- The crate depends on no logging component and on no application, so the
  two harmonised components stay independent of each other (Art 2(2)(n) and
  (o)). A gateway's routes, stored queries and access record live in the
  gateway, never here.
- Full profile validation of a received document is `ferrobridge-validator`;
  `receive` holds a document to the document rules and its profiles'
  cardinalities, fixed and pattern values and slices, and names every
  constraint it does not evaluate.
- No mapping language and no per-category mapping code are authored here:
  FHIRconnect files are the input, run through `fhirconnect`. The
  FHIRconnect projects the component ships live under `mappings/<project>/`,
  packaged with the crate and embedded by `mappings`, so a system that
  depends on the published crate runs the files the tests run.
  `fhirconnect`'s round trips read the same directories.

## Tests

The integration tests read the registry tarballs under `docs/specs/eu-*`,
`docs/specs/ehdsi-mvc`, `docs/specs/fr-ans` and the pages under
`docs/specs/fhir-r4`, all written by `scripts/vendor/eehrxf.sh`. A suite that
holds a patient summary document to the vendored profiles also writes it to
the directory `EEHRXF_EMIT_DIR` names, for a run of HL7's FHIR Validator.
