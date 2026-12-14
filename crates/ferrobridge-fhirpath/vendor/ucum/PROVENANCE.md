<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the UCUM essence

The machine-readable tables of The Unified Code for Units of Measure (UCUM),
vendored verbatim by `scripts/vendor/ucum.sh`
(.claude/rules/vendored-inputs.md). Never edit a file here: change the pin in
docs/VERSIONS.md and re-run the script.

- Source: <https://github.com/ucum-org/ucum>
- Pin: tag `v2.3`, commit `c6c598249f654635911746274b81696fff7fea1f`, path `ucum-essence.xml`
- File: `ucum-essence.xml`, 84949 bytes, sha256 `950c302aa4c2f5cc9409da6f94130874093b934f67af8bcd2a05f1e8c76d0784`
- Fetched: 2026-12-14
- Copyright: The Unified Code for Units of Measure (UCUM) is copyright
  1999-2024, Regenstrief Institute, Inc. All rights reserved.
- Upstream licence: the UCUM Copyright Notice and License, Version 1.2,
  vendored beside this file as `LICENSE.md` (sha256 `64c9ffb7a90df2f60c77d6586070dcd0b3418a89dc8ce37e576fa8f224f1c0dd`) and
  published at <https://unitsofmeasure.org/license>. The Work is provided on
  an "AS IS" BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND (Section 7
  of that licence). It is not covered by the licence of this repository.
- Use: embedded whole and unmodified in the `ferrobridge-fhirpath` crate,
  which reads the prefixes and unit atoms from it to compare and convert
  FHIRPath quantities, and ships this file and the licence beside it.
