<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Prescriptions and dispensations from openEHR

The `openehr` feature maps an openEHR medication order to an electronic
prescription and a medication action to an electronic dispensation, in the
HL7 Europe Medication Prescription and Dispense (MPD) 1.0.0 form, and maps
a received dispensation back into openEHR. Regulation (EU) 2025/327 names
both as priority categories in Art 14(1)(b) and (c).

## The mapping

The mapping is FerroBRIDGE's MPD project of FHIRconnect 1.0.0 files. The
crate authors none of it and runs it as its input. The project has two
contexts over FerroBRIDGE's medication template. That template is written
in ADL 2 over published CKM archetypes, because the CKM publishes no
prescription or dispense template.

| Context | openEHR | MPD profile |
|---|---|---|
| `ferrobridge_eu_mpd_request.context` | `INSTRUCTION.medication_order.v3` | `MedicationRequest-eu-mpd`, with a `Medication-eu-mpd` and a `Dosage-eu-mpd` |
| `ferrobridge_eu_mpd_dispense.context` | `ACTION.medication.v1` at the careflow step "Prescription dispensed" | `MedicationDispense-eu-mpd`, with a `Medication-eu-mpd` |

The order's authorisation and dispense amount slots hold two CKM clusters,
and the request takes these elements from them:

| CKM element | MPD element |
|---|---|
| `CLUSTER.medication_authorisation.v0` "Maximum number of refills" | `dispenseRequest.numberOfRepeatsAllowed` |
| `CLUSTER.medication_authorisation.v0` "Minimum interval between refills" | `dispenseRequest.dispenseInterval` |
| `CLUSTER.medication_authorisation.v0` "Number of refills remaining" | the remaining-dispensations extension on `dispenseRequest` |
| `CLUSTER.medication_supply_amount.v0` "Amount", in "Dispense amount" | `dispenseRequest.quantity`, the amount for one fill |
| `CLUSTER.medication_supply_amount.v0` "Duration of supply" | `dispenseRequest.expectedSupplyDuration` |

An order names itself in "Order identifier" (`at0004`). For an order of one medicine that is
`MedicationRequest.identifier`. The medicines of an order that has several share it, so there it is
`groupIdentifier`, and an order without one gives the composition's. A `groupIdentifier` that comes in is
stored as "Order identifier" with the type `PGN` (Placer Group Number, HL7 v2-0203), and goes out as
`groupIdentifier` again, without that type: the element says the same by its name. One that the sender gave
another type is not stored, and the answer says so. An order of several with two numbers gives the last one,
since `groupIdentifier` holds one, and the answer names the loss.

A prescription you read and send back unchanged leaves the order as it is. The identifier that only
names the composition or the order in the record (`urn:uuid:` of its `uid`) is not stored as a number.

Whether another medicine may be dispensed goes both ways too. FHIR reads
silence as permission ("If nothing is specified substitution may be done"), so
a prescription that forbids it says so:

| openEHR | FHIR |
|---|---|
| `INSTRUCTION.medication_order.v3` "Substitution direction" (`at0132`), permitted or not | `MedicationRequest.substitution.allowedBoolean` |
| the same, "Non-substitution reason" (`at0154`); a reason with no direction forbids it too | `MedicationRequest.substitution.reason` |
| `ACTION.medication.v1` "Substitution" (`at0132`), performed or not | `MedicationDispense.substitution.wasSubstituted` |
| the same, "Substitution reason" (`at0133`) | `MedicationDispense.substitution.reason` |

A coded `allowed[x]`, which limits the substitution to a kind, has no place in
the archetype. A FHIR write of one is refused, as for a status that would be
lost.

The CKM "Dispense amount" is the amount of the ordered item to be
dispensed. That matches the R4 `dispenseRequest.quantity`, the amount for
one fill. It does not match the MPD `prescribedQuantity` extension, which
is the overall amount whatever the number of repeats. So the prescription
record of the `medication` module, which keeps only the Xt-EHR elements,
carries no per-fill amount.

