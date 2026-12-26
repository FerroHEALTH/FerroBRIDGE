<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The category crosswalks

For each priority category of Regulation (EU) 2025/327 Art 14(1), the
[interoperability component](interoperability-component.md) keeps a
crosswalk: the eHealth Network dataset, the Xt-EHR logical model and the HL7
Europe profiles, element by element, held to the vendored packages by a
test. The crosswalks are data in `eehrxf::crosswalk`, keyed on the Xt-EHR
element path, and `Category::crosswalks` names a category's crosswalks, one
per dataset. `Crosswalk::check` holds the rows of one crosswalk to the
packages they name.

<!-- toc -->

## The patient summary crosswalk

The eHealth Network *Guidelines on Patient Summary* (Release 3.4, §4), the
Xt-EHR `EHDSPatientSummary` logical model and the HL7 Europe Patient Summary
composition (`hl7.fhir.eu.eps` 1.0.0-ballot) describe one dataset three
ways. The crosswalk, under the `patient-summary` feature, names in each row:

- the eHealth Network element ids, such as `A.2.1.1` for allergies;
- the obligation the Xt-EHR obligations profile puts on a producer;
- the element or slice of the EPS composition that carries it, such as
  `Composition.section:sectionAllergies.entry:allergyOrIntolerance`;
- the profiles a FHIRconnect context may map to in order to feed it. The
  header, each section's narrative, its empty reason and its note have none,
  because the document is assembled around them.

Every section of the model has a row, and so does every header element a
producer must be able to populate. A test fails when an element a producer
`SHALL:able-to-populate` has no row, when a row names a slice the pinned EPS
profile lacks, or when one of the five required EPS sections (problems,
allergies, medications, procedures, devices) is uncovered. Two EPS sections
have no counterpart in the model and no row: vital signs and the general
patient history. The presented form, a rendering of the whole summary, has
no element in the EPS composition.

Two elements have a row and no openEHR content named to feed them, so a
product that writes the summary decides how it states them: the medical
alert (A.2.1.2), which a producer must be able to populate, and the
functional status (A.2.3.4).

### The openEHR sources of the patient summary entries

The crosswalk also names the openEHR content that feeds six entry rows, in
`SOURCES`, each with the section of FerroBRIDGE's patient summary template
that holds it:

| Entry row | Archetype | Template section |
|---|---|---|
| `EHDSPatientSummary.problems.problem` | `openEHR-EHR-EVALUATION.problem_diagnosis.v1` | Problem list |
| `EHDSPatientSummary.allergiesAndIntolerances.allergyIntolerance` | `openEHR-EHR-EVALUATION.adverse_reaction_risk.v2` | Allergies and intolerances |
| `EHDSPatientSummary.medicationSummary.medicationUse` | `openEHR-EHR-INSTRUCTION.medication_order.v3` | Medication summary |
| `EHDSPatientSummary.medicationSummary.medicationUse` | `openEHR-EHR-ACTION.medication.v1` | Medication summary |
| `EHDSPatientSummary.medicalDevicesAndImplants.deviceUse` | `openEHR-EHR-EVALUATION.device_summary.v0` | Medical devices |
| `EHDSPatientSummary.procedures.procedure` | `openEHR-EHR-ACTION.procedure.v1` | History of procedures |
| `EHDSPatientSummary.immunisations.immunisation` | `openEHR-EHR-ACTION.medication.v1` | Immunisations |

The template section is the placement criterion. A CDR often keeps the
current medication list as medication orders, and it may record a medicine
the patient takes as a medication action, so the medication summary takes
both. The same medication action in the immunisations section is a vaccine.
No entry is placed by reading its content. A test holds each source to the
vendored template.

The project writes a summary and takes none in: `$toopenehr` refuses one with
`422` and the issue code `not-supported`. A `MedicationStatement` says that
somebody uses a medicine, and the record holds an order or an action, so a
received statement would be stored as something the sender did not say. The
`euvac` project is the same.

The shipped `eps` mapping project has one root context,
`ferrobridge_eu_eps.context`. It maps the composition and enters each
section through the sub-context its section path names, as FHIRconnect's
sub-contexts do. Each sub-context writes its section and that section's
entries:

- `ferrobridge_eu_eps_problems.context` maps each problem or diagnosis of
  the problem list to a `condition-eu-core`: its name, onset, severity,
  resolution, certainty, body site and comment.
- `ferrobridge_eu_eps_allergies.context` maps each adverse reaction risk to
  an `allergyIntolerance-eu-core`: its substance, status, verification,
  criticality, category, onset, comment and each reaction (manifestation,
  severity, onset, route, description and substance), after the FHIRconnect
  mapping library's `adverse_reaction_risk.v2` and `adverse_reaction_event.v1`
  models.
- `ferrobridge_eu_eps_procedures.context` maps each procedure to a
  `procedure-eu-eps`: its name, its start and end or else the time of its
  careflow step, its body site, outcomes, complications and comment. The
  indication is its `reasonCode`, and the reason a step was carried out, such
  as why it was stopped, its `statusReason`. A procedure performed or
  completed is `completed`, one commenced `in-progress`, one suspended
  `on-hold`, one aborted `stopped` and one cancelled `not-done`. One that is
  only planned, requested, scheduled or postponed is not listed, and the
  summary counts it. One with no recorded step is `unknown`. The date of a
  `not-done` procedure is the day it was cancelled, which nothing else in the
  resource says.
