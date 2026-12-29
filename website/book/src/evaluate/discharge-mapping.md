<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Discharge reports from openEHR

The `openehr` and `discharge` features map an openEHR discharge report to
the HL7 Europe Hospital Discharge Report 1.0.0 document, and map a received
discharge report document into openEHR. Regulation (EU) 2025/327 names
discharge reports as a priority category in Art 14(1)(f).

## The template

The openEHR international CKM publishes no discharge report template. By
the owner ruling on #116 of 2026-11-06, FerroBRIDGE writes its own ADL 2
template over published CKM archetypes only, as it does for the medication
template, and never a new archetype. The template is
`openEHR-EHR-COMPOSITION.ferrobridge_discharge_report.v1.2.0`:

| Node | CKM archetype | HDR section |
|---|---|---|
| the composition | `COMPOSITION.transfer_summary.v1`, whose context is the hospital stay | the `Composition` and its `encounter` |
| Diagnostic summary | `SECTION.adhoc.v1` holding `EVALUATION.problem_diagnosis.v1` | `sectionDiagnosticSummary` |
| Significant procedures | `SECTION.adhoc.v1` holding `ACTION.procedure.v1` | `sectionSignificantProcedures` |
| Discharge medications | `SECTION.adhoc.v1` holding `INSTRUCTION.medication_order.v3` | `sectionDischargeMedications` |
| Comment | an `ELEMENT` (`at0.1`, free text) the template adds to the composition's open `other_context` tree | none: a received report's composition names there the elements it does not carry, and a sent report names the comment in the hospital course narrative |

The CKM describes the transfer of care summary as a clinical report about "an
episode, or period, of care", conveying "diagnoses, investigation results,
management at discharge and plans for follow-up". The test suites build the
operational template from the template and the vendored archetypes at test
time.

## The shipped mapping

`HDR` is the project the crate ships under `mappings/hdr/`, and
`eehrxf::mappings` embeds it as text. Its one context,
`ferrobridge_eu_hdr.context`, starts at the composition and maps:

| openEHR | Hospital Discharge Report |
|---|---|
| the composition | `composition-eu-hdr`, of type LOINC `34105-7` |
| the composition's `context/start_time` and `context/end_time` | `encounter-eu-hdr`, its `period` |
| each `EVALUATION.problem_diagnosis.v1` of the diagnostic summary | one `condition-eu-core` entry of `sectionDiagnosticSummary`: its `code`, `onset[x]`, `assertedDate` extension, `severity`, `abatement[x]` from the date of resolution, `verificationStatus` and `clinicalStatus` as [the page on resources](../integrate/facade-documents.md) lists them, `bodySite` and `note` |
| each `ACTION.procedure.v1` of the significant procedures | one `procedure-eu-core` entry of `sectionSignificantProcedures`: its `status` from the careflow step, `code`, `performed[x]` from its start and end, or from the action's time when it has neither, `bodySite`, `reasonCode` from the indication, `statusReason` from the reason of the step, `outcome`, `complication` and `note` |
| each `ACTIVITY` of an `INSTRUCTION.medication_order.v3` of the discharge medications, so each medicine of an order of several | one `medicationRequest-eu-core` entry of `sectionDischargeMedications`: its `medicationCodeableConcept`, one `dosageInstruction` holding the overall directions as `text`, the route as `route`, the maximum dose as `maxDosePerPeriod` (several of either are named in the `text`) and the order start and planned stop as `timing.repeat.boundsPeriod`, whether it may be substituted and why not as `substitution`, and `note`, with `authoredOn` from the composition's `context/end_time` and `requester` from its `composer`; the order identifier as `identifier`, or as `groupIdentifier` where several medicines share it |

The template records neither the status nor the class of the stay, and
`encounter-eu-hdr` requires both. The mapping writes the status `finished`
and the class `IMP` from the v3 `ActCode` system, a member of the
`encounter-class-eu-hdr` value set, because a discharge report reports a
finished hospital stay. A procedure commenced is `in-progress`, one
performed or completed `completed`, one suspended `on-hold`, one aborted
`stopped` and one cancelled before it began `not-done`. A procedure that is
only planned, requested, scheduled or postponed is no entry, and the report
names what it leaves out of it. The date of a `not-done` procedure is the day
it was cancelled, and a procedure with no recorded step is `unknown`. An `INSTRUCTION` records
no request status, so a discharge medication is `unknown` and an `order`, as
in the MPD project. The orders are written with the report at the end of the
stay, so each is authored at the context's end time by the composer. A composer
nobody stated is no requester, and the order then has an `unknown` one. The
MyHealth@EU form requires both (`medicationRequest-hdr-myhealtheu`, 1..1
each) and refuses a report in which an order lacks either. A section is written
only when the composition holds an entry for it.

