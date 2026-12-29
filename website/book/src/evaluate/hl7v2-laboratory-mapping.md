<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Laboratory results over HL7 v2

**Audience:** those who judge how a laboratory result is stored, and those who
want a mapping of their own.

FerroBRIDGE ships a mapping and a template for laboratory results of any HL7 v2
sender: a laboratory system, or a device beside the patient. Each report of a
message becomes one composition. No specification governs the set: it is
FerroBRIDGE's own design, on the published archetypes of the openEHR Clinical
Knowledge Manager.

- The mapping is the FHIRconnect project `mappings/hl7v2-laboratory/`, which
  `eehrxf::mappings::hl7v2::LABORATORY` embeds. It reads a FHIR `DiagnosticReport`
  that claims the profile
  `https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-report`.
- The template is `ferrobridge_laboratory_report.v1.1.0`, in OPT 1.4 and English,
  at `templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt`. The CDR needs
  it before the first result, and `[mappings] store_templates = true` puts it there.
- The set runs when [no mapping is named](../operate/hl7v2-face.md#what-a-site-needs-before-a-message-is-stored),
  or when `[mappings] shipped` names `hl7v2-laboratory`.

## What is stored where

| In the message | In the composition |
|---|---|
| The test (OBR-4) | Test name |
| The order numbers (OBR-2, OBR-3) | Requester and Receiver order identifier |
| When the specimen was taken ([OBX-14, OBR-7 or SPM-17](../operate/hl7v2-face.md#times-without-a-time-zone)) | The time of the event. A period (OBR-7 to OBR-8) is an interval event with its start and its end. An event without a stated time is named `Time of measurement not stated` |
| When the report was issued (OBR-22) | Overall test status timestamp |
| The status of the report (OBR-25) | Overall test status |
| The specimen (SPM) | Specimen detail |
| The name of a result (OBX-3) | Analyte name |
| An organism with its antibiotics (OBX-4) | [An event of its own](../operate/hl7v2-face.md#results-that-belong-together), named "Result with results of its own". Results whose organism nobody named stand in one named "Panel of results", and the comment of each says so |
| Its value, bound and unit (OBX-5, OBX-6) | Analyte result. A repeated OBX-5 gives one element for each value, each named "Analyte result (one of several)" |
| Its range (OBX-7) | The words of the sender, in a comment element named "Reference range". Beside a number, a range of numbers such as `3.5-5.6`, `<5` or `>60` is also the normal range of the value, and `<5` leaves 5 out where `<=5` counts it in |
| The laboratory's comment on it (the NTE lines below the OBX) | Comment, one text with every line in its order. An empty NTE is an empty line between two others, and nothing at the end |
| Its comment on the whole order (the NTE lines below the OBR) | The Comment of the report, in the same way. A message about a part of the order adds one |
| Its flag (OBX-8) | Reference range guidance, as the sender wrote it, and the normal status of the value for the flags openEHR has too (`HHH` to `LLL`, and `N`) |
| Its status (OBX-11) | Result status. A test that is still pending (`I`) stands in the report as **Registered**, without a value, until its result comes |
| Its method (OBX-17) | Test method |
| The device that gave it (OBX-18) | Medical device, with that result |
| When it was analysed (OBX-19) | Analysis performed time |

A bound such as "< 5" stays a bound. A titre such as "1:80" keeps both numbers and
its sign. A ratio of two units, such as 5 mg to 100 mL, has no class in openEHR that
holds both units, so the bridge refuses it and drops no unit. A number
without a unit, such as an INR, is stored as a text that says so, or as a quantity with the
unit `1` when the source names its test as one
[without a unit](../operate/hl7v2-face.md#tests-without-a-unit). A result with no
value keeps its name and gets the reason as a null flavour, so it is never a missing
line.

## Codes

The mapping holds no list of codes. A test name, a unit, a flag and a specimen
type are stored as the sender wrote them, with the code system the message names.
A coded name is a coded text and one without a code a text, so a query finds a test
by its code (`defining_code`). A code whose sender names no coding system, or `L`, stands under
[one of that sender](../operate/hl7v2-face.md#tests-without-a-coding-system). To store LOINC
beside a sender's own codes, put a concept map on your terminology server and name it in
the source.

The status is the one exception, because the archetypes fix its codes. A result
that HL7 v2 calls preliminary, not verified or partial is stored as **Partial**:
FHIR says of such a result that its data "may be incomplete or unverified". The
archetype's Preliminary says "Verified early results", which the message does not
promise.

The status of the report (OBR-25) is stored as sent, but for one case: a report that calls
itself final and has a result that is not is stored as **Partial**
([results that are not final](../operate/hl7v2-face.md#results-that-are-not-final)). So read
the status of each result (`at0005`) when you query for values.

Each antibiotic is an analyte of its own, beside that of the organism. The analyte archetype says
in its Misuse that a susceptibility belongs in a cluster of its own. Those clusters are drafts that
are not published, hold a concentration as a quantity in two units alone (`<2/38` has no place) and
have no status for one antibiotic, so a withdrawn or a preliminary one would look valid. The bridge
therefore keeps the analyte until a published cluster holds what laboratories send.

## Finding a result

This AQL query lists the results of one record: the time and the name
of its event, which says when the time is not stated, the code and its system, the value
and the unit, the two ends of its normal range and its normal status, and for a result that
is no quantity its text and its flag.

```sql
SELECT o/data[at0001]/events[at0002]/time/value AS time,
  o/data[at0001]/events[at0002]/name/value AS event,
  a/items[at0024]/value/defining_code/code_string AS code,
  a/items[at0024]/value/defining_code/terminology_id/value AS system,
  a/items[at0001]/value/magnitude AS value,
  a/items[at0001]/value/units AS unit,
  a/items[at0001]/value/normal_range/lower/magnitude AS low,
  a/items[at0001]/value/normal_range/upper/magnitude AS high,
  a/items[at0001]/value/normal_status/code_string AS normal_status,
  a/items[at0001]/value/value AS text,
  a/items[at0004]/value/value AS flag
FROM EHR e CONTAINS COMPOSITION c
  CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]
  CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]
WHERE e/ehr_id/value = $ehr_id
```

Four things to know when you write your own query:

- **Never read an antibiotic without its event.** Two organisms of one culture have the same
  antibiotic with different answers. Take the event with it, and show the comment of the result: it
  says when nobody named the organism.
- **A row with a text and no number is a result.** An INR that came without a unit, and that
  its source does not name as a test without one, reads
  `8.0 (no unit given)`, and `value`, `unit`, `low`, `high` and `normal_status` are empty.
  Show the text, and read the flag in `flag`: only a quantity has a `normal_status`. A
  condition on `magnitude` does not find such a row. Never take a number out of the text:
  the unit may have been forgotten.
- A result with several answers gives a row for each of them. To take only results with
  one answer, name the element: `a/items[at0001 and name/value='Analyte result']`.
- `a/items[at0003]` finds the laboratory's comments and the range in words. Name the one
  you want: `a/items[at0003 and name/value='Comment']` or
  `a/items[at0003 and name/value='Reference range']`. A comment can have several lines. Lines that are not the
  laboratory's own (NTE-2) follow a line that says so: "From the orderer:" (`P`) or "From another
  system:" (`O`). "From the laboratory:" stands where its own lines go on.

## Reading a result over FHIR

A report goes out as the `DiagnosticReport` it came in as, and each result as an
`Observation` with its value, its status, the category `laboratory` and, as
`effectiveDateTime`, the time the specimen was taken. There are two ways to the results:

```http
GET [base]/Observation?patient=Patient/[id]&category=laboratory
GET [base]/DiagnosticReport?patient=Patient/[id]&_include=DiagnosticReport:result
```

**Use one of the two, never both.** They give one result under two ids, and nothing in the
answer says that the two are one result
([#3397](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3397)).

- **The first finds the results themselves**, by `patient`, `category`, `code` and `date`.
  Such a result does not name its report or its specimen. The specimen, the conclusion of
  the laboratory and the status of the report stand in the report alone, so take the second
  way when you need them: a potassium can be high because its specimen was haemolysed.
- **The second gives each report with its results.** The report names its specimens and has
  the conclusion.

Either way a result of a report that is entered in error is `entered-in-error`, and one of a
cancelled report is `cancelled`, whatever the status of the result itself. A result that is
itself entered in error stays so.

A result of the first way claims the profile `hl7v2-laboratory-result`. That profile is read
and searched alone: a create or an update under it is refused with `405`, since a result is
written with its report. `$tofhir` and the outbound lane give the report with each of its
results once, under the ids of the second way.

The comment of a result is its `note`, one with all lines. R4 has no `note` on a
`DiagnosticReport`, so the comment on an order goes out in the extension FHIR has for that
of R5, `http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.note`.

A titre goes out as `valueRatio`, with its bound on the numerator. A result with
several answers has a `component` for each. The range is one `referenceRange` with the
sender's words as its `text`, and with `low` and `high` beside a single number. R4 counts
both ends in, so the words say that `<5` leaves 5 out.

## What it does not carry

- The mapping writes no performer of a result (OBX-15, OBX-16, OBX-23 and OBX-25), and the run
  declares it as a loss. The HL7 v2 face stores the responsible observer (OBX-16) in the
  `feeder_audit` of the result, and a read gives them as `Observation.performer`.
- A result of samples over time, such as a waveform, has no class in the template.

## A mapping of your own

Take one when a national template or a local agreement asks for it. Copy the
project, change the template it names, and point `[mappings] directory` at the copy.

## The licence of the template

The template is adapted from archetypes of the openEHR Foundation and carries their
licence, Creative Commons Attribution-ShareAlike 4.0. The mapping files are under MIT
or Apache-2.0. `PROVENANCE.md` beside the template names each archetype with its
revision.
