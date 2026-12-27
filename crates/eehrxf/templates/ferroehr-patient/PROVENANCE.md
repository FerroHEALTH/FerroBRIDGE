<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the FerroEHR patient PERSON definitions

Two ADL 2 archetypes and `former.sha256`, vendored verbatim by `scripts/vendor/ferroehr-patient.sh`
(.claude/rules/vendored-inputs.md), with the provenance its publisher keeps
beside it as `UPSTREAM-PROVENANCE.md`. Never edit a file here: change the
pin in docs/VERSIONS.md and re-run the script.

- Source: <https://github.com/FerroHEALTH/FerroEHR>, the definitions the reference CDR loads
  before it serves
- File: `openEHR-DEMOGRAPHIC-PERSON.patient.v1.0.0.adls`, 18005 bytes, sha256 `803899d103437837a955089b7fd5b7333522d35e80a0055cd3c1db9a7a35ae92`, commit `9ecc070f1801effc73a92d21b8096df3ed154b04`, path `deploy/definitions/patient/openEHR-DEMOGRAPHIC-PERSON.patient.v1.0.0.adls`
- File: `openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0.adls`, 18401 bytes, sha256 `6dae7c3e3b24b5d93bca992d899b50d9e74ba1f051810437fc4d9e286cd2967c`, commit `02c986e0514b3fc03df064de151a521345a4fbc8`, path `deploy/definitions/patient/openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0.adls`
- File: `former.sha256`, commit `02c986e0514b3fc03df064de151a521345a4fbc8`, path `deploy/definitions/former.sha256`: the texts earlier
  releases of FerroEHR shipped under the id of a definition that has gained
  something since
- Fetched: 2026-12-27
- Licence: each archetype states its own in `other_details["licence"]`, the
  Creative Commons Attribution-ShareAlike 3.0 License, as an adaptation of the
  openEHR CKM archetypes its `derived_from` entry and `UPSTREAM-PROVENANCE.md`
  name (copyright openEHR Foundation).
- Use: the templates of the Patient party contexts of `annex-x`, embedded in the
  server, and the fixtures of its cases. The server writes the present one and
  reads both. It takes a CDR that holds a text `former.sha256` lists as one that
  holds the present text.
