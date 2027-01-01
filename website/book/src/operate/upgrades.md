<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Upgrading

**Audience:** operators moving a deployment to a new release.

FerroBRIDGE is on its 0.0 line, where a release may remove a configuration
key, a route or a stored format with no alias ([Version lines and
releases](versions-and-releases.md)). Every release names what it changed in
the [changelog](../changelog.md), under Changed and Removed. No
specification governs upgrading: this page is FerroBRIDGE's own procedure.

## Before you upgrade

1. Read the changelog sections between your release and the new one, and
   note every removed or renamed key.
2. Run the new binary's check against your configuration, with the same
   environment the server gets:

   ```sh
   ferrobridge --config /etc/ferrobridge/config.toml config check
   ```

   It exits 0 when `serve` would start and 78 with every refusal on stderr
   otherwise. An unknown key names the closest known one
   ([Configuring the server](configuration.md#checking-a-configuration-before-a-restart)).
3. Check the mapping set against the new release:

   ```sh
   ferrobridge --config /etc/ferrobridge/config.toml mapping check
   ```

4. Back up the state store database, which the new release may migrate.

## Roll out

`serve` applies the state store migrations the binary carries when it
starts, under a PostgreSQL advisory lock, so replicas that start together
migrate once ([The state store and high
availability](high-availability.md)). Replace the replicas one at a time, unless
[the notes of the release](#release-specific-notes) ask you to stop the old ones first:
each new replica migrates or finds the store migrated, and joins the load
balancer once its readiness answers `200`. When the new release adds a
migration, a replica of the old release that restarts after the store was
migrated refuses to start, because the store holds a migration it does not
know; roll back by restoring the backup, never by restarting old replicas.

With the compose quickstart, download the `compose.yaml` the new release
attaches, or set `FERROBRIDGE_VERSION` to the new version, and run
`docker compose up --wait` again ([The container image](container.md)).

## After you upgrade

- Check readiness on every replica, `GET /health/readiness`, and the
  detail on `GET /operator/readiness` when the operator API is on.
- Run `ferrobridge cdm init` once against each CDM database, before the next ETL
  run. It applies nothing to a CDM schema that holds every table, and brings the
  bridge's own schema to the shape the release needs
  ([What `cdm init` does](configuration.md#what-cdm-init-does)). No `etl run` or
  `etl fhir` starts against a run table of an earlier shape, from the command line
  or from the console, and the refusal names this command.
- Upgrade the operator console to the same release; it reads the bridge's
  operator documents and is released with it.

## Release-specific notes

**Before you upgrade to 0.0.52, decide the open entries of the lane Patient record that have the button *Move to the
right record*.** After the upgrade FerroBRIDGE moves nothing that an earlier release stored, and the entries lose
the button at the first check ([how to find them](#numbers-that-were-given-to-the-next-patient-0052)).

**Before you upgrade to 0.0.52, count the documents that are marked `inactive` in the CDR.** They go out as nothing
after it, and one that was closed at a discharge can hold an allergy the patient still has
([the query, and what to do](#documents-marked-inactive-0052)).

**From 0.0.51 on, an `AE` can mean that a part of the message is stored.** An HL7 v2 message with an
allergy the CDR refuses, or has no template for, was answered `AA` with a warning. So was one whose
change was refused, or that waits for an earlier message. It is `AE` now, so that a person at the
sender learns of it. Before you upgrade:

1. Set your interface engine so that one `AE` does not stop the messages behind it, as 0.0.50 asks:
   it puts the message on its error list, tells somebody and sends the next one.
2. Tell those who read that list that the visit and the other allergies of such a message **are
   stored**. The first `ERR` names the allergy that is not.
3. They ask first whether the allergy still holds. When several messages about it were refused, they
   send them all, the oldest first.
4. They put the cause right and send **the same message** again, with the same MSH-10. It stores the
   missing allergy alone and is answered `AA`
   ([an allergy the CDR does not take](hl7v2-face.md#an-allergy-the-cdr-does-not-take)).

Look through the open `allergy-refused` and `allergy-without-template` entries of the failures queue
after the upgrade: these allergies are in no record, or stand there out of date, and their senders were
told `AA`. The same message sent again now stores them too. So ask the sender first whether each still
holds, since an old message can bring back an allergy that was withdrawn since, and send all the
refused messages about it, the oldest first. Where the patient number names another record now
than it did then, nothing more is stored: the answer is `AE`, and the queue lists the message as
`number-names-another-record`.

0.0.45 was tagged and never published. What these notes say of it comes to you with 0.0.46.

- [Upgrading to the state store](upgrade-state-store.md): the release that
  moved the bridge's own state into PostgreSQL removed every key that named
  a local file.
- [Filling an OMOP database again](#filling-an-omop-database-again-0044): 0.0.44 corrects
  rows that every earlier release wrote wrongly.
- [A key for the patient numbers](#a-key-for-the-patient-numbers-0044): 0.0.44 needs one
  more key before the FHIR facade or the HL7 v2 face starts.
- [Laboratory documents with one event too many](#laboratory-documents-with-one-event-too-many-0044): 0.0.44 no
  longer reads some documents that `$toopenehr` stored.
- [Patients who have died](#patients-who-have-died-0044): after the upgrade to 0.0.44,
  HL7 v2 senders state each death once more.
- [Results, allergies and the CDR timeout](#results-allergies-and-the-cdr-timeout-0045): what
  0.0.45 asks of a site before and after the upgrade.
- [New ids of laboratory results and specimens](#new-ids-of-laboratory-results-and-specimens-0045):
  0.0.45 makes their ids of what identifies them and no longer of their place, so an id from
  before answers `404`.
- [The patient definition](#the-patient-definition-0045): 0.0.45 writes patients under the
  definition FerroEHR uses.
- [Stop every old replica](#stop-every-old-replica-0046): 0.0.46 is not rolled out one replica at a time.
- [Your own ADL 1.4 files](#your-own-adl-14-files-0046): 0.0.46 does not start the operations with
  a file that does not convert to ADL 2.
- [`If-None-Exist` on a person](#if-none-exist-on-a-person-0046): 0.0.46 looks at the header, or
  refuses it.
- [Questions about a number that closed by themselves](#questions-about-a-number-that-closed-by-themselves-0052): look
  through them, since a message of one twin could close the question about the other.
- [Documents marked inactive](#documents-marked-inactive-0052): count them **before** the upgrade, and take back by hand what the
  outgoing feed sent of them.
- [Allergies that are missing in a record](#allergies-that-are-missing-in-a-record-0052): entries of the failures queue that
  0.0.52 does not close by itself.
- [Numbers that were given to the next patient](#numbers-that-were-given-to-the-next-patient-0052): decide
  the open entries about undone merges **before** the upgrade, and look through what was moved since 0.0.44.
- [Merges that wait across the upgrade](#merges-that-wait-across-the-upgrade-0052): look whose the number is before a retry.
- [From 0.0.50](#from-0050-0051): entries to retry once after the upgrade and from 1 January, and who answers in FerroPIX
  0.0.79 and here.
- [Stop every older replica](#stop-every-older-replica-0050): 0.0.50 is not rolled out one replica at a time. Begin
  here.
- [Numbers of another person](#numbers-of-another-person-0050): 0.0.50 asks the patient index who has a number, and
  **stores nothing without the right to ask**. Give it that right before the upgrade.
- [Patients removed at the source](#patients-removed-at-the-source-0050): up to 0.0.49 they lost their name, birth
  date, sex, other numbers such as the BSN, and date of death in the identity source. Look at those who died first.
- [Records of 0.0.43 and earlier](#records-of-0043-and-earlier-0050): 0.0.50 updates the visits among them,
  and says where their class stands.
- [Letters that were cancelled](#letters-that-were-cancelled-0050): 0.0.50 deletes a letter its sender cancels. Those
  an earlier release kept have to be found and cancelled again.
- [Values in the log of the OMOP database](#values-in-the-log-of-the-omop-database-0050): one setting of its
  PostgreSQL keeps them out.
- [Records under an earlier template](#records-under-an-earlier-template-0049): 0.0.49 reads them by their
  id again, and needs FerroEHR 6.0.0-rc19 to correct laboratory reports from before 0.0.48.
- [Stop every older replica](#stop-every-older-replica-0049): every step to 0.0.49 in order, and what to look at in
  the record afterwards. Begin here. It needs FerroEHR 6.0.0-rc19, and no new
  template, grant or migration.
- [Templates that forbid a provider](#templates-that-forbid-a-provider-0049): 0.0.49 names who provides the
  results of a report. A CDR with a template of your own that forbids it refuses the report.
- [Stop every older replica](#stop-every-older-replica-0048): every step to 0.0.48 in order, from 0.0.47 and
  from 0.0.46. Begin here. The other sections explain one change each.
- [Results that name no clinician](#results-that-name-no-clinician-0048): 0.0.48 stores them, and an allergy that
  names nobody stands under its sending system. With a CDR that asks for a professional, such as FerroEHR, make a grant before the upgrade.
- [Patient numbers with blanks behind them](#patient-numbers-with-blanks-behind-them-0048): 0.0.48
  leaves the blanks out. With an index that keeps them, act before the upgrade.
- [A new laboratory template](#a-new-laboratory-template-0048): 0.0.48 needs it in the CDR before
  it stores a result from HL7 v2 or gives one over FHIR.
- [Letters sent as text](#letters-sent-as-text-0048): 0.0.44 to 0.0.47 cut some of them, and 0.0.48 refuses them.
- [Allergies in words](#allergies-in-words-0048): 0.0.48 asks for an answer to each allergy whose allergen
  came in words, in the console.
- [More warnings and entries from HL7 v2](#more-warnings-and-entries-from-hl7-v2-0048): 0.0.48 names each
  field the record does not hold, so expect new entries in the failures queue.
- [Admissions under a new visit number](#admissions-under-a-new-visit-number-0048): 0.0.48 takes them,
  and lists the visit that has to be ended.
- [Cultures that are still running](#cultures-that-are-still-running-0048): 0.0.48 refuses some later
  results of a culture that an earlier release stored, until the laboratory sends it again.
- [Stop every older replica](#stop-every-older-replica-0047): every step to 0.0.47 in order, from the days
  before to the days after. Begin here. The other sections explain one change each.
- [An authority with a name and an OID](#an-authority-with-a-name-and-an-oid-0047): 0.0.47 reads the
  OID, so it has to be in your `NamingSystem` before the upgrade, or senders have to wait.
- [Laboratories over HL7 v2](#laboratories-over-hl7-v2-0047): what each laboratory has to answer and to
  know, and the new keys of its source.
- [Messages stored in part](#messages-stored-in-part-0047): from 0.0.47 one laboratory result that
  needs a person no longer holds back the others, and the answer is `AA`.
- [Local test codes](#local-test-codes-0047): from 0.0.47 a test code with the system `L` stands under
  its sender, and a query on `L` no longer finds new results.
- [Specimens of a laboratory](#specimens-of-a-laboratory-0047): what a report without a specimen type
  means, and which types 0.0.47 stores.
- [Visits from HL7 v2](#visits-from-hl7-v2-0047): 0.0.47 takes A06 and A07, and names the sending system
  as the author of a visit without an operator.
- [Erased and merged patients](#erased-and-merged-patients-0047): 0.0.47 forgets what was erased,
  and asks the patient index at each write to a pseudonym.
- [A patient who is stored already](#a-patient-who-is-stored-already-0047): 0.0.47 answers the create
  of one with a `409` and stores nobody.
- [New ids of the medicines of one order](#new-ids-of-the-medicines-of-one-order-0047): 0.0.47
  makes the id of each medicine of an order of several from the medicine, so an id from before
  answers `404`.
- [Laboratory reports with panels](#laboratory-reports-with-panels-0047): 0.0.47 reads them back, and
  finds an antibiotic result only in its report.

### Documents marked inactive (0.0.52)

Count them **before** the upgrade. From 0.0.52 on a composition whose latest version is `inactive` (code `800`) goes
out as nothing: it leaves the read, the search, the patient summary, the document list and the next OMOP load at once
([what each way out says](../integrate/fhir-facade.md#drafts)). Earlier releases gave it out as current.

**Who is hit:** a site with an application that marks a document `inactive` when it closes it, for instance at discharge.
openEHR calls that the most common use of the state. Such a document can hold an allergy or a medicine that the patient
still has, and it would be missing from every summary. Ask the supplier of each application that writes in the CDR whether
it sets `inactive`, when, and on which documents.

1. Count, in the CDR:

   ```sql
   SELECT COUNT(v/uid/value) AS inactive
   FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c
   WHERE v/lifecycle_state/defining_code/code_string = '800'
   ```

   Zero: you have nothing to do.
2. List them, and look at allergies and medicines first:

   ```sql
   SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, c/archetype_details/template_id/value AS template_id
   FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c
   WHERE v/lifecycle_state/defining_code/code_string = '800'
   ORDER BY v/uid/value
   ```

3. What still holds for the patient: have it stored as `complete` before the upgrade, or in a document that stays
   open.
4. Tell the laboratories and your interface engine: a correction of a report that is `inactive` is answered `AE` and waits
   under Failures as `marked-inactive` ([what to do](hl7v2-face.md)).

**The outgoing feed does not take back what was inactive before the upgrade.** It acts on a new version alone, and the
earlier release sent that version as current. So a receiver keeps it as current until you act:

1. Do step 3 of the list above first. What still holds for the patient must be stored as `complete`, or you remove a true
   allergy at the receiver.
2. Find what was sent. In the state store, with the part before the first `::` of each `version_uid`:

   ```sql
   SELECT versioned_object_id, refs FROM outbound_delivered WHERE versioned_object_id IN ('…');
   ```

   `refs` are the resources the receiver holds.
3. Remove those resources at the receiver by hand.
4. Only for a receiver where nobody can delete: have each document stored as `complete` and then as `inactive` again, in
   the application or the CDR, after the upgrade. The feed then sends the `DELETE`. Never do this for a document with
   something wrong in it: in between, every reader gets it as current. FerroEHR refuses a second `inactive` version right
   after the first with `422`. A laboratory that later takes back a whole report you stored this way is answered `AE`.

The incremental OMOP load acts on new versions alone too. A batch `etl run` takes the rows out, under `[etl] deletions`.

### Questions about a number that closed by themselves (0.0.52)

In 0.0.50 and 0.0.51 a message of the patient who has a number could close the question about somebody else under it, such as a
twin or another person with the same given name. The bridge then deleted what it held of that person, and stored their
results in the record of the patient who has the number. 0.0.52 no longer does so, and changes nothing of what is stored.

1. Open the failures queue, choose the lane `inbound` and the tab *Resolved*. Take each entry whose history says "a later
   message about the same patient corrected it".
   Take also each one that was open longer than `[inbound] parked_body_retention` (7 days unless set) and whose history then says
   "applied": its message was cleared, and the next message of the patient who has the number closed it.
2. Compare it with the source. A real correction has the same sentence, and needs nothing.
3. For another person: have their registration sent again under a number of their own. Look in the record of the patient who
   has the number for what came in for that person since the entry began, and correct both records together with a clinician.

After the upgrade an entry that is still open and whose message was cleared reads `number-still-in-question`. Look whose number it
is, have sent again what the entry says, and dismiss it. Nothing else closes it.

From 0.0.52 on, results under a number are still compared strictly after you dismiss the question whose it is (#3908). Open the dismissed
entry again once the other person has a number of their own, and choose *Other has own number*, or *They were one patient* when the two were
one all the time. Until then results without a name are held, those of the first patient too. A question that you dismissed in an earlier
release holds nothing: make sure that the second person has a number of their own.

### FerroPIX decides whose a number is (0.0.52)

**Upgrade FerroBRIDGE to v0.0.52 first, then FerroPIX to v0.0.79.** Stop every replica of FerroBRIDGE v0.0.51 before the first new one
starts: it knows nothing of the question in FerroPIX, and asks its own operator. When FerroPIX is at v0.0.79
already, upgrade FerroBRIDGE alone. One answer in FerroPIX is then enough, and the second one that [0.0.51](#from-0050-0051) asks for ends.

With FerroPIX v0.0.79 a data steward says there, under **Same patient?**, whether both persons under a number are one
([what waits meanwhile](hl7v2-face.md)). With an older FerroPIX, or another patient index, an operator says so in the failures queue as
before.

- An entry `number-of-another-person` of a registration from before the FerroPIX upgrade: retry it. The bridge then sends it to
  FerroPIX, which asks the data steward.
- "One patient" that was said in FerroBRIDGE before does not count any more once FerroPIX decides. The bridge refuses it for a held
  message, and you answer in FerroPIX.
- FerroPIX has no question about a message that was held before the upgrade, nor about a held result. For each of them, have the source
  send an A31 of the person, or their A01 or A08 again. FerroPIX then asks the data steward. After "one patient", have the held message
  sent again. After "another patient", have it sent again under a number of their own.

### Numbers that were given to the next patient (0.0.52)

**Decide the open entries about undone merges before the upgrade.** After it FerroBRIDGE no longer moves anything that an
earlier release stored, also after a merge that really was undone, since nothing was kept of who was one patient then. To
find them:

1. Run [the check](operator-api.md#post-operatorfailurespatient-recordscheck) once more.
2. Open the failures queue, choose the lane **Patient record** and the tab *Open*. The entries are those with *Move to the
   right record*, `another-persons-record` in the operator API.
3. Ask the registration department for each whether a merge of these two patients was undone. If it was, choose *Move to the
   right record*. If the patient number was given to the next patient, choose *Leave it here*: the composition is the first
   patient's.
4. End each move that stopped half way, which the history of its entry says, with *Move to the right record* when a merge was
   undone. If the patient number was given to the next patient, delete the copy in the CDR, and end the move after the upgrade.

What is still open then says `number-of-another-patient-now` from the first check on, and a person
[corrects it by hand](undone-merge.md#correct-both-records-by-hand). FerroBRIDGE logs at its start how many of these there
are. For a move that is still half way FerroBRIDGE deletes nothing: the composition stands in both records until you
[delete the wrong one](undone-merge.md#what-a-move-does) in the CDR and choose *Move to the right record* again.

**Look also at what was moved before.** From 0.0.44 to 0.0.51 the check said that a visit or a result "belongs to the other
patient since a merge was undone" also when its patient number had been given to the next patient. *Move* then put it into the
record of the wrong one. Take the tab *Resolved* of the same lane, and each entry whose history says "moved to". When no
merge of these two patients was undone, the composition is the first patient's: [correct both records by hand](undone-merge.md#correct-both-records-by-hand).

From 0.0.52 on, a move is offered only where the bridge knows that the two were one patient when the composition was stored.

### Questions about a number that are open across the upgrade (0.0.52)

**Answer the open questions about a patient number before the upgrade**, in the failures queue the lane `inbound` with
`number-of-another-person` or `feed-refused`. What 0.0.51 and earlier stored of them does not say that a patient died:

- The entry counts no death among the messages that wait from before, and no notice goes out for one. Open each entry that is still there
  after the upgrade, and ask the source whether the patient of the waiting messages died.
- A death in a message that was refused before the upgrade is not noted under the number. After "one patient" a later A08 without PID-30
  can take it out of the patient index (#3871). Look there, and have the source send the death again.

**Look at the questions that closed by themselves.** In 0.0.50 and 0.0.51 a message of the patient who has the number could close the
question about somebody else who was born on the same day or has the same given name, such as a twin (#3903). Results of the second person
then went into the record of the first. Take each `resolved` entry of the lane `inbound` whose history says "a later message about the same
patient corrected it", and compare it with the source. When it was about somebody else, look in the CDR at what came under that number since,
and correct it together with a clinician.

### Merges that wait across the upgrade (0.0.52)

A registration that an earlier release sent to the patient index is not noted as a change of who has the number. So when a
merge waits across the upgrade, look whether the number it goes into is still the same patient's before you retry it.

### A number with two active patients (0.0.52)

A message under a number for which the patient index names two active patients is answered `AE` and listed as `number-of-two-patients`, unless the two are one
patient who stands there twice and the message differs from them in nothing. Before, one that shared the name or the birth date with each of them, or stated only one of the two, was stored in the record of one of them.
A message without a given name or a birth date now costs one ITI-78 question, so the bridge's client needs its right to that question for these messages too.
Set your interface engine so that one `AE` does not stop the messages behind it, and look at your index before the upgrade for patients who
stand there twice under one number: merge them ([a number of another person](hl7v2-face.md#a-number-of-another-person)).
The same holds for a FHIR write that carries its `Patient` (`409`). One that names its patient by a number alone is not looked at: send the patient with it.
With an index without ITI-78 the rule does nothing.

### A result from before the first day of a number (0.0.52)

When your index states the first day of a patient number, a result that was taken before that day is answered `AE` unless its name, birth date and sex are those of the patient who has the
number now ([a number of another person](hl7v2-face.md#a-number-of-another-person)). A source that states the day of registration as the first day has late results without a name or a birth date held: look at the
failures queue for `number-of-another-person` on the first day.
The same holds for a FHIR write that carries its `Patient` (`409`), and not for one that names its patient by a number alone. With an index without ITI-78 the rule does nothing.

### Patients who are two persons in the CDR (0.0.52)

This concerns you when you set `[cdr] demographic = true` and another system stores patients in the
same CDR, as FerroEHR does with `[pix]` when the patient index announces somebody. Up to 0.0.51 a
`POST Patient` of such a patient stored a second `PERSON` and did not say so.
FerroEHR finds no record by a number that two persons carry when a national contact point or an
agreement with `attested_care` asks for it, and refuses a message of the patient index about a patient
it has not tied to one of the two yet.

1. Set a [`system_query`](configuration.md#facadeparty_search) for `Patient`. Without one the bridge
   cannot ask the CDR for the number, warns of that at its start and stores as before. Try it on a
   patient you know, since a query the CDR refuses now stops the create of each new patient.
2. Look for the patients who have two already. Run this on the CDR, and look for a number that stands
   with two different `uid`s:

   ```sql
   SELECT n/value/issuer, n/value/id, p/uid/value FROM PERSON p CONTAINS ELEMENT n[id3] ORDER BY n/value/id ASC
   ```

   The path fits `openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0`. The answer names patients: treat it as
   you treat a patient list.
3. For each, compare the two. Is the one with the `record_subject` without a name, and did the bridge
   store the other one? Then keep a copy of the other one, delete it in the CDR with the Demographic API
   (`DELETE /demographic/person/{version uid}`) and send the `POST Patient` again: it is stored over
   the one that stays. The bridge itself refuses such a delete when the patient has a health record.
   When both say who they are, or the names differ, leave them and find out first whose number it is.

### Allergies that are missing in a record (0.0.52)

From 0.0.52 on, an entry of the failures queue about an allergy that is not stored names the record of its patient, so the
allergy of somebody else who has the patient number now does not close it. An entry that an earlier release listed names no
record. **No message closes it any more, also when the allergy is stored**, so whoever works through the failures queue has to:

1. Before the upgrade, where you can: put the cause right and have the message sent again, so that the entry closes by itself.
2. After it, look at each entry that is still open from before with the reason `allergy-refused`, `allergy-without-template`,
   `allergy-awaits-decision`, `allergy-awaits-earlier-message` or, for an allergy, `left-out-at-first-delivery`.
3. Look in the record of the patient the message was about, who can have another number by now. Dismiss the entry when the
   allergy is there. When it is not, do [what the entry asks](hl7v2-face.md), and dismiss it once the allergy is stored.

When the message is sent again and its allergy is refused again, the queue has a second entry about it. That one closes by
itself.

### From 0.0.50 (0.0.51)

It has no new template, and the state store gets no new table. How an `AE` for an allergy is handled stands
[above](#release-specific-notes).

**Once after the upgrade,** retry each entry of the failures queue that is parked with the reason `pseudonym-refused`. One whose
last day (CX-8) is over closes, and the next patient with that number is registered. For an entry that 0.0.50 parked, this is
read in the code and not tried.

**From 1 January,** where the patient index hands numbers on by period (in FerroPIX a domain of the kind `authoritative`), also
retry the parked registration of each next holder that was sent before their first day. Nothing sends it again by itself.

**With FerroPIX 0.0.79 or later, one person answers in both products.** FerroPIX asks a data steward when a message under a
number may be about another patient, FerroBRIDGE asks its own operator, and neither knows what was answered in the other. Look
in the source system first, and then at the entry in the failures queue:

- **A registration that FerroPIX refused** (lane `inbound`, `parked` with the reason `feed-refused`): answer in FerroPIX first.
  For "one patient", retry the entry. For "another patient", give the second person a number of their own at the source, and
  dismiss the entry.
- **A registration that FerroBRIDGE held** (lane `inbound`, `number-of-another-person`): FerroPIX has not been asked yet. For two
  persons, give the second a number of their own, and dismiss the entry. For one patient, say "same patient" here. FerroPIX then
  refuses the registration with `422` and asks the same. Say "one patient" there, and retry the entry.
- **A result or a visit that FerroBRIDGE held** (lane `hl7v2`, `number-of-another-person`): look first whether FerroPIX asks about
  the number, or a registration under it is open here, and settle that. Do not say "same patient" here before: the message then
  goes into the record of the first patient. When neither is open, the source alone decides.

Then have the messages that were answered `AE` sent again. The second case was tried for both answers, the other two are read in
the code and not tried.

### Stop every older replica (0.0.50)

0.0.50 is not rolled out one replica at a time. It keeps with each letter from HL7 v2 the version of the composition it
was last set in. An older replica cannot read a row that holds it: it answers the next message about that letter with
`AR`, so a signed letter does not take the place of the dictated one. This list holds every step, in order, from 0.0.49.

**In the days before, while the old release runs:**

1. Give the bridge the right to [search patients in the patient index](#numbers-of-another-person-0050). Without it
   0.0.50 stores nothing.
2. Run `ferrobridge check` of 0.0.50, which says when that right is missing.
3. With a webhook source: ask the state store for the
   [patients who were removed](#patients-removed-at-the-source-0050), and keep the list.
4. When your patient index does not offer ITI-78, set `offers_patient_search = false`, and read there what that
   leaves unprotected.
5. Look that `timeout` of `[identity_source.endpoint]` is shorter than `lease` of `[inbound]` (10 seconds and 1 minute as
   shipped). Otherwise 0.0.50 does not start.
6. Tell the administrator of your interface engine that the
   [cancel of a letter the record does not hold](#letters-that-were-cancelled-0050) and a message under the
   [number of another person](#numbers-of-another-person-0050) are answered `AE`.

**In the night:**

1. Look whether each sender keeps its messages while nobody answers, and hold them there.
2. Let the queue of 0.0.49 run empty: repeat the query below until it returns nothing. 0.0.49 does not write down which
   number a merge goes into, so in 0.0.50 a later message does not wait for a merge that 0.0.49 still had. This is read
   in the code and not tried.
3. Stop every older replica, and wait until the last one is gone.
4. Back up the database of the state store.
5. Start one replica of 0.0.50, and wait until `GET /health/readiness` answers `200`.
6. Start the other replicas, and the console of the same release.

The query of step 2, in the database of the state store:

```sql
SELECT state, count(*) FROM inbound_work WHERE state IN ('pending', 'running') GROUP BY state;
```

**After it:**

1. Look at the failures queue for [numbers of another person](#numbers-of-another-person-0050).
2. Repair the [patients who were removed](#patients-removed-at-the-source-0050), those who died first.
3. Have the [letters that were cancelled](#letters-that-were-cancelled-0050) cancelled again.

From an earlier release than 0.0.49, do [every step to 0.0.49](#stop-every-older-replica-0049) with the program of
0.0.50 in its place.

**To go back,** stop every replica of 0.0.50, restore the backup of the state store and start 0.0.49. Without the backup
0.0.49 cannot read the letters that 0.0.50 wrote. What 0.0.50 stored in the CDR stays there. The backup holds everybody
who was erased since, so [forget them again](patient-numbers.md#after-a-restore).

### Numbers of another person (0.0.50)

Up to 0.0.49 the bridge did not look whether a number had been given to somebody else. What was sent for the new holder
went into the record of the first patient. 0.0.50 asks the patient index before it stores
([A number of another person](hl7v2-face.md#a-number-of-another-person)).

**Before the upgrade:**

1. Give the bridge's client in the patient index the right to search patients (IHE ITI-78). In FerroPIX that is
   the scope `system/Patient.rs`. Put the same scope in `[identity_source.endpoint.credentials.oauth]`. **Without it 0.0.50
   answers every message that names its patient with `AR` and stores nothing.**
2. Run `ferrobridge check` of 0.0.50. It asks the question, and says when the right is missing or the index does not offer it.
3. When your patient index does not offer ITI-78, set `offers_patient_search = false` under `[identity_source]`.
   **You are then as unprotected as before the upgrade:** a number that was given to somebody else still leads to the
   record of the first patient, without a word to the sender. A patient index that answers the question is the way to be
   protected ([what the setting does](hl7v2-face.md#a-patient-index-without-iti-78)).
4. **Set your interface engine so that one refused patient does not stop the line.** An `AE` for one patient can hold the
   messages of the whole hospital behind it. On an `AE` the engine has to put the message on its error list, tell somebody and send
   the next one. On an `AR` it has to keep the message and repeat it. Test both. While the patient index is down,
   0.0.50 answers `AR` for every patient whom the index did not confirm in the last `max_age` of `[identity_source.cache]`
   (5 minutes as shipped), also those whose pseudonym it has in its cache.

**On the first day,** look at the failures queue for `number-of-another-person`. A patient whose given name and birth date both differ
between a sender and the patient index is held there. That can be a number that was given again, and
also a patient whom two systems know differently. Decide each as the page above says, and never write a second person over the first in the patient index. Messages with one
difference are stored, and their senders get a warning they did not get before.

**To find what already happened,** ask your registration department for the numbers that were given to a second
person. For each, compare in the CDR the dates and the senders of what the record holds with the day the number changed hands. The
bridge kept neither the name nor the birth date of a message, so it cannot list these records itself. Correct
a record with both persons in it by hand, together with a clinician.

### Patients removed at the source (0.0.50)

This is about webhook sources, such as Nedap Ons. When the source removed a patient, 0.0.49 and earlier fed the
identity source a `Patient` with the number and `active` false alone. That replaced what the source had said before, so
the name, the birth date and the sex are no longer in that record. The feed left out everything else that the bridge
sends of a patient as well: every other number, such as the BSN, the death with its date, and the multiple birth. The EHR
was not touched. 0.0.50 feeds nothing, and
the failures queue asks you to look, as `patient-removed-at-source` in the state `needs-decision`.

To find the patients, ask the state store before you upgrade:

```sql
SELECT source_id, tenant, entity_key, updated_at FROM inbound_work WHERE change = 'remove' AND state = 'done';
```

After the upgrade this names the removals of 0.0.50 as well, which cost no name. It leaves out a patient whose removal
the bridge saw when it read the source again after an update. In the identity
source, look for records of the source without a name.

**Look at the patients who have died first.** Without the death, the identity source can show them as alive.

Then look for a second record of each person. Without the BSN or another number they share, the identity source may not
have recognised somebody who was registered again under a new number, and that person can have a second EHR.

To repair one, first check that the source still has the same person under the number. Then feed the patient again:

- The source has the patient again: [replay the entity](operator-api.md#post-operatorsourcesidreplay). 0.0.50 reads the source and feeds
  all the source has of the patient that the bridge sends. 0.0.49 did not read it after a removal, so replay after the upgrade.
- The source does not: let the source, or who manages the identity source, register the patient under the same number
  with what the source still holds: the name, the birth date, the sex, the other numbers, the death and the multiple birth. The bridge keeps no copy of it.

### Records of 0.0.43 and earlier (0.0.50)

This concerns you when 0.0.43 or an earlier release stored records over `annex-x`.

- **A visit can be updated.** 0.0.49 refuses it, because the template of the record has no place for the class of
  the visit, which FHIR requires. 0.0.50 stores the rest. The answer marks the resource as `SUBSETTED` and names
  `Encounter.class` in the tag, and with `Prefer: return=OperationOutcome` it says why. A visit that stands as an
  emergency or as care at home keeps reading as that, so an update to another class is refused with `422`. Correct
  such a visit in the CDR.
- **A visit that is still open is refused until it has an end**, with `422`, because such a record cannot say that it is
  open. That is so by itself and in a transaction.
- **An update reads the earlier template from the CDR.** Where the CDR does not give it, the update fails and nothing is
  changed.
- **An update never leaves out an element that changes the meaning of the rest**, such as a status. Where the
  template has no place for one, the answer is `422` and nothing is changed.
- **An administration sent with a `category` is refused** with `422`, as before. Leave the `category` out.
- **The class of a visit and the category of an administration** stand in the record as the setting of care alone.
  A read gives neither of them from it. It marks the resource as `SUBSETTED` and names the place, `/context/setting`:
  look there in the composition. After an update the setting still says what the visit was stored with. An
  administration says so in a `note` too, which the outbound feed sends as well. A visit has no `note` in FHIR, so the
  feed sends its class as unknown and does not name the place.
- **The day a medicine statement was made** (`dateAsserted`): 0.0.43 stored it as the start time of the composition, and
  a read of such a record does not give it. Look at `/context/start_time` in the composition.
- **A `Medication` and a `Device`** that such a record gives have another id than they had in 0.0.43. The id from
  before answers `404`, since 0.0.44 already. A client that keeps it takes the new one from
  `MedicationStatement?patient=…&_include=MedicationStatement:medication` or `DeviceUseStatement?patient=…`.
- **Summaries of a patient:** FerroEHR refuses the file of the template `ferrobridge_patient_summary.v1.0.0` as
  0.0.43 shipped it, because its section names have no node identifier. So a site either has no records under it, or
  repaired the file itself. 0.0.50 reads and updates the records under a copy whose section names have the
  identifier `at0.1`, as in `v1.1.0`. With another repair, read and update one such record on a test system first.

### Letters that were cancelled (0.0.50)

This concerns you when a sender takes letters back with `CA` in TXA-19 of a `T02`
([a letter that is cancelled](hl7v2-face.md#a-letter-that-is-cancelled-or-withheld)). 0.0.49 kept such a letter in
the CDR: some as they were, and some as a version with the status `CA`. Those with the status are not read over FHIR, but
whoever reads the CDR sees them. Do this once every replica runs 0.0.50:

1. Find the letters with the status `CA` in the CDR:

   ```sql
   SELECT e/ehr_id/value, c/uid/value, c/context/start_time/value
   FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.report.v1]
   WHERE c/context/other_context[at0001]/items[at0005]/value/defining_code/terminology_id/value = 'http://terminology.hl7.org/CodeSystem/v2-0273'
   AND c/context/other_context[at0001]/items[at0005]/value/defining_code/code_string = 'CA'
   ```

2. Have the sender send each of these cancels again, in a new message (MSH-10). The bridge deletes the letter then. Delete
   a letter that came without a number (TXA-12) by hand, since no message can name it.
3. Look in the failures queue for `document-number-reused`. When the message was a cancel, that letter still stands as it
   was: have the sender send the cancel again.

From 0.0.50 on, a cancel for a letter the record does not hold is answered `AE` and listed as
`cancelled-document-unknown`. A sender that cancels letters from before the bridge ran gets one for each. An interface
engine can stop at an `AE`, so tell its administrator before the upgrade.

### Values in the log of the OMOP database (0.0.50)

PostgreSQL writes the values of a row it refuses into its own log. Set `log_error_verbosity = terse` on the PostgreSQL
of your OMOP database and reload it, before or after the upgrade. The compose files of 0.0.50
set it. It works for a log to `stderr` or `syslog`. A `csvlog` or `jsonlog` holds the values all the same (CloudNativePG
always writes a `csvlog`): change `log_destination`, or keep that log under your rules for patient data.

The run report of an OMOP load names the code of a record it could not place, beside the id of the composition. Keep these
reports, and the output of `etl run`, under your rules for patient data.

### Records under an earlier template (0.0.49)

A record stays under the version of the template it was stored with. 0.0.48 answered `500` to a read by
id of each laboratory report that 0.0.44 to 0.0.47 stored from HL7 v2, and of its results. 0.0.44 to
0.0.48 do the same for the records that 0.0.43 and earlier stored over `mpd` and `annex-x`. 0.0.49 reads
them. Nothing in the record was changed, and you have nothing to repair.

A correction of such a laboratory report is stored under the present template. FerroEHR takes that
from 6.0.0-rc19 on. An earlier FerroEHR refuses the correction, so upgrade it first.

An update of a record of `mpd` or `annex-x` stays under the version it was stored with, because openEHR
wants one root id in every version of a composition. What only the present version has a place for is
refused with `422`, which names both versions, and nothing is changed. Store that as a new record.
0.0.50 leaves out what FHIR requires, and [stores the rest](#records-of-0043-and-earlier-0050).

Go back to an earlier release only when you have to. A release that ships an earlier version of a
template reads the records of the later one without what only that version holds, and from 0.0.49 on
it refuses to update them with `422`.

### Stop every older replica (0.0.49)

0.0.49 is not rolled out one replica at a time. It adds no template, no migration, no grant and no key of the
configuration to what 0.0.48 asks. From an earlier release, do
[every step to 0.0.48](#stop-every-older-replica-0048) with the program of 0.0.49 in its place, and these steps too.

**In the days before, while the old release runs:**

1. Bring FerroEHR to 6.0.0-rc19 or later. An earlier one refuses the correction of laboratory reports that stand under
   [an earlier version of their template](#records-under-an-earlier-template-0049).
2. When you store laboratory reports from HL7 v2 under a template of your own, look whether it
   [forbids a provider](#templates-that-forbid-a-provider-0049).
3. Tell the makers of your FHIR clients that `POST /fhir/toopenehr?format=flat` takes no document any more, that a
   transaction checks `request.ifMatch` of a `PUT` entry, and that a discharge report with a medicine without a name is
   [refused as a whole](../integrate/operations.md#from-a-document-to-the-record).
4. Run `config check`, `mapping check` and `ferrobridge check` of 0.0.49 with your configuration.

**In the night:**

1. Stop every older replica, and wait until the last one is gone. 0.0.49 keeps with each result the version of the
   composition it was last set in, and an older replica cannot read a row that holds it: it answers the next message
   about that order with `AR`. Look first whether each sender keeps its messages while nobody answers.
2. Back up the database of the state store.
3. Start one replica of 0.0.49, and wait until `GET /health/readiness` answers `200`.
4. Start the other replicas, and the console of the same release.

**In the days after,** look at what earlier releases stored. The upgrade changes none of it:

1. **Discharge letters** that gave a medicine as a `Medication` resource, stored since 0.0.23: the order has no name of
   its medicine. The original document in the composition has it, unless you asked for `format=flat`. Convert the letter
   again and replace the composition.
2. **Laboratory results that a client changed over FHIR.** 0.0.48 and earlier could answer a correction of the
   laboratory with `AA` and not store it. Compare these reports with the laboratory, and
   [find those whose results the bridge cannot find](hl7v2-face.md#a-message-stored-in-part), with the query under
   "A result that somebody else changed in the record".
3. **Medicine orders that a client updated to another strength under the same code.** The total daily amount and the
   directions of the old strength can stand beside the new one.
4. **Prescriptions** that gave the medicine as a `Medication` resource: its name stands in the medication details and not
   in the medication item (`at0070`).
5. **Reports that a client wrote over FHIR** with results of another time than the report: the results stand at the
   time of the report.
6. **Reports that another observer corrected:** the corrected value stands under the first author, until the laboratory
   sends it again.
7. **Events that the outbound FHIR lane set aside as failed.** A change of a record that stands under
   [an earlier version of its template](#records-under-an-earlier-template-0049) was not sent.
   [Retry each such event](../integrate/change-feed.md#poisoned-events-and-the-dead-letter-store).

**To go back,** stop every replica of 0.0.49, restore the backup of the state store and start 0.0.48. Without the backup
0.0.48 starts too, since the store holds no migration it does not know. It then cannot read the results of the orders
that 0.0.49 wrote. What 0.0.49 stored in the CDR stays there. The backup holds everybody who was erased since, so
[forget them again](patient-numbers.md#after-a-restore).

### Templates that forbid a provider (0.0.49)

This concerns a site that stores laboratory reports from HL7 v2 under a template of its own.

From 0.0.49 the entry of the results names its `provider`, and each observer in `other_participations`,
[where the author of the report did not report them all](hl7v2-face.md). When your template forbids one of
the two (an existence of `0..0`), the CDR refuses the report that 0.0.48 stored. The message is answered
`AE` with what the CDR says, and nothing of it is stored.

1. Before the upgrade, look in your template for `provider` and `other_participations` in
   `openEHR-EHR-OBSERVATION.laboratory_test_result.v1`, and leave both open. The shipped template does.
2. After the upgrade, look in the failures queue for reports the CDR refused with the path of one of the
   two. Correct the template, and have the laboratory send those reports again.

### Stop every older replica (0.0.48)

0.0.48 is not rolled out one replica at a time, with one replica or several. This list holds every step,
in order, from 0.0.47 and from 0.0.46. The sections below say how and why. From 0.0.46 you go to 0.0.48
in one night, without 0.0.47 between them: its steps are named here where they belong. From an earlier release,
do first what the notes of each release since then ask.

**In the days before, while the old release runs:**

1. **From 0.0.46 alone:** do steps 1 to 8 of the days before of
   [0.0.47](#stop-every-older-replica-0047). Two of them cannot be made good later: the OID beside a name,
   and the new documents of your sources, which you write down and do not send yet.
2. Give the bridge its [rights in the CDR](cdr-rights.md). FerroEHR asks from 6.0.0-rc19 on for the `u` and
   the `d` of `composition-*` inside a CONTRIBUTION too, and answers `403` without them: results, visits and
   allergies that later messages correct or take back need `system/composition-*.crud`.
3. Make the grant with the origin `device` in the CDR, beside the one with the origin `relay` ([results that name no
   clinician](#results-that-name-no-clinician-0048)). Without it the CDR
   also refuses the change of an allergy when the message names nobody. 0.0.47 stored that under the earlier author.
4. **After the grant,** set `device_identifier_issuer` in the source of each sender that can leave the clinician
   out. 0.0.46 refuses this key for a sender that is no device: from 0.0.46, put it in the document you
   wrote down in step 1.
5. Look for [patient numbers with blanks](#patient-numbers-with-blanks-behind-them-0048) behind them, unless your
   patient index is FerroPIX.
6. Get the [new laboratory template](#a-new-laboratory-template-0048) into the CDR.
7. Run `config check`, `mapping check` and `ferrobridge check` of 0.0.48 with your configuration. The last one
   reads and asks alone, so it can run beside the old release. No key of the configuration was removed since 0.0.47.
8. On Kubernetes, give the pod a [`startupProbe`](container.md#the-health-probe) that allows for a long first
   start, as for 0.0.47: the port opens after the migration.
9. Tell your laboratories, the makers of your FHIR clients and whoever reads the failures queue
   [what changes](#more-warnings-and-entries-from-hl7-v2-0048). Look whether each sender keeps its messages while nobody
   answers.

**In the night:**

1. From 0.0.46: erase nobody in the CDR until every replica runs 0.0.48, and pause each source whose new
   document you wrote down ([how](#stop-every-older-replica-0047)).
2. **Stop every older replica, and wait until the last one is gone.** An older replica cannot read what 0.0.48
   keeps of the allergies of a patient and of the results of an order, so it answers the next message about
   them with `AR`. It does not find a laboratory report 0.0.48 stored. And it does not start again, since
   the store holds a migration it does not know.
3. Back up the database of the state store.
4. Upgrade FerroEHR to 6.0.0-rc19, by [its own notes](https://github.com/FerroHEALTH/FerroEHR/releases/tag/v6.0.0-rc19),
   and wait until it is ready. It asks you to stop FerroBRIDGE first, which you did.
5. Start one replica of 0.0.48, and wait until `GET /health/readiness` answers `200`. `shipped_templates`
   must not be degraded there. From 0.0.47 its migrations add one column to the list of tests without a unit,
   build an index on what the bridge keeps of allergies, and rewrite the entries on [allergies in
   words](#allergies-in-words-0048). The index takes longer the more patients with allergies the store has.
   From 0.0.46 those of 0.0.47 run first.
6. Run `ferrobridge check` again, and do what it names.
7. From 0.0.46: send the new document of each paused source, with `"enabled": true`.
8. Look at the first messages in the failures queue. `clinician-not-named` says that the grant or the key of step 3
   or 4 is missing.
9. Start the other replicas, and the console of the same release.

**In the days after:**

1. Answer the [allergies in words](#allergies-in-words-0048) in the console.
2. Read each [culture that is still running](#cultures-that-are-still-running-0048) at the laboratory.
3. Look for [letters that were cut](#letters-sent-as-text-0048).
4. Ask each laboratory to send again what was refused because it named no clinician.
5. From 0.0.46 alone: the days after of [0.0.47](#stop-every-older-replica-0047).

**To go back,** stop every replica of 0.0.48, restore the backup of the state store and start the release you
came from: it refuses the store of 0.0.48. What 0.0.48 stored in the CDR stays there ([what that means for
reports](#a-new-laboratory-template-0048)). The backup holds everybody who was erased since, so [forget them
again](patient-numbers.md#after-a-restore).

### Results that name no clinician (0.0.48)

A laboratory result that names no clinician was refused with `AE`. From 0.0.48 it is stored under the
system that sent it, with a warning ([how](hl7v2-face.md#a-result-that-names-no-clinician)). A CDR that asks
for a professional does not take it without two settings. For FerroEHR, in this order:

1. **Before the upgrade**, give FerroBRIDGE's client in FerroEHR a `commit_composition` grant with the
   origin `device` and an issuer for your systems.
2. Then set `device_identifier_issuer` with that issuer in the source of each laboratory
   and of each sender of allergies. 0.0.47 takes it, so do it before the upgrade. 0.0.46 refuses it for a
   sender that is no device: from there, pause the source and send the new document after the start of 0.0.48
   ([the order](#stop-every-older-replica-0048)). With the
   setting and a grant with the origin `relay` alone, FerroEHR takes the system for a health professional.
3. **After the upgrade**, look at the failures queue for `clinician-not-named`: a grant or a setting is
   missing for that sender. Ask the laboratory to send again what was refused, also before the upgrade.

The same two settings hold for the senders of allergies. An allergy that is new or changed, in a message
that names no operator (EVN-5), stands under the system that sent it. Without the grant the CDR refuses
it: a changed allergy then keeps standing as it was, so make the grant first.

A result or a visit that names no clinician and that the CDR may not take (`403`) is answered `AE`, where a visit was
answered `AR` before. The sender does not send it again by itself: watch the queue in the first days.

### Patient numbers with blanks behind them (0.0.48)

This concerns you when a sender writes blanks behind a patient number that names its authority, as
`10  ^^^&2.999.1&ISO`. Up to 0.0.47 the patient index was asked for the number with its blanks. From
0.0.48 they are left out wherever a patient number is read, since they say nothing in HL7 v2 (`ST`,
"trailing blanks optional", v2.5.1 §2.A.1.74). `010` and ` 10` stay other numbers than `10`.

FerroPIX leaves the blanks out itself, so with it both spellings were one patient already. Another
index can have registered `10  ` as a second patient, with a second record. After the upgrade every
message goes to the patient `10`, and the other record gets nothing any more.

**When a sender always writes the blanks**, such an index knows the patient as `10  ` alone, and `10`
is nobody. Give that patient the number without the blanks as well, in the index, **before you upgrade**.
Otherwise the ordinary day stops for each such patient:

- Each result is refused with `AE`, `patient-unknown`, until the next ADT.
- That ADT registers `10` as a second patient, with a second record.
- A transfer or a discharge of a visit that is open, and a correction of a result, is refused with `AE`
  until the two patients are merged.

**Find them.** The state store holds each number the bridge handed to the index with an ADT message.
Ask its database before the upgrade. The answer is the same after it:

```sql
SELECT tenant AS system, '[' || entity_key || ']' AS number, updated_at
FROM inbound_work
WHERE entity_key LIKE '% '
ORDER BY tenant, entity_key;
```

No row means that no ADT message registered such a number. A number that came with results alone is
not in this list: the bridge registers nobody by a result. The answer holds patient numbers, so treat
it as patient data.

**For each number found:**

1. Look up both spellings in the patient index. When it knows the one with the blanks alone, add the
   number without them to that patient before you upgrade. When both are one patient, only step 4 is left.
2. When they are two patients, compare the name, the birth date and the sex. When both are the same person,
   merge the one with the blanks into the other one in the index itself. An A40 sent through
   FerroBRIDGE cannot do it: both numbers read the same there, and it is refused. Do it at once:
   a visit that is open and a correction of a result wait for it.
3. After the merge both records are of the one patient. A new message goes to the current one, a
   correction goes to the record its result stands in, and the FHIR facade reads both. A query on one
   `ehr_id` alone can miss the older one: ask for both.
4. When the patient has died, send an A31 with PID-5, PID-7, PID-8, PID-29 and PID-30 once. The
   bridge kept the death under the number with its blanks, and an A08 that leaves the death out
   would make the patient read as alive.

### A new laboratory template (0.0.48)

Reports from HL7 v2 are stored under `ferrobridge_laboratory_report.v1.1.0`, which has a
place for a file. The set `hl7v2-laboratory` waits until the CDR holds that template: each
laboratory message is answered `AR`, so the sender sends it again, and **each FHIR read and
search of laboratory reports and results answers `503`**, also of the reports you have. An older
replica neither finds nor reads a report under `v1.1.0`, so old and new never run side by side.
Do this before the night, in this order:

1. **Get the template into the CDR**, while the old release still runs. Write it with the
   program of 0.0.48, since an older one writes `v1.0.0`:

   ```sh
   ferrobridge mapping templates --directory templates hl7v2-laboratory
   curl -fsS -H 'Content-Type: application/xml' --data-binary @templates/ferrobridge_laboratory_report.opt https://cdr.example.org/openehr/v1/definition/template/adl1.4
   ```

   Replace nothing: `v1.0.0` stays in the CDR beside it. With `[mappings] store_templates = true`
   0.0.48 stores it itself when it starts. Look then that the credentials of `[cdr]` [may store a
   template](cdr-rights.md).
2. **Run `ferrobridge check` of 0.0.48** with your configuration. It says whether the CDR holds the
   template. With `store_templates = true` it is still missing here, and that alone is no reason
   to stop.

The rest is [the night](#stop-every-older-replica-0048). When `shipped_templates` of `/health/readiness` is
degraded after the start, the log and `GET /operator/templates` say why. The server looks again every
15 seconds and needs no restart.

Reports under `v1.0.0` stay as they are, and are found and read. A correction of one, or a
file that joins it, stores its next version under `v1.1.0`. openEHR holds the archetype and the
persistence of a composition the same over its versions, and says nothing of the template (RM EHR,
`VERSIONED_COMPOSITION`), and ITS-REST 1.1.0 names no refusal for it. FerroEHR takes it, which is
tested. With another CDR, try it on a test system first: one that refuses it leaves the old
version as it was, and the message is answered with an error.

**To go back** to 0.0.47, stop every replica of 0.0.48 first, and bring back the state store as
[Roll out](#roll-out) says. What 0.0.48 stored or corrected
stays in the CDR, and 0.0.47 does not find it. So go back only when you must, and return to
0.0.48 to have those reports again.

A query of your own that names `v1.0.0` has to name both.

A set you copied from `hl7v2-laboratory` keeps working over `v1.0.0` and stores no file. The
`AA` names each file it leaves out.

### Letters sent as text (0.0.48)

This concerns you when a sender writes a letter or a file as text in the encoding `A` (OBX-2 `ED`).

From 0.0.44 to 0.0.47 such a text was stored up to its first `&` or `^` that the sender did not escape, and the
answer was `AA`. 0.0.48 refuses it, and says what the sender has to do: escape its separators (`\T\`,
`\S\`), or use `Base64`.

Compare the letters of such a sender with the source. Correct each one that was cut in the CDR: the same letter
sent again under its number (TXA-12) with another text is refused as a number that is used twice.

### Allergies in words (0.0.48)

This concerns every bridge that takes allergies over HL7 v2.

1. [Stop every older replica](#stop-every-older-replica-0048) before you start the first one of 0.0.48. The
   bridge keeps two more facts with each allergy, and an older replica cannot read a row that holds them.
2. Upgrade the operator console with the bridge. The entries `allergy-stored-in-words` are now closed by
   an answer in the console. A dismissal, which their older text asks for, leaves them open and answers
   `needs-decision` over the operator API.
3. Open each entry `allergy-stored-in-words` after the upgrade. An open one lists every patient who
   has these words, also those from before. Answer for each one:
   [allergies in words](hl7v2-face.md) says how. An entry nobody has the words of any more is closed.
   One that stays open and lists nobody says what to look at before you dismiss it.
4. Look at the dismissed ones too. When somebody dismissed "no known allergies" by mistake, the allergy
   still stands in the record of each patient the entry lists, and you can answer there.

### FerroEHR 6.0.0-rc19 and an older bridge (0.0.48)

Upgrade FerroBRIDGE to 0.0.48 together with FerroEHR 6.0.0-rc19, with every older replica stopped
before FerroEHR starts. 0.0.47 beside 6.0.0-rc19 answers each request about a `Patient` with `503`, and
each request that names a stored `Patient/<id>`, when `annex-x` is in `[mappings] shipped` and
`[cdr] demographic` is on. It stores nothing wrongly, and it ends with 0.0.48. A site without the two
is not concerned, and neither is HL7 v2. 0.0.48 takes the patient definition of
6.0.0-rc17 and 6.0.0-rc18 as well.

### A reference range in words (0.0.48)

Between 0.0.44 and 0.0.47 a result over FHIR whose reference range is only a text was stored with that text
as a bare comment. "Positive" with the comment "Negative" reads as a correction, and "Negative" was the
normal range. 0.0.48 writes "Reference range: Negative". What is stored is not changed, and results
over HL7 v2 are not concerned.

To find them, look in the compositions of `KDS_Laborbericht` and `ferrobridge_laborbericht.v1.0.0` for a
comment of a result (`at0003` of `openEHR-EHR-CLUSTER.laboratory_test_analyte.v1`) that holds only a
value, such as "Negative" or "< 5". Compare it with the report that the laboratory sent, and send
that report again to correct the record.

### More warnings and entries from HL7 v2 (0.0.48)

The answer names each filled-in field of a stored segment that the record does not hold, unless
[the book lists it with a reason](hl7v2-face.md#what-the-record-does-not-hold). Nothing less is stored
than before: you hear of what was left out all along. So in the first days:

- **Expect new entries in the failures queue**, one for each sender and field (`field-not-in-record`).
  Dismiss one when nobody at your site needs the field: later messages then only count in it.
- **Tell your senders** that an `AA` can have more warnings (`ERR` with severity `W`), also for a
  cancelled order (ORC-5) and for a laboratory that OBX-15 names.
- **Tell the makers of your FHIR clients** that the answer to an update can have a `note` which begins with
  "FerroBRIDGE:" and names what the update took out
  ([what an update tells](../integrate/fhir-facade.md#what-an-update-tells)). It is not stored.
- **Look at each `allergy-in-words-beside-another`.** A patient whose allergy is in words, such as "NKDA"
  with a reaction, and who has another allergy, gets an entry of their own. Allergies that an earlier
  release stored count as not known until the sender states them again. Load the codes your senders
  use for allergens on the terminology server, and fewer entries open.

### Admissions under a new visit number (0.0.48)

- **An A06 under a new visit number is taken.** One whose MRG-5 is another visit than PV1-19, or whose
  MRG-3 is another account while the visit is unknown, was refused, and now opens the visit. The visit
  before stays open until its A03. With MRG-5 the failures queue lists it as `visit-to-be-ended`: say
  who looks at those entries ([how](hl7v2-face.md#an-admission-under-a-new-visit-number)).
- **An A07 back to the visit before is taken** when that visit is open.

### Cultures that are still running (0.0.48)

From 0.0.48 each organism of a culture has its own antibiotics
([results that belong together](hl7v2-face.md#results-that-belong-together)). A culture that 0.0.47
or an earlier release stored has no such groups, also when the laboratory sent sub-IDs (OBX-4).

When such a culture is not finished at the upgrade, the bridge refuses a later message with two or
more antibiotics, or with another organism: `AE`, listed as `organism-unclear`. The old results stay
as they were, so a preliminary one still stands in the record. This is so with one organism too.

What to do depends on the sub-IDs (OBX-4) of the results that stand:

- **They had sub-IDs:** ask the laboratory to send the whole culture again in one message, under the
  same sub-IDs, with every result that stands and the new ones. Each result then moves into the
  group of its organism. An antibiotic that came with a time of its own (OBX-14) can stand in a
  report of its own, and whether it moves was not tried: look for an antibiotic that still stands
  alone, and correct the record by hand.
- **They had none:** ask the laboratory to send the whole culture again, each organism and its antibiotics
  with a sub-ID of their own. That is enough when
  [the old results come again unchanged](hl7v2-face.md#a-culture-that-gets-sub-ids-later). Otherwise
  ask it to take the old results back (OBX-11 `D`) too, which can be in the same message.
- **The laboratory can do neither:** correct the record by hand.

Look at the failures queue for `organism-unclear` in the days after the upgrade, and read
those cultures at the laboratory until then.

### Stop every older replica (0.0.47)

0.0.47 is not rolled out one replica at a time. This list holds every step, in order. The sections
below say why, and what an application or a sender notices.

**In the days before, while 0.0.46 runs:**

1. Look at one message of each HL7 v2 sender. When PID-3 has a name and an OID, add the OID to the
   `NamingSystem` of the name ([how](#an-authority-with-a-name-and-an-oid-0047)). 0.0.46 does not
   look at it, so this is safe now, and too late once the senders wait.
2. Ask and tell each laboratory [what it has to know](#laboratories-over-hl7-v2-0047). Let the other
   systems that take its reports read partial ones.
3. When your FerroEHR refuses visits without a clinician, give the bridge its `device` grant there
   ([how](hl7v2-face.md#a-visit-that-names-no-clinician)).
4. Tell the makers of your FHIR clients about [the create of a
   patient](#a-patient-who-is-stored-already-0047), [the ids of
   medicines](#new-ids-of-the-medicines-of-one-order-0047) and [antibiotic
   results](#laboratory-reports-with-panels-0047).
5. Prepare the configuration, and run `config check` and `mapping check` of the new binary on it
   ([Before you upgrade](#before-you-upgrade)):
   - With patients written over FHIR, `[facade.party_search]` for `Patient` with a `query` and a
     `system_query` ([why](#a-patient-who-is-stored-already-0047)).
   - On Kubernetes, a [`startupProbe`](container.md#the-health-probe) that allows for a long first
     start. The port opens after the migration, so a `livenessProbe` alone kills the pod while the
     indexes are built, and the next one begins again.
6. Write down the new document of each HL7 v2 source that needs one of these keys:
   `test_code_system`, `test_concept_map`, `tests_without_unit`, or `device_identifier_issuer` for a
   sender that is no device. **Do not send it yet:** 0.0.46 refuses each of them.
7. Look whether each sender keeps its messages while nobody answers, and whether it keeps one that is
   answered `AR`.
8. Name who reads the failures queue every day from now on.

**In the night:**

1. Erase nobody in the CDR until every replica runs 0.0.47. An older replica that follows the change
   feed forgets the patient numbers alone, and the feed does not name the erasure again.
2. Pause each source from step 6 above: a `PUT` of the source as it is, with `"enabled": false`
   ([Inbound sources](operator-api.md#inbound-sources)). It is answered `AR` until you open it again, so no result
   is stored under the old settings. For a sender that goes on after an `AR`, close its connection
   instead.
3. Stop every older replica. None may run beside 0.0.47: it cannot read what the new one keeps of a
   visit or a laboratory result, and two messages about one patient at one moment are kept apart only
   without it.
4. Back up the database of the state store.
5. Start one replica of 0.0.47, and wait until `GET /health/readiness` answers `200`. It first builds
   indexes over the identity map, which takes a while on a large store.
6. Run [`ferrobridge check`](configuration.md#checking-the-whole-set-up) with the configuration of the
   server, and do what it names.
7. Send the new document of each paused source, with `"enabled": true`.
8. Look at the first messages in the failures queue. `authority-without-universal-id` names a sender
   whose OID is still missing: add it, and the messages are taken when they come again, after
   ten minutes at most unless `authority_max_age` says otherwise.
9. Start the other replicas, and the console of the same release.

**To go back,** stop every replica, restore the backup and start 0.0.46, which refuses the store of
0.0.47. Open the paused sources again. The backup holds everybody who was erased since, so
[forget them again](patient-numbers.md#after-a-restore).

**In the days after:**

1. Run [`ferrobridge forget`](patient-numbers.md#without-the-change-feed) for each patient who was
   erased in the CDR before the upgrade.
2. Let each FHIR client that keeps ids of medicines [replace
   them](#new-ids-of-the-medicines-of-one-order-0047), and look at the parked events when the bridge
   sends to another FHIR server.
3. Ask each laboratory about its [tests without a unit](hl7v2-face.md#tests-without-a-unit) that the
   list of its source names, and name in the source those that have none.
4. Send again the [reports with panels](#laboratory-reports-with-panels-0047) that somebody has to read
   over FHIR.
5. Tell the people who read the record that a stored report [without a specimen
   type](#specimens-of-a-laboratory-0047) can be one of urine or of another fluid. Ask the laboratory for a
   correction only where that matters.
6. Read the failures queue every day. A laboratory that acts on `AE` alone no longer sees that its
   correction or withdrawal was not made, and the old value then still stands.

### An authority with a name and an OID (0.0.47)

This concerns you when a sender writes both in PID-3, as `123^^^HOSPITAL&2.999.1.1&ISO`, and your
terminology server has a `NamingSystem` for the name.

Until 0.0.46 the name decided the identifier system, and the OID was not read. From 0.0.47 the OID
decides. When the `NamingSystem` of the name has another `uri` and does not hold the OID, the bridge
cannot tell whether both are of one authority. Each message of that sender is answered `AR`, so the
sender keeps it and its messages wait until the OID is there.

**Which senders need it.** 0.0.46 keeps neither the PID of a message nor its authority, in its log or
its store, so the message itself has to say it. In PID-3, read what stands between the third and
the fourth `^`. `HOSPITAL` alone needs nothing. `HOSPITAL&2.999.1.1&ISO` does, when this search finds a
`NamingSystem` without the OID:

```bash
curl "https://terminology.example.org/fhir/NamingSystem?kind=identifier&value=HOSPITAL"
```

Nothing needs to change when the name is not registered, or is registered with the `uri`
`urn:oid:2.999.1.1` itself. When 0.0.46 refused such messages, read
[more than one number of a patient](hl7v2-face.md#more-than-one-number-of-a-patient).

**What to add.** The last line of this example. The number then keeps the system it has:

```json
{
  "resourceType": "NamingSystem",
  "name": "HospitalPatientNumbers",
  "status": "active",
  "kind": "identifier",
  "date": "2026-12-28",
  "uniqueId": [
    { "type": "uri", "value": "https://example.org/fhir/sid/mrn", "preferred": true },
    { "type": "other", "value": "HOSPITAL" },
    { "type": "oid", "value": "2.999.1.1" }
  ]
}
```

- The value is the OID as the sender writes it, without `urn:oid:`.
- When another `NamingSystem` holds nothing but the OID, take the OID out of it.
- **Do not add `urn:oid:2.999.1.1` to the `patient_domains` of the source.** The messages would be taken,
  and every patient would be registered a second time, with a second record.

**What else changes:**

- **A merge (A40, A47) is stricter.** Two authorities without an ISO or UUID universal id are one only
  when the name, the id and its type are all the same in PID-3 and MRG-1. Any other merge is answered
  `AE`, and nobody is merged.
- **An OID needs its type.** `10^^^HOSPITAL&2.999.1.1`, without `ISO`, is answered `AE` when
  `patient_domains` lists `urn:oid:2.999.1.1` and the name is registered for another system. 0.0.46 let the
  name decide.
- **A clinician** with such an authority (XCN.9) is stored with the OID as the issuer of their number, and
  no longer with the name. What stands in the record keeps the name.

### Laboratories over HL7 v2 (0.0.47)

This concerns you when laboratories send results over HL7 v2.

| Ask or tell the laboratory | Why |
|---|---|
| Do your test codes name a coding system (OBX-3, OBR-4)? | Without one, or with `L`, they stand under the sender. `test_code_system` in the source gives them a system of your choice. Set it with the upgrade, so that a series splits [once](#local-test-codes-0047) and not a second time later |
| Which of your tests have no unit, such as an INR? | A number without a unit was refused with its whole message. It is now stored as a text that says so, until the source names its test in [`tests_without_unit`](hl7v2-face.md#tests-without-a-unit) |
| Does each order name its specimen, in SPM-4 or in OBR-15 as `BLD&Whole blood&HL70487`? | The type is stored from now on, and [a report without one](#specimens-of-a-laboratory-0047) does not say what was measured |
| Does a culture with two organisms say in OBX-4 which organism each result is of? | Without it the report is [one list](hl7v2-face.md#results-that-belong-together) that does not show it, as before. The laboratory now gets a warning, though not in every case, and the record says nothing. Read such a culture at the laboratory |
| Read the `ERR` of an `AA` | It can now name a result that was [not stored](#messages-stored-in-part-0047) |

**Other systems that take these reports have to read partial ones.** A system that takes only final,
amended or corrected reports loses the whole report while one value of it is in dispute, with its good
results, and also a report it showed before. It sees the report again once the dispute ends.

### Messages stored in part (0.0.47)

This concerns you when laboratories send results over HL7 v2 and the bridge keeps a failures queue.

Earlier releases answered `AE` and stored nothing when one result of a message needed a person, such
as a final value that came again with another one. From 0.0.47 the bridge
[stores the others](hl7v2-face.md#a-message-stored-in-part), answers `AA` with a warning (`W`) at the
refused result, and lists that one in the failures queue.

- **A report can hold a test as Registered without a value,** with a comment that says that a result
  arrived and was not stored. The report is Partial until the laboratory sends the right one.
- **A report can say that a value is in dispute.** It is Partial with a comment that names the test, and
  goes back when the laboratory settles it or a person dismisses the entry. A message that is refused
  whole for such a value (`AE`) marks the report too, and is listed by its results.

### Local test codes (0.0.47)

This concerns you when a laboratory writes `L` as the coding system of a test (`K^Kalium^L` in OBX-3
or OBR-4), or none.

Earlier releases stored every such code under the one system `L`, for all senders alike, so the `K` of
two laboratories was one code. A code without a system refused its report. From 0.0.47 both
[stand under their sender](hl7v2-face.md#tests-without-a-coding-system): under
`https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/` with MSH-3 and MSH-4, or under the
`test_code_system` of the source.

- **An AQL query on the old address** (`defining_code/terminology_id/value = 'L'`) and a FHIR search on
  `L|K` give the results that were stored before the upgrade, and none that come after it. Ask for both
  systems to have the whole series, or for the code with the name of the test.
- **What is stored stays as it is.** A correction or a withdrawal still finds a result under `L`, and
  the corrected result then stands under the new system.
- **A coded value and a specimen type with `L` or without a system** (OBX-5, SPM-4) stand under the address of
  the sender too, also when the source names a `test_code_system`.

### Specimens of a laboratory (0.0.47)

**A report without a specimen type says nothing about the specimen. Do not read it as blood.** Up to
0.0.46 the specimen that an order names itself (OBR-15) was lost without a word, so a stored report can be
one of urine or of another fluid.

- **A specimen type without a coding system, or with `L`, is the sender's own code,** also when HL7
  table 0487 has the same letters. One with another system (`99LAB`) keeps that system and its name.
  Until now `SPT^Sputum` was stored as the code of the table, with the name of the table. A
  laboratory that means the table sends `HL70487` in SPM-4.3. A query on the code of the table finds
  the specimens of before the upgrade, so ask for both systems to have all.
- **Reports that are stored keep what they have,** and one that is sent again is known again. When your
  terminology server is not FerroTERM and gives the name of a code with its translation, a report whose
  specimen type has a code of the table and was sent with `L` or another system can be stored twice.
- **The specimen that an order names itself (OBR-15) gets its type, method and body site.** Reports
  that are stored have none, and one that is sent again [is the one that
  stands](hl7v2-face.md#the-specimen-in-the-order-itself-obr-15). To see on a stored report whether
  it was blood or urine, let the laboratory send it as a correction that holds the whole report.
- **A correction marks the report as corrected although no value changed.** Ask for it only where the
  specimen matters, and not for the whole archive.
- **A laboratory can improve its specimen types at any time** (OBR-15, SPM-4). `BLD`, then
  `BLD&Whole blood&HL70487`, is one specimen, so an order that is sent again gives no second report.
  The report keeps the type it has, and the `AA` says so.
  An order that leaves `HL70487` out again is the same specimen too. The report then shows the name of the
  table when the terminology server knows the code, and the `AA` says what is not stored.
- **With `HL70487` the code alone says which specimen it is,** whatever name stands beside it, when your
  terminology server knows the code in that table. A code it does not know keeps the name of the
  laboratory, and another name is then another specimen. A laboratory with several specimens in one order
  has to send a specimen number (SPM-2).

### Visits from HL7 v2 (0.0.47)

- **The author of a visit that names no operator is the system that sent it** (MSH-3), and no
  longer FerroBRIDGE. A visit that is stored keeps the author it has. A FerroEHR that refused such
  visits takes them with [`device_identifier_issuer` in the source and a `device`
  grant](hl7v2-face.md#a-visit-that-names-no-clinician).
- **A06 and A07 change the visit.** Until now they changed no visit. A visit whose A06 was
  not taken keeps the class it has until the next message that names one, such as an A08. The visit
  begins at the arrival, so a length of stay counted from its start has the hours in the emergency
  department in it.
- **A PV1-44 of 00:00 in an A01 or A06 can keep the place in the emergency department.** The message is
  then listed as `visit-place-differs`: send an A02. Ask your sender to leave PV1-44 empty when it does
  not know the hour.
- **Correct the class of a visit with an A08.** An A01 or A04 sent again with its old PV1-44 does not
  correct it.
- **An A06 that gives the visit a new number (MRG-5) is refused:** ask your sender whether it does
  that. An A06 under a new number without MRG opens a visit of its own, and the one before it stays
  open until its A03.
- **An A11 after an A06 is refused,** since it would withdraw the arrival too. Send an A07 for an
  admission that did not take place.
- **An `AA` can have new warnings:** a further doctor in one field of PV1, an event that changes
  no visit, and an order without a readable status.

### Erased and merged patients (0.0.47)

- An erasure in the CDR now takes [everything the bridge keeps of
  it](patient-numbers.md#an-erased-patient), App State and health links included. For what
  was erased before the upgrade the feed says nothing again, so you tell the bridge yourself with
  `ferrobridge forget`.
- A write to `Patient/<pseudonym>` asks the patient index who the patient is now. It is
  refused while the index does not answer. It is refused with `422` when the index knows
  nobody by the pseudonym, and when it names several and marks none as `old` ([After a
  merge](configuration.md#after-a-merge)).

### A patient who is stored already (0.0.47)

This concerns a client that sends `POST Patient`.

Earlier releases stored a second person for a patient the bridge had stored before, and then failed
with a `500`. From 0.0.47 the create is a `409` that names the `Patient`, and nothing is stored
([the answers](../integrate/fhir-facade.md#party-resources)). With `If-None-Exist` it is a `200` with
that one. Have the client compare the name and the date of birth before it uses it: a number that was
typed wrongly names somebody else.

After a create the CDR gave no answer to, the bridge looks for the patient itself, with the
`system_query` of [`[facade.party_search]`](configuration.md#facadeparty_search). Without one a person
has to look, and to settle an entry of the failures queue. The example there fits the shipped mappings.
Search a patient you know by `identifier=<system>|<number>` first: with a query that does not find
them, the bridge stores a second person. See to it that the CDR and any proxy before it end a request
within five minutes.

### New ids of the medicines of one order (0.0.47)

This concerns every client that keeps the id of a `MedicationRequest`, a `MedicationStatement` or a
`Medication` that comes from an order with several medicines. Orders of one medicine keep their ids.

Up to 0.0.46 that id was made of all the medicine held, so it was lost when the dose changed or the
medicine was stopped. A client that syncs by id then kept the old one as an active medicine. From
0.0.47 the id is made of [the medicine and its order](../integrate/fhir-facade.md#medicines-of-one-order)
and stays. Every id from before answers `404`.

- **Clients that keep ids:** read each id you keep. Take out every one that answers `404`, search the
  medicines of that patient again, and store the new ids. Do both in one step, so the list is never
  empty. A medicine that was stopped before the upgrade may still stand as active in a client: this is
  the moment to find it.
- **Clients that show a `MedicationRequest`:** it does not show that a medicine was stopped. Its `status`
  is `unknown` before and after ([#1401](https://github.com/FerroHEALTH/FerroBRIDGE/issues/1401)). A
  `MedicationStatement` does show it.
- **Clients that read `MedicationRequest.identifier`:** the medicines of an order of several no longer
  have the number of the order there, or the `uid` of its entry. The number is in `groupIdentifier`,
  which held the identifier of the composition up to 0.0.46. An order of several without a number still
  has the composition there in a prescription.
- **A FHIR server that FerroBRIDGE [sends to](../integrate/fhir-outbound.md):** with the next version of a
  composition the lane sends its medicines under the new ids and deletes the old ones. A server that
  refuses such a deletion shows the medicine twice, under the old and the new id, until somebody acts on
  the parked event.

### Laboratory reports with panels (0.0.47)

This is about the mapping sets `laboratory` and `annex-x`. A report with panels can be read back
over FHIR when this release or a later one stored it. One that an earlier release stored is still
refused, and the answer names its id. To make it readable, send the whole report again with `PUT` to
that id. A second `POST` stores another report and leaves the old one as it is. Until then, read the
report in the CDR, in the composition the answer names.

A document with two reports is refused in the same way, whichever release stored it, and the record
does not show the difference. Send a `PUT` only for an entry that is one report. A `PUT` that leaves out a
result the entry holds is refused, so it cannot take the report of another laboratory out of
the record.

With `annex-x`, a search for `Observation` still gives an organism, and no longer gives its
antibiotic results by themselves. The answer says how many it left out and names their
`DiagnosticReport`. An organism that has antibiotic results says so in a `note` and with the tag
`SUBSETTED`. A client that reads antibiotic results that way has to read the report
([Laboratory reports](../evaluate/laboratory-mapping.md#a-panel-and-its-results)).

This holds for the reports of an earlier release too, where an organism is found by its code. Any
other result of such a report with panels is given with a warning, since the record does not say
whether it belongs to another result.

### Stop every old replica (0.0.46)

Stop all replicas of the earlier release, back up the state store, and then start the first of
0.0.46. A replica of an earlier version cannot read what a newer one keeps of a visit, a death or a
laboratory result, nor what it claims for a letter, vaccinations or an allergy. Beside a new one it
answers `AR` to HL7 v2 messages about them, and it does not hold what it stores itself, so a
letter or a vaccination can be stored twice.

While no replica runs, your senders get no answer. A sender with a queue keeps its messages and
sends them once 0.0.46 is ready. Look first whether each of yours has one.

### Your own ADL 1.4 files (0.0.46)

This concerns you when `[mappings] templates` names a directory with `.adl` files.

From 0.0.46 the bridge also reads each of them in its ADL 2 form, to know which elements are
mandatory. A file that parses and does not convert ends the start of the operations, also when no
mapping uses it. A site that ran on an earlier release can stop for that reason. Run `ferrobridge mapping check`
of the new release against your configuration before you upgrade: it names each such file. Repair
the file or take it out of the directory.

### `If-None-Exist` on a person (0.0.46)

This concerns a client that sends `If-None-Exist` with the create of a `Patient`, a
`Practitioner`, a `PractitionerRole`, an `Organization` or a `RelatedPerson`.

Earlier releases ignored the header and stored the person. From 0.0.46 the bridge
[looks for the person first](../integrate/fhir-facade.md#party-resources), by `identifier` or
`_id`. What it cannot look for it refuses, and it then stores nothing:

- **No `[facade.party_search]` for the type:** a `400`. Configure the search before you upgrade.
- **A CDR that does not serve the
  [AQL demographic extension](configuration.md#facadeparty_search):** no search by `identifier` can
  run on it. Take the header out of the client. The bridge then does not look, as it never did.
- **A caller with the scope to create alone,** such as `Patient.c`: a `403`. Give it the scope to
  search too, such as `Patient.cs`.
- **A `RelatedPerson`:** always a `400`, since `[facade.party_search]` has no search for one. Take
  the header out.
- **A `name` in the header:** a `400`, since a name does not tell one person from another. Send
  `identifier=<system>|<value>`.

### Results, allergies and the CDR timeout (0.0.45)

Before the upgrade:

1. Stop every old replica before the new one starts, and back up the state store. 0.0.45 adds
   no migration, but a replica of 0.0.44 cannot read what the new one remembers of a visit, a
   death or a result, so the two do not run side by side here. To go back, restore the backup.
2. Set `[cdr.endpoint] timeout` to two minutes or less. With a longer one the server and
   `etl run` do not start. Give a slow query of the OMOP load a smaller `[etl] page_size`.
3. Give the bridge `system/composition-*.crud` when it stores laboratory results or allergies, so
   that a report or an allergy can be taken back ([the rights in the CDR](cdr-rights.md)).
4. When `[mappings] shipped` names the sets for HL7 v2 and not `annex-x`, add `hl7v2-allergy`.
   Get `ferrobridge_patient_summary.v1.1.0` into the CDR, and RxNorm or SNOMED CT into the
   terminology server ([allergies](hl7v2-face.md#allergies)).
5. Look which of your senders fill MSH-15 or MSH-16. They get
   [the acknowledgment they ask for](hl7v2-face.md#a-commit-acknowledgment), or none.
6. Let each FHIR client that reads the element of a refusal read `issue.expression` of the
   `OperationOutcome`. It stood in `issue.location`.

After it:

1. Run the whole `etl run` once, without `--resume` and `--since`. Rows of laboratory results
   that nothing says are final are left in place otherwise.
2. Look in the failures queue for `result-withdrawn`. Each names a result that a laboratory took
   back under 0.0.44 and that still stands, unless somebody corrected it. Let the laboratory
   send the withdrawal again.
3. When a laboratory sends an alternate code alone in OBX-3, a correction of a result from
   before the upgrade is stored beside it. Correct these by hand.

### New ids of laboratory results and specimens (0.0.45)

This concerns every client that keeps the id of an `Observation` or a `Specimen` of a laboratory
report. Up to 0.0.44 that id was made of the place in the report. When a new version of the report
lacked a result, or had one more before it, the id came to name another result.

From 0.0.45 the id is made of [what identifies the result or the
specimen](../integrate/fhir-facade.md#laboratory-results-and-specimens). Every id from before
answers `404`. FerroBRIDGE does not translate one to the other, because it cannot know which result
a client meant when it kept the id. That page also names the two cases in which an id can still come
to name another result of the same code and specimen, or another specimen.

- **Clients:** search for the results of the patient again and keep the new ids. Of several results
  of one code and specimen, such as three glucose values, a corrected one gets another id. The id of the
  report itself stays.
- **A FHIR server that FerroBRIDGE [sends to](../integrate/fhir-outbound.md):** nothing to do. With
  the next version of a report the lane sends its results under the new ids and deletes the old
  ones. Until then the server keeps the results it has, under their old ids.

### The patient definition (0.0.45)

This concerns you when you set `[cdr] demographic = true` with the set `annex-x`.

From 0.0.45 the bridge writes a `Patient` under `openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0`,
which FerroEHR loads itself, and reads the patients it wrote under `patient.v1.0.0` before.
A patient moves to the new definition with their next update. For another CDR, set
`[mappings] store_templates = true`, or write the files with
`ferrobridge mapping templates --directory templates annex-x` and upload them before you
upgrade. Leave `patient.v1.0.0` in the CDR: the patients under it need it.

A person who was registered in FerroEHR and again through the bridge is two parties, and now shows
twice in a search: compare the two.

A FerroEHR that still holds an earlier text of `patient.v3.0.0`, without the death, refuses a
patient who died, and you see its refusal. Upgrade FerroEHR first.

### Laboratory documents with one event too many (0.0.44)

This concerns you when you sent laboratory documents through `$toopenehr` with the
context `ferrobridge_eu_lab_composition.context` on 0.0.16 to 0.0.43, and the section of the
document had a code. HL7 v2 messages are not concerned.

Those releases stored the code of the section as an event of its own, which nobody sent. The
data of the laboratory is whole in the CDR, and you can still read it there. FerroBRIDGE
refuses a record with several events under that context, since it cannot know which event holds
the result.

1. List the compositions under `ferrobridge_laborbericht.v1.0.0` with an event that has a test
   name and no result. The list also names real panels whose results are still to come, so
   compare each one with the document it was made from.
2. For a document whose extra event is only the code of its section, convert the original again
   with 0.0.44 and store the result as a new version of the same composition.

### A key for the patient numbers (0.0.44)

From 0.0.44 the bridge keeps under which patient number each composition came in
([why, and for how long](patient-numbers.md)). It seals the numbers under a key of their
own, and the FHIR facade and the HL7 v2 face refuse to start without it. Before you
upgrade:

1. Make the key with `openssl rand -base64 32`, into a file only the bridge reads. Do not
   use a key of `[state.seal]`.
2. Name it in the configuration file:

   ```toml
   [[state.numbers.keys]]
   id = "2026-12"
   key_file = "/run/secrets/state_numbers_2026_12"
   ```

3. Back it up with the database of the state store. Without it the numbers cannot be read.

With the state store of the compose file, download the new `compose.yaml` and name the key
it makes, `key_file = "/run/state/numbers_key"`.

A composition stored before the upgrade has no number, and the bridge never guesses one.

### Patients who have died (0.0.44)

This is for a bridge that hands the patients of HL7 v2 senders on to a patient index.

After the upgrade, send an A31 or A08 with PID-5, PID-7, PID-8, PID-29 and PID-30 once
for every patient who has died, and with PID-24 and PID-25 when you use them.

The patient index is updated as a whole. From 0.0.44 the bridge remembers which death it
handed on, and sends it along with a later message that leaves PID-29 and PID-30 out. It
does not know what it handed on before the upgrade. Until a message states the death
again, an A08 without PID-29 and PID-30 makes the patient read as alive in the index, and
nobody is warned.

### Filling an OMOP database again (0.0.44)

Releases up to 0.0.43 wrote two kinds of wrong rows into an OMOP database. A result with
a bound, such as "< 5 mg/L", could stand there as exactly 5. A row could also say that
something happened to the patient which did not: an entry about someone else, a mean of an
interval, an action that was only planned. Upgrading changes no row that is already there.

| Your database was filled by | What to do |
|---|---|
| `etl run` of 0.0.43 | One full `etl run`, without `--resume` and without `--since`. It writes the rows of every composition again |
| `etl run` of 0.0.42 or earlier | Make the CDM and its bridge schema again, then a full `etl run` |
| `etl fhir` of any earlier release | Make the CDM and its bridge schema again, then `etl fhir` for each source |

1. Turn `[omop_incremental]` off until the full run is done. It reads only compositions
   that change, so it does not correct the others.
2. Back up the database.
3. To make it again, drop the schemas `[cdm] schema` and `[cdm] bridge_schema`, run
   `ferrobridge cdm init` and load the vocabulary with `ferrobridge vocab load`. This
   removes every row in them, also those another tool wrote, and people get new
   `person_id` values. Without this step, run `ferrobridge cdm init` once all the same.
4. Load the data and read the run report. It counts what was left out, by reason. A
   composition that is refused whole keeps the rows an earlier release wrote, so solve
   those refusals before you use the database.
5. Tell those who took data from the database before. Counts, means and cohorts can differ.

**Percentages in the CDR.** Releases 0.0.3 to 0.0.43 also lost the bound of a percentage
between FHIR and openEHR, both ways. A result of "< 5 %" that came in over FHIR or HL7 v2
is stored in the CDR as exactly 5 %. FerroBRIDGE cannot recognise such a value
afterwards: when a source sends bounded percentages, send those results again before you
fill the OMOP database. A percentage that was read over FHIR had lost its bound only in
the answer, so read it again.
