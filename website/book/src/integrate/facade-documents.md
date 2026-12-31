<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Documents and the patient summary

**Audience:** integrators who read documents from the facade, and compliance
readers checking the EEHRxF document routes.

How the facade assembles a document Bundle, serves the IHE MHD Document
Responder, writes the patient summary and serves the EEHRxF Annex X data
groups.

Each of them reads compositions of FerroBRIDGE's own templates, or of a
template you map yourself, and the template has to be in the CDR first. The
steps to load the shipped ones are not in this book yet
([#3094](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3094)). The server
receives no document
([#3095](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3095)).
[What works today](../evaluate/what-works-today.md) has every lane.

<!-- toc -->

## `Composition/$document` assembles a document

FHIR R4 defines `Composition/$document`
(<https://hl7.org/fhir/R4/composition-operation-document.html>) and leaves the
assembly to the server. For a Composition a loaded context maps, such as
`Composition-eu-lab`, the facade reads the Composition as a read would and
answers a Bundle of `type` `document`:

- its `identifier` is a name-based UUID of the composition version the
  content came from, so one version always names one document, and its
  `timestamp` is the moment of assembly;
- entry 0 is the Composition, and every resource the context's outbound run
  creates follows it, in the order the run creates them, each with the URL a
  read answers it at as its `fullUrl`.

How the Bundle is assembled is FerroBRIDGE's own design. The server stores no
document and reads no `GraphDefinition`, so `persist=true` and any `graph` are
refused with a `400` `OperationOutcome` rather than ignored; `persist=false`
is honoured. A Composition named by the URL of another server is refused the
same way. The operation is declared on `Composition` in the
`CapabilityStatement`. The R4 `OperationDefinition` describes the document as
wrapped inside a search Bundle; the facade answers the document Bundle itself.
The document is the one MHD Retrieve Document [ITI-68] reads, so it answers in
`application/fhir+xml` when `_format` or `Accept` asks for XML, and `406` for
a media type that is neither FHIR format (ITI TF-2: 3.68.4.1.3).

## The IHE MHD Document Responder

With `[facade.mhd]` on, the facade is the IHE MHD 4.2.3 Document Responder and
answers all three of its transactions, each Required (ITI TF-1: Table
33.1-1). It serves `DocumentReference` and `List` itself, and its
`CapabilityStatement` instantiates
`https://profiles.ihe.net/ITI/MHD/CapabilityStatement/IHE.MHD.DocumentResponder`.
That statement also lists `Binary` read, which the facade does not serve: a
Consumer retrieves each document at the `$document` URL its
`DocumentReference` names, so the facade's own statement lists no `Binary`.

```mermaid
sequenceDiagram
    participant Consumer as Document Consumer
    participant Bridge as FerroBRIDGE
    participant CDR
    Consumer->>Bridge: GET /fhir/DocumentReference?patient=…&status=current [ITI-67]
    Bridge->>CDR: AQL: the latest version of each document composition of the EHR
    CDR-->>Bridge: rows
    Bridge-->>Consumer: searchset of DocumentReference
    Consumer->>Bridge: GET content.attachment.url [ITI-68]
    Bridge-->>Consumer: the document Bundle, JSON or XML
```

- **The documents** are the compositions of every template a Composition
  context maps, at their latest version, or at the finished version below a
  [draft](fhir-facade.md#drafts). A `DocumentReference` describes one
  of them: its `id` is the Composition's, its content the draft EEHRxF Annex
  III Table 1 description `eehrxf` writes of the document `$document`
  assembles, its document category the Composition's first `category`, and
  its `content.attachment.url` the full `$document` URL. A Composition with
  no `category` cannot be described: a search leaves it out and names it in
  a warning of the searchset's `OperationOutcome` (ITI TF-2: 3.67.4.2.2),
  and a read of its `DocumentReference` answers `422` with an
  `OperationOutcome` naming the missing `documentCategory`.
- **Find Document References [ITI-67]** takes every parameter the Responder
  SHALL process (ITI TF-2: 3.67.4.1.2.1) by `GET` and by `POST _search`, and
  matches each against the element the description fills; an element the
  description leaves empty, such as `content.attachment.creation` or
  `context.facilityType`, matches no value. `author.given` and
  `author.family` read the name of each author the document holds.
- **Find Document Lists [ITI-66]** answers one SubmissionSet per CONTRIBUTION
  that committed the version given of a document composition: its `id` the
  CONTRIBUTION's uid, its `date` the commit time, its `ihe-sourceId` the
  committing system, and an entry per document. No Folder is kept, so
  `code=folder` finds none. Mapping a CONTRIBUTION to a SubmissionSet is
  FerroBRIDGE's own design.
- **Parameters** this server does not support are ignored, as MHD asks
  (ITI TF-2: 3.66.4.1.2, 3.67.4.1.2), and named in an `OperationOutcome`
  entry of the searchset; the `self` link names only the parameters the
  search applied. `Prefer: handling=strict` refuses them with a `400`
  (<https://hl7.org/fhir/R4/search.html>). A search names `patient` or
  `patient.identifier`, or reaches the compartment of a `patient/` token; any
  other search is a `400`, since documents are listed one EHR at a time.
- **Both formats.** Each answer is FHIR JSON, or FHIR XML when `_format` or
  `Accept` asks (ITI TF-2: 3.67.4.1.2.2). The facade's other resources stay
  JSON only.
- **The endpoint.** With `[facade.endpoint]` on as well, `Endpoint/mhd` names
  the Responder, its `payloadType` the IHE format code
  `urn:ihe:iti:xds:2017:mimeTypeSufficient` and its `payloadMimeType`
  `application/fhir+json` and `application/fhir+xml`.

## `Patient/$summary` writes the patient summary

**The summary does not say when an allergy is missing.** An allergy of an HL7 v2 message that the CDR
refused is not in the record (of a refused change, the earlier entry stands and is out of date), and neither the summary nor a FHIR search shows that it arrived
([#3860](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3860)). Only the sender and the
[failures queue](../operate/hl7v2-face.md#an-allergy-the-cdr-does-not-take) know of it.

With `[facade.summary]` on, the facade answers the IPS operation (HL7 IPS
2.0.1, `OperationDefinition/summary`): a `document` Bundle generated on demand
from the latest information the CDR holds. Name the patient in one of two ways:

| Request | Who the patient is |
|---|---|
| `GET /fhir/Patient/$summary?identifier=[system]\|[value]` | the patient [`[identity_source]`](../operate/configuration.md#identity_source) answers for the number: one of its `source_domains`, percent-encoded `%7C` for the bar |
| `GET /fhir/Patient/{id}/$summary` | the `PERSON` of the CDR that the loaded `Patient` party context renders; it needs `[cdr] demographic` |

- By number, the name, date of birth and sex come from the identity source
  over IHE PDQm (ITI-78). The CDR needs no demographics of its own, and is
  asked for none. The document carries the patient's numbers in your
  `source_domains`, and neither the pseudonym of the record nor the identity
  source's own id. A number nobody is known by answers `404`. An answer that
  holds no single active patient is a `422`, and an identity source that does
  not answer a `503`.
- By id, all of it comes from the CDR's demographic `PERSON`.
- The record is every current composition of the patient's EHR that holds an
  evaluation, an instruction or an action, whatever its template. An entry is
  found by its archetype, under any section or none, and mapped by the
  `eehrxf` EPS project:

  | Section | Archetype |
  |---|---|
  | Problems, or past problems when the record says that they are over | `EVALUATION.problem_diagnosis.v1` |
  | Allergies and intolerances | `EVALUATION.adverse_reaction_risk.v2` |
  | Medication summary | `INSTRUCTION.medication_order.v3` |
  | History of procedures | `ACTION.procedure.v1` |
  | Medical devices | `EVALUATION.device_summary.v0` |

  `ACTION.medication.v1` records a medicine taken and a vaccine given alike.
  It is listed in the medication summary under a "Medication summary" section
  (`SECTION.adhoc.v1`) and in the immunisations under
  `SECTION.immunisation_list.v0` or in a composition of the shipped
  [vaccination template](../evaluate/hl7v2-vaccination-mapping.md). Anywhere else
  both sections count it and neither lists it.
- A section names the document and the date its entries come from as soon as
  one stands outside the patient summary template
  (`openEHR-EHR-COMPOSITION.ferrobridge_patient_summary.v1.1.0`).
- What the record holds and the summary does not list is counted in the
  section and named by archetype, never by value: another version or a
  specialisation of an archetype above, an entry the mapping refuses, an
  entry that would break the document's profile, and an entry whose subject is
  another person than the patient.
- An entry two compositions hold is listed once when both carry the same
  `uid`, or the same identifier of the same originating system in their
  `FEEDER_AUDIT`, and record the same content. A `LINK` does not count, since
  it relates two items without saying they are one. In every other case both
  are listed.
- A code in no preferred system of
  the eHealth Network Guidelines on Patient Summary is asked of the
  terminology server's `ConceptMap/$translate`, and every `equivalent` or
  `equal` match is added beside the recorded code.
- A code system the record keeps under a short name, such as an openEHR
  terminology id, goes out by the address the terminology server registers for
  that name (`NamingSystem` search). SNOMED CT, LOINC and ICD-10 need no server.
  A name nobody registers stays as recorded, and the section's narrative says so.
- The project feeds the problems, the allergies and intolerances, the
  medication summary, the history of procedures, the medical devices and the
  immunisations, which covers every section either form requires.
- A required section with no entry says that nothing is recorded, never that
  the patient has none. The IPS form gives the empty reason `unavailable`,
  which the IPS guide names for a source with no information about a section
  (IPS 2.0.1, *Empty Sections and Missing Data*); the European forms give
  `unknown` of HL7 Data Absent Reason, the code system draft EEHRxF Annex IV
  binds. The narrative says in words that nothing is recorded and that this
  does not mean the patient has none. A patient with no EHR has an empty
  record and gets the same.
- `nilknown` stands only where the record itself states that the patient has
  none: FHIR R4 defines it as "a positive statement by a clinical user, and
  not a default position asserted by a computer system in the lack of other
  information". That statement is `EVALUATION.exclusion_global.v1`, for
  problems, medication, procedures or adverse reactions, and the narrative
  quotes it with its document and date. The European forms give `as-text`,
  the code draft EEHRxF Annex IV asks where only text holds the information.
  "No known allergy" recorded as a coded entry is carried as that entry.
- A status in words never keeps the summary from its reader. An allergy or a
  problem whose certainty is in words is listed, with the words in its `note`. An
  allergy whose clinical status is in words, or that has none, cannot be an entry:
  FHIR R4 asks for a coded one (`ait-1`). The narrative of the section quotes it,
  with its clinical status, its certainty and its criticality.
- A document with a newer version that is not finished is given as it was last
  finished, and each section one of the two holds an entry of says how many there
  are. `Composition/{id}/$document` has the mark `later-draft` in the
  `meta.tag` of its `Composition`.
- A required section no openEHR content feeds would carry `unavailable` in the
  IPS form and `unsupported` in the European forms, with a narrative saying
  this server does not supply it.
- `profile` selects the `Composition` profile: the IPS
  `Composition-uv-ips` (2.0.1) by default, the HL7 Europe Patient Summary
  `composition-eu-eps` (1.0.0-ballot), or the MyHealth@EU Core
  `composition-myhealtheu-core` (1.0.1). The MyHealth@EU profile answers
  the HL7 Europe form, which it constrains, and asks the terminology server
  for the ICD-10 coding of each problem and the ATC coding of each allergen
  (the value sets Core binds `Condition.code` and `AllergyIntolerance.code`
  to), added beside the recorded code. A concept the server maps to neither
  keeps its recorded codes and is counted in the log. Any other profile
  answers `400` with `not-supported`.
- Before it is served, the document is validated in process against the
  `Bundle` profile of its form over the packages `[facade] packages`
  names. A document that breaks it answers `422` with the validator's
  issues and is never served.
- The CDR is read as the caller: under `[cdr.endpoint.credentials.onward]`
  a patient's token is exchanged for the CDR's own (a `patients` issuer,
  FerroSMART in a FerroHEALTH deployment: [Running behind FerroSMART](../operate/behind-ferrosmart.md#the-patient-summary-reads-ferroehr-as-the-patient)),
  so the CDR applies the patient's own access rules. A `patient/` token
  launched for another patient answers `404`, and the CDR is never asked.
  Each access writes one access record that names the caller and the
  patient's EHR.

The read path, the empty reasons, the `404` for another patient and the
refusal of an invalid document are FerroBRIDGE's own design.

## The EEHRxF Annex X data groups as resources

Art 7(2) of the draft EEHRxF implementing act (Have your say initiative
17512, 2026-11-23) exchanges the 33 common data groups of its Annex X as
individual resources as well as inside documents. The `eehrxf` crate ships
the FHIRconnect project that serves them, `crates/eehrxf/mappings/annex-x/`
(`eehrxf::mappings::ANNEX_X`), with a search declaration beside each
context. Run it with `[mappings] shipped = ["annex-x"]`
([`[mappings]`](../operate/configuration.md#mappings)). It maps over
FerroBRIDGE's patient summary template, its EHDS record and EHDS
medication administration templates and the published `KDS_Laborbericht`
and `KDS_Laborauftrag`. The party groups are party contexts, which run only
with `[cdr] demographic` on, over the reference CDR's patient and
healthcare professional `PERSON` definitions, FerroBRIDGE's related person
`PERSON` definition (`openEHR-DEMOGRAPHIC-PERSON.ferrobridge_related_person.v1.0.0`)
and an `ORGANISATION` template; each party resource claims the profile its context names, as an
entry's resource does.

These values of a status have a place in the record, both ways. Any other is
refused ([What a write must keep](fhir-facade.md#what-a-write-must-keep)):

| Element | Kept | Refused |
|---|---|---|
| `Condition.verificationStatus` | `unconfirmed`, `provisional`, `confirmed`, `refuted` | `differential`, `entered-in-error` |
| `Condition.clinicalStatus` | `active`, `inactive`, `recurrence`, `relapse`, `remission`, `resolved` | none |
| `MedicationStatement.status` | `active`, `completed`, `stopped`, `on-hold`, `unknown` | `intended`, `not-taken`, `entered-in-error` |
| `Observation.status` of a body weight | `final` | every other |

**What a reader is told of a problem.** The record may hold several statements
about one problem. Out of openEHR they give one `verificationStatus` and one
`clinicalStatus`, and the same rule holds for a single `Condition`, the patient
summary and the hospital discharge report.

- **Refuted** wins over everything. The `Condition` says `refuted` and holds no
  `clinicalStatus` and no `abatement[x]`. The summary and the discharge report
  do not list it among the problems, and name in the section that something is
  left out.
- **How certain:** the least certain statement counts. Preliminary is
  `unconfirmed`; Working, Suspected and Probable are `provisional`; Established
  and Confirmed are `confirmed`.
  A part in words, or in a code of another terminology, may say "refuted", so
  beside one nothing is `confirmed`, and a `note` quotes both parts.
- **How it stands:** the first of these rows that holds.

| In the record | `clinicalStatus` | List of the summary |
|---|---|---|
| Resolved | `resolved` | past |
| Past | `inactive` | past |
| Relapsed | `relapse` | current |
| In remission | `remission` | current, since it can return |
| Inactive | `inactive` | past |
| Active, with Recurrence | `recurrence` | current |
| Active, Current, Ongoing, Resolving, Not resolving or Not in remission | `active` | current |
| A date of resolution or remission alone | `inactive` | past |
| Recurrence alone | `recurrence` | current |
| None of these | none | current |

The resolution phase, the remission status and the episodicity may be in words, or in a
code of another terminology. FerroBRIDGE does not read them, and they can say that the
illness came back. So beside one of them none of the rows that end it holds (`resolved`,
`inactive`, `remission`): the `Condition` has no `clinicalStatus` and no `abatement[x]`,
a `note` quotes the words, and the summary lists the problem among the current ones.
A status that says the illness is still there stays.

A `recurrence` that a client sends is stored as Active with Recurrence, since FHIR R4 makes it a child
of `active`. So an earlier date of resolution can stay beside it, and the problem reads as a current one.

A statement wins over a date, since the archetype's date is one "of resolution or
remission": an illness that came back after a remission is a current one. The date
leaves as `abatementDateTime` beside `inactive`, `resolved` or `remission` alone
(FHIR R4 `Condition`, `con-4`). Beside any other status, and beside a refuted diagnosis, a `note`
quotes it: "date of resolution in the record: 2004-05-10". openEHR and FHIR leave the order open, so it is
FerroBRIDGE's own.

**The side of a body site.** When the record holds the site of a problem, a
procedure or a device in parts, `bodySite` tells every part in its `text`, the
side first after the name: "Wrist, Left". A `coding` beside it is the code of the
site alone, so read the text. A `bodySite` a client sends is stored as one simple
site, since it does not say which of its words is the side. A `Condition` and a
`Procedure` have a list, and the sites with parts stand first in it. A
`DeviceUseStatement` has one `bodySite`, so its text names every site the record
holds, "Left hip; Hip" or "Hip, Left; Hip, Right", and more than one has no
`coding`. The record holds one name of a device and not whose name it is. Of several
`deviceName` a client sends one is stored, the first by the order of R4's
`device-nametype`, and the answer names the others. It reads back as `other`. The variant, the cause and the clinical
description of a diagnosis have no place in the `Condition`; the summary and the
discharge report name them as left out.

**A `BodyStructure`** tells the same parts apart, in the extension
`includedStructure` of `bodyStructure-eu-core`: the site is its `structure`, the
side its `laterality` (SNOMED CT left, right, or right and left), the specific
site and the aspect each a `qualifier`, and the anatomical line a
`landmarkDescription`. The side is read from its code when a client sends one; a
`qualifier` and a landmark are not stored. A `BodyStructure` with more than one
`includedStructure` is refused: the record holds one site there, and the side of
one would stand beside the name of another.

A create of these resources through the set is checked value by value against
the reference CDR. Two of them differ:

- **A `BodyStructure`** is read, searched and updated, and not created on its
  own: a create is refused with `422` before the CDR is asked, and the
  CapabilityStatement offers none. openEHR records a body site inside an entry,
  and the entry that holds it here is a diagnosis, whose name a `BodyStructure`
  does not state. Send the `Condition`. The same holds for a `Specimen`, which
  stands in a laboratory report.
- **The system of a `DiagnosticReport`'s identifier** is left out, and the answer
  names it: `KDS_Laborbericht` holds the number of a report as text, with no
  place for who issued it. If two laboratories number their reports alike, tell
  their reports apart by the laboratory and not by the number.

A result of a report with the status `entered-in-error` is answered and sent as
`entered-in-error`, and one of a `cancelled` report as `cancelled` unless it is in
error itself, whatever its own status in the record is.

| Annex X group | Resource | Profile | Search (IHE QEDm 3.0.0 PCC-44) |
|---|---|---|---|
| EHDSAllergyIntolerance | `AllergyIntolerance` | `allergyIntolerance-eu-core` | `patient` (2:3.44.4.1.2.2) |
| EHDSCondition | `Condition` | `condition-eu-core` | `patient`, `onset-date` (2:3.44.4.1.2.1.3), and `code` |
| EHDSMedicationUse | `MedicationStatement` | `medicationStatement-eu-core` | `patient` with `_include=MedicationStatement:medication` (2:3.44.4.1.2.1.5) |
| EHDSMedication | `Medication` | `medication-eu-core` | read, and included by the statement that references it |
| EHDSImmunisation | `Immunization` | `immunization-eu-core` | `patient`, `date` (2:3.44.4.1.2.1.6) |
| EHDSObservation | `Observation` | FHIR R4 `bodyweight` | `patient` with `category`, `code` and `date` (2:3.44.4.1.2.1.1) |
| EHDSProcedure | `Procedure` | `procedure-eu-core` | `patient`, `date` (2:3.44.4.1.2.1.7) |
| EHDSLaboratoryObservation | `Observation` | `Observation-resultslab-eu-lab` | `patient` with `category`, `code` and `date` (2:3.44.4.1.2.1.1) |
| EHDSSpecimen | `Specimen` | `Specimen-eu-lab` | `patient` |
| EHDSServiceRequest | `ServiceRequest` | `ServiceRequest-eu-lab` | `patient` |
| EHDSDeviceUse | `DeviceUseStatement` | `deviceUseStatement-eu-eps` | `patient` with `_include=DeviceUseStatement:device` |
| EHDSDevice | `Device` | `device-eu-eps` | read, and included by the statement that names it |
| EHDSDosage | the `dosage` of a `MedicationStatement` | | as its statement |
| EHDSEndpoint | `Endpoint` | FHIR R4 `Endpoint` | `_id`, `connection-type`, `status`; read-only from the configuration |
| EHDSPatient | `Patient` | `patient-eu-core` | read, from the reference CDR's patient `PERSON` |
| EHDSHumanName | the `name` of a `Patient`, `Practitioner` or `RelatedPerson` | | as its party; [what each name is used for](#the-names-of-a-person) |
| EHDSAddress | the `address` of a `Patient` | | as its patient |
| EHDSTelecom | the `telecom` of a `Patient` | | as its patient; the system is the coded name of the electronic `ADDRESS` |
| EHDSHealthProfessional | `Practitioner` | `practitioner-eu-core` | read, from the reference CDR's healthcare professional `PERSON` |
| EHDSOrganisation | `Organization` | `organization-eu-core` | read, from an `ORGANISATION` |
| EHDSRelatedPerson | `RelatedPerson` | FHIR R4 `RelatedPerson` | read, from FerroBRIDGE's related person `PERSON` |
| EHDSAlert | `Flag` | `flag-patient-eu-core` | `patient`, `date`; from the CKM precaution |
| EHDSAdvanceDirective | `Consent` | `consent-eu-eps` | `patient` with `scope=adr`, `date` |
| EHDSAttachment | the `sourceAttachment` of an advance directive's `Consent` | | as its consent |
| EHDSBodyStructure | `BodyStructure` | `bodyStructure-eu-core` | `patient` |
| EHDSCarePlan | `CarePlan` | `carePlan-eu-hdr` | `patient`, `date` |
| EHDSCurrentPregnancyStatus | `Observation` | `Observation-pregnancy-status-uv-ips` | `patient` with `category`, `code` and `date` (2:3.44.4.1.2.1.1) |
| EHDSPregnancyHistory | `Observation` | `Observation-pregnancy-outcome-uv-ips` | `patient` with `category`, `code` and `date` (2:3.44.4.1.2.1.1) |
| EHDSTravelHistory | `Observation` | `observation-travel-eu-eps` | `patient` with `category`, `code` and `date` (2:3.44.4.1.2.1.1) |
| EHDSMedicationAdministration | `MedicationAdministration` | `medicationAdministration-eu-hdr` | `patient`, `effective-time` |
| EHDSAdministeredDosage | the `dosage` of a `MedicationAdministration` | | as its administration |
| EHDSEncounter | `Encounter` | `encounter-eu-hdr` | `patient`, `date` |
| EHDSLocation | `Location` | `location-eu-core` | `name`; read-only from the encounter's context |
| (a laboratory report) | `DiagnosticReport` | `DiagnosticReport-eu-lab` | `patient` with `category`, `code` and `date`, `_include=DiagnosticReport:result` (2:3.44.4.1.2.1.4) |

### The names of a person

Each `name` of a `Patient`, `Practitioner` or `RelatedPerson` is stored as a
name of its own (a `PARTY_IDENTITY`), called by what it is used for:

| Sent | Stored as | Read back as |
|---|---|---|
| no `use` | a name with no usage | no `use` |
| `usual`, `official` | "Reporting name", "Legal name" | the same `use` |
| `temp` | "Temporary name" | `temp` |
| `temp` with "Newborn name" in the extension | "Newborn name" | the same pair |
| `nickname`, `anonymous`, `old`, `maiden` | "Nickname", "Anonymous name", "Old name", "Maiden name" | the same `use` |
| any other `use` than `maiden`, or none, with a `period.end` that has passed | "Old name" | `old` |
| no `use`, with "Professional or business name" or "Other name" in the extension | those words | the extension |
| no `use`, with other words in the extension | the words sent | the extension |

The extension is `https://ferrobridge.eu/fhir/StructureDefinition/name-usage`, a
`valueString`. FHIR has no `use` for a professional name, an other name or a name
with words of its own, so a reader has to look at the extension: without it, such
a name looks like one with nothing said about it, and sent back without it, it is
stored as one. These names come after the names in use, and the
maiden name is the last.

- Where a name has both, the `use` wins over the extension.
- Words in the extension that stand for a `use`, such as "Legal name", are
  refused with a `422` when the name has no `use`.
- The record has no place for `period`. The day a name ended, the `use` it had
  until then and an extension that lost to the `use` are named in the answer to
  `Prefer: return=OperationOutcome`. An end in the future leaves the name as it
  is, and it stays so until the person is sent again. A name whose period has yet
  to start is stored as one in use from today.
- A `use` that is no code of FHIR R4 is refused with a `422`.
- The record holds the given names as one text. Two given names and one given
  name with a space in it are stored alike and both come back as two: `"Anna",
  "Maria"` and `"Anna Maria"` cannot be told apart.

A related person's `patient` is the target of the `PARTY_RELATIONSHIP` its
`PERSON` holds and its `relationship` the codes in that relationship's
details. HL7 Europe publishes only the HDR 1.0.0 obligation profile for
RelatedPerson, so the context names the FHIR R4 profile. Every relationship
a party holds has the party as its source (RM Demographic IM, `PARTY`
invariant `Relationships_validity`), and the CDR assigns the uid when it
commits the party, so a create commits the person, then a second version
whose relationship names it as the source. FerroEHR refuses a relationship
in a new party's first version, because the commit assigns the uid its
source must name. When the second write fails, the facade deletes the
person again and answers the CDR's refusal, so a failed create leaves no
person behind. When the deletion fails as well, the answer is a `500`
naming the person's version and both refusals. An update sources the
relationship before its one write.

The laboratory profiles are HL7 Europe Laboratory Report 2.1.0, the device,
consent and travel profiles HL7 Europe Patient Summary 1.0.0-ballot, the
care plan, administration and encounter profiles HL7 Europe Hospital
Discharge Report 1.0.0, the pregnancy profiles the HL7 International Patient
Summary 2.0.1 ones the `eehrxf` crosswalk names, and the others but
`bodyweight` HL7 Europe Base and Core 2.0.1. A group QEDm names no search
for answers the FHIR R4 base `patient` parameter and `_id`. A laboratory report
carries the v2-0074 category `LAB` and each analyte the category
`laboratory`, both `fixed`. The report's code is the test name under the
repeating event of `KDS_Laborbericht`, so its `code` binds the event inside
the result with `contains`, and a report matches when any of its events
carries the code.
A result (`Observation`) and a specimen (`Specimen`) of a laboratory report have two ids, one
in a search for them and one beside their report. Nothing in an answer says that the two are
one, so use one of the two ways, never both
([#3397](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3397)). Of a result found on its
own, the specimen, the conclusion and the status of the report stand in the report alone: a
result of a report that was withdrawn still has its own status.
No openEHR content carries a technical endpoint, so the facade serves
EHDSEndpoint from its own configuration, FerroBRIDGE's own design: `fhir`,
its FHIR base (`hl7-fhir-rest`), and `dicom-wado-rs`, the DICOMweb service
[`[facade.endpoint]`](../operate/configuration.md#facadeendpoint) names. HL7 Europe
gives Endpoint no profile. No patient compartment holds an `Endpoint`, so a
`patient/` token reaches none.
A body weight observation carries the category `vital-signs` and the LOINC
code `29463-7` the profile fixes, so both are `fixed` tokens. The pregnancy
and travel observations carry the category `social-history` and their LOINC
codes, `82810-3`, `11636-8` (live births) and `94651-7`, as `fixed` tokens
too.

Each weighing and each destination of a journey is an `Observation` of its own.
What the entry holds and no element of it shows, such as the stillbirths beside
the live births or the weight at birth, stands in the narrative with its value,
as in "Stillbirths: 0". The status of that narrative is `additional`.

The record holds no status for a care plan: what became of it stands in the
`ACTION`s recorded later, each of which may name the plan it carries out
(`instruction_details`). A read asks the CDR for them in one query, and so does
each page of a search, whatever it holds. The latest step of each of its activities gives
the status, and a plan is over only when all of them are. openEHR calls completed,
cancelled and aborted terminal states, so a step that led to one of them is the end,
also when another step has a later time: a plan that is cancelled today is `revoked`,
whatever was booked for next month.

| The latest step led to | `CarePlan.status` |
|---|---|
| initial, planned, scheduled or active | `active` |
| postponed or suspended | `on-hold` |
| completed | `completed` |
| cancelled or aborted | `revoked` |
| expired | `unknown`: it may have been done, cancelled or never begun |
| no step, and the plan was written through this bridge, by a person or by an application | `active` |
| no step, and another application wrote the plan | `unknown` |

What a state is in FHIR stands in a concept map of the terminology server:
`https://ferroterm.eu/fhir/openehr/ConceptMap/openehr-instruction-states-to-request-status`,
from the code system
`https://specifications.openehr.org/fhir/codesystem-instruction_states`. FerroTERM
0.8.6 and later holds both in its image, below `/usr/share/ferroterm/hl7v2`. The
table shows what that map says. Without a `[terminology]` server a plan that a step
names is `unknown`, and FerroBRIDGE says so once when it starts. A server that is
configured and does not answer, or does not hold the map, makes the read or the
search a `502`.

A plan of another application may have ended without a step that says so, so
FerroBRIDGE does not call it active. The status is `unknown` as well when:

- the CDR does not answer the query;
- more than 1000 steps name the plans of one answer, and none of the newest ended
  this plan;
- two steps of one moment end the plan in different ways, one completed and one
  cancelled;
- one activity is on hold and how another went is not known;
- a step does not say which plan of the composition it carries out. FerroBRIDGE reads
  the link in the version it names and follows the plan from there, so it needs that
  version, and a link with a path that reaches a plan in it;
- a step that ended the plan, or put it on hold, names a version from before another
  application changed the plan, and the plan has no `uid`. Nobody can tell then whether
  it is the same plan or a new one in its place. It stays `unknown` until a step that
  names the new version ends it. A step that only says that the plan is under way still
  makes it `active`;
- such a step names the composition and no version of it, so the plan it meant may be
  gone;
- a draft stands over a finished version of a step. A step that was never more than a
  draft (`incomplete` or `abandoned`) does not count.

FerroBRIDGE gives each plan it writes a `uid` on its `INSTRUCTION`, and an update keeps
it. So a completed plan whose title you change here is still `completed`. Two plans with
different `uid`s are never one: a new plan in the place of a finished one does not take
its end. A plan that has no `uid` gets one with its first update here. If it had ended
or was on hold and you change its text, it reads `unknown` from then on, as after a
change by another application. `completed` is then refused with `422` when you send it
again, and `unknown` is accepted.

An update is held against the same steps. A plan that a step completed is accepted
when it is sent back as `completed`, and refused with `422` when it is sent as
`active`: it would read as `completed` all the same. A plan that ended is not opened
again. Care that goes on is a new plan, and a step that was recorded by mistake is
corrected in the record. When the CDR does not say what became of the plan, the update
is a `502` and nothing is stored: send it again.
An update whose status cannot be held against the record is refused in the same way:
without a terminology server that is every status but `unknown` for a plan that a step
names.

A step counts for a plan only when it names it (`instruction_details`). One that was
recorded without that link is never seen here, also when it completed the care: the
plan stays `active`. Let the application that records the step fill in the link.

A plan of another application that no step names reads `unknown`. When it is alone in
its composition, an update makes it a plan written here, which reads `active`, so one
that sends `unknown` back is refused with `422`: send `active` when the plan goes on. When it is
over, record the step that ended it first, and do not send `active` only to get a change of the
text through. Beside other
content the composition stays the one of that application: `unknown` is accepted and stays,
and every other status is refused with `422`.

A plan cannot be withdrawn over the facade. `entered-in-error` is refused with `422`,
since the record has no place for it, and a `CarePlan` has no `DELETE`. A plan that was
written by mistake keeps its status until its composition is deleted in the CDR.

Two things to know when you follow plans:

- An older version (`_history/1`) shows what became of the plan up to now, not what
  was known when that version was written.
- A new step sends no change of the `CarePlan` to a subscriber, because the plan's
  own composition did not change. Read the plan again to see its status.

An advance directive says what it decides in these places:

| In the record | In `Consent` |
|---|---|
| Type of directive | a second `category`, with its code when the record has one |
| Description | the extension `https://ferrobridge.eu/fhir/StructureDefinition/advance-directive-description` |
| Condition | HL7 Europe's `consent-relatedCondition`, as the `display` of its reference |
| Comment | HL7's `note` extension |
| Location | the extension `…/advance-directive-location`, a string or a URI |
| Mandate | the `display` of a `policyRule.coding` for each, or `policy.uri` for an address; without one `policyRule` has the data-absent-reason `unknown` |
| Status Present, or none | `status` `active` |
| Status in words, or in a code of another terminology | no `status` code but a data-absent-reason, with what the record says beside it, in the extension `…/recorded-value` of `status` |

R4 has no element for the description, the location and the words of a status,
so those three extensions are FerroBRIDGE's own. A reader that does not know an
extension still shows the narrative (`text`), which holds each of them under
its label. A status that is no code stands first in it. A directive the record calls absent or unknown is never given out.
Its review due date, its witness and its slots for further details are not
carried, and when the record holds one the narrative says that it holds more. A write whose `category` or `provision` the
record cannot hold answers `422`, and so does one whose status is only words, or
only a reason why it is not known.

The CKM publishes no alert archetype, so the precaution
(`EVALUATION.precaution.v1`), a warning to heed in the care of the patient,
carries EHDSAlert: FerroBRIDGE's own choice. An alert the record states no
status for is given by a read and a search as `active`, or as `inactive` when its
valid period has ended, and its narrative says that the record states none.
`$tofhir` reads no clock: it gives such an alert as `active`, also when its
`period.end` has passed, and says nothing of the missing status, so look at
`period.end` yourself. An alert whose status is in words, or in a code of
another terminology, has no `status` code but the data-absent-reason `unknown`, with
what the record says beside it in the extension `…/recorded-value` of `status`. The
narrative says it too, and that the record does not say in a code whether the alert
is active. So show every `Flag` whose status is not `inactive`. An alert
the record calls refuted is `inactive`, and its narrative says that it was refuted.
A write with a status in words answers `422`. The facade serves the access
directives of the CDR as `Consent` too. A search returns every matching
`Consent` (FHIR R4 search, §3.1.1), so a `Consent` search without `scope`
answers the patient's access directives first and then the advance
directives, paged as one searchset; it takes `patient`, `scope` and the
paging parameters, and refuses any other parameter, since the access
directives cannot match it. `scope=adr` reaches the advance directives
alone, with their `date`, and `scope=patient-privacy` the access directives
alone (R4 `Consent.scope`). A read reaches the access directives for a
64-hex-digit id and the advance directives for any other: an advance
directive's id is a 52-character FHIRconnect deterministic id, so the two
never meet. A search of both answers FHIR R4 only. A medication administration has a template
of its own, because the EHDS record template holds `ACTION.medication.v1`
for an immunisation and a template overlay leaves no trace in the data that
would tell the two apart. openEHR has no party class for a place, so each
encounter composition gives one read-only Location from its
`EVENT_CONTEXT`: its `location` as the name and its `health_care_facility`
as the managing organization, FerroBRIDGE's own design; a write of a
Location answers `405`, and a type whose contexts only read declares no
write. Draft Annex X gives `EHDSPatient.identifier.type` the cardinality
1..1, so a `Patient` write whose identifier has no type answers `422`. An
update may send an identifier back without a type when the server gave it so,
since FerroEHR registers patients without one. NI
and SS take HL7 v2-0203, and HI, HIN, REGPID and REGION the FerroTERM code
system `https://ferroterm.eu/fhir/CodeSystem/ehds-identifier-type`, since no
code system for them is published. The
`conformance/eehrxf-annex-x` pass list records the groups served, and its
badge counts them out of 33.
