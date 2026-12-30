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
- What this page is about is in the state store alone: never in the CDR, a log line, an
  error or an answer of the operator API.
- Two other places hold a patient number that is not sealed. The inbound intake holds the
  number of each patient event it hands to the index. An audit record of `[audit]` names
  the patient by number or by pseudonym, since it has to say whose data was touched
  ([what stays](#what-stays)).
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

Before you erase an EHR, empty the **Patient record** lane of the failures queue for it,
and finish the moves out of it and into it. A composition listed there may be another
patient's ([After an undone merge](undone-merge.md)). The CDR erases it with the EHR, and
nothing brings it back. End a move that stopped half way with **Move**, never with **Leave
it here**.

When the source of the patient deletes them too, let it do so first, and wait until the failures queue lists the removal
([`patient-removed-at-source`](../integrate/inbound.md)) without saying that the source still has the patient. Any other message about the patient that is read while the source
still has them, such as a change of address, registers them again with a new EHR.

Then erase in this order:

1. The record in the CDR. The bridge hears of it over the
   [change feed](../integrate/change-feed.md), or you
   [tell it yourself](#without-the-change-feed).
2. The patient in the patient index. The bridge hears of it over the feed of the index
   ([`[identity_source.cache]`](configuration.md#identity_sourcecache)), or you tell it
   yourself with the patient's number.

It then removes from its state store:

| When this is erased | What goes |
|---|---|
| A composition | the ids and identifiers of its resources, where each came from, its patient numbers, what HL7 v2 messages told of it (its visit, letter, results, vaccinations and allergies), and its entries in the failures queue |
| An EHR | all of this for each composition in it, whose EHR it is, the claims of messages for it, and the App State, the launch Tasks and the health links kept for its patient under `Patient/<pseudonym>` |
| A `Patient` party, in the CDR | whose party it is, and the App State, the launch Tasks and the health links kept under `Patient/<party id>` |
| A patient, in the index | the numbers, the death and the patient events the index has taken |

- A repeat changes nothing. An id the bridge does not know is no error.
- An erased EHR leaves what is known of a death. The patient may have a second EHR, and a
  number may be another patient's by now. It goes when the index has deleted the patient.
  Until then an update that leaves the death out does not make the patient alive again.
- The old EHR of a merged patient takes along the App State, the launch Tasks and the health
  links that were made under the old address, also when the person lives on under the other
  one. The bridge cannot tell such an erasure from one the person asked for. Tell the person
  to share the links again.
- A health link that ends this way answers its receivers no more. With `[audit]` on, its end
  is recorded like every other one, with `erased` as the reason.
- A message that is sent again after the erasure is new to the bridge and is stored again
  when the CDR and the patient index take it. Stop the sender first.
- When a row cannot be read, because a newer release wrote it or its key is no longer in the
  configuration, only the health links end and nothing else of that erasure is removed. The change feed parks it, the failures
  queue lists it, and the feed goes on. Repair the cause and choose **Retry**.

### Without the change feed

The bridge hears of an erasure over the change feed when `[change_feed] source` is
`ferroehr`, at least one consumer follows it, and the reader has its grant in the CDR
([the change feed](../integrate/change-feed.md)). The `aql` source brings no erasure: an
erased record is not in the answer of a query. FerroEHR writes no event at all while no
reader is granted.

For every other case there is a command. Use it without the feed, after you
[restored a backup](#after-a-restore), and for what was erased before 0.0.47:

```sh
ferrobridge forget ehr <ehr_id> --operator "j.jansen" --reason "request 2026-114"
ferrobridge forget composition <uid> --operator "j.jansen" --reason "request 2026-114"
ferrobridge forget patient --system urn:oid:2.999.1 --number-file number.txt \
  --operator "j.jansen" --reason "request 2026-114"
```

- It takes one EHR, one composition or one patient number, and no list. The number comes
  from a file, or with `-` from standard input, since a command line is seen by every user
  of the machine.
- It asks first. The CDR has to answer that it does not hold the EHR or the composition,
  and the patient index that it knows nobody by the number. It erases nothing there. While
  one of them still holds it, or does not answer, the command stops.
- It prints the address of the CDR and the id before it asks. Compare both.
- A wrong CDR or a wrong path knows no EHR at all. So the CDR also has to hold one other EHR
  that the bridge keeps. When it holds none of those the command asks for, or the bridge keeps
  no other, the command stops. Check the address, then name an EHR that you know the CDR holds
  with `--control-ehr <ehr_id>`.
- White space and a byte order mark around the number are left out. An empty file, or one with
  more than one line, is refused.
- The CDR answers the same for a record that the bridge's client may not read. Make sure
  that the record was erased.
- It stops while a composition of it waits in the **Patient record** lane or is being moved,
  and names it. For `move of <uid>`, choose **Move** on its entry again: that ends the move,
  also when the CDR no longer holds one of the two EHRs. Up to 0.0.46 such an entry could be
  dismissed. The command then stops for both EHRs and no button ends the move: report it.
- It says what it removes. It removes it when you add `--confirm`.
- It keeps who asked, when and why in the record of the operators' actions. Name no
  patient in the reason. When this cannot be kept, nothing is removed.
- Its answer is the same for an id the bridge never knew, and a repeat changes nothing.
- It runs beside the server, with the same configuration, and every replica forgets.

### After a restore

A backup of the state store holds everybody who was erased since it was made, and the
change feed names no erasure a second time. Run `ferrobridge forget` again for each. The
record of the operators' actions in the backup ends where the backup does, so keep your own
list of what was erased, by `ehr_id`.

### What stays

| Where | What | How long |
|---|---|---|
| The audit records in `audit_outbox` | the patient number, not sealed, for a patient event of the inbound intake, and the pseudonym for a stored HL7 v2 message and a new EHR | until the audit repository took it |
| `audit_quarantine` | the same, of a record the audit repository refused | until you remove it |
| The audit repository | the same | as long as you keep its records |
| The inbound intake | the patient number, not sealed, and the sealed message, of an event the index has not taken yet | until the index takes it. A parked event stays, and its message goes after `[inbound] parked_body_retention` |
| The parked events of the change feed | the `ehr_id` and the uids of compositions | they stay, also once settled |
| The failures queue | a refused message by its MSH-10, a refused resource by its sender's id, and what the OMOP load refused of an erased EHR | they stay |
| The record of the operators' actions | the `ehr_id` or the uid of what was forgotten | it stays |
| The OMOP database | the rows of the patient, as [`[etl] deletions`](../integrate/omop-etl.md) says | with the incremental load, until the erasure arrives. Without it they stay: `etl run` keeps the rows of what the CDR answers `404` for. The number that stands for the EHR there always stays |
| App State and links of a `Patient` party | when the bridge does not follow the change feed | App State stays, and a link until it expires |

An audit record is kept whole: it says who saw or stored what, and one that is changed
proves nothing. The bridge removes and alters none. To limit how long the number is in it,
set a retention in the audit repository, and look at `audit_quarantine` after each refusal.

## Compositions from before

A composition stored before this was kept has no number. The bridge then says
that the number was not kept. It never guesses one.
