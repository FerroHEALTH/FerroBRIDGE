<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The patient numbers FerroBRIDGE keeps

**Audience:** those who decide what personal data a system may hold, and those
who run it.

FerroBRIDGE keeps under which patient number each composition came in. This
page says what it keeps, why it needs it, and when it is gone. No specification
governs this: it is FerroBRIDGE's own design.

## Why

Two persons can be merged in the patient index by mistake. While the merge
stands, results sent under either number go into one record, and that is right.
When the merge is undone, some of them belong to the other person. Somebody has
to find out which, and only the number each one was sent under can tell.
[After an undone merge](undone-merge.md) says how.

The CDR cannot answer that: a composition names no patient number, on purpose.
The patient index cannot either: it knows no compositions. So the bridge keeps
the one fact that links the two.

## What

For each composition the bridge commits for a patient, over HL7 v2 or FHIR:

- the number the patient index was asked with, and the authority that issued it;
- which composition came in under it, and in which EHR.

It keeps no name, no birth date and no clinical content. A subject that is named
by its pseudonym was never asked of the index, so there is no number to keep.

**Is a digest not enough?** No. When a merge is undone, and again when a person
decides about a result, the bridge has to ask the index whose number it is now.
A digest cannot be asked.

## How it is protected

- Each number stands once, sealed with AES-256-GCM under a key of its own
  ([`[state.numbers]`](configuration.md#statenumbers)). It is found again by a
  keyed digest.
- It is in the state store alone: never in the CDR, a log line, an error or an
  answer of the operator API.
- The keys are apart from every other key of the bridge, so you can keep and
  rotate them on their own.

## When it is gone

| What happens | What goes |
|---|---|
| A composition is withdrawn through the bridge | its numbers |
| A composition is moved to the record of another person | nothing: its numbers go along with it |
| The CDR erases a composition or a whole EHR, and the bridge follows the [change feed](../integrate/change-feed.md) | the numbers of what was erased, and [everything else that is kept of it](#an-erased-patient) |
| The patient index deletes a patient, and the bridge receives its feed ([`[identity_source.cache]`](configuration.md#identity_sourcecache)) | that patient's numbers, what is known of their death and the patient events that were applied, once the index confirms that it knows nobody by the number |

A number that no composition refers to any more is deleted with the last one.

## An erased patient

Erase in this order: the record in the CDR, then the patient in the patient index. The
bridge hears of the first over the [change feed](../integrate/change-feed.md) and of the
second over the feed of the index
([`[identity_source.cache]`](configuration.md#identity_sourcecache)). It then removes
from its state store:

| When this is erased | What goes |
|---|---|
| A composition | the ids and identifiers of its resources, where each came from, its patient numbers, what HL7 v2 messages told of it (its visit, letter, results, vaccinations and allergies), and its entries in the failures queue |
| An EHR | all of this for each composition in it, whose EHR it is, the claims of messages for it, and of a number that no other EHR has: the death and the patient events the index has taken |
| A patient, in the index | the numbers, the death and the patient events the index has taken |

- A repeat changes nothing. An id the bridge does not know is no error.
- A number that also came in for another EHR, or for a composition a person still has to
  place, may be another patient's. What is known of that death stays.
- A patient event the index has not taken yet stays until it has.
- A message that is sent again after the erasure is new to the bridge and is stored again
  when the CDR and the patient index take it. Stop the sender first.
- The audit records stay, as the law asks of them. So do the parked events of the change
  feed, which name records by id.

A deployment without the change feed does not hear of an erasure in the CDR, and what
this page lists for a composition and an EHR then stays. Follow the feed with at least one
consumer when you store patient data.

## Compositions from before

A composition stored before this was kept has no number. The bridge then says
that the number was not kept. It never guesses one.
