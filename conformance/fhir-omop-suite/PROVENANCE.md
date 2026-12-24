<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Provenance: the FHIR to OMOP reference suite pass list

`pass-list.txt` records which R4 assertions of the reference test suite of the
HL7 FHIR to OMOP guide 2.0.0 pass, one assertion (its class and name) per
line, and the number of assertions on its `total` line. The suite is vendored
under `docs/specs/fhir-to-omop-suite/` at the commit docs/VERSIONS.md pins,
which the badge names (§f2o-120).

- Written by: `fhir_omop::suite::conformance_the_fhir_to_omop_suite_holds_its_pass_list`
  in `app/ferrobridge-server/tests/it/fhir_omop/suite/`, under
  `scripts/checks/conformance.sh --update`.
- Each input of the suite goes through the route's own maps, with the
  concepts of the testkit's synthetic vocabulary: no OHDSI vocabulary release
  is loaded, and the two concept ids the suite names for a blood pressure are
  given to it.
- An assertion that a row has an id passes when the row is written, since the
  CDM writer assigns every id.
- The four assertions of `TestMedicationRequestMap` do not apply: the guide
  has no map for a `MedicationRequest`, and the suite skips them for that
  reason. They are not in the total.
- `upstream.tsv` names the assertions that contradict the guide or read an
  input that is no valid R4 resource, each with its `upstream-report` issue.
- Never edit the list by hand.
