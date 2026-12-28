<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Visits over HL7 v2

**Audience:** those who judge how a visit is stored, and those who want a mapping
of their own.

FerroBRIDGE ships a mapping and a template for the visits of any HL7 v2 sender
that sends ADT messages. One visit number is one composition. How the messages
change it is in [the HL7 v2 face](../operate/hl7v2-face.md#visits). No
specification governs the set: it is FerroBRIDGE's own design, on the published
archetypes of the openEHR Clinical Knowledge Manager.

- The mapping is the FHIRconnect project `mappings/hl7v2-visit/`, which
  `eehrxf::mappings::hl7v2::VISIT` embeds. It reads a FHIR `Encounter` that claims
  the profile `https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-visit`, and
  writes one back.
- The template is `ferrobridge_visit.v1.0.0`, in OPT 1.4 and English, at
  `templates/hl7v2-visit/ferrobridge_visit.opt`. The CDR needs it before the first
  visit.

## What is stored where

| In the message | In the composition |
|---|---|
| Admission (PV1-44, or the event's time) | Start time of the context |
| Discharge (PV1-45, or the event's time) | End time of the context |
| Place (PV1-3) | Location: ward, room and bed as one text |
| Servicing facility (PV1-39) | Health care facility |
| Attending, referring and consulting doctor (PV1-7 to PV1-9) | Participations |
| Patient class and admission type (PV1-2, PV1-4) | Contact type, once each |
| Admit reason (PV2-3) | Presenting problem |
| Death (PID-29, PID-30) | Date/time of death, in a death summary |
| Visit number (PV1-19) | An identifier in the `FEEDER_AUDIT` |

The composer is the operator (EVN-5), or the system that sent the message when it names none
([a visit that names no clinician](../operate/hl7v2-face.md#a-visit-that-names-no-clinician)).

## What it does not carry

- Each field of PV1-7 to PV1-9 gives one doctor, the first. A further one stands in the
  segment as it was sent, and the sender is told.

- A FHIR read of the visit names each doctor and not the part they take. The
  composition has it.
- The hospital service (PV1-10), the discharge disposition (PV1-36) and the other fields
  of PV1 and PV2 have no place as data. The composition keeps both segments as they were
  sent, and the sender is told
  ([what the record does not hold](../operate/hl7v2-face.md#what-the-record-does-not-hold)).
- The cause of a death is not stored, since the message has none.
- The patient's name and birth date are not in the composition. The patient index
  has them.
