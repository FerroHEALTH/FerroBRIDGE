<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the FerroEHR professional PERSON and ROLE definitions

Two ADL 2 archetypes, vendored verbatim by `scripts/vendor/ferroehr-professional.sh`
(.claude/rules/vendored-inputs.md), with the provenance their publisher keeps
beside them as `UPSTREAM-PROVENANCE.md`. Never edit a file here: change the
pins in docs/VERSIONS.md and re-run the script.

- Source: <https://github.com/FerroHEALTH/FerroEHR>, the definitions the reference CDR loads
  before it serves
- Pin: commit `855b4f8372f52e9c67954dafc7da9f7244a2e35f` (FerroEHR v6.0.0-rc9)
- File: `openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0.adls`, 7534 bytes, sha256 `e38d5ba5cbad202b6eca42fbb1bba391e6bc149dafc37bf917a2b3e72add0250`, path `deploy/definitions/professional/openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0.adls`
- File: `openEHR-DEMOGRAPHIC-ROLE.healthcare_professional.v1.0.0.adls`, 8884 bytes, sha256 `5b17c6f01e62a9deeef178c9bf932c56e4b55f9b5d0b77873d046e8e39673c0d`, path `deploy/definitions/professional/openEHR-DEMOGRAPHIC-ROLE.healthcare_professional.v1.0.0.adls`
- Fetched: 2026-12-10
- Licence: each archetype states its own in `other_details["licence"]`, the
  Creative Commons Attribution-ShareAlike 3.0 License, as an adaptation of the
  openEHR CKM archetypes its `derived_from` entry and `UPSTREAM-PROVENANCE.md`
  name (copyright openEHR Foundation).
- Use: test fixtures for a party context over an id-coded ADL 2 template and
  for the party binding of the reference CDR, read by the FerroBRIDGE test
  suites and never shipped in a crate (the testkit crate is
  `publish = false`).
