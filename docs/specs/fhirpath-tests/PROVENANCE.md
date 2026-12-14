<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the HL7 FHIRPath test suite for FHIR R4

The suite and the input resources its tests name, vendored verbatim by
`scripts/vendor/fhirpath-tests.sh` (.claude/rules/vendored-inputs.md). Never
edit a file here: change the pin in docs/VERSIONS.md and re-run the script.

- Source: <https://github.com/FHIR/fhir-test-cases>
- Pin: commit `7872e11b347d9662703c3c2944ea2d53d9b387e4`
- Fetched: 2026-12-14
- Upstream licence: Apache License 2.0, the repository's `LICENSE.txt` file at the
  same commit, vendored beside this file
- Layout: the upstream paths, unchanged: `r4/fhirpath/tests-fhir-r4.xml` with its 1774 tests, and
  the 18 input resources it names under `r4/`
- Files: 20
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `9e381a21082dc7cdcca365fedfa490986aeeed0ba60c99f16b5c72b54368a035`
- Use: the `fhirpath-r4` conformance corpus of the `ferrobridge-fhirpath`
  crate, read by its test suite and never shipped in the crate.
