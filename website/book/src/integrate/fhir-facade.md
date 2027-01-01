<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The FHIR facade

The FHIR side of FerroBRIDGE is a REST facade in front of an openEHR CDR. A
FHIR client sees one FHIR server; behind it, every request becomes CDR
operations driven by FHIRconnect mappings. The facade stores no clinical data
of its own.

**Audience:** integrators who connect a FHIR client to openEHR data through
the facade.

Bring a mapping and its template in the CDR; the sets in the image need steps
that this book does not give yet
([What works today](../evaluate/what-works-today.md)).

The facade is off until `[facade] enabled` turns it on, and a disabled facade
mounts no route, so a request answers `404`. This page covers the surface,
reads and writes, identity, party resources, `$validate`, the status table
and terminology. The other facade tasks have pages of their own:

- [Securing the facade](facade-security.md): tokens, SMART permissions and
  browser apps;
- [Searching the facade](facade-search.md): search declarations and what a
  search answers;
- [Consent and access directives](facade-consent.md);
- [SMART App State and launch Tasks](facade-smart.md);
- [Documents and the patient summary](facade-documents.md): `$document`,
  the MHD Document Responder, `Patient/$summary` and the EEHRxF Annex X
  data groups;
- [The Yellow Button API](yellow-button.md).

<!-- toc -->

## Why a facade

FHIRconnect defines the mapping language and leaves the server surface to the
implementer. Two shapes exist in the prior art: publish a facade, or leave both
the facade and the CDR to the integrator. No standard prefers either.
FerroBRIDGE publishes the facade so that a FHIR client needs to know about one
server and one base URL, and so that the mapping direction, the terminology
calls, and the CDR commit happen in one place that can refuse a request as a
whole.

## The surface

FHIR R4 (4.0.1), because that is the only version the FHIRconnect schemas admit
for `spec.version`. The service base is `/fhir`.

