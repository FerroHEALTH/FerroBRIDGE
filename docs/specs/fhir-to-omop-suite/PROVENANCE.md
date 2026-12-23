<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the reference test suite of the HL7 FHIR to OMOP guide

Vendored verbatim by `scripts/vendor/fhir-to-omop-suite.sh`
(.claude/rules/vendored-inputs.md). Never edit a file here: change the pin in
docs/VERSIONS.md and re-run the script.

- Source: <https://github.com/croeder-fhir-to-omop/matchbox_scripts>
- Pin: commit `0753ad40fc0e476ab6086449745c8904ec2deedd`
- Fetched: 2026-12-23
- Upstream licence: `Apache-2.0`, the repository's `LICENSE` file, vendored
  beside this file
- Layout: the upstream paths, unchanged
- Files: 40
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `7bace616a5acb86ee3917e3bb4dc688f71a6b0014f2492a89f28129c82dfbb22`

## What is here

The guide (`hl7.fhir.uv.omop` 2.0.0) requires a transformation engine to pass
the reference test suite it publishes (§f2o-120). Its page "Technical
Artifacts" points to the working group's reference tooling at
<https://github.com/croeder-fhir-to-omop>, links no other suite and gives this
one no version, so the commit is the version FerroBRIDGE names.

`tests/test_r4_fml_transforms.py` holds the R4 inputs and the assertions.
FerroBRIDGE never runs it: the corpus test reads the inputs and the names of
the assertions from the file, and states each expectation in Rust. The R5
half of the repository and its scripts are left out.

## Terms of the codes

`NOTICES.md` names the terminologies the inputs take codes from. The files
hold single codes with their display text, as the FHIR examples do, and no
part of a code system's hierarchy or release:

- LOINC: "Use of LOINC content is free" with the notice kept, which
  `NOTICES.md` carries.
- SNOMED CT: use needs a licence from SNOMED International or a national
  member. A reader outside a member country arranges their own.
- RxNorm, CVX, UCUM and the HL7 code systems: the terms `NOTICES.md` states.

No resource here is patient data: the authors wrote them for the tests.