Each `Dosage` keeps how the medicine is to be taken: how often and when, when
needed and what for, how long, the dose and the rate. A rhythm that one side
has no field for goes whole into words, in `timing.code.text` or in the timing
description of the record, because R4 lets a reader use the words or the
structure alone.

The order holds the route and the maximum dose for all its dosages:

- A prescription whose dosages have different routes, or a route on one of them
  only, is refused. Send one prescription per route.
- A maximum dose (`maxDosePerPeriod`) that every dosage states alike is stored on
  the order and goes out again as `maxDosePerPeriod`.
- A maximum on some of the dosages only, or a different one on each, is stored in
  the text of the dosage it belongs to, as "at most 30 mg per 1 d", and comes back
  there. The usual case is a fixed dose with an extra one when needed.
- An order with several routes or maximum doses goes out with none of them
  picked. The text of the dosage names them all.

`Dosage.sequence` says which instructions follow each other in time. A record may
hold two numbers. One orders the directions in time
(`CLUSTER.therapeutic_direction.v1` `at0057`), the other the dosages of one
direction within the day (`CLUSTER.dosage.v2` `at0164`), such as 1 tablet in the
morning and 2 at 14:00.

- A `sequence` you send is stored as the number of the direction, one direction to
  a dosage. A numbered direction gives its number to `sequence` on each of its
  dosages.
- FerroBRIDGE up to v0.0.44 stored a `sequence` as the number of the dosage. Such an
  order still goes out with the same numbers, unless every number in it is 1: that
  is how any application numbers a lone dosage, so it does not say that the
  dosages are taken together.
- Any other number of a dosage goes into its text, as "dosage 2 within the day" or
  "dosage 2 within the day, of direction 1 of the order".
- When the order holds several directions and one of them has no number, the text
  of each dosage says "the order of the directions is not stated". A dosage without
  a numbered direction then has no `sequence`.

Every `MedicationRequest` the mapping serves carries the status `unknown`.
The order keeps its status in the CKM order summary cluster, which the
archetype says is "generally used in non-prescription contexts". No
published crosswalk pairs its order status codes with the R4
`medicationrequest-status` codes the profile binds. A crosswalk written
here could serve a stopped order as an active one, so the mapping writes
the one code that states what is known.

## Mapping out of openEHR