| Request | What it does |
|---|---|
| `GET /fhir/metadata` | The `CapabilityStatement` of the loaded mapping set |
| `POST /fhir/{type}` | Create, conditional through `If-None-Exist` |
| `GET /fhir/{type}?…` | Search the type over the AQL its search declaration states |
| `POST /fhir/{type}/_search` | The same search, its parameters in a form body |
| `POST /fhir/{type}/$validate` | The dry run that commits nothing |
| `GET /fhir/Composition/{id}/$document` | The document Bundle of one Composition; also `GET /fhir/Composition/$document?id={id}` |
| `GET /fhir/Patient/{id}/$summary` | The patient summary of one patient, an IPS 2.0.1 document, with `[facade.summary]` on ([Patient summary](facade-documents.md#patientsummary-writes-the-patient-summary)) |
| `GET /fhir/{type}/{id}` | Read one resource back out of its composition |
| `GET /fhir/{type}/{id}/_history/{vid}` | Vread: read the version a write's `Location` named |
| `PUT /fhir/{type}/{id}` | Update, with `If-Match` |
| `PUT /fhir/{type}?…` | Conditional update: update the one resource the search finds |
| `POST /fhir` | A `transaction` Bundle, all or nothing, or a `batch` Bundle, each entry on its own |
| `GET /fhir/{type}/{id}/_history` | The history of a party resource |
| `DELETE /fhir/{type}/{id}` | Delete a party resource |
| `GET /fhir/.well-known/smart-configuration` | The SMART discovery document, with `[auth]` on |
| `POST`, `PUT`, `DELETE` and `GET /fhir/Basic` | SMART App State, with `[facade.app_state]` on ([SMART App State](facade-smart.md#smart-app-state)) |
| `POST` and `GET /fhir/Task`, `GET /fhir/Task/{id}` | SMART launch `Task`s, with `[facade.launch_task]` on ([SMART launch Tasks](facade-smart.md#smart-launch-tasks)) |

A type no loaded program maps is absent from the `CapabilityStatement` and
answers `404` with a `not-supported` `OperationOutcome` on the wire. A search on a type no search
declaration answers is a `404` with `not-supported`, and a `_count` that is not
a non-negative integer is a `400` with `invalid`, so a client never reads a
page it did not ask for.

The `CapabilityStatement` names exactly the resource types the loaded programs
map, with `create`, `read`, `vread` and `update` per type, `transaction` and
`batch` at system level, the `$validate` operation, `$document` on
`Composition`, `$summary` on `Patient` with `[facade.summary]` on,
`updateCreate: false`,
`conditionalCreate` and `conditionalUpdate` true (`PUT [type]?[search]`;
`If-Match` on an update, or `request.ifMatch` on a transaction entry, is the version-aware update),
`versioning: versioned-update` and `readHistory: true` per type, and
`fhirVersion: 4.0.1`. A type whose resource only stands inside an entry of the
record, such as a `BodyStructure`, is listed without `create` and
`conditionalCreate`, and one a mapping only reads without any write. A person, a professional or
an organisation has `conditionalCreate` when the type is searched. A type a search
declaration answers also names `search-type` and, in `searchParam`, exactly
`_id` and the parameters the declaration states; every other type names no
search parameter. A type no program maps and a `reference` mapping of a
loaded program creates is listed with `read` and `vread` alone (see
[Resources the mapping creates](#resources-the-mapping-creates)).
A type a party context serves is listed with `read`, `vread`,
`history-instance`, `create`, `update` and `delete` and no search (see
[Party resources](#party-resources)).
When the FHIRconnect operations lane is served under the same base,
`rest.operation` also names `$tofhir` and `$toopenehr`; their direct forms are
never declared ([The FHIRconnect operations](operations.md) says why).
With `[auth]` on, `rest.security` names the `SMART-on-FHIR` service and
carries the `oauth-uris` extension with the authorization server's
endpoints, for clients that discover SMART through the statement (see
[Security](facade-security.md#security)).

## Media types and bodies

The facade reads `application/fhir+json` and `application/json`, which R4 names
as the JSON media type and its alias, and answers `415` for anything else. Every
response carries `application/fhir+json`, except a `$document` and the MHD
resources, which answer `application/fhir+xml` when asked. An `Accept` header
that admits neither is a `406`.

A body is parsed through the strict codec of the generated `fhir-types` crate,
so an unknown property is a `400` with `structure` rather than a value that is
silently dropped. `Prefer: return=minimal`, `return=representation` and
`return=OperationOutcome` are honoured on a write, and the default is the
resource itself. With `return=OperationOutcome` the outcome names the committed
version and then each loss the mapping declared: a field the engine filled is
an `information` issue, an element it could not carry an `incomplete`
`warning`, each with the FHIRPath of the element in `expression` and the
openEHR path in `details`.

### What a write must keep

A `201` says that the resource is in the record. So before the CDR is asked, the
facade maps the composition back out and holds each element of the resource
against it, whatever the reason one did not come back:

| Element | When it does not come back |
|---|---|
| one FHIR R4 marks as a modifier (`status`, `verificationStatus`, `doNotPerform`), and any `modifierExtension` | the write is refused with `422` and nothing is stored |
| a code that says there is none, or that nothing is known: "no known allergy" (SNOMED CT 716186003), a narrower one such as "no known drug allergy" (409137002), or a code of the IPS system `absent-unknown-uv-ips`, on an `AllergyIntolerance` or a `Condition`; the same for a problem on a `Condition`, and on a `Procedure`, a `MedicationStatement`, an `Immunization` and the `Device` of a `DeviceUseStatement`, also when that one is another entry of the `Bundle` or is fetched | the write is refused with `422` and nothing is stored: the record would hold an allergy, a problem or a medicine that the patient does not have. The openEHR archetypes for these statements (`exclusion_global`, `absence`) have no place in the shipped templates yet. The answer says so: send the rest without this resource, or in a `batch`, which stores each resource on its own. A `transaction` is stored whole or not at all |
| a `substitution.allowed[x]` of a `MedicationRequest` that forbids or limits another medicine | the same |
| what the resource is about, when it was measured, done or given, and the value of an `Observation` | the same |
| a security label (`meta.security`) of the resource, of one it contains or of the `Bundle` it comes in, except a level up to "normal" (`U`, `L`, `M` and `N` of `v3-Confidentiality`) | the same: openEHR has no place in a composition for who may read it, so the record would show a restricted resource as an ordinary one |
| anything else | the write succeeds, and `Prefer: return=OperationOutcome` names it |

The refusal names the element, and for a status its value, and says that the
record has no place for it. FHIR R4 lets a system reject "instances that contain
values outside those they support" (`conformance-rules.html` §2.1.0.4), and no
setting turns this off. A value the mapping gives every resource back counts as
kept: a body weight is `final` for every reader, so `final` is accepted and
`entered-in-error` is refused.

A statement of none in words is another matter. A `code` with a `text` and no coding,
such as "NKDA", is stored as the sender wrote it. An allergy can be
written that way too ("Strawberries"), and FerroBRIDGE holds no list of words. R4 lets
`AllergyIntolerance.code` be "either a positive or a negated/excluded statement", so a
reader sees an entry called "NKDA", which reads as what it is, while a true allergy that
was left out would harm. A program that counts allergies counts "NKDA" as one, and a check of a
prescription against allergies does not recognise "Penicillin" in words. So the answer
warns that the allergen is in words alone, in a `text` or in a `coding` with a `display` and no code: on a create and an update with
`Prefer: return=OperationOutcome`, on `$validate`, and for an entry of a `transaction` in its
`response.outcome`. Send the code of the statement, so that the answer can say what became of it.

An HL7 v2 message is treated otherwise, on purpose. An allergen in words (`AL1`, `IAM`) with
neither a severity nor a reaction is not stored, and a person looks at it. A FHIR client
chose to send an allergy, while an `AL1` is often a field of a form that somebody filled
with "none", and its message has a queue where a person can decide. No specification
governs either: both are FerroBRIDGE's own design.

A lost value that says what a missing one says is only named: `active` of a
`Patient` that is `true`, and a `use` that marks the current name, number or
address, as `official` does. A lost `old`, `temp` or `maiden` refuses the write.

An allergen in words, or in a code nobody knows, is stored as sent, since an
`AllergyIntolerance` states an allergy by itself. The HL7 v2 lane is stricter: there an
allergy with neither a severity nor a reaction is stored only when the terminology server
knows its code, and otherwise [goes to a person](../operate/hl7v2-face.md#allergies).

When an illness began or ended may be told in words (`onsetString`,
`abatementString`, an age or a range). The record holds a date there, so the
diagnosis is stored and the answer names the element, whose words are not in the
record. That the illness has ended is in `clinicalStatus`, which is kept or
refused; an abatement sent without one refuses the write when it is lost.

A visit (`Encounter`) of the set `annex-x` is `finished` when it has a `period.end` and `in-progress`
when it has none, so any other status, and `finished` without an end, is refused. The class comes back
as it was sent. A record with neither an end nor a class reads as `unknown`. For a contact of one moment,
send the same time as the start and the end.

A mapping of your own has to say where a status goes, `active` and `final`
included. Map it to a node of the template, or write its one value back with a
`manual` entry that has no condition, as
`crates/eehrxf/mappings/annex-x/ferrobridge_body_weight.v2.Observation.yml`
does. `$validate` answers the same refusal and stores nothing, so it shows what
is missing before a client writes.

Everything the facade authors is an `OperationOutcome` with an `issue.code`
from the R4 value set. An openEHR error body never reaches the wire as its own
document: the CDR's `message` and every `validationErrors` entry travel
verbatim inside `issue.diagnostics`, which keeps one error vocabulary on the
wire while losing nothing the CDR said. A CDR that answers RFC 9457 problem
details (`application/problem+json`) is read the same way: its `title`, its
`detail`, each `errors` violation as `path: detail`, and its problem `type`.
The bridge's composition and contribution writes send
`Prefer: return=representation`, so a CDR that lists violations only for such
a write lists them.

## Program selection

A request is mapped by the program whose context claims the profiles the
resource declares in `meta.profile`. Every declared profile is considered, as
set membership. When a site maps one profile over two templates, the header
`X-FerroBRIDGE-Template-Id` names the template the write is for, as `templateId` does
for the FHIRconnect operations.

Two refusals are distinct on the wire, and both are `422`. When no program
claims the resource, the outcome names the profiles it saw and answers
`not-supported`. When several programs claim it and nothing pins the template,
the outcome names the candidates, so the fix is a pin rather than a guess.

## Identity

A FHIR resource id has to be stable across composition versions, because R4
fixes that "once assigned, this value never changes". The facade gives each
resource the deterministic id the FHIRconnect engine chapter recommends, a hash
of the composition uid and the entry path, the same id `$tofhir` answers for
the same occurrence. The composition uid is the version container, the part of
the `OBJECT_VERSION_ID` that stays the same across versions. The entry path
names one occurrence of the context's start archetype wherever the template
places it: a `content` item, an item of a `SECTION` at any depth, or an instance
repeating below another entry, with a later occurrence named by its place in
its container, as in `/content[openEHR-EHR-SECTION.adhoc.v1]/items[2]`. Each
occurrence is a resource of its own. The hash is SHA-256, written as 52
lowercase base32 characters. `meta.versionId` carries the openEHR
`version_tree_id` and never enters the derivation, so a new version of a
composition reads back under the same id with a new `meta.versionId`.
`meta.source` names the openEHR version uid the answer was read from.

A laboratory result and a specimen are parts of a report, and their place moves when one before
them is removed. Their id is made of [what identifies them](#laboratory-results-and-specimens), and
so is the id of [each medicine of an order that has several](#medicines-of-one-order).

The identity map lives in the state store ([`[state]`](../operate/configuration.md#state)),
which every replica shares, in eight tables: a patient identifier to its
`ehr_id` and each `ehr_id` back to the first person recorded for it, an
external resource id to the internal one, an internal id to the
composition version container with the entry path and split occurrence, and the
source resource `id` with its `meta.versionId` to the mapping that consumed
them, beside the contribution each source was committed in, each
`Resource.identifier` of a committed resource, and one row that pins the
identity derivation and the lookup key. The map wins once written: every row
is recorded once, so two replicas agree on the one that stands. A map another
derivation wrote is refused at start. The store keeps identifiers and nothing
else, and no identifier value in clear: a patient identifier and every
`Resource.identifier` value are stored as an HMAC under the `[state.seal]`
lookup key, and the person of an EHR is sealed, which a test proves by
scanning the tables for the value.

That last table is what recognises a re-sent HL7 v2 message. A create keys nothing on the
body, whether a single create or a transaction `POST` entry: R4 says "If an id
is provided, the server SHALL ignore it"
(<https://hl7.org/fhir/R4/http.html#create>) and that a `POST` entry's id "is
ignored; the server generates an id"
(<https://hl7.org/fhir/R4/http.html#transaction>), so every create commits a
new composition, and a client that must not duplicate a record sends
`If-None-Exist`, or `request.ifNoneExist` on a transaction entry. The Operate page on failure and identity states the
full rule.

### Laboratory results and specimens

The id of one result (an analyte) and of one specimen of a report is made of the composition uid
and of what identifies it, however you reach it: with its report or by a search of its own.

| Resource | What its id is made of |
|---|---|
| A result | Its code, or its name where it has no code, and its specimen: the one the result names, or else the specimens of its event |
| A specimen | The identifiers it carries, or its type, the site it was taken from and the time it was collected where it carries none |
| One that states none of these | All it holds |

Of several results of one code and one specimen, such as three glucose values of one
test, nothing in the record says which one a later version holds. So the id of each of them is made
of all it holds, with the time it is of. The same goes for several specimens identified alike.

- **A corrected value, unit, status or comment** keeps the id of a result that is the only one of its
  code and specimen. Of several, the corrected one gets another id and the others keep theirs.
- **A report that sends its results in another order** changes no id.
- **Another result that is added or removed** changes no id of a result of another code or specimen.
  When a result was the only one of its code and specimen, a second one gives both new ids, and one
  that is left alone gets the id of a result that stands alone.
- **A corrected code or specimen** gives another id. So does a collection time or a site that is corrected or
  first stated, of a specimen without an identifier: that specimen, and each result that is told by it, answers `404`
  under the id of before.
- **An id that is no longer given** answers `404`, and a search gives the resource under its id of
  now.
- **An update** that would change what the id is made of is refused with `422`. Send the whole report
  with the change.

An id never comes to name a result of another code, or of a specimen with another identifier, or
with another type, site or collection time where it has no identifier. **Two exceptions hold**, where an
id can come to name another result of the same code and specimen, or another specimen identified
alike:

- **A result that stands alone** has the id of its code and specimen, and the record does not say
  whether the value in its place is a correction or another measurement. A report holds glucose 5.1,
  a later version 5.1 and 9.9, and the one after that only 9.9: the id that 5.1 had in the first
  version names 9.9 in the last. In the version between, it answers `404`. The same holds for a
  specimen that stands alone and has neither an identifier nor a collection time: its id names
  whichever specimen of its type and site the report holds, and the ids of its results go with it.
- **A composition with several reports:** the id of a result or a specimen that is reached with its
  report also holds the place of that report in the composition. When a report before it is removed,
  the next report takes over its id, and its results and specimens those of the same code, specimen
  or identifier. A search for the results themselves gives ids without this place.

So read `effective`, `code` and `value` each time, and never keep a value under an id alone.

No specification governs this: it is FerroBRIDGE's own design.

### Medicines of one order

One `INSTRUCTION.medication_order.v3` can hold several medicines, each an activity. Each is a
`MedicationRequest` or a `MedicationStatement` of its own. Its id is made of the composition uid, the
place of the order in the composition, the number of the order (`at0004`) or else the `uid` of its entry,
and the medicine: its code with the words beside it, or its name where it has no code. The `Medication`
it references has an id made in the same way.

Each medicine also names its order:

| Resource | The number of the order |
|---|---|
| A `MedicationRequest` of an order of several | `groupIdentifier`, the same on each of them, and no `identifier` |
| A `MedicationRequest` of an order of one | `identifier` |
| A `MedicationStatement` | `basedOn.identifier`, with the `type` `MedicationRequest` |

An order without a number is named by the `uid` of its entry where the record gives it one, and in a
prescription (MPD) by the composition. With neither, the resource names no order. Two hospitals can use
one number, so compare `system` and `value`.

Coming in, a `MedicationStatement.basedOn` gives the order its number only when its `type` is
`MedicationRequest`. One that names a care plan, or does not say what it names, is not stored, and the
answer says so. An update that leaves `basedOn` out takes the number out of the record, and the answer names
it ([What an update tells](#what-an-update-tells)): send `basedOn` back as you read it. When the update names another medicine, send
the number of the order that one is of, or none. The old number with another medicine is stored, and the
answer asks to check it. A `uid` that comes back is not stored as a number.

A client that keeps medicines by id finds what became of one as follows. Search for the medicines of
the patient again, and compare by `id`:

- **The id is there with a higher `meta.versionId`:** the record has a new version. Read the medicine
  again: its dose may have changed.
- **The id is there with the `status` `stopped` or `completed`:** the medicine ended. Only a
  `MedicationStatement` tells this. A `MedicationRequest` made from an order has the `status`
  `unknown`, also when the medicine is stopped ([#1401](https://github.com/FerroHEALTH/FerroBRIDGE/issues/1401)).
  In a discharge report the planned stop of the order is `dosageInstruction.timing.repeat.boundsPeriod.end`.
- **The id is no longer there, and a read of it answers `404`:** the medicine is no longer in the
  record under that id. Take it out of the list, and take what the search gives in its place.

An id gets lost, and the medicine a new one, when its code, its name or the words beside its code change,
when the number of the order changes, when the same medicine is added to the order a second time, and
when an order of one gets a second medicine or an order of several is left with one. Two lines of one medicine, such as a
dose that is built up, have ids made of all they hold, so a changed line gets a new id.

An application that writes a new `uid` on the order in each version, and gives the order no number, gives
its medicines new ids in each version. Give the order a number.

An id never comes to name a medicine of another code or name in an order of several. **An order of one**
has the id of its entry, which names whatever medicine the order holds, and the place of an order moves
when an order before it is removed ([#3463](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3463)). So
read the medicine each time, and never keep a dose under an id alone.

No specification governs this: it is FerroBRIDGE's own design.

### Resources the mapping creates

Going out of openEHR, a `hierarchy.split` with `create: resource` creates one
resource per further occurrence of its node, and a `reference` mapping
creates the resource it names. R4 says a contained resource "does not have an
independent existence apart from the resource that contains it", so the
facade contains none of them. Each one gets a binding of its own the first
time the facade answers the resource whose mapping creates it (its parent), on
a read, a vread, a search or a write under `Prefer: return=representation`.
Its id is a SHA-256 over the parent's entry key, the creating mapping, the
openEHR occurrence positions and the split's `unique` values, rendered as 52
lowercase base32 characters, so a re-run and a later composition version
derive the same id, and the map wins once written. The parent references a
created resource as `<Type>/<id>`. A split's further occurrence is a sibling
of the parent, and the parent names no reference to it.

`GET /fhir/{type}/{id}` and the vread answer a created resource: the facade
maps the parent's entry again and returns the created resource of that id,
with the parent's `meta.versionId` and `meta.source` and no `meta.profile`.
A version that no longer creates it answers `404`. A `PUT` of a created
resource answers `405 Method Not Allowed` with `not-supported`, because its
content is the parent's entry: update the parent. Several devices of one type
can stand in one entry of the record. An update of one of them is refused with
`422` or `405` and changes nothing, because it would take the others out. A search of the parent's
type lists every split occurrence beside the entry's own resource, each
once: a page holds at most `_count` resources and may end between two
occurrences of one entry, `Bundle.total` counts every resource, and an
`_id` that names a created resource answers that resource alone. A type
only a `reference` creates declares no search. No specification governs the
identity of a created resource or how a search reaches it: it is
FerroBRIDGE's own design.

## A read is a valid instance

Every resource the facade answers, on a read, a vread or a write under
`Prefer: return=representation`, is a valid R4 instance: each element the R4
element table marks `min 1` is present, at the top of the resource and inside
every element and contained resource it carries (a resource the mapping
creates is answered on its own, never contained). A mapping often has no
outbound row for the subject, because the ingest reads the subject to find the
EHR and the composition does not hold it. When the rendered resource has no
`subject` (or `patient`, on a type that names its subject so), the facade
writes it from the identity map: the person the map recorded for the
composition's EHR, as the literal `Patient/<id>` reference the deployment
reads it from (the party uid the state store recorded under a `Patient` party
context, the pseudonym otherwise), and otherwise as a logical reference with
`type: Patient` and the person's `identifier`. That is the form a create reads back into the
same EHR, so you can send a read body back as an update unchanged. A subject
the mapping wrote is kept. The log line of the request counts the elements the
facade filled and names their paths, never a value. When a required element
stays absent, the facade answers `500 exception` with the element path in
`issue.expression` rather than an invalid resource. No specification governs the
fill: it is FerroBRIDGE's own design.

## Entries about somebody else

An openEHR entry says whom it is about in `ENTRY.subject`. A record of one
patient can hold a diagnosis of the mother, a finding of an unborn child or a
test of a donor. A FHIR resource the bridge makes names the patient, so an entry
about somebody else never becomes one.

The patient is a `PARTY_SELF`, or a `PARTY_RELATED` with the relationship
`openehr::0`, "self". Any other party is somebody else. The facade, the patient
summary and the OMOP load use this one rule. An entry with no subject is refused,
because the reference model makes the subject mandatory.

| Way out | What you get |
|---|---|
| read, vread, update | `404` with the issue code `suppressed` and the reason |
| search | the entry is left out, and an `OperationOutcome` entry with `search.mode = outcome` says how many the page left out |
| `Bundle.total` | counts the patient's entries alone |
| `Composition/$document` | the document without the entry; a composition that says nothing of the patient is a `404` |
| `$tofhir` | the patient's entries, and an issue `suppressed` that counts the others |
| an outgoing event | the patient's resources; the log counts what was left out |

This query finds the entries of a record that are about somebody else:

```sql
SELECT e/ehr_id/value AS ehr_id, c/uid/value AS composition,
  x/archetype_node_id AS archetype, x/subject/relationship/value AS relationship
FROM EHR e CONTAINS COMPOSITION c CONTAINS ENTRY x
WHERE EXISTS x/subject/relationship/value OR EXISTS x/subject/name
  OR EXISTS x/subject/identifiers/id
```

A subject named by an `external_ref` alone is not in the answer, because AQL cannot
tell it from the patient named so. Ask for `x/subject/external_ref/id/value` to see
those.

To find an entry that is no longer in the latest version of its composition, write
`CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c` in place of
`CONTAINS COMPOSITION c`.

FHIRconnect 1.0.0 does not mention the subject of an entry, so what each way out
answers is FerroBRIDGE's own design.

## Medicine entries at another step

One `ACTION.medication.v1` records one step of a medicine's course, and only a
step at which a dose was given, withheld or broken off is a
`MedicationAdministration` or an `Immunization`. No specification maps the steps:
our own design, on the CKM archetype and the R4 definitions of the two resources.

| Step of the record | In FHIR |
|---|---|
| Dose administered (`at0006`) | `status` `completed` |
| Dose administration omitted (`at0018`) | `status` `not-done` |
| Dose administration aborted (`at0158`) | `MedicationAdministration.status` `stopped`; an `Immunization` is `completed` and says that the dose was a partial one |
| Course commenced, reassessed, postponed, cancelled, stopped or completed; start date set; minor or major change to the order (`at0004`, `at0005`, `at0013`, `at0012`, `at0015`, `at0007`, `at0016`, `at0041`, `at0039`) | neither: the step is about the course and names no dose that was given |
| Dose administration deferred (`at0044`) | neither: the dose is put off and not given yet |
| Administrations suspended (`at0009`) | neither: no further doses should be given until the date or the conditions of a restart are met |
| Medicine recommended, authorised, prepared or double checked (`at0109`, `at0153`, `at0148`, `at0157`) | neither: it comes before a dose |
| Every step of the prescription itself, from awaiting authorisation to fulfilled (`at0145`, `at0150`, `at0002`, `at0003`, `at0106`, `at0010`, `at0008`, `at0011`, `at0151`, `at0152`) | neither: it is about the prescription or its supply |
| No step | neither: the record does not say that a dose was given |

A search leaves such an entry out and says so in a warning with the code
`suppressed`: the record holds entries at another step, and how many this page
left out. So "none found" beside that warning does not mean that the record holds
nothing about the medicine. The server writes a log line with the type and the
number. A read of such an entry answers `404`.

## When the record holds more

A record can hold what a resource has no place for. The resource then has the tag
`SUBSETTED` (system `http://terminology.hl7.org/CodeSystem/v3-ObservationValue`) in
`meta.tag`. FHIR R4 defines the tag for a resource "that only contains a subset of
the data" (`http.html` §3.1.0.2). It marks four kinds of loss:

- an element of the entry that no mapping reads;
- a value left out because the element of FHIR takes one and the entry holds more;
- a value whose kind the element of FHIR has no form for ([below](#when-fhir-has-no-form-for-a-value));
- laboratory results that belong together and are not given together, such as an organism without its
  antibiotic results ([a panel and its results](../evaluate/laboratory-mapping.md#a-panel-and-its-results)).

A resource without the tag can still say less than its entry: a code with no FHIR
equal is left out, for example, and `$tofhir` names that in its `outcome`. Two more things are left out of the tag:

- **How the entry came about.** openEHR keeps that in the `protocol` of an entry,
  such as the day it was last looked at (RM 1.1.0, `CARE_ENTRY`). Almost every
  allergy and diagnosis holds it, and it says nothing about the patient, so the tag
  would stand on nearly every resource and warn of nothing. The `protocol` of an
  order says how to carry it out, so that one counts.
  That of an observation counts as well: a laboratory report that leaves out the test method, or that the
  test was done at the bedside, has the tag. A single result of it (`Observation`) does not have it for
  that, since it is read from its own part of the report.
- **What the bridge sends.** A resource the [outbound lane](fhir-outbound.md) sends
  has no tag. FHIR has the tag keep an incomplete resource from being written over a
  complete one, so a strict endpoint would refuse the update and keep the old value.

To see what is missing, read the extensions of the tag:

| Extension | What it says |
|---|---|
| `https://ferrobridge.eu/fhir/StructureDefinition/not-carried` | what the resource does not carry, never its value: the openEHR path of one element, or `hasMember` or words for a laboratory result that belongs with others |
| `https://ferrobridge.eu/fhir/StructureDefinition/carried-in` | where to read a laboratory result together with the results it belongs with: a `valueReference` to the `DiagnosticReport`, or a `valueString` that names the composition when no read gives that report |
| `https://ferrobridge.eu/fhir/StructureDefinition/later-draft` | an unfinished version stands above the one you read |

To read the value itself, ask the openEHR server for the version in `meta.source`.
A search also has an `OperationOutcome` entry that counts the tagged resources of
the page.

A status in words is no code, and FHIR R4 takes nothing but its own codes for
`clinicalStatus` and `verificationStatus`. So the element is left out and a `note`
quotes the record: "verificationStatus in the record: Refuted". For a diagnosis the
note names both parts that speak of its certainty, and it is not `confirmed` as long
as one of the two is in words. A problem whose stage is in words has no
`clinicalStatus` that ends it
([what a reader is told of a problem](facade-documents.md)). Where FHIR takes a code or a date alone, as for
`criticality` and `lastOccurrence`, the element has a data-absent-reason, the words
stand in the extension
`https://ferrobridge.eu/fhir/StructureDefinition/recorded-value`, and a `note` quotes
them. No specification governs these forms: our own design.

An update that sends such a quote back stores no comment: the line is taken out when it equals what
the version you update holds. The value it quotes stays in the record, also when the update leaves
the note out or changes the line, unless the resource states another one in its own element. So a
program that shows no notes loses no resolution, no date of it and no occurrence. Any other line is
stored as it is, and a create keeps every line. A line that has the form of a quote and other words,
such as "verificationStatus in the record: Unsure", does not change the record: it is stored as a
comment, the value stays, and with `Prefer: return=OperationOutcome` the answer says so. A transaction
always says it. To change the value, state it in its own element.

The certainty and the status of a diagnosis are both `Condition.verificationStatus`, so one that the
version you read did not give replaces both. One that you send back as you read it keeps both.
`Condition.clinicalStatus` stands in the same way for the resolution phase, the remission status, the
episodicity and whether the problem is current or active. To take such words out, send another
status. With `Prefer: return=OperationOutcome` the answer names each quoted part that a new status
took the place of, never its words. The occurrence and the date of resolution are no part of a status
and stay, but `active` takes the date out, and the answer names it: an illness that is there now has
not ended. A problem that is active, relapsed or recurrent, and a refuted diagnosis, can hold the date
too, such as the day of a remission before the relapse. FHIR takes no `abatement[x]` beside them, so a
`note` quotes it: "date of resolution in the record: 2004-05-10". It stays while the status stays. When
such a problem then gets `inactive`, `remission` or `resolved`, the date goes and the answer names it,
since it is the day of an earlier end: send the new one as `abatementDateTime`. When the record says in
words how the illness stands, such as a resolution phase "Relapsed", the bridge does not read them. The
date then stays beside a new `inactive`, `remission` or `resolved`, and the answer says so: send
`abatementDateTime` when this illness ended on another day. When an update leaves `clinicalStatus` out
of a problem that is active, relapsed or recurrent, the status goes, as R4 replaces what is sent, and the
date goes with it: alone it would read as an illness that is over. The answer names both, so always send `clinicalStatus` back. Another
`abatementDateTime` replaces the date. FHIR has no element for the occurrence, so
correct that one in the CDR.

### What an update tells

An update can take something out of the record that you did not mean to remove, or leave something in
it that you could not see. The answer names what no read shows, the number in `basedOn` and a status with
its date, and never a value. It does not name every other element that you leave out, such as a reason or
a route: an update replaces the resource, so send back what has to stay. The names stand here:

| You ask for | Where the names stand |
|---|---|
| nothing, or `Prefer: return=representation` | in a `note` of the resource in the answer: "FerroBRIDGE: this update took out of the record: number of the order. The version before it still holds what went." |
| `Prefer: return=OperationOutcome`, or an entry of a `transaction` | an issue for each, with the element in `expression` |
| `Prefer: return=minimal` | nowhere, since the answer has no body |

A second note says what the record still holds and a read does not show, or shows in words alone, so that
a person can check it. A third one says that the update names another medicine and brings back the number
of the order of the one before: it is stored as you sent it. Each has the time of the update. These
notes stand in the answer to the update alone: no read gives them, and one that you send back is not
stored as a comment. A resource without a `note`, such as a `DiagnosticReport`, tells it with
`Prefer: return=OperationOutcome` alone, so ask for that when you update a report.

### When FHIR has no form for a value

A record can hold a value that the element of FHIR cannot say. It can be of another kind, such as a
bleeding time as a duration, or say more than FHIR has room for, such as "about 4.2 mmol/L" or a range
without its lower limit. One such value does not make the rest unreadable:

| The value belongs in | What you get |
|---|---|
| The value of a result, or of a component of one | The `Observation`, with the `dataAbsentReason` `unsupported`. Its text quotes an amount of the record: "The record holds about 4.2 mmol/L, which FHIR R4 has no form for here" |
| Another optional element of the resource itself, such as the severity of a diagnosis | The resource without it and with a `note`: "The record holds a value for severity that FHIR R4 has no form for here. Read it in the openEHR record." A read has the tag `SUBSETTED` that names the path as well |
| Anything the rest would read differently without | No resource. A read answers `422`, and a search gives the others and names this one in its `OperationOutcome` |

The last row holds for a modifier element (a status, a certainty, "do not perform"), a required
element, what the resource is about, of whom and when, the end of an illness or a period, and a part
of a value, such as a unit, a comparator or a limit. An order (`ServiceRequest`) and a `Consent` are
given whole or not at all, and so is a resource that has no `note`, such as a `DiagnosticReport`: one
never goes out without its conclusion. The note, the tag, an `OperationOutcome` and the log name the
place and never the value.

A resource that FerroBRIDGE sends to another server has the note too. The note is taken out of a
resource that comes back, so it is never stored as a comment.

An update never takes such a value out of the record by what it leaves out. When it sends the
`dataAbsentReason` back, another reason or none, the value stays. When it sends another value, that
one takes its place. Of a result with several values, one that no read shows goes once the update sends
as many values as the result had. With fewer it stays, since nobody can tell which one was meant. Only the
values count: a new comment or a new range takes no value out. The answer names what went and what stays
([What an update tells](#what-an-update-tells)).
Update a report that came in over HL7 v2 with its results contained in it: a transaction that has them as
entries of their own is answered `422`, and nothing changes. The same answer comes where the template
requires a value for each result, as KDS_Laborbericht does: FerroBRIDGE checks what you send before it puts the old value back
([#3718](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3718)).

### When a resource would need one of several values

Some entries hold several values where the whole resource stands for one, such as a report with
two events, with the numbers of two orders or with two statuses. No mapping says which one holds,
and the facade never picks one unseen, so it gives no resource for such an entry.

| Interaction | Answer |
|---|---|
| search | the other matches, and an `OperationOutcome` entry (`search.mode` `outcome`) with one `warning` for each such entry of the page. `Bundle.total` counts the entry as one, since it matches |
| read, vread, `$document` | `422` with the issue code `processing`, in the same words, less the total |

The words name the resource, the composition version with its day, the path of the entry and the
path of the values, and never a value: **read that entry in the CDR**. For a laboratory report with
several groups of results that have no names, they say when you can send the report again instead. Of
a report under the template of `hl7v2-laboratory` they never say so: no release stored one without the
names, so it is of another application or holds more than one report.

**With a mapping of your own, one such entry can hide several resources.** Say your mapping makes a
`Condition` of each body site of a problem, and gives the qualifier of the problem to every one of
them. A problem with two body sites and two qualifiers then gives neither `Condition`. The total
counts one for the entry, and the warning says so and that no other resource of the entry is given.
A search with the `_id` of either names the entry too. No mapping that comes with the server does
this: where one makes several resources of an entry, such as the medicines of an order, the template
lets each part that stands for the whole resource occur once.

An application that shows a list has to show this warning beside it, since the list lacks something
the record holds.

An entry the facade cannot give for another reason, such as a unit FHIR cannot carry, still answers
`500`, a search included. No specification governs these answers: our own design.

## Drafts

A clinician can save a composition before it is finished. openEHR marks such a
version `incomplete`, and it may lack fields that are mandatory in a finished one
(RM 1.1.0 Common, Version Lifecycle). A version marked `abandoned` is a draft that
was given up. No draft leaves the bridge as a finished document.

**The last finished version is what you get.** While a draft stands over it, every
way out gives the finished version below. If that version was deleted before the
draft began, nothing from before the deletion comes back.

**An `abandoned` draft with no finished version goes out as nothing.** Nobody will
finish it, so a read answers `404` with the reason.

A composition whose author is still writing its first version goes out like this:

| Way out | What you get |
|---|---|
| read and vread of a `Composition`, a `DiagnosticReport` or an `Observation` | the resource with the status `preliminary` |
| read and vread of a `CarePlan`, a `MedicationRequest` or a `ServiceRequest` | the resource with the status `draft` |
| read and vread of any other type | `404` with the issue code `suppressed` and the reason |
| search | the same types with the same status; the others are left out, and an `OperationOutcome` entry says how many compositions were drafts |
| `Composition/$document` | the document, its Composition with the status `preliminary` |
| `Patient/$summary` | the entry is not listed, and its section says how many entries are in a draft |
| `DocumentReference` and `List` | the document is left out and counted in a warning |
| the OMOP load | nothing is loaded, and the report counts the draft under `left_out` |
| an outgoing event | nothing is sent until the author finishes the version |

**Nothing changes a composition while a draft is on top.** The bridge commits
finished versions, so a change would finish the draft in its author's place. An
update and a transaction with one answer `409`. An HL7 v2 message
that changes or cancels a stored composition is answered `AE`, and it stands under
Failures with the reason `draft-open`. A composition in the wrong record is not
moved while its draft is open.

To let changes through again, do one of these in the application that wrote the
draft:

- Finish the draft: store it as a `complete` version.
- Store the content of the last finished version again as a `complete` version. An
  `abandoned` draft needs a step in between, because openEHR has no way from
  `abandoned` to `complete`: store that content as `incomplete` first, and then as
  `complete`.

Do not delete the draft to get past it. openEHR cannot delete one version: a
deletion takes the whole composition out of the record, the finished version with
it, and no reader gets that version any more.

A read asks the CDR once: the version carries its state and its commit time. A
search has to find the drafts too, because a draft from which the searched code
was removed would hide the finished entry:

| Search | Queries for each search declaration, when there is no draft |
|---|---|
| names a patient or an `_id`, and its other parameters are read on the composition | 1, which names the drafts as well |
| the same, with more matches than the page holds | 2, one after the other; 2 at once on every later page |
| a parameter read inside an entry, such as `code` | 2 at once |
| names no patient and no `_id` | 2 at once |
| `_count=0` or `_summary=count` | 2 at once |

With a draft, one query more finds the versions below the drafts, and one for
each declaration reads those that are given. A search that meets more than 500
drafts says so; name a patient to have each one looked at.

**An `inactive` composition goes out as nothing.** openEHR uses the state for content that
is "no longer valid for use" and still "informationally valid with respect to the real world
activities it represents" (RM development, Common, 6.3.1.2). So it can hold something true. A
system that closes its documents when a patient goes home marks an allergy or a medicine in them
with the rest, and the patient still has it. **What you do not get stands in the record itself: look
there, in the CDR or in the application that wrote it.**

| Way out | What you get, and what it says |
|---|---|
| read, and a vread of the inactive version | `404` with the issue code `suppressed` and the reason |
| search | nothing of it, and an `OperationOutcome` entry says how many compositions are marked and where to look |
| `Patient/$summary` | the entry is not listed, and its section says how many entries are in such a document and where to look |
| `DocumentReference` and `List` | the document is left out and counted in a warning, apart from the drafts |
| the OMOP load | nothing is loaded, rows of it go under `[etl] deletions`, and the report counts it under `left_out`, apart from the drafts |
| [the outgoing feed](fhir-outbound.md) | a plain `DELETE` of what it sent. The receiver is given no reason |

An older version below an inactive one is not given in its place. A vread that names the older
complete version still answers it, as history. Once a later version is `complete`, that version goes
out. A step (`ACTION`) in an inactive composition still counts for the status of the plan it belongs
to, because it was done.

Leaving it out is FerroBRIDGE's own choice. No R4 status of a resource it gives out as clinical content says
that the content is no longer valid for use: `entered-in-error` says that it was made in error. R5 has such a code for a `Composition`,
`deprecated`. Two R4 codes come near it, and neither is used: `List` has
`retired`, and `superseded` of a `DocumentReference` says that another reference took its place.

Nothing makes an inactive composition current again but a person who stores it as `complete`. The
bridge commits `complete` versions, so an update and a transaction with one answer `409`. An HL7 v2
message that corrects the composition, or takes a part of it back, is answered `AE`, and it stands
under Failures with the reason `marked-inactive`. A composition in the wrong record is not moved
while it is `inactive`. When the content holds after all, store it again as a `complete` version,
and send the change again.

A message that takes back a whole laboratory report, a visit or a letter goes through: the composition
is deleted, so the value cannot go out again later. For a report and a visit the bridge looks at two
versions first: the inactive one has to say the same as the one right before it, and that one has to be
the bridge's own. Otherwise the message is answered `AE`, because the deletion could take along what
somebody else wrote. So it is when somebody stored the report in between, also without a change. A letter
is deleted without that look, and the sender is told when somebody else had changed it.

Which version each way out gives is FerroBRIDGE's own design.

## Provenance

Every composition the facade commits carries a `FEEDER_AUDIT`, which is the
reference model's own element for data transformed into openEHR form: the
source resource's `id` and type as an `originating_system_item_ids` entry, its
`meta.versionId` as `originating_system_audit.version_id`, and the configured
`system_id` naming the bridge. When a machine (a client credentials token)
made the request, its client is the originating system
(`originating_system_audit.system_id`) and the bridge the feeder system
(`feeder_system_audit.system_id`), which RM `FEEDER_AUDIT` records for a
feeder "different from the originating system". A source resource that carries no `id` is
recorded as unknown, never given one. So a reader of the CDR can tell which
FHIR resource a composition came from without asking the bridge.

The CDR writes who committed each version, from the credential it
authenticated. A single write states the change type and `system_id`, which
names the bridge, in `openehr-audit-details`, and no committer: ITS-REST
1.1.0 leaves every member of the header optional, and a CDR that writes the
committer itself refuses one that says more than its own. A transaction's
CONTRIBUTION must carry a committer in its `audit` and in every version's
`commit_audit`, so there the facade names the party the CDR authenticated,
and nothing more:

- under the bridge's own client credentials grant, a `PARTY_IDENTIFIED`
  named by its client id;
- as a Basic user with [`[cdr] committer_issuer`](../operate/configuration.md#cdr)
  set, the placeholder `{"_type": "PARTY_IDENTIFIED", "identifiers":
  [{"_type": "DV_IDENTIFIER", "issuer": "<committer_issuer>", "id":
  "<user>"}]}`;
- under [`[cdr.endpoint.credentials.onward]`](../operate/configuration.md#cdrendpointcredentialsonward),
  where the request reaches the CDR under the token the caller's was
  exchanged for, the same placeholder with the exchanged token's `iss` and
  `sub`;
- otherwise, a `PARTY_IDENTIFIED` named by `system_id`.

The caller the facade authenticated is recorded in the bridge's own
[access record](../operate/access-record.md), and a machine caller as the
originating system above. The facade sends no attestation.

### Composer

Regulation (EU) 2025/327 Art 13(4) has a record identify the health
professional who registered or updated it, and the RM makes
`COMPOSITION.composer` the person primarily responsible for its content. When
a mapping sets no composer, a write from an authenticated caller names the
party its token identifies ([an update](#writes) that leaves the author out is
different), as a `PARTY_IDENTIFIED` with one `DV_IDENTIFIER`,
issued under the token's `iss` unless the row says otherwise. The first row
that applies wins:

| Caller | `name` and `id` | `type` |
|---|---|---|
| a professional whose issuer's `[auth.issuer.<name>.attributes]` table reads `professional.hp_identifier` (IHE IUA) | `professional.name`, or else the identifier, and the identifier, issued by `professional.issuing_authority_name` or else the token's `iss` | `hp_identifier` |
| a token whose `fhirUser` is a `Practitioner` or `PractitionerRole` | the `fhirUser`, as written | `Practitioner` or `PractitionerRole` |
| the patient's own token, whose `fhirUser` is the `Patient` of its `patient` launch context (Art 5) | the `fhirUser` | `Patient` |
| a `RelatedPerson` with a `patient` launch context, a representative of Art 4(2) | the `fhirUser` | `RelatedPerson` |
| a machine (a client credentials token) | its client id, the originating system above | `device` |

For example, a practitioner's write names:

```json
{
  "_type": "PARTY_IDENTIFIED",
  "name": "Practitioner/pr-1",
  "identifiers": [{
    "_type": "DV_IDENTIFIER",
    "issuer": "https://auth.example.org/realms/clinic",
    "id": "Practitioner/pr-1",
    "type": "Practitioner"
  }]
}
```

A CDR that checks a relayed person act, such as FerroEHR under a `relay`
grant, accepts that composer; a machine's composer matches a `device` grant
whose `device_identifier_issuer` is the token's issuer.

When the bridge reaches the CDR under its own credential (client credentials,
Basic, or none), a create, update, conditional update or transaction whose
caller is none of these, such as a `Person` or a user whose token carries
neither a professional identifier nor a `fhirUser`, is refused with `403 forbidden` before any CDR call: the bridge
never commits a person's act under an anonymous composer. Under
[`[cdr.endpoint.credentials.onward]`](../operate/configuration.md#cdrendpointcredentialsonward)
the CDR authenticates the caller itself, so such a write is committed with the
default composer, and a professional's write still names them. With `[auth]`
off the surface has no caller, and the facade names its default composer,
`FerroBRIDGE`. Naming the party by its professional identifier, its
`fhirUser` or its client is FerroBRIDGE's own design.

Such a composer registered the resource. An answer never gives them as its author:
see [An author nobody stated](#an-author-nobody-stated).

### Healthcare provider

Art 13(4) has the record identify the healthcare provider as well. When a
mapping sets no `EVENT_CONTEXT.health_care_facility`, a create names one, as a
`PARTY_IDENTIFIED` with one `DV_IDENTIFIER`:

| Caller | Provider |
|---|---|
| a token whose issuer's `[auth.issuer.<name>.attributes]` table reads `provider.healthcare_provider_identifier` (IHE IUA) | that identifier, issued by `provider.issuing_authority_name` or else the token's `iss` |
| any other professional or machine, or no caller | `[facade.custodian]`, the health data holder this facade writes for |
| a patient, or a representative, writing in the patient's own record (Art 5) | none, since no provider registered it |

FerroEHR lets a system client write only for the facilities its
`commit_composition` grant names, so list the custodian's identifier there
([The rights in the CDR](../operate/cdr-rights.md)).

### A time nobody stated

An openEHR record needs a start time, an origin for each history and a time for each event and
action. When the sender states none, FerroBRIDGE fills in the moment it received the resource. It
does so for each time on its own: a procedure without a time is not put at the start of the stay,
and a result without one not at the time of the result beside it. The `feeder_audit` of the node
that holds the time says that it was filled:

- `feeder_system_item_ids` names the time, with the type `defaulted`: `/time` of an action or an
  event, `/origin` of a history. The start of the composition is `/context/start_time` in the
  `feeder_audit` of the composition.
- `feeder_system_audit.other_details` holds the value it was filled with, in an `ELEMENT` with that
  name and the node id `at0002`. For a laboratory report over HL7 v2 whose sender states no time, that
  value is the latest the result can be of (OBX-19, or else MSH-7).
- `feeder_system_audit.time` is the moment FerroBRIDGE handled the message, as in every record it
  writes. It says nothing about the filled value.

An action handled at 11:00 whose time was filled with 10:30 reads:

```json
"feeder_audit": {
  "_type": "FEEDER_AUDIT",
  "originating_system_audit": { "_type": "FEEDER_AUDIT_DETAILS", "system_id": "LAB" },
  "feeder_system_item_ids": [
    { "_type": "DV_IDENTIFIER", "issuer": "ferrobridge.example", "id": "/time", "type": "defaulted" }
  ],
  "feeder_system_audit": {
    "_type": "FEEDER_AUDIT_DETAILS",
    "system_id": "ferrobridge.example",
    "time": { "_type": "DV_DATE_TIME", "value": "2026-09-25T11:00:00Z" },
    "other_details": {
      "_type": "ITEM_TREE",
      "archetype_node_id": "at0000",
      "name": { "_type": "DV_TEXT", "value": "Values nobody stated, as they were filled in" },
      "items": [{
        "_type": "ELEMENT",
        "archetype_node_id": "at0002",
        "name": { "_type": "DV_TEXT", "value": "/time" },
        "value": { "_type": "DV_DATE_TIME", "value": "2026-09-25T10:30:00Z" }
      }]
    }
  }
}
```

The openEHR Reference Model gives `other_details` to "any custom meta-data" and defines no names in
it, so this form is FerroBRIDGE's own design. A received document names the elements the composition
does not carry in the same tree, under the node id `at0001`; the tree then has the name of that list.

Each node carries its own record, so it stays true when another entry is added, removed or
replaced. FLAT and STRUCTURED have no key for the `feeder_audit` of a history, so read the record
as canonical JSON to see it.

The sender is told of each one as `information`. An answer leaves a filled time out, and so do
the patient summary, the description of a document and the OMOP load. Where FHIR
or the International Patient Summary requires the element, it is there with the data-absent-reason
`unknown` and no date: `Composition.date`, `Immunization.occurrence[x]`,
`MedicationAdministration.effective[x]`, `Procedure.performed[x]`, and `Observation.effective[x]` of
a laboratory result.
A time somebody corrects in the record afterwards is no longer equal to the value it was filled
with, so it is answered. A new version that states the date names nothing as filled.

A resource whose profile requires the date is refused without it, with the element's name:
`MedicationRequest.authoredOn`, `Procedure.performed[x]`, and `effective[x]` of a laboratory
result, a body weight, a pregnancy status and an administration. An extension on the element that
says why the date is missing is accepted, and the refusal names it:
`http://hl7.org/fhir/StructureDefinition/data-absent-reason`. The answer says `unknown` for every such reason, `masked`
included (#3357).

Three more are refused:

- a stay (`Encounter`) sent on its own with `period.end` and no `period.start`, under the profile of
  a stay or that of an HL7 v2 visit. A start with only the reason why it is missing is refused as well. The record would hold
  a stay that starts when FerroBRIDGE received it, after it ended;
- a time stated in a type the mapping does not read, such as an `effectivePeriod` where it reads a
  `dateTime`. Somebody stated that time, so none is filled in for it;
- a report under the profile `hl7v2-laboratory-report` when it has neither a time nor the extension
  `hl7v2-time-not-stated`, because a later message finds its results by it. An HL7 v2 message without
  a time is stored, and the record says so
  ([Times without a time zone](../operate/hl7v2-face.md#times-without-a-time-zone)).

A discharge report whose stay has an end and no start is stored, since a refusal would lose the
letter. The stay in the CDR then starts at the moment of receipt, after its own end. The answer
leaves that start out. An application that reads the CDR directly has to check the `feeder_audit`
before it computes the length of a stay.

A search by date compares the time the record holds, and so does `_sort` by date. Both use the
moment of receipt for a record with a filled time, and the resource in the answer has no date.

#### A record of release 0.0.43 or earlier

Such a record names only its filled start. The release filled every other time with the same
reading of its clock, to the fraction of a second, so FerroBRIDGE reads a time equal to a filled
start as filled too. An old procedure without a date then has none in the answer.

Two kinds of filled time in such a record cannot be told from a stated one, and still read back as
the moment of receipt:

- the time of an event or an action in a record whose start was stated;
- the time of an entry that a later update replaced in a record of several entries.

The other way round, a start that another application corrected in such a record is left out as well,
because the record still names it as filled.

Sending the resource again does not always help. The same `meta.versionId` is a replay and commits
nothing, and a procedure or a prescription without its date is now refused. Send it as a new version
with its date, or with the data-absent-reason extension on the element.

#### Reading the record from the CDR yourself

An application that reads the CDR directly gets the filled times as well. Select the `feeder_audit`
of the node with every time you read:

```sql
SELECT a/time/value AS performed, a/feeder_audit AS action_audit,
       c/context/start_time/value AS started, c/feeder_audit AS composition_audit
FROM EHR e CONTAINS COMPOSITION c CONTAINS ACTION a[openEHR-EHR-ACTION.procedure.v1]
WHERE e/ehr_id/value = $ehr_id
```

`performed` is filled when `action_audit` names `/time` as `defaulted` and the element `/time` of its
`feeder_system_audit.other_details` equals `performed`. In a record of release 0.0.43 or earlier it is filled
when it equals a `started` that `composition_audit` names.

Do not sort by a filled time, show it in a trend or compute a duration with it. The offset of a
filled event from the origin of its history says nothing about when it was measured.

### An author nobody stated

An openEHR record needs a composer, "the person primarily responsible for the content". When a
resource names no author, FerroBRIDGE fills in who sent it, as the table under
[Composer](#composer) says, or `FerroBRIDGE` itself. Who sends a prescription is not always who asked
for the medicine, so an answer names nobody:

- `MedicationRequest.requester` of a prescription under the HL7 Europe profile, which requires it, the
  same element of a medicine in a discharge report, which MyHealth@EU requires, and
  `Composition.author` of a laboratory report have the data-absent-reason `unknown`;
- `MedicationDispense.performer` is left out.

This holds for a professional who signed in and sent the resource too: to stand as the requester, the
resource has to name them. A create without a requester is stored and not refused. When the resource
has an element for the author, the outcome of the write and of `$validate` holds an informational
issue that names it, says that nobody stated it and that the resource can name it.

The interpreter (OBR-32) or else the responsible observer (OBX-16) of a report that an HL7 v2 message
names is stated, and is answered, and so is the
ordering provider (ORC-12, OBR-16) of a message without results. The ordering provider of a result,
the operator who keyed in the event (EVN-5), a device that sends its own results and the system that
stands in when a result or a visit names nobody are not
([HL7 v2](../operate/hl7v2-face.md)).

A received laboratory report is stored with the author it names as its composer. Of a person and
organisations or devices the person is the composer, and the answer names the others as not stored. Of
several persons the one who also attests the report is the composer, or else the first, and each other
one is stored as a participation of the context with the function `author`; the answer names them. A
received patient summary (`eps`) or vaccination card (`euvac`) is refused whole: these mappings only read a
record.

The mapping of the hospital discharge report (`hdr`) does not map a received `Composition.author` into
the record. Such a document reads back with an `unknown` author, also when it named one.

The `feeder_audit` of the composition lists such a composer as `/composer`, with the type
`defaulted`, and its `other_details` holds the elements `/composer/name`, for each identifier
`/composer/identifiers`, and for an external reference `/composer/external_ref`. A composer somebody
corrects in the record afterwards, or gives an external reference, differs from those and is
answered. A later message or resource that states the same party takes the mark away. Somebody who
confirms by hand that the filled party or time is the right one changes no value, so FerroBRIDGE cannot
tell and still reads it as filled; to state it, send it, or remove its `defaulted` entry from
`feeder_system_item_ids`. No specification says what is read from a composer that was filled in: this is
FerroBRIDGE's own design.

A record of release 0.0.43 or earlier lists every composer that no element of the resource gave, a
clinician of an HL7 v2 message included, and does not say which it was. FerroBRIDGE reads none of
them as the author: a missing name can be looked up, and a wrong one is taken for who prescribed.
The composer is still in the record in the CDR.

## Writes

A create resolves the subject to an EHR: the identity map first, then the CDR
by subject id and namespace, and only then the configured policy. With
`ehr_policy = "existing"` an unknown subject is refused; with
`create_on_first_write` the facade creates the EHR and records it.

`If-None-Exist` behaves as R4 defines it: no match creates, one match answers
`200` with the resource that already exists, and several matches answer `412`.
The search it runs is over the identity map, so the parameters it answers are
`_id` and `identifier`, each in the comma-separated OR form. `identifier`
matches the `Resource.identifier` of every resource the facade committed, in
the token forms `[code]`, `|[code]` and `[system]|[code]`; the `[system]|`
form is refused. Any other parameter is refused, because a silently narrowed
search would turn a duplicate into a second composition. A person, a professional and an
organisation are looked for [in the CDR](#party-resources).

A create answers `201` with `Location` naming the FHIR resource under the
configured base URL and `ETag` carrying the version.

That `Location` is `[base]/{type}/{id}/_history/{vid}`, and a `GET` of it is
the R4 vread. The `{vid}` is the version tree id of the composition version
the write committed. The facade finds that version in the CDR's revision
history of the composition, reads it, and answers it with its `ETag`. A
`{vid}` the history does not list answers `404`, and a version the CDR reports
deleted answers `410`. An earlier version stays readable after the latest one
was deleted.

A read and a vread also answer `Last-Modified`: the commit time the revision
history records for the version, as an HTTP-date. That costs one more CDR
call per read. A commit time with no UTC offset names no instant, so that
answer carries no `Last-Modified`.

An update needs `If-Match` when the map knows the id. Without one, the facade
reads the CDR's current `ETag` and answers `412` with it on a mismatch rather
than overwriting a version the client never saw. Send back the `ETag` a read
or write answered, `If-Match: W/"1"`: the facade completes that `versionId` to
the current composition version and answers `412` with the current `ETag`
when it is stale. A value that names no version is `400`. The body must
name the id the URL names: a body with no `id`, or another one, is `400`. A `PUT` to an id the map does
not know is a `404`: the facade does not upsert, and the
`CapabilityStatement` says `updateCreate: false`.

An update changes the entry of the resource it names. Everything else in the
composition stays: other entries, the author, the setting and the participants.
An update that would change or take away what that other content shares, such as
the start time or the author, is refused with `422`, names the element and
writes nothing. Send that value as the server gives it, or change it in the
application that wrote the record. The same moment in another time zone is no
change.

When the composition holds nothing but that entry, the update is applied whole,
whichever application wrote it: with the time, the status, the identifier and
the author as sent. The parts of its context that the update does not say stay,
such as the participants, the setting and the place of care.

openEHR has no composition without a start and an author. An update that leaves
out the element the mapping writes one of them from, such as `authoredOn` or
`requester`, is refused with `422` when the record states that value, and the
answer names the element. A value nobody stated, which FerroBRIDGE filled in,
stays until an update states one, and so does one no mapping writes. The place of care of an
`Encounter` cannot be removed by an update either.

The caller of an update never becomes the author of a resource whose mapping
writes the author. Where no mapping writes it, as for a laboratory report or a
`ServiceRequest` alone in its composition, the author the record states stays,
and an HL7 v2 message that states one replaces it. The caller takes the place
only of `FerroBRIDGE` itself, and so does who a message names for another reason,
such as who ordered a result; the `FEEDER_AUDIT` then still lists the author as
filled in, and no answer gives them as the author
([An author nobody stated](#an-author-nobody-stated)). An author or a start that
was filled in and stays is still listed so, and one that was corrected in the
record since counts as stated. The healthcare provider
of the caller never replaces the place of care; a mapping or an HL7 v2 message
that names one does. Who made the update is in the commit audit.

What the entry itself holds and no read shows stays where it stood while it is still true, such as
the cause of a diagnosis that another application stored, or the structured directions it recorded in
a slot that the template keeps open. Each element that goes is named in the answer
([What an update tells](#what-an-update-tells)), and by name, place and version in the log at `warn`.
The version before still holds it. A resource that is sent back as it was read changes none of it, and
the answer then says nothing of it.

| The update | What happens to what a read does not show |
|---|---|
| changes something else in the entry | it stays, and one line of the answer names all of it, so that a person can check that it is still true |
| takes a part out, such as a reaction | it goes with that part |
| makes the entry about something else, such as another diagnosis or another medicine | it goes, its links to other entries and its number in another system too: what was said of the one is not said of the other |
| gives the medicine another strength in its name | the same as for another medicine, also under one code. A strength is a number with its unit in UCUM, so `1 g` is `1000 mg`, and `500 mg` is not `500 ug`. What cannot be judged counts as another one, such as `1.000 mg` beside `1 mg`, or a unit that is no UCUM code beside another way to write it. A name without a number makes no other medicine |
| gives a new dosage | the old amount of a day, the directions for a machine, the specific directions, the structured dose and timing (`therapeutic_direction.v1` and what specialises it), the timing of the activity and the reason for the dose go |
| gives another status, or leaves it out | every part of the status that stood goes with it, such as "active" beside a recurrence |
| changes anything | the day the entry was last updated goes. The day of its next review stays |

An entry is about something else when none of the codes a read gave for it is still sent, or, where it
has no code, when its words differ. Another display, one more code, other capitals or spaces, or a
comma or full stop around a word change nothing. A hyphen does. A correction of a typing error in a
diagnosis without a code therefore takes out what was said of it, by name. A part, such as a reaction,
is held member by member: the same route does not make two reactions one, and a reaction by another
route is another one.

An update of one of several parts, such as one of two reactions, is about the part it still names. When
it may be about two of them and the record holds more about one than a read shows, the answer is `422`
and nothing is saved. Change one at a time, and send the others as you read them. The names of the
elements in these answers are those of the template, in English.

An element that a read shows and that no mapping writes, such as the severity of a diagnosis, stays when
it comes back as it was read. An update reads the standing entry out first, so with a terminology server
it fails when that server does not answer, also for a resource that needs no translation itself.

A term mapping or a normal range that stands with a value goes when the update writes that value
again, and no answer says so ([#3597](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3597)).

A requester or author that other content shares and that has the same
identifier is the same person: when the update writes another `display` beside
it, the record keeps the name it has and the answer is `200`.

A body site, a specimen or an analyte can be a resource of its own and a part
of a larger entry of the record. An update of it replaces that part alone, and
the rest of the entry stays, such as the name and the conclusion of a laboratory
result. The time of an analyte is the time of its result, so an update of the
analyte that changes `effectiveDateTime` is refused with `422`. A specimen or an
analyte cannot be created on its own, since it does not name the test. An
update of one in a transaction is applied as the same update alone.

A conditional update, `PUT /fhir/{type}?[search parameters]`, finds the
resource by the `_id` or `identifier` search the conditional create takes and
follows R4 http.html §3.1.0.4.3. One match is updated, as an update of its id
would be, and the body may carry no `id` or that match's `id` (another is
`400`). No match and no `id` in the body is a create, which needs the create
permission as `POST /fhir/{type}` does. No match with an `id` in the body is
`404`, because the facade does not create on update. Several matches are
`412`. A `PUT` of the type with no search parameters is `400`. The
`CapabilityStatement` says `conditionalUpdate: true`.

A `transaction` Bundle maps every entry first and commits the lot through one
ITS-REST contribution so the CDR makes it atomic. The facade uses `fullUrl`
in two places. It names each entry by its `fullUrl` in every refusal, or by
its position when it has none. And a `subject` or
`patient` reference whose value is another entry's `fullUrl` is read through
that entry: the person is the pseudonym the identity source holds for that
entry's identifier in the first accepted domain, asked once per identifier
for the whole Bundle. The
facade resolves no other reference. A reference is mapped as the resource
carries it, and the facade never fetches a referenced resource from anywhere.
Any failure answers one `OperationOutcome` naming every failing entry, and
nothing is committed.

Each entry of a transaction is the interaction its `request` names, as R4
processes it "as if they were an individual interaction" (http.html
§3.1.0.11), and every write goes into the one contribution:

| Entry `request` | Runs as |
|---|---|
| `POST [type]` | create, ignoring the resource `id` and `meta.versionId`; with `ifNoneExist`, one match creates nothing and answers `200 OK` naming the resource, several refuse the Bundle with `412` |
| `PUT [type]/[id]` | update of that id: a later version of its composition, the entry's item replaced and every other entry as it stood; the body names the same `id` (`400` otherwise), an unknown id is `404` |
| `PUT [type]?…` | conditional update (§3.1.0.4.3): one match updates it, no match and no body `id` creates, no match with a body `id` is `404`, several matches `412` |
| `GET [type]/[id]`, `GET [type]/[id]/_history/[vid]`, `GET [type]/[id]/_history`, `GET [type]?…` | read, vread, history or search, answered after the writes committed (§3.1.0.11.2) |
| `DELETE`, `PATCH`, `HEAD` | refused with `405`, and nothing is committed |

An entry with no `request` is refused with `400` (the `Bundle` invariant
`bdl-3`), and so are two entries that update one resource (§3.1.0.11.2: "If
any resource identities ... overlap ... the transaction SHALL fail"). A
Bundle with no entry answers an empty `transaction-response`.

A committed transaction answers `200` with a `transaction-response` Bundle,
one entry per request entry in the same order. A created entry's `response`
carries `201 Created`, an updated one `200 OK`, each with the `location`
`[base]/[type]/[id]/_history/[vid]` and the `etag` `W/"[vid]"` a single write
answers, and an `outcome` naming each loss the entry's mapping declared, as a
single write answers it under `return=OperationOutcome`. An entry that gives
several resources, such as an order with several medicines, answers the
location of the first. An entry another one's mapping stores with itself is
held to the same rule: what would change its meaning, or a security label,
refuses the Bundle, and what is only left out is named with the other entry.
Sending the same
Bundle again creates again; give its `POST` entries `ifNoneExist` to make the
re-send commit nothing.

An entry whose mapping links a resource as a composition of its own (a
FHIRconnect linked mapping) is refused with `422` and `not-supported`: the
linked composition's id exists only once the CDR commits it, so it cannot
share the transaction's one contribution. Send that resource on its own, or as
an entry of a `batch`, whose entries commit one at a time.

A `batch` Bundle runs each entry as the single interaction its `request`
names, and answers `200` with a `batch-response` Bundle, one entry per request
entry in the same order (R4 http.html §3.1.0.11). An entry has the scope check, the
refusals and the audit line of that interaction. The entries run in the order R4 gives
for a transaction, every `DELETE` first, then every `POST`, every `PUT` and every `GET`,
and the answer keeps the Bundle's order.

| Entry `request` | Runs as |
|---|---|
| `GET [type]/[id]` | read |
| `GET [type]/[id]/_history/[vid]` | vread |
| `GET [type]/[id]/_history` | history, of a party resource |
| `GET [type]?…` | search |
| `POST [type]` | create, with `ifNoneExist` as its `If-None-Exist` |
| `PUT [type]/[id]` | update, with `ifMatch` as its `If-Match` |
| `PUT [type]?…` | conditional update |
| `DELETE [type]/[id]` | delete, of a party resource, and of `Basic` with [SMART App State](facade-smart.md#smart-app-state) on, with `ifMatch` as its `If-Match` |

Each entry's `response` carries the status the single interaction answers,
with its `location` and `etag`. A successful entry carries its resource, or
none under `Prefer: return=minimal`, which reaches every entry, and a failed
entry carries its `OperationOutcome` in `response.outcome`. A CDR refusal of
one entry is that entry's status through the status table, and the other
entries still run. A batch may delete a person, as a `DELETE` alone may, and a person a
health record is about stays in both (`409`). A batch is not all or nothing: a deletion runs
first and stands when the create beside it is refused, and then the person is gone. So correct a
person with a `PUT`, never with a `DELETE` and a `POST`. A `PATCH` or `HEAD` entry answers `405`, a
`request.url` the facade routes no interaction for answers `404`, and an
absolute `request.url` under another server's base answers `400`. An entry
whose resource references another entry's `fullUrl` answers `400 invalid`,
because R4 calls such a batch non-conformant; the other entries run. A Bundle
with an entry that carries no `request`, or a `POST` or `PUT` entry with no
resource, is refused whole with `400`, naming each such entry, and nothing
runs.

An HL7 v2 message that the [HL7 v2 face](../operate/hl7v2-face.md) receives
goes through this same path as a transaction of its Bundle's entries, so the
same identity and replay rules apply to it. Its entries are keyed by the
[message](../operate/hl7v2-face.md#a-repeated-message) and their position in the Bundle, so a
message sent again commits nothing and is answered `AA`, as its first delivery
was. A message whose delivery overlaps another of the same message is refused
and commits nothing. Each composition's `FEEDER_AUDIT` names the sending
application, the order numbers and the message (see the HL7 v2 face page)
where a resource would be named here. A subject reference to another entry of the
Bundle is read through that entry: the person is the referenced resource's
first `identifier`, the same pair a `subject.identifier` names.

### References the request does not carry

A `reference` mapping reads the resource a reference points at. FHIRconnect
says that when the resource is not in the request, "the engine should attempt
to GET it from the sending site. If not possible, the engine proceeds with the
mapping", and that it should stop at a level or track what it resolved. The
facade's policy beyond that is FerroBRIDGE's own design:

- In a transaction Bundle, an entry answers a reference to it first: by its
  `fullUrl`, or by `<Type>/<id>` when it carries an id. Such a reference is
  never read from this server or fetched.
- A relative reference (`Observation/abc`), or an absolute one under
  `[facade] base_url`, names a resource this server committed. The facade
  reads it through the identity map and the CDR, as a read of it answers.
- An absolute reference to another server is fetched with
  `Accept: application/fhir+json` only when its base is listed in
  `[facade.references] fetch_bases`, and a redirect is not followed. The list
  is empty by default, so by default the facade fetches nothing, and a client
  cannot make the bridge call a URL it names.
- References are followed to `max_depth` levels (default 2: the request's own,
  then those of each resolved resource), and each literal is resolved once,
  so a cycle ends.
- A reference the facade does not resolve, because its base is not listed,
  the server answered a status other than `200`, the fetch timed out, the body
  is not the referenced resource, or this server holds no such resource, is a
  declared skip: the write proceeds without it. The log line names the
  reference, the base and the upstream status, never a body, and `$validate`
  answers it as a `warning` issue naming the reference and the reason.

Only a reference whose type some loaded `reference` mapping names is
followed, because no other is read. The keys are on the Operate page under
`[facade.references]`.

### Demographic references

A reference a mapping writes as a party (a recorder as the composer or as
`ENTRY.provider`, a participant) is never dropped. FHIRconnect sends it to a
demographics service, and with none "a FHIRconnect engine should use the IDs
maintained by the FHIRconnect engine's FHIR-server" (`engine/demographics.adoc`).
The facade is that server, so a relative reference, or one under
`[facade] base_url`, becomes an identity issued by that base:

- in `PARTY_IDENTIFIED.identifiers` as a `DV_IDENTIFIER` whose `issuer` is
  the base, whose `id` is `<Type>/<id>` and whose `type` is `fhir-reference`,
  where the FLAT format carries identifiers (`ENTRY.provider`);
- in `PARTY_PROXY.external_ref` as a `PARTY_REF` in the base's namespace
  with a `GENERIC_ID` of scheme `fhir-reference`, on the composer and on a
  participation's performer, whose FLAT keys carry only the reference.

A read turns either back into the same `Reference.reference`. A reference to
another server keeps that server as its issuer.

A party that travels in the same Bundle or in `contained` is on no server for
that reason. FerroBRIDGE finds it as FHIR R4 says for a Bundle
(`bundle.html#references`): by the `fullUrl`, and a relative reference by the
address it has beside the `fullUrl` of the resource that holds it. The record
then holds the name and the identifier the resource states, and no address. A
resource whose `fullUrl` is under `[facade] base_url` keeps its address, and one
that states neither a name nor an identifier, and has no address, is refused. The identity shapes are FerroBRIDGE's own
design. A CDR that refuses identified parties in clinical content answers
`422`, and the facade passes its words through in `issue.diagnostics`.

## Party resources

A party context (a FHIRconnect context whose template is rooted at a `PERSON`,
`ORGANISATION` or `ROLE`) serves its resource type from the CDR's demographic
store over the ITS-REST 1.1.0 Demographic API, DEVELOPMENT, which the release
marks `x-status: DEVELOPMENT`. It loads only with `[cdr] demographic` on: a
party context of your own with the gate off is a boot refusal, a shipped set
leaves its party contexts out, and one resource type is
served by one party context. The correspondences live in the mapping files,
for example `Patient` and `Practitioner` onto a `PERSON`, `PractitionerRole`
onto a `ROLE`, and `Organization` onto an `ORGANISATION`.

- **Identity.** The id is the party's `versioned_object_uid` and
  `meta.versionId` its version tree id; the identity map holds only a
  `Patient` party's pseudonym. One `PERSON` reads as a `Patient` and as a `Practitioner` under the same
  id, because FHIR scopes an id to its type.
- **Interactions.** `read`, `vread`, `history-instance`, `create`, `update`
  (over the version `If-Match` names, or the latest) and `delete` (the latest
  version; with an `If-Match` that names another one, a `412` and nobody is deleted). The Demographic API has no search or list operation, so a party
  type offers no search, and the `CapabilityStatement` documents that on the
  type. With [`[facade.party_search]`](../operate/configuration.md#facadeparty_search)
  a configured type is searched by `identifier` or `name` through the Cadasto
  experimental AQL demographic extension, or by `_id`, and the statement
  declares `search-type` and exactly those parameters on that type. A CDR that does not
  serve the extension answers the search with `501 not-supported`.
- **The patient's EHR.** A `Patient` create or update first asks
  [`[identity_source]`](../operate/configuration.md#identity_source) for the
  pseudonym of its identifier in the first accepted domain, and refuses
  before anything is committed when it gets none. After the commit the state
  store records the party's id against the pseudonym, so the clinical
  resources that name `Patient/<id>` find the EHR keyed by it. With
  `ehr_policy = "create_on_first_write"` the facade also looks that EHR up
  and creates it when the CDR holds none. Under `existing` the write sends no
  EHR call, and a `Practitioner` never gets one. When the EHR call fails after the party committed, the answer is the
  EHR refusal with a warning that names the stored `Patient`.
- **The death of a patient.** The set `annex-x` holds `deceasedBoolean` as a flag, and
  `deceasedDateTime` as the flag and a date with the precision it was sent with. A read
  gives the date, or `deceasedBoolean` where the record has no date or only an approximate
  one. A date with a time that lacks its seconds or its offset is given as the day. To know
  whether a patient has died, look at both forms of `deceased[x]`, not at `active`: a patient
  who died may stay `active` for some time.
- **A death that contradicts itself.** A record that holds a date of death and says that the
  person lives is not given: a read and an update answer `422`. Correct the
  record in the CDR; an update over FHIR cannot. The results, the allergies and the rest of that
  patient are found and written as before.
- **A person who cannot be given.** One such record hides no other: a search and a history give
  the others and name this one in an `OperationOutcome`, in a history in the `response` of its
  version. That holds for a death that contradicts itself, a record that holds something with no
  FHIR form, a party of a template no mapping reads, and one the CDR names and no longer holds.
  A version that deletes the person is a `DELETE`. When the CDR or the terminology server does
  not answer, the search or the history fails as a whole.
  A search on behalf of a caller (`[cdr.endpoint.credentials.onward]`) can match a person the CDR
  does not let that caller see. It gives the others and one warning (`suppressed`) that this is
  not all there is, so that nobody registers the person again. When it has nobody to give and no
  other page, the search is a `403` with the same words, also by `_id` and with `_count=0`: a program
  that counts the matches would read a `200` as "not known here". A later page that has nobody to
  give is a `200` with the warning, since you have the pages before it. Neither says who it is, but both confirm that
  somebody who fits the search is known. A CDR that leaves the person out of the result of the query,
  and does not answer `403`, gives no sign of it, so the answer cannot warn. A `403` on the
  bridge's own credential says nothing of one person, and fails the search.
  A version in a history that is not given has no `resource`. That deviates from FHIR R4, which
  asks for one beside a `PUT` or a `POST` (`http.html#history`); the version is named, so nobody
  takes the history for whole.
- **A person is not registered twice.** Send a create
  with `If-None-Exist: identifier=<system>|<value>`, or `request.ifNoneExist` in a batch. The
  bridge runs the search that a `GET` of the type runs, for the same caller, so it needs
  `[facade.party_search]` and the scope to search. It takes `identifier` or `_id`, one at a time.
  Send the system with the number: a bare `identifier=1234` matches that number of any hospital, so
  you would be given somebody else's patient. A `name` is a `400`, because it does not tell one
  person from another: `name=jans` also finds Jansen.

  | The search finds | Answer |
  |---|---|
  | nobody | the create runs |
  | one | `200` with the one that exists, its `Location` and `ETag`; nothing is stored. Compare the name and the date of birth before you use it |
  | several, or one that cannot be given | `412`; nothing is stored |
  | only persons the CDR does not let the caller see | the `403` of the search; nothing is stored |

  Without a search for the type, or with another parameter, the create is a `400` that names the
  header, and nothing is stored. `conditionalCreate` in the `CapabilityStatement` says which types
  take it. For a type other than `Patient` the search and the create are two steps, so two creates at
  the same moment can both find nobody.
- **One person for each patient.** A `Patient` is one person for the pseudonym the identity source
  gives, whatever creates arrive, at one replica or at several, with and without the header. The
  bridge holds the patient in the state store while it stores them, and a second create waits, 20
  seconds at most.

  | The create of a patient | Answer |
  |---|---|
  | who is stored already, with an `If-None-Exist` that finds them | `200` with the one that exists |
  | who is stored already, otherwise, also when it is sent again because its answer was lost | `409` that names the `Patient`; nothing is stored |
  | whom the CDR holds as a person with numbers and nothing else, as FerroEHR stores one when the patient index announces them | `201`: that person gets what was sent, and keeps their other numbers and the reference to the health record |
  | whom the CDR holds as a person with a name, a date of birth or anything else, whoever stored them | `409` that names the `Patient`; nothing is stored |
  | whose number several persons in the CDR have | `409` that names each of them; nothing is stored |
  | whose number stands in the CDR with somebody who is another person to the patient index | `409` that names that `Patient`; nothing is stored |
  | when the CDR does not answer whether it holds them, or refuses the question | the error of that question; nothing is stored |
  | while another one is still being stored after the wait | `503` with a `Retry-After`: send it again |
  | that the CDR gave no answer to | the error of that call, with the warning that the CDR may have stored the patient |
  | after such a one, when the CDR has the number of the patient | `409` or `200`, as above, at once |
  | after such a one, when nobody is found | `503` with a `Retry-After` for five minutes; then the create runs |
  | after such a one, when the CDR cannot say it | `503` for five minutes; then `409` until a person has looked |

  **Compare before you use the `Patient` of a `409` or a `200`**: read the name and the date of birth.
  When it is another person, one of the two numbers is wrong. Correct the number and change nothing of
  the `Patient` that is there, or the results of one person go into the record of the other. The `409`
  tells a sender who may create and not read that somebody with this number is known.

  Before it stores a patient it has not stored itself, the bridge asks the CDR for a person with the
  number. That is one query more for a new patient, and none for a patient the bridge knows.
  To find a patient by the number, the bridge needs a
  [`system_query`](../operate/configuration.md#facadeparty_search) beside the `query` of `Patient`. It
  never asks for the number without its system, which is that of a stranger in another hospital too. The
  CDR cannot say it when there is no such query, when it does not serve it, or when it finds nobody for a
  caller it is asked for: it may shield that person. The [failures queue](../operate/operator-api.md#get-operatorfailures)
  then holds an entry `a-create-got-no-answer`, from the moment the answer failed to come. Look for the
  patient in the CDR. When they are there, update that `Patient` once with a `PUT`, and the bridge knows
  them. Close the entry only when they are not there: the next create then stores them. Without a
  `[state]` store there is no queue, and starting the bridge again takes its place.

  **Care goes on meanwhile.** Only the registration waits. Send results and other clinical data with the
  number of the patient in `subject.identifier`, which needs no `Patient`. That works when the patient has
  a health record, or with `ehr_policy = "create_on_first_write"`. Never make up a number: that is a
  second person to merge later.

  The CDR, and any proxy before it, has to end a request within five minutes. One that stores a person
  later than that can leave two, and nobody is told. A patient who was deleted can be stored again. When
  the CDR answers `404` for a person the bridge stored, the create is a `403` for a caller the CDR is asked
  for, since it may hide them, and stores them again otherwise. **Without a `system_query` for `Patient`
  the bridge cannot ask for a person that somebody else stored:** the create stores a second one and does
  not say so, and the bridge warns of that at its start.
- **What a `Patient` refuses.** `active` `false` and every `link` have no place in the
  record, so a write with one is a `422` that names it and says what to do:
  - `replaced-by`: the patient was merged into another one. Do not send them again without the
    `link`, since they would be registered as a patient in use. Tell the patient index of the
    merge; a read then says it.
  - `replaces`: tell the patient index of the merge, and send this patient without the `link`.
  - `refer`, `seealso`: the record holds no link between patients. Without it nobody reading
    this patient is sent to the other one.
  - `active` `false`: without it the patient reads as one in use.
- **An address or a number for a time.** An address held as temporary accommodation, by
  the code of the archetype or in the words "Temporary accommodation", has the `use` `temp`. One
  sent with it is stored with the code. An address and a number have the `period` the record gives
  their contact, so one that ended has a `period.end`. A `use` of `old`, and of `temp` on a
  number, is refused.
- **An address or a number that has ended.** Do not send one: a write of a `Patient` with a
  `period` that is over is a `422`, since the record would show the address or the number as
  the current one. When a patient moves, send the new address and leave the old one out; an
  update then takes it out of the record. You may send back a `period` the server gave you,
  unchanged. When you take out an end that is over, or send a later one, the update is a `422` as
  well: the record keeps the end, and the address would still read as one that is over. That holds too
  when your program fills in a member the record has no place for, such as the `use` `home`. When the
  address holds again, leave it out in one update and send it in the next, or send it beside the
  ended one. The record then holds the same address twice. To take one of the two out, leave both
  out in one update and send the one that holds in the next: an update that leaves out one alone is
  a `422`, since the record cannot tell which one you mean. A `period` that ends
  later, or that only has a start, is not stored, and one you take out stays; the answer names each
  with `Prefer: return=OperationOutcome`. A day with no time ends in UTC.
  The same holds for a `Practitioner`, a `PractitionerRole`, an `Organization` and a
  `RelatedPerson` where a mapping stores their address or number. The shipped mappings store
  neither, so there it is left out and named, and the write goes on.
  **The price:** a sender whose system always sends old addresses gets nothing of that patient
  stored, a death or a new address included, until it leaves the old ones out. The same goes for a
  program that does not know `period` and drops it from what it read: every update of a patient with
  an ended address or number is a `422`, until the update leaves that one out. One that has an
  end in the record cannot be changed over FHIR: leave it out, or correct it in the CDR.
- **What a `Patient` does not show.** FerroEHR's `openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0`
  holds more than the mapping gives, and no answer says so. An update keeps it. It is: the
  reference to the health record; who told of a death; what kind of postal address one is
  (business, mailing, residential, no fixed address); whether a number or an
  e-mail address is for personal or business use; and the relationships to contact persons,
  payers and care providers with the numbers those gave the patient.
  Nor does it say that a death is unknown: a record that says so reads as a `Patient` without
  `deceased[x]`, which most systems take for a living person
  ([#3501](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3501)). Read these in the CDR.
- **Template.** A party built against another template than the context's
  answers `404`. The template may be an ADL 1.4 OPT or an ADL 2 operational
  template, the one a CDR serves only on its `adl2` route included. ADL 2.4
  admits two node identifier coding systems (§4.2.5): an at-coded template
  names its nodes `[at0001]`, an id-coded one `[id3]`, and the paths of the
  model mapping name the codes the template and its data carry, because a
  path predicate is a shortcut for `[@archetype_node_id = …]` (BASE 1.2.0,
  Architecture Overview, Paths and Locators). FerroEHR's professional
  `PERSON`, `openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0`, is
  id-coded: its identifier is `details[id2]/items[id3]` and its full name
  `identities[id4]/details[id5]/items[id6]`. The header names the
  archetype's interface id and pins its release as the revision
  (`archetype: openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1`,
  `revision: 1.0.0`), as the FHIRconnect header does for any archetype; the
  context names the full template id. An at-coded path names no node of an
  id-coded template, and the load refuses it as a path the template does not
  have.
- **Status.** A Demographic API `400` is a `500`; `404`, `409`, `412` and
  `422` reach the caller as themselves, with the CDR's words in
  `issue.diagnostics`.
- **Authorization.** A `patient/` token reaches the one `Patient` its launch
  context names and no other party resource.
- **Bound professionals.** A `PERSON` that carries a binding key, an
  identifier of an issuer
  [`binding_identifier_issuers`](../operate/configuration.md#facade) names,
  is bound to a login at the CDR and provisioned through the CDR's SCIM
  service. The facade refuses a create, update or delete of such a party
  (a `Practitioner`, typically) with `403 forbidden` before it writes to the
  CDR, and the CDR refuses the same write from any client but an
  administrator or that SCIM client.

A `PractitionerRole` maps `practitioner` onto the `ROLE`'s mandatory
`performer`. The reference must name a `Practitioner` this facade serves,
relative (`Practitioner/<id>`) or under the facade's base, and carry nothing
beside `reference`; the facade answers any other reference, and a role with
no practitioner, with an error rather than dropping it. These rules are FerroBRIDGE's own design: no
specification defines a FHIRconnect mapping rooted at a party.

## `$validate` is a dry run of this server

`POST /fhir/{type}/$validate` runs the whole inbound path up to the commit and
commits nothing, which a test proves by counting EHRs and versions before and
after. It answers `200` for both verdicts: `information` issues when the
resource would commit, and an `error` issue carrying the validator's message
verbatim when it would not. The operation-level statuses mirror the create
path, so a `415`, a `422` for an unmapped profile or a `404` for an unknown
type reads the same on both routes.

The validator is this server, not the CDR. openEHR ITS-REST 1.1.0 documents no
composition-validation route, and a commit the bridge never finalises would
still write a version, so what runs is the mapping engine, the Web Template
validation the composition build performs, and the strict RM reader. Every
outcome says so in `issue.details`, so you can read what a verdict covers. A
CDR that refuses a composition this validator accepts still answers `422` on
the create.

## Status mapping

No specification governs what a CDR answer becomes on the FHIR wire, so the
mapping is FerroBRIDGE's own design. It lives in one table, each row citing
both sides, and one wire test asserts each row.

| The CDR answers | The facade answers |
|---|---|
| `422`, template validation | `422` with `validationErrors` verbatim in `issue.diagnostics` |
| `412` | `412` carrying the current `ETag` |
| `204` on a read, the composition is deleted | `410` |
| `404` | `404` |
| `401` | `401`, propagating `WWW-Authenticate`, never `403` |
| `400`, `405` or `415` | `500`: the bridge chose a call the CDR does not offer |
| any `5xx` | `502` carrying the upstream status |
| `400` on a search query | `500`: the bridge wrote the AQL the CDR refused |
| `408` on a search query | `502` carrying the upstream status |
| no answer: a connect failure or a timeout | `502` |
| no call: the token endpoint for the CDR credential fails or refuses | `502` naming the token endpoint's refusal, never the secret |
| `401`, and the token endpoint refuses the one renewal | `502` naming the token endpoint's refusal, never the secret |

Two answers come from the server itself, before or around the handler, and
under `/fhir` both are an `OperationOutcome`: a body over
`body_limit` answers `413` with the `too-long` issue, and a request that
outlasts `request_timeout` answers `504` with the `timeout` issue. The
`504` replaces the `503` problem other routes answer, because the facade is a
gateway to the CDR and the write may already have reached it. A request whose
body had not arrived when the time ran out answers `408` with the `timeout`
issue: the handler never had the request, so a client may repeat it. A handler
that fails unexpectedly answers `500` with the `exception` issue and the
request id in `diagnostics`; the cause stays in the server log.

## Paths are written as well as read

The engine is a bidirectional path model over FHIR JSON, because a mapping has
to construct a resource as well as read one. The model is guided by the element
table of the generated `fhir-types` crate, so it knows which elements repeat,
which are choice types, and which alternatives a choice admits. The three
read-side FHIRPath forms the published mappings use (`ofType()` and `as()`,
`extension(url)`, `resolve()`) are path-model operations; no FHIRPath evaluator
is embedded. FHIRconnect's `^` parent operator and `$fhirRoot` are not FHIRPath,
and the path model resolves them when the mapping is compiled.

## Terminology

The facade calls a configured FHIR terminology server for three operations and
one search: `$lookup` to resolve a code's display, `$translate` for a
`conceptmap` reference, `$validate-code`, and the `NamingSystem` search for a
code system the record names. The `$lookup` case is the common one, because
openEHR requires `DV_CODED_TEXT.value` while FHIR leaves `display` optional. A
terminology failure is an error, never a coding with a missing display.

A mapping that names a `conceptmap` is translated through `$translate` on
every read, write, search and `$validate`, and on the HL7 v2 face. The map is
read as authored from openEHR to FHIR: a composition going out as FHIR is
translated forward with the map's `url`, and a resource coming in is
translated with `reverse=true`. Every code is resolved before the composition
or resource is built, so a terminology refusal costs no CDR write. Only an
`equivalent` or `equal` match counts. An untranslated optional element is
reported as a loss, and an untranslated required one refuses the resource.
With no `[terminology]` section, a `conceptmap` mapping refuses with "no
terminology server is configured to translate through".

A coding with no `display` that goes into a `DV_CODED_TEXT`, or into a
`DV_TEXT` whose value would otherwise fall back to the coding's code (the
concept carries no `text` either), is looked up through `CodeSystem/$lookup`
on every run into openEHR (a write, `$validate`, `$toopenehr` and the HL7 v2
face): the display the server names becomes the value. A code the server does
not know refuses the resource unless
`[terminology] display_fallback` is `true`, which writes the code instead; a
failed call refuses either way. With no `[terminology]` section the code
stands as the value, and the run reports the fallback as a loss. An
`DV_CODED_TEXT` code of an archetype-local terminology (`local` or `openehr`)
is never looked up.

### A code system the record names

openEHR keeps a code under a short name of its code system, and FHIR gives the
address. The facade writes the address in every answer: a read, a search, a
history entry, a document and a party resource.

| The name in the record | `Coding.system` in the answer |
|---|---|
| `SNOMED-CT`, `LOINC`, `ICD10` | The address FHIR R4 gives the code system. No terminology server is needed |
| Any other name the terminology server registers, for one code system (`NamingSystem`) | That address, kept as `[terminology.cache]` says |
| A name it registers for none or for several, or with no `[terminology]` section | The name as recorded |

A terminology server that keeps no registry answers `404`, which registers no
name. Any other failure answers `502`. The version of the code goes out only in
the form the code system's versions take. No specification governs this: our own
design.

## What the facade does not do

It does not materialise a FHIR store, it does not implement Subscriptions, and
it does not send demographics to an external endpoint. Each of those is
recorded as outside the current design, with its reasoning, on the tracker.

It does not say that a date is approximate. openEHR can mark a date with `~`, and a
FHIR date has no place for it, so the date is served as it stands. A quantity marked
`~` is refused, since FHIR would read it as exact.
