<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# What works today

**Audience:** anyone who decides whether a lane fits, before installing it.

This page describes v0.0.50, the release you can download. It says for each
lane what works from that release as it is, what you add, and what does not
work. A lane is called working when a test shows a result at its end, and the
last column says how close that test is to your installation.

Each open point names its issue. All of them are planned for the next release,
v0.0.51.

<!-- toc -->

## The lanes

| Lane | Today | What you add | How it is tested |
|---|---|---|---|
| [The FHIRconnect operations](../integrate/operations.md) | Works from the release | Nothing for the [tutorial](../tutorials/first-mapping.md); your own mapping and template for your own data | The tutorial runs as written. The shipped laboratory project maps both ways |
| [The FHIR facade](../integrate/fhir-facade.md) | Works with the [shipped sets](#the-shipped-fhir-sets), or with a mapping and a template of your own | A CDR holding the templates, a patient index, an authorization server, a terminology server, a PostgreSQL database for `[state]` | Create, read and search against a real CDR. The family demo sends one `Condition` through the released products and finds it again |
| [The patient summary](../integrate/facade-documents.md#patientsummary-writes-the-patient-summary) | Works over the problems, allergies, medication orders, procedures and devices of the whole record | As for the facade, and the FHIR packages. By the patient's number it needs no `Patient` mapping, when the patient index answers PDQm | From sign-in to a shared summary against a real CDR and FerroSMART, with a stand-in for the patient index. With the released FerroEHR and FerroPIX: the summary by number, with the diagnosis sent before |
| Other European documents | The `eehrxf` crate writes and reads them. The server writes one for a composition a loaded context maps, and has no route that receives one ([#3095](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3095)) | As for the facade | In the crate, against HL7 Europe's profiles. The server's document route is tested with a mapping of the test |
| [The OMOP ETL](../integrate/omop-etl.md) | Works after set-up, in [these steps](../integrate/omop-etl.md#a-first-load-step-by-step), with the published OMOCL library that ships with the release | The OHDSI vocabulary from Athena, a source for each person's birth year and sex, a time zone | The steps run as written with the released FerroEHR and a made-up vocabulary: a laboratory result sent over HL7 v2 is a row in the database |
| [FHIR into OMOP](../integrate/omop-fhir-load.md) | Works after set-up | The vocabulary, the guide's maps and the value package, both taken from this repository ([#3099](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3099)) | Into a real database with a made-up vocabulary |
| [HL7 v2](../operate/hl7v2-face.md), laboratory results | An ORU^R01 is stored in the CDR with the shipped mapping | The template in the CDR, a patient index, a terminology server with the HL7 value maps, a sender declared through the operator API | With the released FerroEHR, FerroPIX, FerroTERM and FerroSMART: one result sent and found by a query |
| [HL7 v2](../operate/hl7v2-face.md), documents | A new letter, report or scan (MDM^T02) is stored in the CDR with the shipped mapping. Its replacement or cancellation is refused ([#3087](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3087)) | As for laboratory results | With the released FerroEHR, FerroPIX, FerroTERM and FerroSMART: one letter sent and found by a query |
| [HL7 v2](../operate/hl7v2-face.md), vaccinations | A VXU^V04 is stored in the CDR with the shipped mapping, the observations beside a vaccination as text | As for laboratory results | With the released FerroEHR, FerroPIX, FerroTERM and FerroSMART: one vaccination sent and found by a query |
| [HL7 v2](../operate/hl7v2-face.md), visits | An ADT message opens, changes, ends or withdraws the visit in the CDR with the shipped mapping | As for a laboratory result | A stay with a transfer, a discharge and its cancel, a death and a cancelled admission against the real CDR with a stand-in for the patient index, and a stay with the released products in the family demo |
| [HL7 v2](../operate/hl7v2-face.md), allergies | An allergy (`AL1`, `IAM`) is stored in the CDR with the shipped mapping, and goes out over FHIR ([which ones](../operate/hl7v2-face.md#allergies)) | As for laboratory results, and RxNorm or SNOMED CT on the terminology server for an allergy that has a code alone | Against the real CDR with a stand-in for the patient index |
| [HL7 v2](../operate/hl7v2-face.md), other clinical content | Read, checked and answered. No shipped mapping stores one in the CDR ([by message family](#hl7-v2-by-message-family)) | A mapping and a template of your own | Against a real CDR with a mapping of the test |
| [HL7 v2](../operate/hl7v2-face.md), patients | A registration reaches the patient index, gets its EHR and is answered `AA` | `[inbound]`, a patient index, a sender declared through the operator API | With the released FerroEHR, FerroPIX, FerroTERM and FerroSMART: a registration sent, and the patient found in the index and in the CDR |
| [The change feed](../integrate/change-feed.md) to a broker or to OMOP | Works after set-up | A PostgreSQL database for `[state]`; RabbitMQ, or the OMOP database | From a real CDR into OMOP. A real broker with a stand-in for the CDR |
| [The outbound FHIR lane](../integrate/fhir-outbound.md) | Sends what the facade can map | As for the facade, and a FHIR server that receives | With a stand-in for the CDR and for the receiving server |
| [The operator console](../operate/operator-console.md) | Works after set-up | An OpenID Provider, `[operator]`, and `[state]` to save mappings and settle failures | Every page against a stand-in for the bridge |

A stand-in is a small server the test writes itself. It answers as the real
one is specified to, and it proves less than the real one does.

## HL7 v2, by message family

What a message of each family leaves in the CDR or in the patient index, with the
shipped sets that run when [no mapping is named](../operate/hl7v2-face.md#what-a-site-needs-before-a-message-is-stored).
A mapping of your own can store more. The bridge asks the terminology server for
every translation of a code, over published maps.

| Family | What it carries | What is stored | The answer when nothing is |
|---|---|---|---|
| ADT A01, A04, A08 | An admission, an arrival, a change | The patient in the index and one EHR, with `[inbound]` on. The visit, as an encounter ([`hl7v2-visit`](hl7v2-visit-mapping.md)), and each allergy | `AA` with a warning when the patient is registered and the visit is not stored |
| ADT A05, A28, A31 | A planned admission, a person without a visit | The patient in the index and one EHR, with `[inbound]` on. No visit | `AE` with `[inbound]` off |
| ADT A02, A03, A06, A07, A11, A12, A13 | A transfer, an admission from the emergency department or the way back, a discharge, and what cancels one | The same visit, changed, ended or withdrawn. A death reaches the patient index too | `AE` |
| ADT A40, A47 | Two numbers of one person | The merge in the patient index, with `[inbound]` on. It has no clinical content | `AE` |
| Every other ADT event | Another change of the visit or the person | Nothing | `AE` |
| ORU R01 | Results | One composition for each report ([`hl7v2-laboratory`](hl7v2-laboratory-mapping.md)), whatever kind of result it is, with a PDF among them | `AE` |
| OUL R22, R23, R24 | Results by specimen or container | The same laboratory report. No test sends one the whole way to a CDR | `AE` |
| MDM T02 | A new document with its content | The document unchanged, with its type, author, time and state ([`hl7v2-document`](hl7v2-document-mapping.md)) | `AE` |
| MDM of another event | A document that is announced, changed, replaced or cancelled | Nothing ([#3087](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3087)) | `AR` |
| VXU V04 | Vaccinations, given or not | Each vaccination as an action ([`hl7v2-vaccination`](hl7v2-vaccination-mapping.md)) | `AE` |
| ORM O01, OML O21, OMG O19, RDE O11 | An order | Nothing. The numbers of an order reach the record with its result | `AE` |
| ORL O22 | The answer to a laboratory order | Nothing. It changes the state of an order | `AE` |
| SIU S12 | An appointment | Nothing | `AE` |
| BAR P01, P02, P12, DFT P03, P11 | Billing | Nothing | `AE` |
| REF I12, PPR PC1 | A referral, a problem of the patient | Nothing of the referral or the problem | `AE` |

- **An `AE` or an `AR` is listed under Failures**, with a `[state]` database. For a family that no mapping
  stores the entry says `message-refused`, and it does not yet name the family as the
  reason ([#3085](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3085)).
- **Part of a message can stay out while the rest is stored.** The `AA` then names it
  in a warning ([what the record does not hold](../operate/hl7v2-face.md#what-the-record-does-not-hold)).
- **An order is not stored on purpose.** It belongs in a record where the CDR is where
  an order is made or followed. A copy of an order that lives in another system would
  be a second truth that nobody closes.
- **An appointment and a bill do not belong in the record.** An appointment is a plan,
  which changes or lapses without anybody receiving care. What took place comes with
  ADT.

No specification governs which family is stored: it is FerroBRIDGE's own design.

## The shipped FHIR sets

The image holds mapping sets for the facade under
`/usr/share/ferrobridge/eehrxf`, the European data groups (`annex-x`) among
them. `[mappings] shipped` names the ones you run, several at once and beside
your own files ([`[mappings]`](../operate/configuration.md#mappings)).

- **Their templates have to be in the CDR.** The bridge stores them when
  `[mappings] store_templates` is on. Otherwise `ferrobridge mapping templates`
  writes them to files for the administrator of the CDR. Until the CDR serves one,
  the mappings that need it wait and everything else runs.
- **`annex-x` is tested in a real CDR from the shipped files.** Each clinical type
  is written, found by its searches, read back and compared field by field with what
  was sent. The family demo does it for a `Condition` with the released products.

## Results and summaries

- **A report that a laboratory takes back as a whole leaves no word in the record.** The
  composition is deleted, its earlier versions stay in the CDR, and the sender and Failures
  (`result-taken-back`) are told. A reader of the record sees nothing of it yet
  ([#3464](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3464)).
- **A diagnosis in an HL7 v2 message is not stored.** The `AA` names the segment (`DG1`)
  in a warning, and Failures lists it
  ([#3406](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3406)).
- **An allergy in an HL7 v2 message needs a code the terminology server knows, a severity or
  a reaction.** A bare code of a system the server does not hold, such as RxNorm or SNOMED CT,
  is told and listed under Failures, and not stored
  ([allergies](../operate/hl7v2-face.md#allergies)).
- **The record does not show that an allergy is missing.** When the CDR refuses an allergy of an
  HL7 v2 message, the sender is answered `AE` and Failures lists it. A doctor who reads the record
  or the patient summary sees nothing of it, and of a refused change only the earlier entry, which is
  out of date
  ([#3860](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3860),
  [what to do](../operate/hl7v2-face.md#an-allergy-the-cdr-does-not-take)).
- **Parts of two dosages can stand as one in the record.** Up to v0.0.43, a
  medicine sent with several dosages could keep a part of one beside the words
  of another: "1 tablet, oral" and "apply at night" was stored as "apply at
  night, oral". Two reference ranges of one result, each with one limit, could
  become one range. From v0.0.44 on they are never joined, but an upgrade changes no
  record that is already there ([#3333](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3333)).
  [How to find them](#find-an-entry-made-of-two-dosages) is below.
- **Parts of two names can stand as one person.** From v0.0.30 up to v0.0.43,
  with `[cdr] demographic` on, a `Patient`, `Practitioner` or `RelatedPerson`
  sent with several names could be stored with the given name of one and the
  family name of another: "Anna Müller" with the maiden name "Schmidt" became
  "Anna Schmidt". From v0.0.44 on each name is kept on its own, with what
  it is used for ([#3251](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3251)).
  Compare every person the source holds more than one `name` for.
- **Parts of two imaging studies can stand as one.** From v0.0.22 up to v0.0.43,
  a report with several `imagingStudy` entries could be stored with the Study
  Instance UID of one study and the description or start of another, and from
  v0.0.24 one with several `performer` organisations with the name of one and
  the identifier of another. The record holds one of each, so from v0.0.44 on
  such a write is refused
  ([#3333](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3333)). Compare
  every `DiagnosticReport` the source holds with more than one of either.

### Find an entry made of two dosages

The record alone does not show it, so compare it with what was sent.

1. In the source, take each `MedicationStatement` with more than one `dosage`,
   each `MedicationRequest` with more than one `dosageInstruction`, and each
   `Observation` with more than one `referenceRange`. With mappings of your own,
   take every resource with several entries in a list they write into one place.
2. If you cannot search the source, list the orders in the CDR that hold a route
   or a start beside their directions:

   ```sql
   SELECT e/ehr_id/value AS ehr_id, c/uid/value AS composition,
     i/activities[at0001]/description[at0002]/items[at0009]/value/value AS directions,
     i/activities[at0001]/description[at0002]/items[at0091]/value/value AS route,
     i/activities[at0001]/description[at0002]/items[at0113]/items[at0012]/value/value AS start
   FROM EHR e CONTAINS COMPOSITION c
     CONTAINS INSTRUCTION i[openEHR-EHR-INSTRUCTION.medication_order.v3]
   WHERE EXISTS i/activities[at0001]/description[at0002]/items[at0091]
     OR EXISTS i/activities[at0001]/description[at0002]/items[at0113]/items[at0012]
   ```

3. Compare the directions, the route, the start and the dose with the source.
   Where they come from two dosages, correct the record by the source.

For the dosages it concerns the sets `mpd` (from v0.0.16), `eps` (from v0.0.17),
`hdr` (from v0.0.23) and `annex-x` (from v0.0.30); for the ranges `annex-x` and
`laboratory` over FHIR (from v0.0.30). The query lists the orders in the current
version of each composition.

## After a merge in the patient index

Two persons who turn out to be one keep two EHRs in the CDR. These points are
open:

- A search and a summary cover both only when the patient index states every
  pseudonym of the person, as FerroPIX does from v0.0.74
  ([After a merge](../operate/configuration.md#after-a-merge)). With another index,
  do not take an answer about a merged patient for the whole record before you have
  checked it.
- After a merge is undone, results that came in meanwhile stay in the other
  person's EHR until somebody moves them
  ([After an undone merge](../operate/undone-merge.md)).
- A person of whom only the merged number has an EHR gets one under the current
  pseudonym with `ehr_policy = "create_on_first_write"`. With `"existing"` a new
  result is answered `AR` until somebody makes that EHR in the CDR
  ([Results of a merged patient](../operate/hl7v2-face.md#results-of-a-merged-patient)).
- One message that changes something in both records is refused.
- A write to the FHIR address of the merged patient goes to the survivor's EHR when
  the patient index marks the older pseudonym as `old`, as FerroPIX does from v0.0.74.
  With an index that marks none, such a write is refused with `422`.

## How this page stays true

A change that closes one of the issues above changes this page with it, and a
release moves the version at its top. The family demo, `e2e/family/run.sh`, runs the
released images of the family together, asks each lane for its result, and has to
pass before a release is tagged ([#3093](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3093)).