`Mapping::compile_template` compiles the contexts against the operational
template, an OPT 1.4 or an ADL 2 one. `Mapping::to_fhir_with` then maps each
committed composition to a FHIR R4 `collection` Bundle: the request or the
dispense, the product it references, and one `Provenance` covering them.
The mapped request reads as the `Prescription` record and the mapped
dispense as the `Dispense` record, and both conform to the vendored MPD
profiles. `mapping::identified` names every entry of that Bundle by the `fullUrl`
`{base}/{type}/{id}` under the base a system serves its records from, as
R4 asks of every Bundle entry outside a POST. The suite also writes each
named Bundle for HL7's FHIR Validator, which the CI `fhir-validator` job runs over them
against `hl7.fhir.eu.mpd` 1.0.0 and the remaining-dispensations extension
([The profile checks](interoperability-component.md#the-profile-checks)).

## Prescriptions of several medicines

A prescription of several medicines is stored as one order entry with one order (`ACTIVITY`) for each
medicine, as the archetype has it: "Multiple orders can be represented as separate activities within this
single archetype instance". Send its `MedicationRequest` resources in one `collection` Bundle, in one of
the two ways MPD 1.0.0 shows:

- **With a `RequestGroup`** that lists each request, as the examples 100A and 300A. The requests have the
  intent `option`, which R4 gives to a part of a group. They are stored as orders when the group is one:
  its `intent` is `order` or `original-order` and its `status` is `active` or `unknown`.
- **Without one**, as the example 200A. The requests have the intent `order` and the same `groupIdentifier`.

The number of the prescription (`groupIdentifier`) stands on the entry and comes back on each
`MedicationRequest`. It may stand on the group alone. The record has no place for the number of one line, such as `100-1/3`, and none for the
group itself. The answer names each, and the original content of the composition keeps them. How a
prescription becomes a composition is our own design.

The orders stand in the order of the group's actions, whatever the order of the Bundle, so "the first
medicine" is the first one in the record too.

What the group says in words is stored word for word in the comment of the order (`at0167`), after the note of
the request itself, and comes back as `MedicationRequest.note`:

- the `title`, `description` and `textEquivalent` of an action stand with the order of its request;
- the `note` of the group stands with every order of the group. So do the words of an action that names no
  medicine, such as a blood count.

A doctor or a pharmacist often sees one order alone. So the words stand in quotes behind a sentence of
FerroBRIDGE, which names the prescription, the number of this medicine in it, the others in their order and whom
the words are of:

> Prescription 100, medicine 2 of 3, with Thalidomide 50 mg oral capsule and Prednisone 50 mg oral tablet.
> The sender says of this medicine: "Only if the first medicine does not help."

- The `prefix` of an action is named with its medicine, in place of the number: "medicine B, with A: Thalidomide
  50 mg oral capsule". When the group says anything in words, each medicine with a prefix has this sentence.
- The author and the time of a note of the group are named with it: "A note with the prescription by ... of ...
  says of all its medicines". When nothing in the Bundle names the author, the sentence says that too, and the
  answer names `RequestGroup.note[n].authorReference`.
- Words that the request has in its own `note` are not stored twice.

The answer names each of these elements of the group, since a comment is all that holds them. A program shows each
medicine as an order to be carried out. **Send medicines of which the patient is to take one or the other as
separate prescriptions.** This sentence and its place are our own design.

When the group replaces an earlier prescription (`replaces`), the answer says that the earlier one still stands
in the record. Storing the new one does not take it back.

Nothing of the prescription is stored, and the answer names the element or the request, when:

- the group says how its requests depend on each other: a condition, a time, a relation or a choice between
  them. The record would show each as an order to be carried out as it stands. A code, a priority, a
  participant, a document or an extension on the group's actions is refused too, since no order has a place
  for it;
- the group lists a request that the Bundle does not hold;
- a request has the intent `option` and no group lists it. Do not change the intent to `order` to get it
  through: alternatives, or parts of one plan, would then stand as orders of their own;
- one request is refused, for example because it is cancelled;
- the group and a request have different numbers for the prescription;
- the requests differ in the prescriber, the date, the language or the number of the prescription, which
  the composition holds once;
- the requests have neither a group that lists them all nor one `groupIdentifier`. Send each prescription in
  a Bundle of its own.

A refusal changes nothing of what is stored. When a medicine of a stored prescription is cancelled, stopped,
on hold or completed, the record goes on showing it as an order until you replace that version:

1. Take the request out of the Bundle, and its action out of the `RequestGroup`.
2. Map the Bundle with `$toopenehr`.
3. Send the composition to the CDR with `PUT /ehr/{ehr_id}/composition/{versioned_object_uid}`, with the version
   it replaces in `If-Match`.

When no medicine of it stands, delete the composition.

## Receiving a dispensation

MPD 1.0.0 defines no document profile, and its examples carry prescriptions
and dispenses in `collection` Bundles. `ReceivedResources::read` reads one
as strictly as a [received document](receiving-documents.md) is read, and
refuses a Bundle of any other type. `Mapping::resources_to_openehr` maps it
into one composition and keeps the collection as received in the
composition's `FEEDER_AUDIT.original_content`.

The outcome and the composition's feeder audit name each element of the
prescription, the dispense and their medicine that no row stores, such as
`MedicationRequest.priority`. The template has no comment, so the record's
reader does not see those names.

`ReceivedComposition::instructed_by` names the order the dispense carries
out in the `ACTION`'s `instruction_details`. That value is a `LOCATABLE_REF`
to the order's versioned composition, which the caller resolves. The system
that serves the category commits the composition at the member that owns
the prescription.
