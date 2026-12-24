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
- The template is `ferrobridge_laboratory_report.v1.0.0`, in OPT 1.4 and English,
  at `templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt`. The CDR needs
  it before the first result.

## What is stored where

| In the message | In the composition |
|---|---|
| The test (OBR-4) | Test name |
| The order numbers (OBR-2, OBR-3) | Requester and Receiver order identifier |
| When the specimen was taken (OBR-7) | The time of the event |
| When the report was issued (OBR-22) | Overall test status timestamp |
| The status of the report (OBR-25) | Overall test status |
| The specimen (SPM) | Specimen detail |
| The name of a result (OBX-3) | Analyte name |
| Its value, bound and unit (OBX-5, OBX-6) | Analyte result |
| Its range (OBX-7) | The normal range of the value, or the comment when it is a text |
| Its flag (OBX-8) | Reference range guidance |
| Its status (OBX-11) | Result status |
| Its method (OBX-17) | Test method |
| The device that gave it (OBX-18) | Medical device, with that result |
| When it was analysed (OBX-19) | Analysis performed time |

A bound such as "< 5" stays a bound. A titre such as "1:80" keeps both numbers and
its sign. A ratio of two units, such as 5 mg to 100 mL, has no class in openEHR that
holds both units, so the run refuses the report and drops no unit. A result with no
value keeps its name and gets the reason as a null flavour, so it is never a missing
line.

## Codes

The mapping holds no list of codes. A test name, a unit, a flag and a specimen
type are stored as the sender wrote them, with the code system the message names.
A coded name is a coded text and one without a code a text, so a query finds a test
by its code (`defining_code`). To store LOINC beside a sender's own test
names, put a concept map on your terminology server.

The status is the one exception, because the archetypes fix its codes. A result
that HL7 v2 calls preliminary, not verified or partial is stored as **Partial**:
FHIR says of such a result that its data "may be incomplete or unverified". The
archetype's Preliminary says "Verified early results", which the message does not
promise.

## What it does not carry

- The performer of a result (OBX-15, OBX-16, OBX-23 and OBX-25) is not stored. The
  run declares it as a loss.
- A result of samples over time, such as a waveform, has no class in the template.

## A mapping of your own

Take one when a national template or a local agreement asks for it. Copy the
project, change the template it names, and point `[mappings] directory` at the copy.

## The licence of the template

The template is adapted from archetypes of the openEHR Foundation and carries their
licence, Creative Commons Attribution-ShareAlike 4.0. The mapping files are under MIT
or Apache-2.0. `PROVENANCE.md` beside the template names each archetype with its
revision.
