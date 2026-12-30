<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The FHIRconnect operations

FerroBRIDGE serves the two operations the FHIRconnect specification defines for
its engine: `$tofhir` turns an openEHR composition into FHIR resources, and
`$toopenehr` turns FHIR resources back into a composition. Both are pure
transformations. Neither reaches a CDR, and neither changes server state, so
you can call them from a facade, a test or a shell.

<!-- toc -->

## The chapter and its pin

FerroBRIDGE implements the REST API chapter of the FHIRconnect specification
(FHIRconnect, Engine, REST API) at the specification commit the [pinned
versions](../evaluate/versions.md) name, with the chapter's FSH operation
definitions. The `context` fields are a fixed list: a call that supplies any
other part under `context` is refused with a `structure` issue, as the
chapter requires.

## Turning the lane on

Configure a mapping set. `[mappings] directory` names the tree of FHIRconnect
mapping files. The operational templates they compile against come from
`[mappings] templates` when it names a directory, and otherwise from the
`[cdr]`, which serves each template a context names. Everything is read once
at boot, so a mapping or a template that does not load stops the server rather
than the first request that touches it. `[operations]` carries the lane switch and the values a run needs beside
the payload. See [Configuring the server](../operate/configuration.md).

Without `[mappings]`, both operations answer `503` with an `OperationOutcome`.

## `POST /fhir/$tofhir`

The body is a FHIR `Parameters` resource in `application/fhir+json`:

```json
{
  "resourceType": "Parameters",
  "parameter": [
    { "name": "composition", "valueString": "<the composition as a JSON string>" },
    { "name": "templateId", "valueString": "Blood Pressure" },
    {
      "name": "context",
      "part": [
        { "name": "ehr_id", "valueString": "53d89df2-5501-4455-9a65-565a5d1ddb7c" },
        { "name": "patient", "valueReference": { "reference": "Patient/123" } },
        { "name": "who", "valueReference": { "reference": "Practitioner/456" } },
        { "name": "onBehalfOf", "valueReference": { "reference": "Organization/charite" } }
      ]
    }
  ]
}
```

The composition travels as a JSON string in either serialization. A canonical
composition carries its template at `archetype_details.template_id`; a FLAT one
carries none, so `templateId` is required with it and a FLAT payload without
one answers `400` with the issue code `required`. When the payload and
`templateId` both name a template and they disagree, the call is refused.

The answer is a `collection` Bundle carrying the mapped resources, exactly one
`Provenance`, and an `OperationOutcome` entry when the run declared a loss.

A composition can hold the archetype a context starts at more than once, for
example two diagnoses. The answer then carries one resource per occurrence,
and the one `Provenance` targets all of them. An occurrence
the context's condition does not admit maps no resource and is counted as an
`informational` issue; when the condition admits none, the call is refused.
Two resources that would take one id refuse the call.

Several contexts can map one template. The shipped set `mpd` has one for a prescription
and one for a dispense. What the composition holds then decides, and the order of the
mapping files never does: an order gives its `MedicationRequest`, an action at the step
"Prescription dispensed" its `MedicationDispense`, and a composition that holds both
answers with both. An action at another step, such as a dose that was given, is no dispense
and is counted in the `OperationOutcome`. When two contexts map the same entry, the call
is refused with the issue code `multiple-matches`, which names them: of two contexts of your
own, load one. The shipped set `annex-x` has such a pair, the encounter and its location, so
`$tofhir` refuses every composition of its health record template; read those over the
[FHIR facade](fhir-facade.md). No specification says which context runs, so this is
FerroBRIDGE's own design.

An entry of the composition that no context of the set maps is not in the answer. The
`OperationOutcome` says so with a `warning` for each archetype, with the number of entries.
In the patient summary of `annex-x` these are the vaccinations and the medicines recorded
as an action.

Without an identity seam, and when the mapping writes no `id`, a resource
takes the deterministic id the FHIRconnect engine chapter recommends: a hash
of the composition uid and the entry path. FerroBRIDGE hashes the
composition's `object_id`, the part of its `OBJECT_VERSION_ID` that stays the
same across versions, with the path that names the occurrence: the template
path, with a later occurrence named by its place in its container, as in
`/content[2]`. The hash is SHA-256, written as 52 lowercase base32
characters. A new version of the composition keeps every id, and the FHIR
facade gives the same occurrence the same id.

