<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# After an undone merge

**Audience:** those who look after the patient records, and those who run
FerroBRIDGE.

Two patients can be merged in the patient index by mistake. Until somebody
undoes it, results sent under either number go into one record. This page says
how FerroBRIDGE finds what then stands with the wrong person, and how you bring
it to the right one. No specification governs this: it is FerroBRIDGE's own
design.

**Nothing is moved by itself.** A person decides about each composition, and no
setting changes that.

<!-- toc -->

## What FerroBRIDGE finds

It knows [under which number each composition came in](patient-numbers.md), and
asks the patient index who that number is now. A composition is listed only when
the index names two persons at that moment: the one the record is of, and
another one the composition belongs to. It asks for the first by the numbers it
knows and, when none of them says it, by the pseudonym the record is kept under. A
merge that still stands therefore puts nothing on the list.

It looks:

- when the patient index sends a message about a patient, if you follow its feed
  ([`[identity_source.cache]`](configuration.md#identity_sourcecache));
- every hour, and when it starts, so a message it missed does no harm and a
  deployment without the feed is served too;
- when you ask for it
  ([`POST /operator/failures/patient-records/check`](operator-api.md#post-operatorfailurespatient-recordscheck)).

## What you see

The compositions stand in the failures queue of the operator console, in the lane
**Patient record**, by their id. The queue shows no name and no patient number.

| Reason code | What it is | What you can do |
|---|---|---|
| `another-persons-record` | The composition belongs to the other person | Move it, or leave it here |
| `number-of-another-patient-now` | The patient number it came in under is another patient's now, and the bridge does not know that the two were one when it was stored ([a number that was given to the next patient](#a-number-that-was-given-to-the-next-patient)) | Look whose it is. It is never moved |
| `mixed` | Its versions came in under the numbers of both | Correct both records by hand, and dismiss the entry after it: until then a message that waits for it is answered `AR` |
| `number-not-kept` | Other compositions in the same record have no number: they are from before FerroBRIDGE kept it, or somebody else wrote them in the CDR. The entry counts them, and its history names the newest 20 | Look at them by hand |

*Leave it here*, or *Close this entry*, dismisses the entry and changes nothing in the CDR. It comes back
only when the patient index names yet another person. A move that stopped half way is
ended with *Move to the right record*: the entry is not dismissed while the composition is on its way.

### A number that was given to the next patient

A patient number can go to another patient without any merge. What came in under it before is the first
patient's, and stays in their record. For the patient index the two cases look the same: the number names
somebody else now. So FerroBRIDGE keeps with each composition which patients were one in the index when it
was stored. It offers a move only when the patient the number names now was one of them.

It does not know it for what a release before 0.0.52 stored, nor when the patient index told of no merge at
that time. Then the entry says `number-of-another-patient-now`. Compare the name and the birth date in the
document or at its sender with the record:

- It is the first patient's: choose *Close this entry*. Later changes to it are taken again under the number that
  patient has now.
- It is somebody else's, since a merge was undone: [correct both records by hand](#correct-both-records-by-hand), then
  choose *Close this entry*.

An HL7 v2 message that changes such a visit or report is answered `AE`, and has an entry of its own in the lane
**HL7 v2**. Nothing of it is stored and FerroBRIDGE keeps no copy. Settle the composition first, have the sender send
the message again, and close the entry of the message only after that. When the composition is not listed, start
[the check](operator-api.md#post-operatorfailurespatient-recordscheck). It does not look at a record in which nothing else
points to a second patient. The correction by hand is the only way then.

### Correct both records by hand

FerroBRIDGE has no *Move* for these, and FerroEHR refuses to move what FerroBRIDGE brought in. In the CDR:

1. Enter the content in the record of the patient it belongs to, with a word on where it came from.
2. Delete the composition in the wrong record, and give the reason. Its earlier versions stay readable in its history.
3. Close the entry in the failures queue, and write there what you did.
4. Make every later correction of it by hand too: FerroBRIDGE knows only the composition you deleted, and refuses a
   message that corrects it.

## What a move does

1. FerroBRIDGE asks the patient index again. If it no longer names another
   person, nothing is moved.
2. It commits the latest version in the record of the person it belongs to. If
   that person has no record yet, `[facade] ehr_policy` says whether one is made.
3. It deletes the composition in the other record. In openEHR that is a logical
   deletion, meant for "the situation where information about a different patient
   has been incorrectly committed to a record, and has to be removed" (RM Common
   IM, Logical Deletion): the earlier versions stay readable in its history.

The audit of both versions holds your reason and names the other version, so the
CDR's own access log and history show the move. A FHIR resource keeps its id. A
resource that a mapping creates beside it, such as one of a split, gets a new
one.

**If it stops halfway,** because the CDR refuses or does not answer, the
composition stands in both records and never in none. The history of the entry
says where it stopped. Move it again: FerroBRIDGE asks the patient index once more, and goes on from
there. When the index names the first patient again, it deletes the copy it made and leaves the composition where
it was. A copy that somebody changed meanwhile is left as it is: compare the two, delete the one in the wrong
record in the CDR, and move it again.

When FerroBRIDGE does not know whose the composition is, it deletes nothing, and the history of the entry names the
composition in both records. That is so for every move that a release before 0.0.52 left half way after an undone merge.

1. Look whose the composition is.
2. Delete the one in the wrong record in the CDR.
3. Choose *Move to the right record* again. The move ends, and later corrections go to the one that stands. When that is
   the first one, the entry then asks once more whose it is: close it.

A link from another composition to the one that was moved still names the old one.

A visit goes on in the record it was moved to: its next transfer, its discharge and its cancel are
taken there.

A result that was corrected in the record of the merged patient while the merge
stood is theirs, and stays there. When the correction came under the other number it
is listed as `mixed`: look whether it belongs to that patient, and dismiss the entry
if it does.

## A correction that arrives before you decide

FerroBRIDGE takes no change to a composition you still have to decide about: it
would go into the record of the other person. An HL7 v2 message is answered `AR`,
so its sender keeps it and sends it again, and a FHIR write `409`. Both say that a
person has to decide first.

An HL7 v2 result, letter, vaccination, visit or allergy waits already before the check has listed the
composition, which it does within the hour: FerroBRIDGE holds the number it came in under, and sees that this
number names the other person now. That holds under the number of either patient. A FHIR write waits from the moment it is listed.

One change does not wait. When the entry is `mixed` and an HL7 v2 message comes under the
number of the patient whose record it is in, the change belongs there and is made. One under
the other number waits. So does a message that would take the whole composition away: what
came in under the other number would go with it.

After a merge that stands, a new report can stand in the older record of the patient, beside
the ones before it. A query on one `ehr_id` alone can miss it: ask for both records.

## A list of vaccinations

A registry sends the whole list of a patient with every new vaccination. A vaccination of
that patient that still stands in the record of the other person is not stored again. The
answer is `AA` with a warning at its RXA that names this lane, and the rest of the list is
stored. Once you moved it, the list passes without the warning. When you chose *Leave it
here*, the next list stores it in the record of the patient.

A vaccination that differs from the one in the other record, by another lot for one, or
another vaccine under the same order number, is not stored either, since nobody can say yet
what it corrects. The sender gets a warning that says so at its ORC-3, or at its RXA-5
without a number, and the failures queue lists it in the lane **HL7 v2** as
`vaccination-awaits-move`, with the composition to move. A message that brings nothing but
such vaccinations is answered `AR`, so its sender keeps it. Move the composition first. When
the message comes again it is a
[corrected vaccination](hl7v2-face.md#a-vaccination-that-was-corrected) of this patient. To
dismiss the entry does not end the warning.

One that only may be the same, such as another lot under another number, is stored with a
warning.

The other way round, the patient whose record holds that vaccination can have had the same one. A
vaccination of theirs that says the same, or looks like a correction of it, is not stored while
nobody decided. The rest of the list is stored, the sender gets a warning, and the failures queue
lists it in the lane **HL7 v2** as `vaccination-awaits-decision`. A message that brings nothing else
is answered `AR`. Decide about the composition first. The vaccination is stored when the message
comes again, and that closes the entry.

## A letter

A letter (MDM) under the number (TXA-12) of one that waits for a decision is answered `AR`, whichever
of the two patients it comes for, under any number of theirs, and whether the check listed that one
or not. A new version changes nothing, and nothing is stored beside it. A letter of a third patient
under the same number has nothing to wait for and is stored.

Decide soon: a sender that keeps its order holds every later letter of all patients behind the one
that waits. For up to an hour the composition may not be in the queue yet. So:

1. Start [the check](operator-api.md#post-operatorfailurespatient-recordscheck), which lists it at once.
2. Move the letter, or leave it here.
3. Have the sender send the letter that waits again. FerroBRIDGE does not tell the sender that you
   decided.

Then each patient has their own letter, and a new version goes to the right one.

## An allergy

While a person has to decide about a composition with an allergy, a list (`AL1`) or a change
(`IAM`) of either patient that means it changes nothing and stores no second one. The rest of the
message is stored, the sender is told, and the failures queue lists it in the lane **HL7 v2** as
`allergy-awaits-decision`. Once you moved it, the next list of each patient finds or stores their
own allergy and closes the entry.

## What FerroBRIDGE cannot see

- **Undecided.** When nothing ever came in under the first person's own number, no
  message of the index names that person, and the index answers no question by
  pseudonym, nothing proves that there are two persons.
  Such a composition is counted as `undecided` and never listed. You can prove it:
  look the first person up in the patient index, and give their number to the check.
  FerroBRIDGE asks the index who that is, and lists what stands wrong. The number is
  used for the question and not kept.

  ```sh
  curl -fsS -X POST https://bridge.example.org/operator/failures/patient-records/check \
    -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
    --data '{"numbers": [{"system": "https://example.org/fhir/sid/patient", "value": "12345"}]}'
  ```

  When the index does not know that person by any number, FerroBRIDGE cannot decide
  it. Compare the record by hand.
- Compositions that others wrote straight into the CDR are named, and never moved.

## Together with FerroEHR

What this section says of FerroEHR needs its `[pix]`, by which it follows the merges
of the patient index.

From 6.0.0-rc17 on, FerroEHR keeps a list of its own after an undone merge, of every
document written to either record while the merge stood. Decide each document in one
place:

- **What FerroBRIDGE brought in, you decide here.** It knows the number, and a later
  correction has to find the composition again. FerroEHR refuses to move it and says so.
- **What a person or another system wrote in the CDR, you decide in FerroEHR.**

Neither moves a composition twice. When an administrator moved one of FerroBRIDGE's
in FerroEHR all the same, use *Move to the right record* here too, where the entry has that button: FerroBRIDGE finds
where it went, makes no second copy, and from then on corrects it there.
