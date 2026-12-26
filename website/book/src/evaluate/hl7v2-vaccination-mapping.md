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
  before the first vaccination, and `[mappings] store_templates = true` puts it there.
- The set runs when [no mapping is named](../operate/hl7v2-face.md#what-a-site-needs-before-a-message-is-stored),
  or when `[mappings] shipped` names `hl7v2-vaccination`.

## What became of it

| In the message | The step of the action |
|---|---|
| Given (RXA-20 `CP`, or empty) | Dose administered |
| No vaccine (the vaccine code 998 of HL7 table 0292) | Dose administration omitted |
| Given in part (`PA`) | Dose administration aborted: "started but was subsequently aborted" |
| Refused (`RE`), not given (`NA`), or any reason in RXA-18 | Dose administration omitted: "withheld and not given" |

A vaccination that was not given is stored, since it is a fact about the
patient, and never as one that was.

## What is stored where

| In the message | In the composition |
|---|---|
| When (RXA-3) | The time of the action, and the start of the context. Without one both hold the moment of receipt, the Comment of the report says so, the `feeder_audit` names them as filled in, and the `AA` warns ([for who reads with AQL](#a-vaccination-without-a-time)) |
| The vaccine (RXA-5) | Medication item |
| The dose (RXA-6, RXA-7) | Dose; an amount without a unit is the Dose description, in the words of the message. 999 is read as "not known", with a unit or without one: no dose is stored, and the sender is told so where a dose was expected: not for a vaccination that was not given, nor for one a code of `NIP001` tells from history. A unit that is not kept is always named. That is the meaning the CDC guide for this message gives it; HL7 itself is silent, so it is FerroBRIDGE's own design |
| The batch, its expiry and the maker (RXA-15, RXA-16, RXA-17) | Batch ID, Expiry and Manufacturer |
| The route and the place on the body (RXR-1, RXR-2) | Route and Body site |
| Who gave it (RXA-10) | A participation of the action, as `performer`, and the composer. Of a vaccination told from history they only fill in the composer |
| Where it was given (RXA-11, or RXA-27 and RXA-28) | One Organisation with one address, in the extension of the action ([its parts](#where-it-was-given)) |
| Why it was not given (RXA-18) | Reason |
| What it was given for (RXA-19) | Clinical indication |
| A vaccination told from history, or a note (RXA-9) | Comment: a source with its code, a note as a text. A note that stands beside a source is kept as text, with the whole RXA, in `feeder_audit/original_content`, and the Comment of the report says that there is one |
| The order numbers (ORC-2, ORC-3) | The composition's `FEEDER_AUDIT` |

A comment with a code of the CDC table `NIP001` says that the vaccination was
told from history, and by whom. The mapping holds no list of codes: a vaccine, a
route, a site and a reason are stored as the sender wrote them, with the code
system the message names.

## A vaccination without a time

The openEHR Reference Model requires a time of the action, so a list made with AQL shows a
vaccination whose sender named none on the day it was received. The Comment of the report
(`at0007`) then holds this text:

`The message names no time for this vaccination. The time shown is the time it was received.`

An application that lists vaccinations reads that comment beside the time and shows no date
where it stands:

```sql
SELECT c/uid/value, a/time/value,
       a/description[at0017]/items[at0020]/value/value,
       c/context/other_context[at0001]/items[at0007]/value/value
FROM EHR e
  CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.report.v1]
    CONTAINS ACTION a[openEHR-EHR-ACTION.medication.v1]
WHERE e/ehr_id/value = $ehr_id
```

A report can have a second comment, that there is a note beside the source, so compare the
text. A sender that knows the year or the month alone writes that in RXA-3, and the time of
the action then has no more than that.

## Where it was given

RXA-27 names the place and RXA-28 gives its address. RXA-11, the older field, stands in
for the one that says nothing. It is one statement of a name and its address, so it is
used only when it does not contradict the later fields: no part of the two addresses
differs, and nor does the name of the facility, its number or the building where both
fields give one. Another ward, room or bed of the same building is not stored either, but
the address stands. Case and spaces do not count.

| In the message | In the composition |
|---|---|
| The facility, the building, the floor, the ward, the room and the bed (components 4, 7, 8, 1, 2 and 3 of RXA-27 or RXA-11) | The name of the organisation, in that order: `Synthetic clinic, Ward 3` |
| The description of the place (RXA-27.9) | Comment of the organisation, or its name when nothing else names the place |
| The number of the facility (component 4.2 of RXA-27 or RXA-11, with its kind in 4.3) | Identifier of the organisation: `urn:oid:2.999.7` for an `ISO` number |
| The street (RXA-28.1, .2 and .19, or RXA-11.9 and .10) | Address line |
| The city, the state, the postal code and the country (RXA-28.3 to .6, or RXA-11.11 to .14) | The same elements of the address |
| The county (RXA-28.9) | District/County |

The set has no row for any other part, such as the type of the address. The message is
then answered `AA` with one `ERR` for the field, of the severity `W`, warning. An RXA-11
that contradicts the later fields is not stored and is named in the same way: the bridge
never puts the name of one place beside the address of another. No specification governs
this: it is FerroBRIDGE's own design.

## Observations beside a vaccination

An OBX that stands with a vaccination says who paid for it, which leaflet the patient
got or how an earlier dose went. Which one it is stands only in its code, and those
codes differ by sender and by country. The bridge keeps the segments word for word with
the vaccination, in the composition's `feeder_audit/original_content`, the place the
openEHR Reference Model has for original content.

**No query finds them by their meaning.** The sender is told so: the message is answered
`AA` with one `ERR` for each of them, of the severity `I`, information. An application
that shows a vaccination should show this text beside it, above all because it can tell of
a reaction to an earlier dose. It reads:

```sql
SELECT c/uid/value, c/feeder_audit/original_content/value
FROM EHR e
  CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.report.v1]
    CONTAINS ACTION a[openEHR-EHR-ACTION.medication.v1]
WHERE e/ehr_id/value = $ehr_id
```

The value holds the OBX segments and their notes (NTE), each separated by a carriage
return, and `original_content/formalism` is `x-application/hl7-v2+er7`. An observation of
the patient that belongs to no vaccination is not kept this way: the message is refused.
[A setting for reactions and leaflets](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3168)
is planned.

## What it does not carry

- When the vaccination was entered (RXA-22). The run declares it as a loss.
- A change or a deletion (RXA-21 `U`, `D`). Such a message is
  [refused](../operate/hl7v2-face.md#vaccinations).

A vaccination that is sent again, alone or in a whole list, is
[stored once](../operate/hl7v2-face.md#a-document-or-a-vaccination-that-comes-again).

## The licence of the template

The template is adapted from archetypes of the openEHR Foundation and carries
their licence, Creative Commons Attribution-ShareAlike 4.0. The mapping files are
under MIT or Apache-2.0. `PROVENANCE.md` beside the template names each archetype
with its revision.