A flat composition has a largest size: 250,000 nodes and a key of 128 segments. A node is one
occurrence of one segment, and an index leaves an empty place for each occurrence before it that
the document does not give, which counts as well. A larger one is refused with `400` and the issue
code `too-costly`. No specification sets a limit, so this is FerroBRIDGE's own design.

## `POST /fhir/$toopenehr`

The body is a FHIR `Bundle`, or a `Parameters` carrying it under `bundle`. The
answer is a `Parameters` with the composition as a JSON string and an optional
`outcome`. `format` selects the serialization: `canonical` by default, or
`flat`.

FerroBRIDGE picks the mapping by the profiles the Bundle's resources claim in
`meta.profile`, narrowed by `templateId` when you supply one. A Bundle that
references more than one subject, or that carries more than one resource of the
mapped type, is refused: one Bundle maps to one composition.

An author the Bundle itself holds, by a `urn:uuid` or a `#id`, is stored by one
name and one identifier: the official name first, a maiden or an old name only
where no other is stated. One warning at `Composition.author` names the further
identifiers, and the `code`, `specialty` and `organization` of a
`PractitionerRole`, which the composition does not hold as facts of the author.

A laboratory document may name several persons as its authors, and a composition has one
composer. The author who also attests the document (`Composition.attester`) is the
composer, or else the first one. Each other person takes part in the context of the
composition with the function `author`, and a warning at their place in
`Composition.author` says so. They all read back as authors.

An entry of a discharge report that says there is none ("No known problems", as the
IPS guide asks for) has no place in the record yet. The composition holds the rest.
The `outcome` names the entry left out, and a canonical composition names it in its
`FEEDER_AUDIT` beside the original Bundle. Nothing in the record then says that the
patient has none. A patient summary is not taken in at all, whatever it holds.

