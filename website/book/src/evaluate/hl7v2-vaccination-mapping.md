<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Vaccinations over HL7 v2

**Audience:** those who judge how a vaccination is stored, and those who want a
mapping of their own.

FerroBRIDGE ships a mapping and a template for the vaccinations of any HL7 v2
sender (`VXU^V04`). Each vaccination (RXA) of a message becomes one composition.
No specification governs the set: it is FerroBRIDGE's own design, on the
published archetypes of the openEHR Clinical Knowledge Manager.

- The mapping is the FHIRconnect project `mappings/hl7v2-vaccination/`, which
  `eehrxf::mappings::hl7v2::VACCINATION` embeds. It reads a FHIR `Immunization`
  that claims the profile
  `https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-vaccination`.
- The template is `ferrobridge_vaccination.v1.0.0`, in OPT 1.4 and English, at
  `templates/hl7v2-vaccination/ferrobridge_vaccination.opt`. The CDR needs it
  before the first vaccination.

## What became of it

| In the message | The step of the action |
|---|---|
| Given (RXA-20 `CP`, or empty) | Dose administered |
| Given in part (`PA`) | Dose administration aborted: "started but was subsequently aborted" |
| Refused (`RE`), not given (`NA`), or any reason in RXA-18 | Dose administration omitted: "withheld and not given" |

A vaccination that was not given is stored, since it is a fact about the
patient, and never as one that was.

## What is stored where

| In the message | In the composition |
|---|---|
| When (RXA-3) | The time of the action |
| The vaccine (RXA-5) | Medication item |
| The dose (RXA-6, RXA-7) | Dose |
| The batch, its expiry and the maker (RXA-15, RXA-16, RXA-17) | Batch ID, Expiry and Manufacturer |
| The route and the place on the body (RXR-1, RXR-2) | Route and Body site |
| Who gave it (RXA-10) | A participation of the action, as `performer` |
| Why it was not given (RXA-18) | Reason |
| What it was given for (RXA-19) | Clinical indication |
| A vaccination told from history, or a note (RXA-9) | Comment |
| The order numbers (ORC-2, ORC-3) | The composition's `FEEDER_AUDIT` |

A comment with a code of the CDC table `NIP001` says that the vaccination was
told from history, and by whom. The mapping holds no list of codes: a vaccine, a
route, a site and a reason are stored as the sender wrote them, with the code
system the message names.

## What a later message does

A change (RXA-21 `U`) makes a new version of the same composition and a deletion
(`D`) deletes it. [The HL7 v2 face](../operate/hl7v2-face.md#vaccinations) says how
it is found and when a message is refused.

## What it does not carry

- Where the vaccination was given (RXA-11, RXA-27, RXA-28) and when it was entered
  (RXA-22). The run declares each as a loss.
- The observations beside a vaccination (OBX), such as who paid for it or which
  leaflet the patient got.

## The licence of the template

The template is adapted from archetypes of the openEHR Foundation and carries
their licence, Creative Commons Attribution-ShareAlike 4.0. The mapping files are
under MIT or Apache-2.0. `PROVENANCE.md` beside the template names each archetype
with its revision.