The archetypes code a problem's severity locally (mild, moderate, severe),
and R4 `Condition.severity` prefers SNOMED CT, so the local code is served
and a received severity is not read. R4 `Condition.verificationStatus`
requires `condition-ver-status`. A received `unconfirmed` or `provisional` is
stored as the status Preliminary or Working of the diagnosis, and goes out as the
same code. A received `confirmed` is named as not carried. A received
`clinicalStatus` is stored in the same status of the diagnosis and goes out as the same code, so a
diagnosis that was over at discharge never reads as one that is there now. One with a `clinicalStatus`
in words alone is left out and named. A received diagnosis that is
`refuted`, `differential` or `entered-in-error` is left out of the record and
named in the comment: "Not in the list: Pulmonary embolism, differential". A
refuted diagnosis is not listed, since the section holds the problems "as
they were recognised at the end of hospitalisation, after all examinations". The
narrative names its elements as left out. The profiles have no place for a problem's clinical description, a
procedure's method or type, or a medication order's `ACTIVITY.timing`, a
`DV_PARSABLE` no FHIRconnect data-type page pairs with R4 `Timing`.

## Mapping out of openEHR

`Mapping::to_fhir_with` maps a committed composition to a FHIR R4
`collection` Bundle: the composition, the encounter, every condition,
procedure and medication request, and one `Provenance` covering them.
`Document::with_mapped_composition` takes that Bundle into a discharge
report document. The run's `Composition` stays out,
because the document writes its own from the form. The encounter it names
becomes the document's encounter, every other resource becomes an entry, and
the method answers each section of the run placed in the form's slot by its
LOINC code, with the `fullUrl` of each entry. A section whose code names no
slot of the form, or an entry the run does not hold, is refused.

Every archetype element the composition holds that no mapping reads, such
as a clinical description, a method or an order's timing, is a `warning`
issue of the run's `OperationOutcome`, its `details` naming the element's
openEHR path. The document leaves that `OperationOutcome` out, because R4
`documents.html` §3.3.1 admits only entries the Composition references, so a
system that serves the report hands the run's outcome to its reader beside
the document.

`composition-eu-hdr` requires a discharge summary or a hospital course
section (`cmp-hdr-2`). Both are narrative sections the document assembly
writes from the paragraphs the system gives it, as the crosswalk records,
so a system adds the hospital course with `Document::with_section` beside
the mapped sections. `ReceivedDocument::validate` holds the whole document
to `bundle-eu-hdr` and to the profile of every entry through
`ferrobridge-validator`, and the suite validates a mapped report that way.

## Receiving a discharge report

`ReceivedDocument::category` names a document whose `Composition.type`
carries LOINC `34105-7` a discharge report, and `Category::profiles` names
`bundle-eu-hdr` and `composition-eu-hdr`, which `ReceivedDocument::check`
holds the document to. `Mapping::to_openehr` maps the document from its
`composition-eu-hdr` into one composition of the template, following the
composition's encounter and the entries of its three sections. The
document as received is kept in the composition's
`FEEDER_AUDIT.original_content`.

A stay that is `planned`, `cancelled` or `entered-in-error` is left out, and the comment names it:
"Not in the list: a visit or stay, status cancelled". The record then has no admission, so its
start is the time the letter was received, which the feeder audit names as filled in.

The template has no place for the status of the letter. A letter that is `entered-in-error` is
refused. One that is `preliminary` or `amended` is stored, and the comment says which status its
sender gave it.

The composition's `OperationOutcome` declares every mapping that runs only
out of openEHR (the fixed type, title, status and date, the encounter's
status and class, and the claimed profiles) and every composition field the
engine fills: the composer, the setting, the language and the territory.
Nothing the mapping does not carry is passed in silence.
