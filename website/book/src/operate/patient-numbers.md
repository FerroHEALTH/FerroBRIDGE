<!-- SPDX-FileCopyrightText: Cadasto B.V. -->

An HL7 v2 message that [waits for its patient](hl7v2-face.md#a-message-that-waits-for-its-patient)
holds a name, a birth date and clinical content as well, sealed. It is found by the same digest
of the number: the erasure of an EHR that holds something under the number, and the deletion of the
patient in the index, delete it too. Without either it is gone once its time is over, seven
days unless set, or when you dismiss its entry in the failures queue.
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
| The CDR erases a composition or a whole EHR, and the bridge follows the [change feed](../integrate/change-feed.md) | the numbers of what was erased |
| The patient index deletes a patient, and the bridge receives its feed ([`[identity_source.cache]`](configuration.md#identity_sourcecache)) | that patient's numbers, once the index confirms that it knows nobody by them |

A number that no composition refers to any more is deleted with the last one.

A deployment without the change feed does not hear of an erasure in the CDR.
Removing what the bridge keeps of that patient is then a step of your own, until
[#3139](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3139) is done.

## Compositions from before

A composition stored before this was kept has no number. The bridge then says
that the number was not kept. It never guesses one.
