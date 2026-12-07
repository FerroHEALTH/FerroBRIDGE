<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the HL7 FHIRPath test suite for FHIR R4

The suite and the input resources its tests name, vendored verbatim by
`scripts/vendor/fhirpath-tests.sh` (.claude/rules/vendored-inputs.md). Never
edit a file here: change the pin in docs/VERSIONS.md and re-run the script.

- Source: <https://github.com/FHIR/fhir-test-cases>
- Pin: commit `feda18337454adfeddc510d5e1afb6c3b9cb0dd9`
- Fetched: 2026-12-07
- Upstream licence: Apache License 2.0, the repository's `LICENSE.txt` file at the
  same commit, vendored beside this file
- Layout: the upstream paths, unchanged: `r4/fhirpath/tests-fhir-r4.xml` with its 1759 tests, and
  the 18 input resources it names under `r4/`
- Files: 20
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `3f858eacf1df32668041ade679b4f464a35fd0b8fe26ce7c6ef13805ba0bba8e`
- Use: the `fhirpath-r4` conformance corpus of the `ferrobridge-fhirpath`
  crate, read by its test suite and never shipped in the crate.