- `ferrobridge_eu_eps_devices.context` maps each device a medical device
  summary details to a `deviceUseStatement-eu-eps` of its own: its start and
  end dates as the timing period, its body site, the description of the use,
  and a `device-eu-eps` `Device` with its name, its description and the
  summary's device type, the SNOMED CT code the IPS medical devices value set
  binds. A device with an end date is `completed`; any other takes the status
  of the type (current is `active`, previous `completed`). A device with no
  date or no status says that it is unknown. A type the patient never had is no
  device: the summary quotes it, and it says nothing of other devices.
- `ferrobridge_eu_eps_medication.context` maps each order and each action
  of the medication summary section to a `MedicationStatement-eu-eps`. An
  order's status is `unknown`, because no published crosswalk pairs an order
  with a statement status, and the template leaves out the order details, so
  its period carries the data absent reason `unknown`. An action's status
  follows its careflow step, since the archetype gives steps of different
  meaning one instruction state: a course completed and a prescription
  fulfilled are both "completed". The table below has every step. An action
  with no step goes by its state. Its time is the statement's
  `effectiveDateTime`, its clinical indication (`at0156`) the `reasonCode`,
  and the reason of the step (`at0021`) the `statusReason`.
- `ferrobridge_eu_eps_immunization.context` maps each action of the
  immunisations section at the careflow step "Dose administered" to a
  `completed` `immunization-eu-core`. An action at "Dose administration
  aborted" is a `completed` one with `isSubpotent` and the reason
  `partial`, because a part of the dose was given, and one at "Dose
  administration omitted" is `not-done`. An action at "Medication
  double checked" records no administration, so the mapping writes no
  `Immunization` for it.

| Step of `ACTION.medication.v1` | `MedicationStatement.status` |
|---|---|
| issued, dispensed, fulfilled, re-authorised, re-issued; prepared, double checked; course commenced, reviewed, minor change; dose administered, deferred, aborted | `active` |
| recommended, authorised, start set, course postponed | `intended` |
| course cancelled, prescription cancelled, dose omitted | `not-taken` |
| supply delayed, administrations suspended | `on-hold` |
| course stopped, major change, prescription invalid or expired | `stopped` |
| course completed | `completed` |
| re-issue suspended | `unknown` |
| awaiting authorisation, or no step | by the state: active, planned, postponed or scheduled `intended`, cancelled `not-taken`, suspended `on-hold`, aborted `stopped`, any other `unknown` |

Each step whose code says less than the step has the step's own words in
`statusReason.text`. A dose omitted is `not-taken` for that dose alone: the
course may go on. No specification governs the pairing: our own design, each
step held against the R4 definition of its code.

A document takes the run's sections with
`Document::with_mapped_composition`. A test runs the project over
compositions that hold a medicine as an order or an action, and a vaccine,
and checks that each lands in its own section. HL7's FHIR Validator checks
that document in the `fhir-validator` job.

## The medication crosswalks

The electronic prescription (Art 14(1)(b), feature `prescription`) and the
electronic dispensation (Art 14(1)(c), feature `dispensation`) are
crosswalked from the Xt-EHR `EHDSMedicationPrescription` and
`EHDSMedicationDispense` models to the HL7 Europe Medication Prescription
and Dispense profiles (`hl7.fhir.eu.mpd` 1.0.0), `MedicationRequest-eu-mpd`
and `MedicationDispense-eu-mpd`. The `medication` module reads and writes the
two datasets as Rust records against those profiles.

## The discharge report crosswalk

The discharge report (Art 14(1)(f), feature `discharge`) is described three
ways as well: the eHealth Network *Guideline on Hospital Discharge Report*
(Release 1.1, §4), the Xt-EHR `EHDSDischargeReport` logical model and the
HL7 Europe Hospital Discharge Report composition (`hl7.fhir.eu.hdr` 1.0.0).
A test fails when an element a producer must or should be able to populate
has no row, when a row names an element the HDR composition lacks or a
profile its section entries do not target, or when a row's producer
obligation differs from the Xt-EHR obligations profile.

The encounter is the composition's `encounter`, which the HDR profile
requires, so it has no section. The model's devices and procedures of the
patient history sit in the HDR sections for devices and past procedures,
and its presented form in the attachments section.

## The laboratory report crosswalk

Test results (Art 14(1)(e), feature `laboratory`) are crosswalked the same
way: the eHealth Network *Guideline on Laboratory Results* (Release 1.1, §4),
the Xt-EHR `EHDSLaboratoryReport` logical model and the HL7 Europe
Laboratory Report profiles (`hl7.fhir.eu.laboratory` 2.1.0). A laboratory
report keeps its header in the composition and its body in the
`DiagnosticReport` the composition names, so the crosswalk names elements of
both and `Crosswalk::check_with` checks it against both: the orders and their
supporting information sit in the `ServiceRequest` the report is based on,
the specimens in `specimen`, and the results in `result`, each an
`Observation-resultslab-eu-lab`.

## The imaging crosswalks

Imaging (Art 14(1)(d), feature `imaging`) names two things, the imaging
studies and the imaging reports, and the Xt-EHR package models each on its
own, so the crate carries two crosswalks. The imaging report crosswalk keys
on `EHDSImagingReport` and names the elements of the HL7 Europe Imaging
Report composition and the `DiagnosticReport` it names (`hl7.fhir.eu.imaging`
1.0.0-ballot); the imaging study crosswalk keys on `EHDSImagingStudy` and
names the elements of its `ImagingStudy` profile. Both name the element ids
of the eHealth Network *Guideline on Medical imaging studies and reports*
(Release 1.1): those of the report data set (§4.1) and those of the imaging
study manifest (§4.2). The four sections the composition requires (the
imaging study, the order, the history and the procedure) each have a row, as
does the study's DICOM Study Instance UID, the identifier the `ImagingStudy`
profile requires.