For a Bundle of the type `document`, the `outcome` names everything the composition
does not carry, and the composition names it in its `FEEDER_AUDIT` and in its comment
([what is not in the record](../evaluate/receiving-documents.md#what-is-not-in-the-record)).
For any other Bundle it names the losses of the run alone.

### From a document to the record

This operation stores nothing, and `POST /fhir` refuses a document
([#3095](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3095)). You commit the composition
it answers:

1. Upload the template of the mapping to the CDR once, before the first document. A CDR refuses
   a composition of a template it does not hold.
2. Find the patient of the document in your own index, and the `ehr_id` of that patient. The
   operation does not compare the patient of the document with that EHR, so you do.
3. Send the document to `$toopenehr` and read the `outcome`.
4. Commit the `composition` with `POST {cdr}/ehr/{ehr_id}/composition`.

Nothing here remembers what it was sent, so the same document sent twice and committed twice is in
the record twice. Keep `Bundle.identifier` beside the version id the CDR answers. A new edition
of a document has a new `Bundle.identifier` and names the earlier one in `Composition.relatesTo`.
With the code `replaces`, commit it with `PUT` over the version of the earlier one. With any other
code, such as `appends`, the earlier one still counts: commit the new one as a composition of its own.

With `format=flat` the composition holds no original document, so keep the document yourself.

## Query parameters

`templateId`, `format` and `ehr_id` may travel in the query instead of the
body. The two forms are equivalent, and the body wins when both carry the same
field.

```http
POST /fhir/$tofhir?templateId=KDS_Fall_einfach&ehr_id=53d89df2-5501-4455-9a65-565a5d1ddb7c
```

A structured value, a full `Reference` such as `who` or `onBehalfOf`, belongs
in the body.

## The direct form

When you have a composition and want a Bundle back, the wrapper buys you
nothing. The chapter therefore allows an un-enveloped form, and marks it as a
deliberate deviation from the FHIR operations framework that stays outside the
FHIRconnect FHIR implementation guide:

```http
POST /fhir/tofhir
Content-Type: application/openehr+json

{ "_type": "COMPOSITION", ... }
```

```http
POST /fhir/toopenehr?format=flat
Content-Type: application/fhir+json

<a FHIR Bundle>
```

`POST /fhir/tofhir` answers the Bundle itself and `POST /fhir/toopenehr`
answers the composition itself, with `Content-Type:
application/openehr+json`. The media type is the one the chapter defines for
openEHR canonical JSON, with the suffix ordering of RFC 6839 §4.

The direct form has no `outcome`. When something is not stored, a canonical
composition names it itself. `format=flat` has no place for that and answers `422`, with
everything it would lose. That is so for every document, since a composition never holds its title,
its date and its status: ask for `format=canonical`, or use `$toopenehr`.

## Discovering the operations

With the facade enabled beside this lane, `GET /fhir/metadata` declares both
operations in `CapabilityStatement.rest.operation`, as `tofhir` and
`toopenehr` with the canonical `OperationDefinition` URL of each. When the lane
is off, the statement leaves them out. The direct forms are never declared:
the request body is no FHIR resource and the response is no `Parameters`, so
they fall outside the FHIR operations framework the statement describes, and
the chapter keeps them out of the FHIRconnect implementation guide.

## What a failure looks like

FerroBRIDGE is strict, which the chapter leaves open. A mapping that cannot be
performed answers an `OperationOutcome` and no Bundle and no composition, so
you can never mistake a partial result for a complete one. A run that succeeded
but lost something reports each loss as an issue beside the result:
`information` for a composition field the engine filled, `warning` for content
that did not reach the output.

A resource the composition would hold under another meaning is refused whole with
`422` and the issue code `not-supported`, which names the element and never its value: a
medicine that is not to be given, a refuted diagnosis, an illness that is over, or an
observation, an alert or a device statement entered in error, where the mapping has no place
for the element that says so. A status in words, or in a code of another system, counts as one of those
unless a code of FHIR beside it says that the entry stands. A laboratory result with the status `unknown`
is one too, and refuses the whole report.

The same holds for these, where the mapping has no place for the status:

- a report that is `cancelled` or `entered-in-error`;
- a visit that is `planned`, `cancelled` or `entered-in-error`;
- a plan with any status but `active` or `unknown`, or whose `intent` is not `plan` or `order`;
- a specimen that is `entered-in-error`, while the status of any other specimen is stored;
- a document that is `entered-in-error`;
- any of these resources with a modifier extension.

An order of a medicine (`MedicationRequest`) without a name refuses the document as well. The name is
`medicationCodeableConcept`, or the first of these that the order has:

1. the words of `Medication.code`;
2. the product name of the `Medication`, the extension `ihe-ext-medication-productname`;
3. the words of the reference, `medicationReference.display`;
4. the ingredients of the `Medication` with their strengths, and its form.

A code without words goes into the record with the name found this way. Where the words of the
reference say something else than the name that is stored, a warning names them, and the comment of
the record shows them. The refusal says that the name is missing and names the place of each such
order, `Bundle.entry[7]`. Send the name; nothing is stored until then. Do not take the order out of
the document to get it through: nothing in the record would then say that a medicine is missing.

A refusal takes nothing back. When you withdraw a resource, an earlier version of it that is in the
record still stands, so take it back there.

A problem, a medicine or an allergen sent in words with no code is stored in those words, and a
warning asks for its code: a program cannot tell "No known medication" from a medicine.

An observation with the status `amended` or `corrected` is a finished result, so it is stored. Where the
mapping has no place for the status, a warning at `Observation.status` says so: replace the earlier result
with it, since one that stays beside it still reads as right.

Every error is an `OperationOutcome` in `application/fhir+json`, with the R4
issue code that fits: `required` for a missing parameter, `structure` for a
parameter the operation does not declare or one given twice, `value` for the
wrong value type, `not-found` for a template or profile nothing answers,
`multiple-matches` when several mappings answer and nothing pins the choice,
`business-rule` for a Bundle with more than one subject, and `processing` for a
mapping that did not run to completion. Behind it stands every loss the
run noted before it was refused, such as a reference that names no entry of the
Bundle, which often says what to correct. A body in any other media type answers
`415`.

## Provenance on every run

Every `$tofhir` Bundle carries one `Provenance` describing the transformation:
`target` references every mapped resource, `recorded` is the run time,
`agent.who` is `context.who` or the configured `Device` reference,
`agent.onBehalfOf` is `context.onBehalfOf`, and one `entity` with
`role = derivation` names the composition the run read, by its `uid` when it
carried one.

## Resolving the patient

An openEHR composition identifies the patient through the EHR it belongs to, so
mapping to FHIR means resolving an EHR identifier to a patient. That belongs to
whatever owns patient identity in a deployment. `context.patient` is the
caller's fallback: FerroBRIDGE never requires it, and when you supply it, it
takes precedence over the subject a mapping resolved on its own. Correctness
then rests with you, because a wrong reference attaches clinical data to the
wrong patient and nothing downstream catches it.
