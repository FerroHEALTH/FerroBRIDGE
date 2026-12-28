<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Changelog
<!-- ANCHOR: book -->

All notable changes to this project are documented here.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Maintenance rule: every pull request that changes user-visible behaviour adds
one fragment under `changelog.d/` in the same PR (`changelog.d/README.md`)
and leaves **[Unreleased]** empty. Cutting a release assembles the fragments
into the version's section with `scripts/release/changelog.sh --assemble`,
and moves the link references on.

The architecture is recorded in `docs/architecture.md`, the output of the
research program on
[issue #1](https://github.com/FerroHEALTH/FerroBRIDGE/issues/1). Releases on
the 0.0.x line carry the repository, its gates, its documentation, a Linux
binary per architecture and a container image, each with provenance and an
SBOM you can verify (`SECURITY.md`); from 0.0.3 they also carry the library
crates on crates.io.

## [Unreleased]

## [0.0.47] - 2026-12-28

**Messages that hospital systems send every day, and that v0.0.46 refused, now end in the record:** a patient number with a name and an OID, a second number beside your own, a cancelled transfer, an INR without a unit, a test or an organism with the laboratory's own code, and a comment of several lines. The specimen that an order names itself is in the record too. And one result that a person has to look at no longer holds back the others of its message.

**This changes what an `AA` means. It can now say that one result of the message was not stored.** Read "Before you upgrade" to the end first. One step, the OID of your own hospital, has to be done while v0.0.46 still runs. Then look at "What to check in your records", since an upgrade corrects nothing that is already stored.

#### The six problems that v0.0.46 named

| What a sender sends | v0.0.46 | Now |
|---|---|---|
| A patient number whose authority has a name and an OID, `123^^^HOSPITAL&2.999.1.1&ISO` in PID-3 (#3658) | `AE` | Read by the OID. A name that you registered without that OID has to get it before the upgrade |
| A second number of an authority you did not register, such as an insurer (#3644) | `AE`, the registration included | `AA` with a warning. Your own number says who the patient is, and the other one is not stored |
| A cancelled transfer in the form of HL7 v2.5, `ADT^A12^ADT_A12` (#3643) | `AR` | `AA`, and the patient is back on the ward they never left |
| A number without a unit (OBX-6), such as an INR or a pH | `AE`, the other results were lost with it | `AA` with a warning. Stored as a text that says so, `2.4 (no unit given)`. Name the test in the source, and it is a number |
| A test with a code and no coding system, `K^Kalium` in OBX-3 or OBR-4 | `AE` | `AA` with a warning. Stored with its name, and the code as the sender's own |
| Several remark lines (`NTE`) under a result | Only the first was stored | Every line is stored, those under the order too |

#### What you will notice

**Laboratory results over HL7 v2**

- **One result that needs a person no longer holds back the others.** A final potassium that comes again with another value, without a correction, is not stored. The sodium beside it is. The sender gets `AA` with a warning at that OBX, and the failures queue lists the result with its reason. A laboratory that acts on `AE` alone does not see this.
- **A report says when a value is in dispute.** The value that stands is not touched. The report reads Partial, with a comment such as "the laboratory sent something else about Potassium, and it was not stored". Over FHIR the result has the same words as a `note`. The comment goes when the laboratory corrects or withdraws the test, or when a person dismisses the entry in the failures queue. That entry closes by itself in the first case.
- **Numbers without a unit.** No unit is made up. A query on numbers does not find such a text. Tests that have no unit, such as an INR, are named once in the source (`tests_without_unit`), and are then a number with the unit `1`. FerroBRIDGE lists for you which tests of a source came without one. When the unit comes later for the same number, it completes the result.
- **Codes of the laboratory itself.** A code without a coding system, or with `L`, stands under an address of its own for each sender. Until now the `K` of two laboratories under `L` was one code. You can name the system yourself (`test_code_system`), and a map on your terminology server that adds LOINC (`test_concept_map`).
- **Coded values and specimens without a coding system.** A culture that names its organism as `SA^S. aureus` was refused. It is stored with its name, and the code as the sender's own. A specimen type such as `LIQ^Liquor` keeps the name the laboratory gave it, where it was stored as "Liquid, Unspecified".
- **The specimen named in the order** (OBR-15) is stored, with its type, how it was taken and the body site. Until now it was lost without a word, so nobody could see whether a value was measured in blood or in urine. An `SPM` still goes first when both come. A specimen is known again in another spelling, with a name that was missing, and with or without `HL70487` behind its code, so an order sent again gives no second report.
- **A number written otherwise is the same number.** A report sent again with 5.40 in the place of 5.4 is no longer refused.

**Where a patient lies**

- A cancelled transfer is taken in the form of every HL7 version.
- **From the emergency department to the ward (A06), and back to outpatient (A07).** Both change the class and the place of the visit. They were refused. The visit stays one and begins at the arrival, so a length of stay counted from its start has the hours in the emergency department in it.
- **A visit without a clinician** has the sending system as its author. FerroEHR stores it when you give FerroBRIDGE a grant for that ([how](https://ferrobridge.eu/docs/operate/hl7v2-face.html#a-visit-that-names-no-clinician)).
- A cancelled admission (A11) after an A06 is refused, since it would take out the emergency visit too. An A07 says that the admission did not take place.
- After an undone merge a discharge or a cancel waits until the visit is moved. It was lost.

**Messages that come again, and two instances**

- **A message whose answer was lost** is taken when it comes again, also when another message stored a part of it meanwhile. It was answered `AR` each time, and a sender that keeps its order stopped there. FerroBRIDGE now looks in the CDR what the first delivery stored, and stores nothing twice.
- Two messages about one patient at two instances at one moment no longer leave a wrong death in the patient index.
- After an undone merge, a corrected result or a changed allergy waits for a person from the first moment. Until the hourly check had run, it was refused or could change that of the other person.

**Patients**

- **An erased patient (GDPR Art. 17).** When the CDR erases a record, everything FerroBRIDGE keeps of it goes too: ids, what messages told, entries in the failures queue, shared links. `ferrobridge forget` does it for a site without the change feed and for whoever was erased before.
- **One patient is one person.** Two creates of one `Patient` at the same moment, or one that was sent again after its answer was lost, stored two persons on one record. The second now gets a `409` that names the first.
- A write to the FHIR address of a merged patient goes to the record of the survivor.

**Problems, allergies and alerts over FHIR**

- **An illness that came back reads as active.** A `recurrence` beside an earlier date of resolution went out as an illness of the past. The date now stands in a note, and an update does not take it out.
- **An update keeps what the entry holds and no read shows**, such as the cause of a diagnosis that another application stored. It took that out without a word. Ask for `Prefer: return=OperationOutcome`, and the answer names what stays and what goes. The severity of a diagnosis stays too when it comes back unchanged. What a read does show goes when you leave it out, such as the number of the order of a medicine (`basedOn`). The answer now names that number.
- **A patient who was recorded as dead by mistake** reads as living after one update.
- A `transaction` can carry a `Device` or a `Medication` as an entry of its own.
- An allergy that is stored in words is told to the sender and listed, since the words can say "no known allergies".
- An alert whose status is in words now reaches a search.
- Somebody who changes a line that quotes the record is told that the value itself did not change.

**Medicines and reports over FHIR**

- **Medicines of one order keep their id** when the dose changes or one is stopped. A client that syncs by id kept a stopped medicine as an active one. All these ids change once with this release.
- **A laboratory report with panels can be read back.** A culture gives each organism with its own antibiotic results.
- **The measurements of an ECG and of a spirometry** are results of their report, each with its unit and time. They are `preliminary` until a person has judged the test.
- A number with more or fewer decimal places than the template asks, such as an FEV1 of 2.1 L, is stored as it was sent. Its whole report was refused.
- A corrected value reaches your other FHIR server also when that server answers a deletion with an error.

**Received documents and OMOP**

- A laboratory document that several persons signed is stored, with each of them. Authors that a document names by a relative reference are stored with their name, and procedures in a section inside another section are stored as data.
- `$toopenehr` refuses an observation, an alert, a device statement or an advance directive that does not stand, such as one entered in error, when the record has no place to say so.
- A first `etl run` with visits no longer breaks off, and names each visit it left out.

#### Before you upgrade

You need no newer FerroEHR, FerroPIX or FerroTERM than for v0.0.46: 6.0.0-rc17, 0.0.74 and 0.8.6. If you come from an earlier release, do first what [the page of v0.0.46](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.46) asks. [The upgrade page](https://ferrobridge.eu/docs/operate/upgrades.html#stop-every-older-replica-0047) has every step in one list, for the days before, the night and the days after. These are the ones that cannot be made good later:

1. **Put the OID beside a registered name, while v0.0.46 runs.** Look at one message of each sender. When PID-3 has a name and an OID, and the `NamingSystem` on your terminology server has the name and not the OID, add the OID there. v0.0.46 does not look at it. Without it, each message of that sender is answered `AR` and waits. Do not add the OID to `patient_domains`: every patient would be registered a second time ([an example](https://ferrobridge.eu/docs/operate/upgrades.html#an-authority-with-a-name-and-an-oid-0047)).
2. **Tell your laboratories that an `AA` can name a result that was not stored.** Ask them which test codes have no coding system, and which tests have no unit.
3. **Let your other systems read partial reports.** A system that takes only final reports does not see a report while one of its values is in dispute, also one that it showed before.
4. **Rights in the CDR.** The scopes stay those of v0.0.46. Three things can be missing:
   - Visits without a clinician need a `commit_composition` grant with the origin `device` in FerroEHR.
   - FerroBRIDGE now reads a CONTRIBUTION (`GET /ehr/{ehr_id}/contribution/{contribution_uid}`) when an answer was lost. A gateway that grants routes one by one needs a rule for it.
   - Laboratory results need `system/composition-*.crud`, as before. A dispute is a new version of the report, so without the `u` nobody sees it there.
5. **Stop every older instance, and back up the state store.** None may run beside the new one. This release has a migration: the first start takes longer on a large store, and v0.0.46 does not start on the store any more. On Kubernetes, give the pod a `startupProbe`, or it is killed while it migrates. To go back you need the backup.
6. **Erase nobody in the CDR until every instance runs v0.0.47.** An older one forgets only a part, and hears of the erasure once.
7. **Patients written over FHIR** (`[cdr] demographic` on): give `[facade.party_search]` a `system_query` for `Patient`, and try it on a patient you know. The example in the book has changed.

#### Directly after the upgrade

1. **Complete the source of each laboratory** before it sends again: `test_code_system` and `tests_without_unit`. v0.0.46 refuses these keys, so it cannot be done before. Pause the source before the upgrade, and open it with the new keys.
2. **Run `ferrobridge check`**, and do what it names.
3. **Read the failures queue every day from now on.** A correction or a withdrawal that is listed there was not made, although the answer was `AA`. The old value still stands.
4. **FHIR clients that keep ids** of medicines from an order with several: each of these ids answers `404`. Search again and take the old ones out in one step.
5. **Queries on the coding system `L`** find only what was stored before. Ask for both systems, or for the name of the test.
6. **Patients who were erased before this release:** run `ferrobridge forget` for each.

#### What to check in your records

- **Messages that were refused.** The failures queue of v0.0.46 lists each `AE` by its sender and message number. For the six cases above, let the sender send them again. Begin with registrations and cancelled transfers: a patient can still stand on a ward they never went to.
- **Comments of a laboratory**, stored by v0.0.46 or earlier: only the first line is there. The queue has one entry for each such sender, `segment-not-in-record` for `NTE`.
- **Patients admitted from the emergency department** whose A06 was refused: the visit keeps its old class until the next message that names one. An A08 corrects it.
- **Two persons on one health record**, with `[cdr] demographic` on: search each patient by number, and compare when two come back.
- **Illnesses that came back**, sent as `recurrence` with an earlier date of resolution: the date stands in the record without "Active". Send the status again.
- **Diagnoses changed over FHIR** by v0.0.46 or earlier can have lost their severity, or a cause that another application stored. The version before still holds it.
- **`$toopenehr`** made an observation, an alert, a device statement or an advance directive that was entered in error into one that stands. If you stored such compositions, compare them with the original.
- **Reports of laboratories that name the specimen in OBR-15** have no specimen type. A missing type does not mean blood. The same report sent again does not add it. Only a correction of the whole report (OBX-11 `C`) brings it, and that marks the report as corrected.
- **Letters sent as plain text** (OBX-2 `ED`, encoding `A`) since v0.0.44: a text with an `&` or a `^` that was not escaped, such as `&nbsp;` in HTML, was cut there under an `AA`. This release still does so (#3709). Compare the letters of such a sender with the source, and correct each one that is cut in the CDR. The same letter sent again under its number (TXA-12) is refused with `AE`. Let the sender use `Base64` from now on.
- **Received discharge reports** keep their diagnoses without a status: one that was resolved reads as one that is there now.
- **Reports with panels** that an earlier release stored cannot be read over FHIR. Send the whole report again with `PUT` to the id that the answer names. A second `POST` stores it twice.
- **Specimen types without a coding system** that have the letters of HL7 table 0487: earlier releases stored the name of the table and dropped that of the laboratory. Ask for specimens named "Liquid, Unspecified" and compare them with the source.

#### What a sender now gets another answer for

Tell the people who run your sending systems before you upgrade.

| Over HL7 v2 | The answer |
|---|---|
| A result that needs a person, beside others | `AA` with a warning at that OBX, where it was `AE`. The others are stored |
| The same result alone | `AE`, as before. The report in the record says that the value is in dispute |
| A number without a unit | `AA` with a warning, where it was `AE`. No warning once the source names the test |
| A test code without a coding system | `AA` with a warning, where it was `AE`. No warning once the source names the system |
| A coded value or a specimen type without a coding system | `AA` with a warning at the field |
| A specimen in OBR-15 that says more than the stored report, or gives another name for a code that the terminology server knows in HL7 table 0487 | `AA` with a warning: the report keeps the type it has |
| A part of OBR-15 that is not stored, or an OBR-15 that names another specimen than the `SPM` | `AA` with a warning |
| A culture that may hold two organisms and does not say which result is of which | `AA` with a warning at the OBR, where it had none. It is stored as before |
| A second line of a remark, or a remark under an order | `AA` without a warning: it is stored |
| A second patient number of an unknown authority | `AA` with a warning at its place in PID-3, where it was `AE` |
| A name and an OID, of which you registered the name alone | `AR` until the OID is registered. The answer names the entry to add |
| An OID in `patient_domains` that is sent without its type `ISO`, beside a name registered for another system | `AE` |
| A merge (A40, A47) whose two numbers are of different authorities, or are one number | `AE`, nobody is merged |
| A cancelled transfer as `ADT^A12^ADT_A12` | `AA`, where it was `AR` |
| An A06 or an A07 | `AA`, where it was `AE`. An A06 that gives the visit a new number (MRG-5) is refused |
| An A06 or an A07 whose MRG-1 names another patient number | `AA` with a warning: nobody is merged. Send an A40 |
| An A11 after an A06 | `AE`: send an A07 |
| A discharge or a cancel after an undone merge, while the visit stands in the other record | `AR`: it waits |
| Two messages about one patient at one moment, when the second waits longer than ten seconds | `AR`: send it again |
| A further doctor in PV1-7, PV1-8 or PV1-9 | `AA` with a warning. The visit holds the first |
| An allergy in words with a severity or a reaction | `AA` with a warning |
| A message that takes something out of the record that no read shows | `AA` with a warning that names it |

| Over FHIR | The answer |
|---|---|
| A create of a `Patient` who is stored already | `409` that names them, where it was a `500` and a second person. `200` with `If-None-Exist` |
| A write to `Patient/<pseudonym>` that the patient index does not know | `422`. While the index does not answer, `502` or `503` |
| An id of a medicine from an order of several, from before | `404` |
| A search for `Observation` with `annex-x` that finds antibiotic results | The organism alone. A warning counts the others and names their report |
| A `PUT` of a report that leaves out results the entry holds of another report | Refused |
| `$toopenehr` of an entry that does not stand | `422` with the name of the element |
| An update that may be about two parts of one entry | `422`, nothing is saved |
| An update that takes something out of the record | `200` as before. With `Prefer: return=OperationOutcome` the answer names what went and what stays |

#### What is known and not repaired yet

Compare your senders with this list before you connect one.

**HL7 v2: a message is refused**

- **A laboratory result that names no clinician** (OBX-16, OBR-16, ORC-12) is refused whole, with `AE` (#3645). Let the sender fill in OBR-16. For an analyser, set `origin` to `device` in the source.
- **A report that comes as a PDF inside a result message** (OBX-2 `ED`) is not stored (#3072). A letter with a PDF (`MDM^T02`) is.
- **A line feed after each segment** is answered `AR`, "segment 2 has no valid segment id" (#3647). HL7 v2 ends a segment with a carriage return alone.
- **A culture that groups antibiotic results by organism** (OBX-4, OBR-26) is refused when one test stands in two groups (#3228).
- **A culture with two organisms whose results do not say in OBX-4 which organism they are of** is stored as one list, as in v0.0.46. The record says nothing of it: it does not show which antibiotic result belongs to which organism. The laboratory now gets a warning in the `AA`, but [not for every such culture](https://ferrobridge.eu/docs/operate/hl7v2-face.html#results-that-belong-together). A correction of one can take the place of both. So read such a culture at the laboratory (#3228).
- **A result for a patient who is not registered yet** is refused, and the sender has to send it again after the registration (#3075).
- An A06 that gives the visit a new number (MRG-5) is refused, and the emergency visit stays open (#3580).
- The route of a vaccination is stored in the words of the FHIR code, `Injection, subcutaneous` for `SC^Subcutaan`, and not in those of the sender (#3648). The meaning is the same.
- **A patient number with a blank behind it**, `10 ^^^HOSPITAL`, registers a second patient beside `10` (#3687). Ask each sender whether its numbers have blanks.

**HL7 v2: something is not in the record, or not as you expect**

- **A letter sent as plain text** (`MDM^T02`, OBX-2 `ED`, encoding `A`) is stored only up to the first `&` or `^` that its sender did not escape, and the answer is `AA` (#3709). `Potassium&nbsp;5.4` is stored as `Potassium`. Let the sender use `Base64`, or escape its separators (`\T\`, `\S\`).
- **A report that comes as one OBX for each line** is stored as that many results with one name (#3646).
- **Two specimens of one order with the same code count as one** when the first has `HL70487` behind the code, the terminology server knows that code in HL7 table 0487, and neither has a specimen number (SPM-2): `LIQ&Ascites` after `LIQ&Liquor&HL70487`. The results can then stand in one report under the name of the table, and the `AA` warns of it (#3692). Let the laboratory send SPM-2.
- An order with an `SPM` can show a second specimen that has a time and no type. It is the same sample (#3690).
- A laboratory that writes the specimen in OBR-15 as `BLD^Whole blood^HL70070` is shown as `BLD` alone, and with a system of its own there, such as `99LAB`, that stands as the collection method (#3689). Let it send `BLD&Whole blood&HL70487`.
- A diagnosis (`DG1`) is not stored. The sender is told (#3406).
- A field that FerroBRIDGE does not compare with the record can be lost without a warning (#3131). [The list](https://ferrobridge.eu/docs/operate/hl7v2-face.html#what-the-record-does-not-hold) says which ones it compares.
- An allergy in a visit message without a clinician can be refused by a FerroEHR, and then stands in the failures queue and not in the record (#3575).
- A value in dispute still reads as final when another result of the same refused message could not be read (#3611).
- An antibiogram that comes in a later message than its held organism is stored beside the organism that stands (#3566).
- Within the first hour after an undone merge, a new version of a letter or a corrected vaccination can change that of the other person (#3606).
- Dismissing an entry `allergy-stored-in-words` settles these words for every later patient. Leave it open when they say that there is no allergy (#3600).
- A number that a sender gives as text (`ST`) without a unit stays that text, and nothing says that the unit is missing (#3055).
- A test named in `tests_without_unit` by mistake looks right in the record (#3654). Ask the laboratory before you name one.
- A correction of a result that comes under another number of the same patient than the result did is refused (#3596). Let the laboratory send it under the first number.
- A visit can stand twice after two faults at once (#3638). Two devices that v0.0.44 stored as one result are still one (#3552).
- A report that is taken back as a whole leaves no word for somebody who opens the record (#3464). A sender that deletes an allergy is not told when a second one still stands (#3562).
- A time in OBR-22 that does not exist is left out, and nobody is told (#3483).
- The time of an admission from the emergency department is kept with the message and is no data in the record (#3595).

**FHIR**

- **A `MedicationRequest` does not show that a medicine was stopped.** Its `status` is `unknown` (#1401). A `MedicationStatement` shows it.
- A laboratory report with a value that FHIR has no form for, such as a bleeding time as a duration, cannot be read (#3239). Read it in the CDR.
- An update can lose the normal range or the term mapping of a value, and no answer says so (#3597).
- An alert that is recorded as refuted, and is sent back, is stored as resolved (#3579).
- A laboratory result has one id in a search and another beside its report (#3397). The id of a report can come to name another one when an entry before it is removed (#3463).
- **A result that states another time than its report** gets the time of the report in the record (#3694). Send results of different times in reports of their own.
- An update of a medicine may take out structured directions that another application stored, without a word (#3676). When you replace a medicine by another one, do not send the order number of the first, also when the answer advises it (#3697).
- A record that the patient or a relative composed cannot be read (#3667).
- A report without a time of its own is refused when its panels state different times (#3506).
- A prescription with several dose steps is refused (#3287).
- "No known medication" or "no known problems" in words is stored as a medicine or a problem (#3641). "None known" has no place in the record yet (#3405).
- An allergy without a coded clinical status stands in the text of the patient summary, and not as an entry for software (#3420).
- The official example documents of HL7 Europe for laboratory reports are mostly refused, since their sections name the results and not the report (#3628). A received imaging report loses its key images, its PDF and its status, and a discharge report the date a condition began, without a word (#3629, #3630, #3631).
- `$toopenehr` does not refuse a report, a visit, a care plan or a specimen that does not stand (#3599). Check its status before you store what it returns.

**Only with `[cdr] demographic` on** (off by default)

- Two creates of one professional or organisation at the same moment can store two (#3557).
- A death that the record calls unknown is given without `deceased[x]` (#3501), and a merged patient looks like one in use in a search (#3498).

[What works today](https://ferrobridge.eu/docs/evaluate/what-works-today.html) says what works from the release as it is, and how each lane was tested.

### Added

- **A source names its tests without a unit** (`tests_without_unit`), such as an INR, by code and coding system. A number of one with an empty OBX-6 is then a quantity with the UCUM unit `1`, found by a query on numbers, and a `valueQuantity` as FHIR, without a warning. A unit the sender does give stands. The shipped settings name no test (#3055).
- `GET /operator/sources/{id}/tests-without-unit` lists the tests of a source that came without a unit, by code and without a value or a patient, 500 at most (#3055).
- `ferrobridge-hl7v2`: `Parsed::with_unwritten` and `Inbound::with_unwritten` read a field its sender left out with a value the receiver knows (#3055).
- **A patient who is admitted from the emergency department (A06), or becomes an outpatient again
  (A07), changes class and place in the record.** The visit stays one and begins at the arrival,
  whatever order the messages come in and however often PV1-44 repeats the time of admission. That
  time and its corrections stand in the audit of the visit, and the sender is told. A length of stay
  counted from the start includes the hours in the emergency department. What is entered after a
  downtime counts from when it happened, so a transfer of before the admission moves nobody. A
  discharge (A03) is refused only when it lies before an arrival or an admission whose time a message
  states. One before a time of entry (EVN-2) is taken, and listed as `visit-begins-at-its-end` (#3247).
- The report of an electrocardiogram and of a spirometry holds the measurements. Each global value of the ECG (rates, PR,
  QRS, QT, QTc with its algorithm, RR and the axes) and each finding is a result of its own, with its unit, its code
  and its time. So is each volume, flow, pressure and ratio of a spirometry, with the predicted value, the share of it
  and the kind of test beside it. A predicted value is never given as a normal range. A measurement is `final` only
  when a person has judged the test, and `preliminary` otherwise. The technical quality of an ECG, the remark of either
  test and the name of its event, such as one after a drug, stand in the `note` of each measurement (#3249).
- A measurement of a received ECG or spirometry report is stored only when it stands: one that was withdrawn, that is of
  another time than its report, or that is `preliminary` in a report a person concluded is left out, and the answer
  names it (#3249).
- What a received ECG or spirometry says in the `note` of a measurement, such as reversed leads or a drug that was given
  before, is stored in the comment of the event, each text once, and goes out again with every measurement of it. A
  measurement whose note has no words to store is left out and named (#3249).
- Two numbers of one code in one received ECG or spirometry report whose notes differ, such as an FEV1 before and one
  after a bronchodilator, are both left out and named, since the record has one comment for all of them. A write of
  such a report through the FHIR API is refused by name, as is one whose note has no words. Send a report for each
  moment (#3249).
- A percentage in the record goes out with the UCUM code `%` beside its unit, and a received one is read by its code
  first, so a program knows it for a percentage (#3249).
- A name that a mapping writes into the record is stored where the template is an ADL 2 one too; such a write was refused
  (#3249).

### Changed

- A received laboratory document that several persons wrote is stored. The author who attests it is the composer of the
  composition, or else the first one, and each other person takes part in its context with the function `author`. The
  answer names who is not the composer, and the document reads back with all of its authors. Each of them who has no
  address states the type `Practitioner`, so another system can take the document in as it is. A patient or a relative
  without an address who wrote beside a professional is named as not stored, because the record keeps a name and not who
  that is (#3291).
- An allergy of an HL7 v2 message that is stored for its severity or reaction, while its allergen is in words or in a
  code the terminology server does not know, is now told to the sender and listed in the failures queue as
  `allergy-stored-in-words`. The words can say "no known allergies". There is one entry for each sender and allergen,
  and dismissing it settles those words for every later patient. So dismiss it only when the words name an allergen,
  and leave it open when they say that there is none (#3509).
- An allergen that is nothing but words, `^Penicillin` in an HL7 v2 message or a `coding` with a `display` alone over
  FHIR, is stored as those words. It was refused, and an HL7 v2 message was stored without that allergy (#3509).
- One laboratory result that needs a person no longer holds back the other results of its message. Those are stored, the refused one is not, and the record keeps what it held of that test. The sender gets `AA` with a warning (`W`) at that OBX, which says that only a part of the message is stored, and the failures queue lists the result with its reason. Before, the whole message was answered `AE` and none of it was stored. Read these entries every day: a correction that is listed there was not made, although the answer is `AA` (#3549).
- This also holds for a result with a value and no status, one that contradicts its status, one whose value cannot be stored, and one whose time (OBX-14) is none. When the record holds nothing of that test, it stands by its name as Registered, without a value and with a comment that says so, and the report is Partial. The right result takes its place and closes the entry (#3549).
- What means something only with the held result is held back with it, such as the antibiogram of an organism: the results after it in its group (OBX-4), the orders about it (OBR-26, OBR-29), and the results of its order without an OBX-4. A number, and an `S`, `I` or `R`, holds back no other result of its group (#3549).
- A message is still refused whole when its fault is of the whole message, when an order has no filler number (OBR-3), or when the bridge keeps no failures queue (#3549).

### Fixed

- **A number without a unit no longer refuses its message.** An INR or a pH with an empty OBX-6 was answered `AE`, and every other result of the message was lost with it. It is now stored as a text that says so, `2.4 (no unit given)`, with its reference range in words and its flag, and the `AA` carries a warning at its OBX-6. No unit is made up, so a query on numbers does not find it. As FHIR it reads as a `valueString` (#3055).
- One result the mapping cannot convert no longer refuses its message either, when the message has others. It is held back alone, named at its OBX in the `AA` and listed in the failures queue as `value-lost`, with the reason the mapping gives and no value (#3055).
- A withdrawal (OBX-11 `D`, `W`) that names a number with its unit finds the same number that was stored without one (#3055).
- `fhirconnect`: `EngineError::Referenced` says that the resource at a reference was refused, and `EngineError::referenced` returns the references on the way to it. `EngineError::without_value` and `LensError::without_value` say why a run refused without the value it refused (#3055).
- **A test without a coding system no longer refuses its report.** Many laboratories send their own code and a name (`K^Kalium` in OBX-3, `CHEM^Chemie` in OBR-4), and the whole report was answered `AE`. It is now stored with the name as its text and the code under a coding system of that sender, `https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/` with MSH-3 and MSH-4 behind it, and the `AA` carries one warning that names these fields. The code is never taken for LOINC or for the code of another sender (#3056).
- An MLLP source can name that coding system (`test_code_system`) and the concept map on the terminology server that translates its codes (`test_concept_map`). The code of the map then comes first and the sender's own stays beside it. A correction still finds a result that was stored before the map (#3056).
- A code with the system `L`, HL7's name for a local code (table 0396), stands under its sender in the same way, and the map reads it. Before, it stood under `L` for all senders alike, so the same code of two laboratories was one. A query on `L` finds the results of before the upgrade alone (#3056).
- When the terminology server does not take the question for that map, such as for a map it does not hold, the `AA` says so in words of its own and the failures queue has one entry for the source (`test-map-unanswered`) (#3056).
- **A write to the FHIR address of a merged patient goes to the survivor's record.** Where
  `Patient/<id>` is the pseudonym itself (no `Patient` party context), the bridge kept writing
  into the EHR of the merged person. It now asks the patient index which pseudonym the person has,
  in each request, so after an undone merge the address stands for its own person again. FerroPIX
  answers this from v0.0.74. A write is refused with `422` when the index knows nobody by the
  pseudonym, and when it names several and marks none as `old`, since the bridge cannot tell who
  survived (#3092).
- **What the bridge holds of an erased patient goes with the record (GDPR Art. 17).** When the CDR
  reports over its change feed that it erased a composition or an EHR, the bridge removed only the
  patient numbers. It now also removes the ids and identifiers of the resources, whose EHR it was,
  what HL7 v2 messages told of the visits, results, letters, vaccinations and allergies, the
  claims of messages and the entries in the failures queue. What is known of a death and the patient
  events go when the patient index deletes the patient. The migration builds indexes over the identity
  map, so the first start after the upgrade takes longer on a large store. The book has the order of an
  erasure, and what stays (#3139).
- **`ferrobridge forget` removes what the bridge holds of one erased EHR, composition or patient.** It
  is for a deployment that does not follow the change feed, for a restored backup, and for what was
  erased before this release. It asks the CDR or the patient index first and stops while they still
  hold the record. It also stops when the CDR holds no other EHR of the bridge, since it may then
  be the wrong CDR. It says what it removes, removes it with `--confirm`, and records who asked and why (#3139).
- **An order or an appointment whose status cannot be read is no longer left out without a word.**
  Where a mapping of your own stores orders or appointments, a message sent for one is refused at
  the field of the status. Beside a result, the result is stored and the `AA` names the order that
  is not, and the failures queue lists it as `status-not-translated` (#3174).
- **A first `etl run` with visits no longer breaks off.** With `[etl.visits]` and `[cdm]
  person_policy = "existing"`, the run into an empty CDM stopped at the first visit, since no
  person was written yet, and so did every run after it. The visits now follow the person. A
  composition that is read before the one that writes its person is read again in the same run
  and no longer refused. A visit whose person has no source is not written: the report of the
  run lists it (#3190).
- **A second doctor in one field of a visit is named to the sender.** A visit holds the first
  doctor of PV1-7, PV1-8 and PV1-9, and any further one was lost without a word. The `AA` now
  names its place, and the visit keeps the segment as it was sent. An event that changes no visit
  here, such as a planned admission (A05), now says so too (#3195).
- `$toopenehr` no longer stores an observation, an alert, a device statement or an advance directive as one that
  stands when its status says something else, such as `entered-in-error`, and the mapping has no place for that. It
  answers `422` and names the element, as it did for a medicine and a diagnosis. The same holds for an illness or an
  allergy that is over, and for a status in words or in a code of another system, unless a code of FHIR beside it
  says that the entry stands. One laboratory result with the status `unknown` refuses its report (#3216).
- An observation that was `amended` or `corrected` after it was final is now stored where the mapping has no place for
  that status, by `$toopenehr` and by the FHIR facade, which refused it. A warning at `Observation.status` asks the
  sender to replace the earlier result (#3216).
- A received discharge report stores the `clinicalStatus` of a diagnosis, so one that is resolved, inactive or in
  remission no longer reads as one that is there now. A report stored by an earlier release keeps its diagnoses
  without their status (#3216).
- A received prescription or dispense names each element that is not stored, in the outcome and in the feeder audit
  of the composition (#3216).
- **The laboratory is warned when a culture may hold results of more than one organism and nothing ties a result to its organism.** Such a culture was stored as one list and answered with a plain `AA`. It is still stored as one list, and the answer now has a warning (`W`) at the order. The record itself does not say so, and a correction of one result can still take the place of both, so read such a culture at the laboratory. The warning comes when one antibiotic is answered twice in an order, or when one test has two codes beside an antibiotic. The book says which cultures it does not see (#3228).
- A number whose decimal places the template does not admit is stored as it was sent, without a `precision`, where the
  whole document or message was refused. An FEV1 of 2.1 L, where the archetype asks three places, and a heart rate of
  72.5 per minute, where it asks none, are stored so. Nothing is rounded. A number whose places the template admits
  keeps its `precision` (#3249).
- **A visit that names no clinician has the system that sent it as its author.** Set
  `device_identifier_issuer` in the source and give the bridge a `device` grant in FerroEHR for
  the same issuer, and FerroEHR stores such a visit too (#3258).
- **An update over FHIR keeps what the entry holds and no read shows**, such as the cause of a diagnosis that another
  application stored. The update wrote the entry without it, and the answer said nothing. With
  `Prefer: return=OperationOutcome` the answer now names in one line what stays beside a change, so that somebody can
  check it. A resource that is sent back as it was read changes none of it.
  It also names what goes: all that was said of a reaction that is taken out, of a diagnosis or a medicine that is
  replaced by another one, and the old amount of a day beside a new dosage. Only an update that may be about two parts
  of one entry is refused, with `422`, and nothing is saved (#3262).
- An update of a `MedicationStatement` that leaves out `basedOn` names the number of the order that it takes out, and a
  `basedOn` that only names the record it was read from is no longer stored as the number of the order (#3262).
- **After an undone merge a change waits from the first moment.** Until the hourly check had
  listed a result, its correction was refused as one of another patient, and a changed allergy
  could change that of the other person. Both now wait for a person, under the
  number of either patient. A correction under the number
  of the record's own patient no longer waits where the result belongs to both (#3391).
- A corrected value reaches the other FHIR server also when that server answers a deletion in the same event with a
  `5xx`. The outgoing lane stayed at that event and the corrected value waited with it. The deletion is tried again and
  then set aside for a person, by the name of the resource that stays there. A server that is down as a whole, or that
  can be read but not written during maintenance, still leaves the event to be sent again (#3399).
- Each medicine of an openEHR order that has several keeps its FHIR id when its dose is changed or it is stopped. The
  id was made of all the medicine held, so a client that syncs by id got a new resource and kept a stopped medicine as
  an active one. The id is now made of the medicine and the number of its order. **After the upgrade:** every id of
  such a medicine from before answers `404`, so clients search again; the upgrade page says more. Orders of one
  medicine keep their ids (#3415).
- The medicines of one order no longer share one `MedicationRequest.identifier`. The number of the order is in
  `groupIdentifier`, in a prescription and in a discharge report, and in `basedOn.identifier` of a
  `MedicationStatement`, which says that it names a `MedicationRequest`. A `groupIdentifier` that comes in with a
  prescription is stored and given back. A prescription that is read and sent back unchanged gets no number (#3415).
- A discharge report says in the dosage when a medicine is planned to stop (`boundsPeriod.end`). The date was left out
  (#3415).
- **Two messages about one patient at two instances of FerroBRIDGE at one moment no longer leave
  a wrong death in the patient index.** An A08 without PID-30 beside an A03 that states the death
  could both be read before either was written, and the index lost the death. The second message now
  waits for the first, whichever instance takes it. One that waited longer than ten seconds is
  answered `AR`, with an `ERR` that says so, and the sender sends it again (#3427).
- A section inside another section of a received document is read like any section. A discharge report that lists its
  procedures under the medical history lost them as data, and only the original document held them (#3468).
- A person a document names by a relative reference, such as `Practitioner/12`, is stored with the name and the
  identifier the document states for them. The record held an address on this FerroBRIDGE, where that person is not,
  and no name (#3476).
- A document by a person and a device is stored with the person as its composer, and the answer names the device as not
  stored (#3374) (#3476).
- An alert whose status is in words, or in a code of another terminology, now reaches a FHIR client. It was left out
  of a search. It has no `status` code, and the words of the record stand in an extension and in the narrative
  (#3477).
- The narrative of an alert the record calls refuted says so. Its `status` is `inactive`, as for one that is over
  (#3477).
- A laboratory report with panels can be read back over FHIR (`laboratory` and `annex-x`, #3489). Each panel is an `Observation` whose `hasMember` lists its results. An organism is the value of its `Observation`, with its own status, and lists its own antibiotic results, never those of another. Where the record does not say which result of a group is the organism, the answer says so. The status of a panel without a value is not stored and reads as `unknown`. A report with panels that was stored before this release is still refused: send the whole report again with `PUT` to the id the answer names. A document with two reports is refused too, and the answer says that the entry may hold more than one report. A `PUT` of one report that would take results of another out of the record is refused.
- **Changed:** with `annex-x`, a search for `Observation` no longer gives an antibiotic result without its organism. Two results for one antibiotic, one resistant and one susceptible, did not say which organism each was about. The organism itself is still found. Where it has antibiotic results, a search and a read by its id say so in a `note` and with the tag `SUBSETTED`, and name the report. A search also warns, and says how many results it left out. For a report that an earlier release stored, any other result of a report with panels is given with a warning, since it may belong to another one (#3489).
- A susceptibility result of which the record does not name the organism, such as one of a susceptibility panel without a value, says so: a search warns, a read of it or of its report carries the tag `SUBSETTED`, and `$tofhir` names it in its outcome. The result is known by its interpretation, such as `S`, `I` or `R`. A MIC without an interpretation is not recognised (#3571) (#3489).
- With the set `laboratory`, a document (`Composition`) with panels keeps them when it is read back, and stores them as a report does (#3489).
- A report whose organism and antibiotic results are both `contained` in it is stored. It was refused, because the reference from one contained resource to another was not followed (#3489).
- A patient recorded as dead by mistake reads as living after one update with `deceasedBoolean` `false`, and an
  approximate date of death is made exact in one update. Both were refused when the record also held who told of the
  death or an approximate date. Who told of a death goes with it, and so does an approximate date,
  and the answer names both (#3500).
- A laboratory result that a mapping of your own puts where FerroBRIDGE does not find it again is listed in the failures queue, as `result-not-found-again`. When the same result comes once more and stands twice, the queue lists it as `result-stands-twice` and names both compositions, once for each order and test. Before, only the sender was told (#3548).
- **A message whose answer was lost is taken when it is sent again, also after another message
  stored a part of it.** It was answered `AR` each time, so a sender that keeps its order stopped
  at that message. The bridge now finds in the CDR what the first delivery stored, stores nothing
  again and answers `AA`. When a composition of it stands beside one of another message, the
  sender is warned at MSH-10 and the failures queue lists it as `may-stand-twice`. That holds for
  a visit alone too, which was taken without a word before and could then no longer be cancelled.
  What the first delivery did not store so is told at its field and listed as
  `left-out-at-first-delivery`, `differs-from-first-delivery` or `visit-not-withdrawn` (#3550).
- One patient is stored as one person, whatever creates arrive. Two creates of one patient at the same moment, at one
  replica or at several, and a create that was sent again because its answer was lost, stored two persons on one
  health record. The second one now stores nobody: it is a `409` that names the `Patient`, or a `200` with the one that
  exists when it carries an `If-None-Exist` that finds them. Compare the name and the date of birth before you use that
  one (#3551).
- After a create that the CDR gave no answer to, the next create of that patient first asks the CDR for the number, when
  `[facade.party_search]` has a `system_query` for `Patient`. Otherwise a person has to look: the failures queue lists
  the create as `a-create-got-no-answer`. The answers say that clinical data can be sent meanwhile (#3551).
- A create goes on to its end when the client hangs up, so a patient is not left without the record of who they are
  (#3551).
- A patient who was deleted can be stored again. The create stored the person and then failed with a `500` (#3551).
- A day of resolution or remission that stands beside a problem that is active, relapsed or recurrent, or beside a
  refuted diagnosis, is now quoted in a note: "date of resolution in the record: 2004-05-10". FHIR has no place for it
  there, so it was not given, and the next update of anything took it out of the record without a word. It now stays.
  When such a problem gets the status `inactive`, `remission` or `resolved`, or its status is left out,
  that earlier day goes and the answer names it (#3554).
- When the record says in words how an illness stands, such as "Relapsed", and an update ends that illness, the
  answer now says that the earlier date of resolution stays, and that another day goes in `abatementDateTime` (#3554).
- A person who changes a line that quotes the record, such as "verificationStatus in the record: Refuted", is told that
  the line is stored as a comment and that the value stays in the record. The answer said nothing of it (#3555).
- A problem that a client sends as a `recurrence` is stored as Active with the occurrence Recurrence. It was stored as
  the occurrence alone, so beside an earlier date of resolution an illness that came back read as one of the past. The
  date now stays in the record, and a note quotes it (#3559).
- A `transaction` can carry a `Device` or a `Medication` as an entry of its own beside the statement that refers to it.
  It is stored with that statement, and what the record does not hold of it is named in the answer. The whole
  `transaction` was refused with "no loaded mapping answers for Device" (#3561).
- A laboratory report now says that a value is in dispute. When another result of a test is refused and waits for a person, the report reads Partial and a comment names the test: "the laboratory sent something else about Potassium, and it was not stored. What this report says of it may not hold. Ask the laboratory." The value that stands is not touched, and no value is in the comment. Before, the report read Final and complete, and only the failures queue knew of it. A refused result with the same value and another comment, range or method stays in the queue alone (#3564).
- The comment goes, and the report is Final or Corrected again, when the laboratory settles the test or a person dismisses the entry. The entry of a refused result closes by itself when a later message corrects or withdraws that test, or brings the final result of one that was not final, so you no longer close it by hand (#3565) (#3564).
- An entry stays open when its report could not be changed. `POST /operator/failures/dismiss` answers `report-not-reached` when the CDR did not answer, and `report-changed` when somebody else changed that report in the CDR (#3564).
- An `Observation` whose value is in dispute says so in its `note` when a client reads or finds it without its report. Its status stays the one the laboratory gave (#3564).
- A system that reads only final reports does not see a report while one of its values is in dispute. Let it read partial reports too (#3564).
- The same number written otherwise, such as 5.40 for 5.4, is no other value, so a report that is sent again so is no longer refused. The unit has to be written the same or have the same UCUM code (#3564).
- The FHIR facade gives the comments of an HL7 v2 laboratory report in the extension `http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.note`, since a `DiagnosticReport` of FHIR R4 has no note (#3564).
- **The cancel of an admission (A11) no longer withdraws the emergency visit it came from.** After an
  A06 the A11 is refused, and the sender is told to send an A07 for an admission that did not take
  place (#3577).
- **A discharge or a cancel is no longer lost after an undone merge.** While the visit stands in the
  record of the other person, the message is answered `AR`, so its sender keeps it and sends it
  again. The number of the other person changes nothing of the visit. Once somebody moved the visit, the
  message is taken, a cancel too (#3578).
- A laboratory report also says that a value is in dispute when the message with the other result is refused whole, as when that result comes alone. The answer stays `AE` and says that the report is marked. The failures queue lists the result and not the message, so the entry closes when the laboratory settles the test or a person dismisses it. A message that is refused for another reason, such as another patient's result, marks no report (#3581).
- **What the bridge keeps for apps and shared links goes with an erased patient too.** The SMART App
  State, the launch Tasks and the SMART Health Links of a patient stayed after the CDR erased the
  record. They now go with the EHR or the `Patient` party they are kept for, and a link that was
  shared answers no more. Its end is in the audit trail, as `erased` (#3584).
- **An entry of the failures queue whose move stopped half way can no longer be dismissed.** After
  *Leave it here* the move could not be ended any more. The entry now stays open, and *Move* ends it (#3590).
- **The acknowledgment of an HL7 v2 message names what the message took out of the record and no read shows**, such as
  the comment of another application on a death that is taken back. It is an `ERR` of severity `W` beside the `AA`,
  which said nothing of it. The day the entry was last updated is not named: every change takes it out (#3598).
- An update of a diagnosis over FHIR that sends the severity back as it was read keeps it in the record. Every update
  took it out, also one that changed only the onset (#3609).
- **Every line of a laboratory's comment is stored.** Of several `NTE` below a result only the first was, and the others got a warning. The comment now has every line in its order, with an empty `NTE` as an empty line, also as FHIR (#3642).
- The `NTE` below an order (OBR) are stored too, as the comment of its report. Before, the sender was told that they are not in the record (#3642).
- The words of a test that gives no result (OBX-11 `X`) stand below the comment of that test and no longer beside it (#3642).
- The lines of a comment that are not from the laboratory follow a line that says so, "From the orderer:" (NTE-2 `P`) or "From another system:" (`O`). Any other code there, and another kind of comment than a remark (NTE-4 other than `RE`), is stored with a warning that names that field (#3642).
- A message that brings a part of an order adds its remark on the order to the one that stands and takes none away. Only a message with the whole order that changes it replaces the remark, and the `AA` says which of the two happened (#3642).
- `ferrobridge-hl7v2`: `map::remark::lines` returns the lines of a comment (NTE-3), with its formatting commands as line breaks (#3642).
- A cancelled transfer (ADT A12) of HL7 v2.5 and later is taken, so the patient is back on the ward they never left.
  Those versions name its structure `ADT_A12`, which was answered `AR`; the name of v2.4, `ADT_A09`, is taken too, in
  every version. The answer to a message the bridge has no map for says not to send it again (#3643).
- A message whose PID-3 has a number of an insurer, a register or another hospital beside your own is taken. The number
  in the `patient_domains` of the source says who the patient is. A number of an authority nobody registered is not
  stored, is asked of nobody and is named to the sender in a warning. A merge (A40) with such numbers merges the two
  numbers of your own authority, and never those of two authorities or a number and itself. With no number of a known
  authority the message is refused as before, and the answer says what to set (#3644).
- **A unit that comes later for the same number completes it**, in a new version of the report and without a correction. The same number without its unit leaves the one with a unit as it stands, and the `AA` says so at OBX-6. Both were held back for a person. Another number, range, flag or method still needs OBX-11 `C` (#3651).
- A patient number whose authority has a name and an OID, as most hospital systems send it
  (`123^^^HOSPITAL&2.999.1.1&ISO`), is read by the OID, so the name no longer has to be registered. The same holds
  for the numbers of a merge, a visit, an order and a clinician. An OID whose type is not `ISO` is told in a warning.
  **Before you upgrade, read the upgrade notes when your terminology server has a `NamingSystem` for such a name:**
  without the OID in it, the messages of that sender are answered `AR` and wait (#3658).
- **A coded result or a specimen type without a coding system no longer refuses its report or loses its code or its name.** A culture that names its organism as `SA^S. aureus` (OBX-5) was answered `AE`, and the code of a specimen type (SPM-4) without a system was left out beside its name. Both are now stored with the name as the text and the code under the address of the sender, and the `AA` has a warning at each such field, until the source names a `test_code_system`. Nothing is read from such a code, so an `S` or a `POS` stays the word that was sent. A specimen type is a code of HL7 table 0487 only when the message names that table: `LIQ^Liquor`, also with a system such as `99LAB`, was stored as "Liquid, Unspecified", and its own name was gone. `X^Name` and `X^Name^L` are one value and one specimen type (#3659).
- An assigning authority whose universal id is written as the whole `urn:oid:` or `urn:uuid:` of a patient domain, as a
  UUID in capitals or with blanks around the id, is read as that domain. When the name beside it is registered for another system, the message is
  refused, so a number is never taken for one of another hospital. An A06 or A07 whose MRG-1 names another patient
  number is answered with a warning that nobody was merged (#3668, #3673).
- **The type, the collection method and the body site of the specimen are in the record when the order names them (OBR-15).** An order without an `SPM` segment, as older laboratories send it, lost them without a word, so nobody could see whether a value was measured in blood or in urine. The name the laboratory sends is shown and its code stands under the sender, as for SPM-4. An `SPM` goes before OBR-15, and an order that contradicts it has a warning, as has each part of OBR-15 that is not stored. A report that an earlier release stored is known again and not stored twice; it gets its specimen type with a correction (OBX-11 `C`) that holds the whole report. Another spelling of the name of a specimen type (`Liquor`, `liquor`), here and in SPM-4, is the same specimen, so an order that is sent again gives no second report. So is a type that says more than it did: a name beside the code, or HL7 table 0487 as its system, and one that leaves the table out again. Under a code that the terminology server knows in that table the code alone counts: the report keeps the name of the table, and the `AA` says that the name of the laboratory is not stored. A report without a specimen type says nothing about the specimen, so do not read it as blood (#3669).
- **A fax or a pager number no longer says that its code could not be translated.** The kind of a
  telephone number is read for what the number is and for how it is used. A kind that one of the two
  took is no longer noted on the other as a code without a translation, and a kind that neither took
  is noted once. The same holds for the type of an allergy (#3671).

## [0.0.46] - 2026-12-28

**A result that a laboratory takes back now leaves the record.** So does a report of which every result is taken back. Until now FerroBRIDGE refused such a message, and the wrong value stood in the record until somebody corrected it by hand.

This release repairs faults that could put a wrong fact before a doctor: about results, about where a patient lies, about allergies, deaths and vaccinations. Read "Before you upgrade" to the end first. Then look at "What to check in your records", since an upgrade corrects nothing that is already stored.

v0.0.45 was tagged and never published, since the release lane stopped at the list of components of the server (SBOM). v0.0.46 brings all of it. This page is written for whoever comes from v0.0.44, and nobody needs the page of v0.0.45. The list at the end holds what came after v0.0.45; every change before it is [in the changelog of v0.0.45](https://ferrobridge.eu/docs/changelog.html#0045---2026-12-28).

#### What you will notice

**Laboratory results over HL7 v2**

- **Taken back (OBX-11 `D` or `W`).** The result goes from its report in a new version, and the versions before stay readable. The `AA` says so, and the failures queue lists it as `result-taken-back`, so that somebody can tell whoever acted on the value. When the message does not say for certain which result it means, or somebody changed the report in the CDR, the answer is `AE`, the result still stands, and the reason says what to do. When the record holds an earlier copy of the same result, the `AA` says that it still stands, and the failures queue lists it as `withdrawn-copy-stands`.
- **An empty correction no longer wipes a value.** A correction without its value took the old value out of the record. It is refused now, and the old value stands. To delete a value on purpose, a laboratory sends `""` in OBX-5.
- **A final result without a value** was stored without a word. The sender and the failures queue are told.
- **A verified value changes only with a correction** (OBX-11 `C`). In a result of several parts, a value the laboratory had verified could change without one. That is refused now. Of a result with several values, one final value for the whole is still stored, and when it leaves a verified part out, the sender and the failures queue are told.
- **A test that failed has no value (OBX-11 `X`).** Words such as "HAEMOLYSED" or "3+ haemolysis" stand as the comment of a cancelled test, and no longer as its value. A number beside the `X` contradicts it, so that message is refused.
- **An older message does not win from "no result".** A final value that is dated before the `X` and arrives after it took its place without a word. It is refused now, and a person asks the laboratory which of the two holds.
- **Two devices with one test in one message (OBX-18) are two results.** A correction or a cancellation of one took the value of the other out as well. It changes its own device alone now. A message that names no device while two stand is refused.
- **A preliminary value that the laboratory deletes** (`""` in OBX-5) goes from the current record. It stayed until now.
- **"Pending" no longer holds back a report.** One pending test with a word in its value refused the final results beside it. They are stored now.
- **Two tests that have only an alternate code** were taken for one, so a correction of the potassium could take the place of the sodium. They are two.

**Where a patient lies**

- An admission that is sent again after a transfer, or after an update that named another ward, brought the patient back to the admission ward. The patient stays where the later message put them, and the message is listed for a person when the two differ.
- Two messages of the same minute are taken in the order they were made, also when they arrive the other way round.

**Allergies**

- An allergy in an HL7 v2 message (`AL1`, `IAM`) is stored and goes out over FHIR. It was in no record before. An allergy that a later list leaves out stays, and one that a clinician changed is never overwritten: a person is told of both. An allergy never holds back the visit it came with: when it cannot be stored or changed, the rest of the message is stored, and a person is asked to look. Only when the CDR or the terminology server does not answer, or when another message of the same patient is still being stored, does the sender get `AR`, and sends the whole message again.
- Two instances that take one new allergy at the same moment store it once. When nobody knows whether an earlier message with the same allergy was stored, it is stored, and the failures queue lists it as `may-stand-twice`: compare the two.
- An allergy whose onset was recorded as a duration or an interval made the whole search and the patient summary fail. Both work now.
- "No known devices" is no longer stored as a device over FHIR, nor "no known allergies" as a problem.
- An allergy sent over FHIR with words alone, such as "Penicillin" or "NKDA", is stored as before. The answer now warns that software which checks a prescription does not recognise it.

**Problems and allergies changed over FHIR**

- What the record says in words and FHIR has no code for goes out in a note. When a program sent the entry back without that note, the words left the record: a refuted allergy then stood as a certain one, and an illness that ended in 2004 as one that may still be there. They stay now, until somebody sends another status or date. The answer names what a new status replaces.

**A patient who died**

- A cancelled discharge without a visit number took back the death that another discharge had stated. The death stays, and a person is asked to look.
- With `[cdr] demographic` on, which is off by default, a `Patient` who had died was stored and given out as living. The death is now kept in both directions.

**Patients written over FHIR** (only with `[cdr] demographic` on, which is off by default)

- In v0.0.44 every new `Patient` with a `gender` was refused with `422`, and so was every update of one whose record holds a sex. Both work now. Send again what was refused.
- A patient registered in FerroEHR was not found (`404`). They are found, read and changed now, also when their number has no type. Somebody who was registered in FerroEHR and once more through FerroBRIDGE shows twice in a search: compare the two.
- `If-None-Exist` on a new person was ignored without a word. FerroBRIDGE now looks for the person first, by `identifier` or `_id`, and answers with the one who is there.
- One person whom the CDR does not let the caller see ended a whole search. The search gives the others, and warns that this is not all there is, so that nobody registers that person again.
- A birth date that another application stored under a name of its own, such as "Geboortedatum", can be corrected.
- A temporary address that the record names in words goes out as temporary.
- A `Patient` without a name is still refused, and the answer now says that the name is missing.

**Vaccinations**

- A vaccination or a letter could be stored twice when the answer of the CDR got lost, when two instances took it at one moment, or when two senders wrote the number of a new patient in two ways. It is stored once.
- A second dose of the same lot was lost when the list also held a corrected one. After a merge that was undone, a list stored a moved vaccination again. Both are repaired.
- One impossible date in a list of old vaccinations no longer refuses the whole list.
- A message that waits for an earlier one says for which, by its sender and MSH-10. If that one never comes again, dismiss its entry in the failures queue, and the next ones are stored when they are sent again.

**Searches and batches over FHIR**

- One entry that cannot be given as one resource failed a whole search with `500`. The search gives the others and names that entry in a warning. **An application that shows a list has to show that warning**, since the list is not complete.
- The id of a result or a specimen could come to name another test after a report changed. It no longer does.
- A result of a report that was entered in error went out as `final` with `annex-x` and `laboratory`. It goes out as `entered-in-error`.
- A result with several values went out with the reference range of another one. It goes out with its own.
- **Each entry of a `batch` is now taken as the same request on its own**, with the same rights and refusals. Creating a `Patient`, a `Practitioner`, a `PractitionerRole`, a `RelatedPerson` or an `Organization` answered `404` there, and so did an access directive (`Consent`), a `DocumentReference`, a `List`, an `Endpoint` and the history of a person. Deleting a person answered `405`. With `[facade.consent]` and `annex-x`, a search for `Consent` in a `batch` gave the advance directives alone, without a word about the access directives. It gives both.
- A `DELETE` of a person with `If-Match` deleted them also when somebody had changed them since. It answers `412`.
- A search for the consents of a merged person answered one of the two records. It answers both.

**Setting up, and OMOP**

- **`ferrobridge check`** asks the CDR, the patient index, the terminology server, the state store and the OMOP database whether each has what the bridge needs, and says what to do for each thing that is missing. It changes nothing ([how](https://ferrobridge.eu/docs/operate/configuration.html#checking-the-whole-set-up)).
- **The OMOP load runs from the compose file**, with the published OMOCL library in the image. You bring the vocabulary of Athena ([the steps](https://ferrobridge.eu/docs/integrate/omop-etl.html#a-first-load-step-by-step)). When you name files of your own in `[mappings] omocl`, those run alone, as before.
- A run says how many records it left out, and why. The Overview of the console opens again after a run that was broken off.

#### Before you upgrade

You need no newer FerroEHR, FerroPIX or FerroTERM than for v0.0.44: 6.0.0-rc17, 0.0.74 and 0.8.6. If you come from a release before v0.0.44, do first what [its page](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.44) asks.

1. **Back up the state store, and stop every old instance before the new one starts.** Do not replace them one by one this time. This release has no migration, but an old instance cannot read what the new one remembers of a visit, a death, a result, a letter, a vaccination or an allergy. Beside a new one it refuses messages, and it can store something a second time. To go back to v0.0.44 you need the backup.
2. **`[cdr.endpoint] timeout`** is two minutes at most. With a longer one neither the server nor `etl run` starts. When a query of the OMOP load needs longer, give `[etl]` a smaller `page_size`.
3. **The right to delete.** When your CDR has its sign-in on, laboratory results and allergies need `system/composition-*.crud`. Without the `d`, a report cannot be taken back as a whole ([the rights of each lane](https://ferrobridge.eu/docs/operate/cdr-rights.html)).
4. **Allergies.**
   - They are stored by themselves when `[mappings]` names nothing, or when it names `annex-x`. When you name the sets for HL7 v2 without `annex-x`, add `hl7v2-allergy`. Never name both: the bridge does not start with the two.
   - The template `ferrobridge_patient_summary.v1.1.0` has to be in the CDR. `[mappings] store_templates = true` puts it there. Without it the rest of the message is stored, and the sender has to state the allergy again later, in a new message.
   - An allergy that has a code alone, with no severity and no reaction, is stored only when your terminology server knows the code. Load RxNorm or SNOMED CT, whichever your senders use. Otherwise each of these goes to a person.
5. **Senders that fill MSH-15 or MSH-16** get the acknowledgment they ask for: `CA`, `CE` or `CR`, or none at all. Look at what your senders fill in there. One that asks for no answer is not told of a refusal, so you need a `[state]` database and somebody who reads the failures queue.
6. **A source with `^^` as its facility** keeps working. The next time you change it, leave `sending_facility` out.
7. **FHIR clients that read which element was refused** find it in `issue.expression` of the `OperationOutcome`, and no longer in `issue.location`, which FHIR R4 deprecates. A warning has it there too. `issue.location` still names a search parameter or the `fullUrl` of an entry. Change these clients together with the upgrade.
8. **Archetype files of your own in ADL 1.4** (`.adl`, in a directory that `[mappings] templates` names): run `ferrobridge mapping check` of the new release against your configuration. A file that does not convert to ADL 2 now keeps the operations from starting, also when no mapping uses it ([more](https://ferrobridge.eu/docs/operate/upgrades.html#your-own-adl-14-files-0046)).
9. **Patients in the CDR** (`[cdr] demographic = true`):
   - With `annex-x`, patients are written under `patient.v3.0.0`, which FerroEHR 6.0.0-rc17 holds. For another CDR, load it first. Leave `patient.v1.0.0` where it is ([how](https://ferrobridge.eu/docs/operate/upgrades.html#the-patient-definition-0045)).
   - A client that sends `If-None-Exist` with a person needs `[facade.party_search]` for that type, and the scope to search. Without them the create is refused ([what to do](https://ferrobridge.eu/docs/operate/upgrades.html#if-none-exist-on-a-person-0046)).

#### Directly after the upgrade

1. **Run `ferrobridge check`** with the configuration of the server, and do what it names.
2. **OMOP: run `ferrobridge etl run` once whole**, without `--resume` and `--since`. Results that nothing says are final were written as if they were, and so were results of a cancelled test. The full run leaves them out and counts them by reason. If your system writes no status, or one of its own, those results are gone from `MEASUREMENT` until it writes one of the archetype.
3. **FHIR clients that keep ids** of an `Observation` or a `Specimen` of a laboratory report: each of these ids answers `404`. Search again ([more](https://ferrobridge.eu/docs/operate/upgrades.html#new-ids-of-laboratory-results-and-specimens-0045)). The id of the report stays.
4. **Failures.** An entry of a refused message closes by itself when the same message is sent again and taken. Older entries do not: dismiss them once the message is in the record.
5. **The warning about a death on every discharge** ends when you load a `ConceptMap` of your discharge codes (PV1-36) into the terminology server ([how](https://ferrobridge.eu/docs/operate/hl7v2-face.html#which-discharge-disposition-is-a-death)). Without one, every such discharge still asks a person to look.

#### What to check in your records

- **Results that were taken back under v0.0.44.** The failures queue has them as `result-withdrawn`. Each still stands unless somebody corrected it by hand. Ask the laboratory to send the withdrawal again. A report that v0.0.44 itself corrected or completed is refused as `withdrawal-changed-since`: correct that one by hand.
- **Corrected results without a value** whose earlier version has one: v0.0.44 took the value out when the correction left it empty.
- **Cancelled results with a value.** v0.0.44 kept what stood beside an `X`. When the laboratory sends the `X` again, the value goes.
- **Laboratories that send one test from two devices in one message** (OBX-18): look for reports in which that test had two values and has one since a correction. The version before holds the other.
- **Laboratories that send only an alternate code in OBX-3** (`^^^2823-3^Potassium^LN`): compare their results of v0.0.44 with the source. A correction of such a result does not find the earlier one and is stored beside it, so correct these by hand.
- **Dates known to the year or the month alone** (`19500101^Y`): v0.0.44 stored 1 January 1950.
- **Vaccinations** that stand twice, and lists of v0.0.44 with a correction and two doses of one lot.
- **Patients who died**, with `[cdr] demographic` on, from v0.0.30 to v0.0.44: find them in the sending system and send them again.
- **Laboratory reports without a time of their own through `$toopenehr`**, up to v0.0.44: every result got the time of the last one. Results inside a culture of the deeper shape were dropped without a word.

#### What a sender now gets another answer for

Tell the people who run your sending systems before you upgrade.

| Over HL7 v2 | The answer |
|---|---|
| A result taken back (OBX-11 `D` or `W`) | `AA`, where it was `AE` |
| A correction or a final result that leaves out the value the record holds | `AE`, the old value stands |
| A verified part of a result that changes without `C` | `AE`, the old value stands |
| A test that gave no result (`X`), over a final value | `AE`. Send `C` with `""` first, and then `X` |
| `X` with a number in OBX-5 | `AE`, nothing of the message is stored |
| `X` with words in OBX-5 | `AA` with a warning. The words are stored as a comment |
| A final value dated before an `X` that stands | `AE`. When the value holds, send it with `C` |
| A final result without a value, after an `X` | `AA` with a warning. The test stays cancelled |
| A correction or an `X` without its device, while two devices have the test | `AE`, the answer names where each device stands |
| An `X` of one device, while another has the value | `AE`. Send the message without this result |
| A final value over one that is verified, with an empty line that is not verified beside it | `AE`, the old value stands |
| A pending result with a word in OBX-5, such as "pending" | `AA` with a warning. The word is not stored |
| A range or a flag (OBX-7, OBX-8) of a result without a value | `AA` with a warning. They are not stored |
| A report without its status (OBR-25) | `AE`, naming OBR-25 |
| FerroBRIDGE cannot read its own store, or the same message is still being stored | `AR`, where it was `AE`: send it again |
| A vaccination that differs from one that waits to be moved after an undone merge | A warning, or `AR` when the message brings nothing else |

| Over FHIR | The answer |
|---|---|
| A `BodyStructure` or a `Specimen` created on its own | `422` before the CDR is asked |
| "No known devices", or a `Condition` that says there is no allergy | `422` |
| A stay with an end and no start, under the profile of an HL7 v2 visit too | `422` |
| A report without a time whose results state different times, or some a time and some none | Refused. Send `effective[x]` of the report |
| A panel entered in error or cancelled, with a result that is neither | Refused. Send the status of each result |
| A culture whose organisms list a panel of their own, as the example of HL7 Europe does | Refused by name |
| An update that would make a result or a specimen another one | `422` |
| A create of a person with `If-None-Exist` (`[cdr] demographic`) | `200` with the one who exists, `412` for several, `403` for one the caller may not see, `400` when FerroBRIDGE cannot look |
| A person with an address or a number that has ended, where the record stores it (`[cdr] demographic`) | `422`: leave it out |
| An update that takes the end off such an address (`[cdr] demographic`) | `422`, with what to do |
| A `DELETE` of a person who has a health record (`[cdr] demographic`) | `409` |
| A `DELETE` of a person with an `If-Match` of an older version (`[cdr] demographic`) | `412` |
| A search that finds only persons the caller may not see | `403` that says so, and not an empty answer |

#### What is known and not repaired yet

**HL7 v2**

- A diagnosis (`DG1`) is not stored. The sender is told (#3406).
- **One result that a person has to look at holds back the good ones beside it.** The whole message gets `AE`, so a new sodium waits for the potassium that is in dispute (#3549). Until then the report in the record goes on reading as final, and nothing in it shows the dispute (#3564). Read the failures queue every day, and let the laboratory send the message without the result in question.
- **A message whose answer was lost**, while another connection stored a part of it, can be answered `AR` each time it is sent. A sender that keeps its order stops there: skip that message by hand, and compare the record. When the lost message opened a visit and a later one arrives over another connection, the visit can stand twice, and nobody is told (#3550). Send all messages of one sender over one connection.
- With two or more instances, two messages about one patient can leave a wrong death in the patient index (#3427). Send all messages of one sender to one instance to rule it out.
- Two devices that v0.0.44 stored from one message are still one result. A correction from the first takes the place of both values, and nobody is told; one from the second is refused (#3552).
- When a mapping of your own puts a result where FerroBRIDGE does not find it again, the test can stand twice. The sender is told, and the failures queue is not (#3548).
- "No known allergies" in words or in a code the terminology server does not know, with a severity or a reaction beside it, is stored as an allergy, with both to be read. Nobody is asked to look (#3509).
- A sender that deletes an allergy is not told when a second one, listed as `may-stand-twice`, still stands (#3562).
- A report that is taken back as a whole leaves no word for somebody who opens the record. The sender and the failures queue have it (#3464).
- A time in OBR-22 that does not exist is left out, and nobody is told (#3483).
- A visit without a clinician is refused by a CDR that asks for one, such as FerroEHR. The answer names EVN-5 and PV1-7 (#3258). An A06, which makes an admission of an emergency visit, is refused (#3247).

**FHIR**

- **An illness that came back can read as one of the past.** A `Condition` with `clinicalStatus` `recurrence` and an earlier date of resolution goes out as `inactive` with that date (#3559). Leave the date out for such an illness.
- The day of an earlier resolution or remission, beside a problem that is active or relapsed, leaves the record at the next update, and nobody is told (#3554). The version before still holds it.
- Somebody who changes the line in which FerroBRIDGE quotes the record, such as "verificationStatus in the record: Refuted", changes nothing in the record. The line is stored as a comment, and the answer does not say so (#3555). Send the status itself.
- An alert whose status stands in words does not reach a search (#3477). An allergy without a coded clinical status stands in the text of the patient summary, and not as an entry for software (#3420).
- An update can lose a part inside the entry that no mapping reads (#3262). The version before still holds it.
- A laboratory record with panels is stored, and cannot be read back over FHIR (#3489). A report without a time of its own is refused when its panels state different times. v0.0.44 stored it (#3506).
- A laboratory result has one id in a search and another beside its report (#3397). The id of a report is still made of its place in the composition (#3463).
- The medicines of one order carry no identifier that lasts, so a client that syncs can keep a stopped one. Search again each time (#3415).
- A `transaction` with a `Device` as an entry of its own is refused as a whole, by name (#3561).
- `$toopenehr` does not refuse an `Observation`, a `Flag` or a device statement that was entered in error, when its mapping has no place for the status (#3216). An author named by a relative reference is stored without the name (#3476). Procedures in a section inside another section are not stored as procedures (#3468).
- The outgoing FHIR lane stays at one event while the other server answers a deletion with a `5xx`, and the corrected value waits with it (#3399).
- "None known" still has no place in the record (#3405).

**Only with `[cdr] demographic` on** (off by default)

- Two creates of one patient at the same moment, or one that is sent again after its answer was lost, can store two persons on one health record, also with `If-None-Exist` (#3551). The same goes for a professional or an organisation (#3557). Search first, and send a create once.
- A death that the record calls unknown is given without `deceased[x]`, which most systems take for a living person, and no answer says so. Read it in the CDR (#3501).
- A merged patient looks like one in use in a search and a history. A read says it (#3498).

[What works today](https://ferrobridge.eu/docs/evaluate/what-works-today.html) says what works from the release as it is, and how each lane was tested.

### Added

- **server:** `ferrobridge check` asks the CDR, the patient index, the terminology server, the state
  store and the OMOP database of your configuration whether each has what the bridge needs, and says
  what to do for each thing that is missing. It changes nothing (#3079).
- **operator API:** a mapping file of a shipped set is named with its set, as in
  `shipped/hl7v2-laboratory/…`, so `GET /operator/state` says which sets are in use (#3079).
- **hl7v2:** the refusal of a result that names no clinician says how a device is named as the
  sender, whose results need none (#3079).
- **etl:** the OMOP load runs from the compose file, with no mapping file to find.
  The published OMOCL library ships with FerroBRIDGE, unchanged and with its
  licence, and `etl run` uses it when you name no OMOCL file. `[mappings]
  shipped_omocl` chooses the sets, and a file of your own at the same path takes
  the place of a shipped one. The new `etl` profile holds the job, and the book
  shows every step from an empty folder to the first rows. A run that wrote
  nothing because no person has a year of birth now opens with that and names the
  setting (#3096).
- The page of an ETL run, its report and `GET /operator/etl/runs/{run_id}` say how many
  records the run left out and why (#3110).

### Changed

- When a mapping set does not load, the server's start names every diagnostic, each with its file, line and code. Before, the facade named the first one and how many there were (#3285).
- **A message that waits for an earlier one says for which.** The answer
  `an-earlier-message-is-not-finished` names the earlier message by its sender and MSH-10, and the
  failures queue lists that message once, however many wait for it. If it never comes again,
  dismiss the entry: the next ones are stored when they are sent again, and the history of the
  entry says who dismissed it and why. Each document, vaccination or allergy that may stand twice
  for it is stored with a warning, and the queue lists its composition as `may-stand-twice`. A
  message the CDR never answers, however often it is sent, is listed too, as
  `an-earlier-message-gets-no-answer` (#3512).
- **Replicas no longer need equal clocks to agree when an earlier message is given up.** The state
  store says how long ago it came (#3512).
- An allergy whose allergen is in words alone, such as "NKDA", is stored as before, and the answer now warns of it: a
  program that counts allergies cannot tell such words from an allergy, and a check of a prescription against
  allergies does not recognise them. A `coding` with a `display` and no code counts as words. A create, an update, a
  `transaction` and `$validate` each say so (#3513).

### Fixed

- A value that FerroBRIDGE quotes in a note, since FHIR has no code for it, now stays in the record when an update
  leaves the note out or changes the line. An application that shows no notes took such values out without a word: a
  refuted allergy then stood as one that nobody doubts, and an illness that ended in 2004 as one that may still be
  there. Another status or another date in its own element still replaces the value, and a new `clinicalStatus`
  `active` takes the date of resolution out and names it in the answer (#3497).
- A quoted value with a line break is recognised when the note comes back, and is no longer stored as a comment
  (#3497).
- **The findings section of a European imaging document shows what qualifies the findings.** The
  comment, the confounding factors ("patient moved"), the imaging quality and its description
  stood on the `DiagnosticReport` alone. Each now stands in the findings section under its own
  name. A report with a qualifier and no findings still says that it has no text for them (#3504).
- **`$toopenehr` names what the record does not take of a laboratory result.** The `performer`,
  the `specimen`, each `component` and the `dataAbsentReason` of a result were left out without a
  word, and so were the `method` and `issued` of a panel without a value. The answer names each as
  not stored, for a report alone and in a document, with the sets `laboratory` and `annex-x` (#3505).
- **`etl run` leaves out every result of a laboratory test that was cancelled.** A result that
  said itself that it was final still wrote a row to `MEASUREMENT`, although its test was
  cancelled (Overall test status). It is counted in the report of the run as "the laboratory
  test was cancelled". Run the whole ETL once after the upgrade, without `--resume` and
  `--since`, since rows of unchanged compositions stay as they are otherwise (#3510).
- **A new patient whose number two senders write in two ways gets a vaccination once.** When the
  answer of the CDR to the first sender was lost, the second one could store the same dose again
  without a warning. A message now holds the record of the patient too, as soon as there is one (#3511).
- An address that the record calls "Temporary accommodation" in words, without the code, is given with the `use`
  `temp`. It read as a permanent address (#3515).
- An update that takes the end out of the `period` of an address or a number, because it holds again, is refused with
  what to do, also when the program fills in the `use` `home`, and for a mobile number, whose `use` the bridge gives
  itself. It was answered `200` while the record kept the end, so the next reader saw an address that is over (#3515).
- When the record holds the same address twice, once ended and once current, an update that leaves out one of the two
  is refused with what to do. It could take out the current one (#3515).
- An address or a telephone number whose `period` is over is refused for a professional, a professional's role, an
  organisation and a related person too, as it is for a patient, where a mapping stores the address or the number. It
  was stored as the current one. `$validate` says the same (#3516).
- When an update gives a problem another `clinicalStatus` or `verificationStatus`, the answer names each part of the
  record in words that the new status took the place of, such as the episodicity, also when the update did not send the
  note with those words back. The words went without a remark (#3520).
- A status that is sent back as it was read keeps those words, also when the note is not sent back (#3520).
- The reference range (OBX-7) and the flag (OBX-8) of a result without a value (OBX-11 `X`, or `""` in OBX-5) are no longer stored, so a test without a value does not stand as critically high. The `AA` names the fields (#3522).
- A final result that deletes its value (`""` in OBX-5) and is dated (MSH-7) before a preliminary value no longer takes that newer value away (#3522).
- A laboratory that deletes a preliminary value (OBX-11 `P`, `R`, `S` or `I` with `""` in OBX-5) now takes it out of the current record. The value stayed, and the `AA` only named the line. The result stands without a value until its final one comes, the version before keeps the old value, and the `AA` says so at OBX-5. A final value, or one with a verified part, still needs a correction (OBX-11 `C`) (#3522).
- A test that gives no result (OBX-11 `X`) never has a value in the record. Words in OBX-5, such as "HAEMOLYSED", are stored as the comment of the test, which stands as Cancelled, and the `AA` says so at OBX-5. So are words that begin with a number, such as "3+ haemolysis", and words of a test that is set up as a number (OBX-2 `NM`). A number in OBX-5 contradicts the `X`: the message is refused with `AE`, nothing of it is stored, and the failures queue lists it as `result-absent-with-value`. Both were stored as Cancelled with that value when the record held nothing or a pending result. **How to look:** a result with the status Cancelled and a value in the CDR. When the laboratory sends the `X` again, the value goes (#3523).
- A final value that arrives late, and is dated (MSH-7) before the message that says that the test gives no result (OBX-11 `X`), no longer takes its place without a word. It is refused with `AE` and listed as `result-already-final`, so a person asks the laboratory which of the two holds (#3524).
- When a mapping of your own puts a result where FerroBRIDGE does not find it again, a later final result with another value, or an `X`, for the same time and specimen is now refused with `AE` and `correction-original-unfound`. It was stored beside the first, so one measurement showed two final values. One that does not speak against the first, such as the same value once more, is still stored beside it, and the `AA` now says that the test stands twice (#3525).
- When two devices (OBX-18) measure one test and only one of them has a value, the empty final line of the other is now named in the `AA` and listed as `result-without-value`. The text says that the value of the first device stands, and that the other one names itself in OBX-18 when it sends its own (#3526).
- An empty final line is no longer named as a result without a value when another line of the same result has the value and only one of the two lines has the code of the test, the other its name alone (#3527).
- A final result without a value (`""` or nothing in OBX-5) no longer takes the place of a test that gave no result (OBX-11 `X`). The result stays Cancelled, so the record still says why there is no value, and the `AA` says so at OBX-5. A comment (NTE) of that final result is stored with it when the record holds none, since it can say why (#3528).
- A search for persons no longer ends when the CDR refuses the caller one of the persons that match. The search gives
  the others, and one warning that this is not all there is, so that nobody registers the shielded person a second
  time. When it has nobody to give at all, it is a `403` that says the same, since a program would take an empty answer
  for "not known here". Neither says who it is. This holds where the bridge calls the CDR on behalf of the caller. A
  refusal of the bridge's own credential still fails the search (#3529).
- **A new allergy that two replicas take at the same moment is stored once.** Two messages of
  one patient on two connections could store it twice, and the second one was known to nobody:
  a later change or deletion (IAM) reached one of the two. When an earlier message with the same
  allergen got no answer and nobody knows whether it is stored, the allergy is stored: the sender
  is warned, and the failures queue lists its composition as `may-stand-twice`. When the CDR holds
  the earlier message, the visit is stored and the allergy is not, and the queue lists it as
  `allergy-awaits-earlier-message` until the record says what the message says (#3536).
- The birth date of a patient, or another element the definition allows once, can be corrected over FHIR when an
  application stored it under a name of its own, such as "Geboortedatum". The update answered `422` (#3538).
- In a site's own archetype file in ADL 1.4, an element that states no occurrence is mandatory, as that language says.
  The bridge took it as optional. A file that cannot be read in the ADL 2 form a CDR stores now ends the start of the
  operations and is named, also when no mapping uses it. Run `ferrobridge mapping check` before you upgrade (#3539).
- An entry of a `batch` Bundle is now processed as the same request on its own in every case. The deletion of a
  person, a professional or an organisation answered `405` in a batch, and its history `404`. SMART App State
  (`Basic`) and SMART launch requests (`Task`) were not found there at all. Each has the scope check, the refusals and
  the audit line of the single request: a person a health record is about is not deleted in a batch either (#3540).
- An entry of a `batch` or a `transaction` whose `request.url` searches by the unescaped address of a code system or an
  identifier system, such as `Condition?identifier=http://example.org/ids|1`, is taken. It was refused with `400`, as if
  it named another server (#3540).
- A `DELETE` of a person, a professional or an organisation with `If-Match`, or with `ifMatch` in a `batch`, answers
  `412` when somebody changed the person since. It deleted the correction (#3540).
- The Overview of the console opens again after an OMOP ETL run was broken off, and names that run (#3541).
- When one message brings one test from two devices (OBX-18), such as a potassium of 5.4 and one of 5.6, a correction or a cancellation of one of them now changes that one alone. It took both values out of the current record, and the answer was `AA`. A message that names no device while two stand is refused with `AE`, and the answer says where each device was named. An `X` of one device no longer ends or asks to delete the value of another. **How to look:** reports in which one test had two values and has one since a correction. Two devices that an earlier release stored from one message are still one result: a correction from the second is refused, and one from the first takes the place of both (#3545).
- A create of a patient, a professional or an organisation with `If-None-Exist` now looks for the person first, alone
  and in a `batch`. One match answers `200` with the one that exists and several answer `412`. A match that the CDR does
  not let the caller see answers `403`, and nobody is stored a second time. The header was ignored without a word.
  It takes an `identifier` or an `_id`, and no `name`, since a name does not tell one person from another. It needs
  `[facade.party_search]` for the type, and is refused without (#3546).
- **release:** the list of components (CycloneDX SBOM) of the server is taken by the name of its program. The server
  package holds a second program since v0.0.45, for measurements alone, and the release lane stopped at the two lists.

## [0.0.45] - 2026-12-28

**A result that a laboratory takes back now leaves the record.** So does a report of which every result is taken back. Until now FerroBRIDGE refused such a message, and the wrong value stood in the record until somebody corrected it by hand.

This release repairs faults that could put a wrong fact before a doctor: about results, about where a patient lies, about allergies, deaths and vaccinations. Read "Before you upgrade" to the end first. Then look at "What to check in your records", since an upgrade corrects nothing that is already stored.

#### What you will notice

**Laboratory results over HL7 v2**

- **Taken back (OBX-11 `D` or `W`).** The result goes from its report in a new version, and the versions before stay readable. The `AA` says so, and the failures queue lists it as `result-taken-back`, so that somebody can tell whoever acted on the value. When the message does not say for certain which result it means, or somebody changed the report in the CDR, the answer is `AE`, the result still stands, and the reason says what to do. When the record holds an earlier copy of the same result, the `AA` says that it still stands, and the failures queue lists it as `withdrawn-copy-stands`.
- **An empty correction no longer wipes a value.** A correction without its value took the old value out of the record. It is refused now, and the old value stands. To delete a value on purpose, a laboratory sends `""` in OBX-5.
- **A final result without a value** was stored without a word. The sender and the failures queue are told.
- **A verified value changes only with a correction** (OBX-11 `C`). In a result of several parts, a value the laboratory had verified could change without one. That is refused now. Of a result with several values, one final value for the whole is still stored, and when it leaves a verified part out, the sender and the failures queue are told.
- **"Pending" no longer holds back a report.** One pending test with a word in its value refused the final results beside it. They are stored now.
- **Two tests that have only an alternate code** were taken for one, so a correction of the potassium could take the place of the sodium. They are two.

**Where a patient lies**

- An admission that is sent again after a transfer, or after an update that named another ward, brought the patient back to the admission ward. The patient stays where the later message put them, and the message is listed for a person when the two differ.
- Two messages of the same minute are taken in the order they were made, also when they arrive the other way round.

**Allergies**

- An allergy in an HL7 v2 message (`AL1`, `IAM`) is stored and goes out over FHIR. It was in no record before. An allergy that a later list leaves out stays, and one that a clinician changed is never overwritten: a person is told of both. An allergy never holds back the visit it came with: when it cannot be stored or changed, the rest of the message is stored, and a person is asked to look. Only when the CDR or the terminology server does not answer does the sender get `AR`, and sends the whole message again.
- An allergy whose onset was recorded as a duration or an interval made the whole search and the patient summary fail. Both work now.
- "No known devices" is no longer stored as a device over FHIR, nor "no known allergies" as a problem.

**A patient who died**

- A cancelled discharge without a visit number took back the death that another discharge had stated. The death stays, and a person is asked to look.
- With `[cdr] demographic` on, which is off by default, a `Patient` who had died was stored and given out as living. The death is now kept in both directions.

**Patients written over FHIR** (only with `[cdr] demographic` on, which is off by default)

- In v0.0.44 every new `Patient` with a `gender` was refused with `422`, and so was every update of one whose record holds a sex. Both work now. Send again what was refused.
- A patient registered in FerroEHR was not found (`404`). They are found, read and changed now, also when their number has no type. Somebody who was registered in FerroEHR and once more through FerroBRIDGE shows twice in a search: compare the two.
- A `Patient` without a name is still refused, and the answer now says that the name is missing.

**Vaccinations**

- A vaccination or a letter could be stored twice when the answer of the CDR got lost, or when two instances took it at one moment. It is stored once.
- A second dose of the same lot was lost when the list also held a corrected one. After a merge that was undone, a list stored a moved vaccination again. Both are repaired.
- One impossible date in a list of old vaccinations no longer refuses the whole list.

**Searches over FHIR**

- One entry that cannot be given as one resource failed a whole search with `500`. The search gives the others and names that entry in a warning. **An application that shows a list has to show that warning**, since the list is not complete.
- The id of a result or a specimen could come to name another test after a report changed. It no longer does.
- A result of a report that was entered in error went out as `final` with `annex-x` and `laboratory`. It goes out as `entered-in-error`.
- A result with several values went out with the reference range of another one. It goes out with its own.
- In a `batch`, creating a `Patient`, a `Practitioner`, a `PractitionerRole`, a `RelatedPerson` or an `Organization` answered `404`, and so did an access directive (`Consent`), a `DocumentReference`, a `List` and an `Endpoint` that the server itself keeps. Each is now taken as the same request on its own. With `[facade.consent]` and `annex-x`, a search for `Consent` in a `batch` gave the advance directives alone, without a word about the access directives. It gives both.
- A search for the consents of a merged person answered one of the two records. It answers both.

#### Before you upgrade

You need no newer FerroEHR, FerroPIX or FerroTERM than for v0.0.44: 6.0.0-rc17, 0.0.74 and 0.8.6. If you come from a release before v0.0.44, do first what [its page](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.44) asks.

1. **Back up the state store, and stop every old instance before the new one starts.** This release has no migration, but an old instance cannot read what the new one remembers of a visit, a death or a result. To go back to v0.0.44 you need the backup.
2. **`[cdr.endpoint] timeout`** is two minutes at most. With a longer one neither the server nor `etl run` starts. When a query of the OMOP load needs longer, give `[etl]` a smaller `page_size`.
3. **The right to delete.** When your CDR has its sign-in on, laboratory results and allergies need `system/composition-*.crud`. Without the `d`, a report cannot be taken back as a whole ([the rights of each lane](https://ferrobridge.eu/docs/operate/cdr-rights.html)).
4. **Allergies.**
   - They are stored by themselves when `[mappings]` names nothing, or when it names `annex-x`. When you name the sets for HL7 v2 without `annex-x`, add `hl7v2-allergy`. Never name both: the bridge does not start with the two.
   - The template `ferrobridge_patient_summary.v1.1.0` has to be in the CDR. `[mappings] store_templates = true` puts it there. Without it the rest of the message is stored, and the sender has to state the allergy again later, in a new message.
   - An allergy that has a code alone, with no severity and no reaction, is stored only when your terminology server knows the code. Load RxNorm or SNOMED CT, whichever your senders use. Otherwise each of these goes to a person.
5. **Senders that fill MSH-15 or MSH-16** get the acknowledgment they ask for: `CA`, `CE` or `CR`, or none at all. Look at what your senders fill in there. One that asks for no answer is not told of a refusal, so you need a `[state]` database and somebody who reads the failures queue.
6. **A source with `^^` as its facility** keeps working. The next time you change it, leave `sending_facility` out.
7. **FHIR clients that read which element was refused** find it in `issue.expression` of the `OperationOutcome`, and no longer in `issue.location`, which FHIR R4 deprecates. A warning has it there too. `issue.location` still names a search parameter or the `fullUrl` of an entry. Change these clients together with the upgrade.
8. **Patients in the CDR** (`[cdr] demographic = true` with `annex-x`): patients are written under `patient.v3.0.0`, which FerroEHR 6.0.0-rc17 holds. For another CDR, load it first. Leave `patient.v1.0.0` where it is ([how](https://ferrobridge.eu/docs/operate/upgrades.html#the-patient-definition-0045)).

#### Directly after the upgrade

1. **OMOP: run `ferrobridge etl run` once whole**, without `--resume` and `--since`. Results that nothing says are final were written as if they were. The full run leaves them out and counts them by reason. If your system writes no status, or one of its own, those results are gone from `MEASUREMENT` until it writes one of the archetype.
2. **FHIR clients that keep ids** of an `Observation` or a `Specimen` of a laboratory report: each of these ids answers `404`. Search again ([more](https://ferrobridge.eu/docs/operate/upgrades.html#new-ids-of-laboratory-results-and-specimens-0045)). The id of the report stays.
3. **Failures.** An entry of a refused message closes by itself when the same message is sent again and taken. Older entries do not: dismiss them once the message is in the record.
4. **The warning about a death on every discharge** ends when you load a `ConceptMap` of your discharge codes (PV1-36) into the terminology server ([how](https://ferrobridge.eu/docs/operate/hl7v2-face.html#which-discharge-disposition-is-a-death)). Without one, every such discharge still asks a person to look.

#### What to check in your records

- **Results that were taken back under v0.0.44.** The failures queue has them as `result-withdrawn`. Each still stands unless somebody corrected it by hand. Ask the laboratory to send the withdrawal again. A report that v0.0.44 itself corrected or completed is refused as `withdrawal-changed-since`: correct that one by hand.
- **Corrected results without a value** whose earlier version has one: v0.0.44 took the value out when the correction left it empty.
- **Laboratories that send only an alternate code in OBX-3** (`^^^2823-3^Potassium^LN`): compare their results of v0.0.44 with the source. A correction of such a result does not find the earlier one and is stored beside it, so correct these by hand.
- **Dates known to the year or the month alone** (`19500101^Y`): v0.0.44 stored 1 January 1950.
- **Vaccinations** that stand twice, and lists of v0.0.44 with a correction and two doses of one lot.
- **Patients who died**, with `[cdr] demographic` on, from v0.0.30 to v0.0.44: find them in the sending system and send them again.
- **Laboratory reports without a time of their own through `$toopenehr`**, up to v0.0.44: every result got the time of the last one. Results inside a culture of the deeper shape were dropped without a word.

#### What a sender now gets another answer for

Tell the people who run your sending systems before you upgrade.

| Over HL7 v2 | The answer |
|---|---|
| A result taken back (OBX-11 `D` or `W`) | `AA`, where it was `AE` |
| A correction or a final result that leaves out the value the record holds | `AE`, the old value stands |
| A verified part of a result that changes without `C` | `AE`, the old value stands |
| A test that gave no result (`X`), over a final value | `AE`. Send `C` with `""` first, and then `X` |
| A final value over one that is verified, with an empty line that is not verified beside it | `AE`, the old value stands |
| A pending result with a word in OBX-5, such as "pending" | `AA` with a warning. The word is not stored |
| A report without its status (OBR-25) | `AE`, naming OBR-25 |
| FerroBRIDGE cannot read its own store, or the same message is still being stored | `AR`, where it was `AE`: send it again |
| A vaccination that differs from one that waits to be moved after an undone merge | A warning, or `AR` when the message brings nothing else |

| Over FHIR | The answer |
|---|---|
| A `BodyStructure` or a `Specimen` created on its own | `422` before the CDR is asked |
| "No known devices", or a `Condition` that says there is no allergy | `422` |
| A stay with an end and no start, under the profile of an HL7 v2 visit too | `422` |
| A report without a time whose results state different times, or some a time and some none | Refused. Send `effective[x]` of the report |
| A panel entered in error or cancelled, with a result that is neither | Refused. Send the status of each result |
| A culture whose organisms list a panel of their own, as the example of HL7 Europe does | Refused by name |
| An update that would make a result or a specimen another one | `422` |
| A `Patient` with an address or a number that has ended (`[cdr] demographic`) | `422`: leave it out |
| A `DELETE` of a person who has a health record (`[cdr] demographic`) | `409` |

#### What is known and not repaired yet

**HL7 v2**

- A diagnosis (`DG1`) is not stored. The sender is told (#3406).
- "No known allergies" in words or in a code the terminology server does not know, with a severity or a reaction beside it, is stored as an allergy, with both to be read. Nobody is asked to look (#3509).
- A report that is taken back as a whole leaves no word for somebody who opens the record. The sender and the failures queue have it (#3464).
- With two or more instances, one new allergy in two messages at the same moment can be stored twice, and nobody is told. A later deletion then reaches one of the two (#3536). Two messages about one patient can leave a wrong death in the patient index (#3427). Send all messages of one sender to one instance to rule out both.
- A final value that is dated before "no result" (`X`) and arrives after it takes its place, and nobody is told (#3524).
- When two devices send one test in one message, with the same time and specimen, a correction or a cancellation of one takes the value of the other out as well, and nobody is told (#3545). Look at the record after such a correction.
- A time in OBR-22 that does not exist is left out, and nobody is told (#3483).
- A visit without a clinician is refused by a CDR that asks for one, such as FerroEHR. The answer names EVN-5 and PV1-7 (#3258). An A06, which makes an admission of an emergency visit, is refused (#3247).

**FHIR**

- An alert whose status stands in words does not reach a search (#3477). An allergy without a coded clinical status stands in the text of the patient summary, and not as an entry for software (#3420).
- An update that leaves out a note in which FerroBRIDGE quotes a status in words takes that status out of the record, without a word. A resolution and its date in words go the same way, so a healed problem reads as an open one (#3497). An update can also lose a part inside the entry that no mapping reads (#3262). The version before still holds both.
- `If-None-Exist` on a new `Patient` is ignored, and nobody is told, so it does not keep a person from being registered twice (#3546). Two creates of one patient at the same moment store two persons on one health record (#3551). Both only with `[cdr] demographic` on. Search for the person first, and send a create once.
- A laboratory record with panels is stored, and cannot be read back over FHIR (#3489). A report without a time of its own is refused when its panels state different times. v0.0.44 stored it (#3506).
- A laboratory result has one id in a search and another beside its report (#3397). The id of a report is still made of its place in the composition (#3463).
- The medicines of one order carry no identifier that lasts, so a client that syncs can keep a stopped one. Search again each time (#3415).
- `$toopenehr` does not refuse an `Observation`, a `Flag` or a device statement that was entered in error, when its mapping has no place for the status (#3216). An author named by a relative reference is stored without the name (#3476). Procedures in a section inside another section are not stored as procedures (#3468).
- The outgoing FHIR lane stays at one event while the other server answers a deletion with a `5xx`, and the corrected value waits with it (#3399).
- "None known" still has no place in the record (#3405).

**Only with `[cdr] demographic` on** (off by default)

- A death that the record calls unknown is given without `deceased[x]`, which most systems take for a living person, and no answer says so. Read it in the CDR (#3501).
- An element that another application stored under a name of its own, such as "Geboortedatum", cannot always be changed: the answer is `422`, and nothing is lost (#3538).
- A merged patient looks like one in use in a search and a history. A read says it (#3498).
- An ended address or number of a professional or an organisation is stored as the current one (#3516). A temporary address that is named in words goes out without that mark (#3515).
- One person the CDR refuses you (`403`) ends a whole search for persons (#3529).

[What works today](https://ferrobridge.eu/docs/evaluate/what-works-today.html) says what works from the release as it is, and how each lane was tested.

#### Every change

The list stands below, and [in the book](https://ferrobridge.eu/docs/changelog.html#0045---2026-12-28) and [the changelog of this release](https://github.com/FerroHEALTH/FerroBRIDGE/blob/v0.0.45/CHANGELOG.md).

### Added

- An HL7 v2 sender that asks for a commit acknowledgment (MSH-15) gets `CA`, `CE` or `CR`,
  and one that asks for no answer gets none. A sender that fills neither MSH-15 nor MSH-16
  is answered as before (#3058).
- A route of an HL7 v2 source can leave `sending_facility` out, for an analyser that sends
  no facility (MSH-4). The spelling `^^` is refused when you save a source; a source that
  has it keeps working until you change it (#3059).
- An allergy in an HL7 v2 message (`AL1`, `IAM`) is stored in the record, with no mapping of
  your own, and goes out over FHIR as an `AllergyIntolerance`. The patient summary lists one
  of an `AL1`. It quotes one of an `IAM` in words, with the clinical status, the severity and
  the reaction as sent, since no published map gives that status a code. A list that repeats
  every allergy stores each one once, a changed one becomes a new version, and IAM-6 `D`
  deletes that one alone. An allergy a list leaves out stays in the record, a list never
  writes over what an `IAM` stated, and one a clinician changed is never overwritten: the
  sender is told, and the failures queue lists it with the sender to ask (#3406).
  "No known allergies" can be sent as an allergy too. So one with neither a severity nor a
  reaction is stored only when the terminology server knows its code. Any other goes to a
  person: without RxNorm or SNOMED CT on that server, a bare code of these is not stored.
  The template `ferrobridge_patient_summary.v1.1.0` has to be in the CDR.
  `[mappings] store_templates = true` puts it there. Without it the rest of a message is
  stored as before, and the sender and the failures queue are told that the allergy is not:
  the sender has to state it again in a new message once the template is there, which closes
  the entry. The new set `hl7v2-allergy` runs when `[mappings]` names nothing. `annex-x` holds
  the same mapping, so name one of the two.

### Changed

- A `BodyStructure` or a `Specimen` that is sent on its own to be created is refused with `422` before the CDR is asked, and the answer says what is missing: the record holds a body site inside a diagnosis and a specimen inside a laboratory report, and neither resource states the name of the one that holds it. The CapabilityStatement no longer offers to create them. Reading, searching and updating them stays as it was (#3163).
- An HL7 v2 message is answered `AR` and no longer `AE` when the bridge cannot read its
  routes or its own store, or when the same message is still being stored. A sender that
  repeats after `AR` and sets an `AE` aside for a person now sends these again by itself
  (#3166).
- The refusal of a resource without its required date now names the extension with which the sender can say why the
  date is missing (#3357).
- **`etl run` leaves out a laboratory result that nothing says is final.** A result without
  a status, or with one in words or a code of your own, was written to `MEASUREMENT`, where
  it reads as final. A result now counts by its own status, and where it has none by the
  overall status of its test. A word beside a final status changes nothing. What is left out
  is counted by its reason in the report of the run. Have your system write a status of the
  archetype (Final, Corrected, Amended or Appended). Run the whole ETL once after the
  upgrade, without `--resume` and `--since`, since rows of unchanged compositions stay as
  they are otherwise. A final status is no longer listed among the fields that no mapping
  reads (#3433).
- The failures queue lists the text of each pending result on its own (`pending-text-not-stored`)
  and closes the entry when a later message brings a value for that result, or says that there will
  be none (OBX-11 `X`). Until then it stays open, whatever other text the laboratory sends. `GET /operator/failures` takes a
  `reason_code`, so one reason can be listed alone (#3434).
- A preliminary value is taken after a final part that came without a value. It was refused as
  `result-already-final` (#3434).
- In `fhirconnect` 0.32.0 `OperationError::Mapping` and `OperationError::Turned` carry the `warnings` the run noted before it was refused, and `traverse::inward::to_openehr_noting` answers them to a caller of the engine. `eehrxf` 0.77.0 adds `Section::with_additional` and `Section::with_note` (#3447).
- The console runs on laravel-rust 0.6.0 and `@ferrohealth/ui` 0.36.3 (#3458).
- The console believes `X-Forwarded-For` and `X-Forwarded-Proto` of a trusted
  proxy and no other forwarded header. A proxy that passes a client's
  `X-Forwarded-Host` along no longer lets the client choose the host of a
  redirect (#3458).
- An `OperationOutcome` of the facade names an element in `issue.expression`, in a refusal
  as in a warning. A refusal named it in `issue.location`, which FHIR R4 deprecates for an
  element. `issue.location` keeps the name of a search parameter and the `fullUrl` of an
  entry. A client that reads the element of a refusal reads `issue.expression` (#3250).
- **Still open: a death the record calls unknown reads as a living patient.** This concerns a site
  that set `[cdr] demographic = true`, which is off by default. A `Patient` whose record in the CDR
  says that a death is unknown is given without `deceased[x]`, which most systems take for a living
  person, and no answer says so. Read it in the CDR (#3501).

### Fixed

- The failures queue closes the entry of a refused HL7 v2 message by itself once the
  sender sends the same message again and it is taken. A refused message without a message
  number (MSH-10) is in the queue too. An entry of a refused message from before this
  version does not close by itself: dismiss it once the message is in the record (#3051).
- **A laboratory result that is taken back leaves the record.** A result sent again with
  OBX-11 `D` (deleted) or `W` (wrong, such as one sent for the wrong patient) goes from its
  report in a new version, and a report with no result left is withdrawn as a whole. The
  versions before stay readable. The bridge does it only when the message says for certain
  which result it means and nobody else changed the composition: otherwise it answers `AE`,
  the result still stands, and the reason says what to do. The old message that comes late
  does not bring the result back. The `AA` and the failures queue (`result-taken-back`) say
  what was done, and a comment on such a result (`NTE`), which the record does not take in,
  is named in the `AA`. **At the upgrade:** when your CDR has its sign-in on, give the bridge the
  right to delete a composition as well (`system/composition-*.crud`) (#3073)
- A sender whose HL7 v2 source is paused is told so, and the failures queue lists its
  messages as `source-paused`. Before, the answer and the queue said that nobody knew the
  sender (#3118).
- **A laboratory report without a status (OBR-25) is refused with that reason.** The answer named every
  resource that no mapping takes, and a second report beside it could be stored without it (#3150).
- The identifier of who collected a specimen (`Specimen.collection.collector.identifier`) is stored and comes back, with the sets `annex-x` and `laboratory`. The template of a laboratory report has no place for the issuer of the report's number, and the answer to a write names it as left out (#3164).
- A renewed certificate of the HL7 v2 listener is in force for the next connection,
  without a restart. While the new files do not fit together the old ones stay in force,
  and the log says so (#3206).
- **A patient who has died is no longer stored or given out as living.** This concerns a
  site that set `[cdr] demographic = true`, which is off by default. There, from v0.0.30 to
  v0.0.44, the facade answered `201` and dropped `deceased[x]` of a `Patient` without a
  word, and a read of a patient whose death FerroEHR holds did not say it. The death is now
  stored and given in both directions: `deceasedDateTime` with the precision it was sent
  with, `deceasedBoolean` where no exact date is known. Look in your sending systems for
  patients who died since v0.0.30, and send them again. A record that holds a date of death
  and says that the person lives is not given: a read says so, a search and a history give
  the others and name this one, and what the record holds about the patient, such as
  allergies, is still found (#3250).
- **A write that would change what a person's record says is refused by name.** The same
  site also lost, without a word, the `link` of a `Patient` to a merged record; the `active`
  `false` of a `Patient`, an `Organization` or a `RelatedPerson`; and a `use` of `old` on an
  address, or of `old` or `temp` on a number. The record has no place for them, so such a
  write now answers `422` with the element's name and what to do, nothing is stored, and
  `$validate` says the same. For a `link` that differs by its type. `replaced-by`: tell the
  patient index of the merge, and do not send this patient again without the link, since that
  registers them as a patient in use. `replaces`: tell the patient index of the merge, and
  send the living patient without the link. `active` `true` and an ordinary `use` pass as
  before. A `Practitioner` or `PractitionerRole` with `active` `false` is still stored
  without it, and a warning says so: R4 does not count it among the elements that change
  what those resources say (#3250).
- **A temporary address and an address that has ended say so.** An address FerroEHR holds as
  temporary accommodation was given without its `use`, and an address or a number whose time
  was over without its `period`, so both read as the current one. The address now has the
  `use` `temp`, in both directions, and an address or a number has the `period` its contact is
  valid (#3252).
- **An address or a number that has ended is refused when you send it.** A `Patient` with a
  `period` that is over, on an address or a number, was stored as if it were the current one.
  A create or an update with one now answers `422` and stores nothing, and `$validate` says
  the same. Leave out an address or a number that has ended: an update without it takes it
  out of the record. A `Patient` you read and send back unchanged is still accepted. A
  sender that always sends old addresses gets nothing of that patient stored until it leaves
  them out. An address that ended cannot be corrected over FHIR. A `period`
  that ends later, or that only has a start, is not stored, and the answer names it with
  `Prefer: return=OperationOutcome`. Both points concern a site that set
  `[cdr] demographic = true`, which is off by default (#3252).
- **A patient registered in FerroEHR is found through FerroBRIDGE.** The set `annex-x`
  mapped `openEHR-DEMOGRAPHIC-PERSON.patient.v1.0.0`, and FerroEHR has registered patients
  under `v3.0.0` since its `6.0.0-rc1`. So a read, an update, a summary or a clinical
  request that named such a patient answered `404`, and one of them made a whole search
  fail. FerroBRIDGE now writes `v3.0.0` and reads both, and a patient under `v1.0.0` moves
  to `v3.0.0` with their next update. An update that would drop a care relationship held
  inside such a person is refused by name. FerroEHR registers patients with numbers that have
  no type, and an update may send such a number back as it was read; a new one needs its type.
  A search leaves out a person under a definition
  it does not map and names them in its answer. This concerns v0.0.30 to v0.0.44, where the
  site set `[cdr] demographic = true`, which is off by default (#3257).
- A visit that names no clinician, and that the CDR refuses, is answered with the fields to
  fill in (EVN-5 or PV1-7) and code `101`, before what the CDR said (#3258).
- A European imaging document made from a stored report shows the radiologist's findings, comparison, impression and recommendation, and the history and the procedure, in the sections the profile has for them, in the words of the record. The clinical indication, the procedure summary and a differential diagnosis stand under their own name. A section somebody writes for the document stays as written, and one the record has no words for is left out, or says that the report has no text marked for it where the profile requires it (#3261).
- An update of a `Patient`, a `Practitioner`, a `RelatedPerson` or an `Organization`
  over FHIR changes what the client changed and keeps the rest of the record. It wrote a
  new version of only what FHIR shows, so the reference to the person's health record,
  their care relationships and what an address is used for were lost. When a change
  cannot be told to belong to one address of several, or a changed address stands in a
  contact with a period FHIR does not show, the answer is a `422` that names the place
  and says how to write it. It concerns a site that set `[cdr] demographic = true` (#3267).
- A `DELETE` of a `Patient` or a `Practitioner` over FHIR answers `409` when a health
  record is kept about that person. The person was deleted and the record stayed, with
  nobody's name. When the patient index does not say who the patient is, the deletion is
  refused too, since a record may exist. It concerns a site that set
  `[cdr] demographic = true` (#3268).
- **A write of a person or an organisation says what it did not store.** A `Patient`,
  `Practitioner`, `PractitionerRole`, `Organization` or `RelatedPerson` could hold an
  element the record has no place for, such as the `gender` of a `Practitioner`, and the
  answer said nothing of it. With `Prefer: return=OperationOutcome` the answer now names
  each such element in a warning, as a write into a health record does, and `$validate`
  names the same ones (#3288).
- `$toopenehr` maps a document whose author is a resource of the same document. The call was refused, because the bridge looked for the author on a server. The composition names the author by the name and the identifier the document states for the person, also when the author is a role that refers to the person. Of several names the official one is taken, and a maiden or an old name only where there is no other. The answer names what the record does not hold of the author: further identifiers, and the role and the organisation of a role. An author the document says nothing about is still refused (#3291).
- A received laboratory document by a person and an organisation is stored. It was refused, because a record has one composer. The person is the composer, whichever of the two is sent first, and the answer names the organisation as not stored. A document by two persons is still refused by name (#3291).
- **New results beside a repeated withdrawal are stored.** A laboratory that sends the whole
  report each time repeats the results it took back (OBX-11 `D`, `W`). The new results of such
  a message are stored, also when the report itself was withdrawn, and the withdrawn ones do
  not come back (#3304)
- A procedure that is over and states a start but no end is no longer stored as if it was completed at its start. The start is kept, and stands in the record as the time of its completion, named as filled in. A procedure that is in progress is at its start (#3318).
- A search for `Immunization` or `MedicationAdministration` that leaves out entries at
  another step, such as a completed course of a medicine, answers a warning that the
  record holds them and how many, and writes a log line. It called them "no such
  resource". The FHIR facade page of the book lists what each step becomes (#3334).
- **A result the bridge cannot find again is told.** When a mapping of your own puts a
  laboratory result where FerroBRIDGE does not find it again, the `AA` has a warning at its
  OBX, and a later correction is refused with `AE` and `correction-original-unfound`. It was
  stored beside the original. A result of another patient or another time under the same
  order number is still corrected. A withdrawal (OBX-11 `D` or `W`) that can mean such a result is
  refused with `AE` and `withdrawal-original-unfound`, and takes no other result out of the record,
  also when another result of the test was taken back before.
  A correction whose own result is not found again has the same warning when it is sent again (#3348)
- **A letter or a vaccination is no longer stored twice when the answer of the CDR is
  lost, or when two replicas take it at the same moment.** Each HL7 v2 message names the
  CONTRIBUTION it is stored in, so a message that is sent again is found in the CDR and
  finished. While a document or the vaccinations of a patient are stored, every replica
  waits for it. Another message about the same thing is answered `AR` with
  `an-earlier-message-is-not-finished` when an earlier one is in the CDR and was never
  acknowledged: send that one again first. The bridge asks for it in the
  record it was written to. `[cdr.endpoint] timeout` may be two minutes at most now, and the
  server does not start with a longer one (#3353).
- With a mapping of your own that states the origin of a history and no time of its event, the event no longer reads back as measured at that origin. A period with a start and no end reads back without an end (#3360).
- **Two doses of one lot on one day are told apart better.** A dose that stands is no
  longer taken for the corrected one when the list says it again, so the second dose beside
  it is stored. A dose a message says twice without a number of its own is stored once, with
  a warning. Send the number of each when they are two: the first number that comes is kept
  for the dose that stands, and the second one is stored, also when each comes in a message
  of its own. The refusal of a letter without a text says so, listed as `document-empty` (#3362).
- A device with two names or two notes is stored. It was refused, because the record has one place for each. Both notes are kept in the order sent. Of the names one is kept, the name on the label before any other, and the answer names each one that is not stored (#3365).
- A visit that a FHIR client sends with an end and no start is refused under the profile of an HL7 v2 visit too. Before,
  it was stored as a stay that started after it ended (#3368).
- An update of a specimen or of one value of a laboratory result now also works in a FHIR transaction. An update that
  changes the time of one value is still refused, and the answer says that the time is changed in the result (#3373).
- What a device read in an ECG leaves with the category `procedure`, under which HL7 puts electrodiagnostics, and with the code `OTH`, since no value set has a code for it. Its name stays in the text, so it still reads as the finding of the device and never as a doctor's (#3376).
- **A vaccination in the wrong record after an undone merge is not stored again from the
  next list.** While it waits to be moved, the sender gets a warning at its RXA. Once it is
  moved, the list is compared with it in the right record. A vaccination that differs from
  the waiting one is not stored and never dropped unseen: the sender is told, the failures
  queue lists it as `vaccination-awaits-move`, and a message that brings nothing else is
  answered `AR`, so that its sender keeps it (#3392).
- One impossible date of a vaccination that is told from history no longer refuses the
  whole list. The vaccination is stored as one whose date is not stated, and the sender
  gets a warning at its date (RXA-3). The failures queue lists the message as
  `vaccination-date-left-out`. When every date in the list lies before the birth, the birth
  date is most likely wrong and the message is refused (#3393).
- **A device that goes from a result is told.** When a final result comes again with its
  time and without the device that measured it (OBX-18), the `AA` has a warning at OBX-18.
  The version before still names the device (#3394)
- **A laboratory result sent again with its time is told apart better.** A date alone within
  a day of the first message gives a warning that the value stands twice. A value that came
  again without a time keeps the time of its first message, so a later measurement no longer
  takes its place. The warning that a result was taken as the earlier one also says how to
  correct the time of the first (#3395)
- With the sets `annex-x` and `laboratory`, a result of a laboratory report that is entered in error is read, found and sent as `entered-in-error`, and one of a cancelled report as `cancelled`. It was answered as `final` when its own status in the record said so, and a reader could take a withdrawn value for a valid one (#3400).
- **A search for the consents of a merged person finds them in every record of theirs.**
  After two persons were merged, `GET Consent?patient=` answered the consents of one of the
  two records and did not say that there is another. A refusal the patient gave under the
  other number could so be missed. The answer now holds the consents of both, whichever
  pseudonym is asked with. When the patient index does not know the pseudonym, the answer
  says that another record cannot be ruled out. When the CDR refuses you one of the two
  records, the answer says that it is not the whole, and so does every other search by
  patient. While the patient index does not answer, the search is refused, since one record
  would read as the whole (#3401).
- A laboratory document that comes in stores the panels of its report, and takes the time of the report from its results when the report states none, as the same report sent by itself does. Both were left out before. A record with panels cannot be read back as FHIR yet: the read is refused, and says so (#3402).
- A culture keeps each antibiotic result with its organism in one event, when each organism is a result of the report and lists its antibiotic results directly. Read the two from one `EVENT`: a query over the whole report can pair one organism with the result of another, and a FHIR search for one antibiotic does not name its organism yet. The answer names the status, the interpretation and the notes of a panel that has no value of its own, which the record has no place for (#3402).
- **A culture of the deeper shape is refused, and nothing of it is stored.** This is a culture or panel whose members list results of their own, such as an organism with a susceptibility panel under it. The culture example of the HL7 Europe Laboratory Report 2.1.0 guide (`BundleLabResultMicroCultureSusc`) has this shape, so expect most cultures written after the guide to be refused. The inner results were dropped without a word before. The refusal names the element and the shape that is stored, and the book describes it under "Laboratory reports from openEHR" (#3402).
- A laboratory result is never given the time of another one. A report that states no time is refused when two of its results state different times, or when one states a time and another none, by itself and in a document. `$toopenehr` stored such a report with the time of its last result for all of them. Send the time of the report (`effective[x]`) with it (#3402).
- A panel or an organism that is `entered-in-error` or `cancelled` is refused when a result it lists is neither, because the record would show that result as a valid one. Send the status of every result with the withdrawal (#3402).
- The warning that a discharge disposition (PV1-36) may state a death no longer stands on
  every discharge: the terminology server says which codes are a death, through a
  `ConceptMap` of the site. For such a code the warning says that the patient died.
  Without a map the warning asks for a look as before, and names the map to load (#3407).
- The role of a contact (NK1-7), such as the emergency contact, is not stored, and the
  sender and the failures queue are now told so (#3408).
- Two HL7 v2 messages about one visit or one death with the same time of entry (EVN-2)
  are ordered by when they were made (MSH-7), so a cancel and a new discharge of the same
  minute give the right result in whichever order they arrive (#3411).
- An admission (A01 or A04) that is sent again after a transfer no longer moves the patient
  back to the admission ward. The sender gets a warning at PV1-3 when the message names
  another place than the one the patient is at, and the message is listed as
  `visit-place-differs`. An admission that says it took place after the transfer (EVN-6 or
  a new PV1-44) still moves the patient, and so does the first A01 after an A04 (#3412).
- A cancelled discharge (A13) without a visit number no longer takes back the death that
  another discharge stated. The patient stays recorded as dead, and the message is listed as
  `death-still-stated`, so a person looks (#3413).
- **"No known devices" is no longer stored as a device, nor "no known allergies" as a
  problem.** A FHIR write of a `DeviceUseStatement` whose `Device` says that there is none, or
  that nothing is known (SNOMED CT 787483001, `no-known-devices` and `no-device-info` of the
  IPS), is refused with `422`, and the answer says that this is a statement of none. This also
  holds for a `Device` that is another entry of the `Bundle` or is fetched. So is a
  `Condition` with a code that says there is no allergy, such as the retired 160244002 (#3416).
- A problem whose record says in words, or in a code of another terminology, how the
  illness stands ("Resolved") carries those words in a `note` of its `Condition`, in
  the patient summary, the discharge report and the Annex X resources. They were
  left out, so such a problem stood among the current ones without them.
  Beside such words a `Condition` no longer has a `clinicalStatus` that ends the illness
  (`inactive`, `remission`, `resolved`) nor its end date, and the patient summary lists it
  among the current problems: "Relapsed" in words beside "Past" hid an active illness.
  What is held back stands in the `note` as well: "resolution phase in the record: Resolved"
  and "date of resolution in the record: 2004-05-10" (#3417).
- A note in which FerroBRIDGE quotes the record, such as "verificationStatus in the record: Refuted", is no longer
  stored as a comment when an application reads a resource, changes something and sends it back. What the note quotes
  stays in the record: a refuted allergy whose status is in words stays refuted, unless the update states another status.
  For a diagnosis, another `verificationStatus` replaces both the certainty and the status the record holds.
  Another `clinicalStatus` replaces in the same way what the record says of how the illness stands.
  Until now the update took the status out and left only the comment. A line that does not quote the version the
  update changes stays a comment, and a new resource keeps every line (#3421).
- A laboratory report read over FHIR now says with the tag `SUBSETTED` that the test method, or that a test was done at
  the bedside, was left out. A single result (`Observation`) of such a report does not say it yet (#3422).
- A prescription in which only one of several dosages has a maximum dose, such as a
  fixed dose with an extra one when needed, is no longer refused. The maximum is
  kept in the text of its own dosage, "at most 30 mg per 1 d". A maximum that
  every dosage states alike is stored on the order as before (#3423).
- A prescription whose record holds several directions and does not number them all
  says in the text of each dosage that the order of the directions is not stated.
  Directions that each hold one dosage numbered 1 no longer go out with
  `Dosage.sequence` 1, which read as "take these together" (#3424).
- A laboratory result of another system that holds several values no longer goes out with the reference range or the flag of a value that is not given. FHIR has one value for a result, so the last one goes out with its own range and without a flag, and the answer names that others were left out (#3426).
- Two HL7 v2 messages about one patient that arrive at the same moment at one instance of
  FerroBRIDGE are read one after the other, so neither hands the patient index a state
  without the death the other states (#3427).
- The `Dosage.sequence` of a received prescription is stored as the number of its
  direction (`CLUSTER.therapeutic_direction.v1` `at0057`), where other applications
  look for the order in time. Prescriptions stored by v0.0.44 or earlier hold it as
  the number of the dosage (`CLUSTER.dosage.v2` `at0164`): find them as the
  `INSTRUCTION.medication_order.v3` whose directions have an `at0164` and no
  `at0057`. They go out with the same numbers, except when every number is 1; those
  now say that the order is not stated, and sending the prescription again stores
  it in the right place (#3430).
- **A pending result with a word such as "pending" no longer holds back the final results beside it.**
  The test is stored as Registered without a value, and the answer warns the laboratory at OBX-5 that
  its text is not stored. The failures queue lists the message as `pending-text-not-stored`. A pending result that holds a number, a code or a text with a digit in it is
  still refused (#3434).
- **A withdrawn result can come back as pending in the same message.** With OBX-11 `D` or `W` for a
  value and `I` for the same test, the value leaves the record and the test stands as Registered
  without a value (#3434).
- **A corrected result of which a part is not verified yet is no longer remembered as final.** Its final
  value is taken without being sent as a correction, and a value that is not verified never takes its place (#3435).
- **A refused report says which result holds it back.** When a message calls a result not
  final that the record holds as final, and the report has to be replaced as a whole, the
  `AE` names that result at its OBX-11 with the reason `result-still-final`, and no longer
  asks for the whole report (#3437)
- **A date is stored as precise as its sender says.** HL7 v2 up to v2.5.1 can state that only the year,
  the month or the day of a time is known, as in `19500101^Y`. FerroBRIDGE stored 1 January 1950 for it
  and now stores 1950. A precision it cannot read is named in the answer (#3438).
- **The time a report was issued (OBR-22) or a document was written (TXA-6) is stored when it is sent to
  the minute.** It was lost without a word. A time to the hour is stored as the full hour, and the answer
  says so. A date alone is stored for a document, and for a report the answer says that it is not (#3438).
- A document that is marked with any other confidentiality than usual (TXA-18) is told to the sender and listed in the
  failures queue as `restriction-not-kept`, since the record does not close the access to
  it by itself (#3439).
- A resource of a FHIR transaction that is stored inside another one is now checked like every other: when the
  record has no place for something that changes its meaning, or for its security label, the Bundle is refused, and
  what is only left out is named in the answer. Before, both went unsaid (#3440).
- A section of a European document or a patient summary whose text says more than its entries, such as what was left out or where an entry comes from, now has the narrative status `additional`. It had `generated`, with which a receiver may drop the text (#3442).
- The onset of an allergy that the record holds as an interval of dates goes out as
  `onsetPeriod`. In a mapping, a `type` condition that names `DV_INTERVAL<T>` now
  holds for an interval of `T`; it never held before. An onset held as an interval
  of durations, or as an interval that leaves out one of its own bounds, has no form in
  FHIR: the allergy goes out without it, and it is named as not carried (#3444).
- One entry that cannot be given as one resource no longer fails a whole search over FHIR. An entry can hold several values where its resource stands for one, such as a report with two events, with the numbers of two orders or with two statuses, and nothing says which one holds. A search that met one answered `500` and gave nothing. It now gives the others and names that entry in an `OperationOutcome` entry: the composition with its day, the path, and that it is to be read in the CDR, without any value. Where a mapping of your own makes several resources of such an entry, none of them is given, and the warning says so; a search with the `_id` of any of them names the entry too. No mapping that comes with the server does this. `Bundle.total` counts the entry as one, on every page and in a count alone, and the warning says so. A read of it answers `422` with the same words, where it answered `500`. **What to do:** an application that shows a list from a search has to show the warnings of its `OperationOutcome` entry (#3445).
- A weekly medicine whose frequency is sent as unknown stays in words. Before, it was stored as once a week (#3446).
- A FHIR transaction answers an address that can be read for an order with several medicines. Before, that address
  answered `404` (#3446).
- A resource that is stored is answered as stored, also when it cannot be shown in the answer. Before, the answer was
  an error, and the sender could store it twice (#3446).
- A document that `$toopenehr` refuses is answered with everything that was noted before the refusal, behind the error itself. A laboratory document whose section names a report that is not in the Bundle now names that reference, for example `Composition.section[0].entry[0]`, and says that it was not found (#3447).
- **A correction without its value is refused, also beside a line that is not verified.** A
  laboratory that sent OBX-11 `C` and `R` for one result, both with an empty OBX-5, was answered
  `AA` and told that the result is stored without a value, while the old value still stood. The
  message is now `AE` under `result-value-left-out`. A final result without a value that is passed
  over, because a newer message set the result, is no longer said to be stored (#3448).
- A laboratory result that says it is final and has no value is told to its sender and to your staff. A line with OBX-11 `F`, `C`, `A`, `B` or `V` and an empty OBX-5 was stored without a word, so a reader saw a final result without a value and could not tell why. The same line with a unit in OBX-6 was refused with `AE`, and the rest of its message with it. Both are now stored without a value, the `AA` carries a warning at OBX-5, and the failures queue lists each one as `result-without-value`, with its composition. Those that have a comment (`NTE`), such as the headings of a report, are one entry for each sender and test (OBX-3), so dismissing a heading hides no other test. When the test gave no value, the sender can say so with OBX-11 `X`: the result then stands as Cancelled and keeps its comment, and the `AA` says so. While a final or a corrected value stands, `X` is refused with `AE`, also when it brings a value or a comment itself, and the answer now says to take the value away first, with `""` in OBX-5 of a correction. A value that is not final (`P`, `R` or `S`) ends with an `X` that has an empty OBX-5: the result becomes Cancelled without a value, the version before keeps it, and the `AA` now says so. With something in OBX-5 such an `X` is refused with `AE`. A value that the sender deletes on purpose (`""`) is told as that, under `result-value-deleted` (#3448).
- A final or a corrected result that leaves its value out no longer takes away the value the record holds. A correction (OBX-11 `C` or `A`) with an empty OBX-5 and no unit replaced the value with none. The message is now refused with `AE` under `result-value-left-out`, and the old value still stands. A correction with `""` in OBX-5 takes the value away. **How to look:** a corrected result without a value whose earlier version in the CDR has one (#3448).
- A pending result that is written back to HL7 v2 with `ferrobridge-hl7v2` has OBX-11 `I`. HL7's own map gives no code for it, so the field stayed empty (#3448).
- The id of a laboratory result or a specimen no longer comes to name another test when a report changes. It was made of the place in the report, so a client that kept an id could read another test's result under it once a new version of the report lacked a result or had one more before it. The id is now made of what identifies the result (its code and its specimen) or the specimen (its identifiers, or its type, the site it was taken from and its collection time), and stays when a value is corrected. A collection time or a site that is corrected or first stated, of a specimen without an identifier, gives that specimen and its results new ids. Of several results of one code and specimen, such as three glucose values, each id is made of all the result holds, so a corrected one gets a new id and none takes the id of another. Two exceptions stand, both among results of the same code and specimen, or specimens identified alike: when a single result gets a second one beside it and is then removed, the one that is left has the id the first one had, as does a specimen that has neither an identifier nor a collection time and takes the place of another of its type and site; and the ids of results reached with their report still hold the place of the report among several in one composition. **Affected:** `Observation` and `Specimen` resources of a laboratory report up to v0.0.44. **After the upgrade:** every id of such a resource from before answers `404`, so clients search for the results again; the ids of the reports stay. The upgrade page says more (#3449).
- An update over FHIR that would make a laboratory result or a specimen another one, by its code, its specimen or its identifier, or that would change one of several alike, is refused with `422` and changes nothing (#3449).
- **The answer to a laboratory names the kind of normal range (OBX-10) when it is not in the record,** such
  as a range for an age or a sex. The failures queue lists it too (#3453).
- The console's tables break the name of a mapping, a template, a file or an
  OMOP table before an underscore, a dot or a slash, and no longer inside a
  word (#3455).
- **A corrected laboratory result that is sent again is finished.** When FerroBRIDGE stopped
  after it stored a correction and before it noted where the result stands, it refused every
  later correction of that result. The same message sent again now writes the missing note
  and is answered `AA`, and a version somebody else made in the CDR is still told apart (#3465)
- **A second message that takes the same result back does it once.** Sent again, it
  counts as done, also when an older result of the same test arrived in between (#3467)
- An allergy whose onset the record holds as a duration, such as five years, goes out with
  `onsetString`: "5 years in the record, which does not say whether this is the age at the
  onset or the time since the onset". The record takes both, so no `onsetAge` is made of
  it. It made the whole search and the patient summary fail. A received `onsetAge` is
  stored in words that keep that it is an age, "age at onset: 5 years" (#3471).
- An alert the record states no status for, or one it calls unknown, reaches a FHIR client. A search left it out, so nobody saw the warning. It is given as active, or as inactive when its valid period has ended, and its text says that the record states no status (#3472).
- An admission (A01 or A04) that is sent again after an A08 named another place no longer
  moves the patient back to the admission ward. The sender gets a warning at PV1-3 and the
  message is listed as `visit-place-differs`, as after a transfer. The same holds for a visit
  whose first message was no admission, such as a stay that was running when the site connected (#3482).
- A new admission (ADT^A01) that says when it took place moves the patient to the ward it names, also
  when that is the first ward and an update (A08) had named another one since (#3482).
- A transfer from before the first admission that arrives late no longer moves a patient who
  was admitted at the place they arrived at (#3482).
- An event time that names its hour alone (EVN-2 or EVN-6 `2026030114`) gives a warning when
  the visit takes it as its start, its end or the time of a move: it is stored as the full hour (#3482).
- An entry `visit-place-differs` of an admission sent again is closed apart from one of a cancelled
  transfer of the same visit (#3482).
- **One person who cannot be given no longer ends a search or a history.** A search for
  patients, professionals or organisations, or the history of one, answered an error when a
  single record in it could not be given, for example one with a date that is no date. It now
  gives the others and names that one in an `OperationOutcome`, with what to do and no value of
  the record. The history of a person who was deleted answered `410`; it now lists the versions,
  with the deletion as a `DELETE`. When the CDR or the terminology server does not answer, the
  whole search still fails. This concerns a site that set `[cdr] demographic = true`, which is
  off by default (#3493).
- In a result that comes in several parts, the verified value of one part (OBX-11 `F`) no longer
  changes without a correction. A message that brings another value for it without `C` is refused
  as `result-already-final` (#3503).
- A result in parts with a verified one (OBX-11 `F`), then one final value for the whole that leaves
  the verified part out: the value is stored as before, and the laboratory now gets a warning at
  that OBX-5. The failures queue lists it as `verified-part-replaced` and names the field and the
  message the part came in (#3514).
- An allergy whose onset the record holds as a duration keeps it when an application reads the
  allergy, changes something else and sends it back. An onset the application states itself is stored as sent (#3519).
- **Two tests that have only an alternate code in OBX-3 are two results.** A laboratory that leaves
  the first code empty and sends such as `^^^2823-3^Potassium^LN` had all its results of one order
  taken for one, so a correction of the potassium could take the place of the sodium. **At the
  upgrade:** a correction of such a result that was stored before the upgrade does not find it and
  is stored beside it, so correct these by hand (#3521).
- **A `Patient` with a `gender` can be registered and changed over FHIR.** The set
  `annex-x` wrote the code of the sex without its words, which openEHR asks for, so each
  create of a `Patient` with a `gender`, and each update of a person whose record holds a
  sex, answered `422`. A `Patient` without a name is still refused, since openEHR holds
  nobody without one, and the answer now names `Patient.name`. It concerns a site that set
  `[cdr] demographic = true` (#3257).
- The withdrawal of a result (OBX-11 `D` or `W`) that was stored twice, since the bridge had not found
  the first one again: the `AA` says that the earlier copy still stands, and the failures queue lists
  its composition as `withdrawn-copy-stands` (#3507).
- An ADT with a changed allergy that stands in the other record of a merged patient, that waits for a
  decision after an undone merge, or whose change is refused: the visit is stored in the right
  record and the answer is `AA`. The allergy stays as it is, the sender is told, and the failures
  queue lists it (`allergy-in-other-record`, `allergy-awaits-decision`, `allergy-not-changed`) (#3531).
- A final result (OBX-11 `F`) with another value, over a result whose only value is final and has
  an empty line that is not verified (`R`) beside it: the old value stands and the message is
  answered `AE`, since HL7 table 0085 asks a correction (`C`). The new value took its
  place. A final `""` is told as a deletion that needs a `C` (#3532)
- An allergy that is moved after an undone merge takes along what the bridge knows of it, so the next
  list of that patient stores it no second time and a deletion finds it. The same allergy of the
  other patient is told while a person has to decide, and is stored after the move (#3533).
- An allergy with a bare code (AL1, IAM) while the terminology server answers `403`, `407`, `408` or
  `429`: the message is answered `AR` and the sender sends it again (#3534).
- A message that takes back several things, of which somebody else changes one meanwhile: the reason in
  the failures queue says that a part may be withdrawn already (#3535).
- An entry of a `batch` Bundle that creates a `Patient`, a `Practitioner`, a
  `PractitionerRole`, a `RelatedPerson` or an `Organization` is processed as the same
  request on its own. It answered `404`, while its read, its search and its update worked. The
  same holds for creating, reading and searching an access directive (`Consent`), and for
  reading and searching a `DocumentReference`, a `List` and an `Endpoint` of the server itself.
  With `[facade.consent]` and `annex-x`, a search for `Consent` in a `batch` gave the advance
  directives alone and did not say that the access directives were left out (#3252).

## [0.0.44] - 2026-12-27

**HL7 v2 is stored out of the box.** Laboratory results, visits, letters and vaccinations of an HL7 v2 sender become compositions in your openEHR CDR, with the mappings and templates this release brings. You write no mapping. Over FHIR, a write that would lose a status, a dose or a second medicine is refused by name, where it was stored as something else.

**A result that a laboratory takes back is not removed.** FerroBRIDGE refuses such a message, and the old value stays in the record until somebody corrects it by hand. What your site has to do stands under "A result that is taken back".

This release asks more of you than earlier ones. Read "Before you upgrade" to the end first.

#### Before you upgrade

**1. Upgrade the other products in this order.**

| Order | Product | Version | Why |
|---|---|---|---|
| 1 | FerroEHR | 6.0.0-rc17 | An earlier one refuses a person with two names (`422`) and does not find a merged patient beside FerroPIX 0.0.74 |
| 2 | FerroTERM | 0.8.6 | It holds the statuses of unverified and pending results, the states of orders, and the address of ICD-10. What an older one does stands under "With an older FerroTERM". Name `/usr/share/ferroterm/hl7v2` in `FERROTERM__TERMINOLOGY__CODE_SYSTEMS` |
| 3 | FerroBRIDGE | 0.0.44 | |
| 4 | FerroPIX | 0.0.74 | Directly after FerroBRIDGE. Stop every old FerroPIX server before the new one starts. FerroBRIDGE up to v0.0.43 does not find a merged patient beside it |

Back up the state store of FerroBRIDGE. The first start migrates it, and an old replica does not start on it any more.

Let every HL7 v2 sender empty its queue before you stop the old release. A message that was stored before the upgrade and is sent again after it is stored a second time.

**2. Make a key for the patient numbers.** FerroBRIDGE now keeps under which patient number each composition came in, sealed, so that a result can be found again after a merge is undone. The FHIR facade and the HL7 v2 face do not start without the key. Make it with `openssl rand -base64 32`, keep it apart from the keys of `[state.seal]`, and back it up with the database.

```toml
[[state.numbers.keys]]
id = "2026-12"
key_file = "/run/secrets/state_numbers_2026_12"
```

**3. Give FerroBRIDGE its rights in the CDR**, when your CDR has its sign-in on. The book has [the list for each lane](https://ferrobridge.eu/docs/operate/cdr-rights.html).

- **Every read** now asks `GET /ehr/{ehr_id}/versioned_composition/{versioned_object_uid}/version`. A token with `system/composition-*.r` covers it. A gateway that grants routes one by one needs a rule for it. Without it a read, the patient summary, the OMOP load and outgoing events fail.
- **Laboratory results and letters** need `system/composition-*.cru`. A corrected result takes the place of the old one, and a signed letter that of the dictated one, and that is a change. Without the `u` the CDR refuses each of them, and the old one still stands.
- **Visits** need `system/composition-*.crud`, since a cancelled admission (A11) deletes the visit.
- **Clients that update over FHIR** (`PUT`) need the `u` too.

**4. Put the new templates into the CDR.** Set `[mappings] store_templates = true` and FerroBRIDGE stores them, for which its token needs `system/template-*.cr`. Or write them to files with `ferrobridge mapping templates` and load them yourself. Replace nothing: records under an earlier version stay, and are found and read. Until the CDR holds a template, a FHIR request that needs it gets `503` and an HL7 v2 message gets `AR`.

| Used for | Templates |
|---|---|
| HL7 v2 | `ferrobridge_laboratory_report.v1.0.0`, `ferrobridge_visit.v1.0.0`, `ferrobridge_document.v1.0.0`, `ferrobridge_vaccination.v1.0.0` |
| FHIR | `ferrobridge_ehds_record.v1.1.0`, `ferrobridge_ehds_administration.v1.1.0`, `ferrobridge_patient_summary.v1.1.0`, `ferrobridge_discharge_report.v1.2.0`, `ferrobridge_medication.v1.1.0` |

**5. Look at your configuration.** Run `ferrobridge config check` and `ferrobridge mapping check` of the new release first.

- `[hl7v2]` needs a `[terminology]` section.
- Each MLLP source names the identifier systems of its own patients in `patient_domains`. Until you add it with `PUT /operator/sources/{id}`, that sender gets `AR` and keeps its messages.
- An MLLP source whose sender writes times without an offset names its zone in `time_zone`, such as `Europe/Amsterdam`. Without it such a message gets `AR`.
- `annex-x` and `laboratory` together are refused at the start. Name one of them.
- `[etl.code_systems]` names the vocabulary of each code system that SNOMED CT, LOINC, RxNorm and CVX do not cover, such as UCUM and ICD-10.

**6. With mappings of your own.**

- Say where a status goes, `final` and `active` included. A FHIR write that carries one your mapping does not read is refused, and so is an HL7 v2 result that is not final. `$validate` shows what is missing and stores nothing.
- A result your own mapping stored before this release is not found again, so its correction is stored beside it (#3073). Look for the earlier one and correct it by hand.
- Check every condition on an element that repeats (`openehrCondition`). On the way out it asked the first occurrence only, and now it asks each one.

**7. Directly after the upgrade.**

- **Deaths.** When you hand the patients of HL7 v2 senders on to a patient index, send an A31 or A08 with PID-5, PID-7, PID-8, PID-29 and PID-30 once for every patient who has died. Until a message states the death again, an A08 without PID-29 and PID-30 makes that patient read as alive in the index, and nobody is warned.
- **Failures.** Decide who looks at the failures queue every day, and tell them about results that are taken back.
- **OMOP.** Run `ferrobridge cdm init` once against each database. Then [fill it again](https://ferrobridge.eu/docs/operate/upgrades.html#filling-an-omop-database-again-0044): earlier releases wrote "< 5 mg/L" as exactly 5, and rows for things that did not happen to the patient.

##### A result that is taken back

A laboratory takes a result back with `D` (deleted) or `W` (posted as wrong, for example for the wrong patient) in OBX-11. FerroBRIDGE answers `AE` and stores nothing of that message, its other results included. **The old value stands in the record as a valid one**, for everybody who reads it, until a person corrects it (#3073).

1. Ask the supplier of each laboratory system whether it sends `D` or `W`, and whether somebody there sees an `AE`.
2. Look at the failures queue every day for `result-withdrawn`.
3. The entry names the sender and the number of the message (MSH-10), and no patient or value. Ask the laboratory for the patient and the order number (OBR-3), and find the report in the CDR by that number. It stands there as "Receiver order identifier".
4. Correct it in the CDR. Store a new version of the report without that result, or delete the report when all of it belongs to somebody else. The versions before stay readable.
5. Ask the laboratory to send the other results of the refused message again, without the one it takes back.

After a correction by hand, FerroBRIDGE can refuse a later correction of the same report as `correction-unclear`, since somebody changed it in the CDR. Make that one by hand too.

##### With an older FerroTERM

| FerroTERM | What happens to a result |
|---|---|
| 0.8.6 | Each status is stored as what it says |
| 0.8.5 | The same. The state of a care plan and the ICD-10 name `I10` are not translated |
| Before 0.8.5 | Final, preliminary, corrected and cancelled results are stored. A message with a value under `R` (not verified), `S` (partial), `V` (confirmed) or `B` (information added) is refused with `AE`, its final results included. No unverified value is stored as final. A pending test (`I`) is not stored |

The log and the health report name the missing map, `table-hl70085-result-to-observation-status`. A server that holds none of HL7's maps makes FerroBRIDGE answer every message with `AR`, so the sender keeps it.

#### What is new

**Over HL7 v2**

- **Results** (`ORU`, and `OUL` by specimen) are stored with value, unit, bound, reference range, flags, status, specimen, device and times. A result that is not verified (OBX-11 `R`) or partial (`S`) is stored as Partial, and a pending test (`I`) as Registered. None of them reads as final.
- **Corrections.** A result sent again with `C`, or a final one after a preliminary one, takes the place of the old one in a new version of the report. The version before stays readable.
- **Visits** (A01 to A04, A08, A11, A12, A13) are one composition for each visit number, with a death that the messages state.
- **Letters, reports and scans** (`MDM^T02`) are stored unchanged.
- **Vaccinations** (`VXU^V04`) keep vaccine, dose, batch, place, route, who gave it and why one was not given. Observations beside a vaccination are kept as text.
- **An `AA` says what is not in the record.** The answer carries a warning (`ERR`, severity `W`) for each segment that no composition holds, such as an allergy, and for the fields that change how a result or a visit is read. It names the field and never the value, and the failures queue lists it. The side of a specimen (SPM-9) and the place of an observation (OBX-20) are among them.
- **Try a message** with `POST /operator/sources/{id}/try`. It shows what a delivery would store, and stores nothing.
- **A quickstart** starts FerroBRIDGE with FerroEHR, FerroPIX and FerroTERM on one machine: [your first HL7 v2 message](https://ferrobridge.eu/docs/tutorials/first-hl7v2-message.html).

**Over FHIR**

- Several shipped mapping sets run together, by name, in `[mappings] shipped`.
- The patient summary reads the problems, allergies, medication orders, procedures and devices of the whole record, and you can ask for it by the patient's number.
- Searches and the summary cover both records of a merged patient, when the patient index names every pseudonym, as FerroPIX 0.0.74 does.
- A resource has the tag `SUBSETTED` when the record holds more than it shows.

#### What a sender now gets another answer for

Tell the people who run your sending systems before you upgrade. A refused message is stored in no part, and the failures queue says why.

**HL7 v2**

| The message | The answer |
|---|---|
| Registers a patient and holds nothing else to store | `AA`, where it was `AE` |
| Holds a segment, such as an allergy, that the record has no place for | `AA` with a warning for it |
| MSH-11 is not `P`: training, debugging, quality control | `AR` |
| MSH-12 is 2.1 or 2.2, or names no version of HL7 | `AR` with code 203 |
| Another message under a number (MSH-10) that was used before | `AE` |
| A final result again with another value and without `C` | `AE`, the old value stands |
| A correction that does not say for certain which result it means | `AE`, the old value stands |
| A result taken back (OBX-11 `D` or `W`) | `AE`, the old value stands (see "A result that is taken back") |
| OBX-11 `U`, a value with an empty OBX-11, or a value with `I` | `AE` |
| A result whose value cannot be carried, such as a file in OBX-5 (`ED`) | `AE` |
| A culture with more than one organism | `AE` |
| A time that does not exist, or a vaccination dated after its own message | `AE` |
| A vaccination that is changed or deleted (RXA-21 `U`, `D`), or a second RXA behind one ORC from version 2.5 on | `AE` |
| A document event other than T02, such as a replacement | `AR` with code 201 |
| A cancelled admission (A11) of a visit another application wrote in | `AE`, the visit stays |

**FHIR**

| The request | The answer |
|---|---|
| A status or another modifier that would not reach the record | `422` with the name of the element |
| A medicine not to be given, a refuted diagnosis, a vaccination not done, through `$toopenehr` | `422` |
| "No known allergies" and the like | `422`: send the rest without it |
| Two dosages by different routes in one prescription, or two values where the record holds one | `422` |
| A security label above "normal" | `422`: restrict the access in the CDR itself |
| A vaccination without a date and without the reason it has none | `422` |
| An `Encounter` that is `finished` and has no end | `422` |
| A received patient summary or vaccination history through `$toopenehr` | `422` |
| An update over a draft that somebody is writing | `409` |
| An update of one medicine, device or destination of an entry that holds several | `405` or `422` |

**Ids.** Each medicine of an order with several is now a resource of its own, and so is each device of one type. Their ids are made of what they hold. Such an id answers `404` once the medicine or device is changed or removed, and never comes to mean another one. The id of the order itself answers `404` too. A client that keeps ids has to search again.

#### What to check in your records

An upgrade corrects nothing that is already stored. The changelog has the releases and, for most points, a query.

- **An order of several medicines** went out as the last medicine with the doses of all, in the patient summary (since v0.0.17) and the discharge report (since v0.0.22). This query lists every medicine of each order. An order it names more than once has several:

  ```sql
  SELECT e/ehr_id/value AS ehr_id, c/uid/value AS composition,
    i/uid/value AS medication_order,
    a/description[at0002]/items[at0070]/value/value AS medicine
  FROM EHR e CONTAINS COMPOSITION c
    CONTAINS INSTRUCTION i[openEHR-EHR-INSTRUCTION.medication_order.v3]
    CONTAINS ACTIVITY a[at0001]
  ```

- **How a medicine is taken.** The set `mpd` (v0.0.16 to v0.0.43) stored and gave "500 mg when needed, at most four times a day" as 500 mg. An order with two routes went out with the last one on every dosage.
- **`$toopenehr` with a patient summary or a vaccination history** (v0.0.17 to v0.0.43) made two entries of each medicine, an order and an action, and a vaccination that was not given lost that word. If you stored such a composition, correct it by hand.
- **`$toopenehr` with a cancelled prescription, a medicine not taken or a refuted diagnosis** gave it as a plain one, in every release up to v0.0.43. Compare each composition with its original content.
- **Several entries of one kind in one composition.** The second was answered with the content of the first: with `annex-x` in v0.0.30 to v0.0.43, and with mappings of your own over an ADL 2 template from v0.0.6. It takes a composition that another application wrote.
- **An update over FHIR** (v0.0.3 to v0.0.43) could remove the other entries of its composition. The version before still holds them.
- **Entries about somebody else**, such as a diagnosis of the mother, went out as the patient's own in every release with the facade.
- **Laboratory documents with one event too many.** `$toopenehr` with `ferrobridge_eu_lab_composition.context` (v0.0.16 to v0.0.43) made an event of the section's code that nobody sent. FerroBRIDGE no longer reads such a record over that context. The data of the laboratory is whole in the CDR, and [the upgrade page](https://ferrobridge.eu/docs/operate/upgrades.html) says how to repair it.

#### What is not in it yet

**HL7 v2**

- A result that is taken back (`D`, `W`) stays in the record until a person corrects it (#3073). What to do stands under "A result that is taken back".
- Of a segment that is stored in part, only the fields that change how a result or a visit is read are compared with the record. Any other field that is not stored is told to nobody (#3131). [The list](https://ferrobridge.eu/docs/operate/hl7v2-face.html#what-the-record-does-not-hold) is in the book.
- Allergies (`AL1`, `IAM`) and diagnoses (`DG1`) are not stored. The sender is told (#3406).
- A final result (`F`) with an empty value and no unit is stored without a value, and nobody is told (#3448). Ask your laboratory whether it sends such lines.
- A result in several OBX lines, of which one is corrected (`C`) and another not verified (`R`), counts as a corrected, final result (#3435).
- A confidential document (TXA-18) is stored, and nobody is told that it is confidential (#3439).
- Two messages about one patient at the same moment can leave a wrong death in the patient index (#3427). An admission sent again with a new EVN-2 can move the patient back to the admission ward (#3412).
- A visit that names no clinician is refused, and the sender reads "Application internal error" (#3258). An A06, which makes an admission of an emergency visit, is refused, so the visit keeps its old class and ward (#3247).

**FHIR**

- One entry that cannot be given as one resource, such as a laboratory report with several events that another application wrote, still fails a whole search with `500` (#3445). The other results are not given. Read the record in the CDR then, and do not take the `500` for "nothing there".
- The id of an analyte or a specimen is made of its place in the report. When one before it is added or removed, the id can name another one. A client must not keep these ids: search again each time (#3449).
- An update of one resource keeps the other entries of its composition, but can lose a part inside the updated entry that no mapping reads. The version before still holds it (#3262).
- A laboratory result has one id in a search and another beside its report. Use one of the two ways, or a client counts it twice (#3397).
- `$toopenehr` does not refuse an `Observation`, a `Flag` or a device statement that was entered in error, when its mapping has no place for the status. Check the status before you store what it returns (#3216).
- "No known allergies" has no place in the record yet (#3405).

**Only with `[cdr] demographic` on** (it is off by default). Leave it off, or do not write persons over FHIR, until these are repaired:

- A `Patient` who has died is stored and given as living (#3250).
- An address or telephone number that has ended goes out as the current one, and so does a temporary address (#3252).
- An update of a `Patient` removes the link to their record and their relationships (#3267).
- A write of a person or an organisation does not name everything it left out (#3288).

What works from the release as it is, and how each lane was tested, is on [What works today](https://ferrobridge.eu/docs/evaluate/what-works-today.html).

### Added

- `etl fhir` is held to the reference test suite the HL7 FHIR to OMOP guide points
  to, at a pinned commit: 58 of its 68 applicable R4 assertions pass. Two of the
  others contradict the guide (#3023), and eight read an allergy that is no valid R4
  resource (#3044). The suite check names all ten with their issue (#2960).
- Each `etl run` and `etl fhir` records what it was made with: the FerroBRIDGE
  version, the CDM version, the release of the OHDSI vocabulary and, for `etl fhir`,
  the version of the HL7 FHIR to OMOP guide. The run report, the run history, the
  operator API and the console's run page show them (#2967).
- The book lists every departure of `etl fhir` from the maps of the HL7 FHIR to OMOP
  guide with its reason, and the CDM tables a load fills (#2968).
- `etl fhir` writes a `DEATH` row for a patient with a date of death; a month or a
  year alone is written on its last day, as THEMIS asks. The run report counts the
  deaths with no date, the patient records no longer in use and the conditions that
  are over with no end date. An allergy keeps its clinical status in
  `qualifier_source_value` (#2973).
- `etl fhir` writes race and ethnicity from the US Core extensions, by the rules of the
  HL7 FHIR to OMOP guide. A person with several races gets the concept "More than one
  race" and an `OBSERVATION` row for each, dated by the last visit in the input. The
  FHIR package `terminology/omop-values/` moves to 0.2.0 with the two maps this
  needs: load it into the terminology server again, since `etl fhir` refuses to start
  without them (#3000).
- A `NOTE` that `etl fhir` writes for a long text result names the observation or
  measurement it belongs to in `note_event_id` and `note_event_field_concept_id`,
  when the loaded vocabulary holds the vocabulary `CDM`. The run report counts the
  notes that could not name their row (#3011).
- A Caddy overlay of the quickstart, `compose.caddy.yaml` with its `Caddyfile`, serves the bridge and its console over HTTPS on one host name. Caddy is then the only service with a published port (#3020).
- An MLLP source can name the identifier system of a patient number without an assigning authority (`patient_number_system`). The number is asked of the identity source as it came. A number the identity source does not know and a result without a patient are answered `AE` at PID-3, store nothing, make no patient and no EHR, and are listed in the failures queue as `patient-unknown` and `patient-number-missing` (#3053).
- An MLLP source can name the places its sender marks a quality control in, beside the standard's (`control_marks`), so such a result is never stored as a patient's (#3053).
- An MLLP source can name the time zone of its senders (`time_zone`, such as `Europe/Amsterdam`). A time without an offset is read in the zone of MSH-7, or without one in that of the source; such a time was dropped before. A message with a time that no zone is known for is now answered `AR` and listed as `time-zone-missing`, so **name the zone of every sender that leaves offsets out before the upgrade**; the sender keeps the message and sends it again once the source names one (#3054).
- A result dated more than 15 minutes after its own message is answered `AE` and listed as `result-time-after-message` (#3054, #3385).
- **A corrected laboratory result takes the place of the old one.** A result sent again
  with OBX-11 `C` or `A` becomes a new version of the report that holds the first one, with
  the change type amendment. The other results of the report stay as they are, and the
  version before stays readable. The bridge finds the result by the filler order number
  (OBR-3) with the test, and keeps only digests of them. A preliminary result is followed by
  its final one in the same way, a result that comes later joins the report of its order,
  and a result that says what the record holds already is not stored again. Two devices
  (OBX-18) that agree are two results. What a repeated report says beside its results and
  the record does not take in is named in the `ERR` of its `AA`. A correction the
  bridge cannot make for certain is refused, and the reason says that the old value still
  stands. **For a sender:** a final result sent again with another value and without `C` is
  now refused with `AE`, where it was stored beside the first. **At the upgrade:** when your
  CDR has its sign-in on, give the bridge the right to change a composition as well
  (`system/composition-*.cru`), or the CDR refuses a correction (#3073)
- **A laboratory result is stored as what its status says, and one that is not final never
  reads as final.** A result that is not verified (OBX-11 `R`) or partial (`S`) is stored as
  Partial, `preliminary` in FHIR. One such result refused the whole message before, its final
  results too. A pending test (`I`) stands in its report as Registered until its result comes.
  A confirmed result (`V`) is final, and one with information added (`B`) is amended. The later
  final or corrected result takes the place of the earlier one. A report that calls itself
  final (OBR-25 `F`) while a result of it is not is stored as partial, and its sender is told.
  An open result that meets a final one changes nothing, and its sender is told that the final
  one still stands.
  - **At the upgrade:** run FerroTERM 0.8.5 or later, which carries the statuses HL7's own
    table map leaves out. With an older one a result with a status that HL7's map has, such as
    `F`, is stored as before, and one with `R`, `S`, `I`, `V` or `B` and a value is refused
    with `AE`. The log and the health report of the bridge name the missing map.
  - **With a mapping of your own:** a result that is not final is refused with `AE` when the
    mapping stores no status, since its value would read as final. This is new for `P` too, so
    map `Observation.status` before you upgrade (#3074).
- A mapping and an English template for the laboratory results of any HL7 v2 sender, on the
  published archetypes of the openEHR CKM. One report is one composition, with each result's
  value, unit, bound, range, flag, status, times and device. Codes are stored as the sender wrote
  them. The template is under CC BY-SA 4.0, as its archetypes are (#3079).
- An HL7 v2 laboratory result reaches the record with no mapping written. A bridge that takes HL7
  v2 messages and names no mapping runs the shipped set `hl7v2-laboratory`, and a sender that
  names no profile goes to it. A mapping that a site names takes its place (#3079).
- A laboratory report that came in over HL7 v2 goes out as FHIR with the normal range of each result,
  and a missing result with its reason (#3079).
- **An HL7 v2 quickstart.** `compose.quickstart.yaml`, an overlay of `compose.yaml`, starts FerroBRIDGE with the released FerroEHR, FerroPIX and FerroTERM on one machine. [Your first HL7 v2 message](https://ferrobridge.eu/docs/tutorials/first-hl7v2-message.html) registers a patient, sends a laboratory result and reads it back from the record and as FHIR. CI runs the commands of that page, and a release without the result is not tagged (#3079).
- A laboratory report that came in over HL7 v2 is found over FHIR: `DiagnosticReport` by `patient`, `code` and `date`, with its results through `_include=DiagnosticReport:result` (#3079).
- The example in the header of `compose.yaml` names `hl7v2-laboratory` beside `annex-x`. A site that added `[hl7v2]` to it stored no result (#3079).
- Several answers to one test, a repeated OBX-5, are each stored as a value of that one result by
  the shipped laboratory mapping (#3079).
- The HL7 v2 face stores the visit an ADT message tells of as one composition per visit number. A01 and A04 open it, A02, A03, A08, A12 and A13 write a new version of it, and A11 withdraws it, in any order of arrival. The shipped set `hl7v2-visit` runs by default, as `hl7v2-laboratory` does (#3086).
- An HL7 v2 message that is accepted while its visit is not kept says so to the sender: the `AA` carries an `ERR` segment of severity `W` at PV1-19 (#3086).
- A letter, a report or a scan that arrives as MDM^T02 is stored unchanged with no mapping written: a
  bridge that takes HL7 v2 messages and names no mapping runs the shipped set `hl7v2-document`, with an
  English template on published CKM archetypes. A file keeps its bytes, text keeps its lines, and
  a document with a part that cannot be kept is refused whole. A message that
  changes, replaces, cancels or only announces a document is refused by its event (#3087).
- In `fhirconnect`, a FHIR `date` pairs with a `DV_DATE_TIME`, and a FHIR text comes in as a `DV_TEXT` at a coded node that takes one (#3088).
- A letter or a vaccination that an HL7 v2 sender sends again in a new message is stored once. A letter that comes again under its number (TXA-12) once it is signed (TXA-17) becomes a new version of the same composition, and so does another status before that from a newer message. A signed letter is never replaced by an unsigned one, and a letter without any text is refused. A registry that sends the whole list of a patient again adds only the new vaccinations. One that was corrected stays as it stands, with a warning to the sender and an entry in the failures queue until a person settles it. A letter with other text under the same status is refused with `AE`. A vaccination that may correct one that stands, and that the message does not tell apart from it, is stored and the sender gets a warning. A letter that names a parent document (TXA-13), or that has the number of a letter of another patient, is stored as a letter of its own, with a warning (#3087, #3088).
- FerroBRIDGE ships a mapping and a template for vaccinations over HL7 v2 (`VXU^V04`): the project `hl7v2-vaccination` and `ferrobridge_vaccination.v1.0.0`, made of published CKM archetypes. Each vaccination becomes one composition with its vaccine, time, dose, batch, maker, expiry, route, body site, the place where it was given and who gave it. One given, one given in part and one not given are three steps of the archetype, and one told from history carries its source. A bridge that takes HL7 v2 messages and names no mapping runs the set by itself. The patient summary lists them among the immunisations (#3088).
- After a merge of two patients is undone, FerroBRIDGE finds the results that stand
  with the wrong person, and you can move each one to the right record. They are in
  the failures queue of the console, in the lane **Patient record**, and nothing moves
  without your decision. The composition is committed in the right record first and
  deleted in the other one after that, with your reason in both. A change to such a
  composition is refused until you decided. The client of the bridge needs the right to
  delete a composition for a move (#3091).
- A FHIR read of a `Patient` that the patient index merged into another one now says
  so: `active` is false and `Patient.link` names the survivor with `replaced-by`. Turn
  it on with `[identity_source] pdqm = true` when your patient index answers PDQm
  (ITI-78) under the same base, as FerroPIX does (#3092).
- The family demo, `e2e/family/run.sh`: the released FerroEHR, FerroPIX,
  FerroTERM and FerroSMART with FerroBRIDGE and one made-up patient. It says
  per lane whether the result is there, and a release runs it before it tags.
  Every product runs with its sign-in on, and the book lists the rights the
  bridge needs in the CDR (#3093).
- `compose.yaml` starts the FHIR facade: the `facade` profile adds the state store with
  its certificate, password and keys, and the header shows a complete configuration.
  The `summary` profile fetches the published FHIR packages the patient summary is
  checked against, each held to its sha256 (#3094).
- `[mappings] shipped` names the mapping sets of FerroBRIDGE a deployment runs, more
  than one at a time and beside its own files. The start and every reload check that
  the CDR serves their templates as shipped. With `[mappings] store_templates` the
  server stores one the CDR lacks over the published openEHR API; `ferrobridge
  mapping templates` writes them to files for the administrator of the CDR. A template
  the CDR holds is never replaced. Until the CDR serves one, only the mappings that
  need it wait: their requests may be repeated, and the log, readiness, the operator
  API and the console name it (#3094).
- The patient summary by the patient's number: `GET /fhir/Patient/$summary?identifier=[system]|[value]`. The name, date of birth and sex come from the identity source over IHE PDQm (ITI-78), so a CDR that holds its patients by pseudonym needs no demographics (#3094).
- **A patient summary gives your own code systems by their address.** A code kept in the record under a short name of its code system now goes out by the address your terminology server registers for that name. A name nobody registers stays as recorded, and the narrative of the section says so (#3098).
- `POST /operator/sources/{id}/try` takes one HL7 v2 message through every step of a delivery with the settings of a source, also a paused one, and stores nothing. The answer shows the compositions, the results, everything that would not be stored, whether the patient is known and has a record, and the refusal the sender would get (#3119).
- **Breaking:** Set a key in `[[state.numbers.keys]]` before you upgrade:
  the FHIR facade and the HL7 v2 face refuse to start without one, and
  `openssl rand -base64 32` makes it. FerroBRIDGE now keeps under which patient
  number each composition came in, sealed under that key, so a result can be
  found again after a merge of two persons is undone. The book says what is kept,
  why, and when it is gone (#3128).
- `ferrobridge-hl7v2`: `mllp::sender::send_tls` sends an MLLP message over TLS with a client certificate, to a peer whose certificate and name are checked first, and `mllp::tls::connector` builds its configuration (#3147).
- An observation beside a vaccination over HL7 v2 (an OBX of a `VXU^V04`), such as who paid for the dose or a reaction to an earlier one, is kept word for word with the vaccination, in the composition's `feeder_audit`. No query finds it by its meaning, and the answer to the sender says so, as information. An application should show it beside the vaccination (#3156).
- `annex-x` and the patient summary keep the `verificationStatus` and the `clinicalStatus` of a `Condition`, and the `status` of a `MedicationStatement`, in both directions (#3157).
- The range of a numeric laboratory result (OBX-7) is stored as the bounds of its value when the
  sender writes numbers, such as `3.5-5.6`, `<5` or `>60`, in the unit of the result. A range in any
  other form stays the text it was, and the message's counts name it as `text-range` (#3169).
- The flag of a numeric laboratory result (OBX-8) is also its normal status when openEHR has the same
  flag: `HHH`, `HH`, `H`, `N`, `L`, `LL` and `LLL`. Every flag stays stored as it was sent (#3169).
- In a FHIRconnect mapping, a method of `type: NONE` below a method that chose the kind of a value
  keeps that kind for the paths under it, whatever FHIR element it names itself (#3169).
- A result whose value another mapping replaced in the composition counts as lost, so its message is
  refused. Before, both counted as stored (#3169).

### Changed

- The README and the book's introduction say that FHIR goes to OMOP through the maps
  of the HL7 FHIR to OMOP guide, with no openEHR in between (#2924).
- `etl fhir` brings several FHIR sources together in one OMOP database. The name in
  `[etl] source` is part of the key of every row, so the `Patient/1` of two hospitals
  stays two people, each with their own visits and providers. Run the job once for
  each source. A second source was refused. A database filled by 0.0.43 or earlier has
  keys without the source and is refused: make the CDM and its bridge schema again and
  load it again (#3004).
- A card's title in the console is a heading for a screen reader, and the sidebar opens the group of the page you land on (#3006).
- **Breaking:** The console writes the family's log to standard output and no longer reads Laravel's log channel or the `OTEL_*` variables. `LOG_FORMAT` and `LOG_LEVEL` or `RUST_LOG` keep their meaning. Each request has one line with its route, status, duration and id, and no line names a path or a query (#3021).
- The console runs on Laravel for Rust 0.5.0 (#3021).
- A page of the console loads only the components it draws: the first visit to the sign-in page takes 308 kB of script and style instead of 485 kB (gzip) (#3021).
- Mapping an HL7 v2 segment copies less: the row names, the segment id and the rows of a map are read from the loaded maps instead of copied for each value, and the path of each value is looked up once instead of once for each of its steps. In `ferrobridge-hl7v2` 0.63.0 `RowRef`, `Map::id`, `Row::source`, `Row::target_code` and the ids of `Mapped::applied` are `&'static str`, and `Location::segment` is a `Cow<'static, str>` (#3033).
- The console is built on `@ferrohealth/ui` 0.35.5: a dialog and its buttons stay on a small screen, also with the keyboard open, and a day without a time is that day in every time zone (#3036).
- The HL7 v2 quickstart (`compose.quickstart.yaml`) runs FerroPIX 0.0.74, which states the pseudonyms of merged persons. Make a backup first when you keep data in it: its first start writes the matching fields of every record again, and 0.0.73 cannot read them (#3090).
- A patient index may answer every pseudonym of a merged patient. FerroBRIDGE takes the
  one that is not marked `old` (`Identifier.use`) and refuses an answer that leaves open
  which one is current. Until now two pseudonyms in one answer refused the patient (#3092).
- A shipped mapping set runs without its patients, professionals, related persons and organisations when `[cdr] demographic` is off. It refused to start before (#3094).
- **The HL7 v2 face no longer starts without a terminology server.** If you run `[hl7v2] enabled = true` without a `[terminology]` section, `serve` and `config check` now refuse and name the missing section. Before, such a bridge stored messages without their sex, status and flag codes and still answered `AA`. Point `[terminology]` at a server that holds HL7's v2-to-FHIR maps; FerroTERM 0.8.2 and later carry them in the image. While that server does not answer or holds none of the maps, a message is answered `AR` and the sender sends it again. One that lacks some is reported by name in the log and by the readiness indicator `hl7v2-table-maps` (#3097).
- **If you load FHIR into OMOP, state the vocabulary of your code systems in `[etl.code_systems]`.** The bridge no longer holds a list of its own for eighteen of them, since nobody publishes one. SNOMED CT, LOINC, RxNorm and CVX are worked out from the guide's maps and your own `CONCEPT` table. Any other, UCUM for units and ICD-10 among them, needs a line, or its codes write concept 0. The run report counts them by system. [The book](https://ferrobridge.eu/docs/integrate/omop-fhir-load.html#your-code-systems) says where to find each address (#3098).
- One CONTRIBUTION can now delete a composition beside the ones it creates and
  changes, the ground for a message that takes back what an earlier one sent.
  The audit of a CONTRIBUTION that mixes changes states a modification, where it
  stated a creation (#3113).
- An MLLP source names the identifier systems of its own patients in `patient_domains`, and a message that names its patient in none of them is answered `AE`. The domains count for that source alone: `identity_source.source_domains` now holds for the callers of the FHIR facade only. After the upgrade, a stored MLLP source answers `AR`, so its sender keeps each message, until you add the field with `PUT /operator/sources/{id}`: the source's own `document` with for example `"patient_domains": ["https://example.org/fhir/sid/mrn"]`, its `ETag` in `If-Match` and a reason in `Ferrobridge-Reason`. No restart is needed. The log, `/health/info` and `GET /operator/sources` name each source that lacks it (#3116).
- A domain the identity source does not know is refused as `422` naming the domain. It was a `502` (#3116).
- Creating, changing and deleting an inbound source each need a reason in the `Ferrobridge-Reason` header, and every version of the source keeps it (#3117).
- `ferrobridge-hl7v2`: `mllp::listener::serve_tls` asks for its acceptor at each connection, so a renewed certificate needs no restart of the listener (#3147).
- A certificate names an HL7 v2 or webhook sender by its whole DNS name. A wildcard certificate no longer names one (#3147).
- The patient summary template is `openEHR-EHR-COMPOSITION.ferrobridge_patient_summary.v1.1.0`. **To do for a site that loaded `v1.0.0` by hand:** load `v1.1.0` beside it, with `ferrobridge mapping templates --directory DIR annex-x` and an upload of the file, or turn on `[mappings] store_templates`. Replace nothing: records under `v1.0.0` stay, and are found and read (#3157).
- A mapping reads the records of every version of its template with the same major version (#3157).
- The start, a reload and `config check` refuse two mappings that claim one FHIR profile when no caller could choose between them: two shipped sets, or two contexts over one template. The error names both, their sets and templates, and what to do. Such a pair started before, and each resource with that profile was refused with `422`. **To do for a site that names both `annex-x` and `laboratory`:** name one of them (#3186).
- Neither report of the shipped set `test-report` could ever be written: its two mappings claimed the plain R4 `DiagnosticReport` over one template, so each write was refused with `422`. Each has a profile of its own now. **To do for a client that writes one:** claim `https://ferrobridge.eu/fhir/StructureDefinition/spirometry-report` or `https://ferrobridge.eu/fhir/StructureDefinition/ecg-report` in `meta.profile` (#3186).
- A write refused because two mappings claim its profile names both templates and the header `X-FerroBRIDGE-Template-Id` that picks one. The profiles FerroBRIDGE names itself (`ecg-report`, `spirometry-report`, `hl7v2-laboratory-report` and `hl7v2-visit`) have a `StructureDefinition` now, served at their own URL, so a resource that claims one can be validated (#3186).
- Of several identifiers of a report, a request or an organisation the first one in use is stored, not `old` or `temp`, and the answer names the others. The last one was stored. The Study Instance UID of an imaging study is taken by its DICOM system or type, so an accession number never stands in its place. A UID sent with neither is no longer stored, and the answer names it (#3215).
- An allergy with several categories is stored with none, and the answer names them: the archetype holds one, and "food" alone would be wrong for an allergy that is also to a medicine (#3215).
- The discharge report template is `openEHR-EHR-COMPOSITION.ferrobridge_discharge_report.v1.2.0`, with the status of a diagnosis (`CLUSTER.problem_qualifier.v2`) in it. **To do for a site that loaded `v1.1.0` by hand:** load `v1.2.0` beside it, or turn on `[mappings] store_templates`. Replace nothing: records under `v1.1.0` stay and are read (#3222).
- The template of the single resources is `openEHR-EHR-COMPOSITION.ferrobridge_ehds_record.v1.1.0`, which has a place for the batch of a vaccine and for where it was given. **To do for a site that loaded `v1.0.0` by hand:** load `v1.1.0` beside it, or turn on `[mappings] store_templates`. Records under `v1.0.0` stay, and are found and read (#3225).
- A `DeviceUseStatement`, or any other resource, that says an element is not known no longer comes with a warning that something is `incomplete`: the record holds no such value, so the `OperationOutcome` says it as `information`. A mapping row that only runs into openEHR is no longer named to a reader of the FHIR side (#3233).
- **Before you upgrade: the CDR account of the bridge needs read on `GET /ehr/{ehr_id}/versioned_composition/{versioned_object_uid}/version`.** Every read, the patient summary, the OMOP load and every outgoing event ask this route of ITS-REST 1.1.0, and fail without it. A token with `system/composition-*.r` covers it; a CDR or a gateway that grants its routes one by one needs a rule for it (#3248).
- A read of a resource asks the CDR once where it asked twice, because the version it reads carries its commit time. A search of a patient asks the CDR one query for each search declaration, as before, when the matches fit the page: that query names the drafts too. A search by a parameter read inside an entry, such as `code`, a page with more after it, a count and a search that names no patient ask one more query for the drafts: without it, a draft from which the searched code was removed would hide the finished entry (#3248).
- The HL7 v2 quickstart (`compose.quickstart.yaml`) runs FerroEHR 6.0.0-rc17, whose database image moves with it. Make a backup first when you keep data in it: the first start brings a store of 6.0.0-rc16 up to date (#3313).
- `feeder_audit.feeder_system_audit.time` of every record FerroBRIDGE writes is the moment it handled
  the message. What a time or a composer that nobody stated was filled with stands beside it, in
  `other_details` of the same audit (#3370).

### Fixed

- The console's Runs page reaches every recorded run: `GET /operator/etl/runs` takes `kind`, `state`, `offset` and `limit` and answers the `total` the filters select, where it stopped at the newest 50 before. The audit trail's CSV holds every action the filters select and no longer stops at 10,000 rows (#2995).
- A day of the audit trail's Date filter is a day in the time zone the page shows times in, for the list and the export, and no longer a UTC day (#2997).
- The console's overview counts every OMOP ETL run that finished today or yesterday, where it read only the newest 50 runs before (#3006).
- A sign-in the bridge no longer accepts is said to be that in the console, with a way to sign out and in again. The page called the bridge unavailable before (#3015).
- Behind a proxy that ends TLS, a refused form in the console goes back to its own page over `https`. Name the proxy in the console's new `[server] trusted_proxies`. It is empty by default, and a forwarded header from any other address is ignored (#3020).
- A result with a bound, such as "< 5 mg/L", no longer reads as an exact 5.
  `etl fhir` lost it always, and `etl run` where the OMOCL mapping names no
  `operator_concept_id`. `MEASUREMENT` now always has the operator, and
  `OBSERVATION`, which has no column for it, holds the text `<5` and no number. A
  percentage keeps its bound between openEHR and FHIR, both ways. Fill your OMOP
  databases again to get the bounds; percentages that came in over FHIR or HL7 v2 have to
  be sent again too. The upgrade page of the book says how (#3027).
- On a phone, a figure or a time under the first cell of a table row in the console stands with its column's name, such as "Last run: 412" on the OMOP tables page. It stood there alone (#3032).
- **Breaking:** Run `ferrobridge cdm init` once against each CDM database after the upgrade. Until then no `etl run` or `etl fhir` starts, and the refusal names this command. An ETL run is now in the run history from its start and shows how it ended: finished, broken off with what stopped it, or never ended when its process died. Before, a run that stopped left one line in the log, and the console went on with the run before it (#3036).
- A run resolves a failure only when it committed the composition or found it committed. A full run closed every failure it did not refuse, also one whose composition the query no longer returned. Such a failure now stays open and says that the last run did not read it, until an operator dismisses it (#3037).
- A refusal that names no composition, such as a row that cannot be read or a refused visit, is in the failures queue under its run, also one of the load after the change feed. The empty queue no longer says that every record was mapped; it names the last run (#3038).
- A FHIR resource that `etl fhir` refuses is in the failures queue, and the report and the run's page name it by its `type/id`, or by its place in the input when it has no id. They named it by a derived UUID, and the queue did not hold it. The report counts the refused resources by type. Both `etl run` and `etl fhir` close on standard error with how many records they read and refused (#3040).
- An OMOP database no longer gets a row for what did not happen to the person. `etl run`
  wrote an entry about someone else, such as a foetus or a donor, as the patient's own; a
  mean or a total of an interval as one measured value; and an action that was planned,
  cancelled or stopped as performed. `etl fhir` did not read `Observation.focus`, a subject
  that is no patient, or a component whose value is absent. Each is now left out and
  counted in the run report by its reason. Every release up to 0.0.43 wrote such rows, so
  fill your OMOP databases again: the upgrade page of the book says how (#3043).
- The HL7 v2 face takes production messages alone. A training, debugging or quality control message (MSH-11 other than `P`) was mapped and stored like a patient result; it is now answered `AR` at MSH-11, nothing of it is stored, and the failures queue says why. A message with an empty MSH-11 is refused the same way. A result of a specimen that is not a patient's own, such as a control or a pool (SPM-11, OBR-15.7 or SAC-6.7 other than `P`), is answered `AE` and not stored either. Earlier versions kept no trace of MSH-11, so only the sender can tell which of its earlier messages were tests or controls. In `ferrobridge-hl7v2` 0.63.0 `ErrorCode` gains `UnsupportedProcessingId` (`202`) and `DuplicateKeyIdentifier` (`205`), and `Message` gains `processing_id` (#3048).
- Two HL7 v2 senders, or two devices behind one sender, that use the same message number no longer lose a result. The bridge took them for one message, answered the second `AA` and never stored it. A repeat is now recognised by the sender, the device, the message type, MSH-10 and the content; a sender that uses a number again for another message is answered `AE` at MSH-10, and the failures queue says why. No page of the bridge shows what earlier versions lost: the HL7 v2 page of the book says how to look for it in the log and the CDR. A message committed before the upgrade and sent again after it is stored a second time, so let every sender empty its queue first (#3049).
- An HL7 v2 result sent as text (OBX-2 `ST`, `FT` or `TX`) keeps its value. The guide's row for it never ran, so the result was stored without a value and the sender answered `AA`. A message with a result whose value the bridge cannot carry, such as a document inside the message (`ED`), which the guide writes into an extension a FHIR R4 reader may ignore, is now answered `AE` at that OBX and stored in no part. Earlier versions stored the message without it, which no page of the bridge shows: compare a report with the sender's own. A file inside a result is not stored yet (#3072). In `ferrobridge-hl7v2` `Outcome` gains `ValueLost` (#3050).
- **The FHIR form of an HL7 v2 laboratory message links each report to its results.** Every `DiagnosticReport` the bridge makes of a message now has a `result` reference to each Observation of its own order, and to no other order's. An order without an ORC segment keeps the numbers of its OBR (OBR-2 and OBR-3), which were lost. This is the form a mapping reads. A mapping that reads the results through these references stores them (#3154) (#3052).
  - A condition of the guide that names another segment, such as "if ORC-3 is not valued", is now answered from the segment's own order. In a message with several orders it could take the ORC of the first one.
- **An HL7 v2 message of version 2.1 or 2.2 is refused.** It was read with the tables of 2.9.1, in which some fields mean something else, so a value could land in the wrong place under an `AA`. The answer is now `AR` with code `203` at MSH-12, and it names the versions that are read: 2.3, 2.3.1, 2.4, 2.5, 2.5.1, 2.6, 2.7, 2.7.1, 2.8, 2.8.1, 2.8.2, 2.9 and later. A version between two of these that was never one of HL7's, such as 2.5.2, is refused too. The failures queue lists the message under `version-not-read` (#3068).
  - **What to do:** when a sender of yours writes 2.1 or 2.2 in MSH-12, have it send one of the versions above, and look at what it sent before.
- The time a result was analysed (OBX-19) is stored as the analysis time of the result. The HL7 v2-to-FHIR guide gives the name of its extension as a remark, so the bridge wrote the time where the name belongs, and the record held no analysis time (#3073)
- An HL7 v2 result that withdraws an earlier one (OBX-11 `D` or `W`, such as a result sent for the wrong patient) is no longer stored as a result. The message is answered `AE`, nothing of it is stored, and the failures queue lists it as `result-withdrawn`, so a person corrects the record (#3073).
- `etl run` no longer writes a laboratory result that is pending, partial, preliminary,
  cancelled or entered in error as a measurement, nor any result of a report that was entered
  in error. It is left out and counted in the run report
  by its reason, as `etl fhir` does already. Fill your OMOP databases again to take the
  earlier rows out (#3074).
- A clinician whose number names its authority by an OID or a UUID alone (`XCN.9` as
  `&2.999.8&ISO`) keeps that number as an identifier of the composer. It was left out, and a CDR
  that asks who made an entry refused the message (#3079).
- In a FHIRconnect mapping, a path below a value of several possible types now means the type
  that the enclosing mapping converts, and a `manual` can set the kind of a `DV_PROPORTION`
  (#3079).
- A result with no value whose element allows several types keeps the reason as a null flavour
  (#3079).
- A FHIR concept with no code is stored as a text where the template allows a coded text or a
  text (#3079).
- **A code system in an HL7 v2 message is written by its URI.** The bridge asks the terminology server for it: `LN` arrives as `http://loinc.org` and `UCUM` as `http://unitsofmeasure.org`, where the record held the short names. A name the server does not know stays as it was sent and is counted as `code-system-unresolved` (#3083).
  - **What you do:** run FerroTERM 0.8.6 and name the one path `/usr/share/ferroterm/hl7v2` in `FERROTERM__TERMINOLOGY__CODE_SYSTEMS`. It holds HL7's tables, their maps to FHIR and the corrections, so you no longer pack or load FerroBRIDGE's value package. Take that package out: two of its maps are in FerroTERM's image now.
  - Only a system that writes HL7 v2 from FHIR still needs the package (`eu.ferrobridge.hl7v2.values` 0.3.0), which holds the five maps for that direction.
  - In `ferrobridge-hl7v2` `Outcome` gains `CodeSystemUnresolved`, and `ferrobridge-term` gains `Client::code_systems`.
- An HL7 v2 patient message (ADT) whose patient the inbound intake stored is answered `AA`, also when no mapping takes another part of it. It was registered and answered `AE`, so the sender took a registration that worked for one that failed. With `[inbound]` off the refusal now says so, and the failures queue lists it as `patient-not-registered` (#3084).
- A FHIR `Coding` without a display that goes into a `DV_TEXT` gets its text from the terminology server, as a `CodeableConcept` does. Before, the resource was refused (#3086).
- The `ERR` segment of an HL7 v2 answer names code 207 as the standard's table 0357 does: `Application internal error` (#3086).
- An HL7 v2 or FHIR clinician who is named by a number or a name, and by no resource, now
  takes part in the visit or entry as `PARTICIPATION` with that number and name. A mapping
  with `participationsFunction` skipped such a reference before (#3086).
- In a FHIRconnect mapping, a `followedBy` child that reads another element of the resource than
  its repeating parent now reads it for every occurrence. Before, a single element was left out
  and a repeating one was paired by its position. Coming out of openEHR such a child now writes its
  element, where the run stopped before (#3087).
- A vaccination message over HL7 v2 (`VXU^V04`) says what became of each vaccination. Earlier versions dropped every one of them before it reached the CDR: R4 requires the patient of an `Immunization`, and the v2-to-FHIR guide writes none. What they showed of such a message, in a dry run for example, was wrong in three ways. A refusal with a reason (RXA-18) and no completion status read as a vaccination given. A dose given in part (RXA-20 `PA`) read as a whole one. A vaccination told from history (RXA-9) read as one given now. A refusal reason now always means `not-done`, a partial dose carries `isSubpotent`, and a history record says so in `primarySource` and `reportOrigin`, read from the CDC table `NIP001`. A resource that requires its patient or subject refers to the message's one `Patient` (#3088).
- The amount of a vaccination that was not given (RXA-6) is no dose of it. An amount without a unit (RXA-7) is kept as the sender wrote it, in the extension `originalText` of the dose, and no longer reads as a quantity (#3088).
- A message that changes or deletes a vaccination sent before (RXA-21 `U` or `D`) is answered `AE` and nothing of it is stored. The failures queue lists it as `vaccination-changed` or `vaccination-deleted`. A person corrects the record. With `unmapped_entries` set to `refuse`, a message whose orders or diagnoses earlier versions dropped for want of a patient is now refused when no mapping takes them (#3088).
- A search, a document query, a `patient/` token and `$summary` cover every EHR of a person into whom another was merged. The patient index has to state every pseudonym of the person, the merged ones with `Identifier.use` `old` (PIXm 3.1.0 §2:3.83.4.2.2.1), as FerroPIX does from v0.0.74. A summary is refused when one of those EHRs cannot be read. Anything new goes to the EHR of the current pseudonym. When only the merged person has one, `ehr_policy = "create_on_first_write"` makes it, and `"existing"` refuses the write with `422`, or `AR` over HL7 v2 with the reason `patient-merged-without-record` (#3090).
- A result, a letter or a visit that comes again after a merge changes the one that stands, in the record where it stands and under either number. Before, a correction was refused as another patient's, and a final result with another value was stored beside the old one with `AA`. One message that changes something in both records is refused with `AE` (#3090).
- A vaccination of a merged patient that comes again under either number is not stored twice (#3090).
- A registration message (ADT) of the survivor makes their EHR when only the merged patient had one (#3090).
- After an undone merge, results in the wrong record are listed as well when nothing ever came in under the survivor's own number. The patient index is asked by the pseudonym of the record (#3090).
- No refusal of an EHR that is missing names the pseudonym of the patient any more (#3090).
- **Breaking:** a search by pseudonym (`patient=[pseudonym]`, without a `Patient` party context) asks the patient index for the person's other pseudonyms (ITI-83). With an index that refuses that question, such a search fails with `502`, and the bridge says so at its start. FerroPIX answers it from v0.0.74. **Upgrade in this order:** FerroEHR to 6.0.0-rc17, FerroBRIDGE, then FerroPIX to v0.0.74 right after it, with every old FerroPIX server stopped before the new one starts. FerroBRIDGE up to v0.0.43 finds no merged patient beside FerroPIX v0.0.74. An index that knows nobody by the pseudonym does not fail the search: the answer then carries a warning (#3090).
- A search for `Observation` finds the laboratory results that came in over HL7 v2, by patient, category, code and date. Before, it answered with none of them and no warning: only a search for `DiagnosticReport` reached them. Such a result claims the profile `hl7v2-laboratory-result`, which is read and searched and never written. It has another id than beside its report, and it does not name its specimen: use a search for the results or one for the reports, never both (#3397) (#3090).
- The outbound FHIR lane sends each result and each specimen of a laboratory report once, with the report. With the set `annex-x` it sent each of them twice, under two ids, and with the set `laboratory` the report itself too. The next version of such a report that goes out deletes the second copies at the endpoint. When the endpoint refuses a deletion with a `4xx`, everything else of the event arrives all the same, the other deletions of a deleted report included, and the event is parked with the name of each resource that stays (#3090).
- With the set `laboratory`, a report that goes out inside its document names the order it answers in `DiagnosticReport.basedOn`, and a received document keeps that order (#3090).
- `$tofhir` maps a composition by the context that holds the others of its template, so a laboratory report no longer answers that several contexts claim it (#3090).
- A result of a laboratory report that is entered in error is `entered-in-error` over FHIR, and one of a cancelled report is `cancelled`, for a report that came in over HL7 v2. Before, a result that was final itself still read as `final` (#3090).
- A laboratory report that is `corrected`, `appended` or `partial` goes out as a `Composition` that is `amended`, or `preliminary` for the last. Before, the set `laboratory` refused it. A `registered`, `cancelled` or `unknown` one is still refused, since a document has no such status (#3090).
- A search by a code or another value of one entry never answers the other entries of its composition when the CDR writes a node in another form than the bridge does: a whole number without its fraction, or a type left out. When the composition does not hold the node that matched at all, the search fails with `502` (#3090).
- A `Consent`, a `$validate` and a call with the token of the patient themselves no longer ask the patient index for the other pseudonyms of the person, which they do not use (#3090).
- `annex-x` finds a `Condition` by its `code`. A search by code system also finds a
  record the facade stored itself, which names the system by its URI: a LOINC or SNOMED
  CT code of the shipped sets was looked for under the openEHR terminology name alone
  (#3094).
- A FHIR write that names no healthcare provider is recorded as the one of the caller's token, or else of `[facade.custodian]`. FerroEHR refused such a write from a system client with `422` (#3094).
- A search by code finds a diagnosis whose codes stand in the `mappings` of its text, which is how the facade stores a posted `Condition.code`. It found none before (#3094).
- The patient summary (`GET /fhir/Patient/{id}/$summary`) no longer says that a patient has no known allergies, problems or medicines when nobody recorded anything. Until now the IPS form, the default, gave each of these sections the reason `nilknown` when the record held nothing for it, and gave it to all of them for a patient without an EHR; HL7 defines that code as a clinician's statement that there are none. Such a section now carries `unavailable`, as the IPS guide 2.0.1 asks, and its narrative says that nothing is recorded and that this does not mean the patient has none. The European forms kept their right code, `unknown`, and get the same narrative. A summary written before this release may have been stored or shown elsewhere: do not read `nilknown` in it as "none", tell whoever received one, and ask for the summary again (#3102).
- The patient summary (`GET /fhir/Patient/{id}/$summary`) lists the problems, allergies, medication orders, procedures and medical devices of the whole record. Until now it read only compositions of FerroBRIDGE's own patient summary template, so a diagnosis or an allergy recorded in any other template was missing, and the summary did not say so. It now reads every current composition that can hold such an entry and finds each entry by its archetype, under any section or none, and the section names the document and the date an entry comes from. What it finds and cannot list is counted and named by archetype: another version or a specialisation of an archetype, an entry the mapping refuses, an entry about another person, and a medication action that does not say whether it is a medicine or a vaccine. An entry two compositions hold is listed once when both carry the same uid or the same identifier of the originating system and record the same; otherwise both are listed. A global exclusion the record states, such as "No known history of adverse reactions", is quoted, and an IPS section it leaves empty carries `nilknown`. Ask again for a summary you kept from an earlier release: it can lack what the record holds. A summary of a long record takes more reads of the CDR than before (#3106).
- `eehrxf` gains the module `record`: `record::gather` finds the entries of a patient summary in the compositions of any template and answers the compositions its EPS project maps, with what it cannot place (#3106).
- **An HL7 v2 result of several lines is stored whole**, such as a microbiology or radiology report (#3109).
  - The repetitions of a text (OBX-5 of type `TX` or `FT`) are its lines, in their order and with the empty ones, in one text with line breaks.
  - The formatting commands of an `FT`, such as `\.br\`, become line breaks. The separator `^` ends a line there, as HL7 v2.4 §2.10.6 has it.
  - **A text is never cut off (#3182).** A `^` or `&` that the sender did not escape stays in the text: `No growth & see note` was stored as `No growth`, and the message was answered `AA`. This holds for a result, a note (NTE-3) and the name of a code. In v0.0.4 to v0.0.43 the text of a result did not reach the record at all, and any other text was cut in this way.
  - A result of another type of which a part would be dropped, such as a number of two parts, refuses the message by name. The bridge also holds every text it copies from a message, of any field, against the words the sender wrote, and refuses the message when one is missing.
  - Several coded answers to one question become a component each. The laboratory mapping FerroBRIDGE ships stores each of them. Several numbers in one OBX-5 are refused by name, as before.
- **A result or a visit that follows its patient's registration waits for it.** The bridge answers a registration once it holds it and applies it a moment later. A message that arrived in between was refused as `patient-unknown`, although the patient was on the way. It now waits for that registration, 5 seconds at most (`[hl7v2] registration_wait`), and is then stored, or answered `AR` so the sender sends it again. A registration that failed for good refuses the message with its reason (#3111).
  - The state store gains an index (`0019`). Nothing is asked of you.
- **The results of HL7 v2.4 messages are stored.** No earlier version stored one, over MLLP or in the dry run. The definitions put the orders of a 2.4 result message inside the visit, so no result was found. Such a message was answered `AE`, or `AA` when a mapping of yours took another part of it, such as the visit (#3114).
  - **What else was wrong:** 84 message structures placed later groups inside earlier ones. Beside the results (ORU_R01, OUL_R21) these are the admissions (ADT_A01 to ADT_A06), laboratory and general orders (OML_O21, OMG_O19) and medication messages (RAS_O17, RDE_O11, RDS_O13, RGV_O15) of 2.4, the specimen results (OUL_R21 to OUL_R24) of 2.5, and appointments (SIU_S12) of 2.3.1. A part in a wrong place was left out and only counted.
  - **What to do when senders of yours speak one of these versions** (MSH-12), after the upgrade:
    - **A message answered `AE`** stored nothing. The failures queue holds it by its MSH-10, and the sender keeps the answer too. Ask the sender to send it again.
    - **A message answered `AA`** stored a part. The log has one line for it, `message acknowledged`, with its MSH-10 and how many parts were committed and skipped; no line says which part was missing. Sent again, the part that was stored is stored a second time, as with every message from before this upgrade. So look the patient up in the CDR first, by the MSH-10 in `FEEDER_AUDIT`, and have the missing results sent under a new message.
  - In `hl7v2-types` the ids and paths of the moved groups change.
- **HL7 v2 patient events had no check on the domain of the patient number.** An ADT message (A01, A04, A05, A08, A28, A31, A40, A47) was stored in the inbound intake under whichever identifier system it named, also one of another sender or one the configuration did not accept. A sender with a proven route could so register, change or merge a patient by the numbers of another system. Such a message is now refused with `AE`, and nothing is stored. If several systems send to one bridge with `[inbound]` on, check in the identity source which patients and merges each of them wrote (#3116).
- A FHIR search by `patient` or `subject`, a search under a `patient/` token and an MHD document search find the EHR the CDR holds for the patient, also when no write of FerroBRIDGE ever named it. Until now they looked in FerroBRIDGE's own identity map alone, so a patient whose record another system wrote was answered with an empty searchset and no warning. The CDR is now asked by subject (`GET /ehr?subject_id=`) when the map knows no EHR. A search creates no EHR, a CDR or patient index that does not answer is that failure and never an empty result, and an EHR the CDR refuses to the person whose token it was asked with is answered as none (#3124).
- Where a `Patient` party context is loaded, the patient index decides on every request which person a `Patient` is. After a merge in the index the address of the merged patient stands for the survivor, for reads and for writes, and after the merge is undone for its own person again. Until now FerroBRIDGE kept the person it found first. Each request that names a patient this way reads the party as the caller, so the CDR judges what they may see, and asks the patient index; `[identity_source.cache]` saves the second (#3124).
- Looking a patient up no longer makes the patient index mint a pseudonym. A search, a `$summary`, a consent, the document routes, a dry run and the check of a `patient/` token now ask over ITI-83 without naming the pseudonym domain, and a patient without a pseudonym reads as one without a record. A write asks as before (#3125).
- What an accepted HL7 v2 message says that is not in the record is listed in the failures queue, once for each sender, segment and reason with a count, and never with a value. A message sent again gets its warnings again (#3131).
- An `AA` also names the condition and the reject reason of a specimen (SPM-24, SPM-21), the clinical information of an order (OBR-13), a PID-30 that is neither `Y` nor `N`, and a death in an accident (ACC-6) (#3131).
- An `AA` to an HL7 v2 message names what of it is not in the record: a segment no mapping stores such as an allergy, a line that states no result, a reference range, and the fields of a visit without a place, which the composition keeps as they were sent (#3131).
- The medication list of a patient summary no longer gives a medicine that was withheld as one the patient takes. A dose recorded as omitted went out as a `MedicationStatement` that is `active`; it is `not-taken` now. **To check:** every release from v0.0.29 to v0.0.43 that serves `Patient/$summary` has this. Look for the step "Dose administration omitted" (`at0018` of `ACTION.medication.v1`) in the medication summary section of the compositions it reads. A summary of such a record listed a medicine the patient did not get, so ask for it again, and tell whoever received it as a document or through a SMART Health Link (#3134).
- A dose that was begun and stopped is no longer given out as one that was never given, and a vaccination that was withheld is given out at all. The patient summary, the Annex X immunisation and the vaccination record give a stopped vaccination as `completed` with `isSubpotent` and the reason `partial`, and the Annex X medication administration gives a stopped dose as `stopped`. A withheld dose is `not-done`. Over FHIR the same pairs are stored. **To check:** releases from v0.0.30 to v0.0.43 with the set `annex-x` stored an `Immunization` or a `MedicationAdministration` sent as `not-done` at the step "Dose administration aborted" (`at0158`), so the record says that a part was given. Compare those with their source (#3134).
- A mapping can write a fixed value into a FHIR element that holds a boolean (#3134).
- A death stated in an HL7 v2 discharge (A03 with PID-29 or PID-30) reaches the identity source, and PID-30 `N` takes an earlier death back (#3138).
- An HL7 v2 event dated without a time (EVN-2) is put in order by the time of its message (MSH-7), so an older message that arrives late no longer replaces a newer one (#3138).
- An outpatient visit sent over FHIR is no longer stored as primary medical care, and a visit in secondary
  care no longer goes out as an admission. The class of an `Encounter` and the category of a
  `MedicationAdministration` are stored as the sender coded them, in the "Contact type" of
  `EVALUATION.reason_for_encounter.v1`, where a visit from an ADT message has its class too, and come back
  the same. The setting of such a record is 238 "other care". A visit with no class goes out as `HH` or
  `EMER` when its setting is home or emergency care, and otherwise with a data absent reason (#3142).
- **To do for a site that loads the templates by hand:** load
  `openEHR-EHR-COMPOSITION.ferrobridge_ehds_administration.v1.1.0` beside `v1.0.0`, and the `v1.1.0` of
  `ferrobridge_ehds_record`, or turn on `[mappings] store_templates`. Records under `v1.0.0` stay, and are
  found and read. **To check:** a visit or an administration that an earlier release stored over FHIR has
  the setting 228 or 232 made of its class, and goes out without a class or category now (#3142).
  **How to look:** ask the record with AQL for the compositions of the templates
  `openEHR-EHR-COMPOSITION.ferrobridge_ehds_record.v1.0.0` and `ferrobridge_ehds_administration.v1.0.0`
  whose `context/setting/defining_code/code_string` is 228 or 232, and send each visit again with its
  class.
- A laboratory analyte that openEHR records as Partial goes out with the status `preliminary`, and one that it records as Appended with `amended`. Before, the laboratory and Annex X sets wrote `partial` and `appended`, which FHIR R4 does not have for an Observation. An Observation that arrives as `preliminary` is stored as Partial by every set, where these two stored it as Preliminary, which openEHR reserves for a verified early result (#3143).
- **An HL7 v2 message that leaves a field out no longer takes its value away in the patient index without a word.** An A08 without `PID-29` and `PID-30` made a dead patient read as alive there. Now the death goes along, and the sender gets a warning that the patient stays recorded as dead. A message that leaves out a name, birth date, sex or birth order the index was given is not handed on, with a warning at the field, and is listed as `patient-not-updated`. Only a death, or its end, that the index does not have yet is handed on all the same: the index then loses that detail, and the message is listed as `patient-detail-lost`. A death, or its end, that arrives in an older message is listed as `death-not-in-index`. **After the upgrade, send an A31 or A08 with `PID-5`, `PID-7`, `PID-8`, `PID-29` and `PID-30` once for every patient who has died**, since the bridge does not know what it handed on before (#3145).
- An HL7 v2 message is no longer answered with a plain `AA` when content of it did not reach the record. In
  v0.0.4 to v0.0.43 the HL7 v2 face left out, without a word, whatever a site's own mapping
  reads through a `reference:` method, such as the name of a practitioner or a location. If your mapping has such a method, compare a stored composition with its message. Every reference of a message is now read from the
  message, and one that names nothing in it refuses the message (#3154).
- Before a message is stored, each of its results is held against the compositions. One that did
  not reach them refuses the whole message with `AE`, whatever the cause (#3154).
- A mapping that reads through a reference is refused when the engine was given no source to read
  it from. A FHIR report that refers to a result outside its Bundle is still stored, and the
  answer says that this result is not in the record (#3154).
- Before an HL7 v2 message is stored, each vaccination and each document is held against the
  compositions as each result is. One that did not reach them, or lacks its vaccine, time, dose,
  lot or content there, refuses the whole message with `AE` (#3154).
- A FHIR write is refused with `422` when an element that changes what the resource says does not reach the record: a modifier element of FHIR R4, a `modifierExtension`, what the resource is about, its time and its value. The answer names the element and its value. Such a write was answered `201`: a refuted diagnosis was stored as a diagnosis, a stopped medicine read back as `unknown`, and a body weight entered in error as `final`. **Affected:** v0.0.30 to v0.0.43, when the facade ran `annex-x` and clients wrote through it. **How to look:** compare the resources your clients sent with that status with what the facade reads back. Reading was wrong as well: a refuted diagnosis left the bridge as a diagnosis, also when it was recorded in the EHR and not over FHIR (#3222) (#3157).
- Any other element that does not reach the record is named as a warning under `Prefer: return=OperationOutcome` (#3157).
- **To do for a site with its own mappings:** say where a status goes, `active` and `final` included, or a write that carries one is refused. Map it to a node of the template, or write its one value back with a `manual` entry that has no condition. `$validate` shows what is missing and stores nothing (#3157).
- **A laboratory report says on which specimen its results were measured.** Every `DiagnosticReport` the bridge makes of an HL7 v2 message now refers to the specimens of its own order (`DiagnosticReport.specimen`): an SPM below the order, an SPM the order stands below (OUL^R22), or the specimen the order names itself (OBR-15). Until now the `Specimen` stood in the Bundle and nothing referred to it, so a mapping that reads it through the report, as the shipped laboratory mapping does, stored the result without it and the message was answered `AA` (#3158).
- A code in an HL7 v2 message that the terminology server has no translation for is no longer dropped. A route, a body site or an abnormal flag keeps the code, the text and the system the sender wrote, the system by its URI when the terminology server registers the sender's name for it. A patient's sex or a priority keeps the sender's code beside FHIR's own, in the extension `alternate-codes`. The status of a report or a vaccination without a translation refuses the message with `AE` at its field, since the content means something else without it. Before, the field was left out and the message answered `AA` (#3167).
- **A code another application stored now leaves with the address of its code system.** A read, a search, a history entry, a document and a party resource gave `SNOMED-CT` as `Coding.system`, which a FHIR client does not recognise. They now give `http://snomed.info/sct`, and the same for `LOINC`, `ICD10` and any name your terminology server registers. A search by address also finds a code kept under one of those three names (#3183).
- A patient class or an admission type that an HL7 v2 message names in words, with no code, is stored in those words. Before, the class was stored as "Unknown" (#3202).
- An entry about somebody else than the patient, such as a diagnosis of the mother or a finding of an unborn child, no longer leaves the bridge as a FHIR resource of the patient. A read answers `404` and says why, a search leaves the entry out and says how many it left out, and `Bundle.total`, `$tofhir`, `Composition/$document` and outgoing events hold the patient's own entries alone. An update of such a resource is refused; it wrote the patient's resource over the other person's entry, so the record itself changed. **Affected:** every release with the FHIR facade, v0.0.3 to v0.0.43; in v0.0.43 the patient summary asked by number too; the update from v0.0.6, the first release with a search, to v0.0.43. Compositions that FerroBRIDGE itself wrote are not affected: it writes each entry about the patient. **How to look:** run this query on your openEHR server. Each row is an entry about somebody else, and a system that read it through the facade received it as the patient's: `SELECT e/ehr_id/value AS ehr_id, c/uid/value AS composition, x/archetype_node_id AS archetype, x/subject/relationship/value AS relationship FROM EHR e CONTAINS COMPOSITION c CONTAINS ENTRY x WHERE EXISTS x/subject/relationship/value OR EXISTS x/subject/name OR EXISTS x/subject/identifiers/id`. A row with the relationship "self" is the patient's own. A subject named by an `external_ref` alone is not in the answer, since AQL cannot tell it from the patient named so; `x/subject/external_ref/id/value` shows those. To find an entry an update wrote over, run it again with `CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c` for `CONTAINS COMPOSITION c`: a composition only the second answer names held such an entry in an earlier version, which your openEHR server still has (#3209).
- An entry that names no subject is refused by the facade, and left out of the patient summary and the OMOP load. The openEHR reference model makes the subject mandatory; such an entry counted as the patient's (#3209).
- Each medicine of an openEHR order becomes a resource of its own, with its own dose, reason and comment. An `INSTRUCTION.medication_order.v3` may hold several, each an activity, such as the three medicines of an H. pylori therapy. The patient summary and the discharge report gave them as one: the last medicine with the doses of all of them, side by side, and the others were not named. The single resource and the prescription refused such an order. **Affected:** the patient summary since v0.0.17 and the discharge report since v0.0.22, up to v0.0.43. **How to look:** this query lists every activity of an order, and an order it names more than once has several medicines: `SELECT e/ehr_id/value AS ehr_id, c/uid/value AS composition, i/uid/value AS medication_order, a/description[at0002]/items[at0070]/value/value AS medicine FROM EHR e CONTAINS COMPOSITION c CONTAINS INSTRUCTION i[openEHR-EHR-INSTRUCTION.medication_order.v3] CONTAINS ACTIVITY a[at0001]` (#3210).
- Each medicine of an order of several has an id made of what it holds, and so has the `Medication` it references. Such an id is found while that medicine stands in the record as it was, and answers `404` once it is changed or removed; it never comes to mean another medicine. The id of the order itself then answers `404` too and says so. Search for the ids of now: they are not lasting ones. The same holds for the devices of one type in one entry and the device interpretations of one ECG, whose ids were made of their place (#3210).
- An update of one medicine of such an order is refused with `405`, since the whole order would be replaced and the other medicines with it (#3210).
- The mapping engine never writes several openEHR nodes into one resource, at any depth. It refused that for the resource of a context alone (#3210).
- A laboratory document (`ferrobridge_eu_lab_composition.context`) sent through `$toopenehr` stores the events its reports have and no other. The code of its section made an event of its own, which nobody sent; that code is now named as not stored, and a section that goes out has the code of the test. Such a document read back took the values of the last of its events for the one report. A record that holds several events is now refused by that context, as the report context refused it already. **How to look:** the compositions under `ferrobridge_laborbericht.v1.0.0` with an event that has a test name and no result. Real panels whose results are still to come are listed too, so compare each with the document it was made from. The upgrade page says how to repair one (#3210).
- A patient summary no longer gives the reason a medicine was stopped as the reason the patient takes it. A medicine stopped for a rash went out as one taken for a rash. The clinical indication (`at0156` of `ACTION.medication.v1`) is the `reasonCode` now, and the reason of the step (`at0021`) the `statusReason`. **To check:** releases from v0.0.29 to v0.0.43 that serve `Patient/$summary` for records with a medication action that states a reason. Ask such a summary again, and tell whoever received it (#3211).
- A medicine the patient has just collected no longer reads as one no longer taken. A patient summary gave a medication action its status by the instruction state alone, so "Prescription fulfilled" went out as `completed`, a cancelled course as `unknown` and a planned one too. The careflow step decides now, for every step of the archetype, and a step whose code says less than it has its own words in `statusReason.text`. An order that was never active is `not-taken`, an obsolete one `stopped` and a draft `intended`. **To check:** releases from v0.0.29 to v0.0.43 that serve `Patient/$summary` for records with the step "Prescription fulfilled" (`at0152`). Ask such a summary again, and tell whoever received it (#3212).
- A prescription that forbids substitution says so over FHIR. It went out without it, which FHIR reads as permission, and one sent over FHIR was stored without it. The direction, the reason, and whether a dispense was substituted go both ways in the prescription, and the first two in the discharge report. A FHIR write whose `substitution.allowed[x]` has no place in the record is refused with `422`. **To check:** releases from v0.0.16 to v0.0.43 with the set `mpd`, for orders with "Not permitted" (`at0169` of `INSTRUCTION.medication_order.v3`) that were given out, and prescriptions received with `allowedBoolean` `false` (#3213).
- **A medicine of a patient summary, a discharge report and an individual statement says all its routes and maximum doses.** An order with two routes went out with the last one. It now goes out with no route picked and both named in the text, and a maximum dose goes out as `maxDosePerPeriod`, or in the text when there are several. **Affected:** the patient summary since v0.0.17 and the discharge report since v0.0.22, up to v0.0.43. **How to look:** the orders with more than one route (`at0091`) (#3309, #3214).
- A dosage sent to these sets with its dose, timing or "when needed" and no text is stored in words, where it was lost (#3214).
- **What a dosage says in structure is stored after its text.** "Use as agreed" with 15 mg once a week was stored as "Use as agreed". It is now "Use as agreed; 15 mg; once a week". **Affected:** a received discharge report since v0.0.22 and the individual statement, up to v0.0.43. **How to look:** the original content of the compositions that keep a received document, for a dosage with a `text` and a `timing` or `doseAndRate` (#3214).
- **One medicine whose steps are hard to keep no longer keeps a whole discharge report out.** Several numbered steps are stored in words that name each one: "step 1: 30 mg; once a day", "step 2: 20 mg; once a day". Steps by different routes name their route as well, and no route is picked: "step 1: 1 g, route: intravenous" (#3214, #3309).
- **A prescription keeps how a medicine is to be taken, in both directions:** how often, at which times and on which days, when needed and what for, the maximum dose, the rate, the duration of one dose, a dose given as a range, how long and how many times in all, and the overall directions. Only the dose, its text and its route were carried, so "500 mg when needed, at most four times a day" was stored and given out as 500 mg. A rhythm of which one part has no field on the other side is written whole in words, so nobody reads half of it as all there is. **Affected:** the shipped set `mpd` in v0.0.16 to v0.0.43. **How to look:** compare the prescriptions your clients sent with the record; what was not stored has to come from the sender again (#3214).
- **Each dosage of a prescription is stored.** The template held one, so of "for one week every other day, then once a week" only the last was kept. **Affected:** the same set and releases. **How to look:** the prescriptions your clients sent with more than one `dosageInstruction` (#3214).
- The medication template is `openEHR-EHR-COMPOSITION.ferrobridge_medication.v1.1.0`: it holds several dosages and a rhythm of days, weeks and months. **To do for a site that loaded `v1.0.0` by hand:** load `v1.1.0` beside it. Records under `v1.0.0` stay, and are found and read (#3214).
- A course whose steps another application numbered on the direction (`CLUSTER.therapeutic_direction.v1` `at0057`) goes out with that number as `Dosage.sequence` on each of its dosages. Without it, 30, 20 and 10 mg one after another read as 60 mg a day (#3214).
- The place of a dosage within the day (`CLUSTER.dosage.v2` `at0164`) no longer goes out as `Dosage.sequence` when its direction holds several. 100 mg at 08:00, 50 mg at 14:00 and 100 mg at 20:00 read as one after another in time, 100 mg a day in place of 250. The text of each now says "dosage 2 within the day". **Affected:** the set `mpd` in v0.0.16 to v0.0.43. **How to look:** the orders of other applications with several numbered dosages in one direction (#3214).
- Every dose step and every note of a resource is kept. A medicine whose dosage has several steps, or a resource with several notes, was stored with the last one alone: a course of 40 mg reduced to 20 mg stood in the record as 20 mg. The texts now stand in the one text the archetype has, a line each: dose steps in the order of their `sequence`, notes in the order sent. Steps that share a sequence number, or of which only some have one, refuse the write, since one text cannot say it. **Affected:** v0.0.30 to v0.0.43, when the facade ran `annex-x`; a received patient summary since v0.0.17 and a received discharge report since v0.0.22. **How to look:** compare the resources your clients sent with more than one `dosage`, `dosageInstruction` or `note` with what the facade reads back (#3215).
- A write is refused with `422` when one value of a resource would take the place of another in the record, and the answer names the element that would be lost. FHIRconnect maps the last entry of a list that ends in one place, and the write was answered `201`. A received document is refused the same way (#3215).
- **To do for a site with its own mappings:** where a list ends in one text, add `mappingCode: "joinedTexts"` to the row, and every text is kept; for the steps of a dosage, `mappingCode: "dosageTexts"` on a row that takes the whole `dosage` (#3215).
- **A diagnosis or an allergy that was refuted, a vaccination not done, a procedure not done and a request not to be carried out are never stored as the positive.** `$toopenehr` and a received document kept what each names and lost the element that denies it: `verificationStatus` `refuted` or `entered-in-error`, `status` `not-done` or `entered-in-error`, and `doNotPerform`. A diagnosis that is only considered (`differential`), and an `unconfirmed` or `provisional` one in a set with no place for it, were stored as established. `$toopenehr` now refuses each with `422`. A received discharge report leaves the entry out and names it in the comment, such as "Not in the list: Asthma, refuted". It keeps an `unconfirmed` or `provisional` diagnosis with that status, both ways. **Affected:** every release with these operations, up to v0.0.43. **How to look:** in the compositions that keep a received document, the `Condition` in its original content with such a `verificationStatus` (#3216).
- **A medicine that is not to be given is never stored as an order to give it.** `$toopenehr` and a received document stored a `MedicationRequest` with `doNotPerform`, with a status such as `cancelled` or `entered-in-error`, or with the intent `proposal` or `plan`, as a plain order, and a medicine not taken as one the patient takes. `$toopenehr` now refuses it with `422` and names the element. A received document keeps its other entries: the medicine is left out of the composition and named by its place in the outcome, the feeder audit and, where the template has one, the comment. The original content keeps it. The comment also tells the clinician its name: "Not in the list: Methotrexate, status stopped". A modifier extension on the prescription or its dosage counts as well, and so does a `doNotPerform` that is stated only in an extension. A document made of that one medicine is refused. **Affected:** every release with these operations, up to v0.0.43. **How to look:** in the compositions that keep a received document, the `MedicationRequest` and `MedicationStatement` in its original content with such an element (#3216).
- **An allergy keeps its reactions, in both directions.** The manifestation, the severity, the date, the route, the description and the substance of each reaction were lost: "penicillin, anaphylactic shock, severe" was stored and given out as "penicillin". **Affected:** the patient summary in v0.0.29 to v0.0.43, and `annex-x` in v0.0.30 to v0.0.43. **How to look:** compare the allergies your clients sent with a `reaction` with the record; a reaction that was not stored has to come from the sender again. A reaction the record marks as refuted is not given out (#3217).
- **An allergy whose last reaction the record holds as an age, an interval or a text can be read.** The whole read was refused, so nobody saw the allergy. The time itself has no place in FHIR and is left out. **Affected:** the patient summary in v0.0.29 to v0.0.43, and `annex-x` in v0.0.30 to v0.0.43 (#3217).
- A `resolved` allergy is stored and comes back as `resolved`, and so do the categories `environment` and `biologic`. An allergy with two different categories is stored with neither, and the answer names both (#3220) (#3217).
- **"No known allergies" is no longer stored as an allergy, nor "no known drug allergy".** A FHIR write whose code says that there is no allergy, problem, procedure, medicine or vaccination, or that nothing is known of it, is refused with `422`. That covers SNOMED CT 716186003 with every concept below it, the retired 160244002 "No known allergies", 160245001, 787480003, 787481004 and 787482006, and the IPS code system `absent-unknown-uv-ips`. The answer says to send the rest without it or in a `batch`. A received discharge report that holds such an entry is stored without it: the outcome and the composition name the entry, and the composition keeps the original. **How to look:** search your record for an adverse reaction risk, a diagnosis, a procedure or a medicine whose name is one of these codes (#3219) (#3217).
- **A read says when the record holds more than the resource carries.** The bridge dropped such elements and only its own debug log named them. Such a resource now has the tag `SUBSETTED` in `meta.tag`, on a read, a vread, a search and in `$document`; an extension on the tag names each element by its openEHR path and never by its value. A search also says how many resources of the page are incomplete. A read of a finished version with an unfinished one above it has the tag too, and so does the `Composition` of its document. A resource the bridge sends to an endpoint has no tag, since a strict endpoint would refuse the update and keep the old value (#3218).
- **A status in words is no longer dropped.** An allergy the record calls "Refuted" or "Resolved" in words, where the archetype takes a text beside its codes, went out without its `verificationStatus` or `clinicalStatus`, so a refuted allergy looked like a real one. A `note` now quotes the words, and the element stays out, because FHIR takes only its own codes there. A criticality or a last reaction in words stands in an extension of its element and in a `note`. A diagnosis is no longer `confirmed` when another part of the record speaks of its certainty in words: the note quotes both parts. The patient summary lists such an entry, and quotes an allergy without a coded clinical status in the narrative, where one of them used to refuse the whole summary or drop out of it. **Affected:** every release with the FHIR facade, up to v0.0.43 (#3218).
- A diagnosis the record marks as refuted leaves as `refuted` alone. A single `Condition` and the patient summary gave `confirmed` when the record also held that certainty, or no status, and the hospital discharge report gave a plain diagnosis. The patient summary and the discharge report no longer list it and say that something is left out (#3222). **Affected:** every release that reads a problem over FHIR or writes one into a document, up to v0.0.43. **How to look:** find the diagnoses with `Refuted` in `CLUSTER.problem_qualifier.v2`; who fetched them or received a document with them read them as diagnoses.
- A `Condition` holds one `clinicalStatus` and one `verificationStatus`. When a record states several things, the order is in the book (#3222).
- A problem recorded as past, resolved or inactive stands among the past problems of the patient summary, also without a date. A past illness stood among the current ones with nothing that said otherwise. An illness that relapsed after a dated remission stands among the current ones (#3223). **Affected:** every release with the patient summary, up to v0.0.43.
- A problem with a date of resolution has a `clinicalStatus`, as FHIR R4 asks (`con-4`) (#3223).
- The European vaccination record gives the country a dose was given in, and says that it is unknown when the record names none. It gave the country the record was written in. Over FHIR, `Immunization.location` is kept: its name, and the country of a `Location` that comes with it. **To check for a site that sent such a record with v0.0.30 to v0.0.43:** the vaccination country in it is the territory of the record, for one written over FHIR the `facade.composition_territory` of that site (#3224).
- An amount of 999 in a vaccination message (RXA-6) says that the amount is not known, also with a unit beside it. No dose is stored, and the answer says so (#3225).
- A vaccination of an HL7 v2 message keeps where it was given (RXA-11, or RXA-27 and RXA-28): one place with its name, its number and its address. What is not stored of a field is named in an `ERR` (#3225).
- A vaccination keeps its batch, its dose number and, when it was not given, the reason: over FHIR in and out, in the patient summary and in the European vaccination record (#3225).
- A diagnosis keeps its side, left or right, when the record holds the body site in parts (`CLUSTER.anatomical_location.v1`). `Condition.bodySite` tells the parts in its text, such as "Wrist, Left", in a single resource, the patient summary and the hospital discharge report (#3226). The site was left out with its side, and over FHIR nothing said so. **Affected:** every release that maps a problem, up to v0.0.43.
- `fhirconnect` has the mapping function `anatomicalLocationToBodySite` (#3226).
- **A laboratory value keeps its unit and its bound.**
  - A result sent as text keeps the unit the sender wrote beside it: `4.85` with `mmol/L` is stored as `4.85 mmol/L`. It was stored as `4.85`, and the message was answered `AA` (#3227).
  - A bound in a numeric field, such as `<5`, is stored as a bound. It was refused.
  - A unit beside a value that has no place for one, such as a code, is counted as `unmapped-field`.
- **A report whose groups of results would be lost is refused by name.** In a culture with two organisms, each antibiotic result belongs to one of them (OBX-4, or OBR-26 of an order of its own). The record cannot say so yet, so two results of one antibiotic stood side by side and nobody could tell which organism resists it. Such a message is now answered `AE` and listed as `result-group-unstored`. A culture with one organism, and a text in numbered lines, are stored as before (#3228).
- No flag of a laboratory result is lost any more. Of several flags the last one was stored, so of a value that is critically high and rising only "rising" could stay. A report over HL7 v2 now keeps every flag in the order sent. `annex-x` and `laboratory` store into a template that holds one flag code, so a result with several flags is refused there and the answer names the element. A numeric result that comes in over FHIR now also gets its `normal_status`, as one over HL7 v2 does. **Affected:** v0.0.30 to v0.0.43, when the facade ran `annex-x` or `laboratory` (#3229).
- A reference range that is for a group of people (`appliesTo`) or an age is stored under `other_reference_ranges` with its meaning, and never as the normal range of this patient. Of several ranges the last one became the normal range, and it could be made of two: the low of one and the high of another. Several ranges that do not say for whom they are now refuse the write, and so does a range that would lose its group, its age or its type. A range in words alone is kept as a comment of the result. **Affected:** v0.0.30 to v0.0.43, when the facade ran `annex-x` or `laboratory`. **How to look:** compare the results your clients sent with more than one `referenceRange` with what the facade reads back (#3230).
- An operation recorded as performed is given out. The hospital discharge report left out the step "Procedure performed" without a word, the patient summary named it as an entry it could not read, and a FHIR search that met one answered `500`. A performed operation is `completed`, a suspended one `on-hold` and a cancelled one `not-done`. One that is only planned, requested, scheduled or postponed is no `Procedure`: the summary counts it, and the report names it. **To check:** the discharge report from v0.0.22, the patient summary from v0.0.29 and the set `annex-x` from v0.0.30, each up to v0.0.43, for the step `at0047` of `ACTION.procedure.v1`. Tell whoever received a document without the operation (#3232).
- An operation that was stopped for a bleeding no longer reads as one done for a bleeding. The indication (`at0070`) is the `reasonCode`, and the reason of the step (`at0014`) the `statusReason`. **To check:** the same releases, for procedures that state a reason. The set `annex-x` stored a `reasonCode` it received as the reason of the step, and the record does not show where it came from. So a reason received over FHIR before this release reads as the reason of the step, in `statusReason` (#3232).
- A procedure whose careflow step is not recorded is `unknown`. A FHIR search that met one answered `500` (#3232).
- The start and the end of an operation are given out as its `performedPeriod`, and a period that is sent over FHIR is stored (#3232).
- Two implants of one type no longer go out as one. A right hip removed in 2020 and a left hip still there came out as one left hip, removed in 2020. Each device of a medical device summary is a `DeviceUseStatement` of its own now, with its own dates, place, name and description, and one with an end date is `completed`. A device with no date is given out and says that the date is unknown; the patient summary left it out before. **To check:** releases from v0.0.29 to v0.0.43 that serve `Patient/$summary`, and from v0.0.30 with the set `annex-x`, for medical device summaries (`EVALUATION.device_summary.v0`) that detail more than one device. Ask such a summary again, and tell whoever received it. A `Device` read as a single resource has a new id (#3233).
- An update of one device is refused with `422` or `405` when its entry details more than one, since it would take the others out of the record. A device that stands alone in its entry is updated as before (#3233).
- A device with no recorded status says that the status is unknown. A FHIR search that met one answered `500` (#3233).
- A device type the patient never had is no longer an error. A FHIR search that met one answered `500`. The search leaves it out, and the patient summary quotes it as a statement about that type alone (#3233).
- An advance directive goes out with what it says: its type in `Consent.category`, its description, the condition it applies in, its comment and its location in extensions, and all of them in the narrative. Only its status, its dates and its document went out before. A directive with no status is given out as `active`; no search found it. One whose status is in words goes out with those words and no status code, and one recorded absent or unknown is never given out. Every `Consent` now names its policy, as FHIR asks (`ppc-1`). A write whose category or provision would not be stored, or whose status is only words or a reason why it is not known, is refused with `422` (#3234).
- A `DV_URI` maps to an element of the FHIR type `uri` as well, not to `url` alone, so `Consent.policy.uri` and an extension with a `valueUri` carry an address of the record (#3234).
- **A search no longer fails on an entry its mapping leaves out by its condition.** One medication action at another step than a dose given, stopped or withheld was enough: the search for a patient's `Immunization` or `MedicationAdministration` answered `500`. Such an entry is now left out, the answer says how many were, and a read of one answers `404` (#3275) (#3234).
- **A refused write names the element that has no place.** A resource with two values where the record holds one, such as a `Consent` with two kinds of directive, was refused with a sentence about the nodes of the template. The `422` now names the element, `Consent.category[1]` (#3275) (#3234).
- A care plan goes out as `active` only when it holds. The `annex-x` set wrote `active` for every plan, a finished one too. A read and a search now ask the record, in one query, for the later `ACTION`s that name the plan, and the latest one gives the status: `completed`, `revoked`, `on-hold` or `active`. A step that completed, cancelled or aborted the plan is its end, whatever step has a later time, and a draft of a step does not count. A step counts only for the plan it names in the version it names, never for one beside it, nor for a new one in its place. FerroBRIDGE writes a `uid` on the `INSTRUCTION` of a plan and keeps it in an update, so a completed plan that is changed here stays `completed`. An ended plan without a `uid` that another application changed is `unknown`, and a running one stays `active`. A plan written through the bridge that no step names is `active`, one of another application is `unknown`, and so is every plan when the CDR does not answer. Two steps of one moment that end it in different ways give `unknown`. What a state is in FHIR comes from a concept map of the terminology server, which FerroTERM 0.8.6 and later holds. Without a `[terminology]` server a plan that a step names is `unknown`, and a server that does not answer makes the read or the search a `502`. An update is held against the same steps, so a plan that ended cannot be sent back as `active`, and is a `502` when the CDR does not say what became of the plan. The indication and the comment of the plan go out as well (#3236).
- `openehr-mapping-core` has `steps`, which matches the `ACTION`s of a record to the order they carry out, and `fhirconnect` has the mapping function `carePlanStatus`. The function needs the answer of a record (`library::request::Following`), so a mapping run on its own writes `unknown` (#3236).
- A read or a search that needs a code translated answers `502` and `transient` when the terminology server fails, as a write does. It answered `500` (#3236).
- `fhirconnect`: `terminology::accepted` takes the equivalences that count, `SAME` for a code written in place of another and `HOLDS` for a target that may be wider, and `MappingCodeError` has `Translation` and is no longer `Clone` or `PartialEq` (#3236).
- Every note and every indication of a care plan is kept, a line each in its order. The last one took the place of the others (#3236).
- `fhirconnect`: no method of `MappingFunctions` has a default any more, so a registry that wraps another one does not compile until it answers each. A fixed value of a manual entry may go to a repeating node below the one its mapping names, and takes the first instance (#3236, #3272).
- **A journey, an obstetric history and a weight no longer show one part as the whole** (set `annex-x`) (#3237).
  - Each destination of a journey is an `Observation` of its own. Only the last country went out. A destination with dates of its own has those, any other has the dates of the journey. Each weighing of one entry is an `Observation` of its own too.
  - The narrative (`text`) gives what the entry holds and the resource does not show, such as miscarriages and caesarean sections beside the live births, the weight at birth, the state of dress or the city of a destination. Each stands with its value, such as "Stillbirths: 0", and the status of the narrative is `additional`.
  - An obstetric history without a number of live births says so in `dataAbsentReason`, where it was an `Observation` with no value.
  - An update of one destination or one weighing is refused when its entry holds more than one, since it would take the others out of the record.
- A titre such as `1:128` in a laboratory report goes out over FHIR as `valueRatio`, with its bound. It
  made the whole report unreadable, and with it the search for the patient's reports (#3239).
- A laboratory result with several answers, a repeated `OBX-5`, goes out over FHIR as a `component` for
  each. Only the last answer came back. In the record each answer says that it is one of several (#3240).
- The reference range of a laboratory result stands in the record under its own name, in the sender's
  words, and goes out as `referenceRange.text`. A range such as `<5.0` stood as a bare comment beside the
  result. As the normal range of a number, `<5.0` leaves 5.0 out and `<=5.0` counts it in (#3241).
- A laboratory result that came in over HL7 v2 goes out with the time of its order and the category
  `laboratory`, so a client that reads one result on its own sees when it was measured and what it is
  (#3242).
- **A repeated admission or discharge message no longer moves the visit.** Without `PV1-44` or `PV1-45` the bridge takes the event's own time, and a message sent again days later moved the start or the end to the moment it was typed in. Now the earliest time an arrival or admission names is the start, a second discharge changes the end only when it says another time, and an A13 takes back the discharges up to it. A visit that would end before it began is refused as `visit-ends-before-start`, and an admission after the end as `visit-ended` (#3244).
- **A transfer entered late no longer puts the patient back on a ward they left.** The place of a visit is ordered by when each event happened (EVN-6, else EVN-2), an A12 takes back the transfer its EVN-6 names or else the last one, an A08 that repeats the ward hides no transfer, and the composition names since when the patient is there in its `FEEDER_AUDIT` (#3245).
- **A cancelled discharge (A13) no longer leaves a patient recorded as dead who is not.** The death its A03 stated goes with it, in the patient index and in the visit, and the message is listed as `death-taken-back`. While another message still states the death it stays, listed as `death-still-stated`. A PID-30 `N` that leaves a visit with a death is listed as `death-in-visit`. PID-30 in any message about a visit now reaches the index as well as the visit (#3246).
- **A death in an HL7 v2 message older than one that denied it is no longer dropped without a word.** The sender gets a warning at `PID-30`, and the message is listed as `death-denied-since`. An `AE` or `AR` carries the warnings about the patient too (#3246).
- A composition its author has not finished no longer leaves the bridge as a finished one. openEHR marks such a version `incomplete` or `abandoned`, and the bridge did not read that mark: a half-written discharge letter went out as `final`, and half-entered allergies and results stood in searches, in the patient summary, in the OMOP load and in outgoing events. Every one of them now gives the last finished version, and the patient summary says in each section how many documents have a newer version that is not finished. A composition that has only ever been a draft goes out as a `Composition`, a `DiagnosticReport` or an `Observation` with the status `preliminary`, and as a `CarePlan`, a `MedicationRequest` or a `ServiceRequest` with the status `draft`; any other resource is held back, and the answer says so. A draft its author gave up (`abandoned`) goes out as nothing. The OMOP load and the outgoing events wait for the finished version. **Affected:** every release up to v0.0.43. Compositions FerroBRIDGE wrote itself are not affected: it commits finished versions. **How to look:** run this query on your openEHR server. Each row is a draft that a system reading through the bridge may have received as finished: `SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c WHERE v/lifecycle_state/defining_code/code_string MATCHES {'553', '801'}` (#3248).
- No change finishes a draft in its author's place any more. An update over the FHIR facade, alone or in a transaction, answers `409`. An HL7 v2 message that changes or cancels a stored visit or result is answered `AE` and stands under Failures with the reason `draft-open`. A composition in the wrong record is not moved while its draft is open. To let changes through again, finish the draft or store the last finished version again; deleting the draft would take the whole composition out of the record. The changes used to commit the half-written text as finished, and a cancellation deleted it (#3248).
- An electrocardiogram or a spirometry that nobody has judged no longer goes out as a `final` report with nothing in it. The report is `final` only when the record holds a person's conclusion, diagnosis or clinical interpretation. An ECG that only the device has read is `partial`, one that nobody has read is `unknown`. What the device said goes out as a result of its own, a `preliminary` `Observation` named "Device interpretation", and never as the conclusion. A report of a record that holds more, such as measurements or remarks, says in its text that it does not show it. A received report that nobody has verified no longer stores its conclusion as a verified one: the conclusion and the status are named in the composition's comment (#3249).
- **Every name of a person is stored, each with what it is used for.** A `Patient`, `Practitioner` or `RelatedPerson` with several names, such as a maiden name beside the legal one, keeps each as a name of its own, and `HumanName.use` goes both ways: a maiden name no longer reads back as the current name, and it is always the last. A temporary, an old, an anonymous name and a nickname are kept under those words; a newborn's name is `temp` with the words "Newborn name" in the extension `name-usage`. A name whose `period` has ended is stored as an old name and goes out as `old`. A professional name, an other name and a usage in words of its own, for which FHIR has no code, read back with their words in that extension, after the name in use; where a name has a `use` as well, the `use` wins. Of several given names all are kept in their order, where only the last was. A given name with a space in it reads back as two. A title sent without `name.text` is kept in the full name. FerroEHR takes a second name under these definitions from v6.0.0-rc17; an earlier one answers `422`, and nothing is stored (#3251).
- **A write of a `Patient`, `Practitioner`, `RelatedPerson` or `Organization` honours `Prefer`.** With `return=OperationOutcome` the answer names what the record has no place for, such as the `period` of a name, and with `return=minimal` it has no body. It answered the resource whatever was asked (#3251).
- A visit that has not ended goes out as `in-progress`. Over FHIR every `Encounter` of the set `annex-x`
  was `finished`, so a patient who was still in hospital read as discharged, and an open visit could not be
  written. The end of the visit decides now, as for a visit from an ADT message. A visit sent as `finished`
  without a `period.end` is refused with `422`, since the record would say that it goes on. A record with no
  end and no class, such as a vaccination in the same template or a visit an earlier release stored, is
  `unknown`. **To check:** every release from v0.0.30 to v0.0.43 that serves the set `annex-x`. Ask again
  for each `Encounter` without a `period.end` (#3253).
- The patient index is told that a child is one of a multiple birth. `Patient.multipleBirth[x]` (`PID-24` and `PID-25` of HL7 v2) was taken out before a patient went to the identity source, so of two newborns who both stood as "Baby girl" the index saw the same name, birth date and sex twice. **To check:** releases from v0.0.30 to v0.0.43 with `[inbound]` on: look in the patient index for children of one birth who are one patient there. A source has to send a patient again before the index knows the order. The index has to compare it too: FerroPIX does so from v0.0.74 (#3255).
- A radiology report goes out with what the radiologist wrote. The findings, the recommendation, the comparison, the differential diagnosis, the clinical indication and summary, the comment and what is said of the images' quality are notes of the `DiagnosticReport` that say what they are, as the HL7 Europe Imaging Report has them. A received recommendation, differential diagnosis or comment is stored as that element, and a received note of another kind is named as not carried. The target body site is the report's anatomical region. A report with findings and no impression no longer goes out empty. When the record holds more than the report shows, the report's text says so. A received element that was stored is no longer named as not carried when FHIR lets it have several types, such as the text of a note (#3256).
- An update of one resource over FHIR (`PUT`, alone or in a transaction) changes that resource's entry and keeps the rest of the composition. Until now, when the composition held one entry of the resource's kind, the update stored a new version with that entry alone: medicines, alerts and other entries another application had stored beside it were gone from the current record, with the author, the setting and the participants, and the answer was `200`. Releases v0.0.3 to v0.0.43 do this. An update that would change or take away what other content of the composition shares, such as its time or author, is refused with `422`, names the element and says how to go on. Until now such a value, for example the `authoredOn` of a `ServiceRequest`, was dropped with the answer `200` when the composition held a second entry of the same kind (#3358). The same moment written in another time zone is no change. When the composition holds nothing but the updated entry, the update is applied whole, whoever wrote the record: with the time, the status, the identifier and the author as sent. The setting, the participants, the place of care and other parts of its context that the update does not say stay. An update that leaves out a start or an author the record states and the mapping writes, such as `authoredOn` or `requester`, is refused with `422` and names the element; one that nobody ever stated stays, still marked as filled in, until an update states one. One that was corrected in the record since counts as stated. The author the record states stays unless the update or an HL7 v2 message states another one (who ordered a result states none): the caller takes the place of `FerroBRIDGE` alone, where the mapping writes no author, and the configured custodian never replaces the place of care. An update that leaves out a value the template requires and the record states, such as the `identifier` of a report, names that element too. An update of a body site, a specimen or an analyte replaces that part of the larger entry that holds it and keeps the rest, such as the name and the conclusion of a laboratory result. Until now an update of a specimen or an analyte was refused with `422`, because it does not name the test. In a transaction it still is (#3373). A visit from HL7 v2 or FHIR is the composition itself: what a message or a resource takes away is gone, such as the end of a cancelled discharge, and what no mapping reads stays, such as an entry or a participant of another application. **Still open (#3262):** a part inside the updated entry that no mapping reads can still be lost. The earlier versions stay in the CDR. To find a version that lost entries, run `SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, v/commit_audit/change_type/value AS change, v/commit_audit/system_id AS system, x/archetype_node_id AS archetype FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c CONTAINS ENTRY x` and count the rows of each version: look for a modification by the bridge with fewer rows than the version before it. The query counts entries, so it cannot find a composition of one entry that lost only its author, its participants or another part of its context: compare the versions of such a composition themselves.
- **A cancelled admission (A11) no longer removes what another application wrote into the visit.** Such a visit stays as it is, and the message is refused and listed as `visit-shared` (#3269).
- **A patient's telephone number is no longer stored as an e-mail address.** Of two `telecom` entries with different systems, both were stored under one of them, whichever stands last in the mapping: a condition below a repeating element was read over the whole resource. **Affected:** `Patient` writes of `annex-x` in v0.0.30 to v0.0.43, and any mapping of your own with a `manual` row and a `fhirCondition` below a repeating element. **How to look:** compare the kind of each electronic address in the demographic record with its value; the value itself is as it was sent (#3270).
- **A laboratory result stands at the time it was measured.** A result with a time of its own
  (OBX-14) is stored at that time, where it had the time of its order, and an order without a
  time takes that of its one specimen (SPM-17). An order with several times, such as a glucose
  curve, becomes a report for each. A collection over a period (OBR-7 to OBR-8) keeps its end.
  A result whose time nobody states had the moment of receipt as its time. The record, the
  FHIR report and the answer to the sender now say that the time is not stated. No patient
  summary, document description or OMOP load takes the time in that record for a stated one. A
  report sent as FHIR under the profile `hl7v2-laboratory-report` with no time is still refused.
  The time of the analysis (OBX-19) is never taken for it (#3272)
- **A result never takes the place of another measurement.** A final result of nine o'clock
  leaves the preliminary one of eight o'clock standing at its own time. A correction that names
  another specimen (SPM-2) than the result, and not its time, is refused with `AE` (#3272)
- **The values of one result each keep their own unit.** When the first value of a repeated OBX-5
  was a number and the next an interval, the interval had no unit and the message was refused
  with `AE`. The reference range of such a result is stored once, with its limits (#3272)
- `ferrobridge-hl7v2` writes the start of a date range (`DR`) as a `dateTime`, so SPM-17 with one
  moment reaches `Specimen.collection`. (#3272)
- Breaking: `openehr-mapping-core` 0.17.0 lists the missing mandatory nodes
  in `PathError::InvalidComposition` (#3272, #3262)
- `meta.source` names the composition version a resource came from also when `[cdr] base_url` has no `/` at its end. The address lost the last part of the base, so it named nothing (#3273).
- The patient summary template has a place for every medicine and every vaccination. It allowed one medication order, one medication action and one vaccination in a composition. One with two of them was refused: `$tofhir` and `Patient/$summary` answered an error and no document, and a CDR that holds the template does not store it. The template is in `v1.1.0`, which this release brings. **Affected:** v0.0.17 to v0.0.43 (#3286).
- `$toopenehr` refuses a patient summary and a vaccination history under the shipped `eps` and `euvac` sets, with `422` and the reason. A received `MedicationStatement` was stored twice, as an order and as an action, and a vaccination that was not given was stored without that word. **Affected:** v0.0.17 to v0.0.43. **How to look:** among the compositions under the patient summary template that came in through `$toopenehr` (their `feeder_audit` names FerroBRIDGE), those where an order and an action name the same medicine, and the vaccinations whose state is "initial" (openEHR 524). They have to be corrected by hand (#3286).
- Several entries of one kind in one composition under an ADL 2 template are each a resource of their own. A search and a read of a later entry answered what the first one says, under the id of the later one, so a problem list with two diagnoses showed the first one twice. An update of either was refused with `422`. The bridge writes one entry in a composition, so this takes a composition another application wrote. Templates in ADL 1.4 are not affected. **Affected:** v0.0.30 to v0.0.43 when the facade ran `annex-x`, and v0.0.6 to v0.0.43 with mappings of your own over an ADL 2 template (#3292).
- **A name that is no longer to be used goes out as an old one.** An HL7 v2 name with the type `NOUSE` (`PID-5.7`, table 0200) went out without a `use`, so the patient index and every other reader took it for a current name. It now has `use` `old`. A type for which FHIR has no use of its own, such as `NB` for a newborn's name or `S` for a pseudonym, still stands beside the empty `use` as the sender wrote it, in the extension `alternate-codes` (#3297).
- On the way out of openEHR, a condition of a mapping asks every occurrence of the element it points at, as on the way in. It asked the first one alone. **To check for a site with mappings of its own:** an `openehrCondition` whose target can repeat and is not the element its row maps. `one of` can hold now where it did not, and `not of` and `empty` can fail where they held. Of the shipped sets it changes one row: the patient summary no longer calls the period of a medicine unknown when a start date stands beside it (#3298).
- Of an element that repeats, the occurrences behind one without a value (a null flavour) go out over FHIR
  too. They were left out, and named as not read. Where FHIR has room for one value, the last one goes out
  and a warning says so, as for any element that repeats. A mapping of your own that reads two parts of one
  repeating cluster needs one row over the cluster above them, or the parts of two clusters can meet (#3300).
- An element that is recorded as not known, and that no mapping gives out, is named among what was not
  read. It was left out without a word (#3300).
- **A prescription never gives a dosage a route that is not its own.** The record holds the routes for the whole order, and an order with two of them went out with the last one on every dosage. Such an order now goes out with no route on a dosage and with both named in its text. A prescription whose dosages differ in their route is refused with `422`: send one prescription per route. The same holds for two different maximum doses, and for a maximum dose on one dosage only. **Affected:** the shipped set `mpd` in v0.0.16 to v0.0.43. **How to look:** in the records of that set, the orders with more than one route (`at0091`) (#3309).
- An operation and an implant keep their side, left or right, when the record holds the body site in parts (`CLUSTER.anatomical_location.v1`): "hip replacement, left" read as "hip replacement". `Procedure.bodySite` and `DeviceUseStatement.bodySite` tell the parts in their text, such as "Hip, Left", in a single resource, the patient summary and the hospital discharge report (#3310). An implant has one `bodySite`, so its text names every site the record holds, "Hip, Left; Hip, Right", and more than one has no code. In the list of a `Procedure` and a `Condition` the sites in parts stand first, so a reader of the first alone has the side. **Affected:** every release that maps a procedure or a device, up to v0.0.43.
- `fhirconnect`: when several values go into an element that takes one, a mapping function writes the last that gives something alone, or joins them (`MappingFunctions::join`). It laid each over the one before, so the code of one could stand beside the words of another (#3310).
- A `BodyStructure` says the side of the body: a left wrist left as "wrist". The side goes out as the `laterality` of the included structure, with its SNOMED CT code and the words of the record, and comes in from that code. The specific site and the aspect go out as a `qualifier`, and the anatomical line as a landmark (#3311). A `BodyStructure` with more than one `includedStructure` is refused, since the side of one was stored beside the name of another. **Affected:** v0.0.30 to v0.0.43, for a site that runs the set `annex-x`.
- **A search with the code system a read gave finds the record.** A read gives a code the address of its code system, and a search by that address missed a code your record keeps under a name only your terminology server registers. The search now asks the server for those names. If the server does not answer, the search is refused with `502`; with no terminology server, the answer says which code system was searched by its address alone (#3325).
- A code of ICD-10 in an HL7 v2 message that names its system `I10`, as HL7 table 0396 does, gets the address `http://hl7.org/fhir/sid/icd-10`. The quickstart runs FerroTERM 0.8.6, whose registry entry for ICD-10 is active; with 0.8.4 the name had no address (#3332).
- **A resource the bridge only reads is refused inside a Bundle too.** A mapping that writes nothing into openEHR, such as the one of the patient summary or of a `Location`, refused a resource sent alone with `405`, and `$toopenehr` refused it as well. An entry of a Bundle was run all the same, and the composition that run built held nothing of the entry: of a received summary, none of its medicines and dosages. Such an entry now fails the Bundle by name, or is skipped and counted where the source skips entries no mapping takes (#3333).
- **Values of two entries of a list are never stored as one.** Where several entries end in one place of the record, a value that only one had could stand beside the values of another: the dosages "1 tablet, oral" and "apply at night" were stored as both texts with one route, or as "apply at night, oral". The write is now refused with `422`, over the facade and for a received document, whichever dosage has the route, and the answer names both FHIR elements. Dosages that agree on the route keep it. Mappings of your own follow the same rule. It covers a list whose target node cannot repeat, and a list of references whose resources are written into the record, and compares all values its entries gave. Two imaging studies of one report, or two performing organisations, could be stored as the Study Instance UID of one with the description and start of the other, or as the name of one with the identifier of the other. Entries that each fill only instances of one and the same repeating node, such as the panels of a laboratory report, each an event, are kept as before. A `Patient`, `Practitioner` or `RelatedPerson` with several names, stored when `[cdr] demographic` is on, could get the given name of one with the family name of another ("Anna Müller" with the maiden name "Schmidt" became "Anna Schmidt"). Each name is now kept on its own (#3251). In `fhirconnect`, `to_openehr` keeps the values of the last entry and names the others in `Outcome::displaced`; it answers `EngineError::SeveralInOne`, which now names the FHIR `elements`, where a value of one entry stands beside a text made of several, or where one of the two stands in a repeating node, and `to_party` answers it for every entry that would lose a value to another. **Affected:** the set `mpd` from v0.0.16, `eps` from v0.0.17, `hdr` from v0.0.23 and `annex-x` from v0.0.30, and for studies and performers `imaging` from v0.0.22 (performers from v0.0.24), all up to v0.0.43. **How to look:** [the book](https://ferrobridge.eu/docs/evaluate/what-works-today.html#find-an-entry-made-of-two-dosages) says how to find such an entry (#3333).
- A laboratory report without a time is refused when one of its results states a time and another
  states none, and the answer names that result. It was stored, and the result without a time read
  back with the time of the one beside it (#3336).
- The date one medicine was asserted on (`MedicationStatement.dateAsserted`) is stored with that
  medicine. It was stored as the start of the whole patient summary, so every other medicine read
  back with it. A medicine recorded as an action has no place for such a date, and none is written.
  A summary written by an earlier release reads back without `dateAsserted`, and the date of the
  whole summary stays the date of the one medicine: it was stored there, and nothing in the record
  says so. A new version of the summary puts both right (#3338).
- A received resource is answered with a warning only for what the record does not hold. Every row of
  a mapping that only writes FHIR gave one, so an ordinary prescription was answered with a warning
  about a dosage that was stored (#3343).
- A resource sent without its date no longer reads back with the moment the bridge received it. The
  time openEHR requires is still filled in with that moment, and the `feeder_audit` of the node that
  holds it names it as filled: the start of the composition, the origin of a history, the time of an
  event and the time of an action. An action or an event without a time no longer takes the start of
  the composition or the time of the event beside it. The FHIR answer, the patient summary,
  the OMOP load and the description of a document (MHD) leave such a time out, in a record of an
  earlier release too where its filled start shows it. An element FHIR or the patient summary
  requires says `unknown` in its place. A laboratory result says so too, since its profile requires
  the time. A stay sent on its own with an end and no start is refused, because the record would hold a
  stay that starts after it ended. A history whose origin a mapping states keeps that origin. A
  prescription, a procedure and a result whose profile requires the date are refused without it, and
  the refusal names the element. A search by date still compares the time the record holds, so it
  finds such a record by the moment of receipt (#3346).
- **To do for a site with `[etl.visits]`:** add `c/feeder_audit AS visit_audit` to the visit query,
  and no visit opens from a filled start, one of an earlier release included. `config check` and the
  report of a run warn while it is missing (#3346).
- Two HL7 v2 messages about one order (OBR-3) that arrive at the same moment are both taken. The second waits for the first, 10 seconds at most, and is then judged by what the first one stored; it was answered `AR` at once before. An order still held after that is answered `AR`, as before, and the text asks for the same message again. The log line of a refused message names its reason code (#3351).
- **A security label is no longer lost without a word.** The label of a resource (`meta.security`, such as "very restricted") was dropped by every shipped mapping that has no row for it, so the record showed a restricted resource as an ordinary one. A composition has no place for who may read it. So the FHIR facade refuses a write whose resource, or a resource it contains, has a label, with `422` and the name of the element. A label of the `Bundle` refuses a transaction or a batch that writes. A level up to "normal" (`U`, `L`, `M`, `N`) is stored without it, and `Prefer: return=OperationOutcome` names it. `$toopenehr` and a received document name every label in their outcome (#3355).
  - An HL7 v2 message that restricts who may see its content (ORC-28, MSH-26, PD1-12, PV2-22, ARV) is stored and answered `AA` with a warning (`W`) that names each such field, also when it has a text and no code. The failures queue lists the message as `restriction-not-kept`, with the composition, so that somebody at your site can close the access.
  - **What to do:** when a client of yours sends labels, restrict the access in the record itself and send the resource without them.
- **A vaccination whose date is stated in words keeps the words.** `Immunization.occurrenceString`, such as "as a child", was dropped, and the write did not say so by default. The words now stand in the `feeder_audit` of the action, beside the time openEHR requires, which is filled in and named as filled, and the resource reads back with its `occurrenceString` and no date (#3356).
  - An `Immunization` with neither a date nor the reason it has none (`data-absent-reason`) is refused, and the refusal names `Immunization.occurrence[x]`, which R4 requires.
- A prescription sent without a `requester` no longer reads back as requested by who sent it. The
  record still names the sender, or FerroBRIDGE, as its composer, since openEHR requires one, and the
  `feeder_audit` says that nobody stated them. The answer gives the `requester` as `unknown`, as does
  a medicine in a discharge report, a dispense has no `performer`, and a laboratory report has an
  `unknown` author. This also holds for a signed-in professional: a resource has to name its
  requester. The outcome of the write says so (#3363).
- An HL7 v2 message names its author in OBX-16, or an order in ORC-12 or OBR-16. Who ordered a
  result, a letter or a vaccination and the operator who keyed in the event (EVN-5) still become the
  composer when nobody else is named, but no answer names them as the author. EVN-5 is read last (#3363).
- In a record of an earlier release that lists its composer as filled in, no answer names them as the
  author, because those releases did not record whether somebody stated them. This includes the
  clinicians of HL7 v2 messages stored by release 0.0.43 or earlier (#3363).
- An HL7 v2 update that names no place of care keeps the one the record states. The sending facility (MSH-4) replaced it before (#3364).
- **A result whose time cannot be read is refused, and does not take the time of its order.** An
  OBX-14, OBR-7, OBR-8 or SPM-17 that holds no date or time that exists, such as a month 13, is
  answered `AE` at that field and listed as `time-unreadable`. Nothing of the message is
  stored. An empty OBX-14 still takes the time of the order. The same holds for
  the time of a vaccination (RXA-3) and of a document (TXA-4, TXA-6) (#3369)
- **A final HL7 v2 result that comes again with its time is stored once.** A result without any time,
  sent again with the same value and now a time (OBX-14, OBR-7 or SPM-17), stood beside the first as
  a second final result. The time now takes its place in a new version of the report, and the `AA`
  warns the sender that it was taken as the earlier one. A time more than 15 minutes after the first
  message is another measurement, such as a second negative troponin, and stays a report of its own.
  A message that holds only a part of that report, or leaves out a comment, a range, a flag or a
  method of it, is answered `AE` and the first report stays. When it also brings a new result, it is
  stored as a report of its own, with a warning. Another value, specimen, device or conclusion is a
  result of its own, as before (#3371)
- **Each order and report of an HL7 v2 message names its own doctor.** Every composition of a
  message had the first clinician the message names. A second report now names its own responsible
  observer (OBX-16) and a second order who ordered it (ORC-12, OBR-16). One whose own order names
  nobody has no author, and takes no name from another order. When the results of one report name
  more than one observer, the first is its author, and the answer has a warning for each place whose
  name is not stored (#3375). A record stored before keeps the name it has, so look at messages with
  several orders.
- **A corrected report by specimen (`OUL^R22` to `OUL^R24`) finds the report it corrects.** Its ORC
  stands after the OBR, and the results behind it were read as those of no order (#3375). A new report
  has the time of its own OBR-7 or SPM-17 now. FerroBRIDGE does not know the reports by specimen that an
  earlier version stored: a correction of one of those still stands beside it, so look for them.
- **A letter and a vaccination say what nobody stated.** The author of a letter is who wrote it
  (TXA-9), and that of a vaccination who gave it (RXA-10), each from its own order. Who performed
  the activity (TXA-5), who ordered it (ORC-12, OBR-16), who keyed it in (EVN-5) and who gave a
  vaccination that is told from history only fill in the composer, and the `feeder_audit` says so. A
  letter without TXA-4 and TXA-6 and a vaccination without RXA-3 are stored, their times are named as
  filled in, and the `AA` warns at the field (#3375) (#3377)
- **A vaccination without a day is never merged unseen.** Two that name no day (RXA-3), or a year or a
  month alone, and no order number (ORC-3) are both stored when a list has both. A list that comes
  again is recognised by how many there are, with a warning at RXA-3. One beside another of the same
  vaccine that may be on the same day is stored, and the sender is asked to look. The Comment of the
  report says when the time shown is the time of receipt, for who reads the record with AQL. A year
  such as `9999` in the time of a result, a vaccination or a letter is answered `AE`, as a month 13
  is (#3375) (#3377)
- **A second vaccination (RXA) behind one ORC is no longer left out.** From HL7 v2.5 on such a message is
  answered `AE` at that RXA and nothing of it is stored. Before, it was answered `AA` without that
  vaccination, and its route and site stood with the one before. In v2.3, v2.3.1 and v2.4, where the
  ORC is optional, each RXA is stored as a vaccination of its own (#3375) (#3377)
- **The answer about a letter names the field of the message.** An observer of a part of a letter
  (OBX-16) only fills in its composer, after TXA-5. A second person in TXA-9 is told with a warning
  there. A signed letter that leaves out the time of the dictated one is refused at TXA-4 (#3375) (#3377)
- **Each report of an HL7 v2 message names its own laboratory, facility and device.** The performing
  organisation (OBX-23), the ordering facility (ORC-21) and the device (OBX-18) were read from the
  first segment of the message, so with several orders in one message every report got the first
  one's. Each now comes from its own order and results, and one that names none takes none of
  another. An ordering facility of a later order that no route names is answered `AE` there. A record
  stored before keeps what it has, so look at messages with several orders (#3378)
- **A second laboratory in one report is told to the sender.** A report stands under the first performing
  organisation (OBX-23) its results name. For each other one the `AA` now carries a warning with every
  place that names it (#3378)
- **One warning for each other observer of a report.** A report of 40 results with two observers
  gave up to 40 `ERR` segments. It now gives one for each other person, and its ERR-2 repeats with
  every place. A time of an analysis (OBX-19) that is no time is told with a warning at its field.
  In `ferrobridge-hl7v2` 0.63.0 `ack::Error` has `locations` in the place of `location` (#3378)
- The change feed goes on after FerroEHR 6.0.0-rc17 answers `410`, which says that it removed events a reader had not read. Before, the reader stood still for good. FerroBRIDGE now reads what was committed since from the record itself, checks the compositions the OMOP load and the outbound FHIR lane hold for deletions, tells the subscribers of the events lane, and only then acknowledges. Until then the consumer reports `degraded` and names the gap. A record the CDR no longer answers is parked in the failures queue: an operator decides whether what the bridge holds of it goes or stays (#3381).
- The events lane publishes `<kind>.missed.-` for each kind of object when events were missed. Deduplicate its messages on the `vo_id` and `sys_version` of the version a message names: one contribution can name several compositions in messages with the same `version_index` (#3381).
- **A vaccination dated after its own message, or before the birth of the patient, is refused.** It is
  answered `AE` at RXA-3 and nothing of the message is stored, and so is a letter whose activity
  (TXA-4) is dated after its message. A year or a month alone counts too, for a result (OBX-14)
  as well. Clocks may differ by 15 minutes, for a result too, which was refused from the first second
  on. A date alone may differ by one day, since a message can name its time in UTC and a dose its
  local date. Earlier versions stored such a date as given, and a schedule counts that dose, so look
  for vaccinations dated in the future (#3385)
- A list of undated vaccinations that comes again gives one warning that names each RXA-3, and no
  longer one for each (#3385)
- An `AA` also names the side of a specimen (SPM-9, or OBR-15.5 in an order without an SPM), the modifier of its type (SPM-5), its collection site (SPM-10) and the observation site of a result (OBX-20) when the record does not hold them. The same goes for the additives, amount, quality, appropriateness and container of a specimen (SPM-6, SPM-12, SPM-22, SPM-23, SPM-27, SPM-28), for OBR-9, OBR-45, OBR-46 and OBR-47, and for the probability and mood of a result (OBX-9, OBX-22). A code that says nothing out of the ordinary, such as a good quality, is not named (#3450).
- A repeated HL7 v2 result costs the bridge about a quarter less work. An element path of a map is resolved once, a value written into a resource copies only what it changes, and a result the record holds already is mapped once where it was mapped twice. What is checked and told is the same (#3456).

## [0.0.43] - 2026-12-23

Both OMOP routes lost the concept of a record that is older than the vocabulary's entry for it. This release repairs that, and it completes much of what `ferrobridge etl fhir` left out in 0.0.42. **Load every OMOP database again.**

**What was lost (#3016).** A record dated before the vocabulary recorded its concept or its mapping got concept 0. On `etl fhir` 0.0.42 that took the gender of every person born before 1970. On `etl run` it has been so since 0.0.4, for events of any table. A retired source code lost its concept too. No wrong concept was written. The run report now counts the codes that got no standard concept, by the reason and the vocabulary:

```text
codes with no standard concept, the loaded vocabulary does not hold the code: LOINC (12)
codes with no standard concept, the loaded vocabulary maps the code to no valid standard concept: ICD10CM (3)
```

Read these lines after your first load. A large count there means the vocabulary you loaded lacks codes your data uses.

**Before you run `etl run`, the incremental load or `etl fhir` on this release:**

1. Set `[etl] time_zone` to an IANA name such as `Europe/Amsterdam`. Every configuration with an `[etl]` section needs it now, also without `etl fhir`, and the server refuses to start without it.
2. Make the CDM and its bridge schema again, and load the data again. An earlier bridge schema does not record the time zone of its rows, so a run stops before it writes.
3. Name all files of one FHIR export in one `etl fhir` command, so that a medication statement finds its `Medication`.

`etl run` now converts each time to that zone, where it kept the clock each composition stated.

**`etl fhir` is still not ready for real use.** This release makes no claim of conformance to the HL7 FHIR to OMOP guide: its reference suite does not run in CI yet (#2960), and neither do the checks of the OHDSI Data Quality Dashboard on this route's output (#2923). These gaps are open:

- Race and ethnicity are written as concept 0 for every person (#3000).
- A patient's death is not written, and a patient record marked inactive is loaded like any other (#2973).
- A medication statement whose `Medication` is not in the input is refused.
- A finished admission and a completed medication that state no end are refused.
- A provisional, differential or refuted condition is left out, since the guide publishes no map for it.
- A code from a national edition of ICD-10, such as the Dutch or the German one, writes concept 0.
- A run does not record the versions the guide asks for (#2967).
- One database holds one source (#3004). Do not fill one database from both `etl run` and `etl fhir`: a person both know becomes two.

The operator console's mapping editor no longer overwrites a change somebody else saved. The vulnerability record of a release now says which vulnerability database its scans read. No published crate moves.

### Added

- `ferrobridge etl fhir` writes each row to the CDM table its concept belongs in: a procedure code that is a measurement in the OHDSI vocabulary goes to `MEASUREMENT`, and a code of a domain with no table of its own to `OBSERVATION`. These rows were refused. The run report counts the rows moved and each column their new table has no place for (#2963).
- The vulnerability record of a release names the vulnerability database its scans
  read and the date that database was made. The release and the weekly image scan
  download it first from the scanner project's own registry, and refuse one made
  more than 24 hours ago (#3003).

### Changed

- `ferrobridge etl run` and the incremental load write every date and datetime in
  the zone `[etl] time_zone` names, as `etl fhir` does. A time with an offset is
  converted, and one with no offset is taken as the clock of that zone. They kept
  the clock each composition stated, so one column could hold several zones. The
  `[etl]` section now requires `time_zone`, and a run of either job in another zone
  than the database holds is refused. The bridge schema records the zone with each
  composition: make a CDM an earlier release filled, and its bridge schema, again
  and load it again (#2987).

### Fixed

- On a phone, a failure with no mapping and a mapping with no template or target no longer show a doubled separator in the line under their name (#2992).
- The console's mapping editor no longer overwrites a change somebody else saved. A save names the digest of the text the draft was started from, whatever the page reloaded since. When the file changed, the editor shows the newest text against the draft and saves nothing until you start from the newest text or choose to keep your draft. A new file at a path that already holds one says so (#2994).
- Versions in the console exports a revision as a ZIP again, the archive Import takes (#2996).
- `etl fhir` reads the code of a medicine a `MedicationStatement` names by
  reference, from its `contained` or from a `Medication` of the same input. It
  wrote drug concept 0 with the reference as the source value. A statement whose
  medicine is not in the input is refused and counted. The command takes several
  files and reads them as one input, so a Bulk Data export with a file per type
  loads whole (#3002).
- `etl fhir` loads a resource coded by text alone, with concept 0 and the text as
  its source value, and an allergy keeps the text of its substance. It refused
  the first and lost the second. The run report counts these rows (#3007).
- `etl fhir` loads an observation whose text result is longer than its CDM column.
  The whole text goes to a `NOTE` row of the same person, visit and time, and the
  value column stays empty, since a cut result can say the opposite of the whole
  one. It refused such an observation. The run report counts the notes (#3008).
- A bridge without a state store shows its Versions page and its mapping pages in the console, where it answered a 409 error page (#3010).
- `etl run` and `etl fhir` no longer write concept 0 for a record that is older than
  the vocabulary's entry for its concept. The gender of a person born before 1970
  was lost on `etl fhir`, and so was the concept of an event dated before the
  vocabulary recorded the concept or its mapping, on both routes. A retired source
  code follows a "Maps to" that still holds. The run report counts the codes that
  got no standard concept, by the reason and the vocabulary. `etl run` has had
  this fault since v0.0.4. Load a database again to repair its rows (#3016).

## [0.0.42] - 2026-12-23

`ferrobridge etl fhir` follows the HL7 FHIR to OMOP guide 2.0.0. Each FHIR R4 resource runs through the guide's own R4 maps, with no openEHR in between, and the FHIRconnect and OMOCL chain it ran before is gone.

**Not ready for real use.** This release makes no claim of conformance to the guide. The R4 fixtures of the guide's reference tooling were run once by hand, against a small synthetic vocabulary: no fixture with valid R4 data was refused, apart from the one meant to be refused. The suite does not run in CI yet (#2960), and neither do the checks of the OHDSI Data Quality Dashboard on this route's output (#2923). These gaps are open:

- A medication given as a reference to a separate `Medication` resource gets drug concept 0, which is common in real exports (#3002).
- Race and ethnicity are written as concept 0 for every person (#3000).
- A resource whose concept belongs in another CDM table is refused, and not moved there (#2963). A code that maps to several concepts is refused whole when one of them belongs in another table, as many ICD-10 codes of the chapters R and Z do.
- A finished admission and a completed medication that state no end are refused, since nothing says on which day they ended.
- A provisional, differential or refuted condition is left out, since the guide publishes no map for it.
- A code from a national edition of ICD-10, such as the Dutch or the German one, writes concept 0.
- A patient's death is not written, and a patient record marked inactive is loaded like any other (#2973).
- A run does not record the versions the guide asks for (#2967).
- One database holds one source, so two hospitals cannot be brought together in one CDM.
- `etl run`, the openEHR route, still keeps the clock time each composition states (#2987).

**Before you run `etl fhir` on this release:**

1. Set `[etl] source` to your own name for the system the resources come from, and `[etl] time_zone` to an IANA name such as `Europe/Amsterdam`. Neither has a default, and the run refuses to start without them.
2. Load the FHIR package `terminology/omop-values/` into the server `[terminology]` names, and point `[mappings] fhir_omop` at the patched copy of the guide. `etl fhir` no longer reads `[mappings] directory`, `templates` or `omocl`.
3. Make the CDM and its bridge schema again if an earlier release made them, and load the data again. That schema records neither the source nor the time zone, so the run stops.
4. Never fill one database from both `etl run` and `etl fhir` (#2987).

The tables of the operator console now hold long names and many columns. The crates move to `ferrobridge-term` 0.39.0, `ferrobridge-validator` 0.40.0, `ferrobridge-hl7v2` 0.62.0 and `eehrxf` 0.75.0.

### Added

- The FHIR Mapping Language engine runs an R4 resource into a logical model, as the R4 maps of the HL7 FHIR to OMOP guide 2.0.0 need. A type a group names by a `uses` alias or URL is the logical model that URL names, and a logical model with a canonical URL is named by it, so the guide's `Observation` table stays apart from the R4 `Observation`. An R4 source is typed by its `resourceType` and FHIRPath reads it with its R4 definition, a choice element by its stem (`src.effective : dateTime`). `cast` reads `date`, `dateTime`, `code` and a strict `integer`, a `where` or `check` follows FHIRPath singleton evaluation, and a `translate` can ask the OHDSI vocabulary: the run records each code with its vocabulary key and the caller writes the concept ids once it has resolved them on the row's date. Two more defects of the guide's maps (#2946, #2947) are corrected by patches (#2919).
- The OMOP CDM writer resolves `person_id`, `visit_occurrence_id`,
  `visit_detail_id` and `provider_id` to a row another mapping writes, such
  as the `VISIT_OCCURRENCE` row of a FHIR `Encounter`, by that row's natural
  key, and refuses the commit with a typed error when no commit wrote it (#2951).
- `ferrobridge etl fhir` writes the gender, visit, admission, discharge, route, allergy and condition status concepts of the FHIR value sets it reads. The terminology server translates them through the new FHIR package `terminology/omop-values/`, whose rows are the ones the HL7 FHIR to OMOP guide 2.0.0 marks equivalent, and a concept is written only when the loaded OHDSI vocabulary holds it as Standard. `etl fhir` now needs a `[terminology]` server that holds the package, and stops before it writes when the server does not answer. The run report lists each code written as concept 0 by its value set, with its count (#2959).
- `ferrobridge-term` 0.39.0: `Client::lookup_properties` names the properties a
  `CodeSystem/$lookup` answers (`property`, such as `parent` and `child`), and
  `Client::value_sets` lists a server's value sets a page at a time, narrowed by
  `title` or `url`, with `Client::value_sets_at` for the next page. This breaks
  the API: a `Request::Lookup` you write field by field now takes `properties`,
  and an empty list asks what it asked before (#2975).
- `ferrobridge etl fhir` writes one row for each Standard concept a code maps to, as the CDM conventions ask: an ICD-10-CM code for two conditions gives two `CONDITION_OCCURRENCE` rows. A code with a concept of another CDM table refuses the resource, and the run report counts it by that reason (#2986).
- `etl fhir` writes the visit of a patient still admitted and the exposure of a
  medication still taken up to the day of the extract, and other visits and
  statements with no end by the rules of the CDM, THEMIS and FHIR R4. The run
  report counts each derived end. `--extracted` names the day of an older
  export (#2966, #2971).

### Changed

- `ferrobridge etl fhir` runs each FHIR R4 resource through the R4 maps of the HL7 FHIR to OMOP guide 2.0.0 on the FHIR Mapping Language engine, read from the patched copy of the guide that the new `[mappings] fhir_omop` key names. Each `translate` is answered from the loaded OHDSI vocabulary on the row's record date, and each row is keyed by its resource's `type/id`, so a re-run writes the same rows. The run report counts each resource no map writes a row for by its type. A resource whose status describes no realized event is excluded and counted by its type and reason, one with an unknown modifier extension is refused, and either loses the rows an earlier version wrote. The in-memory FHIRconnect and OMOCL chain that `etl fhir` ran before is removed with its element ledger, and `etl fhir` no longer reads `[mappings] directory`, `templates` or `omocl` (#2920).
- `ferrobridge etl fhir` writes every date and datetime in one time zone, the one the new required key `[etl] time_zone` names (`"Europe/Amsterdam"` for example). It refuses to start without the key, and it refuses a load into a database whose FHIR rows are written in another zone. A bridge schema made by an earlier release records no zone: make the CDM and its bridge schema again and load the data again. `ferrobridge etl run` does not follow the key yet (#2987), so do not fill one database from both routes (#2962).
- `etl fhir` needs the new key `[etl] source`, the name of the system whose
  resources it loads, and refuses to start without it. The database remembers
  the name, and a load from another source is refused before it writes a row,
  since two systems can both hold a `Patient/1`. The bridge schema's
  `resource_origin` table has a new `source` column: make a CDM that `etl fhir`
  filled before, and its bridge schema, again (#2999).

### Fixed

- The FHIR to OMOP guide's Measurement, Observation, vital signs, blood
  pressure and medication maps write every `*_concept_id` through
  `translate`, so the OHDSI vocabulary answers it, through a zero-context
  patch. The vital signs and blood pressure maps write the measured concept
  into `measurement_concept_id` and the EHR type concept 32817 into
  `measurement_type_concept_id` (#2937), and ImmunizationMapV4 copies the
  lot number into `lot_number` (#2953) (#2936).
- The bridge corrects five defects in the R4 maps of the HL7 FHIR to OMOP
  guide 2.0.0 with zero-context patches, applied only to its build copy.
  Every type concept column the maps leave unwritten gets the guide's EHR
  type concept, race and ethnicity get concept 0, and both vital signs
  maps read the subject (#2938). ObservationV4 selects its categories
  with `intersect` (#2939). medicationV4 no longer writes the reason a
  medicine was taken as its stop reason (#2940). ProcedureV4 writes the end
  of a performed period into `procedure_end_datetime` (#2941).
  SimpleVitalSignsMapV4 writes the LOINC code into
  `measurement_source_value` and casts no note (#2954).
- `ferrobridge etl fhir` refuses and reports three rows it used to write without a word: a row whose concept belongs to another CDM table, a vaccine dose marked as subpotent, and a patient record that another record replaces. The run report counts them by resource type and reason (#2963).
- `ferrobridge etl fhir` resolves all codings of an element together. A second coding, the hospital's own code for one, no longer overwrites the concept of the first with 0, and codings that name two different Standard concepts refuse the resource. Every concept has its source code beside it, and its source concept where the CDM has a column for one, so an allergy coded outside SNOMED CT keeps its substance. Vital sign and medication rows name the visit of their encounter, a laboratory result names a provider only when it has exactly one practitioner, and a blood pressure with a second code writes no extra row (#2965).
- The terminology client escapes `\`, `,`, `$` and `|` in the value of a search,
  as FHIR asks, so an assigning authority whose name holds a comma is looked up
  as one name and not as two (#2975).
- A form the console refuses goes back to its own page, also with a second tab open. The console answers `Referrer-Policy: no-referrer`, so its script names the page a visit leaves in the `Console-Page` header (`withConsolePage` of `@ferrohealth/ui` 0.34.6), and `ferrohealth-server` 0.17.2 reads it. The console went back to the last page its session saw in any tab (#2978).
- The operator console is built on `@ferrohealth/ui` 0.34.5, so its tables hold real data: a long name wraps, a date, a count or a badge stays on one line, and the header row stays in view while the page scrolls. A table wider than its place scrolls with its first column in view (#2979).
- `ferrobridge etl fhir` looks up ICD-10 (WHO), ICD-10-CM, ICD-10-PCS, ICD-9-CM, ICD-O-3, CPT, HCPCS, CDT, ATC, NDC, MedDRA and MeSH codes in the OHDSI vocabulary. A diagnosis coded in ICD-10 alone was written with concept 0. Several codings of one element are weighed by the HL7 FHIR to OMOP guide's Code Prioritization Framework, so a diagnosis coded in SNOMED CT and ICD-10 takes the SNOMED CT concept. The run report counts the codes of every code system it does not look up (#2986).
- `etl fhir` loads a resource whose business identifier is text, such as the
  record number `MRN-00001`. It refused each one, and with a patient every row
  of that patient. No identifier reaches the CDM (#2999).

## [0.0.41] - 2026-12-22

What v0.0.40 held, published: v0.0.40 was tagged and never published, since MyHealth@EU rebuilt its Core 1.0.1 CI build in place after the tag and the release lane's validation evidence refused the new bytes. The five MyHealth@EU CI builds the profile validator reads are now committed in the repository and read from there, so a rebuild upstream no longer stops a release, and Core and Laboratory are pinned to their builds of 2026-12-21. Every list and table of the operator console fits a phone on `@ferrohealth/ui` 0.29.0, and the Overview draws the HL7 v2 messages accepted per hour and lists the bridge's lanes. The mapping crates move to `serde-saphyr` 3 and `jsonschema` 0.66, publishing `openehr-mapping-core` 0.16.0, `fhirconnect` 0.30.0, `ferrobridge-hl7v2` 0.61.0 and `eehrxf` 0.74.0. The TLS stack moves to rustls 0.23.49, and FHIR Mapping Language maps are read in the FHIR R5 form.

### Added

- The FHIR to OMOP route has its conformance inputs (#2922): synthetic FHIR
  R4 resources for each of the 12 R4 maps of the HL7 FHIR to OMOP guide
  2.0.0, and resources no map reads. Each claims the input profile its
  map names, International Patient Access 1.1.0 or the R4 resource, and a
  test validates each against that profile with the bridge's validator.

### Changed

- FerroBRIDGE builds on rustls 0.23.49 (#2910). A rustls server from that
  release picks the key exchange group by its own rank, whatever order the
  client lists: a post-quantum group first, then P-384, then X25519 and
  P-256, in TLS 1.2 as in TLS 1.3. The listeners agree on X25519MLKEM768
  with every client that offers it, and on P-384 with a classical client
  that offers it. The clients still offer X25519MLKEM768 first, then X25519,
  P-256 and P-384, and agree on X25519MLKEM768 with every peer that supports
  it. With a classical peer the group is the peer's choice, P-384 from a
  rustls peer. The test stand-ins record the groups each `ClientHello`
  offers, and the client tests assert that order. `docs/post-quantum.md`
  states both.
- FHIR Mapping Language maps are read by the FHIR R5 mapping language (section 7.8). A map opens with its metadata header, `/// url = '...'` and `/// name = '...'`, in place of `map "url" = name`, and every embedded FHIRPath expression after `where`, `check`, `default` and `log` is written in parentheses. A group may hold no rule. The Nedap Ons template map is updated; a map saved in the older form is refused at save and at load until it is rewritten (#2926).
- The operator console is built on `@ferrohealth/ui` 0.33.0. The mapping flow opens with nothing picked, so the whole flow is in view. A picked node opens its details as a dialog over the graph, and Close, Escape or the pane gives the whole flow back (#2944).

### Fixed

- The R4 profile validator reads the MyHealth@EU CI builds (Core 1.0.1, Laboratory 9.2.0, Hospital Discharge Report 9.2.0, Master Value Sets Catalogue 10.1.0 and Imaging 9.1.1) from copies committed under `docs/specs/ehdsi-ci-builds/`, never from build-fhir.ehdsi.eu. That server overwrites a build in place under the same version, and the overwrite of Core 1.0.1 stopped the v0.0.40 release. Core and Laboratory are pinned to their builds of 2026-12-21 (#2931).

## [0.0.40] - 2026-12-21

The console on a phone. Every list and table of the operator console fits a phone on `@ferrohealth/ui` 0.29.0, with each row's state and menu on the screen. The Overview draws the HL7 v2 messages accepted per hour beside the records mapped to FHIR and to the OMOP CDM, and its Lanes card lists the FHIR facade, the OMOP ETL, the HL7 v2 listener and the change feed, each linking to its page. The mapping crates move to `serde-saphyr` 3 and `jsonschema` 0.66, publishing `openehr-mapping-core` 0.16.0, `fhirconnect` 0.30.0, `ferrobridge-hl7v2` 0.61.0 and `eehrxf` 0.74.0.

### Added

- The console's Overview draws the HL7 v2 messages accepted per hour beside
  the records mapped to FHIR and to the OMOP CDM, and its Lanes card lists
  the FHIR facade, the OMOP ETL, the HL7 v2 listener and the change feed,
  with the change feed's consumers following and its parked events, each
  linking to its page. `GET /operator/overview` gives each hour an `hl7v2`
  count and carries the change feed's `consumers`, `following` and `parked`
  counts (#2896).

### Changed

- The mapping crates move to `serde-saphyr` 3 and `jsonschema` 0.66, which
  their public APIs name: `openehr-mapping-core` 0.16.0 and `fhirconnect`
  0.30.0, with `ferrobridge-hl7v2` 0.61.0 and `eehrxf` 0.74.0 on them. A
  dependant that names a `serde-saphyr` or `jsonschema` type moves with them.
  Under `serde-saphyr` 3 a quoted or block scalar in a mapping file is a
  string unless a `!!` tag types it, and `!int` and `!str` are application
  tags; the mapping files this repository ships load unchanged (#2904).
- The operator console runs on `@ferrohealth/ui` 0.29.0, and every plain
  table takes the library's phone options, a column left out or written under
  the row's first cell, in place of the console's own copy of them (#2898).

### Fixed

- Every list and table of the operator console fits a phone on `@ferrohealth/ui` 0.27.0: the runs, the failures queue and its tabs, the mappings, the templates and the audit trail, and the tables of the overview, a run, the connections, the FHIR server, the OMOP database, the HL7 v2 listener, the diagnostics and the users write their secondary columns under the row's first cell and leave the rest out, so each row's state and menu are on the screen without sideways scrolling. The records per hour of the overview and the FHIR server and the runs chart place each point at its moment and name it in the tooltip, and a page's primary action on a phone sits in a bar after the last card (#2891).

## [0.0.39] - 2026-12-21

The mapping flow. A mapping file's new Flow tab draws the graph the bridge derives from its compiled program on React Flow, from the openEHR source through the mappings and the terminology look-ups to the FHIR or OMOP targets, with each node's health, count and open issues, which completes the console rebuild. The console moves to `@ferrohealth/ui` 0.23.0, so English dates read day, month, year and tab rows scroll on a phone.

### Added

- The console draws a mapping file's flow on its new Flow tab: a view-only graph on React Flow
  from the openEHR source through the mappings and the terminology look-ups to the FHIR or OMOP
  targets, as the bridge derives it from the compiled program, with each node's health, count and
  open issues, an Only issues filter, and the picked node's fields and failure link beside it.
  Below 40 rem the flow is an outline of the same nodes (#2821).

### Changed

- The console pins `@ferrohealth/ui` 0.23.0: Settings' tabs scroll in one row on a phone, a list search sizes its field from its placeholder, and English dates read day, month, year on a 24-hour clock (#2887).

## [0.0.38] - 2026-12-20

What v0.0.37 held, published: v0.0.37 was tagged and never published, since MyHealth@EU rebuilt four of its CI-build packages in place after the tag and the release lane's validation evidence refused the new bytes. The pins name the rebuilt Core, Hospital Discharge Report, Imaging and Master Value Sets Catalogue builds, and the bridge's documents validate against them. The operator console gains the Audit trail, Settings over the bridge's runtime registers, Preferences and Help.

### Added

- The console's Audit trail lists every change an operator made and every sign-in, newest first,
  with who, the action in words, its object and the reason, filtered by a range of days, an actor and an
  action, paged, and exported as CSV. The console reports each sign-in to the bridge through
  `POST /operator/audit/sign-in` once its session is established (#2823).
- The console has a Preferences page: language, theme, density, date format, time zone and single-key shortcuts, kept in this browser's own cookie, and the shell answers `G` then a letter to open a page (#2823).
- The console has a Help page: search the book, first tasks, the guides, the keyboard shortcuts, a diagnostic to copy into a report, and About with the console's version and the bridge's version, build and pins (#2823).
- The console's Settings: General, Users and roles, Notifications and Logging draw the bridge's
  `general`, `notifications` and `logging` registers beside what the configuration file sets, and
  save each with the version it read, so a save over a newer version is refused (#2823).
- `ferrobridge-operator-api` holds the register documents as `registers`, which the bridge answers
  and its console reads (#2823).

### Fixed

- The release validation evidence reads the MyHealth@EU Core 1.0.1, Hospital Discharge Report 9.2.0, Imaging 9.1.1 and Master Value Sets Catalogue 10.1.0 builds the publisher serves now: it rebuilt each in place under its unversioned URL, so the pinned sha256 no longer matched and the release stopped before publishing (#2882).

## [0.0.37] - 2026-12-20

The operator console rebuilt on Laravel for Rust with React pages on
`@ferrohealth/ui`, and the operator API that feeds it. The console draws
the Overview, the runs, the failures queue, the connections with the FHIR
server and the OMOP database, the mappings with the editor and the versions,
the HL7 v2 face, the change feed, the templates and the test pages, each
read from new operator API routes: a traffic record of every lane, one
failures queue with retry, assignment and dismissal, ETL runs and their
reports, connection checks, the runtime settings registers with the
notifier, the operator action record and dry runs. The library crates are
licensed under MIT OR Apache-2.0, the workspace moves to the openEHR crates
0.19.0 and `fhir-types` 0.10.0, and the vendor mirror is gone.

### Added

- The HL7 Europe Patient Summary form of `eehrxf` 0.73.0 writes the draft
  EEHRxF Annex IV past problems: each problem or diagnosis of the patient
  summary template's new "Past problems" section becomes a `Condition` entry
  of a section coded LOINC 11348-0 with its generated narrative, under the
  open section slicing of `composition-eu-eps` 1.0.0-ballot. `SLOTS` gains
  `PAST_PROBLEMS`, so it now holds 18 slots (#2805).
- A context whose start archetype the template carries at several nodes now compiles, as the patient summary's problem archetype under both its problem list and its past problems. `fhirconnect` 0.29.0 holds one root per node in template order (`Program::roots`, `Program::writing_at`, `StartOccurrence::root`, `EngineError::UnknownRoot`), and `to_fhir_each`, `$tofhir` and the facade's read and search map every occurrence under either node. The ids of the first node do not change. A create lands under the first node, and an update, single or in a transaction, keeps its entry under the node it sits in. A template with no node for the archetype, or with one such node below another, is still refused with `fc-unresolved-archetype-root`. FHIRconnect 1.0.0 is silent on several nodes, so the rule is FerroBRIDGE's own. A consumer that matches `EngineError` exhaustively adds the new variant (#2810).
- The console's Overview draws the bridge's overview document: what needs
  the operator, the lanes, today's records against yesterday's, the open
  failures and the records mapped per hour; the sidebar counts the open
  failures. The Runs page lists the OMOP ETL runs with their rows and
  refusals and starts a run, and a run's page shows its refused records,
  its rows per table and its deletion check, downloads its report and
  retries its refused records. The console runs on FerroUI 0.13.0 (#2817).
- The console's Failures page lists the failures queue by tab (open,
  resolved and dismissed, each with its count), filters it by lane and open
  state, and retries, assigns or dismisses the selected failures with a
  notice of how many the bridge reached. A failure's page shows why it
  failed and what to do, where it failed, the record by id only, the
  diagnostic, the similar open failures, its history and a note; Retry,
  Assign and Dismiss act on it. Every action reaches the bridge, which
  records it in its audit trail (#2818).
- The console's Connections page lists every system the bridge talks to or listens for, with today's calls, its state and its last check, and Check all. A connection's page shows its keys of the running configuration with where each value came from, its last checks, today's calls by operation and Check now. The FHIR server has its Overview (requests per hour, latency, refused share, resource types, identity and access, top refusals), its Capability from `/fhir/metadata` and its Security (issuers, transport and today's requests by SMART scope); the OMOP database has its Overview, Tables and Vocabulary with how to load one (#2819).
- The console's Mappings page lists the running set by mapping, the OMOCL mappings, every file and what the last load reported, and reloads the set. A mapping file shows its text with the lines its diagnostics name and its compiled program; the editor checks a draft against the running set and saves it with a reason. Versions lists every recorded version of the console files with what it changes, applies or rolls back one with a reason, and imports a mapping set as a ZIP. A failure links to the file that holds its mapping (#2820).
- The console's HL7 v2 page shows the listener's state and address, today's messages by type with the refused ones linked to the failures queue, the `[hl7v2]` settings and the concept maps the face runs. The Change feed page lists the parked events with Replay and a reason, the consumers with their positions and states, the bound queues and the newest failed pass (#2822).
- The console's Templates page lists the operational templates the running set compiled against with their source, archetypes, contexts and state, names the contexts and OMOCL files that map the picked one, and fetches them from the CDR again with a reload (#2822).
- The console's Test page runs a synthetic sample from openEHR to FHIR, from openEHR to OMOP as a dry run, from FHIR to openEHR or as a validation against a profile, shows what the bridge answered and, for a saved test case, how the output differs from the expected one, and saves a run as a test case. Nothing is committed (#2822).
- `GET /operator/overview` answers the console's Overview from a traffic
  record every lane counts into: today's and yesterday's records mapped,
  refused and delivered, each lane's counts, the records mapped per hour by
  target for the last 24 hours, the mappings running, the connections up
  and what needs the operator, each with the operator resource it points at (#2824).
- `GET /operator/facade` answers the FHIR facade's requests per hour
  (reads and writes), today's total and refused, the p95 latency, the top
  refusals by status and `OperationOutcome` code, and the mappings that
  serve each resource type; `GET /operator/facade/security` answers
  today's requests and refusals per SMART scope with the number of clients (#2826).
- `GET /operator/omop`, `/operator/omop/tables` and
  `/operator/omop/vocabulary` answer the OMOP CDM the ETL writes: the rows
  of each table and its rows at concept 0, the newest run's rows, the
  vocabularies loaded with their versions and concepts, and the release.
  The counts come from `omop_cdm::catalogue` and never carry a row (#2827).
- `GET /operator/hl7v2` answers today's messages on the HL7 v2 face by
  type: each MSH-9 message type with how many were accepted and refused
  and when the last was answered, and the day's totals. A count carries
  no part of a message but its type (#2828).
- `POST /operator/etl/runs` starts the `etl run` job in the server's
  process, one run at a time (`409` while one goes on, and across replicas
  with `[state]`), and `POST /operator/etl/runs/{run_id}/retry` starts a
  run that maps again only the compositions that run refused. `GET
  /operator/etl/runs/{run_id}/report` serves a run's document as a file,
  and a retry names the run it `retries` (#2829).
- `GET /operator/audit` and `GET /operator/audit.csv` read the operator
  action record: every change an operator made through the operator API
  and every console sign-in, newest first, with the actor, the action, what
  it acted on, the reason and the status, filtered by date range, actor and
  action and paged. `POST /operator/audit/sign-in` records a sign-in. The
  record lives in the state store and carries no clinical value or token (#2831).
- The `general`, `logging` and `notifications` settings registers: lanes switched on or off at runtime, a log level that falls back from `debug` after an hour, and a notifier that mails or posts mapping refusals, parked records, ETL runs with refusals and connection outages, with `POST /operator/notifications/test`, the `[notifications.smtp]` mail server and `GET /operator/operators`. A key the file owns is shown in `file` and refused on a write (#2832).
- `GET /operator/programs/{path}` answers what one mapping file compiled to
  in the running load, step by step (select, read, look up, set, check,
  write) with its source and target paths and its reads, writes and
  look-ups, and `GET /operator/programs/{path}/graph` answers the program as
  nodes and edges from its templates through its mappings to its FHIR
  resource types or CDM tables, each node with its count, its open failures
  and its load diagnostics. `GET /operator/mappings` names each file's
  state in the running load, its templates, its targets, the contexts that
  run it, today's records for a FHIRconnect file and the newest ETL run's
  rows for an OMOCL file. No answer carries a value of a record (#2833).
- `GET /operator/templates` lists every operational template of the
  running set and every one a FHIRconnect context names: where it came
  from (the CDR or the template directory, with its file), the archetypes
  it holds, the contexts and OMOCL files that map it, and its state
  (`compiled`, `warnings`, `errors`, or `unavailable` when the load could
  not read it). Fetching the templates from the CDR again is a reload,
  which reads every template a context names afresh (#2834).
- The operator API runs an OMOP dry run of a composition through the running OMOCL set (`POST /operator/omop/transform`), validates a FHIR resource against a profile of the facade's package set (`POST /operator/validate`), and keeps test cases in the state store (`/operator/test-cases`), each run against its expected output and each save and removal in the operator action record (#2835).
- The operator API keeps one failures queue in the state store: each
  composition an OMOP ETL run refused, each event a change-feed consumer
  parked and each work item the inbound engine parked, once per record,
  with its lane, reason, tries and history and never a clinical value.
  `GET /operator/failures` lists it by state, lane and mapping, and `GET
  /operator/failures/{id}` answers one failure with its history and the
  similar open ones. A retry or a dismissal goes through each failure's
  lane, assignment and notes change the queue alone, each action writes an
  audit line, and a later run that takes the record resolves its failure (#2840).
- The failures queue also holds each FHIR facade write the mapping refused
  and each HL7 v2 message the face answered `AE` or `AR`, named by the
  resource or by sender and MSH-10, never by a value. A retry of one
  answers `sender-resends`, since only the sender holds the record (#2841).
- The operator API lists the connections, one per readiness indicator,
  with their address, direction, lanes and last check
  (`GET /operator/connections`), answers one with its last six checks, and
  runs a check on demand (`POST /operator/connections/{id}/check` and
  `POST /operator/connections/check`). Every check readiness runs is kept
  too (#2845).
- `GET /operator/connections/{id}` answers today's calls to the CDR and
  the terminology server by operation, with their count, p95 latency,
  refused count and the lanes that made them; an ITS-REST call counts
  under its route template, so no identifier reaches the count.
  ferrobridge-term 0.38.1 reports each operation it sends to an
  `Observer` (#2846).
- `GET /operator/failures` names how each resolved or dismissed failure was settled (`settled`: when, by whom and why, the newest such step of its history) and the `mappings` that hold a failure in the selected states and lane. The console's Resolved and Dismissed tabs show who settled each failure, why and when, and every tab filters by mapping (#2859).
- The console's Test page deletes the saved test case it has open, from its More menu and after a confirmation (#2868).
- The console's test page has a fifth tab, HL7 v2 to FHIR: an operator pastes a synthetic message and sees the Bundle the HL7 v2 face would write, or the acknowledgment code and errors it would answer, with nothing stored, committed or acknowledged. The HL7 v2 page's Test a message opens it (#2870).
- The operator API runs one HL7 v2 message down the face's path as a dry run (`POST /operator/hl7v2/transform`): the message Bundle, the counted outcomes, or the acknowledgment code and the errors the listener would answer, storing, committing and acknowledging nothing (#2870).

### Changed

- The bridge and the operator console move to `ferrohealth-smart` 0.42.0, `ferrohealth-session` 0.40.0, `ihe-atna` and `ehds-logging` 0.46.0 and FerroPIX's `ihe-iti` 0.41.0, with one copy of each. A `[<lane>.credentials.oauth]` `scope` is read as an RFC 6749 §3.3 scope and requested with its tokens in byte order, which RFC 6749 §3.3 leaves free (#2763).
- The server takes `ihe-atna` and `ehds-logging` 0.48.0, the FerroAUDIT
  release on the `openehr-*` 0.14 line, with FerroPIX's `ihe-iti` 0.42.0
  built on it, one copy of each (#2766).
- The library crates `eehrxf`, `fhirconnect`, `openehr-mapping-core`, `fhir-search`, `ferrobridge-fhirpath`, `ferrobridge-validator`, `ferrobridge-hl7v2`, `ferrobridge-term`, `fhir-types` and `hl7v2-types` are licensed under MIT OR Apache-2.0, at your option, from eehrxf 0.66.1, fhirconnect 0.25.1, openehr-mapping-core 0.13.1, fhir-search 0.2.2, ferrobridge-fhirpath 0.12.1, ferrobridge-validator 0.36.1, ferrobridge-hl7v2 0.53.1, ferrobridge-term 0.35.1, fhir-types 0.9.1 and hl7v2-types 0.1.130 on (owner decision 2026-12-12). Each ships `LICENSE-MIT` and `LICENSE-APACHE`. Earlier versions keep the licence they were published under, and the server, the console and the other crates stay under the Business Source License 1.1 (#2768).
- FerroBRIDGE takes `ferrohealth-server` 0.16.6. The bridge writes no
  problem details of its own through it and bounds no caller's requests in
  flight, so neither of its two additions changes what the bridge answers (#2770).
- The inbound intake's `standard-webhooks` verifier follows Standard
  Webhooks 1.4.2, the release that publishes the `v2a` scheme (Ed25519 over
  the SHA-256 of `endpoint_id.msg_id.timestamp.payload`) and deprecates
  `v1a`; `v1`, `v1a` and `v2a` verify as before, and the documentation cites
  the release in place of a commit on the main branch (#2773).
- The end-to-end lane runs against FerroEHR 6.0.0-rc10 and FerroSMART 0.12.2,
  and the CI tools move to shellcheck 0.12.0, hadolint
  2.16.1, cargo-deny 0.22.3, cargo-semver-checks 0.52.0, trivy 0.77.0 and
  Chrome for Testing 159.0.8154.59 (#2773).
- `ferrobridge-fhirpath` converts quantities with the UCUM 2.3 essence, which
  adds eight units (`D`, the three Shore scales, `[Torr]`, `[UA]`,
  `[acr_ft]` and `[acr_i]`) and corrects the astronomical unit, the phot,
  the unified atomic mass unit and the electric and magnetic constants (#2773).
- The published crates whose sources the FerroEHR lint set touched move one
  patch and change no behaviour (#2776).
- FerroBRIDGE and its published crates build with Rust 1.100.1 and declare
  Rust 1.99 as their minimum supported version; it was 1.98. `eehrxf`
  0.66.2, `ferrobridge-hl7v2` 0.53.2, `ferrobridge-validator` 0.36.2 and
  `fhirconnect` 0.25.2 need Rust 1.99 or newer and change no behaviour (#2777).
- `ferrobridge-term` 0.36.0 takes `ferrohealth-smart` on any line from 0.41 to 0.44 (`>=0.41.3, <0.45`), so a product can move to `ferrohealth-smart` 0.44 and its `ferrohealth-server` 0.17 with one copy of each. The `smart` feature's `Client::from_endpoint` takes the endpoint table of whichever line the product builds. `ferrobridge-hl7v2` 0.54.0, `ferrobridge-validator` 0.37.0 and `eehrxf` 0.67.0 take `ferrobridge-term` 0.36 (#2780).
- Breaking: `fhir-types` 0.10.0 adds an `issues` output (`0..1`, `OperationOutcome`) to the `ConceptMap/$translate` response of R4, R4B, R5 and R6. The terminology ecosystem IG at `c624672` has a server say why a map the request names gives no translation in that OperationOutcome, with one `error` per reason (`requirements.md`, `$translate`, Choosing the ConceptMap). No FHIR version's `OperationDefinition` declares it. The response struct gains a field, which breaks any struct literal of it (#2784).
- The server moves to `ferrohealth-server` 0.17.0, `ferrohealth-smart` 0.44.0, `ferrohealth-session` 0.42.0, `ferrohealth-telemetry` 0.6.5, `ferrohealth-usage-report` 0.10.0 and `ihe-iti` 0.43.0, so its build holds one copy of `ferrohealth-server` and of `ferrohealth-smart`. `[server] compression_level` (1 to 9, 3 by default) sets the level gzip and Brotli compress a response at; responses were compressed at gzip 6 and Brotli 4 before, and a level outside 1 to 9 is refused at startup (#2787).
- Breaking: the bridge and its published crates build on `fhir-types` 0.10.0 again, the copy in this workspace, in place of the published 0.9.1. `ferrobridge-term` 0.37.0, `ferrobridge-fhirpath` 0.13.0, `ferrobridge-validator` 0.38.0, `ferrobridge-hl7v2` 0.56.0, `fhirconnect` 0.27.0 and `eehrxf` 0.69.0 expose `fhir-types` types in their public API, so each takes its next minor. The server moves to `ihe-atna` 0.49.0, `ehds-logging` 0.49.0 and `ihe-iti` 0.44.0, the releases that take `fhir-types` 0.10, so one copy of the FHIR model serves the facade, the audit spool and the identity source (#2789).
- The bridge moves to the openEHR crates 0.19.0 (`openehr-rm`, `openehr-base`, `openehr-its`, `openehr-sdt`, `openehr-am`, `openehr-query`, `openehr-adl` and `openehr-term`) and to `ferrohealth-secret` 0.2.3. `openehr-mapping-core` builds a template's example composition through `openehr-sdt`'s `example_composition_tree`, which sets the output `uid` on the built tree. The openEHR crates are public dependencies, so `openehr-mapping-core` 0.14.0, `fhirconnect` 0.26.0, `eehrxf` 0.68.0 and `ferrobridge-hl7v2` 0.55.0 each take a minor step (#2793).
- The mapping crates move to `jsonschema` 0.65, which their public APIs
  name: `openehr-mapping-core` 0.15.0 and `fhirconnect` 0.28.0, with
  `ferrobridge-hl7v2` 0.57.0 and `eehrxf` 0.70.0 on them. A dependant that
  names a `jsonschema` type moves to 0.65 with them (#2798).
- `ferrobridge-term` 0.38.0 takes `ferrohealth-smart` on any line from 0.41 to 0.45 (`>=0.41.3, <0.46`), so a product can move to `ferrohealth-smart` 0.45 with one copy of it. The `smart` feature's `Client::from_endpoint` takes the endpoint table of whichever line the product builds. `ferrobridge-hl7v2` 0.58.0, `ferrobridge-validator` 0.39.0 and `eehrxf` 0.71.0 take `ferrobridge-term` 0.38 (#2800).
- The server and the operator console move to `ferrohealth-smart` 0.45.0, with `ferrohealth-session` 0.43.0, `ihe-iti` 0.45.0 and `ferrohealth-ui` 0.6.12, so the build holds one copy of `ferrohealth-smart`. The console's `[oidc]` section takes the session crate's new keys: `private_key` or `private_key_file` with `kid` authenticate the console at the token endpoint by `private_key_jwt`, and `[oidc.launch]` takes SMART App Launch 2.2.0 EHR and standalone launches at `GET /launch` and `GET /login`. A sign-in whose code the provider refuses with `invalid_grant` now answers 401 with a fresh sign-in offered, where it answered 502 (#2802).
- The operator console is a Laravel for Rust app whose pages are React
  components drawn with `@ferrohealth/ui` 0.9.0, on the approved design:
  the frame with the Bridge, Mapping and Operations groups and the bridge's
  status pill, the sign-in, signed-out, expired and sign-in-stopped pages,
  and the Overview with what needs the operator, the mappings running, the
  connections up and each lane. The console's configuration has `[site]`,
  `[bridge]`, `[oidc]` and `[session]`; `APP_KEY`, `APP_URL` and
  `SERVER_PORT` set the app, and the image's health check asks `GET /up`.
  The release tarball carries the binary with the pages' bundle and root
  view (#2816).
- The FHIR packages the facade validates over move from `[facade.summary] packages` to `[facade] packages`, read once at boot; the patient summary and the operator API's validation share them. A configuration that still names `[facade.summary] packages` refuses to start (#2835).
- The console's Overview takes the family's overview shape on `@ferrohealth/ui` 0.18.0: four figures, each with its line (Open failures says when the newest was last seen, or that none is open), Needs attention with one quiet line when nothing needs you, the records mapped per hour, and the Lanes card beside the newest OMOP ETL runs with View all runs (#2856).
- `ferrobridge-hl7v2` 0.60.0: `inbound::Received::Answered` carries the errors of its acknowledgment beside the reply, one `ERR` each (#2870).
- The console pins `@ferrohealth/ui` 0.20.0: the failures queue selects rows through the library's selection bar, a counted notice draws as a two-line toast, and every list search names its kind (#2871).
- `GET /operator/audit` pages by `offset` and `limit` and answers `total`, with the actors and actions
  its facets offer as `actors` and `action_names`; the `before` cursor and `next` are gone (#2877).

### Removed

- The vendor mirror is gone: no pinned artefact is published as a release of
  this repository any more, and `scripts/vendor/mirror.sh` and
  `scripts/vendor/profile-packages.sh --mirror-stage` are removed. When a
  pinned URL serves bytes of another sha256, the fetch fails, names the URL
  and both sha256 values, and the pin needs a re-pin (#2803).
- The server-rendered console pages, the `ferrohealth-ui` pin, the
  console's Fluent catalogs, the browser journeys with their Chrome for
  Testing install, the stray-literal guard and the separate console site
  tarball are removed. The console pages the operator API cannot feed yet
  return with the issues under #2815 (#2816).

### Fixed

- The HL7 v2 inverse mapping writes back the v2 code of a reverse
  `$translate` match only when the match carries a coding in the v2 table
  it asked for: `match.concept`, the translation outcome R4 names, or
  `sourceConcept` where the server states the match as the map states it.
  Against FerroTERM 0.4.9 and later it wrote the FHIR code back unchanged
  (`mobile` in place of `PRS`); a match that hands back only the sent code
  is now counted as untranslated (#2775).
- A failed read of the operator action record (`GET /operator/audit` and `GET /operator/audit.csv`) answers the new `audit-unavailable` problem (`503`), no longer `registers-unavailable` (#2849).
- The console's failures queue wraps a long reason on a phone instead of running it into the table's
  horizontal scroll (#2875).

## [0.0.36] - 2026-12-11

Bounded FHIRPath and the `openehr-*` 0.11 line. FHIRPath evaluation runs
within limits the new `[fhirpath]` section sets (GHSA-w8vm-4wgx-6977), and
the bridge takes `serde_json` 1.0.157 for RUSTSEC-2026-0649 and
RUSTSEC-2026-0650, with the bearer token and onward token reads that no
longer parse an unverified payload into a JSON value. The workspace moves to
the `openehr-*` crates 0.11.0, which read template details only in the
ITS-JSON form, so FerroEHR 5.x is no longer supported as the CDR and the
end-to-end lane runs FerroEHR 6.0.0-rc9. The change-feed follower backs off
an idle feed up to `max_poll_interval`. The crates move to
`openehr-mapping-core` 0.13.0, `fhirconnect` 0.25.0, `ferrobridge-term`
0.35.0, `ferrobridge-fhirpath` 0.12.0, `ferrobridge-validator` 0.36.0,
`ferrobridge-hl7v2` 0.53.0 and `eehrxf` 0.66.0.

### Changed

- The bridge takes `ferrohealth-smart` 0.41.3, the `openehr-*` crates at 0.8.1, `ferrohealth-config` 0.5.2, `ferrohealth-telemetry` 0.6.3 and `ihe-iti` 0.38.1. The token check of the facade and the operator API reads no segment of a bearer token into a JSON value before its signature is checked, and refuses a segment longer than 16 KiB before decoding it. A `[cdm]` or `[state]` URL refused for an `sslmode` short of `verify-full` now opens its message with the section's escape hatch, `cdm.unverified_transport is off`, before the key, the mode and the `verify-full` rule. The console joins the lines it queued at each wake into one write and drains them when it stops. `openehr-mapping-core` 0.12.1, `fhirconnect` 0.24.1, `eehrxf` 0.65.2, `ferrobridge-term` 0.34.2 and `ferrobridge-validator` 0.35.2 follow, with no change to their API (#2710).
- The bridge takes `ihe-atna` and `ehds-logging` 0.44.1 with `ihe-iti` 0.39.1, which builds on `ihe-atna` 0.44. The audit spool wakes its writer thread only when the writer waits for a message. No configuration key or call changes (#2715).
- The bridge takes `ihe-atna` and `ehds-logging` 0.45.0 with `ihe-iti` 0.40.0, which builds on `ihe-atna` 0.45. No configuration key or call changes. The end-to-end tests and the performance gate run FerroPIX 0.0.62 as the identity source (#2732).
- The lock moves `serde` to 1.0.230, off the yanked 1.0.229 (#2732).
- `ferrobridge-term` and `ferrobridge-hl7v2` no longer enable the rustls
  `prefer-post-quantum` feature, which has no effect from rustls 0.23.48 on,
  and require rustls 0.23.48 or newer. The key exchange order is unchanged:
  every rustls configuration the bridge builds names X25519MLKEM768 first,
  then X25519, P-256 and P-384 (#2743).
- FerroBRIDGE takes `ferrohealth-server` 0.16.5, whose `run::Run` installs
  the family TLS provider as the rustls process default, with
  `ferrohealth-telemetry` 0.6.4 and `ferrohealth-usage-report` 0.9.1. The
  operator console's own install of that provider is gone, and its client of
  the bridge still falls back to X25519 with a peer that lacks
  X25519MLKEM768 (#2745).
- The workspace moves to the `openehr-*` crates 0.10.0 and takes
  `ferrohealth-smart` 0.41.4. The `openehr-*` types are part of the public
  API of `openehr-mapping-core` and `fhirconnect`, so they move to 0.13.0
  and 0.25.0, and `ferrobridge-hl7v2`, which requires `fhirconnect`, moves to
  0.53.0. A dependant moves the `openehr-*` crates to 0.10 with them (#2747).
- The mapping crates move to `jsonschema` 0.64, which their public APIs
  name. `openehr-mapping-core` 0.13.0 and `fhirconnect` 0.25.0, with
  `ferrobridge-hl7v2` 0.53.0 and `eehrxf` 0.66.0 on them, carry the move with
  the `openehr-*` 0.10 step. A dependant that names a `jsonschema` type moves
  to 0.64 with them (#2748).
- The workspace moves on to the `openehr-*` crates 0.11.0. Their types are
  part of the public API of `openehr-mapping-core`, `fhirconnect` and
  `eehrxf`, so the unreleased minor steps `openehr-mapping-core` 0.13.0,
  `fhirconnect` 0.25.0, `ferrobridge-hl7v2` 0.53.0 and `eehrxf` 0.66.0
  carry the 0.11 line. A dependant moves the `openehr-*` crates to 0.11 with
  them (#2751).
- Breaking: a bridge on `openehr-its` 0.11 reads `RESOURCE_DESCRIPTION.details`
  only in the ITS-JSON form, an array of keyed entries, so FerroEHR 5.x, which
  serves it as a JSON object on the ADL 2 template route, is no longer
  supported as the bridge's CDR. The e2e lane runs against FerroEHR
  6.0.0-rc9 (#2751).
- The change-feed follower reads a quiet feed less often: each read that finds
  nothing doubles the wait from `[change_feed] poll_interval` up to the new
  `max_poll_interval` (30 s by default), and the first read that finds an
  event sets it back to `poll_interval`. An idle bridge no longer reads both
  outboxes of the reference CDR every second (#2757).
- `ferrobridge-term` 0.35.0 takes `ferrohealth-smart` on the 0.41 or the 0.42 line (`>=0.41.3, <0.43`), so a product can move to `ferrohealth-smart` 0.42 with one copy of it. The `smart` feature's `Client::from_endpoint` takes the endpoint table of whichever line the product builds. `ferrobridge-hl7v2` 0.53.0, `ferrobridge-validator` 0.36.0 and `eehrxf` 0.66.0 take `ferrobridge-term` 0.35 (#2759).

### Fixed

- `ferrobridge-fhirpath`: a `System.Quantity` answers its `value` (a
  Decimal) and its `unit` (a String: the UCUM code, or the calendar keyword
  as the quantity's string form writes it), and any other member of one is an
  `EvalError::UnknownElement` (FHIRPath N1 §4.1.8). A quantity literal takes
  a value past the 32-bit Integer range, since its value is a Decimal (N1
  §4.1.8). Inside the equality of two complex values, a primitive child
  compares as an element, with its type, `id` and `extension`, so an
  extension on `family` or a `valueString` against a `valueCode` makes two
  values unequal (N1 §6.1.1, FHIR R4 fhirpath.html §2.9.1.2 and §2.9.1.5) (#2722).

### Security

Shipped with functional changes because: `main` keeps no maintenance branch, so the `serde_json` fix ships in the next release beside the family dependency moves already merged with it. Those moves change no configuration key, route or wire format; the one message they change, the refusal of a database URL short of `verify-full`, now names the section's escape hatch.

- FerroBRIDGE takes `serde_json` 1.0.157, which fixes RUSTSEC-2026-0649 and
  RUSTSEC-2026-0650 (`security/vex/serde-json.openvex.json`). Through
  1.0.156, with the `raw_value` feature `fhir-types` turns on, a `RawValue`
  read from a `Map` was not validated as one JSON value, and an input that
  nests the `$serde_json::private::RawValue` key bypassed the nesting limit
  of 128, so reading it into a `Value` could overflow the stack and abort
  the process. Request bodies and unverified bearer tokens reach that read,
  so 0.0.35 and the earlier releases are judged affected (#2705).
- FHIRPath evaluation is bounded (GHSA-w8vm-4wgx-6977, CWE-400, CWE-674).
  Through `ferrobridge-fhirpath` 0.11.0 an expression ran without limit: an
  endless `repeat()`, a `select()` chain building hundreds of millions of
  items, or brackets nested thousands deep could stall a worker or overflow
  the stack and abort the bridge. Structure-map rules over inbound data,
  facade search includes and package invariants all reach the evaluator.
  `ferrobridge-fhirpath` 0.12.0 evaluates within `eval::limits::Limits`
  (10 million operations, a million items, 10 MB strings, 1000 `repeat()`
  rounds, 1024 nested evaluations) and ends past one with
  `EvalError::Limit`. The parser refuses brackets nested deeper than 100 and
  more than 1000 operators (`ParseError::Nesting`, `ParseError::Operators`).
  The new `[fhirpath]` section sets the bounds for the bridge, and
  `Environment::with_limits` and `Validator::with_limits` set them for a
  library caller. A consumer that matches `EvalError` or `ParseError`
  exhaustively adds the new variants; `ferrobridge-validator` moves to 0.36
  and `eehrxf` to 0.66 with it (#2708).
- The CDR onward lane reads the `iss` and `sub` of the token the onward
  issuer returns through two typed claims, never the whole payload into a
  `serde_json::Value`, refuses a payload that is no JSON object, and refuses
  a payload segment longer than 16 KiB before it decodes it
  (`security/vex/serde-json.openvex.json`). Under serde_json 1.0.156 a
  hostile issuer could otherwise overflow the bridge's stack with a deeply
  nested payload (RUSTSEC-2026-0650) (#2709).

## [0.0.35] - 2026-12-06

Verified database TLS. Every PostgreSQL connection the bridge ships is TLS 1.3
with the server verified, and the server refuses a `[cdm]` or `[state]` URL to
a host on the network whose `sslmode` is short of `verify-full`, through the
family's shared transport rule. The CA file moves into the URL's
`sslrootcert`, as the other family products take it, and the `tls_ca` keys are
retired. The compose quickstart's CDM database serves TLS 1.3 alone under a
development CA its one-shot `cdm-tls` service makes, and a quickstart set up
for an earlier release writes the new `secrets/cdm_url` form. `eehrxf` exports
the MyHealth@EU Hospital Discharge Report binding set.

### Added

- `eehrxf` 0.65.1 exports `MYHEALTH_EU_DISCHARGE`, the required bindings of the
  MyHealth@EU Hospital Discharge Report 9.2.0 guide (the build of 2026-12-04):
  MyHealth@EU Core's, and `Procedure.code` to `eHDSIProcedureWithExceptions`,
  translated into SNOMED CT. The `MYHEALTH_EU_CORE` documentation no longer says
  the guide adds no binding (#2678).

### Changed

- `[cdm] url` and `[state] url` to a database host on the network must say
  `sslmode=verify-full`: `disable`, `require` and `verify-ca` are refused at
  start, naming the key and the mode, since only `verify-full` checks both the
  certificate chain and the host name (PostgreSQL 19 documentation, section
  32.19.1). A loopback host or a Unix socket keeps all four modes. The new
  `unverified_transport` key of each section accepts a weaker mode as an
  operator's escape hatch, and the server warns at every start while it is on (#2677).
- The compose quickstart's `cdm` database serves TLS 1.3 alone under a
  development CA the new one-shot `cdm-tls` service makes with no network, and
  its `pg_hba.conf` admits TCP over TLS only. `cdm-init`, `vocab-load` and the
  bridge connect with `sslmode=verify-full&sslrootcert=/etc/cdm-ca/ca.pem`,
  the URL the quickstart now writes into `secrets/cdm_url` in place of
  `sslmode=disable`. Each mounts a 1 MB `noexec,nosuid` tmpfs at `/tmp` for
  the socket of the TLS relay its connection pool goes through, so the root
  filesystem stays read-only (#2677).
- `[cdm] url` and `[state] url` take the CA file in `sslrootcert`, as libpq
  and the other family products do. `sslrootcert` named twice, naming a file
  that cannot be read, or naming `system` is refused at start (#2677).

### Removed

- `[cdm] tls_ca`, `[cdm] tls_ca_file`, `[state] tls_ca` and
  `[state] tls_ca_file`, with their `FERROBRIDGE__CDM__TLS_CA`,
  `FERROBRIDGE__CDM__TLS_CA_FILE`, `FERROBRIDGE__STATE__TLS_CA` and
  `FERROBRIDGE__STATE__TLS_CA_FILE` variables: name the CA file in the URL's
  `sslrootcert` instead. A configuration that still sets one is refused at
  start as an unknown key (#2677).

## [0.0.34] - 2026-12-06

v0.0.33 was tagged and never published: MyHealth@EU rebuilt the
`myhealth.eu.fhir.hdr` 9.2.0 package in place after the tag, so the release
lane's validation evidence refused the tarball it fetched. The package pins
now name the rebuilt hdr and imaging tarballs, and when a publisher rebuilds a
pinned CC0 tarball in place again, the fetch reads the pinned bytes from the
project's `vendor-mirror` release. v0.0.34 carries everything the changelog's
0.0.33 section lists, which reaches users with this release, and the changes
below. A FHIR facade write names its composer from the caller's token, by
`fhirUser`, client id or IHE IUA health professional identifier, and is
refused with `403` under the bridge's own CDR credential when the token
identifies nobody. Every TLS listener and client speaks TLS 1.3 alone by
default, and each takes a key that lowers the floor to TLS 1.2; the MLLP
listener and the PostgreSQL clients offer the FerroHEALTH family's suites and
key exchange groups. A `CodeSystem/$lookup` answer's `warning` outputs reach
the facade's outcome. The workspace moves to the `openehr-*` crates 0.8.0 and
`fhir-types` 0.9.0, with `openehr-mapping-core` 0.12.0, `fhirconnect` 0.24.0,
`ferrobridge-term` 0.34.0, `ferrobridge-fhirpath` 0.11.0,
`ferrobridge-validator` 0.35.0, `ferrobridge-hl7v2` 0.52.0 and `eehrxf`
0.65.0. Each breaking change below names what an operator or a crate user
changes.

### Changed

- Breaking: `fhir-types` 0.9.0 adds a `warning` output (`*`, `string`) to the `CodeSystem/$lookup` response of R4, R4B, R5 and R6. The terminology ecosystem IG has `$lookup` return this warning when ICD-11 or ICF answers a display in a language WHO does not publish with the English one (`icd-11.html`, Display Terms). No FHIR version's `OperationDefinition` declares it. The response struct gains a field, which breaks any struct literal of it (#2643).
- The bridge and its crates take the `openehr-*` crates at 0.8.0. An open archetype slot of an ADL 2 template now admits fillers by the ADL 2 rule, where a lone `includes` or `excludes` list is a recommendation, and an ADL 2 template that specialises no parent archetype is refused when its operational template is built (AOM2 `TEMPLATE` `Inv_is_specialised`). `openehr-mapping-core` 0.12.0, `fhirconnect` 0.22.0, `eehrxf` 0.63.0 and `ferrobridge-hl7v2` 0.50.0 follow (#2648).
- Breaking: the bridge and its published crates build on `fhir-types` 0.9.0 again, the copy in this workspace, in place of the published 0.8.2. `ferrobridge-term` 0.33.0, `ferrobridge-fhirpath` 0.11.0, `ferrobridge-validator` 0.34.0, `ferrobridge-hl7v2` 0.51.0, `fhirconnect` 0.23.0 and `eehrxf` 0.64.0 expose `fhir-types` types in their public API, so each takes its next minor. The server moves to `ihe-atna` 0.43.0, `ehds-logging` 0.43.0 and `ihe-iti` 0.38.0, the releases that take `fhir-types` 0.9, so one copy of the FHIR model serves the facade, the audit spool and the identity source (#2649).
- A FHIR facade write names the professional by their IHE IUA health professional identifier when the issuer's `[auth.issuer.<name>.attributes]` table reads `professional.hp_identifier`: the composer's `DV_IDENTIFIER` carries that identifier with type `hp_identifier`, issued by `professional.issuing_authority_name` (or the token's `iss`), and the composer is named by `professional.name` when the token states one. Such a caller is identified even without a `fhirUser`. The bridge moves to `ferrohealth-smart` 0.41.2 (#2663).
- The MLLP listener, the PostgreSQL clients of `[cdm]` and `[state]`, the AMQP client of `[events]`, the reference fetcher and the inbound recovery clients speak TLS 1.3 alone by default, as the HTTP listener and every endpoint client already did, and each takes a key that lowers the floor to `"1.2"` for a peer that cannot speak TLS 1.3: `min_version` in `[hl7v2.tls]`, `[events]`, `[facade.references]` and `[inbound]`, and `tls_min_version` in `[cdm]` and `[state]`. A deployment with a TLS 1.2-only HL7 v2 sender, database, broker or source sets that key to `"1.2"` in its table. `ferrobridge-hl7v2` 0.52.0 follows: `mllp::tls::acceptor` takes the protocol versions it serves (#2666).
- The operator console calls an `https` bridge over TLS 1.3 alone by default, as every FerroHEALTH client does, and `[bridge] min_version` lowers the floor to `"1.2"` for a bridge behind a proxy that cannot speak TLS 1.3 (#2668).
- The MLLP listener and the PostgreSQL clients of `[cdm]` and `[state]` offer the cipher suites and key exchange groups of every FerroHEALTH listener and client: X25519MLKEM768 first and, where a `min_version` or `tls_min_version` lowers the floor to TLS 1.2, only the four AES-GCM suites RFC 9325 §4.2 recommends, so a TLS 1.2 peer offering only ChaCha20-Poly1305 is refused. The usage report client speaks TLS 1.3 alone unless `[usage_report] min_version` lowers it (`ferrohealth-usage-report` 0.8.0, with `ferrohealth-server` 0.16.3). `ferrobridge-hl7v2`'s `mllp::tls::acceptor` takes the crypto provider beside the protocol versions (#2672).

### Fixed

- A FHIR facade write names the party the caller's token identifies as the composition's composer when the mapping sets none: a `PARTY_IDENTIFIED` whose one `DV_IDENTIFIER` is the `fhirUser` of a `Practitioner` or `PractitionerRole`, of the patient writing in their own record or of their `RelatedPerson`, or a machine's client id with type `device`, each issued under the token's `iss`. Under the bridge's own CDR credential a write whose caller identifies none of these is refused with `403 forbidden` before any CDR call (Regulation (EU) 2025/327 Art 13(4)), so a CDR that checks a relayed person act, such as FerroEHR under a client credentials `relay` grant, no longer answers `422`. The onward lane names the professional too (#2661).
- The bridge no longer drops the `warning` outputs of a `CodeSystem/$lookup` answer. The terminology ecosystem IG has `$lookup` answer an ICD-11 or ICF display in English with a `warning` when WHO publishes none in the requested language (`icd-11.html`, Display Terms). Breaking: `ferrobridge-term`'s `LookupOutcome::Found` gains `warnings`, read from the R4 to R6 answers, with a warning the server sent with no text carried as `UNTEXTED_WARNING`. Breaking: `fhirconnect`'s `Loss` gains `DisplayWarned`, which a run into openEHR declares when the display it wrote came with a warning; `of_warning` renders it as a `warning` issue of type `informational`. The facade reports it in the `outcome` of `$toopenehr` and `$validate`, and the loss log names it `display-warned`. `ferrobridge-term` 0.34.0 and `fhirconnect` 0.24.0 carry the change, and `ferrobridge-validator` 0.35.0, `ferrobridge-hl7v2` 0.52.0 and `eehrxf` 0.65.0 follow (#2665).

## [0.0.33] - 2026-12-05

Every eehrxf project runs from the CLI, laboratory reports reach the CDM, and the
facade's FHIR write interactions follow R4. `[mappings] templates` builds ADL 2
templates against the archetypes beside them, and the release carries the
`eehrxf` projects with their templates, so `etl fhir` and `mapping check` run
each project as shipped. `etl fhir` maps each resource with its Bundle beside
it and takes the composition language from the input, and the HL7 Europe
laboratory report maps its results, panels and reference ranges. The facade
ignores a create's `id`, serves the conditional update and processes each
transaction entry by its `request`; the OMOP ETL pages by keyset, looks each
code up once per run and defaults `person_policy` to `existing`. The workspace
moves to jiff 1.0, `fhir-types` 0.8 and `ferrohealth-smart` 0.41, a breaking
change to `[auth]` for MyHealth@EU issuers, with `fhirconnect` 0.21.2,
`ferrobridge-term` 0.32.0, `ferrobridge-fhirpath` 0.10.1,
`ferrobridge-validator` 0.33.0, `ferrobridge-hl7v2` 0.49.1 and `eehrxf` 0.62.1.
Each breaking change below names what an operator or a crate user changes.

### Added

- The book has a configuration reference generated from the configuration types: every key with its type, its default, its `FERROBRIDGE__` environment variable and its description. A drift test fails when the committed page falls behind the code, and `cargo run -p config-reference` rewrites it. The hand-written configuration page keeps the explanation of each lane and links the reference (#2316).
- The exchange-format lane measures each imaging report against the MyHealth@EU Imaging guide 9.1.1 as a conformance corpus of its own, with the guide's dependencies `hl7.fhir.eu.imaging` 1.0.0-alpha and `hl7.fhir.eu.base` 2.0.0-gamma pinned by sha256 from the HL7 Europe site, and a README badge (#2371).
- The facade and the operations lane share one cache of the
  terminology server's `$translate` and `$lookup` answers across requests,
  bounded by `[terminology.cache] max_entries` (default 10000, least recently
  used out first) and `max_ttl` (default 5 minutes, `0s` turns it off). An
  answer is kept only when the server sent it with a `2xx` status and no
  `no-store`, `no-cache` or `private`, and only while the freshness the
  server stated holds (RFC 9111 §4.2), never past `max_ttl`. The usage report
  counts `terminology_cache_hits` and `terminology_cache_misses` (#2507).
- `ferrobridge-term` 0.28.0 reads the freshness of each answer from its
  caching headers: `Client::translate_fresh`, `Client::lookup_fresh` and
  `Client::batch_fresh` return the answer with a `freshness::Freshness`, and
  `Freshness::read` reads one from a status and headers. `eehrxf` 0.56.0
  and `ferrobridge-validator` 0.29.0 move to it (#2507).
- `fhir-types` declares `useSupplement` (`canonical`, 0..*) as an input of `CodeSystem/$validate-code` on every version, from the terminology ecosystem overlay: the ecosystem IG uses a supplement other than a global language pack only when `useSupplement` references it, and its test suite sends the parameter to that operation. `CodeSystemValidateCodeRequest` gains `use_supplement` (#2536).
- The FHIR facade serves the conditional update, `PUT [base]/{type}?[search
  parameters]`, as FHIR R4 defines it (http.html §3.1.0.4.3), with the `_id`
  and `identifier` search the conditional create takes: one match is updated,
  no match and no body `id` creates, no match with a body `id` is `404`
  (`updateCreate` is false), another body `id` than the match is `400`, and
  several matches are `412`. A `batch` entry takes the same form, as a
  transaction entry already did, and the `CapabilityStatement` declares
  `conditionalUpdate: true` (#2567).
- `fhir-types` 0.8.0 declares, from the terminology ecosystem IG's ICD-11 page, a `designation` part (with `language`, `use` and `value`) under the `CodeSystem/$lookup` `property` output, which `source.details` returns, and a third subproperty level: a cluster member's own `postcoordination` subproperty, whose `value` is now optional, carries its axis as subproperties. FHIR R5 `OperationDefinition/CodeSystem-lookup` defines neither. Both are on every version, R4 to R6 (#2588).

### Changed

- The R4 profile validator's agreement corpus and the exchange-format lane run on HL7 FHIR Validator 7.0.8, which places a dangling `Composition.subject` at the entry that holds it; the agreement badge is 10/10 (#2329).
- The bridge and its crates move to jiff 1.0, with the family on it: `ferrohealth-smart` 0.39.0, `ferrohealth-server` 0.14.1, `ferrohealth-session` 0.37.0, `ferrohealth-usage-report` 0.7.0, `ehds-logging` and `ihe-atna` 0.34.0 and `ihe-iti` 0.32.0. The server reads search values through the workspace's `fhir-search` again. The crates that expose jiff or `ferrohealth-smart` take their next minor: `ferrobridge-fhirpath` 0.8.0, `ferrobridge-term` 0.27.0, `ferrobridge-validator` 0.28.0, `ferrobridge-hl7v2` 0.43.0 and `eehrxf` 0.54.0, with `fhir-search` 0.2.1 (#2481).
- Breaking: `fhir-search` 0.2.0 builds on jiff 1.0, so the instants, time
  zones and calendar dates its date API takes and returns are jiff 1.0
  types. A consumer moves to jiff 1.0 with it, and requires
  `fhir-search = "0.2"` (#2482).
- The bridge and its crates take the `openehr-*` crates at 0.5.3, whose `openehr-adl` is on jiff 1.0, so the workspace resolves one jiff. `openehr-mapping-core` 0.9.4, `fhirconnect` 0.17.1, `eehrxf` 0.54.1 and `ferrobridge-hl7v2` 0.43.1 follow (#2487).
- The mapping crates move to `jsonschema` 0.63, which their public APIs name, and take their next minor: `openehr-mapping-core` 0.10.0 and `fhirconnect` 0.18.0, with `ferrobridge-hl7v2` 0.44.0 and `eehrxf` 0.55.0 on them (#2493).
- The OMOP ETL looks each source code up in the vocabulary once per run: the
  first lookup of a `(vocabulary_id, concept_code)` reads every valid-flagged
  concept and `Maps to` row it can resolve through with each row's validity
  dates, and later lookups of that code, on any record date, decide from
  those rows without a query. Three hundred lookups of three codes now send
  four vocabulary queries where they sent four hundred. A run remembers at
  most 65,536 codes and resolves any further code by query.
  `omop_cdm::vocabulary::ConceptResolver::resolve_queries` reports the count (#2505).
- The CDR client keeps each answer's body once, as shared bytes, and reads it
  as an ITS-REST error body or RFC 9457 problem details only when a refusal
  or a caller asks. Every answer was copied into a new string, decoded twice
  as an error, and copied again for the caller, so a large AQL page cost two
  full copies and two full JSON parses beside the client's own decode (#2506).
- The bridge and its crates take the `openehr-*` crates at 0.6.0, whose ITS-REST client carries request and answer bodies as shared `Bytes`. The CDR client no longer copies a request body before sending it in case a `401` asks for a retry under a renewed OAuth token, and keeps each answer body without copying it. `openehr-mapping-core` 0.11.0 and `fhirconnect` 0.19.0 follow (#2506).
- The operator API's ETL run document carries the deletion sweep's mode
  (`deletions.mode`: `swept` or `skipped_incremental`) and the compositions
  the existence query missed while the CDR still holds them
  (`deletions.extant_unqueried`), and the console's run report draws both
  beside the deletion counts (#2516).
- `etl run --resume` reads the watermarks of a page of compositions in one
  query, the identifiers bound as one parameter, where it sent one query per
  composition; a resumed run over three compositions now sends one watermark
  query where it sent three. The rows it skips and commits are the same (#2520).
- The bridge and its crates move to `fhir-types` 0.7.0, built from the workspace again. The crates that expose `fhir-types` take their next minor: `fhirconnect` 0.20.0, `ferrobridge-fhirpath` 0.9.0, `ferrobridge-validator` 0.30.0, `ferrobridge-term` 0.29.0, `ferrobridge-hl7v2` 0.46.0 and `eehrxf` 0.57.0, and the server moves to `ihe-atna` and `ehds-logging` 0.38.1 and `ihe-iti` 0.33.0 (#2537).
- `eehrxf` 0.60.0 holds the Annex III `documentCategory` to the annex of the document's priority category: `Category::document_category_examples` gives the LOINC codes draft EEHRxF Annexes IV, VII, VIII and IX name (`60591-5`, `18748-4`, `11502-2` or `70004-7`, `34105-7`), a document whose annex names the element is refused without one (`DocumentError::MissingMetadata`), and a prescription or dispensation, whose Annexes V and VI name none, is described by its priority category alone and refused with a `documentCategory` (`DocumentError::UnnamedCategory`) (#2542).
- `eehrxf` 0.60.0 writes the empty reason of an HL7 Europe Patient Summary section as a code of HL7 Data Absent Reason, the binding draft EEHRxF Annex IV gives, and refuses the document when the allergies, problems, medication summary, medical devices, procedures or immunisations section holds no entry and no empty reason. `Section::absent_because` takes a `DataAbsentReason`, `as-text` for a section whose information is narrative only; `Form::reasons` names the code system each form writes, and a reason of another code system is refused with `DocumentError::ReasonSystem`. The IPS 2.0.1 form keeps `list-empty-reason`. `SectionRule::Reasoned` and `DocumentError::Unreasoned` name their source `rule`, a profile invariant or an annex. `Patient/$summary` in the HL7 Europe form writes `unknown` for a section the record leaves empty and `unsupported` for one no openEHR content feeds (#2549).
- The imaging report carries the `Medical-Imaging` priority category under both canonical URLs of the code system, and its study UID identifier carries both type codings, so it meets HL7 Europe Imaging Report 1.0.0-ballot and the 1.0.0-alpha base of MyHealth@EU Imaging 9.1.1. A received imaging report is recognised by either category URL. `eehrxf` 0.58.0 replaces `Category::document_category` with `Category::document_categories`, and `Form::categories` holds the codings of each category (#2555).
- Breaking: `ferrobridge-term` 0.30.0 builds its `smart` feature on `ferrohealth-smart` 0.40, so `Client::from_endpoint` takes a `ferrohealth-smart` 0.40 endpoint table, and a product moves to `ferrohealth-smart` 0.40 and `ferrohealth-server` 0.15 with it. The server and the operator console move to `ferrohealth-smart` 0.40.0, `ferrohealth-server` 0.15.0, `ferrohealth-session` 0.38.0 and `ihe-iti` 0.34.0, one copy of each. `ferrobridge-hl7v2` 0.47.0, `ferrobridge-validator` 0.31.0 and `eehrxf` 0.59.0 take `ferrobridge-term` 0.30 (#2576).
- Breaking: an issuer or an onward federation table with `mapping = "ehdsi"` reads a MyHealth@EU contact point's attributes from the IHE IUA claims under `extensions.ihe_iua` (IHE IUA §3.71.4.2.2.1.1), as `ferrohealth-smart` 0.40 writes them; only what IUA has no claim for stays under `ehdsi`. An authorization server and the bridge move together (#2576).
- Breaking: a handler that runs past `[server] request_timeout` off `/fhir` answers `503` with an RFC 9457 `about:blank` problem, where it answered `408`; RFC 9110 §15.5.9 keeps `408` for a request the server did not receive in full, which now answers only a request whose body is still arriving. Under `/fhir` a handler past the timeout still answers `504` with the `timeout` issue, and a body that had not arrived answers `408` with the `timeout` issue. The key sets an issuer serves are held for the freshness its response gives, between `jwks_refresh_interval` and `jwks_max_age` (#2576).
- The bridge and its crates move to `fhir-types` 0.8, built from the workspace again, which adds `designation` and a third subproperty level to the `CodeSystem/$lookup` property. The crates that expose `fhir-types` take their next minor (`ferrobridge-fhirpath` 0.10.0, `ferrobridge-validator` 0.32.0 and `ferrobridge-term` 0.31.0, beside `fhirconnect` 0.21.0, `ferrobridge-hl7v2` 0.48.0 and `eehrxf` 0.61.0), and the server moves to `ihe-atna` and `ehds-logging` 0.40.0 and `ihe-iti` 0.35.0 (#2591).
- `fhir-types` 0.8.1: the XML codec joins each key it looks up on the stack, so
  `to_xml` and `from_xml` no longer allocate a string for every schema field and
  choice variant. A round trip of a three-parameter `Parameters` resource makes
  175 allocations where it made 754. The XML it writes and the JSON it reads
  back are unchanged (#2608).
- `fhir-types` 0.8.2: the codec keeps the element path it reports errors at in
  one buffer, so the JSON and XML codecs no longer allocate a string for every
  element they enter. A round trip of a three-parameter `Parameters` resource
  makes 156 allocations where it made 175. Every error message and location is
  unchanged. The workspace crates that require
  `fhir-types` exactly take their next patch with it: `fhirconnect` 0.21.1,
  `ferrobridge-term` 0.31.1, `ferrobridge-fhirpath` 0.10.1,
  `ferrobridge-validator` 0.32.1, `ferrobridge-hl7v2` 0.48.1 and `eehrxf`
  0.61.1 (#2618).
- Breaking: `ferrobridge-term` 0.32.0 builds its `smart` feature on `ferrohealth-smart` 0.41, so `Client::from_endpoint` takes a `ferrohealth-smart` 0.41 endpoint table, and a product moves to `ferrohealth-smart` 0.41 and `ferrohealth-server` 0.16 with it. `ferrobridge-validator` 0.33.0, `ferrobridge-hl7v2` 0.49.0 and `eehrxf` 0.62.0 take `ferrobridge-term` 0.32. The server and the operator console move to `ferrohealth-smart` 0.41.0, `ferrohealth-server` 0.16.1, `ferrohealth-session` 0.39.0 and `ihe-iti` 0.36.0, one copy of each (#2622).
- The post-quantum inventory counts TLS certificate authentication and both outbound certificate verification rows as safe, and the post-quantum badge reads 23/23. With an ML-DSA-44, ML-DSA-65 or ML-DSA-87 certificate and key (RFC 9881), every listener and client authenticates in TLS 1.3 with the ML-DSA signature schemes (IANA TLS SignatureScheme 0x0904 to 0x0906). Tests now cover the MLLP listener, the HTTP listener, the CDR client against its trust roots and the PostgreSQL pool (#2332).

### Fixed

- The MLLP listener survives a failed accept: an aborted, refused or reset
  connection is skipped, and any other failure, such as the process reaching
  its file-descriptor limit, is logged and the listener accepts again after a
  one-second pause, where one such failure used to stop the bridge. The new
  `[hl7v2] max_connections` (default `256`) bounds the open MLLP connections
  across the TLS and the plain listener; a connection holds its place from
  before its TLS handshake, and one accepted past the limit is closed
  unanswered. In `ferrobridge-hl7v2` 0.45.0, `serve_with` and `serve_tls`
  take the connection semaphore and the `serve` functions return `()` (#2498).
- A facade count that reads the CDR's rows (`_summary=count`, `_count=0` or `_total=accurate` on a search that binds a node, an `_id` or a split entry) reads at most the new `[facade] search_total_rows_max` rows, 1000 by default, and leaves `Bundle.total` out past them (R4 search §3.1.1.5.2). Counting records no identity: it maps the entries it counts under the ids the identity map holds or would record (#2499).
- `etl run` no longer skips a row when the CDR deletes a composition during
  the run. The composition and visit queries are paged by keyset: each page
  after the first runs the query with its `ORDER BY` keys compared to the last
  row's values, bound as `keyset_N` query parameters, in place of an `offset`
  that a deletion shifted. A configured `[etl]` query must now select every
  `ORDER BY` key under an alias and name no parameter starting `keyset_`, and
  a row with no value in an `ORDER BY` key stops the run with an error naming
  the key and the version uid (#2500).
- A refusal of the outbound FHIR lane now keeps its cause. The endpoint's
  `OperationOutcome` and the facade's own mapping refusal reach the log and
  the parked event's cause as a bounded excerpt: at most eight issues, each
  with its severity, code and first expression or location, never the
  issue's `details` or `diagnostics`, and an expression holding a quoted
  literal withheld. A referenced resource the facade could not fetch keeps
  the client's error (without its URL) or the server's excerpt as the cause
  in place of a flattened message (#2501).
- The facade fetches the references of one level concurrently, at most
  eight at a time, in place of one after another, and reads a remote body
  up to 4 MiB: a `Content-Length` past the limit, or a body that runs past
  it while it is read, refuses the request that reads the reference with a
  `502` naming the limit (#2502).
- An incremental `etl run --since` no longer reads every unchanged
  composition from the CDR: it sweeps for no deletions, and the run report
  says so (`deletions.mode`, `skipped_incremental`). A full run asks the CDR
  one AQL query per batch of up to 100 compositions which of them it still
  holds, selecting only their ids, and reads only the ones it does not
  answer, which a deletion answers `204` with no body. A composition the
  query misses and the CDR still holds is listed as extant but unqueried
  (`deletions.extant_unqueried`) and never removed (#2503).
- The incremental OMOP load no longer rebuilds every derived table and reads
  every visit on each pass. It keeps the visits across passes and reads again
  only those of the EHRs a pass touched, with the visit query narrowed to
  them, retires only their visits, and derives the observation period and the
  eras for their persons alone, over a schema of views created and dropped in
  one transaction; a pass that touches no person reads and derives nothing.
  `omop-cdm` adds `derived::persons`, `CdmWriter::persons_of` and the
  `VisitScope` argument of `retire_visits` (#2504).
- The MHD document listing and the patient summary no longer skip a
  composition when the CDR deletes one while they page through its answer.
  Both now start each page after the last row's version uid, as `etl run`
  does, in place of an `offset` a deletion shifted (#2509).
- The FHIR facade's create (`POST [base]/{type}`, and a `POST` entry of a
  `batch`) ignores the body's `id`, `meta.versionId` and `meta.lastUpdated`,
  as FHIR R4 requires ("If an id is provided, the server SHALL ignore it",
  http.html §3.1.0.8). Every create commits a new composition and answers
  `201 Created`; a re-sent create no longer answers `200 OK` as a replay or
  revises the composition an earlier create produced. A client that must not
  duplicate a record sends `If-None-Exist` (§3.1.0.8.1); a change to a
  resource the facade holds is an update, `PUT [base]/{type}/{id}` (#2540).
- `[cdm] person_policy` defaults to `existing`, the OMOP CDM v5.4 convention
  for a person with no year of birth ("all the person's data should be
  dropped from the CDM instance", `person.year_of_birth`): a composition
  whose EHR has no `PERSON` row is refused and counted in the run report.
  `create_on_first_sight`, which writes a placeholder `PERSON` row with
  `year_of_birth` 0, stays as an opt-in departure from the convention; set it
  in `[cdm]` to keep the earlier behaviour (#2541).
- A `POST` entry of a FHIR transaction Bundle ignores the resource `id` and
  `meta.versionId`, as FHIR R4 requires (http.html §3.1.0.11.2: the id "is
  ignored; the server generates an id"): it always creates, and a re-sent
  transaction no longer answers `200 OK` as a replay or revises a composition
  an earlier delivery produced. An entry's `request.ifNoneExist` is the
  conditional create of §3.1.0.8.1: one match creates nothing for that entry
  and answers `200 OK` with the found resource as `location`, several refuse
  the Bundle with `412`. An HL7 v2 message is still recognised when it is
  delivered again (#2548).
- A FHIR transaction Bundle reads each entry's `request`, as FHIR R4
  processes each entry "as if they were an individual interaction"
  (http.html §3.1.0.11): a `PUT [type]/[id]` entry updates that resource
  inside the Bundle's contribution, replacing its entry and keeping every
  other entry of the composition; a `PUT [type]?…` entry is a conditional
  update (§3.1.0.4.3); a `GET` entry is answered after the writes
  (§3.1.0.11.2); `DELETE`, `PATCH` and `HEAD` entries are refused with `405`;
  an entry with no `request` is refused with `400` (`bdl-3`), and so are two
  entries that update one resource. A `PUT` entry was mapped as a create
  keyed on the resource `id` and `meta.versionId` before. A transaction with
  no entry answers an empty `transaction-response` (#2556).
- `etl fhir` and `$toopenehr` take the composition language from the input: a resource's own `language`, then for `etl fhir` the `Composition.language` of the document Bundle it came in, then `[operations] composition_language`. A BCP 47 tag becomes its code of the openEHR `languages` code set (the whole tag, else its primary language subtag), and a tag with no code is refused. The HL7 Europe laboratory reports that state a language now map with no configured default. `fhirconnect` 0.21.0 adds `OperationError::Language` and `engine::traverse::defaults::language_code` (#2574).
- `[mappings] templates` reads ADL 2 templates: every `.adls` and `.adlt` file is built into an operational template (OPT2) against the ADL 1.4 (`.adl`) and ADL 2 archetypes of the directory, beside the OPT 1.4 files it already read. The `eehrxf` crate ships its templates under `crates/eehrxf/templates/` (its eight FerroBRIDGE templates, each specialising a CKM archetype, the CKM archetypes they name, and the KDS and FerroEHR templates the `annex-x` project names), and the release tarball (`eehrxf/`) and the image (`/usr/share/ferrobridge/eehrxf`) carry the projects with those templates, so `etl fhir` and `mapping check` run every project as shipped (#2575).
- `eehrxf` 0.58.1 writes a display on the imaging report's `Medical-Imaging` category under the HL7 Europe Imaging Report 1.0.0-alpha code system URL and on the Study Instance UID identifier type `0020000D`, so a gateway with no terminology server receives another gateway's imaging report (#2579).
- The MHD Document Responder no longer answers `500` for a document whose Composition carries no `category` (draft EEHRxF Annex III Table 1 `documentCategory`): Find Document References [ITI-67] answers `200`, leaves the document out and names it in a warning of the searchset's `OperationOutcome` (ITI TF-2: 3.67.4.2.2), and a read of its `DocumentReference` answers `422` with an `OperationOutcome` naming the missing element (#2587).
- A FHIRconnect run whose composition has no `language` or `territory` (no mapping writes it, the input states no language, and no default is set) is refused as `EngineError::UnsetCompositionAttribute` naming the attribute, before the composition is built. `etl fhir` adds which `[operations]` key gives it a default. FHIR carries no territory, so `[operations] composition_territory` stays its only source outside a mapping: the custodian addresses of the HL7 Europe Laboratory Report 2.1.0 example documents hold no ISO 3166 country (#2599).
- The `laboratory` project of the `eehrxf` crate takes a laboratory report's event time from its results' `effective[x]` when the report states none: HL7 Europe Laboratory Report 2.1.0 makes `DiagnosticReport-eu-lab.effective[x]` optional and `Observation-resultslab-eu-lab.effective[x]` mandatory. The report's own time still wins when it states one (#2600).
- `etl fhir` maps a resource read from a Bundle as the focus of the whole Bundle, so its references resolve to the other entries by the FHIR R4 rules: a HL7 Europe laboratory report now carries the results and specimens its document holds. In a document Bundle whose Composition is written, every entry the Composition's run read is carried in that composition and mapped no further, counted as `carried in a document` in the run report. `fhirconnect` adds `ToOpenehrRequest::with_focus` and `OperationError::Focus` (#2603).
- The `laboratory` project of the `eehrxf` crate maps a laboratory result that is a panel (`hasMember` with no `value[x]`, which HL7 Europe Laboratory Report 2.1.0 invariants `eu-lab-1` and `obs-6` admit) to an event of its own in `ferrobridge_laborbericht.v1.0.0` (`data[at0001]/events[at0002]`): the panel's code is the event's test name (`items[at0005]`) and its members are the event's analytes. A result with a value and members is an analyte too. A member's own members bind to the panel's event, which the template gives no place for, so they stay unread and the `etl fhir` ledger reports them unmapped. Reference ranges map onto a quantity result only. On the way back, a composition holding more than one event refuses `$tofhir` with `EngineError::SeveralForResource`, because FHIRconnect has no construct to say which event is the report's (#2621) (#2609).
- An extension `overwrite` of a nested mapping method, named by its dotted path such as `eventParent.eventTime`, now keeps that method's own name under its parent, as FHIRconnect `extension-methods.adoc` §Overwrite reads. Diagnostics and the compiled program name it `eventParent.eventTime`, where they named it `eventParent.eventParent.eventTime` (#2619).
- The `laboratory` project of the `eehrxf` crate maps a quantity's reference ranges back to FHIR without a gap when the quantity holds other reference ranges and no normal range: the normal range maps back only when one is held, so `$tofhir` no longer refuses with "would leave a gap" (for example the reports of `Bundle-SimpleChemistryResultReport.json`, whose ranges are typed `normal`). The `annex-x` project's analyte extension takes the same range rules, so a coded result's reference range no longer refuses its composition there (#2629) (#2627).
- The `annex-x` project of the `eehrxf` crate maps a laboratory report as the `laboratory` project does: a report with no `effective[x]` takes its results' time, and a panel result (`hasMember` with no `value[x]`) is an event of its own in `KDS_Laborbericht` with its members as analytes (#2631).

## [0.0.32] - 2026-11-29

v0.0.31 was tagged and never published: the release lane's performance gate
built both arms cold in one job and ran past the 60-minute limit, so every
later leg was skipped. The gate now builds the two arms on two runners at once
(#2468). v0.0.32 carries everything the changelog's 0.0.31 section lists
(Nedap Ons as a complete source, post-quantum signatures, the MyHealth@EU
bindings and the move to `fhir-types` 0.6.0), which reaches users with this
release, and that fix.

### Fixed

- The release lane's performance gate builds the base and the head on two runners at once, so the release no longer waits for both cold builds in one job. v0.0.31's run lost that job to the 60-minute limit, and v0.0.31 was never published (#2468).

## [0.0.31] - 2026-11-28

Nedap Ons as a complete source, post-quantum signatures and the MyHealth@EU
bindings. The Nedap Ons template sends the customer code, so a connector or
global certificate serves it, and the book carries the guide someone with an
Ons tenant follows to run it. The bridge signs and verifies ML-DSA JWS and
DPoP proofs, caches ITI-83 pseudonyms, and records the PMIR feed it receives.
The `eehrxf` crate holds the MyHealth@EU Laboratory and Imaging bindings,
names every element a received document leaves out, and writes the laboratory
report against HL7 Europe 2.1.0. The workspace moves to `fhir-types` 0.6.0.

### Added

- The book's "Running the Nedap Ons template" guide takes the shipped
  `inbound-templates/nedap-ons.json` to a running source on a Nedap Ons
  customer environment: the environment certificate per customer, the
  connector secret, the gender value maps, the map and its logical models,
  the webhook URL and subscriptions, the checks to watch with each parked
  reason, and the redelivery and reconciliation calls after an outage (#2065).
- `fhir-types` 0.4.0 carries three more parameters of the terminology
  ecosystem overlay for R4, R4B, R5 and R6. `ConceptMap/$translate` gains the
  `match.normalized-concept` part (tx-ecosystem IG, `$translate`, The result,
  §207): the target concept as a `Coding` in its code system's normal form
  when the map states it in another form. `CodeSystem/$lookup` gains the
  `used-supplement` output (`0..*`, `canonical`; requirements, CodeSystem
  supplements), which reports a global language pack that contributed a
  display or a designation. R4 and R4B `$translate` gain the lowercase
  `targetcode` input (`0..1`, `code`; requirements, Reverse translation), the
  R4 spelling of the reverse direction beside `reverse`. The new public
  fields break a struct literal of these contracts, so a consumer that builds
  one adds the new fields (#2251).
- The book opens with a tutorial, "Your first mapping", whose files and requests a test runs against the server in CI, and a command-line reference generated from the `clap` definition, which a test holds to the code (#2294).
- The `eehrxf` `euvac` project declares every element of the template's
  medication action it carries into no `vaccination-myhealtheu-euvac`
  element, as `Project::left_out`, and a written vaccination history names
  each one a composition holds in its immunisation section's narrative, by
  its openEHR path and never by its value: `eehrxf::mapping::left_out`
  reads the paths from a run's warnings, and `Section::with_left_out` adds a
  paragraph for each. The history stays valid against MyHealth@EU
  Vaccination 10.0.0-preview `bundle-euvac-myhealtheu` (#2306).
- The bridge can cache the pseudonyms the identity source answers over ITI-83. The new `[identity_source.cache]` table turns it on. The cache serves only while the deployment's PMIR subscription to the identity source's feed is active, and drops what it held when the subscription stops being active. Each ITI-93 message received at `POST /pmir/feed` forgets, on every replica, the identifiers of the patients it updated, and every pseudonym when it carries a merge or a delete. The receiver admits only the access tokens of the clients `feed_clients` lists, so the cache needs `[auth]` and `[state]`. Under `[audit]`, the subscription's ITI-94 exchanges are recorded as the Subscriber's audit profiles fix them (#2388) (#2320).
- An ML-DSA private key in `dpop_key_file` (PKCS #8, RFC 9881 §6) signs the
  bridge's DPoP proofs with `ML-DSA-44`, `ML-DSA-65` or `ML-DSA-87`
  (RFC 9964), each proof carrying its `AKP` public key, through
  `ferrohealth-smart` 0.36. The DPoP row of the post-quantum inventory moves
  to safe (#2323).
- The bridge verifies and signs ML-DSA JWS (RFC 9964): the facade and the
  operator API take an access token signed with `ML-DSA-44`, `ML-DSA-65` or
  `ML-DSA-87` from an issuer whose `algorithms` list names it and whose key
  set publishes an `AKP` key, a `private_key_jwt` client signs its
  assertions with an ML-DSA key from its PEM file, and the operator console
  accepts an ID Token signed with any of the three. Three rows of the
  post-quantum inventory move to safe (#2323).
- The imaging report carries the exposure information of draft EEHRxF Annex
  VII Table 1 (initiative 17512, 2026-11-23), which the Xt-EHR models lack:
  `Document::with_exposure` writes `eehrxf::document::exposure::ExposureInformation`
  into the procedure section of `CompositionEuImaging`, the summary as its
  HL7 Europe Imaging `RadiationDose` extension and each structured dose as an
  `ObservationRadiationDoseEuImaging` part of the study, with its body site,
  dose quantity, modality and number of series. `eehrxf` moves to 0.47.0 (#2328).
- The `eehrxf` HDR and imaging projects list in `Project::left_out` every
  element of their entries in FerroBRIDGE's templates that no profile
  element carries, as the `euvac` project does: 52 elements of the
  problem or diagnosis, the procedure and the medication order, and 28 of
  the imaging examination result. Each list is held to a run over a
  composition generated from the template with one occurrence of every
  node. `Project::slice_of` names the form section whose entry holds a
  left-out element, and `eehrxf::mapping::left_out_in` reads a run's
  left-out elements for one section, so a written discharge report names
  each one in the narrative of the section its entry fills, by openEHR path
  and never by value (#2337).
- The imaging report's `Composition.type` carries LOINC `18748-4`
  "Diagnostic imaging study" beside the report's own code, so the document
  meets the `required` binding of the MyHealth@EU imaging guide to
  `eHDSIDocumentTypes` as well as the HL7 Europe Imaging one. `Kind::Report`
  takes the codes a form's type carries beside the report's (`beside`), and
  `eehrxf::document::imaging::MYHEALTHEU_IMAGING_TYPE` names this one (#2343).
- A received document's composition names each element of the received
  resources its mapping project accounts for and the run did not carry, by
  its FHIRPath and never by its value, in the `other_details` of
  `FEEDER_AUDIT.feeder_system_audit`, beside the original content that keeps
  it, so a later reader of the record is told what the composition lacks.
  `ReceivedComposition::not_carried` returns the same paths, and
  `ReceiveMappingError::DeclarationTaken` refuses a mapping that already
  wrote those details (#2347).
- `[audit.regulatory]` declares the regulatory metadata every access record
  carries (Xt-EHR D5.2 §7.2.7): the legal basis as `legal_basis.lawfulness`
  (GDPR Art 6(1)) and `legal_basis.condition` (Art 9(2)), and the
  `controllers` and `processors` by an identifier the deployment chooses.
  Left empty, a record names none. The server moves to `ihe-atna` and
  `ehds-logging` 0.30.0 and `ihe-iti` 0.27.0, which carry it (#2352).
- `eehrxf`: `Translator::with_designations` gives each coding a translation
  adds the terminology server's designation in a requested BCP 47 language,
  through `CodeSystem/$lookup`, as its `display` or in the R4 `translation`
  extension of its display; a refused lookup fails the translation (#2383).
- `eehrxf`: `MYHEALTH_EU_LABORATORY` holds the MyHealth@EU Laboratory 9.2.0
  required bindings a translation must meet, `Observation.code` and
  `ServiceRequest.code` to the LOINC members of `eHDSILabCodeWithExceptions`,
  so a laboratory result recorded in NPU gains its LOINC code through the
  terminology server; the guide's other bindings on written elements, and
  those of the Hospital Discharge Report and Vaccination guides, take the
  systems a source records and are left out with their reasons (#2393).
- A received discharge, imaging or medical test report's composition names
  the elements it does not carry in its composition-level `Comment`
  (`context/other_context`), where the record's reader sees them, as well as
  in its feeder audit: one comment opening with `COMMENT_LEAD` lists their
  FHIRPaths, never their values. FerroBRIDGE's discharge report template
  gains that `Comment`; the imaging and medical test report templates use the
  one their report result archetype carries. `Project::note` declares the
  comment, and compiling a shipped project against a template without it is
  refused with `MappingError::NoNote` or `MappingError::NoteNotText`.
  When a discharge report holding that comment is sent, the run leaves the
  comment unread and `Project::slice_of` places it in the hospital course
  section, whose narrative the document assembly writes.
  `eehrxf` moves to 0.50.0, since a shipped project no longer compiles
  against a template without the comment (#2398).
- `ferrobridge-term`: `Client::lookup_in` sends `CodeSystem/$lookup` with the
  `displayLanguage` input. The facade asks for a coding's designation in a
  requested language through it, so a server that returns designations only
  on request answers in that language (#2402).
- `eehrxf`: the MyHealth@EU Imaging 9.1.1 CI build is vendored under
  `docs/specs/ehdsi-imaging/`, outside the profile validator's package set
  because its dependency `hl7.fhir.eu.imaging` 1.0.0-alpha is published
  nowhere. The binding tests read its required bindings: the one on an
  element the component writes, `ImagingStudy.series.bodySite`
  (`eHDSIBodySiteWithExceptions`), takes SNOMED CT and needs no translation,
  and every MyHealth@EU value set the guide requires resolves (#2403).
- `fhir-types` 0.5.0 carries two more parameters of the terminology
  ecosystem overlay for R4, R4B, R5 and R6, both defined by the ecosystem
  IG's ICD-11 page (`icd-11.md`). `CodeSystem/$lookup` gains the
  `post-coordination-metadata` input (`0..1`, `boolean`; Properties): with it
  true, each `postcoordination` property lists every axis the code declares,
  valued or not. `CodeSystem/$validate-code` and `ValueSet/$validate-code`
  gain the `classificationCode` output (`0..1`, `code`): the short
  classification code of the normal form, when the code was given with
  entity ids. The new public fields break a struct literal of these
  contracts, so a consumer that builds one adds the new fields. The
  workspace builds on the published `fhir-types` 0.4.0 until `ihe-atna` and
  `ihe-iti` move to 0.5 (#2404).
- The HL7 v2 face holds the answer to each PID-3 assigning authority's identifier `NamingSystem` search across messages for `[hl7v2] authority_max_age`, 10 minutes by default, so a steady feed searches the terminology server once per authority in that period; a refused or unreachable search is never held. In `ferrobridge-hl7v2` 0.40.0, `map::map`, `map::single::segment` and `map::inverse::segment` take a `map::terminology::Terminology` (the client with the cache, bounded by a max age and a capacity) in place of the bare terminology client (#2411).
- Under `[audit]`, the bridge records each ITI-93 message its PMIR feed receiver takes, as the Patient Identity Consumer's feed audit profile fixes it (PMIR 1.6.0 §2:3.93.5.1), and refuses with `503` a message whose receipt it cannot record, so the identity source sends it again (#2423).
- `fhir-types` 0.6.0 declares a nested `subproperty` part inside `CodeSystem/$lookup` `property.subproperty` for R4, R4B, R5 and R6, with the same `code`, `value` and `description` parts as its parent. The terminology ecosystem IG's ICD-11 page (`icd-11.md`, Properties) carries a cluster member's own `postcoordination` subproperties there, one level down. The new public field breaks a struct literal of `CodeSystemLookupResponsePropertySubproperty`, so a consumer that builds one adds it. The workspace builds on the published `fhir-types` 0.5.0 until `ihe-atna` and `ihe-iti` take 0.6 (#2430).
- `fhir-types` 0.6.0: every operation parameter part struct carries an `extension` field, read from and written on the `Parameters.parameter` element that holds the parts, so a `$lookup` designation can carry the `structuredefinition-standards-status` extension the terminology ecosystem IG puts on an inactive designation. A struct literal of a part type now names the field (#2437).
- `eehrxf` 0.52.1: `Mapping::reading` lets a mapping also read compositions
  of a template that its project's template specialises
  (`Project::parents`). With it, the laboratory project sends laboratory
  reports that a CDR holds under the unmodified `KDS_Laborbericht`, as it
  sends reports of `ferrobridge_laborbericht.v1.0.0`. A received report is
  still written under the project's own template (#2442).
- `fhirconnect` 0.16.1: `resolve::compile::compile_for_parent` compiles a
  context against a template that the template the context names
  specialises. The program is bound to that parent template (#2442).
- `ferrobridge-hl7v2` 0.41.1 requires `fhirconnect` 0.16.1 (#2442).
- A webhook source's resolution call header value may name `{tenant}`,
  which the call replaces by the item's tenant. The Nedap Ons template sends
  the customer code in `X-Customer-Code` on both calls, so its tenants can
  present a connector or global certificate as well as an environment
  certificate (#2449).

### Changed

- The bridge and its crates move to `fhir-types` 0.4.0. `ferrobridge-term`
  0.24.0 reads the terminology ecosystem's `match.normalized-concept` of a
  `ConceptMap/$translate` answer into `Match::normalized_concept`: the target
  concept in its code system's normal form when the map states it in another
  form, with `concept` still the target as the map states it (tx-ecosystem IG,
  `$translate`, The result, §207). `Match` gains the public field, so a
  consumer that builds one by its fields adds it. The crates that expose
  `fhir-types` or `ferrohealth-smart` take their next minor: `fhirconnect`
  0.15.0, `ferrobridge-fhirpath` 0.5.0, `ferrobridge-validator` 0.25.0,
  `ferrobridge-hl7v2` 0.39.0 and `eehrxf` 0.48.0, and the server moves to
  `ferrohealth-smart` 0.36.0, `ferrohealth-session` 0.33.0, `ihe-atna` and
  `ehds-logging` 0.31.0 and `ihe-iti` 0.28.0 (#2251).
- The book is organised as tutorials, how-to guides, reference, explanation and compliance, with a landing page that sends integrators, mapping authors, operators and compliance readers to their first pages; the FHIR facade and OMOP ETL pages are split by task, and every published address stays (#2291).
- The book's operator pages describe the current release: an upgrade page (the configuration and mapping checks, the state store migrations at start and how to roll back), the stores the bridge keeps on the deployment page, and the IPS and MyHealth@EU Core patient summary compositions in the EHDS readiness matrix (#2293).
- The bridge now takes the `openehr-*` crates at 0.5.2, which no longer turn on `serde_json`'s `preserve_order` feature. The server, the console and the libraries are built with `serde_json`'s sorted map again, instead of an `IndexMap` with a randomly seeded hasher. `openehr-mapping-core` 0.9.3, `fhirconnect` 0.15.2 and `ferrobridge-hl7v2` 0.40.1 require it. Test builds still turn the feature on through the browser-journey driver (`thirtyfour`), which always enables it (#2308).
- The HL7 Europe Hospital Discharge Report form takes the record's authors,
  a `Practitioner`, `PractitionerRole` or `Organization`, and refuses the
  gateway `Device` as `Composition.author`, which MyHealth@EU HDR 9.2.0
  `composition-hdr-myhealtheu` does not admit, so the HL7 Europe report is
  also the MyHealth@EU one where the two profiles agree. `eehrxf` moves to
  0.48.0 (#2360).
- The imaging and laboratory report sections whose HL7 Europe code the
  MyHealth@EU `eHDSISection` value set lacks carry the `eHDSISection`
  concept that applies beside it, as FHIR R4 terminologies §4.1.5.3 requires
  at an `extensible` binding: LOINC `30954-2` for the imaging study and every
  laboratory study-type section, and LOINC `29554-3` for the imaging
  procedure section. `Slot` gains the `ehdsi` field and `Slot::with_ehdsi`;
  `eehrxf` moves to 0.49.0 (#2361).
- `eehrxf`: `Terminology::designation` answers the designation of a code in
  any requested language and replaces `Terminology::english`, which is
  removed (#2383).
- `eehrxf` writes and validates the laboratory report against HL7 Europe
  Laboratory Report 2.1.0 in place of 2.0.0, whose `DiagnosticReport-eu-lab`
  named a subject profile no package of its closure defines; the HL7 FHIR
  Validator lane no longer admits that defect (#2384).
- The bridge and its crates move to `fhir-types` 0.5.0, built from the workspace again. The crates that expose `fhir-types` or `ferrohealth-smart` take their next minor: `fhirconnect` 0.16.0, `ferrobridge-fhirpath` 0.6.0, `ferrobridge-validator` 0.26.0, `ferrobridge-term` 0.25.0, `ferrobridge-hl7v2` 0.41.0 and `eehrxf` 0.52.0, and the server moves to `ihe-atna` and `ehds-logging` 0.32.0 and `ihe-iti` 0.30.0 (#2404).
- `eehrxf`: `Translator::unmapped` answers each concept no translation covered
  as an `Untranslated`, with its element location and its original codings,
  in place of the bare codings, so a consumer finds the concept again
  without walking the resource itself (#2409).
- The bridge moves to `ferrohealth-server` 0.14, `ferrohealth-config` 0.5, `ferrohealth-telemetry` 0.6, `ferrohealth-usage-report` 0.6, `ferrohealth-smart` 0.38 and `ferrohealth-session` 0.35, which verify every outbound TLS connection by its root. A chain to a root of `trust_roots_file` is verified by webpki on every operating system, ML-DSA certificates included, and a connection opens only once a revocation check cleared it: the check runs at the start and every 4 minutes, and it fails closed when no CRL or OCSP source answers. A chain to a root of the new `trust_roots_without_revocation_file` is trusted with no revocation check, for a private PKI that publishes no revocation service, and the start names those roots. Any other chain goes to the platform's verifier. A table that names a test or private CA in `trust_roots_file` with no CRL or OCSP responder now refuses the connection; name it in `trust_roots_without_revocation_file` (#2419).
- The operator console moves to `ferrohealth-session` 0.36, whose `[oidc]` table takes an `algorithms` list of the signature algorithms an ID Token may be signed with, ML-DSA among them (RFC 9964) (#2419).
- FerroBRIDGE's discharge report template is now
  `openEHR-EHR-COMPOSITION.ferrobridge_discharge_report.v1.1.0`. The
  `Comment` element added for #2398 is a new optional node, a minor step of
  the template's version, so the template could not keep v1.0.0. The HDR
  project's context names v1.1.0. A system that vendors the template takes
  `tools/ferrobridge-testkit/fixtures/adl2/ferrobridge_discharge_report.adlt`
  from a FerroBRIDGE commit that holds v1.1.0, as it took v1.0.0, and moves
  to `eehrxf` 0.51 (#2431).
- `eehrxf` 0.52.0: the laboratory project maps over
  `ferrobridge_laborbericht.v1.0.0`, the published `KDS_Laborbericht`
  template with the Comment (`at0007`) of `COMPOSITION.report-result.v1`
  revision 1.1.0 added to the composition's `other_context`. A received
  laboratory report's composition now names the elements it does not carry in
  that Comment, where a clinician reading the record sees them, as well as in
  its feeder audit. The template ships as
  `mappings/laboratory/ferrobridge_laborbericht.opt`. A CDR that stores
  received laboratory reports needs it uploaded (#2438).
- `scripts/terminology/pack-values.sh <package> <out>` packs any value
  package under `terminology/` into a FHIR package, with its CodeSystems,
  ValueSets and ConceptMaps, and replaces `pack-hl7v2-values.sh`. Pack the
  HL7 v2 value maps with `pack-values.sh hl7v2-values` and the Nedap Ons
  gender maps with `pack-values.sh nedap-ons-values` (#2448).
- The bridge and its crates move to `fhir-types` 0.6.0, built from the workspace again. The crates that expose `fhir-types` take their next minor: `fhirconnect` 0.17.0, `ferrobridge-fhirpath` 0.7.0, `ferrobridge-validator` 0.27.0, `ferrobridge-term` 0.26.0, `ferrobridge-hl7v2` 0.42.0 and `eehrxf` 0.53.0, and the server moves to `ihe-atna` and `ehds-logging` 0.33.0 and `ihe-iti` 0.31.0 (#2441).

### Removed

- The book no longer repeats the Nedap Ons source template on two pages or the state store's identity map on the container page, and drops the `ferrobridge-viewer` rename notes, the migration from FerroEHR 5.5's own AMQP publisher and the release history inside pages; the changelog holds history (#2292).
- The operator console moves to `ferrohealth-session` 0.32, which removes the
  sealed session store: `[session] store = "sealed"` and the `key` and
  `key_file` keys are now unknown and refused when the configuration loads.
  Sessions stay in the console's memory, so run one console instance, or
  route each session to one replica at the ingress (sticky sessions) (#2352).

### Fixed

- A `fhirconnect` run out of openEHR declares an element of more than one
  data value type as `Loss::Unread` when no mapping reads it, as it does any
  other element. Such an element, the medication action's order identifier
  among them, was dropped with no declaration (#2306).
- The facade no longer pays a state-store round trip for every identity lookup since the identity map moved into PostgreSQL. One written entry records its internal id, binding, identifiers and consumed source in one statement. Rows that are never changed (a person's EHR, an EHR's person, an internal id and its binding) are read through a bounded in-memory copy that serves only while the replica's `LISTEN` session is connected. The new `[state] identity_copy_entries` key (default `10000`, `0` keeps none) sets the copy's size (#2319).
- The `eehrxf` HDR project maps a procedure only at the commenced,
  completed and aborted careflow steps, through a FHIRconnect preprocessor
  gate, and receives a `Procedure` only with the matching status. A
  discharge report that holds a planned procedure, or one at any other
  step, now maps with that procedure declared skipped and its elements
  declared left out. Before, the run failed whole on the `Procedure` it
  wrote with no `status` (#2349).
- `eehrxf`: each MyHealth@EU binding names every system its value set draws
  on (`Binding::systems`) apart from the systems a translation is asked for
  (`Binding::targets`). A bound concept that already carries a code in a
  member system is asked of `ValueSet/$validate-code` whether it is in the
  value set. A SNOMED CT non-drug allergen, or an Orphacode rare disease the
  value set holds, is no longer asked for an ATC or ICD-10 code nor reported
  unbound; a SNOMED CT drug allergen still gains its ATC coding (#2401).
- `eehrxf` writes each coding of a mapped resource whose system is an openEHR
  terminology id (`SNOMED-CT`, `LOINC`, `ICD10`) with the FHIR system URI that
  id names, in every form the shipped mappings write. A diagnosis recorded in
  SNOMED CT no longer leaves with `system` `SNOMED-CT` (#2408).
- A sent imaging or medical test report whose composition holds the
  report-result `Comment` (at0007) declared nothing about it, because no
  mapping reads the composition's context and the comment reached no FHIR
  element. That comment is where a received report names the elements it
  lost. Now the run declares the comment left unread, in its warnings and in
  the Bundle's `OperationOutcome`, whenever a project declares a comment
  (`Project::note`) and no mapping carries it (#2415).
- A replica that loses the PMIR subscription's lease after creating a subscription and before recording it now deletes that subscription at the identity source, so the identity source does not keep feeding a subscription no replica can find (#2424).
- `GET /operator/mappings/{path}` serves each file under the media type of
  its root and extension. A FHIR Mapping Language map is
  `text/fhir-mapping; charset=utf-8` (FHIR R5 mapping-language.html), a
  logical model is `application/json`, and a FHIRconnect or OMOCL file stays
  `application/yaml`; before this, every file was served as
  `application/yaml`. The operator console asks for and sends the same type
  for each file (#2462).

## [0.0.30] - 2026-11-27

High availability, inbound patient events and the draft EEHRxF implementing
act. The bridge keeps its state in a PostgreSQL state store every replica
shares (`[state]`): the identity map, SMART Health Links, the change feed,
the audit outbox, the outbound delivery record and the console's mapping
revisions, with runtime settings registers and inbound sources changed
without a restart. The inbound intake behind `[inbound]` takes webhooks,
FHIR Subscriptions and HL7 v2 ADT patient triggers, with redelivery,
reconciliation and a Nedap Ons source template. The facade serves the draft
EEHRxF Annex X data groups and the IHE MHD Document Responder, keys every EHR
by the patient's ITI-83 pseudonym, checks each token's eIDAS level of
assurance and names a required `[facade.custodian]`, and `eehrxf` writes the
Annex III metadata, the Annex VII imaging manifest and the MyHealth@EU forms.
Every TLS 1.3 session offers X25519MLKEM768 first. The crates move to
`openehr-mapping-core` 0.9.2, `fhirconnect` 0.14.1, `ferrobridge-term`
0.23.0, `ferrobridge-fhirpath` 0.4.1, `ferrobridge-validator` 0.24.1,
`ferrobridge-hl7v2` 0.38.1 and `eehrxf` 0.46.2, with `fhir-types` 0.3.0.
Each breaking change below names what an operator or a crate user changes.

### Added

- The inbound workers start on every replica that runs both `[inbound]` and the FHIR facade, and apply each stored item through one handler. An upsert reads the source's patient, keeps only its identifiers, names, birth date, gender and deceased status with the tenant's local identifier, feeds it to the identity source as an ITI-104 Add or Revise Patient (`PUT Patient?identifier=<tenant system>|<local id>`), asks ITI-83 for its pseudonym and ensures exactly one EHR for it. A patient the source states merged into another (a `replaced-by` link) is forwarded as an ITI-104 Resolve Duplicate Patient. A remove sends `Patient.active = false` and never deletes an EHR. A refused feed (`400`, `403`, `422`) parks the item; a `5xx`, `429`, `423` or no answer runs it again. A source that declares no resolution parks its items as `resolution-undeclared`. Under `[audit]`, each feed is recorded as the system's PHI import and each EHR the handler creates as a create on the CDR, beside the BALP ITI-104 Source and ITI-83 Consumer records, all in the audit outbox before the step they record (#2048).
- `fhir-subscription` inbound sources receive FHIR R4 Subscription
  notifications of the Subscriptions R5 Backport IG STU 1.1.0 on
  `POST /inbound/{source}`, verified by the `Subscription.channel.header`
  value, the client certificate's names under `mtls`, or both. A handshake
  records the subscription, each `id-only` or `full-resource` event becomes
  one work item for its patient, and a gap a heartbeat or an `empty` event
  reveals is recovered through `$events` by the replica that leads the
  source's recovery. The document gains `mtls`, `subscriptions` and `base` (#2049).
- FHIR Mapping Language maps are console files of the mapping revision under
  the `structuremap` root, one `.map` file per map. A save or an apply
  parses every map and refuses one outside the grammar or a URL two maps
  carry, and every replica swaps the maps in when the running revision
  changes. The operator console lists them as FHIR Mapping Language files (#2051).
- The bridge keeps its own state in a PostgreSQL state store that every replica shares, configured by the new `[state]` section (`url` or `url_file`, `tls_ca` or `tls_ca_file` under the `sslmode` rules of `[cdm]`, `max_connections`, default 10, and `acquire_timeout`, default `5s`) and kept apart from the OMOP CDM database. `serve` opens the store at start, refuses a server older than PostgreSQL 19, and applies the migrations the binary carries under an advisory lock, so replicas that start together migrate once; readiness gains a `state` indicator. `[state.seal]` lists the keys stored bodies are sealed under (`[[state.seal.keys]]` with `id` and `key` or `key_file`, the first one sealing). The store gives a single-consumer lane one leader across replicas through a lease with a fencing generation that refuses a former leader's cursor write, and carries in-memory copies on one `LISTEN` session per replica. Upgrade note: nothing moves yet, and the `redb` files stay in use; each later area that moves onto the store names the keys it removes (#2053).
- Runtime settings registers in the state store (`0002_baseline_settings.sql`): `GET`, `PUT` and `GET …/history` under `/operator/registers/{register}`. A write appends a version naming, in `If-Match`, the version it replaces, and a stale writer answers `412` (RFC 9110 §13.1.1). The write notifies every replica, which drops its copy, and a replica whose listener is down reads the register on every request. A register with no version holds its default. The first register is `audit-categories`, the Annex II 3.2(c) category map; the problem types `bad-register` and `registers-unavailable` are new (#2059).
- Inbound sources are versioned rows of the state store, so an operator adds, changes, disables or deletes the source of patient events (a `webhook`, a `fhir-subscription` or an `mllp` sender) without a restart and without a new port. The operator API serves `GET` and `POST /operator/sources`, `GET`, `PUT` and `DELETE /operator/sources/{id}` with the version as the `ETag` (a stale `If-Match` answers `412`, a missing one `428`) and `GET /operator/sources/{id}/versions`, every version kept with its committer, deletions included. One write validates the kind's document, derives the source's tenants and MLLP routes, and notifies every replica, whose `LISTEN` session reloads the source into its snapshot; a replica whose session is down reads the row on every lookup. A document names its secrets (`{"secret": "<name>"}`), which resolve through the new `[secrets]` directory (`dir`, `poll_seconds`, read again without a restart); a write naming a missing secret answers `422` and a secret missing at runtime fails the source closed with `503`. The operator console gains the Sources pages: the list, one source with its versions, and the edit form. New problem types: `invalid-source`, `source-conflict` and `sources-unavailable` (#2060).
- The inbound intake behind `[inbound]`: `POST /inbound/{source}` verifies
  each webhook request over its raw body (`hmac`, Standard Webhooks `v1`,
  `v1a` and `v2a`, `static-header` or `mtls`), reads the event through the
  source's JSON Pointer event map, and stores it with one work item per
  entity in the state store (`0009_baseline_inbound.sql`) before it answers.
  A repeat changes nothing, a wrong signature answers `401` and stores
  nothing, and above the source's `max_pending` or with the store down the
  intake answers `503`. Workers on every replica claim the work with
  `SKIP LOCKED` under a lease and rerun an item an event reached during the
  work. Each source and tenant has one slot pool across replicas, and failed
  work retries with backoff, then parks. `GET /operator/sources/{id}/parked`,
  `POST …/settle` and `POST …/replay` list, settle and replay it. A webhook
  source's document now names `verify` by `kind`, its `keys`, its `events`
  map and its `limits` (#2062).
- With `[inbound]` on, the HL7 v2 face stores the patient of each ADT patient trigger in the inbound intake before it answers: A01, A04, A05 and A08 (IHE ITI-8) and A28 and A31 (IHE ITI-30) as an upsert of the minimised `Patient`, and A40 and A47 as the source's merge statement (MRG-1 replaced by PID-3), which the inbound handler forwards to the identity source as a Resolve Duplicate. The event is keyed by MSH-10 and stamped by EVN-2, or MSH-7 without it; a repeat changes nothing and an older stamp is kept as superseded. The record travels sealed under `[state.seal]` and is cleared once applied, once its parked item is discarded, or after the new `[inbound] parked_body_retention` (default `7d`). `AA` follows the store's commit; a store failure answers `AE` (#2063).
- Redelivery and reconciliation per inbound source: a webhook source's
  `recovery` declares a `redeliver` call, made when a replica first leads
  the source and after a run of `503` answers, and since-cursor `reconcile`
  polls per tenant that mark every returned entity due again. One replica
  runs a source's recovery under its lane lease, and a cursor moves only
  under the lease generation that read it. `[inbound] recovery_tick` sets
  how often each replica looks for due recovery, and
  `POST /operator/sources/{id}/reconcile` and `…/redeliver` run the steps on
  demand (#2064).
- The Nedap Ons source template, `inbound-templates/nedap-ons.json`: the Ons API webhook verifier, event map, resolution, redelivery and the client xstream reconciliation polls as data, with its map and its logical models (generated from the Ons API OpenAPI document) under `inbound-templates/nedap-ons/` and the gender ConceptMap as the FHIR package `terminology/nedap-ons-values/`. `scripts/vendor/nedap-ons.sh` fetches the Ons API documents into the local cache (#2065).
- `eehrxf::draft` crosswalks every element of Annexes III to X of the draft
  EEHRxF implementing act (initiative 17512, 2026-11-23) to the Xt-EHR
  logical models 1.0.0, with the cardinality on both sides and a verdict
  per row: same, renamed, cardinality differs, missing in Xt-EHR or missing
  in the draft. `AnnexCrosswalk::check_xtehr` and `check_annexes` hold the
  rows to the package and to the annex text, so a change on either side
  fails the crate's tests. `Cardinality::new` builds a cardinality (#2079).
- `eehrxf::document::metadata` writes the draft EEHRxF Annex III metadata
  (initiative 17512, 2026-11-23): `Document::with_metadata` puts the Table 1
  document metadata on the `Composition` (version, status, language,
  document category, attestation, legal authentication, period, event
  category, source), and `DocumentMetadata::describe` writes the
  `DocumentReference` describing the document in the shape MyHealth@EU
  DocumentReference-minimal requires. `DocumentMetadata::from_composition`
  reads the version, language and period from an openEHR composition. With
  metadata set, every data group takes the document's date and language
  where it carries none, and a data group with no subject, a document with
  no author or a second value where FHIR R4 holds one is refused with a
  typed error (#2080).
- `eehrxf::document::representation` writes the PDF and narrative-only
  representations of draft EEHRxF Art 3(1)(a) and (b) (initiative 17512,
  2026-11-23): `PdfA` accepts a PDF/A-1a or PDF/A-1b document by its XMP
  identification schema and refuses any other,
  `DocumentMetadata::describe_pdf` embeds its bytes unchanged in a
  `DocumentReference` with their size and SHA-1, and
  `Document::narrative_only` refuses a section with a structured entry.
  `Declarations` is the configuration of the representations a system
  declares per category, held to Annex II. `Header` carries the document
  elements a `DocumentReference` describes (#2081).
- The EEHRxF draft corpora measure the narrative-only and the PDF
  representations of draft Art 3(1)(b) and (a): a narrative-only discharge
  report is one case per Annex IX data group, held when the
  `Composition.section` slice a per-annex table names for the group carries
  its narrative, and a laboratory report kept as PDF is one case for the
  embedded PDF and one per Annex III Table 1 element on its
  `DocumentReference`. Discharge 135/135, medical test report 137/137
  (#2084).
- The European interoperability component maps non-laboratory medical test reports from openEHR to the `EHDSMedicalTestReport` of draft EEHRxF Annex VIII (initiative 17512, 2026-11-23). A new shipped `test-report` FHIRconnect project, over FerroBRIDGE's template of the CKM `OBSERVATION.spirometry_result.v2` and `OBSERVATION.ecg_result.v1`, writes a spirometry or electrocardiogram result as an R4 `DiagnosticReport` (LOINC 18759-1 or 11524-6) in a document that carries the Annex III metadata (`eehrxf::mappings::TEST_REPORT`, `eehrxf::document::test_report`). No HL7 Europe guide profiles such a report, so the document claims the R4 base definitions, and `eehrxf::crosswalk::test_report` records each Annex VIII element against the R4 element that carries it, or none (#2085).
- The European interoperability component writes the imaging study manifest of draft EEHRxF Annex VII (initiative 17512, 2026-11-23) as an HL7 Europe Imaging Manifest 1.0.0-ballot `EuMadoBundle`: the `EuMadoImagingStudy` with its series, instances and WADO-RS `EuMadoWadoEndpoint`, the patient and the creator organization and device. The study comes from the imaging report mapping. The series, instances and services come from the caller, read from the image archive, and a manifest without them is refused (`eehrxf::document::manifest`). `hl7.fhir.eu.imaging-manifest` 1.0.0-ballot, `ihe.rad.mado` 1.0.0 and `ihe.formatcode.fhir` 1.5.0 join the profile package set (#2086).
- The facade serves the draft EEHRxF Annex X data groups EHDSDeviceUse and EHDSDevice as a `deviceUseStatement-eu-eps` with the `device-eu-eps` it names (`_include=DeviceUseStatement:device`), EHDSSpecimen as the `Specimen-eu-lab` of each laboratory result, and EHDSDosage as the `dosage` of a served `MedicationStatement`, each searched by the FHIR R4 base `patient` parameter: Annex X groups served, 12 of 33 (#2087).
- `[facade.endpoint]` serves `Endpoint`, the draft EEHRxF Annex X group EHDSEndpoint, read-only from the configuration: the FHIR base as `Endpoint/fhir` and, under `dicomweb_wado_rs`, the DICOMweb WADO-RS service as `Endpoint/dicom-wado-rs`, with search by `_id`, `connection-type` and `status` (#2087).
- The facade serves the remaining draft EEHRxF Annex X entry groups through `eehrxf`'s Annex X project, over published CKM archetypes the EHDS record template now holds: EHDSAlert as `flag-patient-eu-core` from `EVALUATION.precaution.v1` (the CKM publishes no alert archetype), EHDSAdvanceDirective as `consent-eu-eps` from `EVALUATION.advance_care_directive.v2` with its document as the EHDSAttachment, EHDSBodyStructure as `bodyStructure-eu-core` from `CLUSTER.anatomical_location.v1`, EHDSCarePlan as `carePlan-eu-hdr`, EHDSCurrentPregnancyStatus and EHDSPregnancyHistory as the IPS pregnancy status and outcome profiles, EHDSTravelHistory as `observation-travel-eu-eps`, EHDSEncounter as `encounter-eu-hdr` from the encounter composition, and EHDSMedicationAdministration as `medicationAdministration-eu-hdr` with its EHDSAdministeredDosage over a template of its own. A `Consent` search without `scope` answers the access directives and the mapped advance directives as one searchset, paged across both, a `scope` of `patient-privacy` or `adr` reaches the one it names, the access directives' search takes `scope` in R4, and a `Consent` read reaches the lane its id belongs to. Two contexts of one resource type may share a template when each starts at an archetype of its own (#2087).
- The facade serves each analyte of a laboratory report as an `Observation-resultslab-eu-lab`, the draft EEHRxF Annex X data group EHDSLaboratoryObservation, and the report as a `DiagnosticReport-eu-lab` with the v2-0074 category `LAB`, through `eehrxf`'s Annex X project over `KDS_Laborbericht`: the observations answer the IHE QEDm 3.0.0 Simple Observations searches with the category `laboratory`, and the report the Diagnostic Reports searches by category and date with `_include=DiagnosticReport:result` (#2087).
- The facade serves draft EEHRxF Annex X EHDSLocation as a read-only `location-eu-core` Location from each encounter composition's `EVENT_CONTEXT`, its `location` as the name and its health care facility as the managing organization. FHIRconnect now reads and writes `EVENT_CONTEXT.location` (the Simplified Formats `_location` family), a search declaration may name it as a `string`, and a context whose mappings all run openEHR to FHIR answers a write with `405` and declares no write in the `CapabilityStatement` (#2087).
- The facade serves the draft EEHRxF Annex X party groups through `eehrxf`'s Annex X project: EHDSPatient as `patient-eu-core` over the reference CDR's patient `PERSON`, with its identifiers' types, its names (EHDSHumanName) and its postal addresses (EHDSAddress), EHDSHealthProfessional as `practitioner-eu-core` and EHDSOrganisation as `organization-eu-core`. A party resource now claims the profile its context names in `meta.profile`, as an entry's resource does (#2087).
- The facade serves seven data groups of draft EEHRxF Annex X as individual resources (draft act Art 7(2)) through `eehrxf`'s new Annex X project, `eehrxf::mappings::ANNEX_X`: allergies and intolerances, conditions, procedures, immunisations, medication use with the medication it references, and simple observations, each with its HL7 Europe Base and Core 2.0.1 profile (FHIR R4 `bodyweight` for a body weight) and the IHE QEDm 3.0.0 PCC-44 searches of its option declared beside its context. `Project::searches` names the search declarations a project ships, and `conformance/eehrxf-annex-x` counts the groups served out of 33 (#2087).
- The facade serves the last draft EEHRxF Annex X group, EHDSRelatedPerson, as a FHIR R4 `RelatedPerson` through `eehrxf`'s Annex X project, over FerroBRIDGE's related person `PERSON` definition: its identifiers, name and birth date, the patient as the target of its `PARTY_RELATIONSHIP` and the kind of relationship coded in that relationship's details. Annex X groups served: 33 of 33. A party context maps `PARTY_RELATIONSHIP.target` as `$archetype/relationships[idN]/target`, and the party build writes each relationship's `source` as the party itself (RM Demographic IM, `PARTY` invariant `Relationships_validity`): `WebTemplateIndex::source_relationships` writes it once the uid is known. A create of a party with relationships commits the party, then a second version with the relationships sourced at the uid the CDR assigned; when that second write fails, the facade deletes the party again and answers the CDR's refusal, and when the deletion fails too it answers a `500` naming the party's version and both refusals. An update sources them before its one write. `fhirconnect`'s `engine::rm::PARTY_ROOTS` is `PARTY_REFS` (#2087).
- The facade serves the draft EEHRxF Annex X group EHDSServiceRequest as a `ServiceRequest-eu-lab` over the published `KDS_Laborauftrag`, with its requester `Organization` and specimen, searched by the FHIR R4 base `patient` parameter (#2087).
- A search declaration's `node` takes `contains`, a node inside the archetype (its RM class and at-code) bound as `CONTAINS <class> n[<at-code>]` below the root, so a parameter under a repeating node matches when any instance does. The Annex X laboratory `DiagnosticReport` answers IHE QEDm 3.0.0 `patient+category+code` this way, matching the test name under any event of `KDS_Laborbericht` (#2087).
- The facade's search declarations take a `fixed` token, the one coding a mapping writes as a constant, which a search compares with no query to the CDR, and an `include` list of standard reference parameters a search may name in `_include`: the facade adds each resource the match's own mapping creates and references through that parameter, once, with `search.mode` `include`, and the `CapabilityStatement` names each as `searchInclude`. These carry the category and `_include` searches of IHE QEDm 3.0.0 (PCC-44 2:3.44.4.1.2.1) (#2087).
- The facade is the IHE MHD 4.2.3 Document Responder behind `[facade.mhd]`, which needs `[facade.identifier_search]`: Find Document References [ITI-67] answers one `DocumentReference` per document a Composition context assembles, the draft EEHRxF Annex III description of `Composition/[id]/$document` under the Composition's id; Find Document Lists [ITI-66] answers one SubmissionSet `List` per CONTRIBUTION that committed a document; Retrieve Document [ITI-68] reads the `$document` URL. Every parameter the Responder SHALL process is matched against the element the description fills, an unsupported parameter is ignored and named in the searchset unless `Prefer: handling=strict` asks for a `400`, both searches take `GET` and `POST`, and every answer is FHIR JSON or, when asked, FHIR XML. The `CapabilityStatement` instantiates `IHE.MHD.DocumentResponder`, and `Endpoint/mhd` names the Responder with the payload type `urn:ihe:iti:xds:2017:mimeTypeSufficient` in both FHIR formats (#2089).
- Breaking: `fhir-types` 0.2.0 generates the `Provenance` model and its schema behind the `terminology` feature in every FHIR version, so a terminology server reads and serves the provenance of a ConceptMap without the full resource set; each version's `resource::Resource` gains its `Provenance` variant under `terminology`, which breaks an exhaustive match. The same release generates the `r6` module from `hl7.fhir.r6.core` 6.0.0-snapshot1 in place of 6.0.0-ballot5 (#2072): the package drops `Contract`, `EnrollmentRequest`, `EnrollmentResponse`, `InsurancePlan`, `InsuranceProduct`, `Invoice` and `StructureMap` and the `MonetaryComponent` data type, and their `fhir_types::r6` modules go with them; a consumer that names one of them under `r6` moves to R5 or drops the use. The R6 examples corpus follows the snapshot's examples package and passes all 2321 resources, and `ferrobridge-term` reads and writes R6 as before. The crates built on `fhir-types` move a minor with it: `eehrxf` 0.28.0, `ferrobridge-fhirpath` 0.3.0, `ferrobridge-hl7v2` 0.28.0, `ferrobridge-term` 0.19.0, `ferrobridge-validator` 0.20.0 and `fhirconnect` 0.8.0 (#2095).
- The HL7 v2 face evaluates the guide's `IF CX.4 IN` identifier registry condition. A CX.4 with no namespace id and an `ISO` or `UUID` universal id writes `urn:oid:` or `urn:uuid:` as the identifier system with no lookup. Any other assigning authority is searched as an identifier `NamingSystem` on the terminology server (`GET NamingSystem?kind=identifier&value=<authority>`), and the one registration's `uri` becomes the system. A PID-3 authority no `NamingSystem` registers, or more than one does, is answered `AE` at PID-3 naming it, and a refused search `AR`. `ferrobridge-term` gains `Client::identifier_systems` behind its new `naming-system` feature (#2102).
- `eehrxf` adds the codings the MyHealth@EU Core 1.0.1 bindings take. A
  translator given `MYHEALTH_EU_CORE` (`Translator::with_bindings`) asks the
  terminology server's `ConceptMap/$translate` for the ICD-10 coding of
  `Condition.code` and the ATC coding of `AllergyIntolerance.code`, and adds
  it beside the source's SNOMED CT coding with its mapping provenance (draft
  EEHRxF Art 6(2)). `Translator::unbound` reports each bound concept no
  translation reaches; no code is invented for it (#2107).
- `Patient/$summary` takes the MyHealth@EU Core 1.0.1
  `composition-myhealtheu-core` as its `profile` input (HL7 IPS 2.0.1
  `OperationDefinition/summary`). The answer is the HL7 Europe Patient
  Summary document with the ICD-10 coding of each problem and the ATC coding
  of each allergen the terminology server maps, beside the recorded code
  (#2107).
- A laboratory or medical test report document with Annex III metadata
  carries the draft EEHRxF `documentCategory` on its `Composition.category`
  and on its `DiagnosticReport.category`, which `Composition-eu-lab` and
  `DiagnosticReport-eu-lab` 2.0.0 slice open and `Bundle-eu-lab`
  `dr-comp-category` holds equal. An imaging report keeps it on the
  `DocumentReference` alone, since its form fixes the category (#2115).
- The imaging report mapping writes the composition's composer, the
  reporting clinician, as `ImagingStudy.interpreter`, and the imaging study
  manifest carries it, the `header.author[x]` of draft EEHRxF Annex VII
  `EHDSImagingStudy`; the draft imaging corpus holds 90/91 (#2115).
- FHIRconnect mappings read the identities of a record out of openEHR:
  `LOCATABLE.uid` (and `$composition/uid`) as an `Identifier` naming the
  object across its versions, and an `ACTION`'s
  `instruction_details/instruction_id` as a `Reference` that names the
  prescription by that identifier. The MPD project writes the composition
  uid as `MedicationRequest.groupIdentifier`, the `INSTRUCTION` uid as
  `MedicationRequest.identifier`, the `ACTION` uid as
  `MedicationDispense.identifier`, and the order the `ACTION` carries out as
  `MedicationDispense.authorizingPrescription`, so the draft EEHRxF
  ePrescription and eDispensation corpora hold 25/25 and 15/15 (#2115).
- The StructureMap engine runs the `translate` transform through the
  terminology server's `ConceptMap/$translate` and writes the `code`,
  `system`, `display`, `Coding` or `CodeableConcept` the map asks for. A
  refused call, no translation or matches naming two concepts stop the map
  with a typed error (#2118).
- A FHIRconnect model mapping reads and writes the coded `name` of a structural `LOCATABLE` such as an `ADDRESS`, through a `manual` on `name` or a tail below it: FLAT names no node's name, so `openehr-mapping-core` 0.6.0 writes it into the built composition or party. The draft EEHRxF Annex X patient now maps each electronic address to `telecom`, its system the address's coded name as R4 cpt-2 requires, and EHDSTelecom is served (#2126).
- The facade checks the eIDAS level of assurance of every access token. Each `[auth.issuer.<name>.assurance]` table maps the issuer's `acr` values to `low`, `substantial` or `high`, and the new `[assurance]` section names the level the FHIR routes (`fhir`) and the SMART Health Link routes (`shl`) require. A token below the level, a token with no mapped `acr` and a Basic credential answer `401` with an `OperationOutcome` and the RFC 9470 §3 challenge `Bearer error="insufficient_user_authentication"`, naming the accepted values in `acr_values`. An issuer's own `minimum` now holds on every guarded route. The facade's access record carries the level of each admitted caller. A minimum no issuer reaches, or one set while `[auth]` is off, refuses the start (#2137).
- The `$translate` contracts of `fhir-types` 0.3.0 (R4, R4B, R5 and R6) carry the terminology ecosystem IG 1.11.0 `error` output, one `string` per returned target code that is not valid in its code system, and the `note` part of a match whose target code system the server does not know. `ferrobridge-term` 0.22.0 reads both into `TranslateOutcome::errors` and `Match::note` (#2166).
- `eehrxf` 0.36.0 writes the MyHealth@EU vaccination history
  (`myhealth.eu.fhir.euvac` 10.0.0-preview, a preview) behind the new
  `vaccination` feature: the shipped `euvac` FHIRconnect project maps the
  immunisations of the patient summary template to
  `vaccination-myhealtheu-euvac`, and `VACCINATION_HISTORY_FORM` writes the
  `bundle-euvac-myhealtheu` document. HL7's FHIR Validator checks it against
  the pinned guide, and its README badge counts the result (#2168).
- `eehrxf` 0.35: `DocumentMetadata::describe_at` writes the
  `DocumentReference` that describes a document from its `Header`, this
  metadata and an attachment the caller names, with no written `Bundle`, so a
  document list describes each document before it writes it, in the
  MyHealth@EU DocumentReference-minimal shape `describe` writes (#2187).
- `fhirconnect` exports `tree::json_kind`, which names a JSON value's kind
  without its content, and `operations::contract::parameters::body_object`
  and `parameters_from_object`, the two steps `parameters_from_json` reads a
  request body in (#2222).
- A webhook source declares under `resolve` the `GET` calls below each tenant's `base` that read the entity a notification names, and the FHIR Mapping Language map that renders their answers as the R4 `Patient` the inbound handler feeds; a `404` on the first call applies as a remove, and the logical models the map reads are JSON files of the `structuremap` root, generated from an OpenAPI schema with `ferrobridge mapping logical-model` (#2225).
- `fhir-types` 0.3.0 puts `NamingSystem` in the `terminology` root set, as a resource of the FHIR terminology module, so `naming_system` and `Resource::NamingSystem` of every version build under the `terminology` feature without `resources`. The new `Resource` variant breaks an exhaustive match (#2228).
- `eehrxf` writes the discharge report in the MyHealth@EU Hospital Discharge
  Report 9.2.0 form (`MYHEALTHEU_DISCHARGE_REPORT_FORM`), which a national
  contact point sends: its language is held to eHDSILanguage, and its author
  is the one the record names, never the gateway's `Device`
  (`Authorship::Record`). `recorded_author` writes the composition's
  identified composer as a `Practitioner`, or else its health care facility
  as an `Organization`, and refuses a composition that names neither.
  `MYHEALTHEU_PATIENT` moves from `document::vaccination` to `document` (#2233).
- The HL7 FHIR Validator lane holds the discharge report `eehrxf` writes in
  the MyHealth@EU form to MyHealth@EU Hospital Discharge Report 9.2.0, which
  finds it valid. The MyHealth@EU HDR badge reads 1 of 4 discharge
  documents valid; the other three are the HL7 Europe form, whose `Device`
  author MyHealth@EU does not allow (#2240).
- `[state]` and `[cdm]` take `statement_timeout`, `lock_timeout`, `idle_in_transaction_session_timeout`, `statement_cache_capacity`, `max_lifetime` and `idle_timeout`. Both PostgreSQL clients start every session with the three timeouts in the startup `options` parameter, read them back from `pg_settings` once connected, and refuse a server that does not hold them. The state store defaults to 30 s, 5 s and 60 s; the CDM sets no statement timeout, 60 s for a lock and 10 minutes idle in a transaction. Upgrade note: a connection URL that carries `options` is refused; set the timeouts in the section instead (#2246).
- The book explains how FerroBRIDGE maps, from FHIRconnect contexts compiled into programs to the facade over the CDR, the OMOP ETL, the inbound engine, the outbound lane and the state store, naming the specification that governs each part and where FerroBRIDGE's own design takes over (#2290).

### Changed

- The outbound FHIR lane commits its delivery record with its watermark. Once the endpoint accepts a transaction Bundle, the lane stages what each composition stands at, and the follower writes the record (`outbound_delivered` in the state store) in the transaction that moves the lane's watermark under its lease generation, so a lane stopped before or after the endpoint answers sends the same idempotent Bundle again and a lane stopped after the commit sends nothing again: each effect lands once at the endpoint. A retry of a parked event is settled in the same transaction. Upgrade note: `fhir_outbound.emitted` is removed with no replacement key, and its `redb` file is no longer read; the lane needs `[state]` (#2047).
- The book gains the inbound sources, named secrets, state store and high availability, and upgrade pages. Upgrade note, every key the move to the state store removes: `[facade] identity_store`, `subject_namespace`, `subject_id_form` and `subject_type`; `[shl] store`, `[facade.app_state] store` and `[facade.launch_task] store`; `change_feed.watermarks` and `change_feed.dead_letters`; `audit.spool_dir`, `audit.max_records`, `audit.max_size` and `audit.write_timeout`; `[audit.categories]`, moved to the `audit-categories` register; `[operator] mapping_dir`; and `[hl7v2] senders`, `profiles`, `default_charset`, `unmapped_entries`, `facility_identifier_issuer`, `ehr_policy` and `log_outcomes`, moved to `mllp` sources. The upgrade page says how each one's state carries across (#2052).
- The FHIR facade keeps its identity map in the PostgreSQL state store, which every replica shares, in place of a `redb` file. Each binding is recorded once, so two replicas recording one binding agree on the one that stands. No identifier value is stored in clear: a subject identifier and every `Resource.identifier` value are stored as an HMAC-SHA-256 under the new `[state.seal] lookup_key` (or `lookup_key_file`), and the subject an EHR was recorded for is sealed with AES-256-GCM under a `[state.seal]` key. The store pins the identity derivation and the lookup key's fingerprint, and refuses to start under another. Upgrade note: `[facade] identity_store` is removed; an enabled facade needs `[state]` and `[state.seal]` with a `lookup_key`, the map starts empty, and the old `redb` file is no longer read (#2054).
- SMART Health Links, SMART App State and the SMART launch `Task`s live in the PostgreSQL state store, which every replica shares, in place of their `redb` files. Each change of a link holds its row, so two replicas behind one address serve a file location once, count the passcode attempts and the answers across both, and refuse a revoked link alike (SMART Health Cards and Links 1.0.0); the expiry sweep runs on one replica at a time. A link's manifest id, its handle and each location token are stored as their SHA-256, and the handle is also sealed under a `[state.seal]` key so its owner can list it. A conditional write of App State or a launch `Task` holds the resource's row, so two replicas racing on one version cannot both win. Upgrade note: `[shl] store`, `[facade.app_state] store` and `[facade.launch_task] store` are removed; the links need `[state]` and `[state.seal]`, App State and launch `Task`s need `[state]`, and the old `redb` files are no longer read (#2055).
- The change feed keeps its state in the PostgreSQL state store, so the bridge runs its change-feed consumers on several replicas. Each reader (the events lane, the incremental OMOP load, the outbound FHIR lane) has one leader across replicas through a lease in the store, renewed every third of the new `[change_feed] lease` (default `30s`); the other replicas stand by and report the new consumer state `standby`, and once a leader's lease runs out another replica takes the reader over and resumes at the first event the watermark does not cover. The watermarks of the `aql` source, the parked events and their poisoned-pass counts are store rows, and every write a follower makes carries its lease generation, so a former leader moves no watermark. An operator settles a parked event by a retry or a discard with a reason: `POST /operator/events/{consumer}/parked/{id}/retry` (`202`) or `…/discard` (`204`), with the reason in the `ferrobridge-reason` header, and the row keeps who decided, the decision and the reason, which `GET /operator/events` shows on each parked event; the console's Events page gives each parked event a reason field and Retry and Discard buttons. Upgrade note: `[change_feed]` now needs a `[state]` section; `change_feed.watermarks`, `change_feed.dead_letters` and `POST /operator/events/{consumer}/parked/{id}/replay` are removed with no replacement key, and the `redb` files they named are no longer read, so a reader on the `aql` source starts again where `start` says (#2056).
- The access-record lane keeps its audit outbox in the PostgreSQL state store. Each BALP `AuditEvent` is committed to `audit_outbox` before the answer, and every replica runs an `ihe-atna` forwarder over the one outbox that claims the oldest unclaimed record for a lease with `FOR UPDATE SKIP LOCKED`, deletes it once the Audit Record Repository answers `2xx` and moves a refused one to `audit_quarantine`, so two replicas never send one record and a replica that stops after it admitted an access loses no record. Recording still fails closed: an access is refused with `503` before the CDR is called while the outbox does not answer. Upgrade note: `[audit]` now needs `[state]`; `audit.spool_dir`, `audit.max_records`, `audit.max_size` and `audit.write_timeout` are removed with no replacement key, and records left in an old spool directory are not read, so let a running bridge drain its spool before the upgrade (#2057).
- The operator console's mapping files and their revisions live in the PostgreSQL state store (`0011_baseline_mappings.sql`). A save or an apply records the running revision and notifies every replica, which compiles it and swaps its programs, so a save on one replica runs on all of them; a draft that does not compile records nothing. The first start on an empty store records the baseline, revision 1: the provisioned tree with no console file, which an apply restores. The operator API saves when `[state]` is configured, and `etl run` reads the running revision's OMOCL files beside `[mappings] omocl`. Every FHIRconnect, search declaration and OMOCL load compiles an in-memory tree of files, which a provisioned directory and the running revision both produce (#2058).
- HL7 v2 senders are `mllp` inbound sources of the state store, routed by MSH-3 and MSH-4, so adding a device is one `POST /operator/sources` call that every replica takes up without a restart. A route holds the certificate subject the TLS listener checks against the client certificate's SAN, or the CIDR networks the plain listener checks against the peer address per message, and carries the sender's settings (`origin`, `device_identifier_issuer`, `profiles`, `unmapped_entries`, `ehr_policy`, `default_charset`, `facility_identifier_issuer`, `log_outcomes`). A message whose route the connection does not match is answered `AR` and its plain connection closes; a message the store cannot route is answered `AE`. The TLS listener reads its client CA file again when it changes. `[hl7v2]` now needs `[state]`, and its `senders`, `profiles`, `default_charset`, `unmapped_entries`, `facility_identifier_issuer`, `ehr_policy` and `log_outcomes` keys are removed: to upgrade, write each former sender as an `mllp` source through the operator API. The health document's HL7 v2 lane no longer lists senders (#2061).
- The `eehrxf` coding rule follows draft EEHRxF Art 6 (initiative 17512,
  2026-11-23). A translation the terminology server states `equivalent` or
  `equal` carries the concept map that made it in the `elementSource`
  extension, and `Translator::mapped` records each one with its original
  coding, equivalence and map. With `Translator::for_non_english`, a code no
  map covers takes its English designation from `$lookup`, as its display
  or in the `translation` extension of its display, and
  `Translator::unmapped` counts the gaps. Breaking for a consumer:
  `Terminology::translate` answers `Translated` values in place of codings,
  `Match` gains `source`, and `TerminologyServer` gains `designation`, which
  an implementation answers from the `designation` parts of `$lookup` (#2082).
- A `Patient` written through a party context of the `patient-eu-core` profile is refused with `422` and a `required` issue at the identifier when any identifier carries no type, as draft EEHRxF Annex X gives `EHDSPatient.identifier.type` the cardinality 1..1. NI and SS take HL7 v2-0203, and HI, HIN, REGPID and REGION the FerroTERM code system `https://ferroterm.eu/fhir/CodeSystem/ehds-identifier-type` (#2087).
- The FHIR facade keys every EHR by the patient's ITI-83 pseudonym, asked of the new top-level `[identity_source]` (a PIXm Manager such as FerroPIX: `endpoint`, `pseudonym_domain` and the ordered `source_domains`) by `POST`, so no direct identifier reaches the CDR or a URL. A subject named by identifier, and a `Patient`, is asked for by its identifier in the first accepted domain it carries. The `Patient` logical id is the party's `versioned_object_uid` where a `Patient` party context is loaded, which the state store records against the pseudonym, and the pseudonym elsewhere. A patient-scoped token's launch patient and every search subject resolve the same way, so a `Patient` whose party the state store has not yet recorded is resolved through the party read and ITI-83. A failed question answers `422` when the identity source holds no single pseudonym, `503` when a repeat may succeed and `502` otherwise, each naming the upstream status. An enabled facade refuses to start without `[identity_source]`. Under `[audit]`, each ITI-83 exchange is recorded in the audit outbox as the BALP PIXm Query Consumer `AuditEvent` (PIXm 3.1.0 §2:3.83.5.1.1) (#2102).
- The openEHR crates move to 0.5.1, whose `openehr-sdt` Web Template places
  `ACTION.time` and `HISTORY.origin`, so a search declaration's `date`
  parameter on either instant is placed by the Web Template alone, and the
  facade no longer accepts the two paths by name (#2122).
- An MLLP route bound to both a `certificate_subject` and `source_cidrs` now needs a connection that proves both: on the TLS listener the client certificate must carry the subject and the peer address must lie in one of the networks, and the plain listener refuses such a route, since a plain connection carries no certificate. A route bound to one of the two reads and is checked as before. Upgrade note: a route that names both so that one sender can reach either listener splits into two senders, or drops the proof it does not need. A webhook source refuses the new `network` verifier kind, which binds MLLP routes only (#2154).
- The bridge moves to `ferrohealth-smart` 0.35 and `ferrohealth-session` 0.30, which verify every JWS in one module and add ML-DSA (RFC 9964). `[[auth.issuers]] algorithms` now also takes `RS512`, `PS512`, `EdDSA`, `ML-DSA-44`, `ML-DSA-65` and `ML-DSA-87`, and a symmetric `HS*` algorithm there fails to parse as an unknown value, where it was refused as a rule before (#2158).
- The inbound recovery calls (a webhook source's `redeliver` call, its `reconcile` polls and a FHIR Subscription source's `$events` recovery) and the facade's reference fetches now go through the family's outbound client, the one the audit feed and the outbound FHIR lane use. A recovery client is built once per source version and credential and again when the credential's secret changes, in place of a new client on every call; it keeps the 30-second limit and the single try, and it now follows no redirect, so a source that answers a recovery call with a redirect gets the call refused with that status (#2158).
- `eehrxf` 0.36.0: `Form` has the field `legal_authentication`, and
  `SectionRule` the variant `Entered`, a section that must hold an entry.
  `Document::into_bundle` refuses a document whose form requires a legal
  authentication when its metadata names none (#2168).
- Every TLS 1.3 session the bridge and the console take part in offers the
  hybrid key exchange X25519MLKEM768 (RFC 10024) first, then X25519, P-256
  and P-384 for a peer without it: the HTTP listeners and the endpoint
  clients through `ferrohealth-server` 0.12.4, and the MLLP listener, the
  PostgreSQL clients and every other rustls client through rustls's
  `prefer-post-quantum` feature. `docs/post-quantum.md` and
  `conformance/post-quantum.tsv` list every cryptographic use and whether it
  resists a quantum computer, and the README carries a post-quantum badge
  counted from them (#2177).
- The bridge takes openehr-* 0.5.0. A template names a pre-release (alpha or beta) archetype by its full identifier, because openEHR BASE §Referencing matches such a version only by that identifier, and an ADL 1.4 archetype now resolves under the identity its `revision` gives it. openehr-mapping-core 0.8.0, fhirconnect 0.12.0, eehrxf 0.33.0 and ferrobridge-hl7v2 0.32.0 follow the new RM types (#2184).
- `eehrxf` 0.40: `DocumentMetadata::describe`, `describe_at` and
  `describe_pdf` write one `DocumentReference` that satisfies both HL7
  Europe EU Health Data API `EehrxfMhdDocumentReference` and MyHealth@EU
  DocumentReference-minimal. It claims the EehrxfMhd profile, carries the
  Annex III documentCategory and the Art 14(1) priority category as two
  codings of its one `category`, names the priority category's `Bundle`
  profile as its `format`, requires a custodian, marks its masterIdentifier
  `usual` and writes no `docStatus`, which the IHE MHD Minimal base of
  EehrxfMhd holds to none.
  `DocumentMetadata::new` and `from_composition` take the priority category,
  none for a document outside Art 14(1) (#2200).
- The MHD Document Responder serves Retrieve Document [ITI-68] only at the
  `$document` URL each `DocumentReference` names, and the facade's
  `CapabilityStatement` keeps listing no `Binary` read while it instantiates
  `IHE.MHD.DocumentResponder`, which R4 allows for a server that implements
  a subset and states its full capabilities (#2201).
- **Breaking:** an enabled facade requires `[facade.custodian]` (`name`,
  `identifier_system`, `identifier_value`): the healthcare provider that
  holds the records behind the CDR. Every document the bridge writes,
  `Composition/$document`, the documents the MHD Document Responder
  describes, and `Patient/$summary`, names it as its custodian (FHIR R4
  `Composition.custodian`, HL7 Europe EU Health Data API
  `EehrxfMhdDocumentReference`). A configuration without it refuses the
  start, naming the missing key (#2206).
- Breaking: `eehrxf` 0.42 writes a document's language as one RFC 5646
  language-region tag built from the openEHR composition's `language` and
  `territory` (`DocumentLanguage::new`, `DocumentLanguage::of_composition`),
  for example `en-GB`, never a bare language.
  `Document::with_language` takes a `DocumentLanguage`, and a form whose
  `Composition` profile binds the language `required` takes only the
  `HeldLanguage` that the terminology server's `ValueSet/$validate-code`
  gives (`DocumentLanguage::held`, `Document::with_held_language`). A refused
  or unreachable terminology answer refuses the language. `Form::language`
  is a `Language` naming whether the profiles require the language and the
  value set they bind it to. `DocumentMetadata::with_language` is removed:
  the metadata, the data groups and the description (`Header::with_language`)
  carry the document's one language (#2232).

### Removed

- `[facade] identity_store` and the `redb` identity file: the identity map lives in the `[state]` store (#2054).
- `[shl] store`, `[facade.app_state] store` and `[facade.launch_task] store`, with their `redb` files: the links and the facade's own resources live in the `[state]` store (#2055).
- `[operator] mapping_dir`, the `..revisions` directory beside it, and the `reload` origin of a revision; the console's files and their history move to the state store with no migration of the files on disk (#2058).
- `[audit.categories]`: the access records are classified by the `audit-categories` settings register, which every record names by revision (`audit-categories/<version>` as the map digest). A replica refuses to start without the register, and classifies with the newest revision it holds while the register cannot be read. Write the map you kept under `[audit.categories]` to `PUT /operator/registers/audit-categories` (#2059).
- `[facade] subject_namespace`, `subject_id_form` and `subject_type`, with the configured subject link: every EHR subject is the ITI-83 pseudonym in `[identity_source] pseudonym_domain`, a `PARTY_REF` of type `PERSON`. A configuration that still names one of the three keys refuses to start (#2102).
- `ferrobridge-term` 0.23.0 drops its `naming-system` feature.
  `Client::identifier_systems` builds with the `client` feature, because
  `fhir-types` 0.3.0 carries `NamingSystem` in its `terminology` root set, so
  the identifier search no longer compiles every FHIR resource of every
  release the build enables. `ferrobridge-hl7v2`'s `map` feature names it no
  more (#2264).

### Fixed

- The `DocumentReference` that describes a document, a PDF one included,
  leaves out `context` when it holds no event, period or practice setting,
  where it wrote an empty object that R4 `ele-1` refuses (#2084).
- The European interoperability component writes a document's language on `Composition.language` as well as `Bundle.language`, so a discharge report matches the `composition` slice of MyHealth@EU HDR 9.2.0's `bundle-hdr-myhealtheu` (#2099).
- The inbound operator writes (`POST /operator/sources/{id}/settle`, `…/replay`, `…/reconcile` and `…/redeliver`) each log one operator audit line under the `ferrobridge::audit` target, naming the subject, the action (`retry`, `discard`, `replay`, `reconcile` or `redeliver`), the source id and the status, as every other operator write does. The line carries no value of the event and no reason (#2155).
- The SMART Health Links sweeper ends on the drain's stop signal, between two sweeps, and the drain waits for it within `server.shutdown_timeout` as it waits for the change-feed followers and the inbound recovery. A sweep no longer runs on while the process stops (#2156).
- `eehrxf` 0.41 writes the `DocumentReference` of a document exchanged as an
  embedded PDF (draft EEHRxF Art 3(1)(a)) without claiming HL7 Europe
  `EehrxfMhdDocumentReference`, which holds `attachment.data` to 0..0. The
  embedded PDF/A stays, as the act asks, and the Annex III `status` is
  written as `docStatus` again. Every description writes its
  `masterIdentifier.type` as IHE MHD `uniqueId`, which
  `IHE.MHD.UniqueIdIdentifier` 4.2.5 requires (#2229).
- `eehrxf` 0.45.0: the discharge report's medication orders carry `MedicationRequest.authoredOn` and `requester`, written from the record's context end time and composer, which MyHealth@EU HDR 9.2.0 `medicationRequest-hdr-myhealtheu` requires (1..1 each). A document in the MyHealth@EU form whose record gives neither is refused with `DocumentError::EntryElement`, naming the element and the profile. Upgrade note: `Form` has a new `entries` field, the elements a form's entry profiles require (`EntryRule`) (#2245).
- The book's configuration example and variable mapping, the settings registers route, the OMOP ETL page's account of the ported Data Quality Dashboard checks and the EHDS readiness row of the patient summary Composition agree with the code (#2289).

## [0.0.29] - 2026-11-24

The patient summary and SMART Health Links. The facade answers
`Patient/$summary` with an HL7 IPS 2.0.1 or HL7 Europe Patient Summary
document carrying problems, allergies, procedures and medical devices, and a
person shares their summary through a one-time SMART Health Link. Every
release attaches the HL7 FHIR Validator's reports on the documents the bridge
serves. The bridge reads every caller from a token's standard claims on
`ferrohealth-smart` 0.34, a breaking change to `[auth]`. Concurrent first
writes for one patient converge on one EHR, the FHIRPath evaluator reads a
decimal with a large exponent, and `cookie` 0.18.3 closes RUSTSEC-2026-0594.

### Added

- `GET /fhir/Patient/{id}/$summary` answers the patient summary of one
  patient as an HL7 IPS 2.0.1 document, or in the HL7 Europe Patient Summary
  form that `profile` names, behind `[facade.summary]`. The patient comes from
  the `Patient` party context and the record from the patient summary
  compositions of the patient's EHR, read as the caller; each code in no
  preferred system is translated on the terminology server, and the document
  is validated in process before it is served, a `422` when it breaks its
  profile. `eehrxf` 0.23.2 adds the IPS 2.0.1 form beside the EPS one (#2014).
- Every release carries `ferrobridge-vX.Y.Z-fhir-validation.tar.gz` and its
  checksum: the exchange-format documents the `eehrxf` suites map and the
  patient summaries the server serves, directly and through a SMART Health
  Link, with the pinned HL7 FHIR Validator's report on each. A document the
  validator refuses stops the release (#2015).
- SMART Health Links behind `[shl]`: a person with a `patient/` token creates
  a one-time share of their patient summary at `POST /shl`, lists their
  active links at `GET /shl` and revokes one at `DELETE /shl/{handle}`; a
  receiver resolves it without an account by the manifest request or, under
  `U`, the direct file request (SMART Health Cards and Links 1.0.0). The file
  is a compact JWE (`dir`, `A256GCM`) under a key only the link carries; the
  store keeps the ciphertext and the passcode's Argon2id hash, and deletes the
  link at expiry, revocation, lockout or last use. A link expires after 24
  hours by default and 7 days at most, answers once by default, takes 5 wrong
  passcodes over its life, and hands out single-use file locations that lapse
  within the hour. Each creation, answer with its `recipient`, refused
  passcode, revocation and end is a BALP `AuditEvent` in the access record,
  and the `CapabilityStatement` names where links are created (#2016).
- The patient summary carries problems, allergies and intolerances, and
  procedures: FerroBRIDGE's patient summary template adds a problem list
  (`EVALUATION.problem_diagnosis.v1`), an allergies and intolerances section
  (`EVALUATION.adverse_reaction_risk.v2`) and a history of procedures
  (`ACTION.procedure.v1`), and `eehrxf` 0.24.0's EPS project maps them to
  `condition-eu-core`, `allergyIntolerance-eu-core` and `procedure-eu-eps`
  with their SNOMED CT codes. `Patient/$summary` fills those sections from
  the record, and a fed section the record leaves empty is `nilknown` (#2020).
- The release's `ferrobridge-vX.Y.Z-fhir-validation.tar.gz` also holds every
  patient summary judged by the HL7 FHIR Validator with the xShare Yellow
  Button guide 0.3.0 loaded, against the Patient Summary content the guide
  names (`Bundle-uv-ips` of IPS 2.0.1) (#2029).
- The patient summary carries medical devices: FerroBRIDGE's patient summary
  template adds a medical devices section (`EVALUATION.device_summary.v0`,
  vendored from CKM), and `eehrxf` 0.25.0's EPS project maps each medical
  device summary to a `deviceUseStatement-eu-eps` and a `device-eu-eps`
  `Device` with its SNOMED CT type. `Patient/$summary` fills the EPS medical
  devices section from the record, and a record with no device answers it
  `nilknown` (#2033).

### Changed

- Breaking: the bridge trusts an authorization server, FerroSMART among
  them, with an `[auth.issuer.<name>]` table that names only its `issuer`,
  and reads every caller from the token's standard claims, as
  `ferrohealth-smart` 0.34 does: a client credentials token, whose `sub` is
  its `client_id`, is a machine, and any other token is a user named by the
  resource type of its `fhirUser`, with its `patient` claim as the launch
  context and an RFC 8693 `act` as the actor. The authorization server's
  client registry is the one list of clients: a token whose `aud` names the
  bridge admits its client. A token's `typ` is `at+jwt` or
  `application/at+jwt` and `scope` is required. The onward lane carries
  every user at its SMART issuer and another party's professional at its
  `federation` issuer, and the onward grant is set by the onward table's
  profile keys (`onward_grant`, `onward_indicator`, `onward_parameters`,
  `onward_client_id`). The crates move to `ferrobridge-term` and
  `ferrobridge-validator` 0.18.0 and `ferrobridge-hl7v2` and `eehrxf` 0.26.0,
  and the server and the console to `ferrohealth-smart` 0.34.0 and
  `ferrohealth-session` 0.29.0. Upgrade: delete every key listed under
  Removed and keep `kind = "federation"` only on another party's issuer (#2028).
- `hl7v2-types` 0.1.129 and `ferrobridge-hl7v2` 0.27.1 are generated from the
  HL7 v2 definitions at `HL7/v2ig` `9c307dadb`. The source of truth is unchanged
  at that commit, so only the provenance in the generated files moves (#967).

### Removed

- Breaking: the issuer keys `kind` (except `kind = "federation"`),
  `preset`, `profile_file` and `scopeless_subjects`, the whole `[auth.idp]`
  table, and the profile keys `first_party_clients`, `delegates`,
  `audience_delegates`, `issuer_client_is_person`, `patient_context`,
  `fhir_user_patient`, `representation`, `act_represents_patient`, `guest`
  and every vendor profile key (`app_only`, `client_claims`,
  `person_equality` and the rest) are removed from `[auth.issuer.<name>]`,
  `[cdr.endpoint.credentials.onward]` and `[[cdr.onward]]`, and a
  configuration that sets one is refused as an unknown key. The `persons`,
  `patients` and `machines` issuer kinds go with them (#2028).

### Fixed

- A free-text `DV_IDENTIFIER.assigner` maps to `Identifier.assigner.display`
  and back, in place of a `Reference.reference` no FHIR document resolves, so
  `Patient/$summary` serves a patient whose identifier names its assigner in
  words; a literal reference keeps `reference` and the `system::value` form
  keeps `identifier`. `fhirconnect` 0.7.1, with `ferrobridge-hl7v2` 0.25.2
  and `eehrxf` 0.23.3 on it (#2021).
- A free-text `DV_IDENTIFIER.type`, such as the `patient` of every patient
  summary's Patient identifier, maps to `Identifier.type.text` and back, so
  no identifier carries a coding with no system; a `system::code` type stays
  a coding of that system (#2038).
- Parallel passcode guesses against one SMART Health Link check the
  passcode against its Argon2id hash at once, and only the attempt count
  waits on the link's write, so a burst of guesses no longer runs past the
  request timeout. The lifetime attempts are still counted exactly (#2041).
- When the CDR answers `409 Conflict` to an EHR creation because another
  writer created the EHR for the same subject first, the facade reads the EHR
  by subject again and writes into it, so concurrent first writes for one
  patient converge on one EHR in place of a refusal (#2046).
- The FHIRPath evaluator reads an R4 decimal the exact decimal cannot hold
  with its stated precision, such as `1e999999999` (FHIR R4 datatypes.html
  §2.24.0.1), as `Item::Scaled` in its exponent form, where it refused the
  value before. It compares exactly, every computation on it is empty (N1
  §6.6), and `toString()` refuses one whose fixed-point form passes 4096
  digits with `EvalError::Unwritable`. `round()` past 28 places is empty.
  Breaking for a consumer that matches `Item` or `EvalError` exhaustively or
  calls `eval::convert::fhir_quantity`, which now returns an `Item`:
  `ferrobridge-fhirpath` 0.2.0, with `ferrobridge-validator` 0.19.0,
  `ferrobridge-hl7v2` 0.27.0 and `eehrxf` 0.27.0 on it (#2069).

### Security

Shipped with functional changes because: the `cookie` upgrade closes an advisory no shipped build met, so it ships with the next feature release rather than in a release of its own.

- The operator console takes `cookie` 0.18.3 in place of 0.18.2
  (RUSTSEC-2026-0594, GHSA-8wcq-xq25-7fhm): in 0.14.0 up to 0.18.2 a private
  cookie added in more than one process after a `fork()` could reuse an
  AES-GCM nonce. The console does not fork, so no shipped build met the
  conditions; the upgrade closes the advisory (#2012).

## [0.0.28] - 2026-11-22

SMART breadth and the committer the CDR writes. The facade serves SMART App
State and SMART launch `Task`s, reads a FerroSMART patient's own token as the
person's own access, and takes `ferrohealth-smart` 0.33 with its named issuer
tables, a breaking change to `[auth]`. A facade write no longer fails against
a CDR that writes the committer itself: a single write states no committer,
and a transaction names the party the CDR authenticated, a Basic user under
the new `[cdr] committer_issuer`. The CDM database runs on PostgreSQL 19, the
HL7 v2 face asks every translation of a message in one batch, `timingToDaily`
carries every time of day, and the workspace moves to the `openehr-*` crates
0.3.0 and takes `url` 2.5.9 for RUSTSEC-2026-0592. The crates move to
`openehr-mapping-core` 0.5.0, `fhirconnect` 0.7.0, `ferrobridge-term` and
`ferrobridge-validator` 0.17.1, `ferrobridge-hl7v2` 0.25.1 and `eehrxf`
0.23.1.

### Added

- The FHIR facade serves SMART App State (SMART App Launch 2.2.0, Persisting
  App State) behind `[facade.app_state]`: `Basic` at the base becomes the App
  State endpoint with create, update and delete under `If-Match` and the search
  by `code` and `subject`, kept in a store of its own; the discovery document
  lists `smart-app-state` and the `CapabilityStatement` instantiates
  `smart-app-state-server`. Granular `?code=` scopes on `Basic` are honoured (#1968).
- The FHIR facade serves SMART launch `Task`s (SMART App Launch 2.2.0, Task
  profile for requesting a SMART launch) behind `[facade.launch_task]`:
  create, read and search by `patient`, `status` and `code` on `Task`, every
  `Task` checked against `task-ehr-launch` or `task-standalone-launch` and a
  `Task` of neither refused, kept in a store of its own; the
  `CapabilityStatement` declares both profiles (#1969).

### Changed

- The workspace moves to the `openehr-*` crates 0.3.0, and `openehr-mapping-core` takes the `ARCHETYPE_SLOT` admission decision from `openehr-sdt` (`WebTemplateArchetypeSlot::admits`) in place of its own copy of the rule, so the bridge and the CDR's composition validator decide a slot filler by one matcher. A slot whose pattern no regex engine compiles still admits nothing. `OpenSlot` no longer implements `PartialEq` and `Eq`. The published crates whose public API names openEHR types move to their next minor: `openehr-mapping-core` 0.5.0, `fhirconnect` 0.6.0 and `eehrxf` 0.18.0 take `openehr-base`, `openehr-rm`, `openehr-its`, `openehr-sdt`, `openehr-am` and `openehr-term` from the 0.3 line, and `ferrobridge-hl7v2` 0.20.0 follows `fhirconnect` 0.6. A dependant moves its own `openehr-*` requirements to `"0.3"` with them (#1943).
- The consent lane follows the `openehr-rm` 0.3.0 access draft: every access term is coded in the terminology the draft gives it, `openehr_access` for the draft's own codes (formerly `ferroehr-operations`), HL7 `consent-provision-type` for a directive's effect and HL7 `extra-security-role-type` `datasubject` for the subject caller kind. A FHIR Consent export and import carry an actor scope's `organisation_type` in the new `https://ferrobridge.eu/fhir/StructureDefinition/organisation-type` extension, and an APPC export refuses it naming `applies_to.organisation_type`, since APPC defines no subject attribute for an organisation type (#1962).
- **`jsonschema` 0.61.0.** The FHIRconnect and OMOCL mapping schemas are
  checked with `jsonschema` 0.61.0. `jsonschema` is part of the public API of
  `openehr-mapping-core` (`schema::compile` returns a `jsonschema::Validator`)
  and `fhirconnect` (`Schemas::validator`), so both move to a new
  compatibility line, and so do `eehrxf` and `ferrobridge-hl7v2`, which
  expose them: a consumer requires `openehr-mapping-core = "0.5"`,
  `fhirconnect = "0.6"`, `eehrxf = "0.18"` and `ferrobridge-hl7v2 = "0.20"`,
  and takes the `jsonschema` 0.61 `Validator` (#1965).
- **`timingToDaily` carries every time of day.** The CKM daily timing
  cluster repeats its time of day (`at0004`, `0..*`) as R4
  `Timing.repeat.timeOfDay` does, and the function now writes and reads one
  time per instance in order, where it refused more than one. A function
  declares a port repeating through `MappingCodeRegistry::repeating`, the
  compiler accepts such a port whose node repeats directly below the
  mapping's `with.openehr` (`Port::repeats`), and `Ports` holds one value per
  instance (`Ports::with_each`, `Ports::all`, `Ports::ports`). A function
  that writes more than one value at a port whose node holds one is refused
  with the new `MappingCodeError::RepeatedPort`, a breaking change to that
  enum, so a consumer requires `fhirconnect = "0.7"`, `eehrxf = "0.19"` and
  `ferrobridge-hl7v2 = "0.21"` (#1972).
- The workspace moves to `ferrohealth-smart` 0.30.0, `ferrohealth-server` 0.11.0 and `ferrohealth-session` 0.25.0. A request past `server.max_concurrent_requests` now waits for a slot, at most `server.admission_wait` (100 milliseconds by default) in a first-come queue of `server.max_waiting_requests` (256 by default; `0` keeps no queue), before it is refused `503` with `Retry-After`; the health routes are never refused or queued. `ferrobridge-term` carries smart types in its public API, so it moves to 0.14.0, and the crates that require it follow: `ferrobridge-validator` 0.14.0, `ferrobridge-hl7v2` 0.22.0 and `eehrxf` 0.20.0. A dependant moves `ferrohealth-smart` to 0.30 with them (#1979).
- Behind FerroSMART, a patient's own token is now the person's own access. Under `ferrohealth-smart` 0.31 the `ferrosmart` preset reads such a token as the patient: `fhirUser` is `Patient/<x>`, the `patient` claim is `x`, and the scopes are `patient/` grants alone. The facade's access record carries the binding `self` for it. The onward lane exchanges it at the `patients` issuer when one is declared, and otherwise at the `persons` issuer. Before, the lane refused a patient at a `persons` issuer. A professional who holds `patient/` scopes is unchanged. To keep the earlier reading, set `fhir_user_patient = false` on the FerroSMART `[[auth.issuer]]` table (#1986).
- The workspace moves to `ferrohealth-smart` 0.31.0 and `ferrohealth-session` 0.26.0. `ferrobridge-term` carries smart types in its public API, so it moves to 0.15.0, and the crates that require it follow: `ferrobridge-validator` 0.15.0, `ferrobridge-hl7v2` 0.23.0 and `eehrxf` 0.21.0. A dependant moves `ferrohealth-smart` to 0.31 with them; one that builds smart's `Profile`, `ProfileKeys` or `IssuerEntry` with a struct literal adds the `fhir_user_patient` field (#1987).
- Breaking: the bridge moves to `ferrohealth-smart` 0.32.0 and `ferrohealth-session` 0.27.0, and `[auth]` takes their simpler issuer configuration. Each trusted issuer is a named table, `[auth.issuer.<name>]`, in place of the `[[auth.issuer]]` array, and `described_issuer` names a table by its name. An issuer that sets no `audience` takes `[facade] base_url`, and `kind` defaults to the preset's (`persons` under `ferrosmart`, `keycloak`, `entra` and `okta`). The preset is `preset = "…"` in place of `profile = "…"`, every profile key (`first_party_clients`, `delegates`, `app_only`, `token_types` and the rest) moves into the issuer's `[auth.issuer.<name>.profile]` table, and `profile_file` reads a profile file you supply. `scopeless_subjects` moves onto its issuer table as a list of `sub` values. The onward tables follow: `[cdr.endpoint.credentials.onward]` and `[[cdr.onward]]` take `preset` and a `profile` table in place of `profile` and `keys`. Upgrade: give each `[[auth.issuer]]` table a name, rename `profile` to `preset`, move its profile keys under `.profile`, drop an `audience` equal to the facade's base, and set `described_issuer` to the name (#1991).
- Breaking: the facade reads a token's `patient` claim as the launch context only from an issuer whose profile sets `patient_context`, the per-issuer rule FerroEHR reads too. The `ferrosmart` preset sets it; under any other preset a `patient` claim is ignored, so a `patient/` scope reaches no patient, until the issuer's profile table sets `patient_context = true`. Behind FerroSMART no self-delegate is needed for its patient picker (`issuer_client_is_person`), and `audience_delegates = true` admits every app registered at FerroSMART for the facade without a `delegates` entry (#1991).
- Breaking: every `401` and `403` `Bearer` challenge with an error code carries the stable reason code of the check that refused the token as its `error_description` (RFC 6750 §3), such as `expired`, `audience-mismatch` or `scope-not-granted`. The `OperationOutcome` and the problem body are unchanged and still name no claim and no scope (#1991).
- `ferrobridge-term` carries smart types in its public API, so it moves to 0.16.0, and the crates that require it follow: `ferrobridge-validator` 0.16.0, `ferrobridge-hl7v2` 0.24.0 and `eehrxf` 0.22.0. A dependant moves `ferrohealth-smart` to 0.32 with them (#1991).
- The CDM database runs on PostgreSQL 19: `cdm init`, `vocab load`, `etl
  run` and every other CDM job refuse an older server when they connect,
  naming the `server_version_num` found and the 190000 needed. The
  quickstart's `cdm` profile runs `postgres:19.0` with its volume at
  `/var/lib/postgresql`, where the official image keeps its data.
  PostgreSQL 18 is no longer supported and there is no upgrade path: a
  `cdm-data` volume holding an older cluster is removed and created again (#1993).
- The bridge moves to `ferrohealth-smart` 0.33, `ferrohealth-session` 0.28 and `ferrohealth-server` 0.12. `ferrobridge-term` carries smart types in its public API, so it moves to 0.17.0, and the crates that require it follow: `ferrobridge-validator` 0.17.0, `ferrobridge-hl7v2` 0.25.0 and `eehrxf` 0.23.0; a dependant moves `ferrohealth-smart` to 0.33 with them. The server takes `[server] request_decompression`, off by default, which decodes a request body sent in gzip or Brotli under `body_limit` (FerroHEALTH/FerroSYS#408) (#1995).
- The HL7 v2 face asks every `ConceptMap/$translate` of a message in one FHIR `batch` Bundle, where it sent one request per table value and target system; each value still takes the first target system that answers. `ferrobridge-term` adds `Client::translate_all`, one call for one translation and one `batch` for several (#1997).

### Fixed

- A FHIRconnect mapping of a FHIR time onto a single `EVENT` that the template
  folds into its `OBSERVATION` now compiles and runs, as `EVENT.adoc` pairs a
  `dateTime` with a `POINT_EVENT` and a `Period` with an `INTERVAL_EVENT`. The
  engine writes and reads the event through the `time` leaf the Web Template
  keeps at the event's path, with the class, width and function in the object
  that holds it. The library's `medication_statement.v0.yml` no longer stops
  at line 44 against `KDS_Medikationseintrag`. `openehr-mapping-core` gains
  `WebTemplateIndex::read_holder` and `amend_holder`, and `fhirconnect` gains
  `EventTime::in_folded_event` and `is_folded` (#1924).
- A facade write no longer fails with `500` against a CDR that writes the committer itself. A single write states the change type and `system_id` in `openehr-audit-details` and no committer, which ITS-REST 1.1.0 leaves optional, and a transaction's CONTRIBUTION names the party the CDR authenticated: the bridge's client id under its client credentials grant, or the placeholder of an exchanged token's `iss` and `sub` or of a Basic user under the new `[cdr] committer_issuer`. The authenticated facade caller is no longer stated as the committer; the access record names it (#2002).

### Security

Shipped with functional changes because: the `url` fix is a lockfile move on `main`, where the library crates publish one patch per change and the unreleased changes above already sit, so a security-only patch has no tree of its own to come from.

- The workspace takes `url` 2.5.9 in place of 2.5.8 (RUSTSEC-2026-0592,
  GHSA-hrj5-67jp-wqp9): every earlier `url` lets `Url::origin()` recurse
  without a bound on a nested `blob:` URL, so a crafted URL overflows the
  stack (#1999).

## [0.0.27] - 2026-11-17

Browser apps and FerroSMART. The facade answers CORS: the SMART discovery
document and the `CapabilityStatement` for any origin, the REST routes for
the origins `[facade.cors] allowed_origins` lists. The bridge runs behind
FerroSMART under the `ferrosmart` issuer preset of `ferrohealth-smart`
0.29.1, which also refuses two `[[auth.issuer]]` tables naming one issuer.
A party context loads over an id-coded ADL 2 template such as FerroEHR's
professional `PERSON`, and a plain `DV_IDENTIFIER.type` reads as a coding
code instead of failing the read. The crates move to
`openehr-mapping-core` 0.4.0, `fhirconnect` 0.5.1, `ferrobridge-term` and
`ferrobridge-validator` 0.13.0, `ferrobridge-hl7v2` 0.19.0 and `eehrxf`
0.17.0, and the server to `ihe-atna` and `ehds-logging` 0.23.0 and
`ferrohealth-session` 0.24.0. Each breaking change below names what an
operator or a crate user changes.

### Added

- The FHIR facade answers cross-origin requests, as SMART App Launch 2.2.0
  asks of a server that supports browser apps: `GET /fhir/metadata` and the
  SMART discovery document answer any origin with
  `Access-Control-Allow-Origin: *`, and the REST routes under `/fhir` answer
  the origins the new `[facade.cors] allowed_origins` lists, by name with
  `Vary: Origin`, preflight included, and never with a wildcard or
  `Access-Control-Allow-Credentials`. A refusal of the guard, such as the
  `401` of a missing token, is readable by an admitted origin (#1950).
- The bridge runs behind FerroSMART, the FerroHEALTH SMART App Launch 2.x
  authorization server: an `[[auth.issuer]]` takes `profile = "ferrosmart"`
  from `ferrohealth-smart` 0.29.1, which reads FerroSMART's RFC 9068 tokens
  with `typ` `at+jwt` alone and `scope` required, admits a person through a
  SMART app the table lists in `delegates` and a Backend Services client as
  a machine. The Operate section has a page for the deployment, with
  FerroSMART's resource table, the bridge's issuer table and the discovery
  document. The server and the operator console move to
  `ferrohealth-smart` 0.29.1 and `ferrohealth-session` 0.24, and two
  `[[auth.issuer]]` tables naming one issuer now refuse the start (#1952).

### Fixed

- A party context loads over an id-coded ADL 2 template, such as FerroEHR's
  professional `PERSON` (`openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0`),
  which the CDR serves only on its `adl2` route: the model mapping's paths name
  the template's id-codes (`details[id2]/items[id3]`), as ADL 2.4 §4.2.5 admits
  both node identifier coding systems and a path predicate is the node's
  `archetype_node_id` (BASE 1.2.0, Architecture Overview, Paths and Locators).
  The load no longer refuses such a template, and `openehr-mapping-core` drops
  `PathError::IdCodedTemplate` and the `id-coded-template` diagnostic code; an
  at-coded path over an id-coded template is refused as a path the template
  does not have (#1951).
- A `DV_IDENTIFIER` whose `type` is a plain string, such as the `login` of a
  SCIM-provisioned professional, reads as `Identifier.type.coding[0].code`
  with no system instead of failing the read with `500`, as FHIRconnect's
  `String.adoc` §Coding maps an openEHR string without `::` (the RM types
  `DV_IDENTIFIER.type` as a free `String`). A coding with a `code` and no
  `system` now writes the bare code into `DV_IDENTIFIER.type` instead of
  being dropped; one with both still writes `system::code` (#1955).

## [0.0.26] - 2026-11-16

The SMART discovery document described by the family's shared rule, on
`ferrohealth-smart` 0.28. The discovery document and the facade's
`CapabilityStatement` no longer name the first `[[auth.issuer]]` table:
`[auth] described_issuer` names the issuer, and without it the bridge
describes its one user-launch issuer, or, when it trusts only `machines`
issuers, its one `machines` issuer for SMART Backend Services alone. The
crates move to smart 0.28 with `ferrobridge-term` and
`ferrobridge-validator` 0.12.0, `ferrobridge-hl7v2` 0.17.0 and `eehrxf`
0.15.0, and the server to `ihe-atna` and `ehds-logging` 0.22.0. Each
breaking change below names what an operator or a crate user changes.

### Changed

- The crates move to `ferrohealth-smart` 0.28, whose `describe` picks the issuer of the discovery document and whose client assertion takes its `aud` and `typ` from the grant's security profile. `ferrobridge-term` 0.12.0 takes smart's `EndpointSection` and `OutboundClient` from the 0.28 line in `Client::from_endpoint`, so a dependant on smart 0.28 passes its own types. `ferrobridge-validator` 0.12.0, `ferrobridge-hl7v2` 0.17.0 and `eehrxf` 0.15.0 follow `ferrobridge-term` 0.12. The operator console takes `ferrohealth-session` 0.23.0, and the server takes `ihe-atna` and `ehds-logging` 0.22.0, the releases on the same smart line, so one smart links (#1922).

### Fixed

- The SMART discovery document and the facade's `CapabilityStatement` name the issuer `ferrohealth-smart`'s shared rule describes, never the first `[[auth.issuer]]` table. `[auth] described_issuer` names it; without the key the bridge describes the one issuer of kind `persons`, `patients` or `federation` whose metadata it holds, and a bridge that trusts only `machines` issuers describes its one `machines` issuer for SMART Backend Services alone: the token endpoint, the client credentials grant and `private_key_jwt`, with no authorization endpoint. Breaking: a bridge that trusts several such issuers and sets no `described_issuer` refuses the start, naming them and the key, and so does a `described_issuer` that names an unknown issuer, an issuer without metadata, or a `machines` issuer beside one that serves a user launch (#1922).

## [0.0.25] - 2026-11-16

The family on `ferrohealth-smart` 0.26 and `ferrohealth-server` 0.10,
and access directives exchanged as FHIR `Consent`. The bridge and its crates
move across the smart lines 0.19 to 0.26 to one smart, one server and one
telemetry in the lock: `ferrobridge-term` and `ferrobridge-validator` 0.11.0,
`ferrobridge-hl7v2` 0.16.0 and `eehrxf` 0.14.0. A Basic user's scopes and
roles move into `[basic_grants]`, and the server now always bounds the
requests it serves at once, 256 by default. The facade exchanges a patient's
openEHR access directives as FHIR `Consent`, IHE BPPC and IHE APPC behind
`[facade.consent]`, on the `openehr-*` crates 0.2. The HL7 v2 face accepts
plain MLLP from a declared device network, and `fhirconnect` reads an event
the template collapsed into its observation as that event. Each breaking
change below names what an operator or a crate user changes.

### Added

- The HL7 v2 face accepts plain MLLP from a device that cannot speak TLS,
  such as a point-of-care analyser. A sender declared `origin = "device"`
  with `transport = "plain"` and its `source_addresses` (CIDR networks) is
  served on its own `[hl7v2.plain] bind` listener: a connection from outside
  every plain sender's networks is closed before any byte is read, and a
  message whose MSH-4 names no plain sender of the peer's network is answered
  `AR` and its connection closed. The bridge refuses to start with a plain
  sender that is no device or names no networks, a network that is not in
  CIDR notation, a plain listener on the TLS listener's address, or one side
  of the pair without the other. `[hl7v2.tls]` and its files are required
  only while a sender has `transport = "tls"`: a lab of plain devices alone
  runs no TLS listener, and a `[hl7v2.tls]` with no TLS sender is refused.
  Each plain sender is logged as a warning at boot, `/health/info` shows the
  plain listener and each sender's transport,
  and the operator API's running configuration names each sender's
  `transport` and `source_addresses`. TLS stays the default, and nothing
  changes for an existing configuration. `ferrobridge-hl7v2` 0.10.1 adds
  `Handler::admits`, which closes a peer before its first byte, and
  `Connection::close`, which ends a connection after its answer (#1918).
- The facade exchanges a patient's openEHR access directives as HL7 FHIR
  `Consent` (R4, and R5 under `fhirVersion=5.0`), IHE BPPC acknowledgements
  and IHE APPC Privacy Consent Documents, behind the new `[facade.consent]`
  table (`enabled`, `extensions_url`, `default_access`), which needs the
  onward lane: the directives are read and written under the token exchanged
  for the facade's caller, never under the bridge's own credential. `POST`, `GET
  [base]/Consent/{id}` and `GET [base]/Consent?patient=` are served and listed
  in the `CapabilityStatement`, beside the type-level operations
  `Consent/$bppc` and `Consent/$appc`. An import reads the CDR's `EHR_ACCESS`
  through its `GET /ehr/{ehr_id}/ehr_access` extension and commits the
  directives as the next version in a CONTRIBUTION; the catalogue of the
  controller's `ACCESS_POLICY` is read under `extensions_url`. A construct with no
  openEHR form is refused with `422` naming the element, and every attribute
  with no core FHIR element travels in an extension under
  `https://ferrobridge.eu/fhir/StructureDefinition/` (#1933).

### Changed

- The crates move to `ferrohealth-smart` 0.19. `ferrobridge-term` 0.6.0 takes smart's `EndpointSection` and `OutboundClient` from the 0.19 line in `Client::from_endpoint`, so a dependant on smart 0.19 passes its own types. `ferrobridge-validator` 0.6.0, `ferrobridge-hl7v2` 0.9.0 and `eehrxf` 0.7.0 follow `ferrobridge-term` 0.6. The server takes `ihe-atna` and `ehds-logging` 0.13.0, and the operator console takes `ferrohealth-session` 0.14.0, the releases on the same smart line (#1897).
- A model mapping that slots an archetype into an `ARCHETYPE_SLOT` the template keeps open and fills with no such archetype is now ignored with the `fc-excluded-template-node` warning, as FHIRconnect `model-mappings.adoc` §Mapping 0..0 fields ignores a mapping that is not part of the template. It was refused as `fc-unknown-template-node`. A path whose archetype no open slot there admits is still refused. `openehr-mapping-core` exposes the template's open slots as `WebTemplateIndex::open_slots` (#1907).
- The crates move to `ferrohealth-smart` 0.20, which takes the issuers `check_role_issuers` reads as `SecretUrl` and masks the issuer `ConfigError::RoleIssuer` names. `ferrobridge-term` 0.7.0 takes smart's `EndpointSection` and `OutboundClient` from the 0.20 line in `Client::from_endpoint`, so a dependant on smart 0.20 passes its own types. `ferrobridge-validator` 0.7.0, `ferrobridge-hl7v2` 0.10.0 and `eehrxf` 0.8.0 follow `ferrobridge-term` 0.7. The server takes `ihe-atna` and `ehds-logging` 0.14.0, and the operator console takes `ferrohealth-session` 0.15.0, the releases on the same smart line (#1914).
- The workspace moves to the `openehr-*` crates 0.1.1, on the first line FerroEHR publishes under the Cargo SemVer rules. The published crates whose public API names openEHR types move to their next minor: `openehr-mapping-core` 0.2.0, `fhirconnect` 0.3.0 and `eehrxf` 0.9.0 take `openehr-base`, `openehr-rm`, `openehr-its`, `openehr-sdt`, `openehr-am` and `openehr-term` from the 0.1 line, and `ferrobridge-hl7v2` 0.11.0 follows `fhirconnect` 0.3. A dependant moves its own `openehr-*` requirements to `"0.1"` with them, so its lockfile holds one copy of each and passes its own openEHR types to these crates (#1919).
- The crates move to `ferrohealth-smart` 0.21, which chooses the issuer a SMART discovery document describes by one shared rule and adds the optional `described_issuer` key to `AuthSection`. `ferrobridge-term` 0.8.0 takes smart's `EndpointSection` and `OutboundClient` from the 0.21 line in `Client::from_endpoint`, so a dependant on smart 0.21 passes its own types. `ferrobridge-validator` 0.8.0, `ferrobridge-hl7v2` 0.12.0 and `eehrxf` 0.10.0 follow `ferrobridge-term` 0.8. The server takes `ihe-atna` and `ehds-logging` 0.15.0, and the operator console takes `ferrohealth-session` 0.16.0, the releases on the same smart line (#1925).
- The crates move to `ferrohealth-smart` 0.22, where `DpopSection` no longer carries `external_url` and a product builds its DPoP proof check from its own public URL; the bridge sets no `[auth.dpop]`, so no configuration key changes. `ferrobridge-term` 0.9.0 takes smart's `EndpointSection` and `OutboundClient` from the 0.22 line in `Client::from_endpoint`, so a dependant on smart 0.22 passes its own types. `ferrobridge-validator` 0.9.0, `ferrobridge-hl7v2` 0.13.0 and `eehrxf` 0.11.0 follow `ferrobridge-term` 0.9. The server takes `ihe-atna` and `ehds-logging` 0.16.0, and the operator console takes `ferrohealth-session` 0.17.0, the releases on the same smart line (#1927).
- Breaking: a Basic user's scopes and roles move out of `[[auth.basic.users]]`, which holds the credential alone (`user`, `password_hash`, `password_hash_file`), into the bridge's own `[basic_grants.<user-id>]` table with `scopes` and `roles`. A `scopes` or `roles` key in `[[auth.basic.users]]` now refuses the start as an unknown key, and so does a `[basic_grants]` table naming a user `[[auth.basic.users]]` does not list. Upgrade: move each user's `scopes` and `roles` lines into a `[basic_grants.<user>]` table named by its `user` (#1929).
- The crates move to `ferrohealth-smart` 0.24, where the caller classification asks each issuer's standing source; the bridge keeps its client lists in `[auth]`, the default source, so no further configuration key changes. `ferrobridge-term` 0.10.0 takes smart's `EndpointSection` and `OutboundClient` from the 0.24 line in `Client::from_endpoint`, so a dependant on smart 0.24 passes its own types. `ferrobridge-validator` 0.10.0, `ferrobridge-hl7v2` 0.14.0 and `eehrxf` 0.12.0 follow `ferrobridge-term` 0.10. The server takes `ihe-atna` and `ehds-logging` 0.18.0, and the operator console takes `ferrohealth-session` 0.19.0, the releases on the same smart line (#1929).
- The workspace moves to the `openehr-*` crates 0.2.0, whose `openehr-rm` carries the draft access control package behind its `draft` feature, which the access directive exchange reads. The published crates whose public API names openEHR types move to their next minor: `openehr-mapping-core` 0.3.0, `fhirconnect` 0.4.0 and `eehrxf` 0.13.0 take the `openehr-*` crates from the 0.2 line, and `ferrobridge-hl7v2` 0.15.0 follows `fhirconnect` 0.4. A dependant moves its own `openehr-*` requirements to `"0.2"` with them, so its lockfile holds one copy of each and passes its own openEHR types to these crates (#1933).
- Breaking: the server keeps an overload bound always: `[server] max_concurrent_requests` is 256 by default, where unset left the server unbounded, so past 256 requests in flight a request is answered `503` with `Retry-After` and the health routes are never refused. A deployment that relied on no bound sets the ceiling it wants (FerroHEALTH/FerroEHR#5743) (#1939).
- The crates move to `ferrohealth-smart` 0.26 and `ferrohealth-server` 0.10. `ferrobridge-term` 0.11.0 takes smart's `EndpointSection` and `OutboundClient` from the 0.26 line in `Client::from_endpoint`, so a dependant on smart 0.26 passes its own types. `ferrobridge-validator` 0.11.0, `ferrobridge-hl7v2` 0.16.0 and `eehrxf` 0.14.0 follow `ferrobridge-term` 0.11. The server takes `ihe-atna` and `ehds-logging` 0.21.0, and the operator console takes `ferrohealth-session` 0.21.0, the releases on the same smart line, so one smart, one server and one telemetry link (#1939).

### Fixed

- `ferrobridge config check` no longer prints the password of an issuer written with userinfo (`https://user:password@…`) in `[[auth.attributes]]`, `[[auth.federation]]`, `[[auth.party]]` or `auth.scopeless_subjects`: it renders as `https://***@…`, as `[[auth.issuer]]` already did. `ferrohealth-smart` 0.19 holds the issuer of every configuration table as a `SecretUrl` (#1897).
- `fhirconnect` reads a path that names a single `EVENT` the Web Template collapsed into its `OBSERVATION` as that event, a structure, now that `openehr-sdt` 0.1.1 keeps the event's `time` leaf at the event's path. Before, such a path resolved to the `DV_DATE_TIME` leaf, so a mapping anchored at the event was refused as `fc-unpaired-types` and its children below the event as `fc-unknown-template-node` (#1919).
- The server and the operator console move to ferrohealth-telemetry 0.5, ferrohealth-server 0.9 and ferrohealth-usage-report 0.5, whose subscriber installs its own bridge from the `log` crate in place of `tracing-log`'s `LogTracer`. Under a console filter that lets a target through above its default level, such as `info,ferrohealth_smart=debug`, a dependency's `log::log_enabled!` check no longer drops the next event on its thread, which lost the request line of a request that ran such a check (FerroHEALTH/FerroSYS#388). `ferrobridge-term` 0.10.1 takes ferrohealth-config 0.4.5, and `ferrobridge-validator` 0.10.1, `ferrobridge-hl7v2` 0.15.1 and `eehrxf` 0.13.1 follow it (#1936).

## [0.0.24] - 2026-11-11

The family on `ferrohealth-smart` 0.18, and the EU documents. The bridge and
its crates move to smart 0.18 (`ferrobridge-term` 0.5.0), so `config check`
and every other rendering of the bridge's and the console's configuration
show an issuer or a sign-in URL written with userinfo masked, never its
password. `eehrxf` names a document's custodian; the imaging and discharge
projects declare in their `OperationOutcome` what a received report holds and
they do not carry; the imaging report carries its performing organization,
and `Document::studies` names its studies. `fhirconnect` writes one
alternative of a FHIR choice element at a time, unfolds a recursive slot as
deep as the template does, and skips a reference of another type. The HL7 v2
face answers `AE` when the CDR refuses a contribution for its content and
names its facility and composer by identifiers with their issuer, and the
quickstart `compose.yaml` a release attaches carries its checksum. The
bridge and console images are distroless static with no OpenSSL package, so
the OpenSSL 3.5.7 advisory of 2026-11-10 does not reach them. Each breaking
crate change below names what a consumer changes.

### Added

- `eehrxf` 0.3.1: `Document::with_custodian` adds an `Organization` and
  names it the document's `Composition.custodian` in every form. In the
  imaging report it takes the place of the first `Organization` author,
  which the form drops for the report's performers, so a gateway can name
  the member it read the report at and leave no unreferenced entry (#1819).
- `eehrxf`: mapping a received discharge report with the `HDR` project
  declares in its `OperationOutcome` each section none of whose entries
  the project carries, such as the hospital course, and each element of a
  carried entry that the composition does not hold, such as
  `Condition.severity` and `verificationStatus`. Each is an `incomplete`
  warning at the element's FHIRPath. The composition's original content
  still keeps every one of them (#1820).
- `eehrxf`: mapping a received imaging report with the `IMAGING` project
  declares in its `OperationOutcome` each section none of whose entries the
  project carries, such as the order, history and procedure sections, and
  each element of the report or its study that the composition does not
  hold, such as the performing organization (`DiagnosticReport.performer`)
  and a study note. Each is an `incomplete` warning at the element's
  FHIRPath. The composition's original content still keeps every one of
  them (#1827).
- `eehrxf`: the `IMAGING` project carries the organization that performed an
  imaging report. A received `DiagnosticReport.performer` naming an
  `Organization` is written into the Imaging service slot of
  `OBSERVATION.imaging_exam_result.v1` as a `CLUSTER.organisation.v1` (its
  name and identifiers), and a served report names that organisation as its
  performer, an `organization-eu-core`. A performer that is no
  `Organization` is still declared not carried. FerroBRIDGE's imaging report
  template fills the slot, so a CDR that stores these reports needs the
  template's new revision (#1878).
- `eehrxf` 0.6.4: `Document::studies` (feature `imaging`) returns the
  `fullUrl` of each `ImagingStudy` the document holds, in the order the
  entries were added. A writer whose mapping run added an imaging study
  lists it in the `imagingstudy` section of `CompositionEuImaging`
  without searching the run's `Bundle` again (#1887).

### Changed

- In a slotted model whose `fhirConfig.structureDefinition` names no
  resource (a `BackboneElement` or a data type), `$resource` now names the
  FHIR element the slot hands over, the root of the model's own type
  (`basics/Variables.adoc`), as `$archetype` names the slotted archetype;
  `$fhirRoot` is unchanged. A `reference` whose `with.fhir` names a choice
  that admits `Reference` now writes that alternative
  (`medication[x]` gives `medicationReference`), and only a choice that
  admits no `Reference` is refused as `fc-reference-into-choice` (#1546).
- FHIRconnect and OMOCL now match a written openEHR path against a template by one segment rule, `openehr_mapping_core::index::matching::segment_matches`, which the Web Template index already used. A segment that writes no node id names every node of its attribute. A name or a position is compared only when both the mapping and the template carry one. A descendant step names no template segment. Before this change, FHIRconnect matched a segment without a node id only to a template segment without one, and OMOCL compared no names. The ITS-REST client of the server answers a found template as the foundation's `TemplateSource`, so the workspace has one template source type (#1711).
- The crates move to `ferrohealth-smart` 0.17. `ferrobridge-term` 0.4.0 takes smart's `EndpointSection` and `OutboundClient` from the 0.17 line in `Client::from_endpoint`, so a dependant on smart 0.17 passes its own types. `ferrobridge-validator` 0.4.0, `ferrobridge-hl7v2` 0.6.0 and `eehrxf` 0.4.0 follow `ferrobridge-term` 0.4. The server takes `ihe-atna` and `ehds-logging` 0.11.0, and the operator console takes `ferrohealth-session` 0.11.0, the releases on the same smart line (#1840).
- Every published crate declares the third-party crates its public API names in `[package.metadata.ferrohealth] public-dependencies`, and a move of one of them to another compatibility line takes the crate's next minor, as a move of a family crate does (`serde_json` and `serde` in `fhir-types` and `openehr-mapping-core`, `jiff` in `fhir-search`, `tokio` in `ferrobridge-hl7v2`, and the rest the declarations list). `eehrxf` 0.4.3, `ferrobridge-fhirpath` 0.1.136, `ferrobridge-hl7v2` 0.6.2, `ferrobridge-term` 0.4.1, `ferrobridge-validator` 0.4.1, `fhir-search` 0.1.131, `fhir-types` 0.1.131, `fhirconnect` 0.1.253 and `openehr-mapping-core` 0.1.153 carry the declaration (#1851).
- The quickstart `compose.yaml` each release attaches now carries its
  `.sha256sum`, CI refuses a host path it would read from the repository,
  and the README and the book download it with `curl -fsSLO` from the
  latest release and name Docker Compose 2.23.1 or newer (#1874).
- The crates move to `ferrohealth-smart` 0.18. `ferrobridge-term` 0.5.0 takes smart's `EndpointSection` and `OutboundClient` from the 0.18 line in `Client::from_endpoint`, so a dependant on smart 0.18 passes its own types. `ferrobridge-validator` 0.5.0, `ferrobridge-hl7v2` 0.8.0 and `eehrxf` 0.6.0 follow `ferrobridge-term` 0.5. The server takes `ihe-atna` and `ehds-logging` 0.12.0, and the operator console takes `ferrohealth-session` 0.12.0, the releases on the same smart line (#1880).
- `fhirconnect`: going into openEHR, a `reference` mapping skips a reference
  whose target is a resource of another type than its `resourceType`, and
  records no read for it, where it refused the whole run before. A repeating
  reference that admits several target types, such as R4
  `DiagnosticReport.performer`, now maps the targets of its type and leaves
  the others to the caller's accounting. FHIRconnect 1.0.0 is silent on such
  a target; this is FerroBRIDGE's own design, recorded in
  `docs/architecture.md`. A reference that resolves to nothing is still a
  declared skip, and the openEHR-to-FHIR direction is unchanged (#1888).

### Fixed

- `fhirconnect` writes one alternative of a FHIR choice element at a time: a
  mapping that writes `value.as(Coding)` after another wrote the element's
  `valueCodeableConcept` replaces it, so a produced resource no longer carries
  two `value[x]` members, which FHIR R4 forbids (formats.html §Choice). The
  KDS case extension `KDS_fall_problem_diagnose` of the FHIRconnect mapping
  library now runs verbatim against the published `KDS_Fall_einfach`
  template, and the library passes 21 of 129 (#1546).
- An HL7 v2 composition names its health care facility and its composer by identifiers that carry their issuer, so a CDR that checks the facilities and the professional of the bridge's relay client (FerroEHR 5.7.0) admits it. A facility's namespace id (HD.1) is issued by the new `[hl7v2] facility_identifier_issuer`, a universal id (HD.2) by its type (HD.3), and an ordering facility's identifier (XON.10) by its assigning authority (XON.6). The clinician's id (XCN.1) is a composer identifier issued by its assigning authority (XCN.9) and typed by XCN.13, and a device sender's device id one issued by its `device_identifier_issuer`. In `fhirconnect` 0.1.251, `Defaults::with_composer_identifiers` writes a default composer with its identifiers whole as `composer|raw` (#1826).
- A write no caller made (an HL7 v2 message, a request on an open surface) that reaches the CDR under the bridge's own `[cdr.credentials.oauth]` grant names the grant's client id as `AUDIT_DETAILS.committer` instead of the bridge's system id, so FerroEHR 5.7.0, which writes the committer of a system caller itself, accepts it (#1828).
- The HL7 v2 face answers `AE` when the CDR refuses a message's contribution for its content (`400` or `422`), and `AR` only when the CDR fails or refuses the bridge's credentials, so a sender no longer resends a message the CDR will always refuse (HL7 v2.5.1 §2.9.2.2). The face judges the status the CDR answered, which the FHIR facade's status table may render as a `500` or `502` of its own (#1829).
- The READMEs of `eehrxf`, `ferrobridge-term`, `ferrobridge-validator` and
  `ferrobridge-hl7v2` name the patch to require on the line each crate is on;
  they named the line before the last minor step (#1859).
- A `manual` entry that writes free text (a `value` and no `defining_code`)
  at a `DV_CODED_TEXT` node whose value set is open writes a `DV_TEXT`
  there, which FLAT carries under `|other` (Simplified Formats, Open
  Value-Sets), and an `openehrCondition` reading that node with an empty tail
  compares its text; the run refused the entry with a decode error before.
  At a node whose value set is closed the entry is refused at load with the
  new `fc-closed-value-set`. `fhirconnect` moves to 0.2: a consumer that
  matches `ResolveCode` exhaustively adds an arm for
  `ResolveCode::ClosedValueSet`; `eehrxf` moves to 0.5 and
  `ferrobridge-hl7v2` to 0.7 with it. `ResolvedNode::list_open` in
  `openehr-mapping-core` reads the Web Template's `listOpen` (#1861).
- `fhirconnect` evaluates an `openehrCondition` with `operator: type` against
  the class of the data value its attribute holds, the value of an
  `ELEMENT` included, as `basics/Conditions.adoc` §openehrCondition writes
  it. It tested the node's declared class, so an `onsetDateTime` of the
  library's adverse reaction risk model went into openEHR and was lost
  coming out (#1864).
- `eehrxf`: a mapping compiled from files (`Mapping::compile`,
  `Mapping::compile_template`) now declares what the shipped project that
  compiles its contexts declares, as `Mapping::compile_project` does. A
  gateway that writes the shipped `IMAGING` files to disk and compiles them
  now tells the sender that a received report's performing organization
  (`DiagnosticReport.performer`) is not carried; before, such a mapping
  declared none of the project's elements. `Mapping::accounting` still
  replaces the list (#1875).
- `ferrobridge config check` no longer prints the password of an issuer written with userinfo (`https://user:password@…`), in `[[auth.issuer]]` or in an onward table: it renders as `https://***@…`, as every endpoint URL already did. `ferrohealth-smart` 0.18 holds every configured issuer identifier as a `SecretUrl` (#1880).
- `fhirconnect` unfolds a slot that re-enters an archetype its chain
  already holds as deep as the template instantiates it: at the first level
  the template does not nest the archetype, the method is left out with no
  refusal, where it refused `fc-unknown-template-node` and `fc-slot-depth`.
  A node the template lacks at a level it does instantiate is still refused.
  FHIRconnect v1.0.0 is silent on recursive slots (#1882), so this is
  FerroBRIDGE's own rule. The EEHRxF lab analyte extension of the
  FHIRconnect mapping library now runs verbatim (#1883).
- `ferrobridge-console config check` and every other rendering of the console's configuration
  show an `[oidc]` issuer, `redirect_uri` or `post_logout_redirect_uri`
  written with userinfo as `https://***@…`, never its password. The console
  moves to `ferrohealth-session` 0.13, which holds the three URLs as
  `SecretUrl` (#1891).

## [0.0.23] - 2026-11-10

The request under its person, and the family endpoint. Each facade caller
reaches the CDR through the onward issuer of its kind, the CDR derives the
committer from the exchanged token, a machine caller is named as the
originating system, and a write to a party under a binding key is refused.
The bridge moves to `ferrohealth-smart` 0.16, `ferrohealth-config` 0.4,
`ferrohealth-server` 0.8 and FerroAUDIT 0.10: every span of time and amount
of data is a `Duration` or `ByteSize`, every outbound lane (`[cdr]`,
`[terminology]`, `[audit]`, `[fhir_outbound]`) takes its server as one
`endpoint` table with its TLS, and traces and metrics go to an OpenTelemetry
collector. These configuration changes break: each entry below carries its
upgrade step, and `config check` names the key to move. The HL7 v2 face
serves MLLP over TLS with client certificates, and its compositions name the
facility, the clinician and the `FEEDER_AUDIT` of the message.
`ferrobridge-hl7v2` 0.5.0 carries the v2-to-FHIR maps generated from the
guide, writes messages and writes a `Patient` back as a PID;
`ferrobridge-term` 0.3.0 speaks FHIR R5 and R6 with one feature per release;
the new `fhir-search` crate holds the FHIR search value grammar; and the
published crates follow Cargo SemVer. Each breaking crate change names what a
consumer changes.

### Added

- The FHIR facade carries a patient onto the CDR through an onward issuer of
  `kind = "patients"`, and each `[[cdr.onward]]` table adds a `persons`,
  `federation` or `patients` issuer beside `[cdr.credentials.onward]`, so
  every caller is exchanged at the issuer of its kind. Two issuers of one
  kind refuse the start (#1636).
- A composition the facade commits for a machine caller names the caller's
  client as the originating system (`feeder_audit.originating_system_audit.system_id`)
  and the bridge as the feeder system (`feeder_system_audit.system_id`).
  `fhirconnect` gains `Origin::with_originating_system` for it (#1637).
- `[cdr.credentials.onward]` refuses the start when `[cdr.credentials.oauth]`
  names neither `resource` nor `scope`, so the bridge's own token, which a
  machine's request reaches the CDR under, is asked for the CDR alone (#1637).
- `[facade] binding_identifier_issuers`: a create, update or delete of a party
  resource whose `PERSON` carries a binding key, an identifier of one of the
  listed issuers, is refused with `403 forbidden` before the bridge writes to
  the CDR. A professional bound to a login is provisioned through the CDR's
  SCIM service, never through the facade (#1640).
- An HL7 v2 message's compositions name their health care facility, read
  from PV1-3.4, PV1-39, ORC-21 and MSH-4 in that order, or name it as the
  originating system's location when they have no `EVENT_CONTEXT`. With
  `[[hl7v2.senders]]` set, a facility no sender names is answered `AE` naming
  it, and nothing is committed. The performing organisation (OBX-23) is
  recorded as the originating system's provider. `fhirconnect` gains
  `Defaults::with_facility`, `Origin::with_location` and `with_provider` (#1665).
- An HL7 v2 message's compositions name the clinician the message names as
  their composer, from the first of EVN-5, OBX-16, ORC-12 and OBR-16, with
  its identifier. A message carrying a result that names no clinician is
  answered `AE`. A sender declared `origin = "device"` with its
  `device_identifier_issuer` in `[[hl7v2.senders]]` commits its results as
  acts of the device: the composer names the equipment (OBX-18), and the
  device is the originating system. `fhirconnect` gains
  `Defaults::with_composer_id` (#1666).
- `fhirconnect` compiles an openEHR path that steps through a `List`
  attribute of the reference model, such as `DV_TEXT.mappings` or
  `DV_ORDERED.other_reference_ranges`, as an occurrence axis inside the
  node's value: a mapping anchored on the list takes one element per input
  occurrence, its children name the attributes of that element
  (`meaning`, `range/lower`), and the run reads and writes each element in
  both directions. A path that ends on a list with no child to fill an
  element is still refused at load as `fc-uncarried-tail`. The range of a
  `REFERENCE_RANGE<DV_QUANTITY>` reads as `DV_INTERVAL<DV_QUANTITY>`, the
  type the openEHR RM gives it. `OpenehrTarget::new` and
  `OpenehrTarget::with_element_tail` are no longer `const`, and
  `OpenehrTarget::lists` and `ListAxis` are new (#1694).
- The `eehrxf` laboratory mapping carries a result's typed reference ranges
  both ways: a received `Observation.referenceRange` with a `type` becomes
  one `other_reference_ranges` entry of the result's quantity, its `meaning`
  from the `type`, and is no longer declared lost, and each entry is served
  back as a `referenceRange` with that `type` (#1694).
- A FHIRconnect `link` whose FHIR side is the resource an enclosing
  `reference` mapping entered (`$fhirRoot` inside it, the shape of the
  published KDS `KDS_composition.yml` extensions) now runs in both
  directions. Going into openEHR the entered resource is handed to the
  `LinkedCompositions` seam under the literal it was entered by, with no
  second fetch; going out the link target becomes the reference the
  enclosing mapping writes, and no copy of the resource is created, declared
  as `SkipReason::LinkedResource` (`skipped-linked-resource` in the facade's
  loss log). Any other `link` side is refused when the program compiles, as
  `fc-link-side`, naming file and line, where it was refused on the first
  run before. `fhirconnect` adds `resolve::program::mapping::LinkSide`,
  `ResolveCode::LinkSide`, `EngineError::LinkedTwice` and
  `SkipReason::LinkedResource`; a consumer that matches one of those enums
  exhaustively adds the variant (#1695).
- A `fhirconnect` run out of openEHR declares each archetype element the
  composition holds at the mapped occurrence that no mapping reads, as the new
  `Loss::Unread` warning naming the element's node id and openEHR path, so a
  served resource never drops recorded content with no trace. An element a
  `manual` entry carries through its `openehrCondition` counts as read, and an
  element a skipped mapping already names is declared once (#1701).
- The `eehrxf` discharge report mapping serves a problem's severity, date of
  resolution and diagnostic certainty (`provisional` or `confirmed`), a
  procedure's reasons, outcome and complications, and a discharge medicine's
  route and order start in its one `dosageInstruction` (#1701).
- The `eehrxf` imaging mapping serves each imaging diagnosis as a
  `DiagnosticReport.conclusionCode` and receives one back, and a served
  imaging report declares the findings, the differential diagnoses, the
  comparison findings, the clinical summary, the recommendations and the
  comments the composition records (#1700) (#1701).
- `ferrobridge-hl7v2` composes any HL7 v2 message: `write::Writer` joins
  `write::value` segments, fields, repetitions, components and subcomponents
  in the message's delimiters, escapes each value of its own by HL7 v2.9
  chapter 2 §2.7.1 (the truncation character as `\P\` among them), echoes a
  field read in the same delimiters as the message wrote it, and
  `Writer::compose` checks the message against the structure the
  `hl7v2-types` tables define for the type and version its MSH declares and
  encodes it in the character set MSH-18 names. `write::header::Msh` writes
  an originated header, and `ack::Header::reply` and `ack::Header::msa` the
  header and MSA of any reply. `ack::render` is built on the writer, and an
  `ack::Error` converts to its `ERR` segment (#1715).
- `map::single::segment` maps one placed segment to one resource through its
  segment map, outside a message `Bundle` (a PID to the `Patient` a FHIR
  source would send), with the same outcomes and the resources its `(Type)`
  rows create beside it (#1716).
- A shipped supplement of `datatype-xpn-to-string` writes XPN.1 through
  `$value` where the guide writes `$this`, a target its notation does not
  define, so PID-6 maps to the mother's maiden name extension (#1728) (#1716).
- `ferrobridge-hl7v2` writes a FHIR R4 resource back as a v2 segment through
  the same v2-to-FHIR maps (`map::inverse::segment`), a `Patient` as a PID,
  returned as a `write::value::Segment`. The guide maps v2 to FHIR only, so
  the inverse follows rules of our own over its rows, stated in the module
  documentation; every element it does not write back, a table value no map
  translates back and one that translates back to several codes are typed,
  counted `inverse::Outcome`s, never a guess. Five shipped FHIR-to-v2 table
  maps name one code where the guide's maps, reversed, give several
  (administrative-gender, name-use, address-use, address-type and
  contact-point-system). `parse::structure::segment_of` gives a segment's
  table as a structure of a version places it, and `map::convert::temporal`
  converts a FHIR date or time back to its v2 form (#1716).
- `ferrobridge-term` speaks FHIR R5 and the R6 ballot (6.0.0-ballot5) beside STU3, R4 and R4B, each request written and each answer read through that release's generated `fhir-types` contract, so the `$translate` renames (`sourceCode`, `targetSystem`, `sourceSystem`, `sourceVersion`) and `match.relationship` come from the generated tables. It also sends `CodeSystem/$validate-code`, the instance-level forms, an inline `ValueSet` to `$expand`, and the inputs `activeOnly`, `excludeNested`, `displayLanguage` and `conceptMapVersion`; invokes an operation in the `GET` form where every input is primitive (`Config::with_form`); sends any request through `Client::send`; and writes and reads requests without its transport (`invocation::Invocation::new`, `invocation::answer`) for a caller that sends through its own (#1717).
- The `fhir-search` crate, the one FHIR R4 search value grammar
  (search.html §3.1.1.4) the FerroHEALTH FHIR servers read search values
  with: the split at unescaped `,`, `|` and `$`, `unescape` refusing an
  escape of any other character, `escape`, the four token forms and
  `:of-type`, the default, `:contains` and `:exact` string matches with the
  fold they compare, the nine prefixes, and the date to any precision with
  the range its precision implies, its instants in a caller's zone and the
  recommended `ap` margin. The facade reads its search values through it, so
  a token with more than one unescaped `|`, an unknown letter prefix and a
  year `0000` are refused as the grammar says, a date with more than nine
  fraction digits is read exactly, and a date in the year 9999 is read with a
  range open at the end of the calendar (#1718).
- `ferrobridge-term` sends a whole authored `ValueSet` as the `valueSet`
  input of `ValueSet/$expand` (`request::ValueSetSource::Authored`), with its
  enumerated concepts, imported value sets, excludes and `compose.inactive`,
  in every release it speaks, and refuses one the release cannot read with
  `Error::AuthoredValueSet` before sending. `invocation::expand_answer` reads
  an `$expand` answer without the request that asked for it (#1735).
- `ferrobridge-hl7v2` 0.1.207 composes a v2 message against its structure
  as an integration profile constrains it: `Writer::with_profile` takes a
  `parse::profile::Profile`, whose constraints set the minimum cardinality
  of named structure nodes, and the crate ships `IHE_ITI_21`, which makes
  the QRI of the ITI-21 RSP^K22 optional (IHE ITI TF-2 §3.21.4.2.2, Table
  3.21-6) where the v2.5 `RSP_K21` requires it. Breaking:
  `parse::grouping::group` takes the profile as a third argument; pass
  `&Profile::BASE` for the base structure (#1746).
- `fhir-types` has one resources feature per release: `stu3-resources`,
  `r4-resources`, `r4b-resources`, `r5-resources` and `r6-resources`. Each
  turns on every resource of that release alone, while `resources` still
  turns on every resource of each enabled release. `fhirconnect`,
  `ferrobridge-hl7v2`, `eehrxf`, `ferrobridge-fhirpath`,
  `ferrobridge-validator` and the bridge now ask only for the releases whose
  resources they use. A build that adds a release for terminology alone, as
  `ferrobridge-term` does with STU3 and R4B, then compiles none of that
  release's resources (#1754).
- `ferrobridge-hl7v2`'s `write::value::Segment` returns its fields
  (`fields`, `field(position)`) and sets one (`set(position, field)`), so a
  consumer can fill a field no map writes back, such as PID-1 or a PID-3
  from its own identifier domains, in a segment `map::inverse::segment`
  returns (#1766).
- The bridge and the operator console export their traces and metrics to an
  OpenTelemetry collector under `[telemetry.otlp]`, dialing an `https://`
  collector through the platform verifier with the trust roots, client
  identity and minimum version of `[telemetry.otlp.tls]` (#1795).

### Changed

- Under `[cdr.credentials.onward]` the facade lets the CDR derive the
  committer from the exchanged token: a single write sends no
  `openehr-audit-details` header, and a transaction's CONTRIBUTION carries
  the placeholder committer, a `PARTY_IDENTIFIED` whose one `DV_IDENTIFIER`
  names the token's `iss` and `sub`, in its `audit` and every version's
  `commit_audit` (#1635).
- The HL7 v2 face serves MLLP over TLS and requires a client certificate
  that chains to `[hl7v2.tls] client_ca_file`. Each `[[hl7v2.senders]]`
  entry names the `certificate_subject` its certificate carries, and a
  message is accepted only on a connection whose certificate names the
  sender its MSH-4 names; otherwise it is answered `AR`. The bridge refuses
  to start without `[hl7v2.tls]` `certificate_file`, `key_file` and
  `client_ca_file`, without a sender, or with a sender that names no
  `certificate_subject`. Upgrade step: issue each sender a client
  certificate, add its DNS name as `certificate_subject`, and configure
  `[hl7v2.tls]`. `ferrobridge-hl7v2` gains `mllp::listener::serve_tls`,
  `mllp::tls` and `Connection::certificate` (#1638).
- An HL7 v2 message's compositions name the sending application (MSH-3) as
  the originating system and the bridge as the feeder system in
  `FEEDER_AUDIT`, record the placer and filler numbers (ORC-2, ORC-3, OBR-2,
  OBR-3) as `originating_system_item_ids`, and move the message control id
  (MSH-10) to `feeder_system_item_ids`. `fhirconnect` gains
  `Origin::with_originating_items` and `with_feeder_items` for it (#1664).
- `fhirconnect`: `Defaults` and `ComposerId` move to
  `fhirconnect::engine::traverse::defaults`. A consumer imports
  `fhirconnect::engine::traverse::defaults::Defaults` and
  `fhirconnect::engine::traverse::defaults::ComposerId` in place of the
  `engine::traverse` paths, which no longer resolve (#1673).
- The `eehrxf` patient summary project (`mappings::EPS`) has one root context,
  `ferrobridge_eu_eps.context`, which maps the composition to a
  `composition-eu-eps` and enters each section through the sub-context its
  section path names (FHIRconnect 1.0.0 sub-contexts). A medication action
  under the medication summary section is now a `MedicationStatement-eu-eps`
  of the medication summary, and one under the immunisations section stays an
  immunisation. This breaks the project's API: `EPS.contexts()` names the
  root alone, `ferrobridge_eu_eps_medication.context` and
  `ferrobridge_eu_eps_immunization.context` are `scope: sub` and are no
  longer compiled on their own, and a document takes the run with
  `Document::with_mapped_composition` (#1696).
- `Document::with_mapped_section` takes one section of a run whose context
  wrote the `Composition`: the entries that section names, and each
  `Provenance` narrowed to them. A document assembled one section at a time
  takes only what it assembles from each run (#1696).
- `openehr_mapping_core::index::WebTemplateIndex::example_composition` builds
  the example with `openehr_sdt::flat::example::example_composition` at the
  `medium` detail level, falling back to `required`, gives it the output
  form's deterministic `uid` and validates it against the template. The
  method takes no `now` argument any more, so a caller drops it, and an
  example names the `uid` `openehr-sdt` derives from the template id
  (`<uuid>::example.server::1`) and that crate's synthetic values. The
  operator API's `GET /operator/templates/{id}/example` answers the same
  example (#1705).
- `openehr_mapping_core::index::WebTemplateIndex::build_party` and
  `accept_party` validate the party with
  `openehr_sdt::rm_instance::validate_party` (the template, the RM
  invariants and the RM-mandated openEHR terminology), as a composition is
  validated, and refuse one that breaks them with the new
  `PartyError::Unvalidated`, which carries the validation's messages. The
  FHIR facade answers a served party its template refuses with a `502`, and
  `$toopenehr` refuses a mapped party that does not validate. A consumer
  that matches `PartyError` exhaustively adds the variant (#1706).
- `openehr-mapping-core` reads, names and amends a node instance, and `omocl` follows a hop, through the `openehr-sdt` `Navigator` the `WebTemplateIndex` now holds (`WebTemplateIndex::navigator`), so an instance whose runtime name differs from the name its template path spells is reached where that name is redundant, and an OPT2-inlined archetype root is matched by the identifier the template records. `fhirconnect` writes a manual entry's text through `openehr_rm::v1_2::paths::write::set_at_path`, and a path it cannot write is the refusal `EngineError::TailWrite` (#1707).
- `openehr-mapping-core`, `fhirconnect` and `eehrxf` read the operational-template facts of a node (the embedded template id, the archetype's term definitions, the ordinal options), the FLAT key of an RM attribute and the relative path between two nodes from `openehr-sdt` instead of walking the OPT 1.4 themselves. An archetype root below an OPT 1.4 `T_COMPLEX_OBJECT` now answers its embedded template and terms in the index, as it already did in `eehrxf`. Breaking for a crate consumer: `eehrxf::terminology::local::TermDefinitions::from_template` returns a `Result` (a template that builds no Web Template is `TermDefinitionsError::Build`); `fhirconnect::engine::rm::ENTRY_TIMES` loses its key column and `family_of` takes the owning class and answers an `Option`; `openehr_mapping_core::index::paths::relative` no longer returns `MalformedAqlPath` (#1708).
- `fhirconnect` and `openehr-mapping-core` read a generic RM type name (`DV_INTERVAL<DV_QUANTITY>`) and the class an attribute holds below it through `openehr_rm::v1_2::typing` (`RmType`, `base_name`, `attribute_type`) instead of splitting the name by hand. Breaking for a crate consumer: `fhirconnect::resolve::derive::base_class` is gone (use `openehr_rm::v1_2::typing::base_name`), and `derive::type_argument` answers an `RmType` (#1709).
- The facade's FHIR search builds its AQL as the `openehr-query` AST and prints it with the crate's canonical printer, which spaces WHERE comparisons and writes only the parentheses precedence needs. `openehr-mapping-core` names a built composition's `rm_version` from `openehr_rm::Generation::earliest_for_composition` instead of its own check of one `GENERIC_ENTRY` difference, so a composition no RM release decodes (a `GENERIC_ENTRY` over an `ITEM_SINGLE`) is refused as `PathError::InvalidComposition` where it was named 1.2.0. The `openehr-*` crates move to 0.0.136 (#1710).
- The null flavours, the default
  `EVENT_CONTEXT.setting`, the version container of an `OBJECT_VERSION_ID`,
  the `ETag` entity tag, the ISO 8601 parts of a `DV_DURATION`, a `DV_TIME`
  and a visit's start and end, and the interface form of an archetype id are
  read through those crates. Breaking for a consumer of `fhirconnect`:
  `engine::lens::null_flavour::FLAVOURS` gives way to `fhir_default`, and
  `BRIDGE` pairs each code with an `openehr_term::codes::NullFlavour`;
  `engine::lens::duration::Component` gives way to
  `openehr_base`'s `DurationDesignator`; and
  `engine::identity::versioned_object_uid` returns a `String` (#1710).
- `$toopenehr` and the facade's writes give a `DV_CODED_TEXT` in the
  `openehr` terminology whose value the mapping filled from its code the
  concept's rubric from the openEHR terminology (`openehr-term`), in the
  template's default language, where it stood as the code before. The code
  still stands for a language or a code the terminology does not carry (#1710).
- The bridge and `ferrobridge-term` 0.1.148 take `ferrohealth-smart` 0.13.0,
  the operator console `ferrohealth-session` 0.7.0, and the server
  `ihe-atna` and `ehds-logging` 0.8.0, whose FHIR Feed bearer is on the same
  line, so the lock holds one `ferrohealth-smart`. The 0.13 line refuses a
  malformed JSON document without quoting it (GHSA-mhv7-3975-6xq3), and a
  refused token request keeps no part of the answer's body. `[cdr.credentials.onward]`
  and each `[[cdr.onward]]` table take `cache`: `false` holds no onward
  token, so every CDR call exchanges one at the issuer, with a warning at
  start, for a performance measurement and never for production. They also
  take `actor_assertion` (default `false`): `true` names the bridge's client
  as the actor of an exchange sent without an actor token, with an
  assertion signed by the `oauth` key. Under the `keycloak` profile, a
  Keycloak 26.8 impersonation token, which carries an RFC 8693 `act` claim,
  is admitted as delegated only when the issuer's `delegates` lists the
  impersonator. A product that hands its `TokenSource` to `ferrobridge-term`
  moves to `ferrohealth-smart` 0.13 with it (#1714).
- `ferrobridge-hl7v2` reads `\P\` as the truncation character a v2.7 or
  later MSH-2 declares, and refuses it only in a message that declares none
  (HL7 v2.9 chapter 2 §2.7.1). A field beyond the table of a segment whose
  last field is `varies` (QPD-3 "User Parameters (in successive fields)",
  RDT) is no longer counted as `extra-field`. `parse::Field::written` returns
  a field as the message wrote it, `parse::Location::components` the ERL
  components, and `parse::Delimiters::escape` escapes the truncation
  character. Breaking for a consumer: `ack::Header` holds `parse::Delimiters`
  (`Header::delimiters`), and a reply's trailing empty fields are left out
  up to the last field valued or echoed (#1715).
- `ferrobridge-term` 0.1.146 breaks its public API. The request types moved from `outcome` to `request`. `Validation.value_set_url` is `Validation.value_set` (a `request::Target`, built by `Validation::new`), `Expansion.value_set_url` is `Expansion.value_set` (a `request::ValueSetSource`), and `Subsumption.system` is `Subsumption.code_system`. `Request::Lookup` carries `display_language`, `Translation` carries `concept_map_version`, and `Expansion` and `Validation` carry the new inputs. On the answers, `ValidateOutcome::Valid` and `Invalid` both carry `display`, `outcome` and `details`, `TranslateOutcome::Translated` and `NoMatch` both carry `matches` and `used_maps`, `LookupOutcome::Found` carries `definition`, `Expanded` carries `parameters` and `unclosed`, and `Match` and `error::Issue` carry the further elements of the answer. Pattern matches that name every field and struct literals of these types change; `..` keeps a match compiling (#1717).
- The `openehr-*` crates move to 0.0.133. `openehr_mapping_core::template::TemplateSource::Opt2`
  gains `prohibited_attributes`, the attributes the template removed for
  `existence matches {0}` as `openehr_adl::opt::create_opt` reports them in
  its `RawOpt`, which the Web Template leaves out; a consumer that builds an
  `Opt2` source passes them, or an empty list for an OPT2 received without
  them, as the bridge does for an OPT2 the CDR serves (#1719).
- The `openehr-*` crates move to 0.0.135, and `openehr-mapping-core`,
  `fhirconnect` and `eehrxf` are released on it. An archetype id in a mapping
  path or a node predicate is compared in its interface form with its
  namespace, so a namespaced reference
  (`org.example::openEHR-EHR-EVALUATION.note.v1`) no longer matches a
  template root that carries the id without one: "a namespace is never a
  wildcard" (openEHR BASE `master07-referencing.adoc` §Referencing) (#1724).
- `fhir-search` 0.1.129 keeps `jiff` behind its default feature `jiff`.
  With `default-features = false` the escape, token, string, prefix and
  date grammar, the calendar check and the range a date's precision implies
  compile with no time library; `SearchDate::instants`, `approximate`,
  `Instants` and `first_day` need the feature. A consumer that reads
  tokens and escapes alone, such as `ihe-iti`'s PIXm and PDQm sides, turns
  it off (#1730).
- `ferrobridge-term` 0.1.147 breaks its public API: each FHIR release is a feature, `stu3`, `r4`, `r4b`, `r5` and `r6`, and the default is `stu3`, `r4` and `r4b`. A release whose feature is off has no `WireVersion` variant, so a client in it does not compile. A consumer that speaks R5 or the R6 ballot turns `r5` or `r6` on. `ferrobridge-validator` 0.1.153 enables `stu3` and `r4`, and `ferrobridge-hl7v2` 0.1.204 and `eehrxf` 0.1.186 enable `r4`. The bridge compiles the three releases its `[terminology] wire_version` accepts, so its release build no longer compiles every R5 and R6 resource, which ran the hosted runner out of memory (#1737).
- The published crates follow Cargo SemVer: a compatible change bumps the
  patch, and a breaking change bumps the minor while a crate is 0.x, judged
  by `cargo-semver-checks` on every pull request, in the merge queue and in
  the release plan. Require a crate of the line by a caret range
  (`fhirconnect = "0.1"`) in place of an exact `=` pin; each crate's README
  states the range. `eehrxf`, `ferrobridge-fhirpath`, `ferrobridge-hl7v2`,
  `ferrobridge-term`, `ferrobridge-validator`, `fhir-search`, `fhir-types`,
  `fhirconnect`, `hl7v2-types` and `openehr-mapping-core` move one patch for
  the README section (#1745).
- `fhirconnect` 0.1.246 puts the FHIRconnect language (`model`, `resolve`,
  `engine`, `operations`) behind a default `mapping` feature. With
  `default-features = false` the crate is the FHIR path model (`tree`) over
  `fhir-types`, with no openEHR crate and no `jsonschema`. A consumer that
  turns default features off and uses the language adds
  `features = ["mapping"]` (#1750).
- `ferrobridge-term` 0.1.152 puts its HTTP client (`reqwest`, the retry
  budget, the credentials and the token provider) behind a default `client`
  feature, composed with the per-release features; `smart` implies it. With
  `default-features = false` the crate keeps the request, concept and outcome
  types and the transport-free writers and readers. A consumer that turns
  default features off and calls a server adds `features = ["client"]` (#1750).
- `SECURITY.md`, the post-market record and the book's CRA user information
  name `security@cadasto.com` as the email route for a vulnerability report,
  in place of `info@cadasto.com`, which stays the manufacturer's general
  address and the address for licensing and other business questions (#1772).
- Breaking for a `ferrobridge-hl7v2` consumer (0.2.0): the v2-to-FHIR
  message, segment and data type maps are generated into the crate at build
  time from the pinned `hl7.fhir.uv.v2mappings` 1.0.0 package, with
  FerroBRIDGE's structure corrections as generator inputs, and
  `map::maps::Maps::corrected()` (or `Maps::guide()`, the guide alone)
  replaces `Corpus`. Every table value is translated by
  `ConceptMap/$translate` on a terminology server: `map::map`,
  `map::single::segment` and `map::inverse::segment` take an
  `Option<&ferrobridge_term::client::Client>`, and the `map` feature carries
  the client. A table map's `TableGroup` names its source and target systems
  only (#1775).
- FerroBRIDGE's value maps for the HL7 v2 face (the corrected copy of
  `table-hl70202-to-contact-point-system` as
  `table-hl70202-equipment-to-contact-point-system`, the added
  `table-hl70202-to-contact-point-use` and the FHIR-to-v2 maps the PID
  inverse uses) ship as the FHIR package `terminology/hl7v2-values/`, each
  under an id of its own and a url of `https://ferrobridge.eu/fhir/v2mappings/`. Load it into the
  terminology server beside the guide's package; the HL7 v2 face page of the
  book says how (#1775).
- Every span of time and amount of data in the bridge's and the console's
  configuration is a family `Duration` (`"30s"`, `"5min"`) or `ByteSize`
  (`"1MiB"`), and its key names no unit. `[server]` takes the
  `ferrohealth-server` 0.7 keys: `request_timeout`, `header_read_timeout`,
  `idle_timeout`, `body_limit`, `drain_delay`, `shutdown_timeout`,
  `retry_after`, `compression_min_size` and `tls.reload_interval`. The
  bridge's own keys follow: `[cdr]`, `[terminology]`, `[fhir_outbound]` and
  `[facade.references]` `timeout`; `[cdr.retry]` and `[terminology.retry]`
  `initial_backoff` and `max_backoff`; `[hl7v2]` `idle_timeout`,
  `frame_timeout` and `frame_limit`; `[change_feed]` `poll_interval`,
  `backoff` and `max_backoff`; `[events]` `confirm_timeout`; `[audit]`
  `max_size` and `write_timeout`; and the console's
  `[bridge] timeout`. A file or an environment that sets an old key is
  refused as an unknown key; rewrite it in the new form (#1795).
- `ferrobridge-term` 0.2.0 builds on `ferrohealth-smart` 0.15, whose
  `TokenSource` its `smart` feature takes, so a consumer requires
  `ferrobridge-term = "0.2"` and moves to `ferrohealth-smart` 0.15 in the
  same change. `ferrobridge-validator` 0.2.0, `eehrxf` 0.2.0 and
  `ferrobridge-hl7v2` 0.4.0 take the minor step with it, since each requires
  `ferrobridge-term` exactly (#1795).
- The `[auth]`, `[<lane>.credentials]` and console `[oidc]` and `[session]`
  tables take the keys of `ferrohealth-smart` 0.15 and
  `ferrohealth-session` 0.9: every span of time is a `Duration` with no unit
  in its key (`clock_skew`, `jwks_max_age`, `jwks_refresh_interval`,
  `timeout`, `introspection.cache_max_age`, `[auth.basic] cache_ttl`,
  `refresh_margin`, `previous_key_overlap`, `sign_in_timeout`,
  `idle_timeout`, `absolute_timeout`, and `max_onward_lifetime` such as
  `"1h"`), and the outbound TLS of each is one `tls` table
  (`trust_roots_file`, `client_identity_file` or `client_identity`,
  `min_version`) in place of `ca_file`, `client_certificate_file` and
  `client_key_file`. The old keys are refused as unknown keys (#1795).
- The HL7 v2 value package keeps its FHIR manifest as
  `terminology/hl7v2-values/fhir-package.json`, and
  `scripts/terminology/pack-hl7v2-values.sh` packs it into the FHIR package
  tarball with `package/package.json`, which is the form you load into the
  terminology server. A file named `package.json` in the source tree was read
  as an npm manifest whose FHIR package dependencies npm resolves to other
  projects. A committed guard now refuses such a manifest (#1797).
- `[audit]` takes its Audit Record Repository as one `endpoint` table,
  `url`, `timeout`, `connect_timeout`, `retry`, `tls` and `credentials`,
  sent through `ihe-atna` 0.10's FHIR Feed over `ferrohealth-smart`'s
  outbound client. `retry` is the tries of one delivery, and its
  `max_backoff` the wait between two rounds; the lane-level `base_url`,
  `timeout`, `retry_max` and `credentials` are gone (#1809).
- `[fhir_outbound]` takes its endpoint as one `endpoint` table, `url`,
  `timeout`, `connect_timeout`, `retry`, `tls` and `credentials`, sent
  through `ferrohealth-smart`'s outbound client: a delivery that got no
  answer or a `5xx` is tried again as `retry` allows, an `https` endpoint
  behind a private root or asking for a client certificate is reached with
  the identity and roots `tls` names, and the lane-level `base_url`,
  `timeout` and `credentials` are gone (#1809).
- `ferrobridge-term` 0.3.0 builds on `ferrohealth-smart` 0.16. Behind the `smart`
  feature, `Client::from_endpoint` builds a client from a product's
  `[<lane>.endpoint]` table (smart's `EndpointSection`) through smart's
  `OutboundClient`: the table's timeouts, no redirect, the TLS the product's
  `TlsBuilder` builds, the retry, and the credential (HTTP Basic, or the
  client credentials token renewed once on a `401`).
  `Client::with_http` is removed: a consumer that handed in its own
  `reqwest` client for mutual TLS or private roots names them in the
  table's `tls` and builds through `from_endpoint`. `Credentials::Header`
  carries an `Authorization` value as it stands, and `Error::Endpoint` is the
  outbound client's refusal of the table (#1809).
- `ferrobridge-validator` 0.3.0, `eehrxf` 0.3.0 and `ferrobridge-hl7v2`
  0.5.0 take the minor step with `ferrobridge-term` 0.3.0, which each
  requires exactly (#1809).
- `[cdr]` and `[terminology]` take their server as one `endpoint` table,
  `url`, `timeout`, `connect_timeout`, `retry`, `tls` and `credentials`,
  the family's outbound endpoint table, beside each lane's own keys
  (`demographic` and `onward`; `wire_version` and `display_fallback`). The
  CDR's engine and the terminology client speak the TLS `endpoint.tls`
  names, so a CDR or a terminology server behind a private root, or one that
  asks for a client certificate, is reached. The lane-level `base_url`,
  `timeout`, `retry` and `credentials` are gone, and the environment
  follows (`FERROBRIDGE__CDR__ENDPOINT__URL`) (#1810).

### Removed

- The `[hl7v2]` keys `concept_maps` and `supplements`: the bridge carries the
  v2-to-FHIR structure maps and reads no ConceptMap directory, and the
  configuration refuses either key as unknown. The operator API's
  `GET /operator/hl7v2/concept-maps` document drops its `directory` and
  `supplements` members, and the console's HL7 v2 settings and ConceptMaps
  tab drop them too (#1775).
- From `ferrobridge-hl7v2`: `Corpus` with `Corpus::load`, `Corpus::shipped`
  and `Corpus::supplement`, `map::translate::Translator` with its offline
  translator, `map::guide`, `map::supplement`, and the `shipped-maps` and
  `terminology-server` features (#1775).

### Fixed

- A debug build of `eehrxf` builds an operational template from the CKM
  archetypes, compiles the EU MPD and EPS projects and maps them on a
  thread with the default 2 MiB stack, so a consumer no longer needs a
  larger stack for it. The overflow was in the `openehr-lang` lexer, which
  0.0.130, the pinned version, fixes (FerroHEALTH/FerroEHR#4961) (#1526).
- `eehrxf::document::Document::with_mapped_composition` keeps the
  `emptyReason` a mapping run writes on a section, in the new
  `MappedSection::empty_reason` field, and `MappedSection::into_section`
  carries it into the document, which writes the concept as the run wrote
  it (a code of `list-empty-reason`, or LOINC `LA4720-4`, which
  `SectionEmptyReasonEuImaging` also includes). Before, the reason was
  dropped and the document refused the empty section. A consumer that
  writes a `MappedSection` literal adds the field, and
  `Section::empty_because` is no longer a `const fn` (#1626).
- A FHIRconnect `hierarchy.split` whose node lies outside the repeating
  anchor of the file it is slotted from no longer takes that anchor's
  instance for the repeating nodes above it: each group creates the next
  free element under the instances those nodes are bound to. Coming out of
  openEHR, a mapping whose node sits below two or more repeating nodes its
  parent does not bind reads every instance of each, where it read only the
  first instance of all but the outermost (#1647).
- A FHIRconnect `openehrCondition` whose target lies outside the repeating
  node its mapping reads (a `targetRoot` under `$archetype/protocol`, say,
  on a mapping inside an event) reads the target's own instance coming out
  of openEHR instead of the input's instance at the same depth, so the
  condition no longer fails for every event past the first (#1648).
- A composition whose operational template prohibits its `context`
  (existence `0..0`, which RM `COMPOSITION.context` `0..1` allows) is built
  with no `EVENT_CONTEXT` and no context defaults, and the facility an HL7 v2
  message names goes to `feeder_audit.originating_system_audit.location`. The
  `openehr-*` crates move to 0.0.130, whose Web Template leaves `/context`
  out of such a template (#1689).
- A `fhirconnect` context refuses an extension's `overwrite` or `appendTo`
  that addresses a name two sibling methods share, as
  `fc-duplicate-method-name`, even when no slot of the context reaches the
  model the extension extends. Before, such an edit was refused or accepted
  depending on whether the context reached its model (#1702).
- A FHIR `Duration` whose value has a fraction in any unit but the seconds
  (`1.5 d`) is refused going into openEHR, where it was written as the
  duration `P1.5D`, which openEHR BASE does not admit. A visit start or end
  written in the ISO 8601 basic form is read, and a facade `If-Match` that
  names an openEHR version of a composition whose id is an upper-case UUID
  is compared in the spelling the CDR issued (#1710).
- A `DV_INTERVAL` a mapping writes bound by bound, such as the `range` of
  another reference range of a quantity, carries all four flags ITS-JSON
  requires (`lower_unbounded`, `upper_unbounded`, `lower_included`,
  `upper_included`): an absent bound is unbounded and not included, a present
  one bounded and included, and a flag a mapping wrote is kept (#1722).
- Every published crate of the line requires its workspace siblings exactly
  (`=X.Y.Z`), so a crate published from here always builds against the
  sibling it was released with. A range let `ferrobridge-validator` 0.1.151,
  already on crates.io, resolve `ferrobridge-term` 0.1.146, whose breaking
  change it never saw. `eehrxf`, `ferrobridge-fhirpath`,
  `ferrobridge-hl7v2`, `ferrobridge-term`, `ferrobridge-validator` and
  `fhirconnect` move one patch for the new requirements, and
  `crate-version-guard` refuses a caret or tilde between workspace crates (#1736).
- A FHIR identifier search through the demographic extension counts two parties whose `HIER_OBJECT_ID`s share a root and differ in their `extension` as two parties. The facade reads each party uid through `openehr-base`, naming a version by its `object_id` verbatim and any other uid whole, where it kept only the text before the first `::` (#1741).
- `ferrobridge-hl7v2`'s map writes an XTN-3 of `CP` as `ContactPoint.system`
  `phone` with `use` `mobile` (when XTN-2 is empty). Before, it wrote
  `system` `mobile`, which the required R4 binding of `ContactPoint.system`
  does not allow. The fix ships as supplements over the guide's
  `table-hl70202-to-contact-point-system` and `datatype-xtn-to-contactpoint` (#1762).
- `ferrobridge-hl7v2`'s map writes the guide's data-absent-reason `unknown`
  on `ContactPoint.system` for an XTN with neither XTN-3 nor XTN-4, so the
  `ContactPoint` keeps R4's `cpt-2`. The inverse reads a primitive's
  extensions under its `_name` member, so that `ContactPoint` writes back
  with nothing left over (#1763).
- `ferrobridge-hl7v2`'s `map::inverse::segment` returns a `Send` future, so
  it can run inside a task on a multi-threaded tokio runtime (#1769).
- `fhirconnect` 0.1.249 converts a composition out of openEHR when a mapping
  reads a value its node does not hold and a later mapping writes the same
  repeating FHIR element. The empty mapping took the first instance, so the
  run refused with an occurrence gap: a KDS vital status composition with a
  composer and no health care facility did not convert to an `Observation` (#1781).
- Breaking for a `ferrobridge-hl7v2` consumer (0.3.0): `parse::profile::Profile`
  gains `repetitions`, the fields whose repetition a profile sets, and
  `IHE_ITI_21` lets QPD-3 repeat in `QBP_Q21` and `RSP_K21` of v2.5, as
  IHE ITI TF-2 §3.21.4.1.2.3 makes it ("one or more repetitions", one per
  query parameter). A writer `with_profile(&IHE_ITI_21)` therefore composes an
  RSP^K22 that echoes a query with two parameters instead of refusing it with
  an `ExtraRepetition` at QPD-3. QPD-2 keeps its one repetition (#1805).

### Security

Shipped with functional changes because: FerroBRIDGE has refused a Basic user holding a `system/` scope at start-up since the change that moved it to `ferrohealth-smart` 0.9.0, so no FerroBRIDGE build is exposed to GHSA-jhg2-jwjp-hq74 and there is no security update to separate from the other changes this release carries.

- A Basic user of `[[auth.basic.users]]` holding a `system/` scope is
  refused by `ferrohealth-smart` 0.9.1 (GHSA-jhg2-jwjp-hq74, CWE-269,
  CWE-863), which names the user and the scope, and a Basic caller never
  carries a `system/` scope at request time. The bridge's own start-up
  check for the same rule is removed in its favour. Upgrade step: give each
  Basic user the `user/` scopes a person holds, and move each machine on
  Basic to a client credentials client (RFC 6749 §4.4) of a `machines` or
  `persons` issuer (#1641).
- The bridge takes `ferrohealth-smart` 0.13.1 (GHSA-5qm7-v4fw-p2v9): a
  refusal from an issuer's key set, discovery or token introspection
  endpoint no longer keeps the upstream response body in its error, so no
  body reaches a log line. Introspection keeps only the bounded RFC 6749
  §5.2 `error` code (#1798).

## [0.0.22] - 2026-11-06

Callers by kind, and each request under its person. The bridge moves to
`ferrohealth-smart` 0.9.0 with `ferrohealth-session` 0.3.0 and FerroAUDIT
0.4.0: every trusted issuer is an `[[auth.issuer]]` table that names its
`kind` and profile, a Basic credential is always a person's, and the audit
line names the caller's kind. With `[cdr.credentials.onward]`, each facade
request reaches the CDR under a token exchanged for the person who made it.
The configuration changes break: each entry below carries its upgrade step,
and `config check` names the key to move. `ferrobridge-term` 0.1.143
requires `ferrohealth-smart` 0.9.0, so a consumer moves both in one change,
and the crates that require it follow. `eehrxf` maps discharge and imaging
reports between openEHR and HL7 Europe, receives both, and refuses a
document whose sections break its composition profile's section rules, and
`ferrobridge-validator` holds a dependency of another FHIR release, which
adds a `ResolveError` variant. A FHIRconnect mapping below a repeating
anchor may name a node outside it.

### Added

- `eehrxf` maps discharge reports between openEHR and HL7 Europe Hospital
  Discharge Report 1.0.0 through the shipped `HDR` project (features
  `openehr` and `discharge`), over FerroBRIDGE's discharge report template,
  a transfer of care summary over published CKM archetypes. The composition
  maps to `composition-eu-hdr`, its context to the `encounter-eu-hdr` of the
  stay, and each problem or diagnosis, procedure and medication order of its
  three sections to a `condition-eu-core`, `procedure-eu-core` or
  `medicationRequest-eu-core` entry of the section of the same name, with
  one `Provenance` per run. `Document::with_mapped_composition` takes the
  run into a `bundle-eu-hdr`, answering each mapped section placed in the
  form's slot as a `MappedSection`, and `Mapping::to_openehr` maps a
  received discharge report into one composition of the template.
  `scripts/vendor/ckm-discharge.sh` vendors the three archetypes the
  template adds to the CKM medication set (#1325).
- `eehrxf` receives a discharge report: with the `discharge` feature,
  `ReceivedDocument::category` names `Category::Discharge` for a document
  whose `Composition.type` carries LOINC `34105-7`, the code
  `composition-eu-hdr` of HL7 Europe Hospital Discharge Report 1.0.0 fixes,
  and `Category::profiles` names `bundle-eu-hdr` and `composition-eu-hdr`
  for `ReceivedDocument::check` (#1325).
- `eehrxf` maps an imaging report between openEHR and the HL7 Europe Imaging Report 1.0.0-ballot document. The new `IMAGING` project (feature `imaging` with `openehr`) maps `OBSERVATION.imaging_exam_result.v1` to `DiagnosticReportEuImaging` and the `ImagingStudyEuImaging` it references, over FerroBRIDGE's ADL 2 imaging report template of published CKM archetypes. The testkit vendors the archetype through `scripts/vendor/ckm-imaging.sh`, and the EHDS readiness matrix lists both profiles (#1326).
- `eehrxf` receives an imaging report: `ReceivedDocument::category` names the imaging category from the `Medical-Imaging` coding of `Composition.category`, which `CompositionEuImaging` requires while it leaves `Composition.type` open, and `Category::profiles` holds the document to `BundleReportEuImaging` and `CompositionEuImaging` of HL7 Europe Imaging Report 1.0.0-ballot. The new `Category::document_category` names the coding. A reference that names its target by `identifier` alone, with no `type`, is now admitted at an element whose R4 target types are listed and include no `Patient`, `Group` or `Resource`, such as the accession number the guide writes in `ImagingStudy.basedOn` (#1326).
- `ferrobridge-validator` holds a dependency of another FHIR release, such as the FHIR 5.0.0 `xtehr.eu.ehds.models` that HL7 Europe Hospital Discharge Report 1.0.0 depends on, instead of refusing the package set: the package satisfies the dependency, its resources are never read, its own dependencies are not required, and a canonical only it defines is refused with the new `ResolveError::OtherRelease`. `Package::fhir_versions`, `PackageSet::other_releases` and the `Release::FHIR_VERSION` and `Release::CORE_PACKAGE` constants are new. `ResolveError` gains a variant, so a consumer that matches it exhaustively adds an arm. HDR 1.0.0, `hl7.terminology.r4` 7.4.0 and `xtehr.eu.ehds.models` 1.0.0 join the profile package pins, and a received discharge report validates through `ReceivedDocument::validate` (#1600).
- `[cdr.credentials.onward]`: each FHIR facade request reaches the CDR under
  the person who made it. The bridge exchanges the caller's access token per
  request for a token of the CDR's issuer that names the same person, through
  OAuth 2.0 Token Exchange (RFC 8693, `audience` under the Keycloak profile)
  or the Entra ID on-behalf-of JWT bearer grant (RFC 7523), and checks the
  issued token's issuer, audience, lifetime, actor and person before it uses
  it. The token is cached under the caller's token and the target within its
  expiry. A machine keeps the bridge's own client credentials token; a
  patient, another party's organisation, a guest or a Basic user is refused
  with `403`. A failed exchange fails the request with the token endpoint's
  `400` or `403`, a `401` with the claims challenge for `interaction_required`,
  or a `502`, and the bridge's own token is never sent in its place (#1582).

### Changed

- `eehrxf`: the `Composition` of every document `Document::into_bundle`
  writes now claims its form's `Composition` profile in `meta.profile`, so a
  received document selects the FHIRconnect context that maps its
  composition (#1325).
- Every trusted authorization server is an `[[auth.issuer]]` table that
  requires `kind` (`persons`, `patients`, `machines` or `federation`) and
  holds every issuer setting itself: `audience`, `algorithms`,
  `clock_skew_seconds`, the `jwks_*` keys, `timeout_ms`, `mode` with its
  `[auth.issuer.introspection]` table, and `role_claims`. Each table takes a
  `profile` (`rfc9068` by default, `entra`, `keycloak`, `okta` or `nl`) with
  any profile key set over it, and a person's token of a `persons` issuer is
  admitted only through a client listed in `first_party_clients` or
  `delegates`. An issuer with `mode = "introspection"` now sits beside
  issuers checked by their key sets. Upgrade step: write each issuer as an
  `[[auth.issuer]]` table with its `kind`, move every section-level issuer key
  onto each table it held for, list the clients your people sign in with
  (the operator console's included) in `first_party_clients`, and under the
  `keycloak` preset list each service account's `sub` in
  `app_only = [{ subjects = [...] }]`. `config check` names the key to move (#1585).
- `[auth] scopeless_subjects` entries are tables `{ issuer, sub }` and admit
  a machine's token alone. Upgrade step: rewrite each string entry, bare or
  `<issuer>#<sub>`, as a table naming its issuer (#1585).
- The audit line of every facade and operator request carries three fields
  more: the caller's `kind` (`person`, `patient`, `system`, `delegated` and
  the other kinds of `ferrohealth-smart`), and `binding` and `party`, which
  read `-` while the bridge binds no party. Upgrade step: a log pipeline that
  holds the field set adds the three (#1585).
- The quickstart `compose.yaml` mounts `./config` at `/etc/ferrobridge`
  read-only and passes `FERROBRIDGE_CONFIG` through, so the `[[auth.issuer]]`
  tables live in `config/ferrobridge.toml`; it no longer passes
  `FERROBRIDGE__AUTH__ISSUER` and `FERROBRIDGE__AUTH__AUDIENCE`. The operator
  console's Server and access tab counts the issuers and drops the Audience
  row, which is now each issuer's (#1585).
- A Basic credential of `[[auth.basic.users]]` is always a person's, never a
  machine's, and a Basic user listing a `system/` scope refuses the start,
  naming the user. Upgrade step: give each machine on Basic, such as an ETL
  client, a client credentials client (RFC 6749 §4.4) of a `machines` or
  `persons` issuer the section trusts, with the `system/` scopes it needs,
  and keep on Basic only people, with `user/` scopes or the operator scope (#1585).
- The bridge moves to `ferrohealth-smart` 0.9.0, with `ferrohealth-session`
  0.3.0 for the operator console, `ihe-atna` and `ehds-logging` 0.4.0 for
  the access-record lane, `ferrohealth-server` 0.5.1 and FerroUI 0.6.7, so
  one copy of `ferrohealth-smart` builds into each binary. The access record
  carries no party binding, actor chain or representation of the bridge's
  own. `ferrobridge-term` 0.1.143 requires `ferrohealth-smart` 0.9.0 behind
  its `smart` feature, and `smart::SmartToken` takes the 0.9.0 token
  source: a consumer moves `ferrohealth-smart` to 0.9.0 and pins
  `ferrobridge-term = "=0.1.143"` in one change (#1585).
- The `eehrxf` `IMAGING` project maps `ImagingStudy.modality` and
  `ImagingStudy.started` from the imaging examination result's event, where
  the archetype holds them, and no longer accounts for them as losses: the
  study's reference sits below the event and reaches the protocol outside it
  for the identifier, the status and the description (#1612).
- `eehrxf::document::Document::into_bundle` holds the sections to the
  section invariants of each HL7 Europe composition profile and refuses a
  document that breaks one: a patient summary section of `sectionProblems`,
  `sectionAllergies` or `sectionMedications` with no entry and no empty
  reason (`composition-eu-eps` `ips-comp-1`), an imaging report section with
  neither (`CompositionEuImaging` `eu-imaging-composition-1`), each with the
  new `DocumentError::Unreasoned` naming the section, and a discharge report
  with neither a discharge summary nor a hospital course section
  (`composition-eu-hdr` `cmp-hdr-2`), with the new `DocumentError::Absent`.
  The new `Form::rules` field lists a form's `SectionRule`s, so a consumer
  that writes a `Form` literal adds it; one that assembles such a document
  gives each empty section an `EmptyReason` with `Section::empty_because` (#1620).
- `eehrxf::document::Document::into_bundle` refuses a patient summary or an
  imaging report that lacks a section slice its composition profile
  requires (`min = 1` on `sectionProblems`, `sectionAllergies`,
  `sectionMedications`, `sectionProceduresHx` and `sectionMedicalDevices`
  of `composition-eu-eps`, and on `imagingstudy`, `order`, `history` and
  `procedure` of `CompositionEuImaging`), with the new
  `DocumentError::Lacking` naming the slice and the new
  `SectionRule::Required` (#1625).

### Removed

- The flat `[auth] issuer = "…"` form, the section-level issuer settings
  (`audience`, `algorithms`, `clock_skew_seconds`, `jwks_max_age_seconds`,
  `jwks_refresh_interval_seconds`, `jwks_file`, `timeout_ms`, `mode`,
  `introspection`, `role_claims`), and `token_profile` at either level. Each
  fails `config check` naming its replacement. Upgrade step: write an
  `[[auth.issuer]]` table with its `kind` and move each key onto it; in place
  of `token_profile = "jwt"`, select a `profile` or set `token_types`,
  `required_claims` and the classification keys on the issuer table (#1585).

### Fixed

- A FHIRconnect mapping below a `followedBy` anchored at a repeating node can
  name a node outside that anchor, by `../` or by an absolute `$archetype`
  path, and inside a `reference` placed there: the FLAT build no longer
  refuses it with an occurrence count mismatch, and the node keeps the
  instance of only the repeating nodes it lies below (#1612).
- `ferrobridge-validator`: an `Attachment.url` that resolves to an entry of a
  document Bundle, by its `fullUrl` or relative to the holding entry's base,
  now counts as a reference to that entry for the R4 documents.html §3.3.1
  rule that a document holds only what its Composition references directly
  or indirectly. A url that names no entry marks nothing. This is our reading
  where the page is not explicit. The HL7 Europe Imaging Report
  semi-structured example, whose PDF Binary is named only by
  `DiagnosticReport.presentedForm.url`, now validates (#1614).
- `ferrobridge-validator`: a dependency named by a patch range (`4.2.x`) is
  no longer satisfied by a pre-release (`4.2.5-comment`) unless the range
  names that label (`4.2.x-comment`), and the patch must be numeric. The
  rule is the one `scripts/vendor/profile-packages.sh` pins a range by (#1615).
- An `onward` table under `[terminology.credentials]`, `[audit.credentials]`
  or `[fhir_outbound.credentials]` refuses the start, and so does
  `[cdr.credentials.onward]` on a server whose `[auth]` is off. Before, the
  table loaded and was ignored (#1582).

### Security

Shipped with functional changes because: the GHSA-pfgx-xq28-2629 fix reaches the bridge through `ferrohealth-smart`, and the 0.9.0 move this release makes for FerroEHR's `ferrobridge-term` replaces the very `scopeless_subjects` and `role_claims` shapes the 0.8.9 fix introduced, so a security-only patch would ship a configuration form the next release refuses; RUSTSEC-2026-0440 affects no shipped artefact (the VEX statement below records why).

- RUSTSEC-2026-0440 (`astral-tokio-tar` is unmaintained, with no patched
  version) does not affect FerroBRIDGE: `testcontainers` reaches the crate only
  in the test harness, and the server binary, the `ferrobridge` image and the `ferrobridge-console` image do not contain it.
  `deny.toml` accepts the advisory until a `testcontainers` release drops
  the crate (`security/vex/rust-advisories.openvex.json`) (#1575).
- `[auth] scopeless_subjects` and `role_claims` hold per issuer, through
  `ferrohealth-smart` 0.8.9 (GHSA-pfgx-xq28-2629, CWE-863, CWE-639). Before
  it, beside several `[[auth.issuer]]` tables both lists applied to every
  trusted issuer's tokens: a token from any of them whose `sub` was listed
  got system-wide access without a scope, and any of them could assert
  roles. In this release each `scopeless_subjects` entry is a table
  `{ issuer, sub }` and each issuer's `role_claims` sits on its own
  `[[auth.issuer]]` table, so both hold for one issuer alone; an entry naming
  an issuer the section does not trust refuses the start. Upgrade step: the
  `[auth]` steps under Changed and Removed (#1586).

## [0.0.21] - 2026-11-05

A correctness release on the way to the whole FHIRconnect mapping library.
A template over a specialised ADL 1.4 composition archetype carries one
`context`, so a mapping that names `$composition/context` resolves against
it, and the compiler refuses at load the mappings that before failed only
on their first run. Three changes break a consumer: `fhirconnect` 0.1.223
refuses at load a mapping whose types no data-type page pairs
(`fc-unpaired-types`) and a `reference` into a choice element the path does
not type (`fc-reference-into-choice`), so a mapping set that loaded before
can be refused now; `FhirKind` and `FhirValue` gain an `Instant` variant,
which an exhaustive match adds; and `eehrxf` 0.1.158, `fhirconnect`
0.1.223, `openehr-mapping-core` 0.1.143 and `ferrobridge-hl7v2` 0.1.182
require `openehr-*` 0.0.129, so a consumer that pins the `openehr-*` crates
moves them together. The crate line moves one patch per change, a breaking
one included, so a consumer pins it exactly. Passing the whole mapping
library (#1546) and the issues that wait on an upstream publication moved
to v0.0.22.

### Fixed

- A template over an ADL 1.4 composition archetype that specialises another, as `openEHR-EHR-COMPOSITION.report-result.v1` specialises `report.v1`, carries one `/context` node, so a mapping that names `$composition/context` resolves against it. Before, the operational template held the composition's `context` twice and every such mapping was refused with `fc-ambiguous-template-node`. The `openehr-*` crates move from 0.0.128 to 0.0.129, which carries the fix, so the next `eehrxf`, `fhirconnect`, `openehr-mapping-core` and `ferrobridge-hl7v2` publish requires `openehr-* ^0.0.129` (#1549).
- `fhirconnect`: the compiler refuses at load, naming file and line, an untyped mapping whose openEHR class and FHIR type no page of the data-type chapter pairs (`fc-unpaired-types`), a data value mapped onto a resource root (the same code), and a `reference` written into a choice element whose type the path does not name (`fc-reference-into-choice`). Each failed only on the first run that carried the element before. `instant` now pairs with `DV_DATE_TIME`, our own decision where `DV_DATE_TIME.adoc` lists no `instant`: going into openEHR it is total, and going out of openEHR a `DV_DATE_TIME` that is not a valid `instant` is refused with `LensError::NotAnInstant`, naming the part it lacks (`InstantShortfall`). `FhirKind` and `FhirValue` gain an `Instant` variant, which a consumer matching them exhaustively adds (#1566).

## [0.0.20] - 2026-11-05

Two steps toward the whole FHIRconnect mapping library. A composition model
can start a context compiled against an ADL 2 operational template, read
through the lineage of the template root, and a `slotArchetype` may name a
model already on its slot chain, as the library's medication cluster does.
The `eehrxf` laboratory project lists its composition context beside the
laboratory result. Two calls break: `fhirconnect` 0.1.221 renames
`EngineError::SlotCycle` to `EngineError::SlotDepth` (and the diagnostic
`fc-slot-cycle` to `fc-slot-depth`), and in `eehrxf` 0.1.156
`Mapping::compile_project(&LABORATORY)` compiles both contexts, so a consumer
narrows the project with `LABORATORY.with_context(..)` first. The crate line
moves one patch per change, a breaking one included, so a consumer pins it
exactly.

### Added

- `fhirconnect` and `openehr-mapping-core`: a composition model (`COMPOSITION.report.v1.Condition` and its kin) can be the `start` of a context compiled against an ADL 2 operational template. The template root carries every archetype its lineage names (AOM2 §3.6.4, §3.6.6), which `WebTemplateIndex` keeps from the OPT2's `parent_archetype_id`, or from `WebTemplateIndex::with_root_lineage` when the caller holds the template source and the OPT states no parent. `WebTemplateIndex::root_lineage` reads it. An OPT2 that states no parent and is given no lineage still refuses a composition start as an unresolved archetype root (#1550).

### Changed

- `eehrxf`: the laboratory mapping project lists `ferrobridge_eu_lab_composition.context` beside its laboratory result context, so `Project::with_context` compiles the `Composition-eu-lab` context from the embedded files. Both contexts map `KDS_Laborbericht`, so `Mapping::compile_project(&LABORATORY)` now compiles two programs, and a run that used it for the laboratory report narrows the project first: `LABORATORY.with_context("ferrobridge_eu_laboratory.context")` (#1544).
- `fhirconnect`: a `slotArchetype` may name a model already on its slot chain, as the mapping library's medication cluster does for its constituents. The compiler follows the recursion while the template carries a node, ends it where the template stops nesting the chain's archetype, and refuses a chain that enters one model more than `resolve::program::SLOT_DEPTH_LIMIT` (8) times or re-enters it at no deeper place. The diagnostic `fc-slot-cycle` is replaced by `fc-slot-depth`, and `EngineError::SlotCycle` by `EngineError::SlotDepth`, which carries the limit: a consumer that matches either changes to the new name (#1551).

## [0.0.19] - 2026-11-04

A family upkeep release. The server and the operator console move to
`ferrohealth-config` 0.2.8, `ferrohealth-server` 0.4.3 and
`ferrohealth-telemetry` 0.2.4, and both binaries run on the FerroSYS run
path, which answers help, the version, a usage error and a runtime that
cannot start as every FerroHEALTH binary does. The `eehrxf` EPS project lists
its immunisations context beside the medication summary. `eehrxf` 0.1.153
breaks one call: `Mapping::compile_project(&EPS)` compiles both contexts,
so a consumer narrows the project with `EPS.with_context(..)` first. The
crate line moves one patch per change, a breaking one included, so a
consumer pins it exactly.

### Changed

- `eehrxf`: the EPS mapping project lists `ferrobridge_eu_eps_immunization.context` beside its medication summary context, so `Project::with_context` compiles the immunisations from the embedded files. Both contexts map one template, so `Mapping::compile_project(&EPS)` now compiles two programs, and a run that used it for the medication summary narrows the project first: `EPS.with_context("ferrobridge_eu_eps_medication.context")` (#1531).
- The server and the operator console run on `ferrohealth-config` 0.2.8, `ferrohealth-server` 0.4.3 and `ferrohealth-telemetry` 0.2.4. A configuration refusal no longer echoes a value written unquoted, such as a secret set as a number, and a refusal inside an array of tables names its key with the element's index. The panic line of the log carries the server's request id of the request that panicked. The request span is named `{method} {route}` (#1537).

## [0.0.18] - 2026-11-04

A short release that closes the one-owner reshape. A FHIRconnect `manual`
entry that writes into openEHR records the reads of the FHIR elements it
names, so `eehrxf` no longer declares such an element lost. The `eehrxf`
imaging and discharge codings carry the displays the HL7 Europe EU Health
Data API package gives them, and one named context of an `eehrxf` mapping
project compiles alone. The operator console runs on `ferrohealth-session`
0.2.2. `eehrxf` 0.1.151 removes the public constant
`document::imaging::PRIORITY_CATEGORY`: a consumer uses
`category::PRIORITY_SYSTEM`, which holds the same URL. The crate line moves
one patch per change, a breaking one included, so a consumer pins it
exactly.

### Added

- `eehrxf`: `Project::with_context(name)` narrows a shipped mapping project to one of its context mappings, so `Mapping::compile_project` compiles that context alone from the embedded files and a run over a template two contexts map has one program to select (the MPD project's request and dispense). A name the project does not compile is refused with `mappings::UnknownContext` (#1527).

### Changed

- The operator console runs on `ferrohealth-session` 0.2.2. `[oidc] resolve` reaches the provider's host at a fixed address, and `[oidc.tls]` names the client certificate the console presents to its provider (RFC 8705 §2) and the lowest TLS version of that connection. `POST /logout` goes to the provider's end-session endpoint only when the ended session holds an ID Token, so a Basic sign-out returns to the console's signed-out page (#1521).

### Fixed

- `fhirconnect`: a `manual` entry that writes going into openEHR records a read of each FHIR element its paths name, at the occurrence its mapping binds, so `Outcome::reads` no longer leaves out an element a status table carried. An entry its `fhirCondition` refuses, or one that runs out of openEHR only, records none. `eehrxf` no longer declares such an element lost once a project accounts for it (#1518).
- `eehrxf`: the imaging form's `Medical-Imaging` priority category and the discharge report's `18842-5` section now carry the display the vendored HL7 Europe EU Health Data API 1.0.0-ballot gives them, and the imaging report category `85430-7` takes that guide's value-set display, `Diagnostic imaging report`, over an example's. `document::imaging::PRIORITY_CATEGORY` is removed: use `category::PRIORITY_SYSTEM`, the same URL. Five section codes no vendored HL7 Europe, MyHealth@EU or Xt-EHR material gives a display (`81338-6`, `57080-4`, `77599-9`, `48767-8`, `LP173421-1`) still carry none (#1523).

## [0.0.17] - 2026-11-04

The interoperability-component release. `eehrxf` feeds the patient
summary's medication summary from medication orders, so a patient whose
medicines a CDR records only as orders has them in the summary. It feeds the
immunisations from the medication actions the CKM vaccination list section
holds, placing each entry by the template section that records it, never by
its content (hazard I-03). Every coding of a document the component writes
now carries its `display`, read from the MyHealth@EU catalogue and the HL7
Europe guides, so a receiver with no terminology server can read it. The
prescription and dispense collections name each entry by `fullUrl`, and the
CI `fhir-validator` job holds them to HL7 Europe MPD 1.0.0. `$tofhir` maps no
resource from a composition that holds no occurrence of the context's start
archetype. The operator console moves to FerroUI 0.6.6 and draws a mapping
revision's changes as a line diff. The model layer FHIRconnect and OMOCL
share moves into `openehr-mapping-core`. The laboratory project carries a
received result's reference range and its order into openEHR and back, and
names each received element it carries nowhere. The `openehr-*` crates move
to 0.0.128, which accepts an ADL 2 template's sections of one archetype told
apart by name.

Four changes move a consumer's code. The published crates drop their
forwarding functions, and the longest modules are split by concern, which
moves public items to new paths (both listed under Changed). `fhirconnect`'s
`$tofhir` over a composition without the start archetype answers
`EngineError::NotApplicable` where it mapped one resource from the root.
The published crates require `openehr-* ^0.0.128`.

### Added

- `eehrxf::mapping::identified` names every entry of the `collection` Bundle
  a mapping run answers by the `fullUrl` `{base}/{type}/{id}`, giving the
  run's `Provenance` a free id, so the prescription or dispensation a system
  exchanges identifies each resource it holds (FHIR R4
  `Bundle.entry.fullUrl`). The CI `fhir-validator` job now runs HL7's FHIR
  Validator over the mapped MPD prescription and dispensation against
  `hl7.fhir.eu.mpd` 1.0.0 (#1321).
- `eehrxf` ships an HL7 Europe Patient Summary mapping project
  (`mappings::EPS`) over FerroBRIDGE's patient summary template, built from
  CKM archetypes. It maps each medication order of the template's medication
  summary section to a `MedicationStatement-eu-eps`, so a patient whose
  medicines a CDR records only as orders has them in the medication summary,
  and each medication action of its immunisations section to an
  `immunization-eu-core`. The patient summary crosswalk names these openEHR
  sources (`crosswalk::patient_summary::SOURCES`): an entry is placed by the
  template section that holds it, so a composition with a vaccine and a
  medicine puts each in its own section (#1323).
- `eehrxf`'s laboratory project carries a received result's reference range
  into the `normal_range` of its quantity and back out, and the order a
  report answers into the `KDS_Laborbericht` test request details by its
  identifier. A project now accounts for received elements
  (`Project::accounted`, `Mapping::accounting`): each received instance of
  one that the run carries into no structured element, such as a typed
  reference range or the order a result answers, is a `warning` issue in
  the composition's `OperationOutcome`. `ReceiveMappingError` gains
  `Original`. `fhirconnect` resolves a path below a polymorphic `ELEMENT`
  to the one value alternative whose class carries its tail, reads a bound
  below `normal_range` as the quantity's own class, and names the resource
  of each `Location` (`Location::resource`, `Type/id`) (#1481).

### Changed

- The published crates drop the functions that only forwarded to another,
  so a caller names the one that decides: `fhirconnect` takes the
  template pin in `resolve::select::select_by_profile`, the code in
  `engine::library::ratio::to_fhir` and `to_openehr`, and
  `resolve::derive::STRUCTURAL` in place of `is_structural`;
  `ferrobridge-hl7v2` takes the row's source in `map::condition::parse`
  and drops `parse::Component::text` for `subcomponent(1)`; `eehrxf` takes
  an optional template context in `terminology::transcode::transcode` and
  `transcode_with`, which replace `transcode_local` and
  `transcode_local_with`; `ferrobridge-validator` names the release in
  `set::PackageSet::load` and `new`, which replace `load_release` and
  `new_release`; `omop-cdm` takes the origin in `writer::CdmWriter::commit`,
  which replaces `commit_from`, and rebuilds an era through
  `derived::era`; the mapping sets and the registry are built with
  `Default` (#1415).
- `openehr-mapping-core` owns what FHIRconnect and OMOCL share at the model
  layer: `schema::SchemaError`, `schema::compile` and `schema::validate`
  (the draft-07 compilation of a mapping schema and the step that turns each
  schema error into a positioned diagnostic), `diagnostic::LanguageCodes`
  (a language crate's code set, converted into a `DiagnosticCode`),
  `diagnostic::render_admitted` and `loader::in_path_order`. `fhirconnect`
  and `omocl` drop their own `SchemaError` and the `Display` of their
  `ModelCode`, and implement `LanguageCodes` for their code sets; every
  diagnostic code, position and message stays as it was (#1416).
- The published crates' longest modules are split by concern, which moves
  their public items to new paths: `ferrobridge-hl7v2` serves and sends
  through `mllp::listener` (`serve`, `serve_with`, `Connection`, `Handler`,
  `Timeouts`) and `mllp::sender` (`send`, `SendTimeouts`, `SendError`);
  `fhirconnect` names `engine::rm::carried::{Carried, carried}`,
  `engine::seam::identity` (`IdentitySink`, `IdentityRequest`,
  `ResourceIdentity`, `ResourceRequest`, `DerivedIdentity`) and
  `engine::cell::withheld::{withheld, uncarried_code}`; `eehrxf` names
  `document::form` (`Slot`, `slot`, `Code`, `Companion`, `Kind`,
  `Authorship`, `Form`) and `document::section` (`Section`,
  `EmptyReason`) (#1423).
- The operator console moves to FerroUI 0.6.6, and its assets are served
  under `/ferrohealth-ui/0.6.6/`. A mapping-set revision's page draws each
  changed file as a line diff: every line with its numbers before and after,
  a removed line marked "−" and an added line "+", each with its word for a
  screen reader. It replaces the plain unified text of the code viewer. The
  table of the revision's changed files heads its key column "File" (#1501).

### Fixed

- `eehrxf`'s structural check (`receive::conform`) matches an occurrence of
  a choice element such as `effective[x]` to its type slice by the type its
  property names. It refused a conformant `effectivePeriod` under the closed
  type slicing of `MedicationStatement-eu-eps` before (#1323).
- `ferrobridge-fhirpath`: a `\u` escape in a string or delimited identifier
  takes four hexadecimal digits and no sign, as the FHIRPath N1 grammar's
  `UNICODE` rule writes it. `'\u+041'` reads as `u+041` (N1 §4.1.2: a
  backslash before a non-escape is dropped) where it read as `A`, and
  `unescape('json')` refuses `\u+041` (RFC 8259 §7) (#1425).
- `fhirconnect`'s `$tofhir` no longer maps a resource from the composition
  root when the composition holds no occurrence of the context's start
  archetype. That resource held only a context's constant mappings, for a
  record that is not there. The run now refuses as not applicable, as it does
  when the context's condition admits no occurrence (FHIRconnect 1.0.0
  `context-mappings.adoc` §Start, `rest-api.adoc` §$tofhir). `eehrxf`'s
  patient summary medication context drops the guard it carried against it (#1486).
- `eehrxf` writes a `display` on every coding of a document it assembles:
  `Composition.type`, each section's `code`, each section's empty reason and
  the LOINC categories of a form. A laboratory result's category, written by
  the shipped laboratory project, carries one too. Without these, a receiver
  with no terminology server refused the document. Each display comes from
  the vendored European material: the MyHealth@EU Master Value Sets
  Catalogue 9.1.0 first, then an HL7 Europe guide's value set or code
  system, then an English example of a guide, and FHIR R4
  `list-empty-reason` for an empty reason. `document::display::display`
  answers it. The six section codes none of that material names (18842-5,
  48767-8, 57080-4, 77599-9, 81338-6, LP173421-1) and the imaging priority
  category still carry no display (#1499).
- A composition of an ADL 2 template that holds several sections of one
  archetype, told apart by their fixed names as the International Patient
  Summary's `SECTION.adhoc.v1` sections are, is accepted and each entry
  reads from its own section. Before, the composition check counted the
  sections as one node and refused it with "too many occurrences". The
  `openehr-*` crates move from 0.0.116 to 0.0.128, which carries the fix, so
  the next `eehrxf`, `fhirconnect`, `openehr-mapping-core` and `ferrobridge-
  hl7v2` publish requires `openehr-* ^0.0.128` (#1487).

## [0.0.16] - 2026-11-03

The console-breadth release. With `[operator] mapping_dir`, the bridge keeps
every state of the console's mapping files it ran as a revision, with who,
when and why, and the operator API lists, diffs, applies, exports and imports
them as ZIP archives; the operator console shows them on the Mapping set's
Revisions tab with Roll back to this revision. The console also gains a
synthetic example composition per template in the `$tofhir` playground, the
OMOP ETL run history (each finished `etl run` and `etl fhir` report is kept
in the bridge schema), the HL7 v2 face's ConceptMap directory, and sign-in
through `ferrohealth-session` with FerroUI's session watch. Two lanes land
beside it: `[fhir_outbound]` delivers each changed composition to a FHIR R4
endpoint as one `transaction` Bundle, and `[audit]` writes the Regulation
(EU) 2025/327 Annex II 3.2 access record of every facade access and sends it
as an IHE BALP `AuditEvent`, refusing the access with `503` when the record
has no place. `eehrxf` maps prescriptions and dispensations to and from the
HL7 Europe MPD 1.0.0 resources and laboratory reports to and from the HL7
Europe Laboratory Report 2.0.0 document, and ships its FHIRconnect projects
in its package. The `openehr-*` crates move to 0.0.116.

Four changes break an existing deployment or a consumer. The console refuses
at start a `[session]` whose `absolute_timeout_s` is below its
`idle_timeout_s`; `config check` reports it. `fhirconnect`'s
`engine::fhir::FhirKind` and `FhirValue` gain `UnsignedInt` and
`PositiveInt`, and its `Loss` gains `Absent`, so an exhaustive match adds the
arms. `ferrobridge-hl7v2`'s `Map` gains `title`, so a consumer that builds
one by its fields adds it. The published crates now require
`openehr-* ^0.0.116`, so a consumer moves its `openehr-*` pins with them.

The library crates publish at `eehrxf` 0.1.141, `fhirconnect` 0.1.212,
`openehr-mapping-core` 0.1.138, `ferrobridge-hl7v2` 0.1.171,
`ferrobridge-validator` 0.1.142 and `ferrobridge-fhirpath` 0.1.129, and
`fhir-types` 0.1.128, `hl7v2-types` 0.1.127 and `ferrobridge-term` 0.1.141
stay where they are. A crate version an entry below names is the step at
which that change came in.

### Added

- `eehrxf` maps electronic prescriptions and dispensations between openEHR
  and the HL7 Europe MPD 1.0.0 resources through FerroBRIDGE's FHIRconnect
  contexts. `Mapping::compile_template` compiles a mapping against an ADL 2
  operational template as well as an OPT 1.4 one.
  `ReceivedResources::read` reads a `collection` Bundle as strictly as a
  document, and `Mapping::resources_to_openehr` maps it into one composition
  that keeps the collection as its original content.
  `ReceivedComposition::instructed_by` names the order a received dispense
  carries out. The MPD request mapping now carries the refills authorised,
  their least interval, the refills remaining, and the amount and duration
  of one fill, from the CKM medication authorisation and supply amount
  clusters. Every mapped `MedicationRequest` carries the status `unknown`,
  because no published crosswalk pairs the openEHR order status with the R4
  request status (#1322).
- `eehrxf` maps laboratory reports between openEHR and the HL7 Europe
  Laboratory Report 2.0.0 document through FerroBRIDGE's FHIRconnect
  laboratory project over `KDS_Laborbericht`. The crate now ships its
  FHIRconnect projects under `mappings/` in its package, and
  `eehrxf::mappings` embeds them (`MPD`, `LABORATORY`, `Project::write_to`).
  `Document::with_mapped_report` takes the report, results, specimens and
  `Provenance` of one mapping run into a laboratory report document, and
  `receive` names a received `Bundle-eu-lab` a laboratory report and holds
  it to the `Bundle-eu-lab` and `Composition-eu-lab` profiles.
  `DocumentError` gains `Unmapped`. The `DiagnosticReport-eu-lab` context
  no longer loads the mapping library's `report_result.v1.DiagnosticReport`
  model, whose mappings it overwrote to none (#1324).
- The outbound FHIR lane, behind a new `[fhir_outbound]` section, follows the
  change feed and delivers each changed composition to a FHIR R4 endpoint as
  one `transaction` Bundle per event, mapped through the facade's programs:
  every resource is a `PUT` carrying its `id`, `meta.versionId` and
  `meta.source`, and a deletion, an erasure or a resource a new version no
  longer maps to is a `DELETE`. Delivery is at least once; a composition of an
  EHR bound to no patient, or a resource without its subject, is refused and
  parked; the start warns that the lane carries identifiable data (#1374).
- The bridge records its own accesses behind a new `[audit]` section. Every
  FHIR facade access an authenticated caller makes is written as the access
  record of Regulation (EU) 2025/327 Annex II 3.2: the caller the token
  verified, the categories of the templates it reached (the
  `[audit.categories]` map), the time and the CDR as the origin. Each message
  the HL7 v2 face commits is written as a system import record. Both are sent
  as IHE BALP `AuditEvent`s over the ITI-20 ATX: FHIR Feed to the Audit Record
  Repository `[audit] base_url` names, from a spool on disk. Recording fails
  closed: an access whose record has no place is refused with `503` before the
  CDR is called, and an HL7 v2 message is answered `AR` (#1377).
- The FHIRconnect engine carries an openEHR `DV_COUNT` to and from the R4
  restricted integers `unsignedInt` and `positiveInt`, such as
  `MedicationRequest.dispenseRequest.numberOfRepeatsAllowed`. A count below
  the least value the type admits (0 or 1) is refused going out, never
  clamped. The FHIRconnect 1.0.0 `DV_COUNT` page names only `integer`, so
  this pairing is FerroBRIDGE's own reading of the R4 definitions.
  This breaks the `fhirconnect` API: `engine::fhir::FhirKind` and
  `FhirValue` gain the variants `UnsignedInt` and `PositiveInt`, so a
  consumer that matches either exhaustively adds the two arms (#1400).
- The operator console answers `GET /session` with the idle and absolute
  seconds its session has left, never counting as activity, `POST /session`
  extends the idle timeout, and both answer `401` once the session is gone,
  with an RFC 9457 problem whose `detail` is in the console's language.
  Every signed-in page carries FerroUI's session watch, which warns before
  the idle timeout with Stay signed in, and ends every tab of the console
  together when the session ends or the operator signs out, leading to the
  sign-in with the page left as its return address (#1435).
- The FHIRconnect engine declares every element a run writes out of
  openEHR with only the FHIR R4 `data-absent-reason` extension as a loss,
  `Loss::Absent`, a `warning` in the run's `OperationOutcome` located at
  the element. `Loss` gains that variant, so a consumer that matches it
  exhaustively adds the arm (#1443).
- `fhirconnect::model::load::load_set_from_text` loads a FHIRconnect mapping
  set from `(name, text)` pairs through the same schema, lowering and
  semantic checks as `load_set`, and `eehrxf`'s
  `Mapping::compile_project` compiles a shipped `mappings::Project` from
  its embedded text with no file written (#1445).
- With `[operator] mapping_dir`, the bridge keeps each state of the console's
  mapping files it ran as a revision under `mapping_dir/..revisions`: at
  start-up, after each save, after a reload that finds the files changed and
  after each apply, with who, when and why. The operator API lists them at
  `GET /operator/revisions`, answers one at `GET /operator/revisions/{id}`
  and its line diff against the running one at
  `GET /operator/revisions/{id}/diff`, and applies one at
  `POST /operator/revisions/{id}/apply` under `If-Match` on the running
  revision with a reason, compiling the set first and changing nothing when
  it does not compile. Provisioned files are in no revision. The operator
  console lists the revisions on the Mapping set's Revisions tab and shows
  each one's diff with Roll back to this revision (#609).
- The operator API exports a mapping-set revision as a ZIP at
  `GET /operator/revisions/{id}/export`, the same bytes at every export of
  the same files, and imports one at `POST /operator/revisions/import`: the
  ZIP sent raw as `application/zip` with a reason, read with a ceiling,
  checked with the provisioned files as a dry run and saved as a revision
  that does not run until an apply. An import that does not compile is
  refused with its diagnostics, and a body that is no mapping-set archive
  answers the new `bad-archive` problem. The operator console exports from a
  revision's page and the Mapping set's More menu, and imports from the new
  Import a mapping set page (#610).
- The operator API answers a synthetic example composition of each template
  the running set compiled against at `GET /operator/templates/{id}/example`,
  generated from the template's Web Template, validated against it and the
  same at every request. A template with no example answers the new
  `no-example` problem. The operator console's playground offers it from the
  Example menu of the `$tofhir` tab, so a mapping can be tried without
  hand-written input. `openehr-mapping-core` 0.1.138 adds
  `WebTemplateIndex::example_composition` and `PathError::NotComposition` (#611).
- `etl run` and `etl fhir` keep each finished run's report in a run table of
  the bridge schema, which `ferrobridge cdm init` creates, and the operator
  API answers the newest runs at `GET /operator/etl/runs` and one run at
  `GET /operator/etl/runs/{run_id}`. The operator console lists the runs on
  the OMOP ETL page's Runs tab and shows each run's report: when it ran, the
  rows it wrote, its deletion check and every record it refused. When the
  record is refused, the job still prints the report and then exits with the
  refusal (#612).
- The operator API answers `GET /operator/hl7v2/concept-maps`, the HL7 v2
  face's ConceptMap directory: every map the face runs with its kind, what it
  maps from and to, whether it is the guide's or a supplement's, its rows and
  the messages it served since the bridge started. The operator console shows
  it on the HL7 v2 page's ConceptMaps tab. `ferrobridge-hl7v2` gives each
  `Map` its `title` and its `ends()`, and each `Mapped` the maps it
  `applied()`; a consumer that builds a `Map` by its fields adds `title` (#613).

### Changed

- The `openehr-*` crates move from 0.0.109 to 0.0.116, so the published
  `eehrxf` 0.1.133, `fhirconnect` 0.1.208, `openehr-mapping-core` 0.1.136 and
  `ferrobridge-hl7v2` 0.1.166 require `openehr-* ^0.0.116` (#1394).
- The OMOP CDM v5.4 definitions move to OHDSI `CommonDataModel` tag `v5.5.0`, read at its v5.4 files only: the tag corrects the v5.4 field definition of `cdm_source.cdm_etl_reference`, whose text is user guidance and no ETL convention, and the boolean casing of the v5.4 table definitions. The CDM stays on v5.4, the DDL is unchanged, and `cdm init` names `OHDSI v5.5.0` as the definitions it applies (#1403).
- The operator console signs operators in and keeps their sessions through
  `ferrohealth-session` 0.1.1, the sign-in crate of every FerroHEALTH
  console, in place of its own copy. The routes stay `GET /login`,
  `GET /auth/callback` and `POST /logout`; `GET /login` takes
  `?return=<page>` and a completed sign-in lands on that page of the
  console, and the sign-in card's button carries the page the operator
  asked for. `[oidc]` takes `issuer` alone and discovers
  `authorization_endpoint`, `token_endpoint`, `jwks_uri`,
  `end_session_endpoint` and the new `revocation_endpoint` when the console
  starts, each written one taking the place of the discovered one, with the
  new keys `ca_file` and `timeout_s` (default `10`); `config check`
  contacts no provider. `[session]` adds `store` (`memory`, the default, or
  `sealed`, one encrypted cookie per session) with `key` or `key_file`, and
  refuses an `absolute_timeout_s` shorter than `idle_timeout_s`. A sign-out
  revokes the operator's token at a provider that has a revocation
  endpoint, and lands on `/signed-out` on a console with no provider in
  place of a `503`. A session without a refresh token ends when its access
  token expires. A cookie that names no live session is answered with its
  removal. The cookie names are unchanged.
  Upgrade: no key is renamed; a configuration whose `absolute_timeout_s` is
  below its `idle_timeout_s` is refused at start and needs one of the two
  changed, and `config check` reports it (#1434).

### Fixed

- `ferrobridge-fhirpath`: `lowBoundary()` and `highBoundary()` (the
  FHIRPath 3.0.0 STU functions behind
  `Environment::with_fhirpath_stu3_functions`) read a FHIR decimal written
  with an exponent at the precision of its mantissa. `9.5e2` now stands for
  `945` to `955`, so `highBoundary(0)` answers `955` where it answered
  `951`, and `1.5e-3` stands for `0.00145` to `0.00155` (#1426).
- `eehrxf` reserves the `fullUrl` of a document's report among its entries,
  so the `Bundle` keeps FHIR R4 `bdl-7`: a resource added later under the
  report's `DiagnosticReport/{id}` takes the next free id, and
  `Document::with_report` refuses a report whose `fullUrl` an entry holds
  already as the new `DocumentError::Collision` (#1442).
- `eehrxf`'s shipped laboratory mapping writes each result's
  `effective[x]`, from the time of the laboratory test result's event, and
  its `performer` absent with the FHIR R4 `data-absent-reason` extension,
  because `KDS_Laborbericht` holds no performing laboratory. HL7 Europe
  Laboratory Report 2.0.0 `Observation-resultslab-eu-lab` requires both.
  `Document::with_mapped_report` keeps the run's `OperationOutcome` out of
  the document, which reaches every entry from its `Composition` (#1443).

## [0.0.15] - 2026-11-02

The change-feed release. `[change_feed]` is the adapter the new consumers
follow, with two sources: `aql`, a vendor-neutral poll of ITS-REST 1.1.0
`/query/aql` that works against any CDR, and `ferroehr`, FerroEHR's outbox
cursor feed. `[events]` publishes every commit event to an AMQP 0.9.1 broker
with publisher confirms. It takes over from the RabbitMQ publisher FerroEHR
removed in 5.6.0 and keeps its routing keys
(`<kind>.<change_type>.<template_id>`) and its message body identical, so a
queue bound to them keeps matching. A FerroEHR 5.6.0 deployment that needs
RabbitMQ events runs this release beside it. The FerroEHR cursor-feed source
needs FerroEHR 5.6.0-rc10 or later, and the `wiremock` contract tests cover
it against the feed contract posted on FerroHEALTH/FerroEHR#4786. The
vendor-neutral AQL source works against any CDR, and its `wiremock` tests
cover the ITS-REST 1.1.0 `/query/aql` exchange. The end-to-end lane runs
against FerroEHR 5.5.0, which has no outbox feed: it runs the incremental
OMOP load against that CDR with the events handed to the consumer, and runs
neither feed source. Several consumers follow the
feed, each under its own reader name, and a poisoned event is parked in a
dead-letter store and replayed through
`POST /operator/events/{consumer}/parked/{id}/replay`. The operator console
gains an Events page over the consumers, their parked events and the AMQP
topology. `[omop_incremental]` keeps the CDM database current between batch
runs through the per-composition step `etl run` uses. The run report's JSON
is pinned over the laboratory round trip, which closes the run report and
the Rust port of the Data Quality Dashboard checks. `mapping check
--vocabulary` checks every OMOCL file that loads when another file of the
set is refused (#1385). The architecture records the access-record
decision of #1301: the FHIR facade is to write the EHDS Annex II 3.2 access
record and an IHE BALP `AuditEvent` of every access an authenticated caller
makes, and to refuse the access when the record cannot be taken, which #1377
builds. The operator console moves to FerroUI 0.6.2 and draws every page on
its server, with no WebAssembly.

Two changes break an existing deployment. The console's `[server]
site_root` key is gone, and a configuration that still sets it is refused
at load: remove the line. The release no longer publishes the console's
site bundle (`ferrobridge-console-<tag>-site.tar.gz` and its attestations).

The library crates publish at `fhirconnect` 0.1.207, `ferrobridge-hl7v2`
0.1.165 and `eehrxf` 0.1.132, and `fhir-types` 0.1.128,
`ferrobridge-fhirpath` 0.1.128, `hl7v2-types` 0.1.127, `ferrobridge-term`
0.1.141, `ferrobridge-validator` 0.1.141 and `openehr-mapping-core` 0.1.135
stay where they are. A crate version an entry below names is the step at
which that change came in.

### Added

- `[change_feed]` (off by default) is the change-feed adapter the consumers
  follow, with two sources: `aql`, which polls ITS-REST 1.1.0 `/query/aql`
  over composition versions by commit instant past a watermark kept in a
  `redb` file and works against any CDR, and `ferroehr`, the reference CDR's
  outbox cursor feed. Each consumer reads under its own reader name, moves
  its watermark only over the events it finished, and reports `degraded`
  without blocking readiness while it cannot follow. The book's change feed
  page states the limits of the AQL source (#117).
- `[server] idle_timeout_ms` (default `120000`) closes a kept-alive HTTP/1.1
  connection that sends no next request within that time, with a clean end
  of stream, from `ferrohealth-server` 0.4.0 (#1348).
- `[events]` (off by default) publishes every commit event the change feed
  reads to an AMQP 0.9.1 broker (RabbitMQ) with publisher confirms, one
  persistent message per changed version under the routing keys the
  reference CDR used (`<kind>.<change_type>.<template_id>`), and moves the
  feed's watermark only after the broker confirmed an event whole. The
  exchange and the bound queues come from the configuration, the broker URL
  has a `url_file` route, an unreachable broker turns the `events` indicator
  degraded without blocking readiness, and the usage report counts
  `events_published`. The book's events lane page carries the migration from
  FerroEHR's own publisher (#1367).
- The operator console has an Events page (`/events`): each change-feed
  consumer's source, reader and position, its health, the messages it
  published since start and its last failure with the cause, then the AMQP
  exchange, the routing-key grammar and the bound queues, read-only from the
  bridge's new `GET /operator/events`. A bridge with no events lane says so
  in one line (#1370).
- Every change-feed consumer follows the one `[change_feed]` source on its
  own task under its own reader name, with its own health indicator. A
  poisoned event is retried up to `[change_feed] max_attempts` passes (5 by
  default) and then parked with its cause in the dead-letter store
  `[change_feed] dead_letters` names, which is required; a transient failure
  never counts towards parking. `GET /operator/events` lists every consumer
  with its parked events, `POST /operator/events/{consumer}/parked/{id}/replay`
  offers one again before the consumer's next page, and the console's Events
  page lists them with a Replay button. The `dead-letters-unavailable`
  problem type answers a store that refuses (#1372).
- `[omop_incremental]` (off by default) is a change-feed consumer that keeps
  the CDM database current between batch runs: for each composition an event
  names it reads the latest version over ITS-REST and commits it through the
  per-composition step `etl run` uses, removes the rows of a composition the
  CDR reports deleted or an erasure names, reads the visits and rebuilds the
  derived tables once per pass, and reports degraded as `omop-incremental`.
  A batch run after an incremental run writes the same rows (#1373).

### Changed

- **`jsonschema` 0.60.0.** The FHIRconnect and OMOCL mapping schemas are
  checked with `jsonschema` 0.60.0, which runs an unfinished regex match once
  per validation and keeps the error evaluation path linear in the `$ref`
  depth; what a mapping file passes or fails is unchanged. `fhirconnect`
  0.1.207, `ferrobridge-hl7v2` 0.1.165 and `eehrxf` 0.1.132 follow their
  requirements (#1347).
- The `OperationOutcome` a FHIR route answers when its handler fails names
  the request id the response echoes in `X-Request-Id`, and the server's own
  id beside it when the client sent its own, so the client finds the id it
  sent and the operator the one the log names. It used to name the server's
  id alone (#1348).
- FerroBRIDGE runs on `ferrohealth-server` 0.4.1, which keeps a product's
  own fallback and the layers around it when the stack merges its routes
  (FerroHEALTH/FerroSYS#199). FerroBRIDGE was not exposed to the regression
  0.4.1 fixes: no release ran on an affected version, and the facade guard
  and the operator API guard only the routes they serve, so an anonymous
  request to a path no route matches answers `404` with no challenge before
  and after, while a route under `/fhir` answers `401` (#1353).
- The operator console moves to FerroUI 0.6.0 and draws every page on its
  server: a link, a search, a tab or an action loads one complete page, and
  FerroUI's small script modules add the editor's highlighting, the search's
  suggestions, the menus and the dialogs on top, so every page and every
  action works with them refused. The console carries no WebAssembly, its
  Content-Security-Policy is `script-src 'self'; style-src 'self'` with no
  nonce, and its stylesheet, theme and modules are served by the binary
  under `/ferrohealth-ui/0.6.0/`. Reload the set, the editor and the
  playground post to their own page, which draws the bridge's answer beside
  what you entered (#1355).
- The operator console moves to FerroUI 0.6.2 and `ferrohealth-server`
  0.4.2. A select in a dense options row and a long identifier or link in
  a stacked table no longer scroll the page sideways at 320 px, and the
  mapping editor keeps its typing speed as a JSON or XML document grows.
  The console's Content-Security-Policy is unchanged
  (`script-src 'self'; style-src 'self'`, no nonce) and now comes from the
  family's server-rendered console headers, and FerroUI's script modules
  are served under `/ferrohealth-ui/0.6.2/` (#1361).

### Removed

- The operator console's `[server] site_root` key
  (`FERROBRIDGE_CONSOLE__SERVER__SITE_ROOT`) is gone, and the console image
  carries no `/site` directory: the binary serves everything the pages load.
  A configuration that still sets the key is refused at load, naming it;
  remove the line (#1355).
- The release no longer publishes the console's site bundle
  (`ferrobridge-console-<tag>-site.tar.gz` and its attestations) (#1355).

### Fixed

- The operator console's server no longer panics on a disposed router value
  while it draws a page, which could fail a page with a `500`: the console
  draws every page in one pass with no router left to dispose (#1355) (#1331).
- On a kept-alive HTTP/1.1 connection, `[server] header_read_timeout_ms`
  counts from the first byte of each request head. It used to count from the
  end of the previous answer, so it also closed an idle connection after
  30 s, sometimes as a client sent its next request into it (#1348).
- `ferrobridge mapping check --vocabulary` checks the literal concept ids of
  every OMOCL file that loads when another file of the set is refused, so one
  refused file no longer leaves the vocabulary pass empty (#1385).

## [0.0.14] - 2026-10-29

The EU profile release. FHIRconnect contexts round-trip the HL7 Europe Base
and Core `medicalTestResult-eu-core`, the Laboratory Report
`Composition-eu-lab` and the Medication Prescription and Dispense profiles,
and the facade answers `Composition/$document`. The `eehrxf` crate, the
European interoperability software component, moves here from FerroFED, its
canonical URLs move to `ferrobridge.eu`, and HL7's FHIR Validator checks the
documents its suites write. The server and the operator console run on the
FerroSYS crates, with `config check`, `healthcheck`, the family's `[server]`
keys and `GET /operator/readiness`. The facade and `$tofhir` give every
resource, created ones included, one deterministic id, which is a breaking
change for stored ids. The CDR client reads RFC 9457 problem details, and
every error outside the FHIR routes is one. Each release now attaches the EHR
system's information sheet and instructions for use.

The library crates publish at `fhirconnect` 0.1.206, `ferrobridge-term`
0.1.141, `ferrobridge-validator` 0.1.141, `ferrobridge-hl7v2` 0.1.164,
`openehr-mapping-core` 0.1.135 and `eehrxf` 0.1.131, and `fhir-types`
0.1.128, `ferrobridge-fhirpath` 0.1.128 and `hl7v2-types` 0.1.127 stay where
they are. A crate version an entry below names is the step at which that
change came in.

### Added

- **`Composition/$document` on the FHIR facade** (#116, the R4 operation
  `Composition-document`). `GET /fhir/Composition/{id}/$document`, and
  `GET /fhir/Composition/$document?id={id}`, answer a document Bundle: an
  identifier derived from the composition version, the assembly timestamp,
  the Composition first and then every resource its context's outbound run
  creates, each with its read URL as `fullUrl`. The caller needs read on every
  type the document carries. `persist=true` and `graph` are refused with an
  `OperationOutcome`, and the operation is declared on `Composition` in the
  `CapabilityStatement`. The facade now binds a context whose start is a
  composition model, such as `Composition-eu-lab`, to the composition itself.
- **The HL7 Europe Laboratory Report 2.0.0 `Composition-eu-lab` round trip**
  (#116). A FerroBRIDGE document context starts at the report composition of
  the published `KDS_Laborbericht` template and maps it to a
  `Composition-eu-lab`: status, identifier, date, author, the LOINC 11502-2
  type and a title, and one section that carries the test's code and
  references the `DiagnosticReport-eu-lab`, which references its results and
  specimens. The document's report reads its status and identifier out of
  openEHR, because the Composition writes those nodes going in.
- **The HL7 Europe Base and Core 2.0.0 `medicalTestResult-eu-core` round
  trip** (#116). A FerroBRIDGE context maps the laboratory test result of the
  published `KDS_Laborbericht` template to a `medicalTestResult-eu-core`
  Observation, with its category, code, effective time, status and report
  identifier, and each analyte as a member `Observation-resultslab-eu-lab`
  it references. The result's status travels through the codes the R4
  diagnostic-report-status and observation-status code systems share.
- **The HL7 Europe Medication Prescription and Dispense 1.0.0 round trip**
  (#116). Two FerroBRIDGE contexts map FerroBRIDGE's medication template, an
  ADL 2 template over seven published CKM archetypes, to
  `MedicationRequest-eu-mpd` and `MedicationDispense-eu-mpd`, each with a
  referenced `Medication-eu-mpd` and the dosage as a `Dosage-eu-mpd`; the
  dispense is the medication ACTION at its careflow step "Prescription
  dispensed". `scripts/vendor/ckm-medication.sh` vendors the archetypes at
  the CKM mirror commit `docs/VERSIONS.md` pins, and the suites build the
  operational template at test time. `fhirconnect` 0.1.196 (with `ferrobridge-hl7v2` 0.1.152 and `openehr-mapping-core` 0.1.131) takes
  `openehr-adl` as a test dependency, and the bridge moves to the
  `openehr-*` crates at 0.0.100, whose ADL 2 Web Template builder reads the
  ADL 1.4 term constraints of the CKM sources.
- **The EHDS readiness page in the book** (#116). It states the legal status
  plainly: Regulation (EU) 2025/327 names the six priority categories, the
  implementing act that fixes the exchange format is not adopted, and the HL7
  Europe guides are the current proxy, so nothing is a conformance claim. Its
  readiness matrix lists, per category, each target profile with its
  committed template and the round-trip test that proves the transform, and
  records the patient summary Composition, imaging and discharge reports as
  corpus gaps. A `fhirconnect` test generates the matrix from
  `docs/ehds/readiness.toml` and fails when a template, a context or a test it
  names is gone. `fhirconnect` 0.1.198 (with `ferrobridge-hl7v2` 0.1.153)
  takes `toml` as a test dependency.
- **`ferrobridge config check` and `ferrobridge healthcheck`** (#1260), the
  FerroHEALTH family's subcommands from `ferrohealth-server`. `config check`
  prints the running configuration one key per line with where each value
  came from and every secret as `***`, then resolves it as `serve` does and
  exits 78 with every refusal on stderr. `healthcheck` asks the running
  server for `/health/readiness` on loopback and exits 0 only on `200`, and
  the image declares a `HEALTHCHECK` through it. Every subcommand takes
  `--set key=value`, applied over the file and the environment.
- **`$tofhir` answers one resource per occurrence of a repeated start
  archetype** (#1271). A composition holding two diagnoses answers two
  Conditions under one `Provenance`, each with a stable id derived from the
  composition and its occurrence, and an occurrence the context's condition
  does not admit is counted in the `OperationOutcome`. The identity seam's
  request names the occurrence, and two resources taking one id refuse the
  call.
- **Each release attaches the EHR system's information sheet and
  instructions for use.** The EHR system Cadasto B.V. declares under the
  EHDS is FerroEHR with FerroBRIDGE, and both documents are pages of the
  FerroHEALTH book. The release lane takes them at the FerroHEALTH commit
  `docs/ehds/system-documents.env` pins, refuses a page whose revision
  differs from the pin, and attaches `ferrobridge-<tag>-information-sheet.md`
  and `ferrobridge-<tag>-instructions-for-use.md` with the release's facts
  appended: the system version, the release date (EHDS Art. 38(2)(b)) and
  the versions of the standards FerroBRIDGE supports (Art. 38(2)(e)). The
  release notes name the pinned revision of each system page (#1279).
- **`ferrobridge-hl7v2` sends over MLLP** (#1281). `mllp::send` opens a
  connection within a connect timeout, writes one message as one MLLP frame
  and returns the one reply frame within a reply timeout, bounded by the
  codec's ceiling. A refused connection, either timeout, a peer that closes
  before or inside its reply, and a reply past the ceiling are each their own
  `SendError` variant, and none carries the message or the reply. FerroPIX
  sends its ITI-10 notifications through it.
- **The family's `[server]` keys** (#1287): `base_path`,
  `header_read_timeout_ms`, `drain_delay_ms`, `max_concurrent_requests`,
  `retry_after_s`, `trusted_proxies`, `forwarded_header`, `compression`,
  `compression_min_bytes` and `[server.tls]`, and `[telemetry] environment`.
- **`GET /operator/readiness`** behind the operator scope: the readiness
  document with why each indicator is down, which the open route no longer
  names. The operator console reads it, and falls back to the open route
  while the operator API is off (#1287).
- **The `eehrxf` crate, the European interoperability software component of
  an EHR system under Regulation (EU) 2025/327 (Art 2(2)(n), Art 25(1)),
  joins the crate line at 0.1.128.** It moves here from the FerroHEALTH
  federation gateway, where it was built up to 0.0.40 and never published,
  so its earlier history is that project's changelog. It carries the
  format-neutral dataset model read from the Xt-EHR EHDS Logical Information
  Models, one feature per Art 14(1) category with its crosswalk to the HL7
  Europe profiles, the exchange format in FHIR R4 (`fhir-r4`), and the
  mapping between openEHR and that format through `fhirconnect`
  (`openehr`). Against 0.0.40 its one change of behaviour is the id of a
  resource mapped from a composition, which is now the FHIRconnect
  deterministic id `fhirconnect` 0.1.203 derives from the composition's uid
  and the entry path (FHIRconnect v1.0.0, engine/id-management.adoc,
  Deterministic IDs). The corpora its tests read are vendored by
  `scripts/vendor/eehrxf.sh`, and the book gains the component's pages: the
  component, the category crosswalks and receiving a document (#1314).
- **HL7's FHIR Validator checks the documents the `eehrxf` suites write.** The
  CI `fhir-validator` job runs it offline over every patient summary document
  the suites emit under `EEHRXF_EMIT_DIR`, against the HL7 Europe Patient
  Summary and Base and Core profiles and the MyHealth@EU Master Value Sets
  Catalogue. It fails on an error, a fatal issue or a claimed profile it
  could not find, and keeps its results as the `eehrxf-fhir-validation`
  artifact (`scripts/checks/fhir-validator.sh`) (#1318).
- **The CDR client reads RFC 9457 problem details.** A CDR that answers its
  refusals as `application/problem+json` keeps its explanation on the facade:
  the problem's `title`, `detail`, each `errors` violation as `path: detail`,
  and its `type` reach the `OperationOutcome` diagnostics, as a
  `{message, validationErrors}` body still does. The composition and
  contribution writes already send `Prefer: return=representation`, so a CDR
  that lists violations only for such a write lists them (#1334).
- The run report of `etl fhir` carries an element ledger (#408): per input
  resource, every element with a value and one of four outcomes. `mapped`
  names the openEHR node a FHIRconnect mapping read the element into and the
  CDM `table.column` targets an OMOCL column reads there, `dropped` names the
  loss a mapping declared, `refused` the reason the resource or its
  composition was refused, and `unmapped` marks an element no mapping names
  or no column reads where it went. The text report adds a `ledger` line with
  the counts. `fhirconnect` 0.1.193 records every element a mapping reads
  going into openEHR (`Outcome::reads`, `Transformed::reads`), the OMOCL
  program names the composition node each CDM column reads
  (`Program::column_reads`), and `ferrobridge-hl7v2` moves to 0.1.147.

### Changed

- `openehr-mapping-core` and `ferrobridge-operator-api` compile for
  `wasm32-unknown-unknown`, so the operator console's browser half can draw
  the bridge's documents. The workspace takes `openehr-its` without its
  ITS-REST client, which only the server adds, and the console CI lane
  checks the operator contract for wasm32
  ([#1256](https://github.com/FerroHEALTH/FerroBRIDGE/issues/1256)).
- The operator console hydrates the whole page on FerroUI 0.5.0: the
  server draws the first page and the browser draws every page after it,
  so a link, a tab, the search or an action no longer reloads the document,
  and the browser's back and forward walk the pages you visited. The pages
  load in five groups, each the first time you open one of its pages or
  earlier while the browser is idle. Every page and action still works with
  no WebAssembly, as plain links and form posts. The facade's
  `CapabilityStatement` reaches the browser reduced to the new
  `ferrobridge-operator-api` `capability::Capability` document, which the
  console's server writes, and the entry WebAssembly's budget rises to
  646 KiB
  ([#1256](https://github.com/FerroHEALTH/FerroBRIDGE/issues/1256)).
- **The operator console takes FerroUI 0.5.5** (`=0.5.5`), and Reload the
  set, the mapping editor's check and save, and the playground's runs post
  to their server functions through `<ActionForm>` in FerroUI's answer mode.
  With no WebAssembly the browser posts to `/api/reload`, `/api/edit` or
  `/api/run` and the console draws the page the form was on with the answer
  and what the operator entered; the browser's address stays at the
  function's. The console's own post routes for these actions
  (`POST /mappings`, `POST /mappings/new`, `POST /mappings/edit/…`,
  `POST /playground` and its tabs) are gone (#1265).
- **The operator console takes FerroUI 0.5.4** (`=0.5.4`, from 0.5.1). It
  hydrates through FerroUI's `widget::hydration::hydrate`, so the page's
  mark is `data-ferroui-hydrated` and a click or a submit before hydration
  ends is left to the browser; a post the console draws in the page counts
  as drawn, so a busy search box ends its wait; the mapping editor and the
  playground's input take the `_by_edit` editors and keep no copy of the
  text; the skip link moves the focus to the main area on a hydrated page.
  The forms keep their own post routes as the no-WebAssembly path until
  FerroUI's `<ActionForm>` can bring an answer back to its page (#1265).
- The operator console takes FerroUI 0.5.1. Its shell is drawn once and
  follows the router, so the search's words and the navigation's scroll
  survive a link, and the user menu closes once one of its items is
  chosen. The library marks the page once it has hydrated, and a debug
  build names a page changed before then (#1267).
- **Breaking: the FHIR facade's resource ids are the deterministic ids
  `$tofhir` answers, and every occurrence of a start archetype is a resource
  of its own.** A resource id is now the hash FHIRconnect v1.0.0 recommends
  over the composition uid and the entry path (`engine/id-management.adoc`,
  §Deterministic IDs), the id `$tofhir` gives the same occurrence; an entry's
  `LOCATABLE.uid` no longer becomes its id. The facade finds the occurrences
  the way the engine does, so a start archetype inside a `SECTION`, at any
  depth, and an instance repeating below another entry each read, search and
  bind as their own resource, under an entry path such as
  `/content[openEHR-EHR-SECTION.adhoc.v1]/items[2]`. Every id the facade
  served before changes. The identity store writes schema 4 and refuses a
  file of an earlier schema at boot, naming it: remove the
  `[facade] identity_store` file to reset it, and the bridge creates it anew.
  `fhirconnect` 0.1.205 (with `ferrobridge-hl7v2` 0.1.163 and `eehrxf`
  0.1.129) adds `engine::traverse::occurrence`, which names the
  occurrences `to_fhir_each` maps without running the program (#1276).
- **Breaking for stored resource ids: `$tofhir` ids follow the FHIRconnect
  deterministic id** (#1276). A resource the identity seam and the mapping
  give no id takes the hash `engine/id-management.adoc` §Deterministic IDs
  recommends, over the composition's `object_id` and the entry path of its
  occurrence, as 52 lowercase base32 characters, in place of the
  composition's `object_id` and the `<uid>.2` form. An id a caller stored
  from an earlier `$tofhir` answer no longer matches; map the composition
  again to read the new id. The identity seam's request carries the entry
  path, and `fhirconnect::engine::identity` and
  `WebTemplateIndex::entry_path` are the shared derivation the FHIR facade
  adopts next.
- **`ferrohealth-smart` 0.7.3** for the workspace and `ferrobridge-term`'s
  `smart` feature (`ferrobridge-term` 0.1.138, with `ferrobridge-hl7v2`
  0.1.155 and `ferrobridge-validator` 0.1.138). It renders every secret and
  masked URL of the shared sections through `ferrohealth-secret`, the
  family's one mask: a secret shows as `***` in place of `[redacted]`, and a
  masked URL hides its query too (#1278).
- **`ferrobridge-term` 0.1.139 requires `ferrohealth-smart` 0.7.4 as a caret
  requirement** in place of an exact pin, so a smart patch reaches a product
  through its lockfile without a release of this line first. The products
  keep pinning `ferrobridge-term` exactly (#1282).
- **`ferrohealth-smart` 0.8** (caret `0.8.3`) for the workspace and
  `ferrobridge-term`'s `smart` feature (`ferrobridge-term` 0.1.140, with
  `ferrobridge-hl7v2` 0.1.159 and `ferrobridge-validator` 0.1.140), so a
  product on the 0.8 line hands its `TokenSource` to the terminology client.
  This breaks the `smart` feature's API for a consumer still on
  `ferrohealth-smart` 0.7: it moves to 0.8 with this release (#1285).
- **The operator console runs on the FerroSYS crates** (#1287): its
  configuration through `ferrohealth-config` and `ferrohealth-secret` (every
  `FERROBRIDGE_CONSOLE__` variable keeps its name, `--set` joins them,
  `RUST_LOG` is the alias of the new `[telemetry] filter`), its log through
  `ferrohealth-telemetry`, and its security headers, same-origin check,
  health routes, drain, healthcheck and subcommands through
  `ferrohealth-server`. `config check` prints the running configuration with
  every secret as `***`; `healthcheck` asks `/health/readiness`; `GET /health`
  answers `{"state":"up"}`; a `_file` secret loses its trailing line ending
  alone; the 403 of a cross-site post is in the console's configured
  language.
- **The operator console signs operators in through `ferrohealth-smart`'s
  OpenID Connect relying party** (`oidc::RelyingParty`), in place of its own
  authorization request, PKCE, code exchange, ID Token check, refresh and
  end-session request. The `[oidc]` keys, the sign-in and sign-out routes
  and the sign-in page's states are unchanged (#1287).
- **`ferrohealth-smart` 0.8.6 and the `openehr-*` crates 0.0.109** (#1287).
  The workspace requires `ferrohealth-smart` as the caret `0.8.6` and the
  nine `openehr-*` crates at 0.0.109, the newest releases on crates.io on
  2026-10-27, and still takes `openehr-sdt` with `flat` alone. An
  `INTERVAL_EVENT`'s `math_function` now reads back through FLAT with the
  openEHR terminology's text for its code, which the `fhirconnect` round-trip
  law records as a change.
  `openehr-mapping-core` 0.1.134, `fhirconnect` 0.1.202, `ferrobridge-term`
  0.1.141, `ferrobridge-hl7v2` 0.1.160 and `ferrobridge-validator` 0.1.141
  follow their requirements.
- **The server runs on the FerroSYS crates** (#1287): `ferrohealth-config`,
  `ferrohealth-secret`, `ferrohealth-telemetry`, `ferrohealth-health`,
  `ferrohealth-server` and `ferrohealth-usage-report`, pinned exactly, in
  place of its own configuration loader, console, request log, request id,
  panic catch, health registry, drain and usage report. Every key and
  variable keeps its name. What an operator sees change: a secret renders as
  `***`; a `_file` secret loses its trailing line ending alone and an empty
  file is refused; a `[telemetry] filter` that does not parse refuses the
  start; a refusal names the closest known key and several are reported at
  once; `[server.caller_rate]` and `[telemetry.otlp]` are refused; a
  response is compressed when the client accepts gzip or Brotli. The
  readiness document is the family's: `phase` beside `state`, the indicators
  as a list sorted by name, readiness `503` while the process boots or
  drains, `GET /health` answers the state alone, and the open route names no
  indicator's detail. The request log never logs the client's
  `X-Request-Id`: the line, a panic or refusal body and the CDR calls name the
  server's own id, and the client's is echoed on the response. The panic line
  never names the panic message. The banner is the family's, and
  `/health/info` names the commit in seven characters. The usage report
  leaves out a counter that stayed at 0.
- A pull request records its user-visible effect as a fragment,
  `changelog.d/<issue>-<kebab-slug>.<section>.md` (`changelog.d/README.md`),
  and no longer edits `CHANGELOG.md`, so two open pull requests stop
  conflicting on `[Unreleased]`. The release cut assembles the fragments into
  the version's section with `scripts/release/changelog.sh --assemble` and
  deletes them, and the release `plan` job refuses a tag that still has one.
  CI refuses a malformed fragment, a change that writes under `[Unreleased]`,
  and a change to a user-visible surface with no fragment unless it carries
  the `no-changelog` label. `scripts/gh/changelog-merge.sh` is retired (#1289).
- **`serde-saphyr` 2.0.0.** The mapping loader, the search declaration
  reader and the fuzz targets parse YAML with `serde-saphyr` 2.0.0. A
  consumer of `openehr-mapping-core` that walks the source of
  `LoadError::Yaml` now meets `serde_saphyr::Error` of 2.0.0, whose
  `AliasError` carries the original error.
  `openehr-mapping-core` 0.1.135, `fhirconnect` 0.1.203 and
  `ferrobridge-hl7v2` 0.1.161 follow their requirements (#1315).
- **`jsonschema` 0.59.0.** The FHIRconnect and OMOCL mapping schemas are
  checked with `jsonschema` 0.59.0, which refuses a value whose regex match
  the engine cannot finish where 0.58 accepted it under `not` or
  `patternProperties`. `fhirconnect` 0.1.204 and `ferrobridge-hl7v2`
  0.1.162 follow their requirements (#1317).
- **Breaking: the canonical URLs `eehrxf` defines move to `ferrobridge.eu`.**
  The archetype-local code systems are
  `https://ferrobridge.eu/fhir/CodeSystem/archetype-local/` followed by the
  archetype id, and the remaining-dispensations extension is
  `https://ferrobridge.eu/fhir/StructureDefinition/remaining-dispensations`,
  where they were under `ferrofed.eu`. The FerroBRIDGE site serves the
  extension's `StructureDefinition` at its URL and describes the code systems
  at their base. No compatibility alias reads the old URLs, since no
  production deployment holds a document written with them; a consumer
  that matches either URL updates it. `eehrxf` 0.1.130 (#1319).
- **Breaking: a resource a run creates takes one id on `$tofhir` and on the
  FHIR facade, and keeps it in every composition version.** A further
  `hierarchy.split` occurrence and a `reference` target are named by
  `fhirconnect::engine::identity::created_id`, a hash of the composition's
  version container, the entry path of the occurrence that creates them, and
  their type, the parent's type, the creating mapping, their openEHR
  positions and a split's `unique` values. `$tofhir` framed the full version
  id into the hash, so each new version renamed every created resource, and
  the facade derived a different id of its own. Every created id either
  surface answered before changes. `$tofhir` now maps each occurrence on its
  own (`engine::traverse::occurrence::to_fhir_at`) with an identity sink
  anchored at it.
  `fhirconnect` 0.1.206 (with `ferrobridge-hl7v2` 0.1.164 and `eehrxf`
  0.1.131) (#1332).
- **Problem details for every error outside the FHIR routes** (#1333,
  RFC 9457). The operator API answers every refusal as
  `application/problem+json` with the status it answered before, where it
  answered a JSON object with `error` and `message`. Each problem's `type`
  links to its section of the new Problem types page of the book, such as
  `https://ferrobridge.eu/docs/operate/problems.html#provisioned`, and a
  refusal whose status says all there is to say is `about:blank`. The
  stack's own `408`, `413`, `429`, `503` and panic `500` on a non-FHIR route
  are problems too, the request id as a `urn:uuid:` instance. No problem
  quotes a path, a mapping body, a reason, a token or an upstream answer; a
  `503` of a reload names its cause in the server log. The FHIR facade and
  the operations keep `OperationOutcome`. The operator console reads a
  problem's title and detail into the refusal it draws. Migration: a client
  of the operator API reads `type`, `title` and `detail` in place of `error`
  and `message`. The server takes `ferrohealth-server` 0.3.9.
- **The bridge writes the composition's `language`, `territory` and
  `composer`, the `_feeder_audit`, `_link:i`, `_participation:i`,
  `_other_participation:i`, `_provider` and `_health_care_facility`
  families, and a role's `performer` whole, under `|raw`** (#618, #1000),
  through the `openehr-sdt` 0.0.99 builder. A composer that carries
  identifiers, and a provider or facility with an external reference, now
  reach the composition whole, where the `ctx/` keys and the suffix
  spellings left those parts out or refused them. A party builds through
  `build_party`, with each member of a value at the root passed as
  `<root>/<attribute>|raw`. The last local openEHR spellings of #618 are
  gone. `fhirconnect` 0.1.197, `openehr-mapping-core` 0.1.132,
  `ferrobridge-hl7v2` 0.1.151.
- **The bridge takes the `openehr-*` crates at 0.0.99 and drops three local
  openEHR spellings** (#618). The archetype HRID of an ADL 2 template ETag
  and of an archetype node id now reads through `openehr-am`'s `FromStr` for
  `ArchetypeHrid`, so the server no longer depends on `openehr-adl`. A
  `TERMINOLOGY_ID` is built with `openehr-base`'s `TerminologyId::new`. The
  `change_type` and `lifecycle_state` codes and rubrics of a commit come from
  `openehr-term`'s named concepts, now a direct dependency. What the bridge
  writes is unchanged. `fhirconnect` 0.1.195, `openehr-mapping-core` 0.1.130
  and `ferrobridge-hl7v2` 0.1.149 carry the new pins. `fhirconnect` removes
  the public `fhirconnect::engine::lens::code_phrase::terminology_id`; a
  caller uses `TerminologyId::new(system, version)`.

### Fixed

- **A `manual` entry whose openEHR paths reach two data elements writes
  both.** The engine merged every path of one entry into the element the
  last path reached, so an entry that set the `current_state` and the
  `careflow_step` below one `ism_transition` wrote only the careflow step,
  with no diagnostic, and the build then defaulted the state. Each data
  element the paths reach is now created, as FHIRconnect's manual mappings
  page says ("Full FHIR or openEHR elements are created from all given
  paths") (#116).
- **A composition holding a context's start archetype more than once maps
  each occurrence on its own** (#1254). The FHIRconnect engine mixed the
  entries into one resource, taking a field from whichever entry had it. The
  new `traverse::to_fhir_each` maps every occurrence to its own resource, with
  the context's condition checked per occurrence, and `traverse::to_fhir`
  maps the first and reports the rest as the `unmapped-occurrences` warning.
- **The `[etl]` queries must end their `ORDER BY` in `v/uid/value`.** The
  versions of one contribution share its commit time (openEHR RM Common
  1.1.0, Contributions), so a composition query ordered by
  `v/commit_audit/time_committed/value` alone could tie, and offset paging
  over a tie can skip or repeat a row. `etl run` now refuses to start when
  the composition or visit query's last order key is not the `uid/value` of
  its `VERSION [LATEST_VERSION]` variable; add `, v/uid/value` to the end of
  the `ORDER BY` to upgrade. The book's composition query is the batch
  contract over `VERSIONED_OBJECT`, and the end-to-end tests run against the
  reference CDR release that takes `VERSIONED_OBJECT` in `FROM` (#1284).

### Security

Shipped with functional changes because: the library crates publish from `main` one patch per change, and `main` already holds the unreleased changes above, so a separate security-only crate patch has no tree to come from.

- The bridge and `ferrobridge-term`'s `smart` feature take
  `ferrohealth-smart` 0.7.1 in place of 0.7.0: every earlier release can
  render a configured URL's credentials in full (CWE-532,
  GHSA-vphj-3f8c-5hpx). `ferrobridge-term` 0.1.137,
  `ferrobridge-hl7v2` 0.1.152 and `ferrobridge-validator` 0.1.137 carry it, so
  a product pinning `ferrobridge-term` can take the patched crate (#1264).
- The server and the operator console take `ferrohealth-server` 0.3.7 in
  place of 0.3.6 (GHSA-2mc2-h3jq-c5wg). Every earlier release held a
  plain-HTTP connection that never sent a byte for as long as the client
  kept it open, so a client with no credentials could exhaust the process's
  file descriptors, and the listener then retried a failed `accept` at once
  and logged every failure. Such a connection now closes once
  `[server] header_read_timeout_ms` passes, counted from accept, and the
  listener backs off after an `EMFILE` or `ENFILE`. A response to a request
  whose body the routes left unread, such as a `404` to a `POST` of an
  unserved path, now carries `Connection: close` (#1310).

## [0.0.13] - 2026-10-25

The security and OMOP release. A write the facade makes for an authenticated
caller states that caller as its committer, and `[auth] mode =
"introspection"` checks opaque access tokens (RFC 7662). On the OMOP side,
`etl fhir` loads FHIR R4 into the CDM with no CDR and every row names its
resource, `vocab load` loads an Athena download, the OMOCL targets write
`DEATH`, `provider_id` and `visit_detail_id`, `[cdm.pseudonymisation]`
pseudonymises source identifiers and shifts dates, and the Data Quality
Dashboard's conformance, completeness and temporal plausibility checks run in
Rust through `dq check`. The derived tables keep another ETL's rows, the CDM
pool trusts the configured CA alone, FHIRconnect converts `DV_ORDINAL` and
writes an `ACTION`'s time, and the first HL7 Europe profile contexts arrive.

The library crates publish at `fhirconnect` 0.1.192, `ferrobridge-term`
0.1.136, `ferrobridge-validator` 0.1.136 and `ferrobridge-hl7v2` 0.1.146, and
`fhir-types` 0.1.128, `openehr-mapping-core` 0.1.128, `ferrobridge-fhirpath`
0.1.128 and `hl7v2-types` 0.1.127 stay where they are. A crate version an
entry below names is the step at which that change came in.

### Added

- Every CDM row `etl fhir` writes names the FHIR resource it was mapped from
  (#409): the bridge schema's `resource_origin` table records each
  composition's resource type, id and `meta.versionId` in the commit's
  transaction, and `CdmWriter::origins_of_row` and `rows_of_resource` look a
  row's resources and a resource's rows up. `cdm init` adds the table.
- `ferrobridge_eu_laboratory.context` targets HL7 Europe Laboratory Report
  2.0.0 over the published `KDS_Laborbericht` template: the laboratory
  result becomes a `DiagnosticReport-eu-lab` that references one
  `Observation-resultslab-eu-lab` per analyte and one `Specimen-eu-lab` per
  specimen. The round trip asserts each profile's canonical and elements:
  the report's identifier, status, code, effective time, conclusion and
  references; the result's status, `laboratory` category, code, quantity,
  interpretation and method; the specimen's type, accession identifier,
  received time and collection. The mapping library's `eehrxf_lab` context
  is recorded as refused (#1235). The testkit exposes the template as
  `KDS_LABORBERICHT_OPT` (#116).
- `ferrobridge-term` 0.1.135 takes the client credentials token of
  `ferrohealth-smart` as its `TokenProvider` behind the new `smart` feature
  (#1227): `smart::SmartToken`, built from a `TokenSource`, sends the cached
  token and drops one the server refuses with `401`, so the repeated request
  carries a token fetched anew. The server's terminology lane uses it in
  place of its own adapter. `ferrobridge-hl7v2` 0.1.144 and
  `ferrobridge-validator` 0.1.135 move with it.

- The first HL7 Europe profile context: `ferrobridge_eu_condition.context`
  targets Base and Core 2.0.0 `condition-eu-core` over the published
  `KDS_Diagnose` template, with the published diagnosis, qualifier and
  composition model mappings and FerroBRIDGE's extensions for the profile's
  `assertedDate` extension and `onsetDateTime` slices and its canonical. The
  round trip asserts the code, both slices, `clinicalStatus` and
  `verificationStatus` (#116).
- `ferrobridge mapping check --vocabulary` checks every literal concept id of
  the OMOCL files against the vocabulary loaded in the `[cdm]` database: a
  literal the vocabulary does not hold, or whose domain is not one the CDM
  field definitions name for its column, is a diagnostic (#97).
- `ferrobridge_eu_patient.context` targets HL7 Europe Base and Core 2.0.0
  `patient-eu-core` over the published `KDS_Person` template, loading the
  person chain of the KDS person context with a gender extension that names
  the EU profile in place of the MII one and leaves out the German
  gender-amtlich extension. The round trip asserts the required `name` and
  `birthDate`, `gender` and the canonical (#116).
- The profile package set pins `hl7.fhir.eu.laboratory` 2.0.0 and
  `hl7.fhir.eu.mpd` 1.0.0, the HL7 Europe Laboratory Report and Medication
  Prescription and Dispense guides the EU profile contexts target, fetched
  with their provenance by `scripts/vendor/profile-packages.sh`; every
  package they depend on was already in the set (#116).
- The Data Quality Dashboard's seven temporal plausibility checks run in Rust
  beside its conformance and completeness checks (#1222):
  `measureObservationPeriodOverlap`, `plausibleTemporalAfter`,
  `plausibleDuringLife`, `withinVisitDates`, `plausibleAfterBirth`,
  `plausibleBeforeDeath` and `plausibleStartBeforeEnd`, each planned where the
  Dashboard's v2.9.0 settings enable it, with its threshold, and translated
  from its SQL template, which `scripts/vendor/dqd.sh` now vendors.
  `dq check` and the post-load step of `etl run` report them. A person whose
  year of birth is 0, as a placeholder `PERSON` row carries, has no birth date
  for these checks instead of failing them.
- `[cdm.pseudonymisation]` pseudonymises every row the CDM writer writes
  (#410): the columns the CDM field definitions describe as a link back to the
  source carry an HMAC-SHA-256 pseudonym under a `_file` secret key, stable
  across runs so incremental loads join, the provider's name, `npi` and `dea`
  and a location's address are NULL, and `date_shift_days` moves every date
  of a person by one per-person shift, so intervals within a person stay
  intact. The Integrate and Operate pages state what it does not de-identify.
- `cdm init` and every `etl run` and `etl fhir` count the rows of each CDM
  table whose ids the bridge assigns that no entry of its side table owns,
  rows another load wrote, and warn of each table; the run report carries the
  counts as `foreign_rows` (#240). The Operate page states that one bridge owns
  the tables it writes and that era ids are not stable across rebuilds.
- `ferrobridge-hl7v2` 0.1.143 serves a consumer of its listener and parser
  alone. `parse::structure::structure_declared` selects the structure
  MSH-9.3 names over the message definition where the two disagree, so an
  IHE ITI-8 `ADT^A05^ADT_A01` groups by the A01 structure (IHE ITI TF-2
  §3.8.4.1.2.1; HL7 v2.5.1 chapter 2 §2.15.9.9) (#1217).
  `parse::ErrorCode::UnknownKeyIdentifier` is table 0357's `204` (#1218).
  `mllp::Connection::peer` gives a handler the address of its connection's
  peer (#1220). `map` and its dependencies (`fhirconnect`,
  `ferrobridge-term`, `fhir-types` and the openEHR crates) sit behind the
  default `map` feature, so `default-features = false` drops them (#1221).
  A consumer that matches `ErrorCode` exhaustively adds the new variant.
- A write the facade makes for an authenticated caller states that caller as
  the version's committer, as ITS-REST 1.1.0 recommends ("provision these
  headers based on authentication and authorization runtime data"): a
  single write sends `openehr-audit-details` with `committer.name` set to the
  token's `sub` (or the Basic user-id) and a `committer.external_ref` in the
  issuer's namespace, and a transaction states the same committer in every
  `UPDATE_AUDIT` of its CONTRIBUTION. `system_id` keeps naming the bridge.
  A write no caller made (an HL7 v2 message, an open surface) still commits
  under the bridge's name. Reads still reach the CDR under the bridge's own
  credential (#532).
- `[auth] mode = "introspection"` with an `[auth.introspection]` table
  checks opaque access tokens by OAuth 2.0 Token Introspection (RFC 7662)
  through `ferrohealth-smart`'s introspector: each token is posted to the
  issuer's introspection endpoint under the bridge's client authentication
  (`[auth.introspection.client]`) or a client credentials token
  (`[auth.introspection.bearer]`), an active answer with `scope`,
  `client_id` and `exp` admits the caller with its scopes and `patient`
  context, the answer is held until its `exp` and at most
  `cache_max_age_seconds`, an inactive token answers `401` and an endpoint
  that fails `503` (#533). The Operate configuration page lists the keys.
- `ferrobridge etl fhir PATH` loads FHIR R4 resources, a Bundle or an NDJSON
  file, into the CDM with no CDR (#1209, decided on #407): each resource maps
  through the FHIRconnect set into an openEHR composition held in memory,
  which the OMOCL set maps to CDM rows the writer commits. The composition's
  identifiers derive from the resource's type, id, `meta.versionId` and
  subject, so a re-run writes the same rows, and the run report counts the
  resources read, mapped, unmapped and refused. `[etl] aql` becomes optional
  at load; `etl run` refuses to start without it.
- `ferrobridge vocab load DIR --schema NAME` loads an OHDSI Athena vocabulary
  download into the vocabulary tables of the CDM schema (#233). It takes the
  nine files every download carries and `SOURCE_TO_CONCEPT_MAP.csv` when
  present, replaces each table in a transaction of its own through `COPY`
  with the column list from the header row checked against the CDM
  definitions, names every other file and leaves it alone, and prints the
  rows per table and the vocabulary version. The format is the one the Athena
  application writes, read from its source at a pinned commit and vendored
  under `docs/specs/athena/` by `scripts/vendor/athena.sh` (#88). The Operate
  pages describe the load and the vocabulary licences you accept.
- FHIRconnect converts `DV_ORDINAL` against `CodeableConcept`
  (`DV_ORDINAL.adoc` §CodeableConcept, #93): the coding carries the symbol,
  and going into openEHR the ordinal value is the one the template's
  `C_DV_ORDINAL` lists for the symbol's code. A symbol the template does not
  list, or a node whose template lists no options, is refused.
  `fhirconnect` 0.1.191 adds `RmValue::Ordinal`, `lens::ordinal` and a
  fifth parameter to `cell::put`, the node's ordinal options; a caller of
  `cell::put` passes `&[]` where it has none.
- An OMOCL mapping's `provider_id` and `visit_detail_id` now write (#243):
  the record graph names a `PROVIDER` by the text the mapping reads and a
  `VISIT_DETAIL` by the composition's visit and that text, and the CDM
  writer resolves or creates each row inside the composition's transaction,
  the visit detail taking its person, concept, dates and type concept from
  the visit. A record that names a visit detail without a visit is refused.
  The bridge schema gains the `provider` and `visit_detail` key tables, which
  `cdm init` creates on an existing schema.
- The OMOCL `Death` target writes its `DEATH` row (#1208): the row takes the
  person's `person_id` as its id, the newest composition that writes one gives
  it its columns, and removing that composition restores the row of the
  writer that remains. `cdm init` adds the `death_row` side table and lets
  several compositions of a person record a `DEATH` row.
- The Data Quality Dashboard's six completeness checks run in Rust beside its
  conformance checks (#405): `measurePersonCompleteness`,
  `measureConditionEraCompleteness`, `measureValueCompleteness`,
  `standardConceptRecordCompleteness`, `sourceConceptRecordCompleteness` and
  `sourceValueCompleteness`, each planned where the Dashboard's v2.9.0
  settings enable it, with its threshold, and translated from its SQL
  template. A run now carries the Dashboard's not-applicable status: a check
  of a missing or empty table, or of a missing or unpopulated field, is
  neither failed nor passed and names why.
- `ferrobridge dq check` runs the ported Data Quality Dashboard checks against
  the database `[cdm]` names and prints the failing checks and the counts, or
  with `--format json` the run in the Dashboard's own result fields
  (`CheckResults`, `Overview`, `startTimestamp`), so the Dashboard's viewer
  reads it. It exits non-zero when a check fails or cannot be evaluated
  (#406). With `[etl] quality_checks = true`, `etl run` runs the same checks
  over the tables it wrote and adds the verdicts to its report.

### Fixed

- A FHIRconnect mapping can write an `ACTION`'s time (#1226): `$archetype/time`
  under an `ACTION` no longer refuses with `fc-uncarried-tail`, and the engine
  writes and reads it as the action's `time`, the way it carries an
  observation's history origin. A FHIR `Procedure`'s `performedDateTime` now
  reaches `ACTION.time`, and on the `etl fhir` path the
  `PROCEDURE_OCCURRENCE.procedure_date` OMOCL reads from it. `fhirconnect`
  moves to 0.1.192 and `ferrobridge-hl7v2` to 0.1.145. Breaking for a consumer of
  `fhirconnect::engine::rm`: `Carried::HistoryOrigin` is `Carried::EntryTime`,
  and `HISTORY_ORIGIN` and `HISTORY_ORIGIN_KEY` are `ENTRY_TIMES` and
  `entry_time_key`.
- A run rebuilds `OBSERVATION_PERIOD`, `CONDITION_ERA` and `DRUG_ERA` only for
  the persons the bridge writes, so the derived rows another ETL wrote into
  those tables survive it (#1223). `[etl] derived_tables = "whole_table"`
  keeps the whole-table rebuild for a deployment where the bridge is the only
  writer.
- With `[cdm] tls_ca` set, the concept resolver's pool now trusts that CA
  alone, as the CDM writer does (#266). The pool no longer runs its
  PostgreSQL client's own TLS, which added a built-in root set to the CA: it
  reaches the database through a relay on a private Unix socket that
  handshakes with the writer's TLS configuration. A URL that asks for TLS
  names one host and one port; a list of hosts is refused at start.

### Changed

- The bridge and `ferrobridge-term`'s `smart` feature take
  `ferrohealth-smart` 0.7.0 in place of 0.6.0, the line the family moves to
  together: `ferrobridge-term` 0.1.136, `ferrobridge-hl7v2` 0.1.146 and
  `ferrobridge-validator` 0.1.136. No configuration key or behaviour changes.

- The operator console's search answers under the field as you type: a panel
  anchored under the top bar's search asks the console's `/search/answer`
  route and shows the running load's contexts, mapping files and templates
  grouped by kind, five of each, with the words searched for emphasised;
  the arrow keys walk them and Enter opens one. Enter with none chosen, or
  "See all results", opens the new search page (`/search`), which lists
  every match in the page. The console moves to FerroUI 0.4.0, and a
  setting row says where its value came from through FerroUI's own marker
  (#1219, #1176).

## [0.0.12] - 2026-10-25

The FHIRconnect and facade outcomes release. A write through the facade now
shows the client the losses its mapping declared, a transaction names why it
refuses a linked resource, and the FHIRconnect operations answer `502` when
the terminology server fails. FHIRconnect looks up the display of a `DV_TEXT`
that fell back to a code, ranks a direct data-type pair above the text
fallback, and `openehr-mapping-core` exposes the `DV_ORDINAL` options a
template constrains. The `fhir-types` XML codec holds the narrative `div` to
well-formed XHTML both ways. The terminology client gains `$expand`,
`$subsumes`, the `date` input, a caller-built HTTP client for mutual TLS or a
private trust root, and context-aware `$validate-code`, and the operator
console draws the running configuration.

The library crates publish at `fhir-types` 0.1.128, `openehr-mapping-core`
0.1.128, `fhirconnect` 0.1.190, `ferrobridge-term` 0.1.134,
`ferrobridge-validator` 0.1.134, `ferrobridge-fhirpath` 0.1.128 and
`ferrobridge-hl7v2` 0.1.141, and `hl7v2-types` stays at 0.1.127. A crate
version an entry below names is the step at which that change came in.

### Added

- `WebTemplateIndex::ordinal_options` returns the options an OPT 1.4
  `C_DV_ORDINAL` constrains at a `DV_ORDINAL` node, in template order: each
  `OrdinalOption` carries the ordinal `value` and the code and terminology
  of its symbol, and a node with no ordinal constraint answers `None`.
  `openehr-mapping-core` moves to 0.1.127, `fhirconnect` to 0.1.186 and
  `ferrobridge-hl7v2` to 0.1.135 with it (#1090).
- The facade shows a write's declared losses to the client that wrote it: a
  committed transaction entry carries them in `response.outcome`, and a
  single create or update asked for `Prefer: return=OperationOutcome` lists
  them after the committed version, one issue per loss with the FHIRPath in
  `expression` and the openEHR path in `details` (#1115).
- `GET /operator/configuration` answers the configuration the bridge started
  on, behind `[operator]` and the operator scope like the other operator
  routes: every key with its value and its source (the file, the
  environment or the default), and each secret by reference alone (set,
  read from a file, or unset), never its value. The document is
  `ferrobridge_operator_api::configuration::Configuration`, which the
  operator console decodes (#1147).
- The operator console draws the running configuration: a Configuration
  page with the Logging, Mappings and Server and access tabs, a Settings tab
  on the FHIR facade, HL7 v2, the OMOP ETL and each connection, and the
  host and credentials of each upstream in the Connections table. Every
  value is read-only, with its TOML key and whether it came from the
  environment or is the default, and every secret is shown by reference
  alone; How configuration works opens from the line that names the file.
  An empty `[auth] product_scope` is answered as the scope the bridge runs
  on, `__ferrobridge.operator` (#1147).
- `hl7v2-types` (Apache-2.0) and `ferrobridge-hl7v2` (BUSL-1.1) join the
  crate line at 0.1.127, leaving their 0.0.0 name reservations, so the next
  publish ships the HL7 v2 tables and the HL7 v2 face (MLLP framing, MSH-18
  decoding, the positional parser, the acknowledgment and the v2-to-FHIR
  map) on crates.io for other projects to depend on. Each README carries a
  worked example, and the entry points of `ferrobridge-hl7v2` carry tested
  `# Examples`. Pin each exactly, as for every crate of the line (#1131).
- `ferrobridge-term` 0.1.130 sends `ValueSet/$expand` and
  `CodeSystem/$subsumes`, on STU3, R4 and R4B and in a `batch`.
  `Client::expand` takes an `Expansion` (`url`, `valueSetVersion`, `date`,
  `filter`, `offset` and `count`, `includeDesignations`) and answers the
  expanded value set with the nesting of `expansion.contains` kept, each
  entry with its system, version, code, display, `abstract`, `inactive` and
  designations; a value set the server does not know is
  `ExpandOutcome::NotFound` carrying the `OperationOutcome` and its
  `tx-issue-type`, and an expansion the server could not make is a refusal,
  never an empty expansion. `Client::subsumes` answers `SubsumesOutcome`:
  `Equivalent`, `Subsumes`, `SubsumedBy` or `NotSubsumed`.
  `Client::code_system_count` asks
  `GET [base]/CodeSystem?url=<system>&_summary=count`. `ferrobridge-validator`
  moves to 0.1.130 and `ferrobridge-hl7v2` to 0.1.128 with it (#1177).
- `ferrobridge-term` 0.1.131 reaches a terminology server through an HTTP
  client the caller builds: `Client::with_http(config, reqwest::Client)`
  sends every request through it, so a deployment can present a client
  certificate for mutual TLS, trust a private root beside the platform's or
  use a proxy. The configured timeout still bounds each request, and the
  credentials, the retry budget and the typed errors apply as for
  `Client::new` (#1180).
- `ferrobridge-term` 0.1.131 validates a code whose system its context
  implies: `Coded::InContext` sends `ValueSet/$validate-code` with
  `context`, `code` and `display` and no `system`, which R4 and R4B accept
  ("If a code is provided, a system or a context must be provided"), alone
  or in a `batch`. STU3 requires a system for a code, so an STU3 client
  refuses the form with the new `Error::SystemRequired` and sends nothing,
  and `Client::check` answers the same (#1181). `ferrobridge-validator`
  moves to 0.1.131 and `ferrobridge-hl7v2` to 0.1.129 with it.

### Changed

- `fhirconnect` 0.1.188 moves `engine::rm::NULL_FLAVOUR`, `NULL_REASON` and
  `null_flavour_of` to `engine::rm::null_flavour`, which breaks an import of
  them: name them through `engine::rm::null_flavour::` (#1194).
- A transaction entry whose mapping links a resource as a composition of its
  own is refused with `422` and `not-supported`, naming why and the ways that
  commit it: the resource on its own, or as an entry of a `batch`, whose
  entries commit one at a time and follow the link as a single create does
  (#1120).
- `ferrobridge-term` 0.1.130 carries the `date` input of `CodeSystem/$lookup`
  and `ValueSet/$validate-code`: `Client::lookup_at` sends it, and
  `Request::Lookup` and `Validation` gain a `date` field. This breaks a
  struct literal of either: add `date: None` where no date is meant (#1177).
- `SECURITY.md` states the fix-time targets every product of the Ferro family
  commits to, counted from the confirmed assessment: a fixed release within
  7 days for a Critical vulnerability, 30 days for High, 90 days for Medium
  and with the next release for Low, beside the acknowledgement within about
  5 business days and the initial assessment within about 10, both best
  effort as before.

### Fixed

- The `fhir-types` XML codec holds a narrative `div` to well-formed XHTML
  both ways: `xml::to_xml` refuses a `div` that is no well-formed XHTML
  `div` in the XHTML namespace with an `EncodeError` naming its element path,
  such as `Basic.text.div`, and `xml::from_xml` refuses a start tag whose
  attributes are not well-formed XML (no whitespace between two attributes,
  a name that is no XML name, a `<` in a value), in the narrative and in
  every other element, where it accepted them and wrote them back repaired.
  `fhir-types` moves to 0.1.128, `fhirconnect` to 0.1.189,
  `ferrobridge-term` and `ferrobridge-validator` to 0.1.134,
  `ferrobridge-fhirpath` to 0.1.128 and `ferrobridge-hl7v2` to 0.1.140 with
  it (#1178).
- A coding with no `display` written into a `DV_TEXT`, whose value would
  otherwise fall back to the coding's code, is looked up through
  `CodeSystem/$lookup` as one written into a `DV_CODED_TEXT` is: the display
  becomes the value, an unknown code refuses unless
  `[terminology] display_fallback` is set, a failed call refuses, and with no
  server the code stands. `fhirconnect` moves to 0.1.185 and
  `ferrobridge-hl7v2` to 0.1.134 with it (#1188).
- An untyped `dateTime` mapped onto an `ELEMENT` whose value admits
  `DV_TEXT` and `DV_DATE_TIME` converts into `DV_DATE_TIME` whatever the
  template order: a class that pairs with the FHIR type directly outranks
  the text fallback. `fhirconnect` moves to 0.1.181 and `ferrobridge-hl7v2`
  to 0.1.130 with it (#1114).
- `$toopenehr` and `$tofhir` answer `502` with the issue type `transient`
  when the terminology server fails during the run, with the upstream status
  in the diagnostics, as the facade's writes do. A translation the server
  answers with no match stays a `422` (#1119).

## [0.0.11] - 2026-10-24

The operator console release. The console is rebuilt page for page on
FerroUI 0.3.6 and renamed from `ferrobridge-viewer` to `ferrobridge-console`,
so its image, environment variables, compose profile, cookies and page
addresses change: the Changed section below lists each, with what an
operator changes. Release images are scanned before they are tagged, every
release carries a vulnerability record in which each finding is judged, and
the notes state the support period and link the CRA information for users.
FHIRconnect registers the last `mappingCode` functions of the published
library and gains display resolution, `NULL_FLAVOUR`, the `EVENT` choice and
the quantity, temporal, URI, string and interval data-type pairs.

### Added

- The book has a [CRA information for users](https://ferrobridge.eu/docs/evaluate/cra-user-information.html)
  page (#1152): the information and instructions Annex II of the Cyber
  Resilience Act (Regulation (EU) 2024/2847) has accompany each release,
  point by point, from the manufacturer and the vulnerability contact to the
  support period, secure use, updates, decommissioning and the SBOMs. The
  release notes `scripts/release/plan.sh` composes now end with a link to it,
  and the composition refuses when the book does not list the page.
  `SECURITY.md` names the operator console's release tarballs and site
  bundle among the supported artefacts.

- The eighth `mappingCode` function of the published FHIRconnect library,
  `ehrStatusAddExternalREF`, is registered (#1065), so
  `KDS_admin_entry_person.yml` loads in the published person context. It
  writes no template node: it offers each `Identifier` the mapping reads as
  the subject of the EHR, on the new `Outcome::subject` channel
  (`fhirconnect::engine::subject::SubjectIdentifier`), and coming out of
  openEHR it is declared skipped (`SkipReason::EhrStatusSubject`). The
  facade writes it into `EHR_STATUS.subject.external_ref` through ITS-REST
  1.1.0 `ehr_status_update` with `If-Match` on the version it read, before
  the composition is committed, for the identifier of the new
  `[facade] ehr_status_identifier_system` key. An `EHR_STATUS` that names
  another subject answers `409`, a CDR refusal answers through the status
  table with nothing committed, and with the key unset a write whose mapping
  offers identifiers answers `422` naming the key. New for a consumer of
  `fhirconnect`: `MappingFunctions::writes_subject` and `to_subject`, with
  defaults, and the `SkipReason` variant. `fhirconnect` 0.1.180.
- A FHIRconnect mapping that names an `EVENT` node itself, with a FHIR time
  on the other side, writes and reads the event's time (#1059), as
  `types-of-mappings/data-type/EVENT.adoc` §POINT_EVENT and INTERVAL_EVENT
  pairs them. A `dateTime`, `instant` or `date` is a `POINT_EVENT`'s `time`;
  a `Period` is an `INTERVAL_EVENT` whose `time` is `Period.end`, whose
  `width` is the span back to `Period.start` and whose `math_function` is
  the RM default `640|actual|`. A choice element such as `effective[x]`
  picks the class from the alternative going in and from the event's class
  coming out. A FHIR `time`, a period with a missing or partial bound, and a
  non-choice element of the other class are refused; an interval event whose
  `math_function` is not `actual` declares it as a loss going out.
  `WebTemplateIndex::amend` edits one node instance of a built composition
  and validates it again. New variants a consumer matching exhaustively adds
  arms for: `PathError::AbsentInstance`, `Derived::Event`,
  `EngineError::EventTime` and `SkipReason::EventFunctionUncarried`.
  `laboratory_test_result.v1.yml:120` and `:448` no longer warn
  `fc-anchor-without-children`. `openehr-mapping-core` 0.1.126,
  `fhirconnect` 0.1.179.
- FHIRconnect LINKED mappings (#94): a `link` whose FHIR side names a
  resource, such as a Condition's `encounter`, now commits that resource as a
  composition of its own through the context its `meta.profile` names, and
  writes `ehr:/<ehr_id>/compositions/<versioned_object_uid>` into the
  linking composition's `LINK.target`. A facade create or update runs in two
  passes, because ITS-REST 1.1.0 lets the CDR, not the client, assign a new
  composition's id: a probe run finds the linked resources, each is
  committed as a `POST` would commit it (a replay links the composition the
  first delivery produced, and a resource this server already serves links
  where it stands), and the final run writes their URIs. A resource no
  context maps is a declared loss, `skipped-unmapped-link`. A linking commit
  the CDR refuses answers its refusal with a warning naming each linked
  composition it left. A transaction or batch entry that links a resource is
  refused, since a transaction is one `CONTRIBUTION`, and `$validate` runs
  the link without committing. The engine gains the
  `engine::linked::LinkedCompositions` seam (`Seams::with_linked`),
  `SkipReason::UnmappedLink` and `ReferenceError::Link`; a run with no seam
  refuses as before. `fhirconnect` 0.1.174.
- The FHIRconnect engine converts `ELEMENT.null_flavour` against the code
  of the R4 `data-absent-reason` extension both ways (#93), through
  `engine::lens::null_flavour` with GetPut and PutGet property tests and a
  test per entry of its committed table. A tail on the element reaches
  `null_flavour` as the `_null_flavour` family of the node the element
  shares with its value, with `_null_reason` beside it. FHIRconnect
  `NULL_FLAVOUR.adoc`'s table is no function; the cell reads it with the
  openEHR terminology's null flavours (271 "no information", 253
  "unknown"), keeps a FHIR code with no flavour of its own in
  `null_reason`, and refuses a code outside either set. **Breaking:**
  `SkipReason` gains `NullReasonUncarried`, the declared loss of a
  `null_reason` that names no code, so a consumer that matches `SkipReason`
  exhaustively adds the arm. `fhirconnect` 0.1.176.
- A FHIRconnect mapping can now name the origin of an observation's
  history, `$archetype/data/origin`, which no Web Template node carries
  (#95). The engine writes it as the Simplified Formats `history_origin` of
  the observation and reads it back from `HISTORY.origin`. An `OBSERVATION`
  whose `HISTORY` carries events, each with an `ITEM_LIST`, now round-trips
  under both lens laws against a synthetic template: going out each event
  becomes its own resource (the FHIRconnect hierarchy split), and the origin
  and each event's time keep their offset in both directions. The round-trip
  pass list gains `ferrobridge_observation_events` (5 of 5). `fhirconnect`
  0.1.171.

- Going into openEHR, a coding that carries no display now has its display
  resolved through `CodeSystem/$lookup` on the `[terminology]` server
  (#95), as the FHIRconnect `DV_CODED_TEXT` page recommends. A found
  display becomes the `DV_CODED_TEXT` value. A code the server does not know
  refuses the resource unless `[terminology] display_fallback = true`
  (`FERROBRIDGE__TERMINOLOGY__DISPLAY_FALLBACK`) writes the code instead. A
  failed call refuses either way, carrying the upstream status. With no
  terminology server the code stands as before, the page's alternative "if
  a term server is not an option". Lookups join the translations in one
  call or one `batch` per round. The FHIRconnect terminology seam gains
  `lookup` and `display_fallback`, both with refusing defaults. The engine
  answers `EngineError::UnknownDisplay` and `EngineError::DisplayLookup`.
  `fhirconnect` 0.1.170.
- Five more `mappingCode` functions of the published FHIRconnect library
  are registered (#95). `timingToDaily` writes a frequency per one unit of
  time as the `1/<unit>` frequency of the daily timing cluster (or an
  interval of them with `frequencyMax`), one event per longer period as the
  interval between doses, and the one time of day. `dosageQuantityToRange`
  writes a dose `Range` as an included `DV_INTERVAL<DV_QUANTITY>`.
  `rangeToText` writes a rate `Range` as the text `<low> <code> - <high>
  <code>`, the only form the rate element admits beside a quantity.
  `ratio_to_dosage` and `ratio_to_dosage_action` write a rate `Ratio` (R4's
  "500ml over 2 hours") as the rate per unit of time and the administration
  duration. Every quantity and range converts through the engine's
  `DV_QUANTITY` and `DV_INTERVAL<DV_QUANTITY>` cells, a rate divides and
  multiplies exactly or is refused, and each function refuses what it
  cannot carry. A port onto a polymorphic `ELEMENT` now
  reads only the value node whose `_type` matches. The library's
  `dosage.v2.yml`, `dosage.v2.BackboneElement.yml` and
  `timing_daily.v1.yml` now load, so the medication statement context gets
  to compile. Its refusals there are recorded on #101. It landed in
  `fhirconnect` 0.1.169 beside #1076, with no version of its own.
- The FHIRconnect engine converts a scalar `Integer` or `Integer64` tail
  against FHIR `integer` and a scalar `Real` tail against `decimal` both
  ways (#1081), through `engine::lens::scalar` with GetPut and PutGet
  property tests; going out these refused with no cell. A value outside
  FHIR's 32-bit `integer` is refused going out, and a decimal whose text
  the `Real` cannot render back (`5.40`, `1e3`) is refused going in, where
  it was rounded to the nearest binary number with no loss declared.
  `fhirconnect` 0.1.173.
- The FHIRconnect engine converts `DV_QUANTITY` against `Quantity`, `decimal`
  and `integer`, and `DV_COUNT` against `integer`, `Quantity` and `Count`
  (#93), each a lens with GetPut and PutGet property tests over the tables of
  FHIRconnect `DV_QUANTITY.adoc` and `DV_COUNT.adoc`. Where a table is silent
  or contradicts R4, the cell decides and refuses rather than drops: the UCUM
  system is written beside a code (R4 `qty-3`), `units_display_name` is the
  counterpart of `unit`, and a `magnitude_status` no comparator states, a
  magnitude with more places than its `precision`, a count outside FHIR's
  32-bit `integer` and a comparator into a count are typed refusals.
  `FhirKind`, `FhirValue` and `RmValue` gain variants, so a consumer that
  matches them exhaustively adds the arms. `fhirconnect` 0.1.163.
- A FHIRconnect PROGRAMMED mapping now runs a registered function (#95).
  `fhirconnect::engine::library::Library` is the registry the crate ships,
  and the server hands it to the loader, the compiler and every run. A
  function declares the openEHR ports it reads and writes below the
  mapping's `with.openehr`, and the compiler resolves each port against the
  template at load: a port the template lacks is `fc-unknown-template-node`,
  one below a repeating node `fc-repeating-function-port`, and ports under a
  mapping with no openEHR side `fc-unanchored-function-port`. The first two
  functions of the published library are registered:
  `dosageDurationToAdministrationDuration` (`Timing.repeat.duration` and its
  unit against the administration duration) and `timingNonDaily` (a timing
  once per week, month or year against the interval of the non-daily
  timing), both converting through the engine's `DV_DURATION` cell and
  refusing what they cannot carry. The library's
  `timing_non_daily.yml` now loads in every published context. Breaking for
  consumers: `MappingFunctions` takes the FHIR element and the port values,
  `Method::Programmed` carries its ports, and `MappingCodeRegistry` gains
  `ports`. `fhirconnect` 0.1.166.
- Every published FHIRconnect context now has its operational template in
  the tree (#258). Nine KDS templates join the three already vendored, each
  fetched by its own `scripts/vendor/kds-*-opt.sh` from the openFHIR commit
  `docs/VERSIONS.md` pins, with a sha256 and a `PROVENANCE.md`: Fall einfach,
  Laborbericht, Medikationseintrag, Medikamentenverabreichungen, Person
  Pseudonymisiert, Prozedur, Studienteilnahme, Todesursache and Vitalstatus.
  The `fhirconnect` suite compiles all 13 contexts verbatim against their
  templates and pins each verdict. None compiles: ten stop at load on a
  reference the library cannot resolve, three are refused at compile, and the
  EHDS laboratory template the library ships does not parse. A context that
  compiles joins the mapping-library pass list on its own. The list stays at
  10 of 107.
- The FHIRconnect engine converts `DV_TIME` against `time` and `DV_DURATION`
  against `Duration` (#93). The duration cell runs the UCUM to ISO 8601
  bridge of FHIRconnect `DV_DURATION.adoc`, the eight
  `CommonUCUMCodesForDuration` rows as one committed table: a duration of
  several components reads in its smallest one by the factors UCUM fixes, a
  code outside the bridge, a comparator and a system other than UCUM are
  typed refusals, and `ms` is a one-way row. The time cell moves the text
  unchanged, gives the ISO 8601 basic form its separators, and refuses a time
  with an offset or with no seconds, which R4 `time` cannot state.
  `fhirconnect` 0.1.164.
- The FHIRconnect engine converts `DV_URI` against `url`, and `DV_MULTIMEDIA`
  and `DV_PARSABLE` against `Attachment` (#93), from FHIRconnect
  `DV_URI.adoc`, `DV_MULTIMEDIA.adoc` and `DV_PARSABLE.adoc`. A parsable
  value travels base64 encoded as `Attachment.data`, its formalism as the
  content type only when it is itself a media type (the page gives no table),
  and a multimedia `integrity_check` is `hash` only for SHA-1, the algorithm
  R4 names. A compressed multimedia value is refused going out, since an
  `Attachment` has no field for the algorithm, and an attachment with data and
  no size takes the decoded length, a one-way row. `fhirconnect` now depends
  on `base64`. `fhirconnect` 0.1.165.
- A FHIRconnect mapping writes a `Coding`, an `Identifier` or a `Reference`
  into an openEHR `String` attribute and reads it back (#93), the cells of
  FHIRconnect `String.adoc`: a coding travels as `system::code`, an
  identifier as `system::value`, and a reference as its identifier, or as its
  `reference` string coming in when it has none, a one-way row. Text holding
  `::` that would read back as another system and code is refused. Before, a
  tail on a `String` attribute against those elements refused with no cell.
  `fhirconnect` 0.1.166.
- The FHIRconnect engine converts `DV_INTERVAL<DV_QUANTITY>` against `Range`
  (#93), the `Range` table of FHIRconnect `DV_INTERVAL.adoc`, each bound
  through the `DV_QUANTITY` cell. An absent bound is the unbounded side, as
  the `Period` cell reads it, and an excluded bound or a bound with a
  comparator, which no `Range` states (R4 `sqty-1`), is refused. A node the
  Web Template types `DV_INTERVAL<DV_DATE_TIME>` or `DV_INTERVAL<DV_QUANTITY>`
  now reaches its cell and its pairs by the class `DV_INTERVAL`; before, the
  generic name matched no cell and a run over such a node refused.
  `fhirconnect` 0.1.167.
- The shipped `datatype-pl-to-location` supplement writes PL.11, the
  assigning authority, into the `identifier.assigner` of each location level
  the PL carries (#345). The guide's two PL.11 rows address all six levels
  with a `[1-6].` prefix the guide's notation does not define, so the
  interpreter still refuses them as `unsupported-target`; the supplement
  spells them as one row per level under that level's condition. The
  vendored `hl7v2` corpus loses 22 `unsupported-target` outcomes.
- `ferrobridge-hl7v2` ships message maps for 18 HL7 v2 structures the
  v2-to-FHIR guide has none for (#637): ADT_A15, ADT_A16, ADT_A21, ADT_A39,
  ADT_A44, ADT_A45, ADT_A60, BAR_P02, BAR_P12, DFT_P03, DFT_P11, MDM_T01,
  OMG_O19, OUL_R23, OUL_R24, PPR_PC1, RDE_O11 and REF_I12. Each takes the
  rows of a guide message map (or the shipped OUL_R22 map) for the segments
  it shares, at its own group paths, so the guide's segment maps apply, and
  its description names the map it composes. A supplement for ADT_A06 names
  the guide's `ADT_A01.PD1` row `ADT_A06.PD1`, so ADT_A06 messages map too.
  The `hl7v2` corpus gains the 56 messages, to 510 of 511.
- The HL7 v2 face reads a batch file (#642). A frame that opens with FHS or
  BHS is split by the HL7 v2 chapter 2 §2.10.3 structure into its batches
  and messages, each message is answered as if it had arrived alone, and
  the acknowledgments return in one response batch whose headers echo the
  file's FHS-11 and BHS-11 and whose BTS-1 counts them (§2.10.3.2). A
  trailer count the file contradicts is a logged warning, and a file whose
  segments stand outside the structure is not answered.
  `ferrobridge-hl7v2` gains the `batch` module. The ReportStream
  `sample-batch-pdi-20210608-0001.hl7` file now passes the `hl7v2` corpus.
- The HL7 v2 parser counts a valued repetition past a field's cardinality,
  a valued component past its data type's components and a valued
  subcomponent past its component's data type, as the new
  `extra-repetition`, `extra-component` and `extra-subcomponent` outcomes
  (#295). HL7 v2 chapter 2 §2.6 tells a receiver to ignore such
  constituents, so none refuses the message and each value stays in the
  parsed message. Components are checked against the v2.9.1 data types
  only, since the tables of earlier versions carry no component tables.
- A FHIRconnect mapping with no `type` onto an `ELEMENT` whose value admits
  several data types converts the `ELEMENT`'s own value, then runs its
  `followedBy` children (#544), as FHIRconnect `FollowedBy.adoc` orders them
  ("after the parent mapping method has been executed"). The compiler picks
  the value alternative whose class lists the FHIR type earliest in
  `resolve::derive::PAIRS`, the first in template order on a tie (our own
  design), and the program carries it as `Derived::Value`; such a mapping was
  an anchor that wrote nothing. The statutory insurance identifier of the
  library's `versicherungsinformationen.v0` now round-trips in the KDS person
  chain as a `DV_IDENTIFIER`, and the two `collected` mappings of
  `specimen.v1` no longer warn `fc-anchor-without-children`. `Derived` gains
  a variant, so a consumer that matches it exhaustively adds the arm.
  `fhirconnect` 0.1.158.
- `fhirconnect::operations::run::to_fhir` takes the id of the mapped
  resource from a caller-supplied identity seam when the seams carry one
  (#619): `Seams::with_resource_identity` over the new
  `engine::seam::ResourceIdentity` trait, which answers a
  `ResourceRequest` (the resource type, the template, the composition's
  `OBJECT_VERSION_ID` and the `id` the mapping wrote). A seam that refuses
  ends the run with `OperationError::Identity`, and an id outside the R4
  `id` grammar with `OperationError::InvalidId`. Without a seam the id still
  derives from the written `id` or the composition's `versioned_object_uid`.
  FHIRconnect `engine/id-management.adoc` has the engine maintain its own
  resource ids and keep an export's ids the same every time; the seam is
  where a caller's identity store does that. `OperationError` gains two
  variants, so a consumer that matches it exhaustively adds the arms.
  `fhirconnect` 0.1.156.
- `[auth] scopes_supported`: the scopes the bridge honours, listed as
  `scopes_supported` in the SMART discovery document, which "the server
  SHALL support" (SMART App Launch 2.2.0, Conformance, Metadata); each
  value is one scope token, checked at load (#1007).

### Changed

- The operator console moves to FerroUI 0.3.3 (`ferrohealth-ui = "=0.3.3"`,
  #1154) with the library's `split` feature on, since its site builds with
  `cargo leptos build --split`. The parts the 0.3.2 rewrite drew stand-ins
  for are now drawn as designed (#1146): the Bridge group of the navigation
  and the dashboard's flow and Upstreams card take the design's `flame`,
  `message-square`, `table-2` and `plug` glyphs; every state a table cell,
  a fact or a title shows is the F12 state mark; a context file's subtitle
  bolds its resource type and links its template. The Files tab's Language
  and Owner filters are the library's filter menu: a checkbox per choice
  with the number of files it keeps, sent with the find words, so
  `?owner=console&owner=provisioned` names several choices and an address
  with one value keeps working.
- The operator console moves to FerroUI 0.3.4 (`ferrohealth-ui = "=0.3.4"`,
  #1155), which carries the two parts the 0.3.3 move still drew stand-ins
  for. The dashboard's flow draws the design's `send` glyph for the HL7 v2
  senders and `book-open` for the terminology server, and its head offers
  How it is drawn, which opens the How the flow is drawn dialog: each state
  the flow draws, its line and what it means. The mapping editor and the
  playground's JSON input take keys from the first paint, before the page
  hydrates.
- The operator console moves to FerroUI 0.3.5 (`ferrohealth-ui = "=0.3.5"`,
  #1166). The console draws no part 0.3.5 changes, so its pages look and
  behave as before.
- The operator console moves to FerroUI 0.3.6 (`ferrohealth-ui = "=0.3.6"`,
  #1168). The console draws no activity chart, the one part whose interface
  0.3.6 changes, so its pages look and behave as before.

- Both container images name their manufacturer: the
  `org.opencontainers.image.vendor` label and index annotation of
  `ghcr.io/ferrohealth/ferrobridge` and `ghcr.io/ferrohealth/ferrobridge-console`
  read `Cadasto B.V.` where they read `FerroBRIDGE` (#1152).

- A release's notes end with its support period (#1149): the month and year
  until which Cadasto B.V. keeps publishing security fixes, five years from
  the release date (CRA Art 13(8) and (19)). The release lane refuses a cut
  whose `### Security` entries name no `GHSA-` advisory or `security/vex/`
  statement, or that mixes security and functional changes without saying
  why (CRA Annex I Part II(2)); `scripts/release/preflight.sh vX.Y.Z` runs
  the same checks before the tag. `SECURITY.md` adds `info@cadasto.com` as a
  reporting route and describes the advisory each fix is published with.
- The `ferrobridge` and `ferrobridge-console` images of a release are tagged
  only after a Trivy scan of each pushed digest finds no fixable HIGH or
  CRITICAL vulnerability (#1149), and a release carries
  `ferrobridge-vX.Y.Z-vulnerability-record.json`: every finding of a full
  scan of both images and the server tarballs, joined with the OpenVEX
  statement under `security/vex/` that judges it. The release is refused
  while a finding has none. `security/vex/rust-advisories.openvex.json`
  publishes the argument for each advisory `deny.toml` accepts, and the
  published images are scanned every week with those documents applied.
- **Breaking:** the operator console is renamed from `ferrobridge-viewer`
  to `ferrobridge-console` (#1133), as every FerroHEALTH product names its
  operator UI. The crate and its binary are `ferrobridge-console`
  (`app/ferrobridge-console`), the image is
  `ghcr.io/ferrohealth/ferrobridge-console`, built by the reusable
  `release-console.yml` from `docker/console/Dockerfile`, and the
  `ferrobridge-viewer` image is no longer built. Upgrade note: change the
  image reference to `ghcr.io/ferrohealth/ferrobridge-console`; rename the
  environment variables from `FERROBRIDGE_VIEWER__` to
  `FERROBRIDGE_CONSOLE__` and `FERROBRIDGE_VIEWER_CONFIG` to
  `FERROBRIDGE_CONSOLE_CONFIG`; in `compose.yaml` the profile and service
  `viewer` are `console` and the secret file
  `secrets/viewer_oidc_client_secret` is
  `secrets/console_oidc_client_secret`, mounted at
  `/run/secrets/console_oidc_client_secret`; the compose variables
  `FERROBRIDGE_VIEWER_PORT` and `FERROBRIDGE_VIEWER_OIDC_CLIENT_SECRET_FILE`
  are `FERROBRIDGE_CONSOLE_PORT` and
  `FERROBRIDGE_CONSOLE_OIDC_CLIENT_SECRET_FILE`. The session, sign-in and theme
  cookies are renamed from `ferrobridge_viewer_*` to
  `ferrobridge_console_*`, so every operator signs in again after the
  upgrade and the theme starts from the system's. The CI job and the build
  scripts follow (`console`, `scripts/release/console-site.sh`,
  `console-tools.sh`, `scripts/checks/console-bundle.sh`,
  `console-paths.sh`).

- **Breaking:** the operator console is drawn anew on FerroUI 0.3.2
  (`ferrohealth-ui = "=0.3.2"`, #1143, FerroHEALTH/FerroUI#161), page for
  page from the FerroBRIDGE design. It runs in Leptos islands mode: the
  server draws every page whole and the browser hydrates only the menus,
  the code editor and the JSON input, each island loaded lazily from its
  own chunk (the entry bundle measured 316603 bytes brotli-compressed). The
  pages are the dashboard with the flow, the Mapping set with its Contexts,
  OMOCL, Templates, Files and Diagnostics tabs, each mapping file with its
  Program tab, each template, the editor, the playground with its
  `$tofhir`, `$toopenehr` and `$validate` tabs, the FHIR facade, HL7 v2,
  OMOP ETL, Connections, Your preferences and About. Upgrade note: the
  addresses moved, and an old bookmark answers the page-not-found page:
  `/files` is `/mappings/files`, `/files/{path}` is
  `/mappings/files/{path}`, `/edit` is `/mappings/new`, `/edit/{path}` is
  `/mappings/edit/{path}`, `/validate` is `/playground/validate`, and
  `/capability` is `/facade/capability` and `/facade/security`.
- **Breaking:** the console registers no server function. Every action (a
  preference, a reload, a check, a save, a playground run) is a plain form
  post to its page's own address, which the server answers with the page it
  draws, so every action works before any WebAssembly arrives. Upgrade
  note: the console's `/api/…` server-function routes no longer exist;
  the console has no API, and a script reads the bridge's operator API.
- **Breaking:** the theme toggle is gone from the top bar. The theme is set
  in the user menu and in Your preferences alone. Your preferences has
  three tabs (Appearance, Language and region, Keyboard), and each choice is
  kept in a cookie of its own for a year: `ferrobridge_console_theme`,
  `_density`, `_motion`, `_language`, `_week-start` and `_hints` (under
  `__Host-` when the cookies are secure), with Reset to defaults clearing
  them. The sidebar folds to a rail, kept in `ferrobridge_console_sidebar`.
  Upgrade note: every operator chooses the theme again; nothing to
  configure.
- **Breaking:** a sign-out with no `end_session_endpoint` configured lands
  on the new signed-out page, `/signed-out`, instead of the sign-in. A
  sign-in the provider refused, could not complete, or a full session pool
  now draws the sign-in card with what happened and the way on, with the
  status `401`, `502` or `503`. Upgrade note: nothing to configure; a
  monitor that followed the sign-out to `/` follows it to `/signed-out`.
- The editor saves a draft with LF line ends: a text area posts its line
  breaks as CRLF (HTML Living Standard §4.10.11), and the console reads the
  draft back with the LF the editor shows, so the bytes saved are the bytes
  you edited. A `$toopenehr` answer in the playground shows the composition
  its `composition` parameter carries, with the issues of its `outcome`
  above it, and the template is a choice of the running set's templates.
  The Settings tabs and the Configuration page of the design wait for the
  operator API's configuration document (#1147); the design's navigation
  glyphs, its state words and a subtitle with markup wait for FerroUI
  (#1146).
- The workspace builds with Rust 1.99.1 in place of 1.98.1, and the MSRV
  stays at 1.98: the FerroHEALTH family builds with the latest stable
  toolchain and declares the release before it as its MSRV. Clippy 1.99's
  new `assert_is_empty` lint is answered in the tests it names, which moves
  `fhirconnect` to 0.1.179 with no API change, since its unit tests live
  under `src/`.

- Every word the operator console shows now comes from its catalog
  (#956): the faults and refusals it draws in a page, the severity of a
  diagnostic, and the plain-text answers of sign-in, sign-out and a
  request from outside its pages, which follow the request's
  `Accept-Language` like the pages do. English is the one catalog, so the
  words are unchanged, and a language joins as one catalog file. The
  stray-literal check in CI now holds the console to no string outside the
  catalog, with a reason recorded for each protocol token it allows.
- A reference the facade could not fetch now refuses the request with
  `502 Bad Gateway` when a mapping reads it (#94): a sending site that
  answers a status other than `404` or `410`, times out, or answers a body
  that is not the referenced resource, and a CDR read that fails, are
  upstream failures, which `engine/Fail.adoc` does not let a mapping drop.
  The single create and update, a transaction and `$validate` all answer
  it, and the `OperationOutcome` names the reference and the upstream
  status. A resource the sending site or this server does not hold stays a
  declared skip.
- The container lane runs the reference CDR at FerroEHR 5.1.0, which serves
  demographic AQL rooted at `PERSON`, `ORGANISATION` and `ROLE` (#965). The
  facade's party search runs `identifier`, `name`, `_id` and `_count` on
  `Patient`, `Practitioner`, `Organization` and `PractitionerRole` against it
  and finds the parties the test created, paged and with a deleted party
  left out. A search configured over `GROUP`, `AGENT` or
  `PARTY_RELATIONSHIP`, which the CDR refuses, answers `501 not-supported`
  naming the Cadasto experimental AQL demographic extension.
- The FHIRconnect engine's data-type cell dispatch is a module folder,
  `engine::cell` with the held-value readers in a child module (#1079),
  under the file-length threshold. Behaviour and public API are unchanged.
  It landed in `fhirconnect` 0.1.170 beside the display lookup (#95), with no
  version of its own.
- The operator console takes FerroUI 0.2.0 and reads every word it hands
  FerroUI from its catalog at run time (#956): table captions, column
  headers, pager nouns with their plurals, navigation, fields, dialogs and
  page titles come from `locales/en/ferrobridge-viewer.ftl`, and the
  stray-literal baseline drops from 384 to 78 literals. English remains the
  only locale.
- `openehr-mapping-core` 0.1.121 parses a mapping header's
  `spec.openEhrConfig.archetype` through the `openehr-base` BASE 1.2.0
  `ArchetypeId` and drops its own copy of the grammar (#1026). The accepted
  form is unchanged: FHIRconnect v1.0.0 writes the header's archetype as
  `openEHR-EHR-ACTION.informed_consent.v0` and never names a namespaced
  ADL 2 id, so the namespaced form and a full version stay refused (our own
  design). Breaking for a consumer that matches on `ArchetypeIdError`: its
  `Shape`, `QualifiedRmEntity`, `DomainConcept` and `VersionId` variants are
  gone, and a refusal is now `Lexical`, carrying the `openehr-base`
  `IdError` as its source, or `VersionRange` for a version past `u32`.
  `ArchetypeId::base` returns the `openehr-base` value. `fhirconnect`
  0.1.163 renders the new requirement.
- **Breaking:** the facade, the operator API and the CDR and terminology
  lanes authenticate through `ferrohealth-smart` 0.1.0, the FerroHEALTH
  family's SMART and OAuth 2.0 resource-server crate (#981). Its sections
  replace the bridge's own, so a deployment changes these keys:
  - `[auth]` is on by default (`enabled = true`). `serve` refuses to start a
    facade, an operator API or a FHIRconnect operations lane until `[auth]`
    names `issuer` and `audience`, or until `enabled = false`
    (`FERROBRIDGE__AUTH__ENABLED=false`) serves them open. A server that
    serves only `/` and the health routes, and the jobs, read no `[auth]`.
  - `auth.audience` is a list (`audience = ["https://…/fhir"]`, and
    `FERROBRIDGE__AUTH__AUDIENCE='["https://…/fhir"]'`); a token's `aud`
    must contain one of them.
  - `auth.jwks_refresh_interval_ms` becomes `auth.jwks_refresh_interval_seconds`
    (default `60`), and `auth.jwks_max_age_seconds` (default `600`) is new:
    a key set older than that is read again before a token is checked, so a
    key the issuer withdrew stops verifying (#972).
  - `auth.algorithms` defaults to `RS256`, `RS384`, `PS256`, `PS384`,
    `ES256` and `ES384`, where it was `RS256` and `ES256`.
  - `auth.issuer` may be plain `http` on a loopback host; elsewhere it stays
    `https`.
  - `auth.operator_scope` becomes `auth.product_scope`, and its default
    `ferrobridge.operator` becomes `__ferrobridge.operator`, the extension
    form SMART App Launch 2.2.0 gives a scope (a string starting with `__`
    or a full URI); any other value refuses the start. Grant the new scope
    in the authorization server before you upgrade.
  - New in `[auth]`: `[[auth.issuer]]` tables for several trusted issuers,
    `[[auth.basic.users]]` for HTTP Basic callers with an Argon2id
    `password_hash` (or `password_hash_file`) and their `scopes`,
    `jwks_file`, and `realm`.
  - `[cdr.credentials]` and `[terminology.credentials]` lose `user_file`;
    the user-id is read inline from `user`.
  - `[cdr.credentials.oauth]` and `[terminology.credentials.oauth]` take
    `client_auth = "private_key_jwt"` with `private_key_file`, `kid` and
    `assertion_alg`, and `timeout_ms` (default `10000`), which bounds a call
    to the token endpoint in place of the lane's own timeout; an empty
    `scope` sends no `scope` parameter.

  The facade's refusals keep their `OperationOutcome` bodies and challenges;
  two `Authorization` values, or a value that is no credential (a scheme
  with nothing after it), answer `400` with `invalid_request` (RFC 6750
  §3.1), and a route the guard does not classify answers its `403` without
  a challenge. The discovery
  document no longer claims `permission-v2`, which SMART App Launch 2.2.0
  defines as granular scope support the facade does not evaluate. The audit
  line moves to the `ferrohealth_smart::audit` target with the family's
  field set: `principal` replaces `subject`, `target` (`Condition/c-1`)
  replaces `resource_type` and `resource_id`, and `via`, `issuer` and
  `route` are new. The operator API's request line moves there too; a save
  or a reload still writes its change record on `ferrobridge::audit`.
  `src/auth/` and `src/cdr/oauth/` are gone from the server (#977), and
  `ferrobridge_server::credentials::UpstreamToken` hands the crate's token to
  both upstream clients.
- The HL7 v2 corpora count a message the face refuses correctly as a pass
  (#639). `crates/ferrobridge-hl7v2/tests/it/corpus/expected-refusals.txt`
  lists 167 messages with the acknowledgment code and the HL7 table 0357
  error HL7 v2 chapter 2 owes them: 152 ReportStream mapping-inventory
  fragments, 6 FHIR-Converter samples that break their declared structure,
  4 AIRA examples built to omit the RXA, and 5 messages whose bytes leave
  the declared character set or whose MSH-18 names no table 0211 code. A
  listed case fails when the face takes the message or answers it
  otherwise. The `hl7v2` badge moves from 290 to 453 of 511 and the
  `hl7v2-smoke` badge from 375 to 379 of 379.
- The release workflow refuses a tag whose milestone, titled exactly as the
  tag, is missing or still holds an open issue or pull request, and names
  each one; once every leg has succeeded, crates.io included, it closes that
  milestone (#983).
- The `openehr-*` crates move from 0.0.87 to 0.0.89 (`openehr-base`,
  `openehr-rm`, `openehr-its`, `openehr-sdt`, `openehr-am`, `openehr-query`
  and `openehr-adl`). 0.0.89 adds the `openehr-sdt` party builder, the
  builder option that names `ARCHETYPED.rm_version`, and the BASE 1.3.0
  `ARCHETYPE_ID` grammar in `openehr_base::v1_3`, which now admits the
  namespaced ADL 2 form and a full version. `openehr-mapping-core` 0.1.119
  and `fhirconnect` 0.1.160 render the new requirements.
- A composition the bridge builds names each structure the FLAT form leaves
  out (an `ITEM_TREE` under an entry, for example) by its term definition in
  the template, where it named it by its node id before (RM Common IM,
  `LOCATABLE.name`). The `openehr-sdt` 0.0.89 builder does this.
- `ferrohealth-smart` 0.4.0 (#1110). Every `[<lane>.credentials.oauth]`
  table takes the keys the crate adds: `client_auth = "tls_client_auth"` or
  `"self_signed_tls_client_auth"` with `client_certificate_file` and
  `client_key_file` for RFC 8705 §2 mutual TLS to the token endpoint,
  `ca_file` for trust roots added to the built-in ones, and
  `assertion_audience = "issuer"` for a `private_key_jwt` assertion that
  names the issuer (RFC 7523 §3) in place of the token endpoint.
- `ferrohealth-smart` 0.3.1 and the `openehr-*` crates 0.0.90 (#1062),
  which `ferrohealth-smart` 0.3.1 pins; `fhirconnect` 0.1.168 and
  `openehr-mapping-core` 0.1.124 build on them. The facade and the operator
  API refuse a token whose `sub` is empty or whitespace only (RFC 9068
  §2.2, RFC 7519 §4.1.2) and a bearer value outside the RFC 6750 §2.1 `b64token` syntax,
  each with the generic `401 invalid_token`. An enabled `[auth]` section
  with Basic users and no issuer is refused at load: the discovery document
  and the `CapabilityStatement` name the issuer's token endpoint.
- `ferrohealth-smart` 0.2.0 (#1018). The SMART discovery document writes
  `issuer` and `sso-openid-connect` only when `[auth] capabilities` names
  `sso-openid-connect`; SMART App Launch 2.2.0 (Conformance, Metadata) omits
  `issuer` otherwise. A client that read `issuer` from the document reads the
  authorization endpoints it names, or the bridge advertises OpenID Connect
  sign-in by configuration. The document declares `permission-v1`,
  `permission-patient` and `permission-user`, the scopes the route table
  and the patient compartment enforce.
- `ferrohealth-smart` 0.1.1 (#1007). The operator scope moves from
  `[operator] scope` to `[auth] product_scope` (environment
  `FERROBRIDGE__AUTH__PRODUCT_SCOPE`), default `__ferrobridge.operator`,
  checked by the crate in the same two SMART extension forms. The audit
  line's field for what a request addressed is `addressed`, where it was
  `target`, so a JSON log keeps it beside the event's own `target`; a log
  query that read `target` for the addressed resource reads `addressed`.
  `[auth] capabilities` refuses at load a value SMART App Launch 2.2.0
  does not define unless it is a full URI. The issuer and resource checks
  of `[<lane>.credentials.oauth]` and the Basic password read are the
  crate's now, with the same refusals at load.
- `serve` warns that `[auth]` is off only when a surface it guards runs,
  and names those surfaces (the facade, the operator API, the operations
  lane); a server with only `/` and the health routes logs nothing
  (#1005).
- `openehr-mapping-core` 0.1.120 passes the RM release it chooses to the
  `openehr-sdt` composition builder (#901), so the builder writes
  `ARCHETYPED.rm_version` and the walk that rewrote it afterwards is gone.
  The choice is unchanged: Release 1.1.0, unless the composition holds a
  `GENERIC_ENTRY` whose `data` is no `ITEM_TREE`.
- `openehr-mapping-core` 0.1.120 builds a party through the `openehr-sdt`
  template walk (#906) and drops its own party assembly with the OPT 1.4
  structure index behind it. `ROLE.performer`, which no template node holds,
  is still placed on the root after the walk (#1000). Breaking for a
  consumer that matches on `PartyError`: `NoStructure`, `Unconstrained` and
  `InstanceGap` are gone, and a value the builder refuses is the new
  `PartyError::Build`, which carries the `openehr-sdt` `FlatError` as its
  source. `fhirconnect` 0.1.161 renders the new requirement.

### Fixed

- A FHIRconnect untyped choice element that admits both `Period` and
  `Range`, mapped onto a `DV_INTERVAL<DV_QUANTITY>` node, is written as
  `Range` (#1080); it picked `Period` and the run refused with no cell.
  `resolve::derive::PAIRS` keys the interval rows by parameter
  (`DV_INTERVAL<DV_DATE_TIME>` with `Period`, `DV_INTERVAL<DV_QUANTITY>` with
  `Range`), an interval of any other parameter pairs with nothing and is
  refused at load, and the cells refuse a `Period` into a quantity interval
  and a `Range` into a date-time one. `PAIRS` gains two rows, so a consumer
  that reads the table sees them. `fhirconnect` 0.1.177.
- A facade write, transaction or `$validate` whose mapping run fails because
  the terminology server failed (no answer, a timeout, a `5xx`, a refused
  `$translate` or `$lookup`, an answer that does not decode) now answers
  `502` with `transient` and the upstream status in the diagnostics (#1094).
  It answered `422` with `processing`, as if the resource were wrong. A
  translation the server answers with no match stays the mapping's `422`.
- A FHIRconnect `mappingCode` mapping, a `manual` mapping and a
  `hierarchy.split` inside a `reference` now run when their FHIR path climbs
  out of the referenced resource with `^` (#1095). They read and wrote the
  referenced resource and refused with an unknown element; they now read
  and write the resource the path climbs to, as every other mapping has
  since the worked `^^.use.coding` example ran. `fhirconnect` 0.1.173.
- A value node of a polymorphic `ELEMENT` reads only a value of its own class
  (#1100). `WebTemplateIndex::read` let every alternative read the element's
  one value, so a `DV_INTERVAL` was also read at the `DV_QUANTITY` node. The
  `_type` of the value now picks the alternative, the most specific class it
  conforms to, and `WebTemplateIndex::alternatives` and
  `WebTemplateIndex::holds` are new. A value with no `_type` at a polymorphic
  `ELEMENT` is `PathError::UntypedAlternative`, a new variant. In
  `fhirconnect`, a mapping whose type the compiler matched to one alternative
  refuses an `ELEMENT` that holds another, and an instance that holds another
  alternative still counts when the engine probes occurrences.
  `openehr-mapping-core` 0.1.125, `fhirconnect` 0.1.178.
- A FHIRconnect `DV_INTERVAL<DV_DATE_TIME>` whose present bound is excluded
  is refused going out to `Period` (#1076), because both R4 `Period` bounds
  are inclusive; it was written as an inclusive bound with no loss declared.
  The refusal is a `LensError::Shape` naming `DV_INTERVAL.lower_included` or
  `DV_INTERVAL.upper_included`. `fhirconnect` 0.1.169.
- A `^` run that climbs out of a referenced resource now runs in both
  directions (#94). The compiler accepted the worked `^^.use.coding`
  example of `basics/path_operators.adoc`, and the engine then refused it,
  reading the Encounter's path in the referenced Condition. Each FHIR
  target now records the resource it is rooted in, the engine keeps the
  document a `reference` mapping left with the occurrence it was entered
  at, and a condition `targetRoot` and the children of such a mapping
  anchor in that resource too. `fhirconnect` 0.1.170.
- A FHIRconnect tail below a `DV_INTERVAL<T>` node, such as `/lower` below
  `DV_INTERVAL<DV_QUANTITY>`, compiles and runs (#1077): the tail is looked
  up on the interval class and a bound is read as the node's parameter, so
  `/lower` converts through the `DV_QUANTITY` cell. It was refused at load
  with `fc-uncarried-tail`, and a tail the parameter does not declare is
  still refused. `fhirconnect` 0.1.172.
- The console's file editor names its mode in its header (#982): the New
  file route reads "New mapping file" and an existing file reads "Edit
  <file>", with the matching page title.
- An untyped FHIR choice element mapped onto an `ELEMENT` whose value admits
  several data types converts (#1055), the shape the published
  `laboratory_test_analyte.v1.yml` and `vital_status.v1.yml` write for
  `Observation.value`. The compiler keeps every pair of a choice alternative
  with a value alternative the data-type chapter defines
  (`Derived::Polymorphic`); going into openEHR the alternative the document
  carries selects the value node, and coming out the class the composition
  holds selects the alternative written. An alternative or a class no pair
  names refuses the run. Before, the mapping derived nothing and drew an
  `fc-anchor-without-children` warning. `Derived` gains a variant, so a
  consumer that matches it exhaustively adds the arm. `fhirconnect` 0.1.168.
- An HL7 v2 message sent under a code and trigger event that no v2.9.1
  message definition carries, and whose MSH-9.3 names no known structure, is
  parsed against the structure the interactions of its version's tables send
  under that event (#1016): `REF^I14^REF_I14` at 2.8 takes `REF_I12`, counted
  as `other-structure`, where it was refused with AR. The HL7/v2ig
  definitions carry no REF or RRI message, so `fhir-codegen` reads the
  `interactions.json` table of the IGAMT export and `hl7v2-types` gains
  `message::LEGACY_EVENTS` and `message::legacy_events`, every other code and
  event a legacy version's interactions send one of its structures under.
  FHIR-Converter's `REF-I14-01` now maps.
- A FHIRconnect model mapping that names an archetype node the operational
  template excludes now compiles: the method is left out of the program with
  everything under it and an `fc-excluded-template-node` warning, where it
  was refused with `fc-unknown-template-node` (#1040). FHIRconnect
  `model-mappings.adoc` §Mapping 0..0 fields says such methods "are ignored
  and not executed". The node counts as excluded only when the archetype
  root of an OPT 1.4 defines its at-code and the template carries no node
  for it at that place; a code the archetype never defined, a name the
  template does not carry, and a method an extension contributes are still
  refused. `WebTemplateIndex::archetype_defines` is the new
  `openehr-mapping-core` call behind it.
- A FHIRconnect mapping onto `$composition/context/end_time` now compiles and
  round-trips (#1043). The engine writes `EVENT_CONTEXT.end_time` as the
  `_end_time` family of the `context` node, as Simplified Formats master05
  §EVENT_CONTEXT spells it, and reads it back from the context, where it was
  refused with `fc-uncarried-tail`.
- A FHIRconnect path that names an `ELEMENT` the Web Template compacts into
  its value now reaches the element's `links` (#1042), as
  `FHIRReference.adoc` §Dedicated Node writes `$openehrRoot/links` below an
  element. A `link` there writes the element's `_link:i` family and reads it
  back from the element, and a condition on `links` reads the element's list;
  the resolver used to walk `links` on the value's class and refuse it.
  `openehr-mapping-core` gains `WebTemplateIndex::read_element` and
  `PathError::NotAnElementValue`.
- Two sibling FHIRconnect mapping methods that share a name now compile with
  an `fc-duplicate-method-name` warning, and the refusal moves to the
  `overwrite` or `appendTo` that names the shared name (#1041). FHIRconnect
  `basics/body.adoc` gives a mapping name no role outside those references.
- The HL7 v2 interpreter removes every reference a kept resource holds to a
  resource it left out of the Bundle and counts each as a
  `dangling-reference` outcome naming the element and the resource left out
  (#313). FHIR R4 resolves a Bundle reference against the entries'
  `fullUrl`, so such a reference pointed at nothing. The referring resource
  stays unless the removal leaves it without a required element, and the
  corpus test asserts no Bundle keeps one. The vendored `hl7v2` corpus
  carries 29 of them in 27 messages.
- A Bundle entry member the HL7 v2 interpreter cannot write is a counted
  `entry-unwritable` outcome naming the resource and the path, where it was
  only a warning in the log (#316).
- The `defining_code` of a `DV_CODED_TEXT` value read out to a FHIR `string`
  is a declared loss (#1011). The chapter writes no `string` row for
  `DV_CODED_TEXT` (FHIRconnect `DV_CODED_TEXT.adoc` §STRING calls the pairing
  not possible), so the value converts as `DV_TEXT` and its code was dropped
  with no trace; the run now reports it as a `Loss::Skipped` with the new
  `SkipReason::DefiningCodeUncarried`, located at the element and the value's
  `defining_code`. A consumer that matches `SkipReason` exhaustively adds the
  arm. The facade's loss log labels it `skipped-defining-code-uncarried`.
  `fhirconnect` 0.1.160.
- `$toopenehr` resolves a `reference` mapping against the request Bundle by
  the R4 rules for a reference inside a Bundle (R4 bundle.html §2.36.4.1),
  the same resolver the subject check runs (#1010): a version-specific
  reference matches the entry's `meta.versionId`, and a relative `<type>/<id>`
  is read against the server base of the mapped entry's `fullUrl`. Before, the
  seam matched only an exact `fullUrl` or `<type>/<id>`, so a versioned
  reference fell through to the further source. A reference two entries
  answer refuses the run with the new `ReferenceError::Ambiguous`, and
  `BundleReferences::with_referrer` names the entry whose references it
  resolves. A consumer that matches `ReferenceError` exhaustively adds the
  arm. `fhirconnect` 0.1.161.
- The FHIRconnect operations answer a refusing identity seam and an id it
  answers outside the R4 `id` grammar as the server failures they are (#1012):
  `500` with the issue code `exception` for `OperationError::Identity` and
  `500` with `value` for `OperationError::InvalidId`, where both were a `400`
  with `processing`. `OperationError::issue_type` changes for the two
  variants, and the server's status table names every variant, so a new one
  is a compile error until it is placed. `fhirconnect` 0.1.162.
- A `TERM_MAPPING` that a `DV_TEXT` or `DV_CODED_TEXT` value carries out to a
  FHIR `string`, or a `DV_CODED_TEXT` value carries out to a single `Coding`,
  is a declared loss (#623). Those pairs give `mappings` no FHIR row
  (FHIRconnect `DV_TEXT.adoc` §String, `DV_CODED_TEXT.adoc` §Coding), so the
  engine writes none of them, as before, and now reports each one as a
  `Loss::Skipped` with the new `SkipReason::TermMappingUncarried`, located at
  the element and the value's `mappings`; `term_mapping::Withheld` gains
  `cause()`. A consumer that matches `SkipReason` exhaustively adds the arm.
  The facade's loss log labels it `skipped-term-mapping-uncarried`.
- `SkipReason::EmptyReference` documents what the engine does (#511): a
  `Reference` with no literal reference is skipped whatever else it carries,
  because a `display` or an `identifier` alone names no resource to fetch
  (R4 references.html §2.3.0.3 and §2.3.0.4). `fhirconnect` 0.1.159.
- The HL7 v2 parser judges a segment group by placing every following
  segment with the same choice rule it applies to the segment itself, so a
  repeated `ORDER`'s ORC in an OML^O21 opens a new `ORDER` instead of an
  optional-led `PRIOR_RESULT.ORDER_PRIOR` it cannot complete (#638). The six
  NIST LOI OML_O21 messages refused for it now parse and map. The nested
  trial walks share a budget of 4096 placements per segment, our own bound
  on the work an ambiguous message can cost.
- The HL7 v2 face decodes a message whose MSH-18 repeats with its first
  repetition, the default character set by HL7 v2.9.1 chapter 2 (#641). It
  still refuses one whose MSH-20 names a switching scheme from table 0356.
  In `ferrobridge-hl7v2`, `DecodeError::AlternateCharsets` is replaced by
  `DecodeError::SwitchingScheme { scheme }`; a caller matching the old variant
  matches the new one.
- `$toopenehr` compares the subjects of a Bundle as the entries their
  references resolve to (#399), by the R4 rules for resolving a reference in
  a Bundle (bundle.html §2.36.4.1): an absolute reference (`urn:uuid`,
  `urn:oid`, a URL) matches an entry's `fullUrl`, a relative `<type>/<id>`
  is made absolute against the root of the referring entry's RESTful
  `fullUrl`, and a version-specific reference also matches
  `meta.versionId`. A document that addresses its Patient entry by a
  `urn:uuid` `fullUrl`, as both HL7 Europe EPS example documents do, now
  maps; references that resolve to two Patient entries are still refused. A
  relative reference in an entry with no RESTful `fullUrl`, which R4 gives no
  meaning, is read against each entry's type and id (our own design).
  `fhirconnect` 0.1.153.
- `scripts/gh/watch-prs.sh` no longer writes a broken line when the default
  branch and a pull request both changed the same version line (#1022). The
  merge read its second capture after a nested match had overwritten it, so
  `fhirconnect = { … version = "0.1.157" }` became `0.1.157` glued to the
  next line. It now keeps the higher version at each position, leaves any
  hunk that differs beyond its versions to stop the merge, and refuses a
  manifest `cargo metadata` cannot read.

### Security

Shipped with functional changes because: only the newest release is supported (SECURITY.md), so a separate 0.0.10 patch published beside 0.0.11 would be out of support the moment 0.0.11 lands and give no one a release to stay on; each fix is a dependency or base-image bump with no behaviour change of its own.

- `ctutils` moves from 0.4.2 to 0.4.5 (RUSTSEC-2026-0385,
  GHSA-qq87-xvj3-pfgj): before 0.4.4 its constant-time mask generation could
  compile to a branch on a secret value. It reaches the build through
  `digest` 0.11.
- The TLS stack the bridge calls the CDR, the terminology server and the
  sending sites through no longer trusts the distrusted emSign
  intermediates: `rustls-webpki` 0.103.16 rejects their public keys
  (RUSTSEC-2026-0382), and `webpki-roots` and `webpki-root-certs` 1.0.10
  drop the root that allowed them (RUSTSEC-2026-0381, RUSTSEC-2026-0383,
  GHSA-6q27-c9m3-vj9m).
- The bridge and operator console images no longer trust the compromised
  eMudhra (emSign) intermediates in the system trust store (Debian
  DSA-6572-1, GHSA-6q27-c9m3-vj9m, #1140). The distroless base
  `gcr.io/distroless/static-debian13:nonroot` moves to index digest
  `d620678`, which ships `ca-certificates` 20250419+deb13u1, in the `FROM`
  of `docker/Dockerfile` and `docker/console/Dockerfile` and in the pin row.

## [0.0.10] - 2026-10-19

The openEHR demographics release. The FHIR facade serves `Patient`,
`Practitioner`, `PractitionerRole` and `Organization` from FHIRconnect party
contexts over the ITS-REST 1.1.0 Demographic API, searches them through the
Cadasto experimental AQL demographic extension, chains clinical searches
through the patient identifier, and gives a created `Patient` its EHR. The
terminology lane authenticates with OAuth 2.0 client credentials, and the
static bearer token is gone from both upstreams.

### Added

- The terminology lane authenticates with the OAuth 2.0 client credentials
  grant (#962): `[terminology.credentials.oauth]` takes the keys of
  `[cdr.credentials.oauth]`, and the same token cache obtains the token,
  shares it across calls, renews it before it expires, and renews it once
  when the terminology server answers `401`. A renewal that obtains no token
  ends the call with the terminology server's refusal and the token
  endpoint's error. `ferrobridge-term` 0.1.129 adds
  `config::Credentials::OAuth` over a caller-supplied `config::TokenProvider`,
  and the `error::Error::Token` and `error::Error::Renewal` variants.
  `ferrobridge-validator` moves to 0.1.129 with it.

- The party search takes `name`, `_id` and `_count=0` beside `identifier`
  (#931). `name` matches a name that starts with the value, case-insensitively
  as R4 string search asks: `[facade.party_search.types.<Type>] name_query`
  binds the value as typed, in lower case and capitalised, because the
  extension's `LIKE` is case-sensitive; other case forms and accents are a
  stated gap. `_id` reads the one party it names. `_count=0` answers the
  number of matches in `total` with no entries (R4 search §3.1.1.5.3), and
  `_count` is capped at `search_count_max`. A bare identifier value two
  parties carry answers both. A type's `query` is now optional, and the
  `CapabilityStatement` declares exactly the parameters each type takes.
- A `Patient` created in a party context gets its EHR under the subject link
  when `[facade] ehr_policy` is `create_on_first_write` (#932): the facade
  finds the EHR keyed by the new party's id, or creates it with that id in
  `EHR_STATUS.subject`, so the clinical resources that name the `Patient` find
  it. Under `existing` the create sends no EHR call. A failed EHR call after
  the party committed answers the EHR refusal with a warning naming the stored
  `Patient`. No specification governs this: our own design.
- `fhir-types` 0.1.127: every `schema::FieldSchema` carries
  `target_profiles`, the `ElementDefinition.type.targetProfile` canonicals of
  the element's types in definition order, in all five versions (#926), so a
  consumer reads which resource types a `Reference` admits from the element
  table. A consumer that builds a `FieldSchema` literal adds the field.
- The facade's subject search parameters take the `:identifier` modifier
  (#923): `Condition?patient:identifier=[system]|[value]` matches the
  `Reference.identifier` of a resource's subject (R4 search.html
  §3.1.1.4.12). That identifier is the subject the identity map keys by
  system and value, which the facade renders as an identifier. A subject
  rendered as a literal reference carries none and matches nothing, and so
  does `|[value]`. `[value]` alone and `[system]|` answer `400 not-supported`,
  because the map keys a subject by system and value. No specification
  governs the identity map: our own design.
- The facade searches `Patient`, `Practitioner`, `PractitionerRole` and
  `Organization` by `identifier` through the Cadasto experimental AQL
  demographic extension, behind `[facade.party_search]` with one configured
  query per type (#480). Each page runs the query with `offset` and `fetch`
  and reads every party it names over the Demographic API. A CDR that answers
  `400` to the query, as one without the extension does, answers `501` with
  `not-supported` naming the extension. The `CapabilityStatement` declares
  `search-type` and `identifier` on exactly the configured types, and a
  configured type no party context serves refuses to boot.
  `docs/architecture.md` §4.12 writes down the dialect's semantics as the
  extension's guide documents them and Cadasto observed them, with the
  findings Cadasto plans to change. No specification governs the extension:
  our own design.
- The FHIR facade serves `Patient`, `Practitioner`, `PractitionerRole` and
  `Organization` from party contexts over the ITS-REST 1.1.0 Demographic API,
  DEVELOPMENT, behind `[cdr] demographic` (#470). Read, vread,
  `GET [type]/[id]/_history`, create, update (over `If-Match` or the latest
  version) and `DELETE [type]/[id]`, which answer `not-supported` for a type no
  party context serves; a party context with the key off is a boot refusal. The
  id is the party's `versioned_object_uid` and `meta.versionId` its version
  tree id, with no identity-map entry; a Demographic API `400` answers `500`,
  and `404`, `409`, `412` and `422` answer as themselves. The
  `CapabilityStatement` declares the six interactions and no search per party
  type. No specification governs a party context: our own design.
- A party context maps `ROLE.performer`, the mandatory `PARTY_REF` no template
  node holds (RM Demographic IM, the `ROLE` class), as `$archetype/performer`,
  so the facade creates and updates a `PractitionerRole` (#911).
  `PractitionerRole.practitioner` must name a `Practitioner` the facade
  serves, relative or under its base, with nothing beside `reference`. It
  becomes `PARTY_REF {namespace "demographic", type "ACTOR", id HIER_OBJECT_ID
  <uid>}` and reads back as `Practitioner/<uid>`, the type taken from the
  element's `targetProfile`. A reference of another server
  (`EngineError::ForeignParty`), of another type, carrying a display, or local
  to the request answers `422`, and a `ROLE` with no `performer`, built or
  served, is refused (`PartyError::RoleWithoutPerformer`). An element whose
  reference admits no single type is refused at load
  (`fc-party-ref-target`). `fhirconnect` 0.1.151 adds `RmValue::PartyRef`,
  the `PARTY_REF`-against-`Reference` pair, `EngineError::ForeignParty` and
  `EngineError::PartyRefTarget`, which breaks an exhaustive match over
  either enum; `openehr-mapping-core` 0.1.118 adds
  `PartyError::RoleWithoutPerformer` the same way. No specification governs
  this correspondence: our own design.

- The facade's search chains through the patient identifier (#492):
  `Observation?patient.identifier=MRN-1`, `subject.identifier` and
  `subject:Patient.identifier`, on every type a search declaration answers.
  With `[facade.identifier_search] enabled`, a configured demographic AQL
  query in Cadasto's experimental extension resolves the identifier to its
  parties, each party's uid names a patient, and the EHR comes from the
  identity map or `GET /ehr?subject_id=`. An unknown identifier answers an
  empty searchset with no clinical query, and `_count=0` answers the total
  alone. A value naming a system needs `system_query`. The
  `CapabilityStatement` documents the chain on each subject parameter while
  it is on. No specification governs the resolution: our own design.
- A party program runs through the engine (#905). `WebTemplateIndex::
  build_party` builds a canonical `PERSON`, `ORGANISATION` or `ROLE` from the
  node values a party context writes, through the `openehr-rm` types: the
  objects between two template nodes are the ones the OPT 1.4 constrains
  there, named by their rubric, every list attribute is an array, no
  composition attribute is written, and the result decodes strictly as the
  root's class (`PartyError::Invalid` otherwise). `openehr-sdt` 0.0.87 builds
  no correct party (#897, FerroHEALTH/FerroEHR#3810). `fhirconnect`'s
  `engine::traverse::party::to_party` and `from_party` map a FHIR resource to a
  party and back; `WebTemplateIndex::read` reads any `CanonicalDocument`. No
  specification governs a party build: our own design.
- FHIR `Organization` round-trips through the KDS laboratory request chain
  (#543). The published `KDS_Laborauftrag` template is vendored by
  `scripts/vendor/kds-laborauftrag-opt.sh` at the openFHIR commit
  `docs/VERSIONS.md` pins, and a FerroBRIDGE project context compiles the
  library's `organisation.v1.yml` verbatim, reached through the service
  request's `reference` to its requester: a contained `Organization` maps into
  the `Einsender` cluster and comes back as a created `Organization` the
  request references, and both lens laws hold. `organisation.v1.yml` joins the
  mapping-library pass list and `kds_laborauftrag` the round-trip list; every
  published file of the chain that does not compile is pinned by file and
  line.
- FHIRconnect party contexts compile (#898). A context whose operational
  template is rooted at a `PERSON`, `ORGANISATION` or `ROLE` is a party
  context, read from the RM type of the template root, and `Program::party`
  names the class. A party context refuses at load, each with a code of its
  own: `$composition` (`fc-party-composition-variable`), a path naming a
  composition attribute the defaults or `ctx/` set
  (`fc-party-composition-field`), `participationsFunction`
  (`fc-party-participation`), `link` (`fc-party-link`) and entering a context
  whose `start` slots a composition (`fc-party-sub-context-composition`).
  `to_openehr` and `to_fhir` refuse a party program with
  `EngineError::PartyProgram` until the party build lands (#897). No
  specification governs a party context: our own design. Breaking for a
  consumer that matches `ResolveCode` or `EngineError` exhaustively: add the
  new arms.

### Changed

- Only the newest release is supported (#979). `SECURITY.md` says that every
  earlier release stops receiving fixes when a new one is published, with no
  maintenance branches, no long-term-support line and no backports, and that
  upgrading is free. Cadasto B.V. commits to keep publishing security fixes
  for at least five years after each release (Regulation (EU) 2024/2847
  Art 13(8)) and ships them only in the newest release (Art 13(10)).

- A CDR that refuses the chained `patient.identifier` query of the Cadasto
  experimental AQL demographic extension now answers `501` with
  `not-supported`, the answer the party search gives, where it answered
  `500` (#954). Both paths go through one status function, naming the
  extension and carrying the CDR's words.
- **Breaking for a library consumer** of `fhirconnect` 0.1.148:
  `fhirconnect::resolve::program::binding::PartyClass` is gone, and
  `Program::party` answers `openehr_mapping_core::party::PartyClass`; a
  consumer imports it from there. `EngineError` gains `CompositionProgram` and
  `PartyBuild`, and a consumer that matches it exhaustively adds the arms.
- The operator console draws with `ferrohealth-ui` 0.1.4 (#904). The
  dashboard's build instant reads on one line as the library draws every
  date-time, in UTC and cut to the second, with the value as the bridge
  sent it in its title. On a phone the dashboard's tiles are compact
  one-line tiles, and a disabled field keeps its edge in the dark theme.
- The operator console draws with `ferrohealth-ui` 0.1.5 (#924), the
  FerroUI release every FerroHEALTH console moves to together. The console
  looks the same: 0.1.5 adds a per-row form field and a header title it
  does not use yet, and its browser half no longer asks for a wasm-bindgen
  of its own.
- The operator console draws with `ferrohealth-ui` 0.1.6 (#948), the
  FerroUI release every FerroHEALTH console moves to together. The console
  looks the same: 0.1.6 adds the shared field shapes the other consoles
  needed, and the console's fields already draw through the library.
- The operator console draws with `ferrohealth-ui` 0.1.7 and is ready for
  more languages, English the one that ships (#956). The library's words and
  the console's come from Fluent catalogs, the console's under
  `app/ferrobridge-viewer/locales/`, so a language joins as a catalog file
  with no code change. The locale is chosen once per request, the best
  language of `Accept-Language` the console's catalog holds or else the new
  `[server] locale` (default `en`), and the page writes it as `<html lang>`.
  `scripts/checks/stray-literals.sh` fails CI on a console string outside
  the catalog beyond the per-file baseline the remaining strings hold while
  they move.
- The README, the landing page and the build-order page name v0.0.9 as the
  latest release, and `scripts/checks/versions.sh` compares the release each
  names with the workspace version and its changelog date, so the next cut
  fails the guard until they move with it (#908).

### Removed

- **Breaking:** the static bearer token is gone from `[cdr.credentials]` and
  `[terminology.credentials]` (#961). The bridge authenticates to an upstream
  with RFC 7617 basic authentication, or to the CDR with a token it obtains
  through the OAuth 2.0 client credentials grant (`[cdr.credentials.oauth]`).
  A configuration that still sets `bearer_token` or `bearer_token_file`, or
  the `FERROBRIDGE__CDR__CREDENTIALS__BEARER_TOKEN[_FILE]` and
  `FERROBRIDGE__TERMINOLOGY__CREDENTIALS__BEARER_TOKEN[_FILE]` variables,
  refuses to start on an unknown key. Replace it with `user` and
  `password_file`, or for the CDR with `[cdr.credentials.oauth]`. The compose
  quickstart's `cdr_bearer_token` secret is now `cdr_password`, read through
  `FERROBRIDGE__CDR__CREDENTIALS__PASSWORD_FILE` beside
  `FERROBRIDGE__CDR__CREDENTIALS__USER`, and the quickstart passes the
  `FERROBRIDGE__CDR__CREDENTIALS__OAUTH__` variables through. The Operate
  page recommends the OAuth path when the FHIR facade and the CDR are separate
  audiences of one authorization server (#952). `ferrobridge-term` 0.1.128
  drops `config::Credentials::Bearer`, and the server's
  `CdrConfig::with_credentials` becomes `with_basic`; a consumer passes a
  user and a password.

### Fixed

- The compose quickstart passes the terminology server's credential
  variables through to the bridge, `FERROBRIDGE__TERMINOLOGY__CREDENTIALS__USER`
  and `__PASSWORD_FILE` for basic authentication and the five `__OAUTH__`
  variables for the client credentials grant, as it does for the CDR, and
  mounts a new `terminology_password` secret (#976). Create
  `secrets/terminology_password` before the next `docker compose up`; it may
  be empty when the terminology server checks no credentials. The CI compose
  check asserts every CDR and terminology credential variable reaches the
  bridge.
- `scripts/checks/crate-version-guard.sh` diffs from the merge base of its base
  ref and the head, and the CI job passes the target branch as fetched now, so
  a crate change `main` gained after a pull request forked is no longer counted
  against that pull request (#969). `--self-test` reproduces that case over a
  scratch repository, and the CI `versions` job runs it.
- `scripts/gh/watch-prs.sh` judges only the newest run of each workflow on a
  pull request's head, so the failed jobs of a run a later push superseded or
  cancelled no longer stop it as red (#955). `--self-test` checks the
  verdict against fixture checks, and the CI `tracker-helpers` job runs it.
- A chained `patient.identifier`, `subject.identifier` or
  `subject:Patient.identifier` value that more than one patient carries now
  matches the clinical resources of every one of them (#944). The facade
  answered `400 multiple-matches` instead, which was non-conformant: FHIR R4
  search §3.1.1.4.10 matches a bare value "irrespective of the value of the
  system property", §3.1.1.4.15 answers every matching target, and R4's one
  refusal there is for a chain whose matches span resource types. The default
  `[facade.identifier_search] query` drops its `LIMIT 2`; a configured query
  with a `LIMIT` should drop it too.
- A FHIRconnect run into openEHR declares every `INSTRUCTION.narrative` it
  leaves to the FLAT builder (#919). The narrative is a mandatory `DV_TEXT`
  (RM EHR IM §INSTRUCTION), and the builder fills one no mapping writes with
  a placeholder text. The run now records it as one more `Loss::Defaulted`
  warning per instruction instance, and in the composition's `FEEDER_AUDIT`
  when the run carries an origin, so the stored composition names the value
  no mapping wrote.
- `scripts/gh/watch-prs.sh` no longer stops on a changelog conflict whose
  `[Unreleased]` keeps a blank line between two bullets or a heading with no
  blank line above it (#946). The entry merge keeps the blank line between
  bullets, renders a heading with one above it, and refuses only when the
  text lines would not read back in order, naming the first such line.
- A pull request merged after a release no longer files its changelog
  entries under that release (#913). `scripts/gh/watch-prs.sh` merges
  `CHANGELOG.md` by entry through the new `scripts/gh/changelog-merge.sh`,
  which keeps a branch's entries under `[Unreleased]`, also when a clean line
  merge would have placed them under a version cut meanwhile.
  `scripts/checks/changelog-released.sh` fails CI when a released section from
  0.0.9 on differs from its text at its tag.

## [0.0.9] - 2026-10-19

### Added

- The ITS-REST 1.1.0 Demographic API, DEVELOPMENT, behind `[cdr] demographic`
  (off by default; #894). The Demographic OpenAPI document is vendored beside
  the other ITS-REST documents, its `x-status: DEVELOPMENT` checked, and a test
  holds the generated `openehr-its` client to every operation it declares.
  `CdrClient::demographic` reads, creates, updates and deletes `PERSON`,
  `ORGANISATION` and `ROLE`; a `400`, `404`, `409`, `412` or `422` maps to a
  facade answer through `facade::status::demographic`. A Release 1.1.0
  `PARTY` that carries `reverse_relationships` reads: the member is dropped
  before the decode and the dropped entries are counted, because each one
  restates a relationship the repository holds (RM Demographic IM Release
  1.1.0 §2.2.1; #845). No FHIR resource is served from it yet.
- A FHIRconnect sub-context's `template.id` is checked against the template
  the parent's OPT 1.4 states at the slot node (`C_ARCHETYPE_ROOT.template_id`,
  read by the new `WebTemplateIndex::embedded_template`). A different template
  is refused as `fc-sub-context-template-mismatch`, and a slot node that states
  none leaves the warning `fc-sub-context-template-undecided`
  (`sub-contexts.adoc` §Validation errors; `openehr-mapping-core` 0.1.115,
  `fhirconnect` 0.1.145; #886).
- FHIRconnect sub-contexts (#864, `types-of-mapping-files/sub-contexts.adoc`).
  `fhirconnect` 0.1.143 reads `slotContext` on a mapping, and `scope` (`root`
  or `sub`) and `contexts` on a context. The strict schemas carry all three,
  with `slotArchetype` and `slotContext` mutually exclusive.
  - The semantic rules refuse:
    - a `slotContext` or a `contexts` entry naming no loaded context;
    - a `slotContext` at `openehr: $reference`;
    - a `scope: sub` context no context lists;
    - a cycle through `contexts`.
  - The resolver compiles a `slotContext` into the parent program as
    `Method::SlotContext`, from the entered context's `start` with that
    context's own extensions and against the parent's template, and skips the
    composition slot of a root context entered this way. It refuses:
    - a sub-context compiled as a root;
    - a `slotContext` the entering context does not list;
    - a sub-context whose `start` slots a composition;
    - a `start` that does not match the slot's archetype.
  - The engine maps a sub-context into the parent composition in both
    directions, and `Outcome::consumed` names the resource a `slotContext`
    pulled in through a `reference`.
  - The server loads only root contexts as programs and never fetches a
    sub-context's template. A transaction passes over, as a root, an entry
    another entry's `slotContext` consumed, and answers it `200 OK` with no
    location of its own. An entry nothing consumes is still processed as a
    root.

- `fhir-types` 0.1.126 reads `ValueSet` and `CodeSystem` release-neutrally
  (#876). `definition::ValueSetRead` covers the composition (includes,
  excludes, filters, imports, `inactive`) and the expansion, and
  `definition::CodeSystemRead` covers content, hierarchy meaning, case
  sensitivity, the declared properties and the concepts. A nested concept or
  expansion entry is read through the same trait as its parent
  (`ConceptRead`, `ContainsRead`). Every version implements them from its own
  package, and STU3's `uri` imports read as R4's canonicals. The profile
  validator now decides STU3 bindings from the STU3 `ValueSets` and
  `CodeSystems` of the package set as it does R4 ones. `Release` names the
  release's `ValueSet` and `CodeSystem`, `PackageSet::value_set` and
  `code_system` answer in the release's model, and
  `Reason::TerminologyNotRead` is gone.

- A `Patient` keys its own EHR through the configured subject link (#867).
  Under `[facade] subject_id_form = "logical_id"` or `"uuid"` a Patient create
  or update finds or provisions its EHR by its logical id in
  `subject_namespace`, the id a `Patient/<id>` reference of its resources
  names, so on a CDR whose owner links each EHR under its own namespace the
  Patient and its resources reach one EHR. A Patient with no `id`, or under
  `uuid` one whose `id` is no UUID, is refused naming
  `facade.subject_id_form`. In a Bundle, a subject reference to a Patient
  entry that carries an `id` keys by that id too, and one without an `id`,
  such as an HL7 v2 message's Patient, keeps the identifier key. Under
  `reference` nothing changes.

- The profile validator validates STU3 resources against STU3 profiles
  (#838). `PackageSet::<Stu3>::load_release` reads a package set as STU3, and
  `Validator` over it walks the STU3 element table with the checks, refusals
  and unevaluated listing of R4: cardinality, the types of a choice, the
  single STU3 `type.profile` and `type.targetProfile`, slicing, the lexical
  forms of the STU3 package, invariants as FHIRPath over the STU3 types, and
  extension contexts in STU3's `resource`, `datatype` and `extension` codes.
  The walk is generic over the sealed `release::Release` (`R4`, `Stu3`) and
  reads every definition through the release-neutral `fhir_types::definition`
  read. `PackageSet` and `Validator` take the release as a type parameter
  defaulting to R4, and `PackageSet::load` and `PackageSet::new` still read
  R4. An STU3 binding is never decided from the package set, since its
  `ValueSets` and `CodeSystems` have no release-neutral read yet (#876): it is
  listed with the new `Reason::TerminologyNotRead` and kept for a terminology
  server.

- The facade's patient-to-EHR link is configured to match the CDR owner's own
  link (#467). `[facade] subject_type` sets the `PARTY_REF.type` of the
  subject of an EHR the facade creates (default `PERSON`, until now fixed),
  and `[facade] subject_id_form` sets how the id of a literal subject
  reference is written: `reference` (the default, `Patient/<id>` as before),
  `logical_id` (the bare `<id>`) or `uuid` (the bare `<id>`, refused with a
  diagnostic naming the key when it is no UUID). A `subject_type` outside
  the BASE `PARTY_REF` `Type_validity` set, or a `subject_namespace` that
  breaks the `OBJECT_REF` namespace rule, refuses the boot naming the key;
  both are checked through `openehr-base`. The bridge never derives a
  subject id the CDR mints itself, such as a pseudonym.

- `fhir-types` 0.1.124 completes the release-neutral definition read (#859).
  `ElementDefinitionRead` gains `is_modifier`, and its reads carry a type's
  `regex`, a binding's `max_value_set` and a constraint's `best_practice`,
  read from the core extensions with those urls in every version (STU3
  states `maxValueSet` as a `Reference`, R4 as a `canonical`; the R5 and R6 core
  packages define neither of the two binding and constraint extensions). The new `StructureDefinitionRead` reads the url,
  version, type, base definition, kind, `abstract`, derivation, snapshot,
  contexts and context invariants of every version: an STU3 context (one
  `contextType` beside a list of strings) reads as the same `ContextRead`
  entries as an R4 context, each release keeping its own type codes.
  `fhirconnect` moves to 0.1.140 for the requirement. Breaking for a consumer
  that builds `TypeRead`, `BindingRead` or `ConstraintRead` literals, or
  implements `ElementDefinitionRead` itself.

- The ITS-REST 1.1.0 Overview and System OpenAPI documents are vendored
  beside EHR, Query and Definition (#478). All five are `x-status: STABLE`
  at tag `Release-1.1.0`. The Overview defines the common headers the CDR
  client sends (`openehr-version`, `openehr-audit-details`,
  `openehr-template-id`), and System defines the `OPTIONS /` capability call.
  `scripts/vendor/its-rest.sh` fetches and checks all five, and the corpus
  test reads each.
- The FHIRPath evaluator has an STU3 type model, `model::stu3::Stu3`, over
  the generated STU3 element table (#837), so paths, `ofType()`, `is` and
  `as` resolve against STU3 types (an STU3 `valueAttachment`,
  `Patient.animal`). Every STU3 core invariant with a typed element passes
  the static check, except the two the package publishes with a defect
  (`inv-1`, `sdf-15`).

### Changed

- **Breaking for a library consumer** of `fhirconnect` 0.1.146: a demographic
  `Reference.reference` resolves through the new `Demographics` seam
  (`engine::demographics`, #469), and the `Seams` default, `NoDemographics`,
  refuses it. A consumer installs `IssuerDemographics` (the ids of its own
  FHIR server, the fallback `engine/demographics.adoc` names) or its own
  `Demographics` with `Seams::with_demographics`. The identity travels in
  `PARTY_IDENTIFIED.identifiers` where the FLAT format carries it, and in
  `PARTY_PROXY.external_ref` on the composer and on a participation's
  performer; a read turns it back into the reference. The server installs
  the facade-base port, `[facade] base_url` is checked at boot as its
  issuer, and the operations lane uses it when the facade is configured.
- `ferrobridge-validator`, `ferrobridge-term` and `ferrobridge-fhirpath` join
  the crate line at 0.1.126, leaving their 0.0.0 name reservations, so the
  next publish ships the validator as it stands on `main`. Pin each exactly,
  as for every crate of the line (#432).

- The operator console draws with `ferrohealth-ui` 0.1.3, the FerroHEALTH
  component library the four consoles share (#850). It keeps only its brand
  theme and its screens: the shell, the cards, tables, pagers, code panels,
  forms, refusals and empty states are the library's, its icons are the
  library's Lucide glyphs, and the console's own Tailwind stylesheet, style
  module and highlighter are gone; the site build no longer installs the
  Tailwind CSS CLI (#890). The top bar carries the one theme toggle,
  a moon in the light theme and a sun in the dark one, which posts with no
  script and, once hydrated, swaps the theme in place while the server keeps
  the choice in its cookie. The playground (its navigation entry now
  reads "Playground") takes its composition, Bundle and resource in JSON
  editors with numbered lines, shows its answers as highlighted JSON in
  bounded panels, and an issue row shows its `details.text` and the
  openEHR path it names. The mapping editor highlights the draft as YAML
  with numbered lines as you type, marks the lines a check's diagnostics
  name, and links each diagnostic to its line. A mapping or a resource
  without a profile says "none". The dashboard's Bridge card carries the
  build facts across one row with the file counts the tiles leave out, a
  table column no row fills is left out, and every screen reads at 390 CSS
  pixels as well as 1440.
- The README's generated badge block keeps the two HL7 v2 corpus badges in
  view and folds the per-family and per-version badges into a collapsed
  block, which `scripts/checks/conformance.sh --update` renders (#860).
- The FHIRconnect specification source moves to upstream commit
  `e5871641`, which carries the merged REST API chapter (pull request #93) and
  the sub-contexts (pull request #100) (#477). The chapter is no longer a
  draft with a pin of its own: `scripts/vendor/fhirconnect.sh` vendors it and
  its FSH operation definitions (`rest/`) from the one commit, and
  `docs/specs/fhirconnect/draft-rest-api/` is gone. The conformance corpus,
  its badge and the worked-example fixtures are renamed `rest-api`. Against
  the head the bridge first implemented, the merged chapter changes no FSH
  definition and no worked example; it adds that the `context` fields are a
  fixed list an engine MUST refuse to extend, which `$tofhir` already
  refused and a test now asserts by name. Upstream re-rendered both
  published v1.0.0 schemas in place, adding `spec.unidirectional` and
  `operational`; the bridge adopts the new render, re-records both sha256
  values in `docs/architecture.md` §2, and reports the in-place change as
  #856. No refusal of the strict schemas changes. The sub-contexts are filed
  as #864. `fhirconnect` 0.1.139.
- The openEHR RM is pinned (#476): the conformance target is RM Release
  1.1.0, the newest published release, and the code compiles against the
  `openehr_rm::v1_2` development generation, which `openehr-sdt` and
  `openehr-its` build on. `docs/VERSIONS.md` and `docs/architecture.md` §2
  carry the sixth specification row and what `v1_2` changes against Release
  1.1.0 (`EHR.tags`, `GENERIC_ENTRY.data` widened to `ITEM`,
  `PARTY.reverse_relationships` removed); §3 records the `1.2.0`
  `ARCHETYPED.rm_version` stamp as a deviation (#844).
  `scripts/checks/versions.sh` compares six specification pins and fails a
  hand-written `openehr_rm::v1_N` path under `app/`, `crates/` or `tools/`
  that names another generation.
- `scripts/vendor/profile-packages.sh` hashes a profile package tree once
  (#840): the count and digest of a verified tree are stamped under the
  ignored `target/` with a fingerprint of its files' sizes and modification
  and change times, and a run that finds the fingerprint unchanged reads them
  from the stamp and says so. A changed or added file changes the
  fingerprint and the tree is hashed again; the pin is compared on every run.
  A second run over the 17 trees takes about 2 seconds instead of about 3
  minutes. `.gitignore` refuses the `*.pending-snap` and `*.snap.new` files
  insta writes (#839).

### Fixed

- A demographic `Reference.reference` (a recorder, a provider, a
  participant) was dropped without a trace on the way into openEHR; it now
  reaches the composition as the identity the demographics endpoint gives it,
  or the run refuses (#469). The unused `Loss::DeferredReference` is gone.
- Every composition the bridge builds, and every `EHR_STATUS` the facade
  creates, names RM Release 1.1.0 in `ARCHETYPED.rm_version` in place of
  1.2.0, a release openEHR has not published (RM Common IM Release 1.1.0
  §3.2.3). A composition holding a `GENERIC_ENTRY` whose `data` is no
  `ITEM_TREE`, which only the development line admits, keeps 1.2.0
  (`openehr-mapping-core` 0.1.114, `fhirconnect` 0.1.144; #844).
- `fhir-types` 0.1.125: the release-neutral `TypeRead::regex` reads a
  primitive's lexical form from the STU3 extension
  `structuredefinition-regex` as well as from R4's `regex`, so an STU3
  primitive such as `date.value` reads its form instead of none (#875).

## [0.0.8] - 2026-10-18

### Added

- `fhir-types` 0.1.123 carries a release-neutral read of `ElementDefinition`,
  `definition::ElementDefinitionRead`, implemented for every version's
  generated `ElementDefinition` from that version's package (#836). It reads
  the element id, path, slice name, cardinality, `maxLength`,
  `contentReference`, the types with their profiles, target profiles,
  aggregation and versioning, the binding strength and value set, the
  constraints, the slicing, and `fixed[x]` and `pattern[x]` in their JSON
  form. STU3's single `type.profile` and `type.targetProfile` read as lists,
  and its `binding.valueSetUri` or `valueSetReference` as the value set's
  URL (STU3 and R4 elementdefinition.html), so the profile validator can
  read STU3 definitions without a second model. `fhirconnect` moves to
  0.1.138 with the requirement.
- The R4 profile validator is held to the HL7 FHIR Validator 6.10.4 on a
  synthetic corpus, the `validator-agreement` conformance corpus (#442): ten
  cases (conforming resources, and resources that break one invariant, one
  required binding, one profile cardinality, one slice and one entry
  profile, the EU ones against `patient-eu-core` and `bundle-eu-eps`), the
  reference outcomes recorded beside them, and
  `scripts/vendor/hl7-validator-agreement.sh`, which fetches the jar and the
  packages it loads by sha256 from the new "HL7 FHIR Validator" table of
  `docs/VERSIONS.md` and regenerates the outcomes offline. Nine of ten agree;
  the tenth is adjudicated in the test (the reference indexes a Bundle entry
  off by one, FHIRPath N1 §5.3.1).

- `fhirconnect` 0.1.136 holds every FHIR resource a run out of openEHR
  produces or creates to R4 `ext-1` before it leaves the engine (#651). An
  extension with a url and no value, or with a value and nested extensions,
  refuses the run as the new `EngineError::Invariant`, naming the constraint
  and the instance path, so a facade read or a `$tofhir` call refuses it
  instead of answering a resource that breaks an error-severity constraint
  (R4 conformance-rules.html §2.1.0.6). `engine::invariant` holds the checks,
  one per constraint key; `docs/architecture.md` §4.4 records why they are
  targeted checks and not FHIRPath evaluation. A consumer matching
  `EngineError` exhaustively gains a variant.
- The operator console has browser journeys, screenshots and a book page
  (#602). The journeys drive headless Chrome through chromedriver with the
  `thirtyfour` WebDriver client against a running bridge (`ferrobridge
  serve`'s run path over a `wiremock` CDR and a synthetic mapping tree) and
  a running console serving its release site bundle, and fail on any error
  the browser logs. They cover the sign-in, the shell and its theme switch
  and sign-out, the engine state, every mapping file view, the transform
  playground (an answer, a refusal, and an operations lane that is off) and
  the mapping editor end to end: a refused draft leaves the disk and the
  running set unchanged, a save is byte-identical and reloads the programs,
  and the bridge's audit line names the actor and the file and nothing of
  the draft. They run behind `FERROBRIDGE_JOURNEYS=1` in the new
  `journeys (browser)` CI job at the Chrome for Testing release
  `docs/VERSIONS.md` pins, which `scripts/release/journey-tools.sh` installs
  locally. `FERROBRIDGE_SCREENSHOTS=1` captures every console page in light
  and dark at 1440 pixels for the book's operator console page, and a guard
  in the ordinary suite fails on a console route without both images. The
  test OpenID Provider of the testkit can now sign a real browser in.
- The FHIRPath evaluator admits the functions FHIRPath 3.0.0 adds as
  Standard for Trial Use behind the opt-in
  `Environment::with_fhirpath_stu3_functions` (#633), so the default stays
  FHIRPath N1 2.0.0, the release FHIR R4 cites. This change implements
  `matchesFull()`, `trim()`, `split()`, `join()`, `encode()`, `decode()`,
  `escape()` and `unescape()`. HL7's FHIRPath R4 suite now counts as two
  corpora with a badge each: `fhirpath-r4` (874 of 886, N1) and
  `fhirpath-r4-stu3` (33 of 104, the tests that call one of the 13 3.0.0
  functions, run with the opt-in).
- The FHIRPath 3.0.0 opt-in adds `lowBoundary()`, `highBoundary()`,
  `precision()` and `comparable()` (#633). A decimal boundary is half a unit
  of its last place away, rounded outward to the precision asked for. A date
  and time boundary fills the missing components and keeps the value's own
  offset, as the 3.0.0 examples show. `fhirpath-r4-stu3` moves to 85 of 104;
  the suite cases that contradict those examples are the upstream report
  #815.
- The FHIRPath 3.0.0 opt-in adds `sort()`, with the `asc` and `desc` key
  directions of the 3.0.0 grammar's `sortArgument` (#633), which completes
  the 13 functions. `fhirpath-r4-stu3` moves to 93 of 104.

- The FHIRPath evaluator has a strict ordering mode,
  `Environment::with_strict_ordering`, off by default (#636). It refuses
  `first()`, `last()`, `tail()`, `skip()`, `take()` and the indexer over a
  collection derived from `children()` or `descendants()` with
  `EvalError::Unordered`, the error FHIRPath N1 §3.1 lets an implementation
  return for an order-dependent operation on a list whose order is
  undefined.

- The profile validator checks a resource against a profile on the
  abstract `Resource` or `DomainResource` (#620): a reference target, a
  `meta.profile` claim or a `profile` discriminator walks the resource over
  the profile's elements and its own core definition for the rest, so it
  conforms or fails instead of being listed. `Reason::AbstractProfile` is
  gone, as nothing is listed for it any more.

- The profile validator holds every resolved extension to where its
  definition admits it (#481): each `StructureDefinition.context` of the
  types `element`, `extension` and `fhirpath`, read as R4
  defining-extensions.html §2.5.1.2 and the `extension-context-type` code
  system define them, and each `contextInvariant` evaluated on the element
  holding the extension with `%extension` bound to it. A misplaced
  extension is an `extension-context` error and a broken context invariant
  a `context-invariant` error; a context the walk cannot decide, and a
  context invariant that does not parse or evaluate, stay listed as
  unevaluated with the reason. `Reason::ExtensionContext` now carries that
  reason as a `String`, and `Constraint::ContextInvariant` is new: a
  consumer matching the unit variant changes its pattern.

- A profile slice that holds too few items names why the closest item
  failed it (#490): when a `profile` discriminator, or slicing with no
  discriminator, keeps an item out of a slice that then falls short of its
  minimum, the errors of the rejected item with the fewest are reported as
  `slice-rejection` information beside the cardinality error (an EPS
  Bundle whose Patient lacks `birthDate` now names `birthDate`).

- The profile validator holds a `Reference` or a `canonical` to its
  element's `type.versioning` (#514, R4 elementdefinition.html
  §2.30.0.4.4): under `specific` a REST reference without `_history/[vid]`
  or a canonical without `|[version]` is a `versioning-mismatch` error,
  under `independent` one with a version is, and under any rule a
  `Reference` without a literal `reference` is. A reference that names no
  FHIR REST server counts as version specific (references.html,
  `Reference.reference`), so `independent` lists it as unevaluated.
  `Constraint::Versioning` and the reasons `NotRestfulReference` and
  `VersioningRule` are new.

- The operator console ships as its own image,
  `ghcr.io/ferrohealth/ferrobridge-viewer` (#603). `docker/viewer/Dockerfile`
  builds it on the bridge image's distroless base, runs as `65532:65532`,
  and probes itself with the binary's `healthcheck` subcommand. The
  reusable `release-viewer.yml`, called from the release lane, builds the
  console's musl binaries with `cargo auditable` and its site bundle, attaches
  them to the release with their checksums, provenance and SBOMs, and pushes
  the multi-platform image with the same attestations and self-verification
  as the bridge image; a cut refuses to publish without those assets.
  `compose.yaml` gains a `viewer` profile with a read-only root, every
  capability dropped, `no-new-privileges`, and the OIDC client secret as a
  file secret, and CI resolves the quickstart under every profile and
  dry-runs the console image build.
- `fhir-types` 0.1.118 resolves a JSON member name against the element
  table (#483): `TypeSchema::member` answers the element an object key
  names, the type code a choice form such as `valueQuantity` selects, and
  whether the key is the `_` sibling of a primitive (R4 json.html §2.6.2),
  and `FieldSchema::choices` lists a choice element's alternatives with
  their type codes. The profile validator uses both and drops its own
  copy of the choice matching. The change adds API and breaks none;
  `fhirconnect` moves to 0.1.132 with the requirement.
- `fhir-types` 0.1.119 lists every primitive type with the type its
  `StructureDefinition.baseDefinition` names, in each version's
  `schema::SCHEMAS.primitives`, read by `Schemas::primitive_base_of`
  (`code` specializes `string`) (#635). The new `primitives` field breaks a
  consumer that builds a `Schemas` value by hand: it adds the field.
  `fhirconnect` 0.1.133 follows the requirement.

### Changed

- FHIRPath `distinct()` and `isDistinct()` are near-linear (#803). An item
  is compared with `=` only against the kept items that share its value's
  bucket, so the result is unchanged and 10000 distinct strings take 1.5 ms
  where they took 1.4 s. The R4 core Bundle invariant `bdl-7` no longer
  grows quadratically with a Bundle's entries.
- `ferrobridge_fhirpath::model::path_types` types a path that continues
  through a choice element (`Observation.value[x].unit`, the `unit` of
  `Quantity`) or below a primitive (`string.extension`, the `extension` of
  `Element`), so the R4 core constraint sweep now also checks those 54
  invariants (#572). Only the invariants of the five logical models remain
  untyped.
- The profile validator and the HL7 v2 face each state their support for
  an STU3 terminology server (#558). The validator supports one: a binding
  to a versioned value set, which STU3 `$validate-code` cannot carry, is set
  aside with the client's `UnsupportedParameter` and stays listed while the
  other bindings are still sent, where before one such binding failed the
  whole batch. The HL7 v2 face does not: its translations name each table
  map by canonical `url`, which STU3 `$translate` lacks, so the run fails
  before anything is sent. `ferrobridge-term` gains `Client::check`, which
  answers whether the configured release can carry a request without
  sending it, and the validator's `Terminology` trait gains `supports`,
  defaulted.

- `fhirconnect` 0.1.135, the HL7 v2 face and the profile validator name a
  choice element's JSON members through the element table's
  `FieldSchema::choices` and `TypeSchema::member` (#813), so the R4
  json.html §2.6.2 naming rule lives in `fhir-types` alone. Breaking for a
  consumer of `fhirconnect::tree::element::Move`: `Move::Choice` carries
  `schema: &'static FieldSchema` in place of `variants`, whose alternatives
  `schema.choices()` lists.

- The profile validator indexes each Bundle once per validation, its
  entries by `fullUrl` and by their resource, so resolving a reference
  inside a Bundle no longer scans every entry twice (#515). A synthetic
  document of 12002 entries validates in 3.6 s instead of 9.9 s in a
  release build; the matching rules of R4 bundle.html §2.36.4.1 are
  unchanged.

- The profile validator checks an invariant a profile declares on a choice
  element it narrows against the types the profile keeps (#573, R4
  elementdefinition.html §2.30.0.4.2): an expression naming a member only
  a removed type defines is listed as refused at the check stage. An
  invariant the profile inherits is still checked against every type the
  base choice admits.

### Fixed

- A facade read, vread or search whose stored composition the engine refuses
  to render answers `500` with an `OperationOutcome` whose `issue.code` is
  `processing`, naming the refusal and never a clinical value (#831). It
  answered `422` before, the status of a write whose posted content is at
  fault; a read sends no content, so the failure is the server's (R4
  http.html §3.1.0.4). The row is `facade::status::OUTBOUND_REFUSED`, with
  a wire test per path; a write whose content the engine refuses keeps its
  `422`.
- `fhir-types` 0.1.122: the XML reader refuses an element or attribute under
  a prefix with no namespace declaration in scope as `MalformedXml` naming
  the prefix anywhere in a resource, not only inside the narrative, since
  such a document is not namespace-well-formed (Namespaces in XML 1.0 §5,
  Prefix Declared) (#830). Outside the narrative it answered
  `UnknownProperty` for an attribute and `WrongRoot` for a root before; the
  refusal stays a refusal and only its kind changes. `fhirconnect` moves to
  0.1.137 with the requirement.
- `/health/readiness` no longer answers `200` while the server is still
  handing the listener from the boot probe routes to the lanes (#796). When
  the CDR was not ready at boot, a successful retry marked the `startup`
  indicator up while the probe routes, which answer `503` for every other
  route, were still serving, so readiness reported ready a moment before
  the lanes did. The indicator now stays down, naming the handover, until
  the lanes serve their own readiness.
- `fhir-types` 0.1.121: the XML reader refuses a narrative element or
  attribute under a prefix with no namespace declaration in scope as
  `MalformedXml`, naming the prefix, since such a document is not
  namespace-well-formed (Namespaces in XML 1.0 §5, Prefix Declared) (#577).
  It refused these before as `UnknownElement` or `UnknownProperty`. The
  narrative content rules `txt-1` and `txt-2` stay invariants of
  `Narrative.div` that the profile validator evaluates through
  `htmlChecks()`, now with a test for each. `fhirconnect` moves to 0.1.135
  with the requirement.
- The FHIRPath `is` operator and `is()` function test a FHIR primitive
  against the types it specializes, so `Patient.gender is string` is true,
  as FHIRPath N1 §6.3.1 and the R4 `code` definition ask; `ofType()` and
  `as` keep every primitive an independent type (FHIR R4 fhirpath.html
  §2.9.1.5) (#635).
- A FHIRconnect operation the operations lane cannot serve answers with the
  true reason (#810). With `[operations] enabled = false` the `503` now says
  `[operations] enabled is false`; it said "no mapping set is configured"
  even when `[mappings] directory` was set, which is still the reason when
  it is not.
- The operator console's theme switch returns to the page it was used on
  (#602). It returned only to the dashboard and the About page, so a switch
  on any page added since landed elsewhere; it now returns to every route
  of the console, a file path below `/files` and `/edit` included, and still
  never off the console.
- The operator console serves the brand favicon at `/favicon.ico` (#602).
  Every first page a browser loaded asked for it and logged a `404`.
- A bridge refusal the console draws carries each issue's `details.text` as
  well as its `diagnostics` (#602). The FHIRconnect operations put their
  reason in `details.text`, so a refused `$tofhir` or `$toopenehr` showed
  its status and no reason.
- The profile validator holds a child that a profile's snapshot leaves out
  to the core definition of the type declaring it (#484), so the core
  bindings, invariants and fixed values of that child apply. Before, a
  partial snapshot left such a child with no element definition at all.
- `fhir-types` 0.1.119 holds the logical id of every resource to the `id`
  form, `[A-Za-z0-9\-\.]{1,64}`, in every version (#482). The published
  definitions type `Resource.id` as `id`
  (R4 resource-definitions.html#Resource.id), while the R4 4.0.1 package
  and 123 resource snapshots of the R6 ballot5 package state `string`
  (upstream report #798). The R4 and R6 element tables now list `id` for
  every resource's `id`, the generated decoders refuse an R4 or R6 resource
  whose id has a space, another character outside the form or more than
  64 characters, and the profile validator reports it as `lexical-form`.
  A consumer that decoded such a resource before gets a `BadValue` error
  at `<Type>.id`. One R4 example leaves the `fhir-r4` pass list, a
  `SearchParameter` whose 67-character id breaks the form.
  `fhirconnect` moves to 0.1.133 with the requirement.
- `fhir-types` 0.1.120 refuses a resource whose required repeating element
  is absent (#312): a `1..*` element such as `Provenance.target` or
  `SearchParameter.base` fails to decode with `MissingProperty` at its own
  path (R4 elementdefinition-definitions.html#ElementDefinition.min), and an
  empty array or a too-short one fails there too (json.html §2.6.2), where
  an empty array was reported at its parent. A `Path::lenient` reader keeps
  the items it finds. Each string primitive's lexical form is public as
  `<Primitive>::check(text)` with the new `codec::LexicalError`, and each
  version's `primitives::check_value(code, value)` decodes a JSON value as
  the primitive a type code names; the HL7 v2 face checks a value with it
  in place of decoding a probe `Extension`. A consumer that decoded a
  resource missing a required list before gets an error now. The
  `fhir-stu3`, `fhir-r4` and `fhir-r4b` pass lists lose the
  `SearchParameter` examples that carry no `base`. `fhirconnect` moves to
  0.1.134 with the requirement.

## [0.0.7] - 2026-10-17

### Changed

- The bridge's health and operator documents have one definition (#777):
  the new library crate `ferrobridge-operator-api` holds them as serde
  types, the server writes `/health/info`, `/health/readiness`, the engine
  state, the file listing and every load report through them, and the
  operator console reads them back into the same types, so a renamed field
  fails the build of both. The wire JSON is unchanged. The console's server
  half now links three workspace crates, and `tests/it/boundary.rs` holds it
  to them.
- A facade search translates a `conceptmap` code once per request (#763):
  the page and its `Bundle.total` share the answers of one terminology
  session, so a code repeated across their entries costs one
  `ConceptMap/$translate` call. Nothing is kept past the request.
- The facade, the FHIRconnect operations lane, `mapping check` and the
  operator API load a FHIRconnect set through one path,
  `mappings::compile` (#725): one read, one template resolution from the
  template directory or the CDR, one compile loop. The boot refusals are
  unchanged.
- `fhirconnect` 0.1.131: the four seam traits, `ReferenceSource`,
  `IdentitySink`, `Terminology` and `MappingFunctions`, require
  `Send + Sync`, and a compile-time assertion keeps `Seams` `Send`, so an
  async caller holds the seams of a run across an `.await` (#764). This
  breaks the crate's public API: an implementation that holds a `Cell` or a
  `RefCell` moves to a `Mutex` or an atomic. The facade's transaction path
  now looks a reference up in the Bundle's own entries through
  `BundleReferences` instead of copying them into its resolved set.

- A facade search lists every resource a `hierarchy.split` with
  `create: resource` creates beside the entry's own resource, each once
  (#731). A page holds at most `_count` resources and may end between two
  occurrences of one entry, `Bundle.total` counts every resource (the count
  reads the rows for such a context), and an `_id` naming a created resource
  answers that resource alone instead of matching nothing.
- `fhirconnect` 0.1.130: the four `operations::run` entry points
  (`to_fhir`, `to_fhir_with_warnings`, `to_openehr`,
  `to_openehr_with_warnings`) take the caller's `&Seams` in place of a
  `&dyn MappingFunctions` (#722), so a caller supplies the terminology server
  beside the mapping functions. This breaks the crate's public API: a
  consumer passes `&Seams::default().with_functions(functions)` where it
  passed `functions`. `$toopenehr` resolves a reference outside the request
  Bundle through the reference source the seams carry.
- The facade resolves a reference a request names and does not carry, for a
  `reference` mapping that reads it (#224). A relative reference, or one under
  `[facade] base_url`, is read through the identity map and the CDR; an
  absolute one is fetched only from a base listed in the new
  `[facade.references] fetch_bases` (empty by default, so nothing is fetched
  until you list a base), with redirects refused, `timeout_ms` (default
  10000) per fetch and `max_depth` levels (default 2), each reference once. A
  reference that is not resolved is a declared skip the write proceeds
  without; the log names the reference, the base and the upstream status, and
  `$validate` answers it as a `warning` issue. In a transaction Bundle an
  entry answers a reference to its `fullUrl` or its `<Type>/<id>` first
  (#753).
- `ferrobridge-term` translates by concept map with an optional target
  system and an optional `reverse` (#721). This breaks the crate's public
  API: `Client::translate` takes a `Translation` (`Translation::new(system,
  code)` with `with_version`, `with_concept_map`, `with_target_system` and
  `with_reverse`), and `Request::Translate` wraps one. Each of `version`,
  `url`, `targetsystem` and `reverse` is sent only when it is set, as R4
  `ConceptMap/$translate` declares each `0..1`, so a FHIRconnect
  `conceptmap`, which names only the map, can be translated in both
  directions.
- A resource the facade's outbound mapping creates, a further
  `hierarchy.split` occurrence with `create: resource` or the target of a
  `reference` mapping, is no longer carried as a contained resource with a
  `#id` reference (#225). It gets an identity-store binding of its own under
  an id derived from its parent's entry, the creating mapping and the openEHR
  occurrence, stable across re-runs and composition versions, and the parent
  references it as `<Type>/<id>`. `GET /fhir/<Type>/<id>` and the vread answer
  it, a `PUT` of it answers `405`, and a type only a `reference` creates is
  declared with `read` and `vread` in the `CapabilityStatement`. The identity
  store writes schema 3 and reads schemas 1 to 3; a file of schema 1 or 2
  opens unchanged and is stamped 3, and a build before this one refuses a
  schema 3 file by name.
- The FHIRconnect operations lane reads its mapping directory through the
  walk the facade uses (#524), so a `.YML` or `.YAML` file is now read by both
  lanes; the operations lane read only the lower-case spellings before.
- The README, the book's Licensing page and the landing page answer "do you
  need a commercial licence?" at a glance (#111): a table of what you are
  doing, what you need and the part of `LICENSE` that decides it, the same
  shape as the FerroHEALTH family table, with the change date and the
  commercial-licence contact beside it. The README's top navigation links the
  table, and the `ferrobridge-fhirpath` and `ferrobridge-validator` READMEs
  state the terms like the other BUSL-1.1 crates.
- `SECURITY.md` and `CONTRIBUTING.md` keep what is particular to FerroBRIDGE
  and link the FerroHEALTH family book at <https://ferrohealth.eu/docs/> for
  the rest (#402). `SECURITY.md` keeps the supported versions, the reporting
  route, the response times, the scope and release verification, and links
  the family policy for disclosure, advisories and the support period.
  `CONTRIBUTING.md` describes the current build and test gate,
  `scripts/checks/fast.sh`. The README and the book's introduction link the
  family book for the manufacturer, the Cyber Resilience Act, how the
  products fit together, and licensing and trademarks.
- The identity store records its schema (#298): a file with no schema row,
  which 0.0.6 or earlier wrote, reads as schema 1 and is stamped on open, and
  a file in a schema this build does not read stops the start with an error
  naming the file, the schema found and the schemas this build reads, leaving
  the file unchanged. The schema this build writes is in the entry for #225.

### Added

- The console edits mapping files (#608). A text area opens a file with
  the digest the operator API's `ETag` names. Check sends the draft to
  `POST /operator/mappings/check` and shows its diagnostics inline. Save
  sends the draft's exact bytes to `PUT /operator/mappings/{path}` under
  `If-Match` (or `If-None-Match: *` for a new file), with a one-line reason
  in `Ferrobridge-Reason`, behind a confirmation the server checks again.
  The result takes the focus: the reload's report after a save, the
  diagnostics of a refused draft (nothing written, the running set
  unchanged), or the `412` conflict when the file changed meanwhile.
  Reload calls `POST /operator/reload`. A provisioned file opens for a check
  alone, and no draft reaches a log line. The WebAssembly budget rises to
  314 KiB with the measurement in `.claude/rules/leptos-ui.md`.
- The console has a transform playground and a validation dry run (#605).
  The playground runs `$tofhir` (a canonical or FLAT composition, a
  template id and a `context.patient` reference) and `$toopenehr` (a
  `Bundle`, a template id and the composition format) against the bridge's
  running programs. The dry run runs `$validate` on a resource type the
  `CapabilityStatement` declares it on. What the operator enters travels in
  the request body alone, with autocomplete off. Every answer is `no-store`
  and drawn on the server: the `Bundle`'s resources, the composition, and
  the `OperationOutcome` issues ordered by severity, with the raw JSON
  behind a disclosure. A refusal shows its status and diagnostics, and
  nothing is stored or logged. A form waits for its page to hydrate, and a
  plain post is refused before the bridge is asked.
- The console shows the mapping files (#607): the list from `GET
  /operator/mappings` with each file's language, kind, owner, whether it is
  writable and its diagnostics count, and each file at `/files/{path}` from
  `GET /operator/mappings/{path}`, verbatim, one numbered line per line, its
  YAML highlighted on the server and its SHA-256 from the `ETag`. Beside
  each file are the running load's diagnostics about it, read into
  `openehr_mapping_core::diagnostic::Diagnostic` and each linked to its
  line. A file that is not UTF-8 is refused, never shown altered, and a path
  that is not plain names below a root is refused before the bridge is
  asked.
- The console shows the engine state (#604). The dashboard has the
  bridge's build facts, pins, lanes and listeners from `GET /health/info`,
  its readiness indicators from `GET /health/readiness`, and the counts of
  its running load from `GET /operator/state`. The capability screen shows
  the R4 `CapabilityStatement` as cards for its resources with their
  interactions, search parameters and operations, the system level and the
  security, with the JSON behind a disclosure and the SMART discovery
  document beside it. The mappings overview shows each context's program
  with its template, profile, resource type, models, extensions and search
  declaration, the templates with their source, the OMOCL files, and every
  diagnostic, read into `openehr_mapping_core::diagnostic::Diagnostic`. Each
  screen is drawn on the server. A refused or unreachable call draws its
  status and diagnostics, or the fault, in its section.
- The console has its shell and visual system (#601): a role layer
  (`surface`, `ink`, `muted`, `accent` and the status tints) derived from the
  "Indigo & Iron" brand tokens, the light, dark and system themes drawn by
  the server from a cookie and switched by a plain form post, the top bar
  with the bridge's status and version as a word and a tint, the theme
  switch and the operator menu, the navigation grouped Overview, Mappings,
  Tools and Bridge with a drawer on a narrow screen, a skip link, an About
  page naming Cadasto B.V., and the page for a path the console does not
  serve. A test computes WCAG 2.2 contrast for every text and ground pair in
  both themes (4.5:1 for text, 3:1 for a control edge and the focus ring),
  and the scroll padding keeps a focused control clear of the top bar (SC
  2.4.11). The WebAssembly budget rises to 244 KiB with the measurement in
  `.claude/rules/leptos-ui.md`.
- The operator API saves search declarations (#766): `PUT
  /operator/mappings/fhirconnect/{name}.search.yml` checks the declaration
  against the context it names and writes it under
  `mapping_dir/fhirconnect/`, where it was refused with `400` before. The
  reload binds every declaration, provisioned and console, and swaps them in
  with the facade's programs. A declaration that does not bind answers `422`
  with an `fb-search-declaration` diagnostic and changes nothing.
- The operator API saves OMOCL files (#757): `PUT /operator/mappings/omocl/{path}`
  checks the draft with the whole set and writes it under
  `mapping_dir/omocl/`, where it was refused with `409` before. `etl run`
  reads that directory beside `[mappings] omocl` whenever the operator API is
  on, through the same OMOCL load the reload checks with: a provisioned file
  owns a path both directories hold, and two files that define one mapping
  refuse the run.
- The operator API checks, saves and reloads mapping files (#597), with
  `[operator] mapping_dir` set: `POST /operator/mappings/check?path=` answers
  a draft's diagnostics over the running set; `PUT /operator/mappings/{path}`
  with `If-Match` (or `If-None-Match: *`) and a `Ferrobridge-Reason` header
  saves a FHIRconnect file under `mapping_dir/fhirconnect/` when the whole
  set compiles with it, written to a synced hidden file and renamed into
  place, and answers `422` with every diagnostic, leaving disk and programs
  unchanged, when it does not, `412` on a stale `ETag`, `428` without a
  precondition and `409` over a provisioned file; `POST /operator/reload`
  compiles the files on disk. A clean set replaces the facade's programs and
  search declarations, the FHIRconnect operations and the operator state in
  one swap each request reads at entry, so the `CapabilityStatement` follows
  a save at once. Console files join the set at start-up. Each save leaves an
  audit line with the caller's `sub`, the file, the old and new SHA-256 and
  the reason, never content. `compose.yaml` mounts `./operator-mappings` as
  the one writable path beside the read-only root file system.
- Operators sign in to the console with OpenID Connect (#600): the
  authorization code grant with PKCE (`S256`) and a `nonce`, the ID Token
  checked against the provider's JWK Set, issuer, audience, `azp` and
  `nonce`, and a session held on the console's server in two bounded pools,
  carried by one `__Host-` `HttpOnly` `SameSite=Lax` cookie. The console
  refreshes the access token on its server, once per session at a time,
  keeps a rotated refresh token, and ends the session when the provider
  refuses a refresh. `POST /logout` ends the session and sends the operator
  to the provider's end-session endpoint with the ID Token hint. Every
  request other than a safe method is taken only from the console's own
  pages, and the console calls the bridge with the operator's own access
  token. `[session]` and `[oidc]` configure it, and the book's Operate
  section documents it under "The operator console". The test OpenID
  Provider is `ferrobridge_testkit::oidc`.
- `ferrobridge serve` sends the FerroHEALTH installation report to FerroPULSE
  on its report envelope v2 (#581): one `start` report per process start and
  one `daily` report a day to `https://report.ferropulse.eu/v1/report`,
  carrying the version, the licence type, the deployment kind, coarse host
  size, the enabled lanes, the mapping counts as ranges, the upstream health
  and latency histograms per route group, and never clinical content, an
  identifier other than the random instance id, a mapping name, a URL or a
  request path. The new `[usage_report]` section (`enabled`, `endpoint`,
  `state_dir`, `deployment`) configures it; it is on by default, sends
  nothing without a writable `state_dir`, stays off in a CI environment,
  and logs one boot line saying which. The compose file keeps the instance
  id on a new `ferrobridge-state` volume. The book's new Operate page, The
  usage report, lists every field and carries the privacy notice. Every
  report the server builds is validated in the tests against FerroPULSE's
  schema, vendored by `scripts/vendor/ferropulse-schemas.sh`, and
  `scripts/checks/usage-report-off.sh` (a new CI job) fails a test launcher
  that leaves the report on.
- The daily installation report counts the HL7 v2 face's messages and the
  mapping failures (#744): a new `hl7v2_message` latency group times each
  message from its frame to its acknowledgment, the counters `hl7v2_aa`,
  `hl7v2_ae` and `hl7v2_ar` count the acknowledgment codes the face sent,
  and `mapping_failures` counts each resource or composition a FHIRconnect
  program refused to map, on a facade or HL7 v2 ingest, on a facade read or
  search (#773) and on an operation call. The book's usage report page lists
  the new keys.
- The server translates the codes of every `conceptmap` mapping through the
  configured `[terminology]` server (#722), on the FHIR facade, the
  `$tofhir` and `$toopenehr` operations and the HL7 v2 face. A composition
  going into FHIR calls `ConceptMap/$translate` with the map `url` and the
  source code, and FHIR going into openEHR adds `reverse=true`. Every code is
  resolved before the run that builds the result, so a terminology fault
  never leaves a half-built document. With no `[terminology]` section a
  `conceptmap` refuses with "no terminology server is configured to
  translate through".
- `fhirconnect` 0.1.128 translates the codes of a mapping that names a
  `conceptmap` through `ConceptMap/$translate` (#219), over a new
  `engine::terminology::Terminology` seam that `Seams::with_terminology`
  sets. With no server configured the run refuses
  (`EngineError::Terminology`), so a code is never passed through under a
  system it was not translated into. Each distinct code is translated once,
  with the resource's own system and code, before the composition is built;
  only an `equivalent` or `equal` match counts, and the translated concept's
  display wins over the source text. An untranslatable code at an optional
  element writes nothing and is declared as `SkipReason::Untranslated`; at a
  required element it refuses the unit (`EngineError::Untranslated`).
  Breaking for a consumer that matches `SkipReason` exhaustively: add an arm
  for `Untranslated`.
- The read-only operator API (#596), behind `[operator] enabled` (off by
  default, refused at boot without `[auth]`): `GET /operator/state` answers
  the compiled programs with their files, templates and search declarations,
  the OMOCL validation result and every diagnostic of the running load;
  `GET /operator/mappings` lists every mapping file with its language, kind,
  SHA-256, owner and diagnostics; `GET /operator/mappings/{path}` serves a
  file verbatim with its SHA-256 as the `ETag`, confined to its directory.
  Every route answers `401` without a token and `403` without
  `auth.operator_scope`, and logs one audit line naming the caller and the
  route, never content. The book's Operate section has a page for it.
  Every diagnostic it and `ferrobridge mapping check --format json` answer
  is the serde form of `openehr-mapping-core`'s `Diagnostic` (#726), so
  `model_path` is now an array of steps.
- `$validate` admits a token that carries the operator scope beside its `c`
  or `u` permission, and `$tofhir` and `$toopenehr` admit it as they admit
  any valid token, so an operator console dry-runs a mapping without a
  clinical write scope (#598).
- `ferrobridge mapping check` runs (#595). It loads the FHIRconnect tree of
  `[mappings] directory`, compiles every context against its template from
  `[mappings] templates` or the `[cdr]`, loads and validates the OMOCL files
  of `[mappings] omocl`, and prints every diagnostic with its file, line,
  column, severity, code and message, as text or with `--format json`. It
  exits 0 when no diagnostic is an error, 1 when one is, 69 when the check
  cannot run and 78 when the configuration names nothing to check. The
  checker is the library module `check`, which the operator API reuses.
- `openehr-mapping-core` 0.1.113: `Diagnostic` has a serde form (#726), one
  flat object with `file`, `line`, `column`, `severity`, `code`, `message`,
  `mapping` and `model_path`, and reading it back refuses an invalid code or
  mapping name as the constructors do. `DiagnosticCode::parse` reads a code
  from its stable spelling. `fhirconnect` moves to 0.1.129 with it, since it
  pins `openehr-mapping-core` exactly.

- `scripts/deploy-probe.sh` probes a running deployment at a base URL (#220)
  and reports each lane (health, the facade under `/fhir`, the FHIRconnect
  operations) as `on`, `off`, `failing` or `uncovered`. An `uncovered` lane
  fails the run with its own exit status, `--expect <lane>=<on|off>` fails a
  lane in the wrong state, and the report names the findings each lane was
  not observed in. The Operate section of the book documents it under
  "Checking a deployment".
- The operator console has its crate, `app/ferrobridge-viewer` (#599): the
  `ferrobridge-viewer` binary, a Leptos app rendered on the server and
  hydrated in the browser, with `serve`, `config check` and `healthcheck`.
  It reads a TOML configuration with `FERROBRIDGE_VIEWER__<SECTION>__<KEY>`
  overrides and `_file` secrets, answers every response with a per-response
  nonce Content-Security-Policy, `nosniff`, `DENY` framing and
  `no-referrer`, marks every document `no-store`, and compresses only its
  site bundle. Its bridge client reads the bridge's R4 `CapabilityStatement`
  and keeps the status and body of a refusal. A test holds its server half
  to `openehr-mapping-core` and `fhir-types` of the workspace and its browser
  half to none, and the CI `viewer` lane lints the WebAssembly half, builds
  the site bundle with pinned tools and fails it above a 112 KiB
  brotli-compressed budget. Sign-in and the pages follow in #600 and #601.
- `fhir-types` 0.1.117 carries a search parameter registry per FHIR version
  behind `resources` (#522): `<version>::search_parameters::SEARCH_PARAMETERS`
  holds every `SearchParameter` of the core package, apart from its examples,
  with canonical, code, base types, type and expression, and
  `SearchParameters::of(type, code)` answers the standard parameter a resource
  type answers, its own or a base type's. `fhirconnect` moves to 0.1.127 with
  it.
- The facade refuses at boot a search declaration that gives the code of a
  standard R4 search parameter of its resource type another type, and the
  `CapabilityStatement` names the standard parameter's canonical as
  `searchParam.definition` for every declared standard code (#522).
- `/health/readiness` carries a `cdm` indicator when a `[cdm]` section is
  configured (#615). It opens one connection to the CDM database over the
  configured TLS and asks `SELECT 1`, and reports down with the reason on a
  refused connection or a failed query, so an unreachable CDM shows before the
  next `etl run` fails. Without `[cdm]`, readiness is unchanged.
- The operate book says where the FHIR facade's identity store lives, which
  volume it needs on a read-only root filesystem, and what happens across
  replicas and restarts, with a Kubernetes pod spec (#419). The container
  page no longer says the server writes nothing.
- A facade read and vread answer `Last-Modified`, the commit time the CDR's
  revision history records for the version (#348). Each read makes one more
  CDR call, `GET /ehr/{ehr_id}/versioned_composition/{uid}/revision_history`.
  The `CapabilityStatement` declares `versioning: versioned-update` and
  `readHistory: true` on every resource type.

### Fixed

- The operator API checks and compiles the console's FHIRconnect files on
  every save and reload when no `[mappings] directory` is provisioned
  (#774). Before, those files were listed and never checked, so a broken
  draft was written. In that deployment the templates come from the CDR.
- The request log writes `<unmatched>` as the route of a request no route
  matched (#746), instead of the raw path the client sent, so an identifier
  in that path no longer reaches the log.

- A percent-encoded `_count`, such as `_count=%32%30`, reads as its decoded
  value on every facade route (#523). The request guard read `_count` from
  the raw query and refused it with a `400`, while the search read the
  decoded value; both now read the one decoded value.
- A vread of an earlier version after the latest version was deleted answers
  that version (#348). The facade names the version from the revision
  history, where it took the creating system from the latest version and so
  answered `410`.
- A CDR call whose token the CDR refused, and whose renewal the token
  endpoint then refused, is no longer retried (#663). The client asked the
  refusing token endpoint again on every retry of a `GET`; it now ends the
  call after the one renewal, with the `401` standing and the token error as
  its cause, and the facade still answers it with the credentials `502`.
- A CDR that does not answer the boot template fetch yet no longer fails the
  start (#422). `serve` binds its listen address, answers liveness `200` and
  readiness `503` with a `startup` indicator naming the attempt and its
  reason, and tries the start again after a wait that doubles from 1 to 30
  seconds, so a Kubernetes pod that starts before its CDR stays up instead of
  crash-looping. A documented refusal, such as a `404` for a template the CDR
  does not hold, still stops the start.
- The facade keys a second or later entry of a composition by the openEHR
  positional path `/content[<n>]`, `n` its 1-based place in `content`, and
  the first by `/content[<archetype>]`, both built with the `openehr-rm` path
  types (#242). Earlier builds wrote `/content[<archetype>, <n>]`, which the
  openEHR BASE path grammar reads as a name predicate and refuses. Each new
  binding records identity derivation 2. An id an earlier build recorded
  under the old form keeps naming its entry: the facade looks the old key up
  when the new one is unbound and still reads a stored binding of the old
  form, so no resource a client holds is renamed. A resource first bound by
  this build gets an id derived from the new path.
- A binding a build up to 0.0.5 recorded for a composition holding several
  entries of one archetype named its entry by its place in `content`, and
  0.0.6 read the same `/content[<archetype>, <n>]` text as the `n`th entry
  of the archetype, so such a resource could answer another entry (#659).
  The facade now reads both meanings: the path resolves when one names an
  entry or both name the same one, and when they name two entries, the read,
  search or bind that meets it answers `500` with an `exception` issue naming
  the path, and no id moves to another entry.
- A transaction entry, and a retry that binds a contribution an earlier
  delivery committed, now derive the entry's identity from the composition
  the CDR stored at its version (#284). Before, they derived it from the
  composition the current run built. Nothing the derivation reads differed
  between the two, so no id changes. A CDR that stores an entry
  `LOCATABLE.uid` the sender did not send now gives that entry the same id on
  the transaction path as on the single create.
- The `409` a create meets when an identity store written before 0.0.4 binds
  its `id` to two compositions now names the repair (#298): its `conflict`
  issue lists the resource id of each composition, and an update
  (`PUT [base]/[type]/[id]`) of the one the sender means revises it.
- A stored version container that the openEHR BASE `HIER_OBJECT_ID` grammar
  refuses, or a stored `ehr_id` carrying a character that would change the
  request path, now answers a `500` whose `exception` issue names the
  resource the record belongs to, the field and the value (#280). Before, the issue named
  neither the resource nor the field. The Operate page on failure and
  identity states the rule.

### Security

- An inline secret in the configuration file (`bearer_token`, `password`,
  `client_secret`, the `[cdm] url`) is a `SecretString` from the moment the
  file is parsed, so a `Debug` rendering of the configuration tree redacts it
  and its memory is zeroed when it is dropped (#309). A `_file` sibling's
  text is wrapped the same way as soon as it is read.

## [0.0.6] - 2026-10-17

### Added

- A FerroBRIDGE OMOCL `Person` mapping for the KDS person template (#568),
  `crates/omocl/tests/fixtures/projects/ferrobridge/kds_person/kds_person_data.yml`.
  The corpus file `person_data/person_data_v0.yml` reads gender at
  `items[at0019]`, which `KDS_Person` does not carry, so every KDS person
  took `gender_concept_id` 0. This file reads the administrative gender at
  `items[at0022]`: its code resolves through the loaded OHDSI vocabulary
  into `gender_concept_id` and is kept in `gender_source_value`, and a person
  with no gender, or a code with no standard concept, takes concept 0. Point
  `[mappings] omocl` at a directory holding it in place of the corpus file.
- `[etl.vocabulary_aliases]` maps a terminology id, such as a URI or an OID,
  to the OHDSI `vocabulary_id` the ETL looks a coded value up in (#625).
  The table is added over the defaults (`LOINC` to `LOINC`, `SNOMED-CT` to
  `SNOMED`) and checked at load: an empty id or vocabulary, or a vocabulary
  longer than the 20 characters of OMOP CDM v5.4 `VOCABULARY.vocabulary_id`,
  refuses the start. A KDS administrative gender coded under
  `http://terminology.hl7.org/CodeSystem/v2-0001` now reaches
  `person.gender_concept_id` once that id is aliased to the vocabulary that
  holds its codes; before, any terminology id longer than 20 characters
  resolved to concept 0.
- The FHIR facade answers `batch` Bundles on `POST [base]` (#531). Each entry
  runs as the read, vread, search, create or update its `request` names,
  through the same handler as the single interaction, with `ifMatch` and
  `ifNoneExist` as its conditional headers and the request's
  `Prefer: return` applied to it, and the answer is a `batch-response`
  Bundle with one entry per request entry in the same order, each carrying
  its status, `location`, `etag` and resource, or its `OperationOutcome` in
  `response.outcome` (R4 http.html §3.1.0.11). A CDR refusal of one entry is
  that entry's status through the status table and the others still run.
  Under `[auth]` each entry is authorised on its own, and an entry the token
  does not cover, or one outside a `patient/` token's compartment, answers
  `403` inside the response. An entry referencing another entry's `fullUrl`
  answers `400`, as R4 calls it non-conformant, and a Bundle with an entry
  that has no `request`, or a `POST` or `PUT` with no resource, is refused
  whole with `400`. Each entry leaves its own audit line, with its position
  as `entry`, beside the request's line, whose interaction reads `batch`. The
  `CapabilityStatement` declares `batch` beside `transaction`.
- The FHIR facade answers search (#98): `GET [base]/{type}?…` and
  `POST [base]/{type}/_search` over an AQL projection declared beside the
  context mapping, in a `<name>.search.yml` file that names the context, the
  subject parameters, the `token`, `string` and `date` parameters with the
  repeated node each is read under and its path relative to that node, and
  the total order pages are read in. The query binds that node in its `FROM`
  once per parameter occurrence, so a token's code and system always come
  from one coded value (#526), a path crossing a node the template lets repeat
  below the bound one is refused at load, and a composition matching on
  several nodes is one entry, counted once. FHIRconnect leaves
  search out, so the format is FerroBRIDGE's own. Every declaration is checked
  and every query it can build is parsed at boot, and a declaration that does
  not parse refuses the start. A search answers a `searchset` Bundle with an
  `id`, `meta.lastUpdated`, one entry per composition with a unique `fullUrl`
  and `search.mode = match`, `total` counting matches, and `self` and `next`
  links over the CDR's `offset` and `fetch` paging. `_id`, `_count` (capped by
  the new `[facade] search_count_max`, default page `search_count`), `_count=0`
  and `_summary=count`, `_sort` and `_total` are supported. A parameter the
  type does not declare is a `400` naming it unless the client sends
  `Prefer: handling=lenient`; an unsupported modifier is always a `400`. An
  unknown subject or id is an empty searchset with no CDR call, and a CDR
  refusal maps through the facade's status table, a query `400` to a `500` and
  a query `408` to a `502`. The `CapabilityStatement` names `search-type` and
  exactly the declared parameters with `_id`. Under `[auth]`, a search needs
  the `s` permission of its type, and a `patient/` token's search is held to
  its patient's EHR.
- FHIR `Patient` from the KDS person template through FHIRconnect (#468).
  The published KDS person chain of the FHIRconnect mapping library compiles
  against the published `KDS_Person` operational template, which
  `scripts/vendor/kds-person-opt.sh` vendors from the openFHIR test resources,
  under a FerroBRIDGE project context, and a synthetic MII Person `Patient`
  holds both lens laws through it. The published files that do not load,
  compile or convert are replaced by stand-ins, each refusal pinned by file
  and line; the defects are recorded on #475 and #468. Seven library files
  join the mapping-library pass list and the chain joins the round-trip one.
  `fhirconnect` 0.1.114 adds the `DV_DATE` against `date` and `DV_BOOLEAN`
  against `boolean` cells, reads `value` on a primitive as the primitive
  itself, the form FHIRconnect writes in a condition, and writes the
  context's `health_care_facility` as the `_health_care_facility` family. The
  facade keys a `Patient` by its first identifier with a value, so a
  `Patient` written through it is stored as the `KDS_Person` composition of
  its own EHR and reads back.
- The terminology client speaks FHIR STU3 (3.0.2) beside R4 and R4B (#455).
  `[terminology] wire_version = "stu3"` selects it, and every operation and
  the batch go through the generated STU3 operation contracts. The client
  sends a code system version as STU3's `version` on `$validate-code`, reads
  STU3's `code`-typed `$lookup` property values, and reads the same
  `$translate` match parts and equivalence codes as R4. A request naming a
  parameter STU3 does not declare (a concept map URL on `$translate`, a
  value set version on `$validate-code`) is refused with
  `Error::UnsupportedParameter` before anything is sent.
- The FHIR facade authenticates its callers as a SMART App Launch 2.x
  resource server (#400). A new `[auth]` section, off by default, names the
  issuer and the audience; the issuer's metadata and key set are read at
  boot, and every request under `/fhir` needs a bearer JWT access token
  (RFC 9068 profile by default) except `GET /fhir/metadata` and the new
  `/.well-known/smart-configuration` document. A missing or invalid token
  answers `401` and a token whose SMART v2 scopes (`patient/`, `user/`,
  `system/` with `cruds`, v1 `.read` and `.write` included) do not permit
  the request answers `403`, neither naming a claim or a scope. A
  `patient/` token reaches only its patient's compartment, a transaction is
  authorised entry by entry and fails whole, a create that revises a
  resource the facade holds needs `u` beside `c`, a scopeless token gets system
  rights only for a listed subject, and every FHIR request leaves one audit
  line on the `ferrobridge::audit` target without the token or the body.
  The `CapabilityStatement` carries `rest.security` with the SMART service
  and the `oauth-uris` extension. With `[auth]` off the facade stays open,
  and the server warns at start-up.
- The R4 profile validator evaluates every invariant on every element in
  play, the core definitions' and each profile's, with `ferrobridge-fhirpath`
  on each occurrence of its element (#439). The focus is the element,
  `%resource` the resource holding it and `%rootResource` its container when
  it is contained. A failed invariant is an issue of type `invariant` under
  its key and declaring canonical with the constraint's own severity; a
  best-practice one (`elementdefinition-bestpractice`) is a warning unless
  `Validator::with_best_practice(BestPractice::Error)` asks for errors. An
  empty result neither meets nor breaks the rule, which asks for "true"
  (conformance-rules.html §2.1.0.6), and is listed (`Reason::InvariantEmpty`). `resolve()` reaches contained resources
  and Bundle entries, `memberOf()` reads the value sets of the package set
  and `conformsTo()` validates against a profile of it. An invariant whose
  expression does not parse, does not fit its element's type or does not
  evaluate, including a call the run cannot answer, is listed as unevaluated
  with the error (`Reason::InvariantRefused` and `Reason::NoExpression`
  replace `Reason::Invariants`), and the published defects of
  `cid-0`, `inv-1` and `dom-3` name their upstream report. A constraint the
  snapshot repeats from the core is evaluated once per occurrence.
  `ferrobridge-fhirpath` adds `Focus::within` to name the resources
  `%resource` and `%rootResource` stand for.
  and the server warns at start-up. The guard classifies every route under
  `/fhir` by name, and a route it does not classify answers `403` without
  reaching a handler, so a route added without a classification fails closed
  (#547).
- `fhir-types` 0.1.111 names each type's base type in the element table
  (`TypeSchema::base`, from `StructureDefinition.baseDefinition`, and for a
  backbone element the `BackboneElement` or `Element` its element names), in
  every version, and carries the abstract types a base chain passes through
  (`Resource`, `DomainResource`, `BackboneElement`, and from R5 `Base`,
  `DataType` and `BackboneType`) as table-only entries.
  `Schemas::base_of` and `Schemas::specializes` walk the chain.
  `ferrobridge-fhirpath` reads it, so `is`, `as`, `ofType` and a leading type
  name see `Age` as a `Quantity` and `Patient` as a `DomainResource` and a
  `Resource`; the R4 profile validator takes a resource under an element typed
  `DomainResource` only when its type specializes `DomainResource`, so a
  `Binary` or a `Bundle` there is refused, and the same base chain decides the
  profiles such an element applies and a `type` slicing discriminator (#458).
- The R4 profile validator resolves references inside a Bundle by the method
  of the R4 Bundle page (absolute, relative against the entry's `fullUrl`,
  `urn:uuid:`, version-specific through `meta.versionId`), with a reference
  that matches two entries an error, so a `resolve()` discriminator reaches
  across entries (#441). It holds the resolved target to the element's
  `type.targetProfile`, any of them, and the reference to its
  `type.aggregation`; validates every resource against each profile it
  claims in `meta.profile`, reporting a claim the package set lacks; and
  holds a document Bundle to the content rules of R4 documents §3.3.1: every
  resource the Composition references is in the Bundle, and the Bundle holds
  only the Composition, what it references directly or indirectly, a CSS
  stylesheet `Binary` and the `Provenance` of what it includes. Target and
  claimed profiles are no longer listed as unevaluated when the validator
  can check them.
- `scripts/vendor/profile-packages.sh` fetches the package set of the R4
  profile validator at build time into the ignored
  `docs/specs/fhir-packages/<package>#<version>/package/` (#435), about
  570 MB that is never committed; only each `PROVENANCE.md` is. The set is the HL7 Europe Patient Summary `hl7.fhir.eu.eps` 1.0.0-ballot, HL7
  Europe Base `hl7.fhir.eu.base` 2.0.1 and the International Patient Summary
  `hl7.fhir.uv.ips` 2.0.0, with every package their `package.json` files name,
  transitively, at the version each dependent names: 17 package versions,
  among them EU Base 2.0.0 (the version EPS names) and five versions of
  `hl7.terminology.r4`. `hl7.fhir.r4.core` 4.0.1 is read from the generator's
  tree. Each tarball is checked against the registry shasum, and each tree
  against the file count and digest `docs/VERSIONS.md` pins, a cache-restored
  tree included. The CI job `profile-packages` fetches the set over a cache
  keyed on the pins and runs `--check`, which fails when a dependency of a
  pinned package is not pinned too; `scripts/checks/conformance.sh` fetches
  the set beside the other build-time inputs.
- `ferrobridge-fhirpath`, a FHIRPath evaluator for FHIRPath Normative
  Release 2.0.0 with the FHIR R4 additions (#436): parse an expression once,
  check its paths against the context type, and evaluate it on a resource or
  an element with exact decimals and dates that keep their precision.
  `resolve()`, `memberOf()`, `subsumes()`, `conformsTo()`,
  `elementDefinition()` and `slice()` call seams you supply, and a call
  without its seam is an error naming the function. The HL7 FHIRPath test
  suite for R4 runs as the `fhirpath-r4` conformance corpus, and every
  invariant of the vendored FHIR packages parses.
- `ferrobridge-fhirpath` converts quantities by UCUM (#459): `=`, `~`, the
  comparisons, `+` and `-` work across commensurable units in the more
  granular of the two, so `4 'g' = 4000 'mg'` is true and the R4 invariant
  `rng-2` compares a low and a high in different units, and
  `toQuantity(unit)` and `convertsToQuantity(unit)` convert to the unit
  asked for. The new `ucum` module parses UCUM expressions (prefixes,
  exponents, annotations, the `10*` and `10^` forms, parentheses) against
  the UCUM 2.2 essence, which `scripts/vendor/ucum.sh` vendors and the crate
  embeds whole with its licence. Degree Celsius, Fahrenheit and Réaumur
  convert by their functions; other special units, arbitrary units and units
  of different dimensions answer empty. Six more cases of the HL7 FHIRPath
  suite pass.
- `ferrobridge-validator`, the foundation of a FHIR R4 profile validator
  (#437). It reads FHIR packages offline from `.tgz` files and unpacked
  directories, refuses a set that lacks a dependency a manifest names, and
  resolves StructureDefinitions by canonical into the generated R4 model. It
  checks a resource against the core definition of its type or a profile:
  unknown elements, empty objects, arrays and strings, cardinality per parent,
  choice types, `contentReference`, the lexical form, range and length of
  every primitive, `maxLength`, `fixed[x]`, `pattern[x]`, and extensions
  resolved by `url`, with an unknown modifier extension an error. The report
  carries typed issues with their FHIRPath location and converts into an R4
  `OperationOutcome`; every slicing, invariant, binding and profile the
  validator meets and does not yet evaluate is named in it as `not-supported`.
- The R4 profile validator evaluates slicing (#438): the discriminator types
  `value`, `exists`, `pattern`, `type` and `profile`, combined; discriminator
  paths in the simple FHIRPath subset, with `resolve()` through contained
  resources, `extension(url)`, `ofType()` and `as()`; `value` and `pattern`
  matched by a required binding over a value set the package set enumerates;
  slicing without a discriminator; the rules `closed`, `open` and
  `openAtEnd`, ordered slicing, the `@default` slice and re-slicing; extension
  slices by `url`, including the relative urls of a complex extension's
  children; and the cardinality of each slice and of the slicing entry. An
  item matched to a slice is held to the slice's constraints, and content is
  validated against the profiles its type names. A discriminator the
  validator cannot decide (a path outside the subset, a reference outside the
  resource, a value set it cannot enumerate) is named as `not-supported`, and
  a `#id` reference that resolves to nothing is a warning.
- `fhir-types` 0.1.109 carries FHIR STU3 (3.0.2) as the `stu3` module, behind
  a feature of that name in the default set, emitted from `hl7.fhir.r3.core`
  3.0.2 (#453). The generator reads the shapes STU3 states differently from
  R4: it strips a UTF-8 byte order mark on read, decodes the single and the
  list form of `profile` and `targetProfile` and merges type entries of one
  code into one, takes a primitive value's type from its `_code` JSON type and
  refuses a type entry with neither, reads `structuredefinition-regex` and
  both STU3 binding forms, and gives `Element.id` and `Extension.url` the
  plain-string shape they have in R4. STU3 has no `TerminologyCapabilities`,
  so its terminology root set is the other seven resources, and its
  operation contracts carry exactly what 3.0.2 declares, without the
  terminology ecosystem overlay. `fhirconnect` steps to 0.1.109 with the
  requirement.
- The STU3 examples package, `hl7.fhir.r3.examples` 3.0.2, runs as the
  conformance corpus `fhir-stu3` with its README badge "FHIR STU3" (#454):
  every one of its 8287 resources decodes through the `stu3` model,
  re-encodes, and goes through the XML codec and back. It is fetched at build
  time like the other examples packages, and the suite strips the byte order
  mark 19 of its files begin with.
- The R4 profile validator checks terminology bindings (#440) on `code`,
  `string`, `uri`, `Coding`, `CodeableConcept` and quantity units: a code
  outside the value set is an error under `required` and under the
  `elementdefinition-maxValueSet` extension, a warning under `extensible`
  and information under `preferred`; `example` is not checked. Membership is
  read from the package set: listed concepts, whole code systems with their
  nested concepts, excludes, imported value sets (all of them, as R4
  valueset.html §4.9.5 composes them), pinned code system versions, the
  `is-a`, `descendent-of`, `is-not-a` and `generalizes` filters over an `is-a`
  hierarchy, the `=`, `in`, `not-in` and `exists` property filters,
  `compose.inactive`, and a complete expansion. A coding whose display is
  none its code system gives the code is a warning. A binding the package set
  cannot decide is named with its reason and kept as a pending check that
  `Report::resolve_bindings` sends to a terminology server through
  `ferrobridge-term`, one call or one batch; a refusal or failure stays named
  with its status and is never a pass. The slicing value-set discriminator
  uses the same membership.
- `ferrobridge-term` validates a `Coding` and a `CodeableConcept`, and a code
  with its `systemVersion` and `display`, with an optional `valueSetVersion`
  (#440). `Client::validate_all` answers several validations in one call or
  one batch, and `Error::upstream_status` names the status of a refusal.
- `omop_cdm::quality` runs the nine conformance checks of the OHDSI Data
  Quality Dashboard v2.9.0 (`cdmTable`, `cdmField`, `isRequired`,
  `cdmDatatype`, `isPrimaryKey`, `isForeignKey`, `fkDomain`, `fkClass`,
  `isStandardValidConcept`) against a CDM v5.4 PostgreSQL database, with the
  Dashboard's violated-row count, denominator, threshold verdict, check id and
  result fields (#404). The checks follow the CDM v5.4.3 definitions where
  the Dashboard's field settings disagree with them, so
  `episode.episode_object_concept_id` is checked against both of its domains,
  and `note_nlp.offset` is checked too. A query that fails or returns no
  counts is an error result and never a pass, and the run summary counts a
  pass only from a passed check. The generator emits the Dashboard's check
  catalogue and its table and field settings as `omop_cdm::generated::dqd`,
  refusing any threshold that is not a whole percentage, and the column
  metadata gains `fk_class`.
- `scripts/vendor/dqd.sh` vendors the OHDSI Data Quality Dashboard v2.9.0
  CDM v5.4 check catalogue, thresholds, the SQL templates of its fifteen
  conformance and completeness checks, and the R sources that define their
  verdicts under `docs/specs/dqd/` (#403), as the oracle of the Rust port of
  those checks (#97). A test pins the ten places where the Dashboard's field
  thresholds disagree with the CDM v5.4.3 definitions (#411).
- `fhirconnect` and `openehr-mapping-core` are published on crates.io at
  0.1.108, joining the crate line `fhir-types` carries (#397). Both build on
  the `openehr-*` 0.0.84 crates, so a project on that release, such as the
  family's federation gateway, runs FHIRconnect mappings in process with one
  copy of the openEHR types.
- The bridge obtains its CDR token with the OAuth 2.0 client credentials
  grant (RFC 6749 §4.4) and renews it before it expires (#421).
  `[cdr.credentials.oauth]` takes a `token_endpoint`, or an `issuer` whose
  RFC 8414 metadata (or OpenID Connect discovery document) names it, a
  `client_id`, a `client_secret` or `client_secret_file`, `client_auth`
  (`client_secret_basic` or `client_secret_post`), and an optional `scope`,
  `audience` and RFC 8707 `resource`. The token is fetched on the first CDR
  call, shared by every call, and fetched again `refresh_margin_ms` (30
  seconds by default) before `expires_in` runs out; concurrent calls share
  one fetch. A CDR `401` drops the token and the call is sent once more
  under a new one, and a second `401` reaches the caller as before. A
  refused grant is an error carrying the token endpoint's status and its
  OAuth `error` and `error_description`, and a token that cannot be
  obtained takes the `cdr` readiness indicator down with that reason.
- The `ferrobridge-fhirpath` static check narrows the focus under a type
  guard (#571). A test `$this is T`, `$this.is(T)` or `is(T)`, its `not()`,
  and an `and` or `or` of such tests, narrows what the focus reaches: the
  right operand of `and` and `implies` sees the test true, the right operand
  of `or` sees it false, `iif()` checks its second argument with the
  criterion true and its third with it false, and `where()` answers the
  types its criterion keeps. A member or call in a branch no type reaches is
  not refused, and a member only a type the guard excludes defines is.
  `toString()` on an input none of whose types is a primitive or
  a `Quantity` is refused as `SemanticError::Input` (N1 §5.5.8, §11). The
  `fhirpath-r4` corpus checks a case against the types its `contextType`
  names.

### Changed

- A facade search total costs one AQL count query that reads no composition
  (#661). A search that binds no node and no `_id`, over a template that
  places the context's entry only among the composition's own `content`
  items, counts the entries with
  `SELECT COUNT(*) … CONTAINS COMPOSITION c CONTAINS <class> x[<archetype>]`,
  which equals the entries the search answers. `_total=estimate` always
  answers from that count, or from the row count of a search that binds a
  node. `_total=accurate`, `_count=0` and `_summary=count` read the rows only
  for a search that binds a node or an `_id`, or a template that nests the
  entry in a `SECTION`, where AQL `CONTAINS` also finds nested entries.
- `fhir-types` documents `UnknownResource`, in every FHIR version, as the
  carrier of any resource's JSON body, a root-set type such as
  `MedicationRequest` included, so a relay can write another server's resource
  beside typed entries in one Bundle (#569). The encoder writes the body with
  its values as given, decimals in their lexical form, and its members in
  sorted key order; a decode still yields the typed variant for every resource
  type the enabled features select. A test pins an R4 Bundle carrying both.
  `fhir-types` 0.1.115 and `fhirconnect` 0.1.119.
- The `openehr-*` crates move to 0.0.87, the line the federation gateway pins; `fhirconnect` 0.1.117 and `openehr-mapping-core` 0.1.111 build on it.
- `[etl] aql` and `[etl.visits] aql` must read every `COMPOSITION` below
  `VERSION v[LATEST_VERSION]`, and a configuration whose query reads one
  without that scope (no `VERSION`, a bare `VERSION v`, or `ALL_VERSIONS`)
  now refuses to load with an `etl.aql` or `etl.visits.aql` error (#494).
  AQL 1.1.0 leaves the scope of a query without `LATEST_VERSION` open, and a
  deleted composition's newest version holds no data (openEHR RM Common
  1.1.0 §6.2.5), so the scope keeps deleted and superseded versions out of
  the CDM. Add `CONTAINS VERSION v[LATEST_VERSION]` above `COMPOSITION c` in
  an existing query.
- The bridge builds on the `openehr-*` 0.0.86 crates, the release the
  federation gateway pins, so a project on 0.0.86 that takes `fhirconnect`
  0.1.111 or `openehr-mapping-core` 0.1.109 carries one copy of the openEHR
  types.
- The CI `test` lane and the SonarQube Cloud lane restore and fetch the
  profile packages before the tests, and the profile validator's
  package-gated tests fail under CI when the packages are absent, where they
  returned early and passed (#503).
- `fhirconnect` 0.1.110 locates every loss a run declares (#498). A
  `fhirconnect::engine::outcome::Warning` is now a `Loss` (the former
  variants: `Skipped`, `Defaulted`, `LastOfMany`, `OneWayFallback`,
  `DeferredReference`) with a `Location`, read through `Warning::loss()` and
  `Warning::location()`. `Location::fhir()` is the FHIRPath of the FHIR
  element the loss concerns (the input going into openEHR, the output coming
  out to FHIR), with an index on each repeating element and no function, so it
  fits `OperationOutcome.issue.expression`; `Location::openehr()` is the
  archetype path of the openEHR node. Neither carries a value from the input.
  `operations::run::to_fhir_with_warnings` and `to_openehr_with_warnings`
  return a `Transformed` that holds the answer and the typed warnings in the
  order the engine raised them, so a consumer that logs each transformation no
  longer parses issue text; `to_fhir` and `to_openehr` keep their signatures.
  Each issue of a run's `OperationOutcome` sets `expression` to the FHIRPath
  and carries the openEHR path as a `details.coding` in
  `https://ferrobridge.eu/fhir/CodeSystem/openehr-path`
  (`operations::issues::OPENEHR_PATH_SYSTEM`); `details.text` is unchanged.
  `fhirconnect::tree::locate::locate` names one element of a document as such
  a FHIRPath. A consumer that matched `Warning::Skipped { .. }` matches
  `Loss::Skipped { .. }` on `warning.loss()`.

- SonarQube Cloud analyses FerroBRIDGE under the FerroHEALTH organisation:
  organization `ferrohealth`, project key `FerroHEALTH_FerroBRIDGE`, in
  `sonar-project.properties`, the MCP server configuration and the README
  badges.

- The `openehr-*` crates move from 0.0.72 to 0.0.84 as one pin group (#397).
  The generated ITS-REST client now reads a `2xx` body that depends on
  `Prefer` as the resource or its `Identifier` itself, so a CONTRIBUTION
  `201` body that is neither is refused by the client and the bridge still
  answers with the committed contribution's uid. Four new client refusals (a
  passed deadline, a failed DPoP proof, a credential provider that produced
  nothing, and credentials that cannot form an `Authorization` value) each
  name their own class in a diagnostic.
- A commercial licence, and any other business or licensing question, goes to
  Cadasto B.V., the Licensor, at info@cadasto.com or
  <https://www.cadasto.com/contact/> (#395). Every BUSL `LICENSE` copy names
  that contact in place of the maintainer, and the README, the book's licensing
  page, `MAINTAINERS.md`, `GOVERNANCE.md` and `SUPPORT.md` say the same. The
  maintainer handles the technical side. The licence terms are unchanged.
- The Licensor and copyright holder of the project's own work is Cadasto B.V.,
  replacing Vernum Projecten B.V. (#392). Every `Licensor:`, copyright and
  `SPDX-FileCopyrightText` line names the new company, as do the governance
  text and the site footer. The licence terms are unchanged, and maintainer
  credit stays a person. `fhir-types` steps to 0.1.108 for its new headers.
- The tracker records the kind, the urgency and the size of an issue in
  GitHub's native issue type (Bug, Feature, Task) and the organisation's
  Priority and Effort fields (#416). The `bug`, `enhancement` and `P0` to
  `P3` labels are retired, the bug and feature forms set the issue type, the
  release notes drop their two label-keyed categories, and
  `scripts/gh/fields.sh` and `scripts/gh/migrate-fields.sh` carry the model
  and the migration. `labels.sh` gains the `no-crate-bump` label the
  crate-version guard already reads.

### Fixed

- `fhir-types` 0.1.116 holds an element id to the `string` form in R4B and
  R5 (#378). The published definitions type `Element.id` as `string` in every
  version, while the 4.3.0 and 5.0.0 core packages state `id` on the copies
  `ElementDefinition.id`, `Extension.id` and the other datatypes inherit, so
  an element id such as `Patient.extension:birthPlace` or one longer than 64
  characters was refused. A resource id keeps the form its package states.
  The R4B and R5 examples corpora pass 544 and 191 more instances.
- A create with no `meta.versionId` of a source the facade already holds as
  one entry of a multi-entry composition is recognised as a replay when its
  mapping is that entry as it stands, and commits nothing (#667). The replay
  check compares what a revision would commit, that entry spliced into the
  standing composition, with the composition the CDR holds, and the replay
  answers that entry.
- The facade `CapabilityStatement` declares `conditionalUpdate: false`
  (#666). R4 `CapabilityStatement.rest.resource.conditionalUpdate` names the
  `PUT [type]?[search parameters]` interaction (http.html#cond-update), which
  the facade does not serve; `If-Match` on an update is the version-aware
  update, which the facade still honours.
- A facade update whose body names no `id`, or an `id` other than the one
  its URL names, answers `400` with an `invalid` `OperationOutcome` at
  `<type>.id` and commits nothing, as R4 http.html#update requires (#665).
  The facade used to accept it and record the body `id` as a consumed source
  of the resource the URL named.
- A CDR credential the token endpoint will not issue answers the FHIR caller
  `502` (#518). When the OAuth 2.0 client credentials fetch fails, because the
  token endpoint is unreachable or refuses the bridge's own credentials, the
  facade answers `502 Bad Gateway` with the token endpoint's status and OAuth
  error in the `OperationOutcome` diagnostics, never the client secret. It
  used to answer `500`.
- A request under `/fhir` over the body ceiling or past the request timeout
  answers an `OperationOutcome` (#548). The ceiling answers `413` with the
  `too-long` issue and the timeout answers `504 Gateway Timeout` with the
  `timeout` issue, both as `application/fhir+json` with the limit named in
  the diagnostics. A timed-out FHIR request used to answer a plain `408`,
  which tells a client it may resend a write the CDR may already hold. Every
  other route keeps its plain `408` and `413`.
- The KDS diagnosis project context keeps a diagnosis code system outside
  ICD-10-GM when it reads a Condition back (#379). The `coding` method of the
  `icd10ProblemDiagnose` append was gated by a `fhirCondition` only, which
  FHIRconnect applies to FHIR input alone, so out of openEHR it wrote the
  ICD-10-GM system over a SNOMED CT or any other coding. It now carries an
  `openehrCondition` on the stored terminology as well.
- A KDS diagnosis read no longer carries an
  `icd-10-gm-diagnosesicherheit` extension with a url and no value, which
  FHIR R4 ext-1 forbids (#629). The extension method of the same append had
  the same one-sided gate, so its url manual ran for every read; it now runs
  only when the composition holds a diagnostic certainty.
- A facade search that matches a composition's second entry answers that
  entry (#530). Each entry of the archetype a context maps is a resource with
  an id of its own, derived from the composition and the entry's place among
  the entries of its archetype; the first entry keeps the id it had alone. A
  search reads which entry a row matched from the node it selects, so a
  composition with two matching diagnoses answers two `Condition`s, each
  carrying its own code, and `Bundle.total` and the paging count entries. A
  read, a vread and an `_id` search of an entry's id answer that entry.
- A `CodeableConcept` with codings and no `text` fills a `DV_TEXT` (#626).
  The facade used to refuse such a resource with a `422`, because
  `DV_TEXT.value` had no source. It now takes the first coding's `display`,
  then its `code`, the fallback FHIRconnect writes for `DV_CODED_TEXT`, and
  records the one-way row in the outcome. Reading the resource back adds
  `code.text` holding that rubric and leaves the codings as they were.
- A `recorder` that carries only a reference no longer leaves
  `COMPOSITION.composer` empty (#627). The FHIRconnect engine used to count
  the empty party as a written composer, so the default composer was
  skipped and the CDR refused the composition with "missing field
  `composer`". A party holding no name, identifier or external reference now
  leaves the composer to its default, and a composer with an external
  reference travels as `ctx/composer_id`, `ctx/id_namespace` and
  `ctx/id_scheme` (Simplified Formats, §Composer).
- A facade update of one entry's resource keeps the composition's other
  entries (#657). A `PUT` of an entry's id, and a create that revises a known
  source, commit the composition version they follow with that entry replaced
  and every other item as it stood; before, the composition was rebuilt from
  the one resource and lost its other entries. `If-Match` names the
  composition version every entry shares, and an `If-Match` naming a version
  the CDR does not hold is `412`.
- A CDR credential the token endpoint will not issue answers the FHIR caller
  `502` (#518). When the OAuth 2.0 client credentials fetch fails, because the
  token endpoint is unreachable or refuses the bridge's own credentials, the
  facade answers `502 Bad Gateway` with the token endpoint's status and OAuth
  error in the `OperationOutcome` diagnostics, never the client secret. It
  used to answer `500`.
- A request under `/fhir` over the body ceiling or past the request timeout
  answers an `OperationOutcome` (#548). The ceiling answers `413` with the
  `too-long` issue and the timeout answers `504 Gateway Timeout` with the
  `timeout` issue, both as `application/fhir+json` with the limit named in
  the diagnostics. A timed-out FHIR request used to answer a plain `408`,
  which tells a client it may resend a write the CDR may already hold. Every
  other route keeps its plain `408` and `413`.
- A handler panic under `/fhir` answers an `OperationOutcome` (#655): `500`
  as `application/fhir+json` with the `exception` issue and the request id in
  the diagnostics, never the panic message. It used to answer the plain JSON
  body every other route keeps.
- A CDR token refusal the bridge cannot renew answers the FHIR caller with the
  token endpoint's refusal (#654). When the CDR answers `401` and the one
  renewal of the OAuth token fails, the facade answers the credentials `502`
  with the token endpoint's status and OAuth error (RFC 6749 §5.2) in the
  diagnostics, never the client secret. It used to answer "the openEHR
  service could not be reached".
- A facade search that binds no node, such as `Condition?patient=…`, answers
  every entry of the context's archetype in each matching composition, each
  with its own id, where it answered only the first (#658). `Bundle.total`
  counts those entries for every search, so `_count=0`, `_summary=count` and
  `_total=accurate` read the rows instead of running an AQL `COUNT`.
- Removing a person's newest `PERSON` writer hands the row to the writer
  that remains (#561). When several compositions of one EHR write the
  person's `PERSON` row and the newest of them is deleted in the CDR, or a
  new version of it no longer writes the row, the row now takes the columns
  of the newest writer that remains instead of keeping the removed writer's
  demographics. The bridge schema gains a `person_row` table holding each
  writer's columns; run `ferrobridge cdm init` once after upgrading to
  create it. A writer committed before the upgrade has no columns recorded,
  so a person left with only such writers keeps the row it has until one of
  them commits again.
- A visit query that names `$since` refuses the start (#542). The ETL never
  binds `--since` to the `[etl.visits]` query, so such a query passed the
  load check and the CDR refused it at run time for the unbound parameter;
  `etl.visits.aql` is now refused when the configuration loads, with the
  reason.
- A `TERM_MAPPING` whose `match` is `>`, `<` or `?` no longer fails the
  whole openEHR to FHIR run (#588). FHIRconnect calls the other operators
  "not mappable to FHIR", so the mapping still writes no `Coding`, and the
  run now declares it as a located `Loss::Skipped` whose new
  `SkipReason::TermMappingMatch` carries the match code, the target
  terminology and the code as fields; the value's text and every `=` mapping
  convert. Going back into openEHR, such a mapping the target already holds
  keeps its place. A consumer that matches `SkipReason` exhaustively needs an
  arm for the new variant (`fhirconnect` 0.1.120).
- The container harness starts the reference CDR with
  `FERROEHR__USAGE_REPORT__ENABLED=false` (#582). A container does not
  inherit the CI runner's environment, so FerroEHR's own CI detection never
  fired, and each "e2e (containers)" run reported itself to FerroPULSE as an
  installation.
- An invariant on a choice element reads every type the choice admits
  (#563). The FHIRPath evaluator checks an expression whose context is a
  choice element against all of its types, and on an occurrence of a choice
  a member only another of its types defines is empty, as
  `Observation.value.unit` is on a string value (FHIRPath N1 §3.2). R4
  `ras-1` now holds on a decimal `RiskAssessment.prediction.probability`
  where the R4 profile validator listed it as unevaluable, and the
  core-constraint sweep checks the 191 invariants on choice elements it
  skipped. A member no type of the choice defines is still refused.
- The R4 profile validator reports an extension whose `url` the package set
  cannot resolve to a definition (a `#` fragment, or two definitions under
  one canonical) as an unknown extension at that extension, a warning or an
  error under `modifierExtension`, and goes on, where it ended the whole
  validation with a resolution error (#550).
- `fhir_types::xml::from_xml` resolves the namespace of every element and
  attribute, so the namespace decides and the prefix never does: "FHIR
  elements are always in the namespace http://hl7.org/fhir" (R4 xml.html
  §2.6.1, the same rule in STU3 and R5). A root or nested resource outside
  it is refused as `WrongRoot`, any other element as `UnknownElement`, and a
  prefixed attribute in another namespace or under an unbound prefix as
  `UnknownProperty`; `<f:Patient xmlns:f="http://hl7.org/fhir">` is read. It
  took the local name and ignored the prefix, so
  `<x:Parameters xmlns:x="http://example.org/other">` read as a FHIR
  `Parameters` (#555).
- `fhir-types` 0.1.113 holds the narrative `div` to the XHTML namespace
  (R4 xml.html §2.6.1: "the only other namespace that occurs in FHIR
  resources is the XHTML namespace"; R5 §2.1.6.3.3: "a root `<div>` element
  in the xhtml namespace") and refuses it as `UnknownElement` at
  `Resource.text.div` otherwise. A declaration of the XML Schema instance
  namespace on the `div` or on any element inside it is refused as in the
  rest of the resource (R4 xml.html §2.6.1.1). The reader copied the
  narrative's attributes raw with no check. The content is otherwise carried
  verbatim (#556).
- `fhir-types` 0.1.114 writes every attribute of the narrative `div` it reads
  from XML in double quotes with a `"` the value holds escaped as `&quot;`
  (XML 1.0 §2.3 `AttValue`, §4.6), so `title='a "b"'` yields a well-formed
  `div` string that reads back equal. The reader wrapped the raw value in
  double quotes whatever quote the source used (#575).
- `fhir-types` 0.1.114 reads a narrative `div` whose XHTML prefix is
  declared on an ancestor (`xmlns:h` on the root, `<h:div>`) to a
  self-contained string in the default-namespace form R4 json.html §2.6.2.4
  shows, `<div xmlns="http://www.w3.org/1999/xhtml">`, with the prefix
  removed from the `div` and every element inside it, so the string is the
  `innerHTML` R4 narrative.html §2.4.0 describes. An element inside the
  narrative outside the XHTML namespace is refused as `UnknownElement`, and a
  prefixed attribute outside the `xml` namespace as `UnknownProperty` (R4
  xml.html §2.6.1). The reader copied `<h:div>` verbatim, leaving a prefix
  nothing in the string bound (#576).
- `fhir_types::xml::from_xml` refuses a resource that declares the XML Schema
  instance namespace on any of its elements, naming the declaring attribute
  (`Resource.xmlns:xsi`), because exchanged content "SHALL NOT specify the
  schema or even contain the schema instance namespace in the resource
  itself" (R4 xml.html §2.6.1.1, the same rule in STU3 and R5). It ignored
  the declaration and refused only the `xsi:schemaLocation` attribute, as an
  unknown property. The writer declares the FHIR namespace alone. The five
  FHIRPath suite cases on `parameters-example-types.xml`, which declares
  both, fail with that rule as their reason (#457).
- `fhir-codegen terminology` fails with the file's path when a package file
  cannot be read or is not JSON, where it skipped the file and bundled
  without it. The manifest and the index a package carries are told apart by
  having no `resourceType`. The generator's corpus tests fail the same way on
  a file that does not parse, and skip only a refusal they list with its
  citation (#487).
- The OMOCL engine writes a `PERSON` row from the corpus's `person_data`
  mapping (#560). CDM v5.4 requires `person.race_concept_id`, and OMOCL has
  no key that writes it, so every `Person` record was refused and no person
  got a row. The engine now writes concept `0` in a required standard concept
  column that no OMOCL key writes. The CDM conventions use `0` "if there is
  no information available for that field", and the column's own definition
  says "If a clear race or ethnic background cannot be established, use
  Concept_Id 0". `person.race_concept_id` is the only such column across the
  ten tables OMOCL writes. The run report counts each one as a concept `0`
  assignment. A mapping that leaves out a key it could have written, such as
  `ethnicity_concept_id`, is still refused.
- `openehr-mapping-core` 0.1.110 compares a name predicate the `aqlPath` of a
  Web Template node carries on an ancestor segment, so a mapping path below
  one of two sibling clusters that share a node id (the `Straßenanschrift` and
  `Postfach` addresses of `KDS_Person`) names the node below that cluster
  alone (#468).
- Every `person_id` an `etl run` writes names a `PERSON` row, where the
  rows of a person no mapping wrote a `PERSON` row for named a `person_id`
  that `PERSON` did not hold, against the CDM v5.4 foreign key (#541). A
  `PERSON` row an OMOCL mapping writes is the person's source; otherwise
  `[cdm] person_policy = "create_on_first_sight"` writes a placeholder row
  (every concept 0, `year_of_birth` 0, the `ehr_id` as
  `person_source_value`) that such a mapping later replaces, and `existing`
  refuses the row, also when the person map knows the EHR but its `PERSON`
  row is gone. The run report counts the `PERSON` rows and the placeholders
  (`persons`).
- A second composition of an EHR writing the `PERSON` row another
  composition of the EHR already writes commits, where the bridge's side
  table refused it and the commit failed (#540). Each writer is recorded,
  the one committed last rewrites the columns, and the row stays while any
  writer or any row of the person remains; every other table keeps its
  one-row-per-id guarantee. Run `ferrobridge cdm init` once after upgrading
  to bring an existing bridge schema to this shape.
- FHIRPath quantity products and quotients carry the UCUM unit with
  identical units merged, so `12 'cm' * 3 'cm'` answers `36 'cm2'` and
  `12 'cm2' / 3 'cm'` answers `4 'cm'` as FHIRPath N1 §6.6.1 and §6.6.2
  show, where the unit was the two expressions joined (`'cm.cm'`). Units
  that cancel give `'1'`; a prefix stays part of its unit, and an annotated
  unit is still joined whole (#499).
- The facade's loss log records each declared loss as a value-free kind
  (`skipped-unresolved-reference`, `deferred-reference`, `defaulted` and the
  rest) with its FHIRPath and its openEHR path, where it logged the loss's
  display text, which could carry a reference literal such as `Patient/123`.
  The `$validate` dry run renders each loss as the operations lane does, with
  its FHIRPath in `issue.expression` and its openEHR path as a
  `details.coding`, severity `warning` and code `incomplete`, or
  `information` and `informational` for a defaulted composition field (#509).
- `etl run` removes the CDM rows of a composition deleted in the CDR after an
  earlier run loaded it, where they stayed in the CDM (#527). After the
  compositions, each composition an earlier run committed and this run's
  `LATEST_VERSION` query did not answer is read from the CDR over ITS-REST
  1.1.0 `composition_get`; a `204`, the answer for a deleted composition,
  removes its rows, links and watermark in one transaction, and the derived
  tables are rebuilt after it. A `200` or a `404` keeps the rows, and a call
  that reaches no documented answer ends the run with a typed error.
  `[etl] deletions = "report"` lists a confirmed deletion and keeps its rows;
  the default is `remove`. The run report counts the checks and lists the
  removed, kept and unknown compositions with the rows removed per table.
- Updating or removing the composition that wrote a `PERSON` row keeps the
  row while any row of the person remains, where the update or removal
  deleted it and left clinical rows naming a missing person (#536). The
  `PERSON` row goes only when no composition writes it and no row of the
  person is left, and the newest version that writes it rewrites its columns.
- `etl run` removes a visit the visit query no longer answers, such as one
  whose every composition was deleted, where its `VISIT_OCCURRENCE` row stayed
  and the observation period kept spanning it (#537). A visit some CDM row
  still names is kept and counted, and a run whose visit query refused a row
  removes none.
- `fhir-types` 0.1.110 writes a repeating primitive whose every position
  carries only an `id` or an `extension` as the `_name` array alone, in every
  version, where it wrote a value array of nulls beside it (`"event": [null]`);
  FHIR JSON renders only the `_` property for a primitive with no value
  (<https://hl7.org/fhir/R4/json.html#primitive>). `primitive_arrays` returns
  the value array as an `Option`. The examples that carry the shape now
  round-trip: eight in STU3 and nine in each of R4, R4B, R5 and R6, among them
  the ActivityDefinitions with a `timingTiming` that holds only `_event`
  (#486).
- The R4 profile validator resolves a canonical that two versions of one
  package carry at one resource version to the higher package version, where
  it refused it as ambiguous; two different packages carrying one canonical
  at one version with different content stay ambiguous (#502).
- The R4 profile validator refuses a resource of a type its element's types
  do not name, where an element typed `Resource` or `DomainResource` still
  takes any resource (#488).
- The R4 profile validator resolves a version-less canonical a definition
  names within the dependency closure of the package that carries the
  definition, so a profile built against one version of a package no longer
  gets another loaded beside it, and falls back to the whole set only when
  that closure does not carry the canonical (#489).
- Readiness no longer reports a CDR that refuses the configured credentials
  as up. The CDR check lists the ADL 1.4 templates through the ITS-REST
  Definition API with the configured credentials, filtered so the answer is
  empty, instead of a `GET` on the REST root, and a `401` or `403` from the
  CDR or the terminology server marks that indicator down with the reason in
  its detail (#423).
- The mapping directory walk of the facade, the FHIRconnect operations and
  `etl run` reads a Kubernetes ConfigMap volume once. It skips every entry
  whose name starts with `..` and follows a symlink only when it names a
  file, so the `..data` link and the `..<timestamp>` directory behind it no
  longer make each mapping load three times and refuse the start with
  `duplicate-mapping-name` (#420).
- A `FERROBRIDGE__…` environment value takes the type of the key it sets: a
  string key takes the text verbatim, so
  `FERROBRIDGE__CDR__CREDENTIALS__USER=12345` is the user name `12345`
  instead of a number the boot refuses, and `true` or `1.5` stay text too. A
  number, boolean or array key still reads the text as TOML syntax. Quotes
  are kept as part of a string value, so write a value without the quotes
  that used to keep it text (`12345`, not `"12345"`). `[cdr.credentials]`
  and `[terminology.credentials]` gain `user_file` beside `password_file`
  (#424).
- The generated CDM metadata carries the vocabulary domains of a concept
  column as a list (`ColumnMeta::fk_domain`), so
  `episode.episode_object_concept_id`, which the CDM v5.4.3 definitions give
  the two domains `Procedure, Regimen`, accepts a concept of either. The
  `omocl` domain checks test membership instead of comparing the whole cell
  as one domain name, and the quality checks read the list instead of
  splitting the cell (#414).

### Security

- The TLS stack moves to `rustls` 0.23.46, which fixes RUSTSEC-2026-0346,
  RUSTSEC-2026-0347, RUSTSEC-2026-0348 and RUSTSEC-2026-0349 in the CDR,
  terminology and CDM database connections (#447).

## [0.0.5] - 2026-10-01

### Changed

- **The repository moved to the FerroHEALTH organization**
  (<https://github.com/FerroHEALTH/FerroBRIDGE>, #385); the old
  `rubentalstra/FerroBRIDGE` URLs redirect. The image now publishes to
  `ghcr.io/ferrohealth/ferrobridge`, and the quickstart, the book and the
  landing page name that reference. Everything published up to v0.0.4 stays
  available under `ghcr.io/rubentalstra/ferrobridge`, and its signatures name
  `rubentalstra/FerroBRIDGE` as the repository that built it (`SECURITY.md`).
  The roadmap board is now <https://github.com/orgs/FerroHEALTH/projects/3>.
  `fhir-types` steps to 0.1.107 for its new `repository` field and README
  links.

## [0.0.4] - 2026-09-26

### Added

- FHIR conformance per version (#373). HL7's examples package for R4, R4B,
  R5 and the R6 ballot, at the versions of the pinned core packages, is
  fetched at build time by `scripts/vendor/fhir-packages.sh --build-time`
  into `tools/ferrobridge-testkit/vendor/` (about 600 MB unpacked, so only
  each `PROVENANCE.md` is committed; the pins carry a file count and tree
  digest, `versions.sh` reads them back and `pin-freshness.sh` reads each
  version against the registry). Four corpora, `fhir-r4` to `fhir-r6`, send
  every example through the `fhir-types` JSON codec and back and then through
  the XML codec and back; a fifth, `fhir-r4-facade`, creates and reads every
  R4 example of a type the suite and KDS contexts map through the facade over
  a `wiremock` CDR, with the other examples counted by type, and behind
  `FERROBRIDGE_E2E` a sample of its passing cases runs against the reference
  CDR. The README's FHIR row carries the five badges beside the round-trip
  laws, and the CI `test`, `conformance` and coverage jobs restore the
  packages from a cache keyed on their pins.
- Conformance badges per standard, per HL7 v2 message family and per HL7 v2
  version (#366). The HL7 v2 corpus test records each case's family (MSH-9.1)
  and MSH-12 version in its result, and `scripts/checks/conformance.sh
  --update` writes one badge per family with a case in either corpus
  (`conformance/badges/hl7v2-family-<family>.json`) and one per version seen
  (`hl7v2-version-<version>.json`), each the pass fraction across both HL7 v2
  corpora. The script generates the README badge block: the build badges, then
  one conformance row per standard, each badge linking to its pass list;
  `--check` fails when a badge or the block is stale.
- The file-length guard (#351). `scripts/checks/file-length.sh` fails the CI
  guard tier when a hand-written Rust file exceeds 1000 lines or a listed
  breach in `scripts/checks/file-length-allow.txt` grows; the rule (1000
  hard, split into a module folder at 750, generated files excluded) is in
  `.claude/rules/rust-style.md`, and the forty files that breach it today are
  listed with the sub-issue that splits each.
- The FHIR facade answers the R4 vread, `GET /fhir/{type}/{id}/_history/{vid}`
  (#305), so the `Location` every create, update and transaction entry
  answers now resolves. The facade reads the composition version whose
  version tree id is `{vid}` and answers it with its `ETag`; a version the CDR
  does not hold is `404`, one it reports deleted is `410`, and the
  `CapabilityStatement` lists `vread` on every supported type.
- FerroBRIDGE's supplements to the HL7 v2-to-FHIR guide (#256):
  ConceptMaps in the guide's own shape, shipped inside `ferrobridge-hl7v2`
  under `supplements/` and loaded over the guide's package by
  `Corpus::with_shipped_supplements`, which the face calls before the
  `[hl7v2] supplements` directories; a supplement with the id or url of a
  loaded map replaces it, any other is added, and the run counts each one it
  uses as `supplemented` (`Outcome::Supplemented`, `corpus::Origin`). The
  shipped set runs CWE.1, CE.1 and CF.1 into `Coding.code` without the
  guide's narrative gate, names the CF components and the `Quantity`
  elements OBX-6 fills, keeps HD.2 out of `MessageHeader.source.software`,
  gives the destination one name, lets MSH-24 give the source endpoint beside
  an MSH-3 application name, writes ORC-2, SCH-26, SCH-27 and PID-2 to PID-4
  as `Reference.identifier` where the guide names a resource no map fills,
  fixes the `ADT_A01.PD1` row of the ADT_A05 and ADT_A09 message maps, and
  adds message maps for ADT_A03, BAR_P01, ORL_O22 and OUL_R22. The vendored
  HL7 corpora move from 142 to 153 of 511 and the NIST and AIRA smoke sets
  from 189 to 199 of 379. The HL7 v2 face page lists every supplement with
  its reason.
- The HL7 v2 face in the server (#255). `[hl7v2] enabled = true` starts an
  MLLP listener beside the HTTP server, under the same `SIGTERM` drain, with an
  `hl7v2` line in the boot banner and an `hl7v2-listener` readiness indicator.
  Each message runs through `ferrobridge_hl7v2::inbound` and the v2-to-FHIR
  ConceptMaps into an R4 message Bundle, whose entries go through the facade's
  ingest service as one transaction: the program is selected by `meta.profile`
  as the facade selects it, a configured profile per resource type is claimed
  where the guide wrote none, an entry naming no subject references the
  message's one `Patient`, and every composition's `FEEDER_AUDIT` names the
  message by MSH-10 and message type. The acknowledgment follows the commit:
  `AA` when the CDR holds the compositions or held them from an earlier
  delivery, `AE` with one `ERR` per refused entry for a refusal of the
  content, `AR` when the message cannot be read or the CDR or the terminology
  server failed (HL7 v2.5.1 chapter 2 §2.9.2.2). The section carries the
  listen address, the default MSH-18 character set, the ConceptMap directory
  and its supplements, the unmapped-entry rule, an EHR policy of its own, the
  idle and frame timeouts, the frame ceiling and whether an `AE` or `AR` logs
  the counted outcomes. No message byte reaches a log line; each connection
  and each message has its own span naming the peer, MSH-10 and the message
  type. The Operate book gains the HL7 v2 face page. Until a FHIRconnect
  context maps the guide's resources (#258), a message is answered `AE` for
  lack of a program. `[hl7v2] senders` lists the MSH-4 sending facilities
  accepted, by namespace id (HD.1) or by universal id and type (HD.2, HD.3);
  a message from any other is `AR` with an `ERR` at MSH^1^4 and is never
  mapped, counted as `refused` on the connection's span. `/health/info` gains
  `lanes`, the `hl7v2` lane with its listen address and whether its listener
  is up, and the facade's `CapabilityStatement` names the HL7 v2 face in
  `implementation.description` when it is configured.
- `ferrobridge_hl7v2::mllp::serve_with` takes an idle and a frame timeout: a
  connection idle past the first is closed, and a frame that does not complete
  within the second is answered `AR` as `Malformed::Stalled`.
  `mllp::Handler::handle` takes the connection's `mllp::Connection`, on which
  a handler counts the frames it refused by its own policy; the
  `mllp_connection` span records `messages` and `refused`.
- The ingest service reads a subject reference to another entry of the Bundle
  through that entry, taking the person from its first `identifier`, and a
  Bundle none of whose entries maps is refused naming every skipped entry and
  why. A Bundle whose EHR lookup the CDR failed or refused answers with the
  status the status table gives that answer, as a single create does, instead
  of `422`.

- `hl7v2-types` carries the message structures HL7 withdrew before v2.9.1
  (#303), so `ferrobridge-hl7v2` parses the `ORM^O01` orders legacy senders
  still send. `scripts/vendor/v2-legacy.sh` fetches the NIST IGAMT export of
  HL7's v2 database (versions 2.1 to 2.8.2) at build time, never committed,
  pinned in `docs/VERSIONS.md` by commit, file count and tree digest. The
  generator emits every structure whose code no v2.9.1 structure carries
  under `legacy::<version>`: 218 trees of 57 codes over 11 versions, each
  with its `version` and `withdrawn_as_of` (`ORM_O01`: 2.7), each code
  checked against table 0354 of `hl7.terminology`. The segments those trees
  name come from the same version's tables (495 per-version segments emitted;
  98 references linked to the v2.9.1 segment they agree with), and
  `message::LEGACY` with `message::find_legacy` indexes them by code, event
  and version. `parse::structure_for` falls back to it by MSH-12, taking the
  nearest earlier version the export carries, refuses a version before the
  first tree with `StructureError::NoLegacyVersion`, and a parse against a
  legacy tree is the counted outcome `withdrawn-structure`. A structure's and
  a segment's `url` is now `Option`, a field's data type can be
  `DataTypeRef::Legacy`, and `Optionality` gains `Na`.
- The v2-to-FHIR interpreter reads the condition and assignment forms the
  guide's own rows write (#326). A condition compares a component spelled
  `HD-3` (a name before `-` that is a data type and no segment) as well as
  `HD.3`, so the `hd-endpoint` maps' `IF HD-3 = "ISO"` and `NOT IN` rows
  run. An `assignment` of quoted literals and operands joined by `+`
  (`"urn:oid:"+HD.2`, `MSG.1+"^"+MSG.2+"^"+MSG.3`) is written as the joined
  text. A valued MSH-24 or MSH-25 of type ISO, UUID, DNS or URI now gives the
  guide's `urn:` endpoint. A check that names no operand (`IF NOT VALUED`)
  is counted as `defective-condition`, two parts with no `+` between them
  (`RP.3"/"RP.4`) as `defective-assignment`, and an operand the scope cannot
  read as `unevaluable-assignment`. An `IN` or `NOT IN` with no operand reads
  the row's own source, as `mapping_guidelines.md` §Conditions lists them,
  and so do `VALUED` and `NOT VALUED` (the bridge's own reading), so the
  `hd-endpoint` HD.3 rows write the guide's data-absent-reason endpoint.
  Across the 263 ConceptMaps, 415 conditions parse and 44 are refused (2 for
  a missing operand). Two qualifying data type maps that write one child with
  the same value agree, and only differing values count as
  `datatype-conflict`. The typed `urn:` endpoints come from the guide's rows
  alone: `convert::endpoint` builds only the derived
  `urn:ferrobridge:hl7v2-hd:` form, as a fallback a row of the guide at the
  same element replaces, so an HD in MSH-5 or a facility field (no guide row
  writes a url from it) now gets the derived form.
  `crates/ferrobridge-hl7v2/scripts/guide-forms.sh` lists every form with its
  count. The HL7 v2 corpus passes 134 of 511 messages, up from 111: the 23
  that value MSH-24. The smoke corpora stay at 189 of 379.
- `hl7v2-types` carries the data type and message definitions (#289).
  `data_type` holds the 83 data types of the HL7 v2 definitions (12
  primitive, 71 complex with 448 components), each component with its
  position, name, data type, cardinality, optionality, lengths and table, and
  a segment field now points at its data type's static (`Varies`, which has
  no definition, stays a code). `message` holds the 696 message definitions,
  indexed by message code and trigger event, each with the structure variant
  it names, so `ADT^A04` selects `ADT_A01-B`. Every tree and table type
  derives `PartialEq` and `Eq`. `ferrobridge-hl7v2`'s `parse::structure_for`
  selects the variant of a structure from that index, so `ORU^R01^ORU_R01`
  parses as `ORU_R01-A` with no caller-side table. The generator tolerates
  four more defects of the definitions in the files that carry them: the
  editorial group name in `MDM_T02-A` to `-E`, `CSU_C09` and `SRM_S01`, the
  misspelled `defintion` member of the complex data types, the
  `Message.structure` profile URLs, and the 34 message definitions that name
  no structure; a conformance length without `length` is tolerated in `CP`,
  `ERL`, `MO` and `MOP` beside `MSH`.
- HL7 v2 message corpora for the v2 face, and their corpus test (#292).
  `scripts/vendor/hl7v2-samples.sh` vendors three sets verbatim under
  `crates/ferrobridge-hl7v2/vendor/`, each with its `PROVENANCE.md` and
  upstream `LICENSE`: the Microsoft FHIR-Converter samples with their expected
  R4 Bundles (MIT, 139 messages), the CDC ReportStream data tests (CC0-1.0, 364
  `.hl7` files), and the HL7 v2-to-FHIR benchmark page, from which the script
  extracts the seven benchmark messages into derived files (Apache-2.0). With
  `--build-time` it fetches the NIST LRI, LOI and syndromic surveillance test
  bundles and the AIRA MQE examples into ignored directories, as
  `scripts/vendor/v2ig.sh` does, since neither repository carries a licence.
  The crate's `include` keeps every vendored file out of the package. The
  corpus test runs every message from an MLLP frame through decoding, parsing,
  the v2-to-FHIR interpreter (with the table maps answered from the guide's own
  maps) to an R4 Bundle, records every counted outcome, and counts each
  difference from an expected Bundle as a corpus gap, a supplement (#256), a
  candidate defect or a value beyond the oracle. Two pass lists and badges
  join the conformance gate: `hl7v2` (115 of 511 after #302) and `hl7v2-smoke` (189 of
  379, the fetched sets). The testkit's `Case` carries per-case outcome counts
  into the result the gate reads, `pin-freshness.sh` reads the seven new
  commit pins against the head of their branches, and the `test` and
  `conformance` jobs restore the build-time sets from a cache keyed on their
  pins.
- The ITS-REST client reads a contribution back, and a transaction survives a
  retry after its binding failed (#270). `ferrobridge-openehr` gains
  `Client::contribution` for `GET /ehr/{ehr_id}/contribution/{contribution_uid}`
  (`contribution_get`), with one outcome per documented status (`200` the
  CONTRIBUTION, `404` not found) over the generated parameters and the RM
  `Contribution`. `create_contribution` reads an empty `201` as
  `Returned::Minimal` whatever the preference, reads the `Identifier` the
  `201` schema also admits, and reports any other `201` body as
  `Error::CommittedBody` naming the committed contribution. The facade's
  transaction records the contribution uid against every keyed entry before
  it binds any of them (a fifth identity table, `source_contribution`), binds
  from the contribution read back when the commit answer lists no versions,
  and answers a re-sent Bundle whose first binding failed by reading that
  contribution back, committing nothing. The testkit carries the empty `201`,
  the `200` read and the CONTRIBUTION body as ITS-REST stub shapes. Every
  `2xx` with an empty body now reads as `Returned::Minimal`, so a composition
  create or update answered without a body is bound from its `ETag` instead of
  failing after the CDR stored it.
- The `ferrobridge-hl7v2` crate, the HL7 v2 face behind the server (#254),
  reserved on crates.io at 0.0.0. `mllp` frames `<SB> message <EB><CR>`
  (MLLP Release 1) on the `tokio-util` codec traits and runs a listener that
  answers each frame and drains on a shutdown signal; a frame with no start
  block, a stray start block, a missing trailer or a size past the ceiling is
  refused, with an `AR` when a header can still be read. `decode` reads the
  character set MSH-18 names (ASCII, ISO 8859 parts 1 to 9 and 15, UTF-8,
  with a per-connection default for an empty MSH-18) and refuses a byte
  outside it, never replacing it. `parse` splits by the MSH-1 and MSH-2
  delimiters, decodes the escape sequences, and places every segment in the
  structure's group tree from `hl7v2-types`, counting a Z-segment, a segment
  out of place and a field past its table, and refusing a missing required
  segment or field. `ack` answers `AA`, `AE` with one `ERR` per refusal, or
  `AR`, echoing MSH-10 in MSA-2, and `inbound` settles those answers for one
  message. `map` runs the 263 ConceptMaps of the v2-to-FHIR guide
  (`hl7.fhir.uv.v2mappings` 1.0.0, read from a directory, with a supplement
  directory that replaces a map by its url): the message map, then the
  segment, data type and table maps, the `Computable-ANTLR` conditions
  (398 of the corpus's rows parse) and the `[n]` and `(Type)` target
  notation, writing FHIR through `fhirconnect::tree` into an R4 message
  `Bundle` with the MessageHeader first and `urn:uuid` full urls. Every table
  value goes through `ConceptMap/$translate`. A narrative or unsupported
  condition, an unresolved target, an unmapped segment, field or component,
  a value a FHIR primitive cannot hold, and a resource that does not decode
  as R4 are each a typed, counted outcome. `tokio-util`, `bytes`,
  `encoding_rs`, `logos` and `chumsky` join the workspace dependencies; all
  five were already in the lock.
- The `hl7v2-types` crate, the generated HL7 v2 tables (#253), under
  Apache-2.0 beside `fhir-types` and reserved on crates.io at 0.0.0.
  `structure` holds every message structure of the HL7 v2 definitions (305,
  for example `ORU_R01-A`) as a static segment-group tree, with each
  segment's and group's position, cardinality and segment status, choice
  groups and the open `Hxx` slots. `segment` holds every segment definition
  (190), the batch envelopes `BHS`, `BTS`, `FHS` and `FTS` included, with
  its 2912 fields: position, name, data type
  code, cardinality, optionality, length, conformance length, standards status
  and the table binding by number and value set URL. A tree node points at the
  segment's own static, and `find` looks either up by definition id. The
  crate is emitted by a new `v2` root set in `tools/fhir-codegen`. It reads
  the fetched v2ig definitions, which have no `package.json`. The differential
  is read as the snapshot, and a definition carrying a snapshot is refused.
  Each defect the definitions carry is tolerated only in the files where it
  was found, so the same defect anywhere else fails the emit. `emit --check`
  covers the new tree, and the CI test and coverage lanes fetch the
  definitions the generator's tests read.
- The HL7 v2 inputs, vendored with provenance (#252). The v2-to-FHIR
  implementation guide package `hl7.fhir.uv.v2mappings` 1.0.0 (FHIR 4.0.1,
  263 ConceptMaps) is the sixth package `scripts/vendor/fhir-packages.sh`
  vendors under `tools/fhir-codegen/vendor/`. It carries the `LICENSE` and the
  mapping guidelines page of its source repository `HL7/v2-to-fhir` at the
  `1.0.0` tag, and its `PROVENANCE.md` records both licences, the package's
  CC0-1.0 and the repository's Apache-2.0. The HL7 v2 definitions
  (`HL7/v2ig` `input/sourceOfTruth`, 1,694 files, pinned by commit) have
  terms that do not permit redistribution, so the new `scripts/vendor/v2ig.sh`
  fetches them at build time into the ignored
  `tools/fhir-codegen/vendor/hl7-v2ig/` and checks the file count and tree
  digest on every run. The one committed file there is the `PROVENANCE.md`
  that quotes the licence text HL7 attaches and records the owner's decision
  to use the material as a generator input. The `codegen-drift` CI job
  restores the tree from a cache keyed on the commit and runs the fetch
  before the drift check. `scripts/checks/versions.sh` reads every FHIR
  package provenance and the new corpus rows, digests included, back against
  `docs/VERSIONS.md`.
- The conformance pass lists and their badges (#24). The corpus tests give
  every case of four corpora a verdict: each file of the FHIRconnect mapping
  library (2 of 107 pass: parse, published schemas or the pinned rejection
  set, strict schemas, a clean load, and a compiled program reaching it),
  each file of the OMOCL library (199 of 208), the two FHIR round-trip chains
  (both lens laws hold on both) and the two FSH operation definitions of the
  draft REST API chapter (both). The verdicts are ratcheted against committed
  lists under `conformance/`, and a listed case that stops passing fails the
  test. `scripts/checks/conformance.sh` compares, `--update` rewrites the
  lists and the shields.io endpoint badges under `conformance/badges/`, and
  `--check` runs as the new `conformance` CI job. The README shows the four
  badges.
- The boot banner and the console (#245). `ferrobridge serve` under the
  `pretty` format prints the FerroBRIDGE wordmark, the version, the pins it
  serves (FHIRconnect, FHIR, OMOCL, OMOP CDM, openEHR ITS-REST, the
  `openehr-*` crates and `fhir-types`, each read from its crate or from
  `Cargo.lock`) and the four lanes with the hosts they reach; under `json` it
  prints none of it. The boot logs one `console` event (the format, the filter
  and whether colour is on), one `build` event (the git commit, the build
  instant, honouring `SOURCE_DATE_EPOCH`, and the `rustc` version) and one
  `lane` event per lane with its hosts and what its mapping set loaded, before
  `listening`. `GET /health/info` answers the same build facts and pins as
  JSON. A carriage return or line feed inside a `pretty` record is written as
  `\r` or `\n`, so a value cannot forge a second line. `FERROBRIDGE_LOG_FORMAT`
  and `RUST_LOG` override `[telemetry] format` and `filter`.
- `etl run` ties each composition to a derived visit (#244): the visit of its
  EHR whose window contains the composition's `context/start_time` (for a
  composition without a context, the first date its mapping resolved), with
  the `context/health_care_facility` name deciding between several windows
  against each visit's source. Every clinical row of a tied composition
  carries `visit_occurrence_id`; a composition inside no window, or inside
  several the facility does not decide, carries none, and the run report
  counts both. The composition query may leave out `versioned_object_uid`,
  which the runner then reads from the `version_uid`, so a CDR that answers
  no `VERSIONED_OBJECT` in `FROM` can be read. The rule is FerroBRIDGE's own
  and is on the OMOP ETL page.
- The OMOP round trip, the v0.0.4 acceptance test (#92): three synthetic
  laboratory compositions in two EHRs, committed to the reference CDR over
  ITS-REST as canonical JSON, read by `etl run` with the published
  `Laboratory_test_result_v1`, `Laboratory_test_analyte_v1` and `Specimen_v1`
  files copied verbatim, and written into a CDM v5.4 PostgreSQL with the
  synthetic vocabulary. The `MEASUREMENT`, `SPECIMEN`, `FACT_RELATIONSHIP`,
  `VISIT_OCCURRENCE` and `OBSERVATION_PERIOD` rows are a reviewed snapshot; an
  unmapped analyte lands as concept 0 and is counted; a second run leaves the
  database identical, and a composition changed in the CDR replaces exactly
  its own row on the next run. The synthetic vocabulary gains the `LOINC`,
  `UCUM` and `SNOMED` stand-in codes the compositions use, the
  `Meas Value Operator` concepts, and synthetic visit and type concepts. The
  OMOP ETL page gives the Data Quality Dashboard steps for a populated
  database. `etl::job::run` is the job the binary calls, so a test drives the
  same path.

- The OMOCL engine (#90). `omocl::resolve::compile` binds a loaded mapping
  set to one template once: every file at every archetype root of the
  template it maps, an `Include` below its including root at its `base_path`
  (one archetype may be included at two base paths, a cycle is refused), a
  `CustomMapping` to its converter, and every path checked against the Web
  Template. A part of a mapping the template carries no node for is listed as
  unbound; a required column none of whose alternatives binds refuses the
  compile. `omocl::engine::run` walks one composition with that program into
  an `omop_cdm::graph::RecordGraph`, reading every value through the
  generated `openehr-rm` types. `alternatives` are tried in order and the
  first present value wins; a required column with no present value, a path
  that matches several nodes where the record does not iterate, an at-code a
  `conceptMap` does not list, a `multiplication` that overflows its exact
  decimal product, a resolved concept outside the domain of its column or
  its `type`, and an ambiguous code each refuse one record with a typed
  refusal naming the record, the column and the instance path, while the
  rest of the composition runs. A `DV_QUANTITY` projects its magnitude, its
  units (resolved in `UCUM`), its normal range and its magnitude status; a
  code with no standard concept writes concept 0 and keeps its source value.
  The graph's report carries every refusal and every element no mapping
  read. `FactRelationshipCustomConverter` links each laboratory analyte's
  `MEASUREMENT` row to the result's `SPECIMEN` row. The vocabulary is a
  `ConceptSource` trait asked once per distinct question in a run, and an
  openEHR terminology id is read as an OHDSI `vocabulary_id` through a
  configurable alias table (`SNOMED-CT` as `SNOMED` by default). A source
  code mapped to several standard concepts writes one row per concept, as the
  CDM conventions ask. `ferrobridge etl run` now runs: it reads the OMOCL
  files of the new `[mappings] omocl` directory at start, compiles them
  against each template the first time a composition of it arrives, maps every
  composition through the engine with the `[etl] type_concept_id`, resolves
  concepts, operators and domain concepts through the `omop-cdm` resolver,
  and prints the run report as text and as JSON. The record key gains a
  discriminator (the mapping, the entry and the branch), which the writer's
  side table keys on too; `graph::Refusal` names its table and column; the
  vocabulary's key, resolution and error types no longer need the `database`
  feature, and the error boxes its large fields. The `rust_decimal` 1.43.0
  crate joins the workspace for the exact product.
- The OMOP concept resolver (#89). `omop_cdm::vocabulary::ConceptResolver`
  looks a source code up in `CONCEPT` by `(vocabulary_id, concept_code)` and
  returns it when it is standard, or every standard concept its `Maps to`
  relationships reach, ordered by `concept_id`. Every row it touches must have
  no `invalid_reason` and validity dates that contain the record date. Two
  valid concepts under one key are a typed error naming the key and the date,
  and a code with no standard concept comes back unmapped with its key, for
  the caller to write as concept 0 and count. Each concept carries its
  `domain_id`. The queries go through `sqlx` 0.9.0 and are checked at compile
  time against the vendored DDL from the committed `.sqlx/` metadata, which
  `scripts/checks/sqlx-offline.sh` regenerates or checks.
  `omop_cdm::database` binds a pool to one CDM schema and applies OHDSI's
  tables, primary keys and indices to it in one transaction; the rendered
  constraints file stays out, because PostgreSQL refuses it (#232). The
  testkit carries a synthetic vocabulary for the ten vocabulary tables, in a
  CSV shape of FerroBRIDGE's own that `COPY` reads. The loader for an Athena
  export is #233, which waits on #88 recording that format from an observed
  export. The `sqlx-offline` CI job fails when the committed query metadata
  no longer matches the queries.
- `omocl::model`, the OMOCL file model (#87): the AST with positions for the
  header, the twelve entry `type` values, column entries with `optional` and
  ordered `alternatives` of exactly one of `path`, `code`, `conceptMap` and
  `multiplication` (whose factors are `path` or `code`), `base_path`, `Include`
  and `CustomMapping`; the JSON
  Schema FerroBRIDGE authors for OMOCL (`crates/omocl/schemas/`); the
  key-to-CDM-column projection table for all ten targets, checked against the
  CDM v5.4 column metadata; and the load-time rules (an unknown key, two keys
  writing one column, an unknown `CustomMapping` converter and an unresolved
  `Include` are refusals). A literal concept id is checked against the domain
  its CDM column takes through a hook the vocabulary resolver plugs into. 199
  of the 208 library files load; the nine refusals are pinned with their
  defect.
- `openehr_mapping_core::schema`, the one projection of a positioned tree into
  JSON and the one JSON Pointer locator that `fhirconnect` and `omocl` both
  validate their files through.
- `omop_cdm::meta::ColumnMeta::fk_domain`, the vocabulary domain the CDM v5.4
  field definitions name for a concept column, emitted by
  `tools/omop-cdm-codegen` from the `fkDomain` cell.
- The OMOP sink (#91). `omop_cdm::graph` is the record graph one composition
  becomes: rows checked against the column metadata as they are built, keyed
  by EHR, versioned composition, archetype root and occurrence, with
  references to a person, a visit or another row for the writer to resolve,
  `FACT_RELATIONSHIP` links, and the per-composition report. A row missing a
  required column, a date among them, is refused naming the column.
  `omop_cdm::writer::CdmWriter` commits one graph per transaction over its own
  `tokio-postgres` connection: ids come from one `integer` sequence per table
  in a bridge schema (`ferrobridge` by default) beside the CDM, a natural-key
  side table keeps each key on its id across runs, a later version deletes
  the rows the earlier one wrote, the rows cross through binary `COPY`, links
  are written in both directions with `relationship_concept_id` 0, and a
  watermark names the version committed. An exhausted sequence is a typed
  error and rolls the composition back. `omop_cdm::derived` rebuilds
  `OBSERVATION_PERIOD` from the first to the last clinical event per person,
  and `CONDITION_ERA` and `DRUG_ERA` with the PostgreSQL form of the scripts
  the CDM publishes (`crates/omop-cdm/sql/`, checked against the digest of
  the vendored page). The PostgreSQL side of `omop-cdm` sits behind a
  `database` feature, on by default; `omocl` takes the crate without it.
- The ETL runner and the `[etl]` configuration (#91): the composition query
  and the visit query are parsed with `openehr-query` 0.0.69 at load and
  refused without their four aliased projections, an `ORDER BY`, or with a
  `LIMIT`; the run pages them through `POST /query/aql`, reads each template
  once, validates each composition, commits it whole, reports a refused one
  and goes on, skips on `--resume` every composition whose watermark names the
  same version, binds `--since` to `$since`, derives visits grouped by EHR and
  source, and prints a run report with rows per table, concept 0
  assignments, zero-relationship links, unmapped fields and refusals.
  `[cdm]` gains `schema`, `bridge_schema` and `person_policy`.
- `ferrobridge cdm init` runs: it applies the CDM DDL and the bridge schema to
  the configured database. `ferrobridge etl run [--resume] [--since TIME]`
  parses and names #90, the OMOCL engine it waits on, and
  `ferrobridge vocab load DIR --schema NAME` parses and names #233.
- `docs/specs/omop-cdm/site/sqlScripts.qmd`, the source of the CDM's SQL
  scripts page, joins the vendored OMOP CDM corpus at the same tag.
- The CDM database connection carries TLS (#237). The concept resolver's pool
  and the CDM writer both honour the `sslmode` of `[cdm] url` as libpq
  documents it, `disable`, `require`, `verify-ca` and `verify-full`, over
  rustls with the aws-lc-rs provider, and check the certificate against the
  PEM CA in the new `[cdm] tls_ca` or `tls_ca_file`, or the webpki root set
  when none is set. A URL without `sslmode` (libpq's default is `prefer`),
  `prefer`, `allow`, an unknown mode and any other `ssl` URL parameter are
  refused when the configuration is read, naming the mode or the parameter,
  and so is a `PGSSLROOTCERT`, `PGSSLCERT` or `PGSSLKEY` in the environment,
  which the pool's client would read and the writer's would not. The
  quickstart's `cdm_url` now ends in `?sslmode=disable`. The `etl` lane's
  startup event carries the `sslmode` in effect.
  `omop_cdm::connection::CdmConnection` settles the TLS once for both clients,
  and `CdmWriter::connect_with` takes it.
- `ferrobridge cdm init` can run again (#238). It reads the schema's tables
  first: a schema holding every CDM v5.4 table is reported as initialised,
  with the `cdm_version` of its `CDM_SOURCE` rows, and nothing is applied; a
  schema holding some of them is refused naming the missing tables; the
  vendored OHDSI DDL is applied unchanged. `omop_cdm::database::init` returns
  `Init::Created` or `Init::AlreadyInitialised`.

### Changed

- `ferrobridge-hl7v2` splits its files over 750 lines into module folders
  (#355), with no change in behaviour: the interpreter run in `map/run/` by
  phase, the parser in `parse/` by phase, and the interpreter tests in
  `tests/it/map/`; the condition grammar tests move to `tests/it/condition.rs`,
  and a caller names the parse phases by their module (`parse::lex::lex`,
  `parse::structure::structure_for`, `parse::grouping::group`).
- `openehr-mapping-core`, `omocl` and `omop-cdm` split their six files over
  750 lines into module folders (#356), with no change in behaviour; the
  public types keep their names and a caller imports each from its new child
  module (`header::metadata::MappingName`, `graph::row::Row`,
  `writer::error::WriteError`).
- The five generator tests that emit a whole crate run only behind
  `FERROBRIDGE_CODEGEN_EMIT=1`, set by the `codegen-drift` job over a release
  build; the `test` job and the SonarQube Cloud coverage run skip them, since
  a full emit of `hl7v2-types` took up to fourteen minutes per test under
  coverage instrumentation and pushed both past their 45-minute timeouts.
  `codegen-drift` runs `emit --check` in release.
- `fhirconnect` splits its twelve files over 750 lines into module folders
  (#352), with no change in behaviour; a caller imports a moved public type
  from its child module (`engine::traverse::error::EngineError`,
  `resolve::program::mapping::Mapping`, `model::ast::keyword::Direction`).
- `ferrobridge-server` splits its seven files over 750 lines into module
  folders (#354), with no change in behaviour; the configuration file tree
  moves to `config::section` (`config::section::Telemetry`), and every other
- `fhir-codegen` splits nine of its files over 750 lines into module folders
  (#353), with no change in behaviour or in the generated crates; every
  public item keeps its path.
- `ferrobridge-hl7v2` parses every message against the tree and segment
  tables of the version its MSH-12 declares, not only the structures v2.9.1
  withdrew (#333). The required fields follow that version's optionality: a
  2.5.1 `DG1` is held to DG1-1, DG1-2 and DG1-6, and a 2.9.1 one to DG1-1,
  DG1-3 and DG1-6. An empty required field no longer refuses the message: it
  is counted as `missing-required-field` naming the field, the segment and
  the version, and the message is mapped and answered `AA`. Only MSH-9,
  MSH-10 and MSH-12, which the answer needs, still refuse; required segments
  and groups refuse as before. A guide row whose innermost group the
  version's tree omits (`ORDER_OBSERVATION.COMMON_ORDER.ORC` against the
  2.5.1 ORU_R01) reaches the segment placed in the parent group, counted as
  `group-path`. The IGAMT 2.7.1 and 2.8 tables' OBX-4 `R`, which every
  other version and v2.9.1 write `C`, is tolerated as an export defect and
  emitted `C`. A message declaring 2.9.1, 2.9, a version
  after 2.8.2, none, or a version whose tables lack the structure is parsed
  against v2.9.1. Each selection is counted as `version-selected` with the
  version used. `hl7v2-types::legacy` now holds every structure of versions
  2.3 to 2.8.2 (1713 of 254 codes). A segment or tree identical to an
  earlier one links to that static, so the crate packages at 1.2 MiB
  compressed. Siblings in a legacy tree are now ordered by row id, which
  fixes groups placed after their segments in the 2.5 to 2.8.2 trees.
- The nine `openehr-*` crates step from 0.0.71 to 0.0.72, whose generated
  ITS-REST client carries what the bridge's CDR client added around it
  (#293, FerroEHR #3487). The composition commit headers travel through the
  generated parameters as `openehr-version`, `openehr-audit-details` and
  `openehr-template-id`; a refusal's `issue.diagnostics` reads the error body
  the generated outcome or `ClientError` carries, so a `400` in the prose
  error shape is the documented `400`; a version uid travels with its `:`
  literal in the path segment; and `[cdr]` credentials are the
  `openehr-its` `Credentials`, built with `Credentials::basic` and
  `Credentials::bearer` over a `SecretString`, in place of the bridge's own
  copy of that type.
- The nine `openehr-*` crates step from 0.0.69 to 0.0.71, and `openehr-its`
  is taken with the new `rest` feature in place of `rest-server`, so the
  ITS-REST DTOs come without axum. 0.0.71 also ships the `rest-client`
  feature (FerroEHR #3485), which #285 adopts in place of the hand-written
  client.
- The `omop-cdm` record graph keys its rows by the `openehr-base` BASE 1.3
  identifiers (#279): the EHR and the versioned composition are a
  `HierObjectId` and the version an `ObjectVersionId`, so the ETL runner
  hands the ids it parsed from the AQL row straight to the CDM writer. The
  graph's own `EhrId`, `VersionedObjectUid` and `VersionUid` are gone.
  `Source::new` takes the EHR and the version and reads the versioned
  composition from the version's `object_id` as written, `RecordKey::new`
  takes the `Source` it belongs to, and an `ehr_id` a composition or visit
  row carries must now parse as a BASE 1.3 `HIER_OBJECT_ID`. A watermark
  whose stored version is no `OBJECT_VERSION_ID` is the new
  `WriteError::Version`. The side tables store the same strings as before.
- `ferrobridge-openehr` is the ITS-REST client transport only, and takes the
  openEHR model from the published crates (#276). The version, version
  container, template and `uid_based_id` identifiers are the `openehr-base`
  BASE 1.3 `ObjectVersionId`, `HierObjectId`, `TemplateId` and `UidBasedId`
  the `openehr-its` DTOs use, so an `ETag` or a stored id now parses against
  the BASE 1.3 `uid` grammar. `CommitContext` carries the lifecycle state as a
  `DvCodedText` and the audit as the ITS-REST `UpdateAuditData`, and renders
  the `openehr-version`, `openehr-audit-details` and `openehr-template-id`
  headers byte for byte as before; the facade builds that audit once for a
  single write and a transaction entry. The ADL 2 template fetch answers the
  `openehr-am` `ArchetypeHrid`. The bridge's own `ObjectVersionId`,
  `VersionedObjectUid`, `TemplateId`, `ArchetypeHrid`, `LifecycleState`,
  `ChangeType`, `Committer` and `CommitterRef` are gone; `EhrId`,
  `ContributionUid`, `SubjectId`, `SubjectNamespace` and `RequestId` stay.
- The facade's write pipeline is one transport-neutral service,
  `facade::ingest` (#261). It maps a resource through its FHIRconnect program
  with the origin on the engine defaults, resolves or creates the EHR by
  subject, strict-reads the built composition, commits over ITS-REST and
  records the identity binding and the consumed source version, taking plain
  values and answering a typed result. `ingest_bundle` answers one outcome per
  entry (committed, or skipped with a typed reason) under an explicit
  `UnmappedEntries` rule: `Refuse`, which the transaction route passes, or
  `SkipAndCount`, which skips an entry no program maps and commits the rest.
  `Provenance::Item` names one originating item for every composition, and
  `SourceItem::message` builds one from a message control id and type. The
  create, update and transaction handlers keep the HTTP half and answer
  exactly as before.
- `ferrobridge cdm init --with-constraints` applies OHDSI's
  `OMOPCDM_postgresql_5.4_constraints.sql` after the tables, one statement at
  a time in a transaction of its own, and names the file line and the text of
  a statement PostgreSQL refuses (#232). Without the flag the foreign keys are
  left out, as before. At the pinned OHDSI tag `v5.4.3` PostgreSQL refuses
  line 157, a foreign key onto `vocabulary (vocabulary_id)` that the primary
  keys file gives no key (SQLSTATE `42830`), so the flag fails the run and
  leaves the tables in place.
- The vendored OMOCL corpus moves to `SevKohler/OMOCL` commit `c082db8e`
  (#228): six new mapping files and the README acknowledgements, 208 mapping
  files in all.
- The server calls the CDR through the generated ITS-REST 1.1.0 client of
  `openehr-its` (`rest-client`, #285). The `[cdr]` keys keep their names and
  their meaning: `timeout_ms` is the per-request timeout of the `reqwest`
  engine, `retry.max_attempts`, `retry.initial_backoff_ms` and
  `retry.max_backoff_ms` are the client's retry budget over idempotent calls,
  and `credentials` (with its `_file` forms) are the Basic or Bearer
  credentials sent on every call. Two answers read differently: a `501` is no
  longer retried, since a repeat cannot change it, and a `204` to a create
  under `return=minimal` is a committed write instead of an undocumented
  status. The facade answers every CDR status with the same FHIR status and
  `OperationOutcome` as before.

### Removed

- `crates/ferrobridge-openehr`, the hand-written ITS-REST client (#285). Its
  identifiers, the commit-header rendering, the template fetch and the AQL
  paging move into the server's `cdr` module; its transport, outcome enums and
  retry are the generated client's. The 0.0.0 name was never published.

### Fixed

- The HL7 v2 parser no longer opens a segment group the following segments
  leave with a required member empty when a later node takes the segment
  (#343). A 2.9.1 OUL^R22 of `SPM, OBR, ORC, OBX` placed its OBX in
  `ORDER_DOCUMENT`, whose required TXA never came, and reported nothing; the
  OBX now opens the `RESULT` group, and an OBX followed by its TXA still
  opens `ORDER_DOCUMENT`. A group left with a required member missing is a
  `100` refusal naming the member and the group, located at the group's
  first segment.
- A facade read, vread or `return=representation` write answers a valid R4
  instance (#350). A `Condition` mapped through a context with no outbound
  subject row read back without `subject`, which R4 makes `1..1`, so the read
  body could not be sent back as an update. The facade now writes `subject`
  (or `patient`, where the type names it so) from the person the identity map
  recorded for the composition's EHR whenever the rendered resource lacks it,
  in the form a create reads back into the same EHR, and logs the element
  paths it filled. It then checks every `min 1` element of the `fhir-types`
  element table, nested and contained ones included, and answers
  `500 exception` naming the element when one stays absent. The identity map
  gains a seventh table from each `ehr_id` to its person, and a store an
  earlier version wrote gains its rows when it opens.
- A facade update that sends back the `ETag` a read answered, `If-Match:
  W/"1"`, commits the next version and answers `200` with `_history/2` and the
  new `ETag` (#347), as R4 concurrency prescribes. Before, every such `PUT`
  answered `412`, and only the CDR's own `uid::system::N` form succeeded. The
  facade completes `W/"N"`, `"N"` and a bare `N` to the current version of the
  bound composition, at the cost of one extra CDR read per versioned update,
  answers `412` with the current `ETag` when `N` is stale,
  and `400 invalid` when the value names no version. The CDR's own form still
  passes through, and one naming another composition is `412`.
- A transaction Bundle that carries one resource `id` at two `meta.versionId`s
  is refused with `400 invalid` naming both entries and commits nothing
  (#306), as R4 allows a resource in a transaction once by identity. Before,
  the two entries passed the duplicate check and an unknown `id` produced two
  compositions. An entry that repeats another's version as well keeps its
  `422 duplicate`.
- A FHIR path that names a choice alternative by its concrete key, such as
  `Observation.effectiveDateTime`, `valueQuantity` or an extension's
  `valueCodeableConcept`, resolves to the one type that alternative carries,
  so `Resolved::type_code` answers `dateTime` where it answered nothing
  (#290). The v2-to-FHIR interpreter drops its own reading of the suffix and
  asks the resolver, and a row whose target has no single type (a choice
  element no alternative names) is counted as `untyped-target` naming the
  element, where it went on under an empty type name.
- `scripts/checks/conformance.sh` stops with "cargo not found on PATH" and
  exit 1 before it runs anything, where a missing cargo read as every corpus
  test failing.
- A patient location (PL) gives one Location per level it values, linked by
  `partOf`, and the Encounter references the finest level: the bed, else the
  room, else the point of care (#342). The guide's `datatype-pl-to-location`
  writes the levels through `[1].` to `[6].` rows, which the interpreter
  counted as `unplaced-instance` (1538 outcomes over the vendored corpus), so
  only the bed was written. A `[k].` row of a data type map whose rows
  reference a labelled instance of the resource type they fill now writes the
  `k`-th sibling of the resource the `(Type)` row created, on first sight; a
  reference between siblings to a level no value reaches climbs to the level
  that one's own row names, and one that reaches no valued level is counted
  as `sibling-unresolved`; the references to the family take the finest
  level, counted as `finest-sibling`, or stay put as `sibling-ambiguous`
  when the chain leaves two. A supplement to the PL map (#332) links the
  levels in the order its PL.10 rows give (bed, room, point of care, floor,
  building, facility), where the guide's `partOf` rows disagree and the
  building names itself; writes the point of care's `mode` and
  `physicalType` at elements Location has; fixes the PL.10 labels and
  conditions; and writes PL.9 into the finest valued level. The guide's
  MDM^T02 sample now maps to the four Locations of its expected Bundle.
  The pass counts do not move (153 of 511 vendored, 199 of 379 smoke); over
  the vendored passes the expected-Bundle comparison counts 63 fewer
  corpus gaps (571 to 508: every `Location.partOf`, `identifier`, `mode` and
  `physicalType` difference) and 15 fewer count differences (166 to 151).
- A segment whose group path no row of the guide's message map names takes
  the rows of the one source whose groups differ from its own by a single
  group, other than the group holding the segment (#334). The guide writes
  `ORM_O01.ORDER_DETAIL.CHOICE.OBR` where the 2.3 tree places OBR at
  `ORM_O01.ORDER.ORDER_DETAIL.CHOICE.OBR`, so the OBR, RXO, NTE, DG1 and OBX
  of a legacy order now reach their rows, each counted as `group-path`
  naming the row path and the tree path. A row path that reaches two tree
  paths, or a tree path two row paths reach, stays `unmapped-segment`. Over
  the corpora 39 segments take this path; the pass counts do not move (142
  of 511 vendored, 189 of 379 smoke).
- A group of a row's path that names no tree group at its position pairs
  with the one tree group there whose segments hold the row's segment and
  every segment the guide's rows place in the row's group (#339). The guide
  writes `ORM_O01.PATIENT.VISIT.PV1` where the 2.3 tree has
  `ORM_O01.PATIENT.PATIENT_VISIT.PV1`, so the PV1 and PV2 of a legacy order
  now reach their rows, counted as `group-renamed` naming both group names.
  A pairing composes with the one-group tolerance of #334, and among the
  pairings the one with the fewest renamed groups counts; two tree groups
  that qualify leave the segment `unmapped-segment`. The v2.9.1 MDM_T02
  definitions name the observation group `FIXME`, so the OBX of a document
  notification now reaches the guide's `MDM_T02.OBSERVATION.OBX` rows. Over
  the corpora 60 segments take this path; the pass counts do not move (142
  of 511 vendored, 189 of 379 smoke).
- A legacy field whose version names its type by a version-specific code
  the guide has no data type map for resolves to the base type before the
  map lookup (#335): `CM_MSG` to `MSG` and `CE_0051` to `CE`, counted as
  `base-typed` naming both codes. A code the guide maps keeps the guide's
  map: `TS` stays on `datatype-ts-to-datetime`. `hl7v2-types` carries the
  link: each legacy version module gains a `data_type` module with one
  `LegacyDataType` per code its segments' fields name, whose base is `MSG`
  for `CM_MSG`, `CE` bound to table 0051 for `CE_0051` and `DTM` for `TS`,
  and `DataTypeRef::Legacy` points at it. A code that stands for no defined
  type keeps its code and stays `no-datatype-map` when no map names it. The
  pass counts do not move.
- The two `datatype-eip-<half>-to-identifier` maps each fill an `Identifier`
  of their own (#336). The guide maps SPM-2 into `Specimen.identifier[1]`
  and `identifier[2]` and ORC-4 into `DiagnosticReport.identifier[3]` and
  `identifier[4]`, and the placer map reads EIP.1 where the filler map reads
  EIP.2, so the rows in map order take the halves in component order: the
  first row the placer `Identifier` (`PGN`), the second the filler's
  (`FGN`), each counted as `datatype-half` naming the map chosen. A value
  valuing a component neither half reads (an EI written into ORC-4) stays a
  `datatype-conflict`. A `(Type)` row whose one step inside the referenced
  resource is a `Reference` no data type map fills runs the data type map
  from its source into that resource when every row of that map writes
  through that element, counted as `reference-root`: OBX-25 into
  `performer(PractitionerRole.practitioner)` and ORC-12 into
  `requester(PractitionerRole.practitioner)` run
  `datatype-xcn-to-practitionerrole`, which gives the `PractitionerRole` its
  `Practitioner`. A primitive a data type map writes at `$value` of a complex
  element with a primitive `value` child lands there, counted as
  `value-child`: TXA-16 through `datatype-st-to-identifier` gives
  `DocumentReference.identifier.value`. Over the corpora, `datatype-conflict`
  falls from 1226 to 155 and `no-datatype-map` from 1525 to 389; the pass
  counts do not move (142 of 511 vendored, 189 of 379 smoke), since no
  outcome decides a verdict.
- A field of a legacy v2 message takes its data type from the segment
  definition of the version the parser selected (#329). Where that type
  differs from the type the guide's row names, the version's type chooses
  the data type map and the run counts a `version-typed` outcome naming the
  field, both types and the version: an `ORM^O01` at 2.3 maps OBR-4 by `CE`
  (`datatype-ce-to-codeableconcept`) where the row names `CWE`. A code
  v2.9.1 dropped resolves by code through the same map lookup, and a message
  of a structure v2.9.1 still carries keeps the row's type. The corpus pass
  counts are unchanged: 112 of 511 vendored messages and 189 of 379 fetched
  ones.
- A v2-to-FHIR row whose data type maps are alternatives for one value runs
  one of them (#327). Two maps are alternatives when both map one component,
  with no condition, into the same child or into the target itself, as the
  four `datatype-ei-<qualifier>-to-identifier` maps do with EI.1. The map
  whose rows write from the most components of the value is chosen, and
  among equally specific maps that write the same, the one with the fewest
  rows. ORC-2, ORC-3 and TXA-12 each give one `Identifier`: a bare value
  from `datatype-ei-defaultassigner-to-identifier`, a value with an
  assigning authority from `datatype-ei-organization-to-identifier`, with
  its assigner. The `[System]` variant, whose EI.1 row writes `$value` and
  whose system rows are narrative, is no longer run, so the
  `no-datatype-map` it counted through `datatype-st-to-identifier` is gone.
  Equally specific maps that write differently count `datatype-ambiguous`
  naming them, and none writes. A row whose `mappedVia` names a data type
  map runs that map alone (`StructureDefinition-TypeInfo`: "Url of the
  mapping artifact for the item"). The pass counts do not move (134 of 511
  vendored, 189 of 379 smoke): no EI outcome decides a verdict there.
- A v2-to-FHIR row into a complex element runs every data type map the
  guide names for it (#324). The maps are found by the element's type, else
  by its element path, the form the guide's map titles use for a backbone
  element (`HD[endpoint]` and `HD[name]` into `MessageHeader.source`), so
  MSH-3 and MSH-24 into `source` and MSH-25 into `destination` run both HD
  maps where they counted `no-datatype-map`. A child that another row of the
  same field targets directly stays that row's, so MSH-3's own
  `source[1].endpoint` row keeps the endpoint. When two maps write the same
  child for one value, as the four EI maps into `Identifier` do with EI.1,
  the row writes nothing and counts `datatype-conflict` naming the child and
  the maps. The pass counts do not move (111 of 511 vendored, 189 of 379
  smoke): the guide's `datatype-hd-endpoint-to-messageheader-source` gates
  every endpoint row on a condition outside the guide's grammar (`HD-3`, `=`,
  a test with no operand) and assigns a concatenation, so its endpoint is
  never written and the 23 messages valuing MSH-24 still lack
  `MessageHeader.source.endpoint`.
- A required FHIR primitive carried only by its `_name` sibling with an
  extension counts as present, as FHIR R4 JSON represents a primitive with
  extensions and no value (<https://hl7.org/fhir/R4/json.html#primitive>)
  (#321). The `data-absent-reason` the guide's MSH-24 row writes into
  `_endpoint` now completes `MessageHeader.source`, so a v2 message valuing
  none of MSH-3, MSH-24 and MSH-4 is mapped with that endpoint instead of
  answered `AR`; a `_name` with an empty extension list is still missing.
  Where MSH-4 is valued its endpoint still replaces the extension. A message
  whose `MessageHeader.source` no row completes, such as one valuing MSH-24,
  whose row into `source` has no single data type map, is still refused as
  `MapError::NoMessageHeader`. The smoke corpus passes 189 of 379 messages
  (187 before, the 2 AIRA messages that name no sender); the vendored corpora
  stay at 111 of 511.
- The v2-to-FHIR interpreter emits only Bundles that decode as FHIR R4
  (#302). A value outside the lexical form of its target primitive, such as
  an application name with spaces written into the `url`
  `MessageHeader.source.endpoint`, is never written and counts as
  `invalid-value` naming the element and the type
  (<https://hl7.org/fhir/R4/datatypes.html#primitive>). An element lacking an
  element its definition requires (`MessageHeader.destination` without
  `endpoint`, an `extension` without `url`, `Provenance.agent` without `who`)
  is left out, and so is a resource lacking one (`MessageHeader` without
  `source`), each counted as `missing-required` with the definition path it
  lacks. A write taking a second alternative of a choice such as
  `Extension.value[x]` counts as `superseded`. A resource that still does not
  decode is left out of the Bundle as `undecodable`. The vendored corpus now
  passes 115 of 511 messages (8 before) and the build-time smoke corpus 189
  of 379 (26 before), and the corpus test asserts that no Bundle fails to
  decode and no resource is left out as `undecodable`.
- Every `message` Bundle the v2-to-FHIR interpreter emits opens with its
  `MessageHeader`, as FHIR R4 invariant `bdl-12` requires
  (<https://hl7.org/fhir/R4/bundle.html#invs>) (#311). A v2 `HD` written into
  a `url` element (MSH-3 into `MessageHeader.source.endpoint`, MSH-5 into
  `MessageHeader.destination.endpoint`) becomes the guide's `urn:oid:`,
  `urn:uuid:`, `urn:dns:` or `urn:uri:` form of its universal ID when HD.3
  names one of those types, and otherwise the derived
  `urn:ferrobridge:hl7v2-hd:` endpoint with each component percent-encoded;
  the namespace ID is kept in the `name` beside it. A message that names its
  sender in neither MSH-3 nor MSH-24 is answered `AR` with an `ERR` at MSH-3,
  and a run that still completes no `MessageHeader` is refused as
  `MapError::NoMessageHeader` naming the element it lacks. The corpus test
  asserts `bdl-12` over every Bundle it maps. The vendored corpus passes 107
  of 511 messages (115 before) and the smoke corpus 162 of 379 (189 before):
  the cases that left are header-less Bundles now refused, 8 that value
  MSH-24 (whose row into `MessageHeader.source` has no single data type map)
  and 27 that value neither MSH-3 nor MSH-24.
- A v2 message that values neither MSH-3 nor MSH-24 but names its sending
  facility in MSH-4 is mapped instead of answered `AR` (#315). The
  `MessageHeader.source.endpoint` and `source.name` come from the MSH-4 `HD`
  by the endpoint rule above, the guide's `sender` Organization from MSH-4
  stays, and the fallback is counted as a `facility-endpoint` outcome naming
  the field and the element. MSH-6 fills `destination.endpoint` the same way
  when MSH-5 and MSH-25 are empty. Only a message valuing none of MSH-3,
  MSH-24 and MSH-4 is answered `AR`. The smoke corpus passes 187 of 379
  messages (162 before); the 2 AIRA messages that name no sender at all stay
  refused.
- A v2-to-FHIR row whose own source field is empty runs when it maps that
  absence: it assigns a literal and its condition requires the field
  `NOT VALUED` (#318). The MSH map's MSH-24 and MSH-25 rows
  (`IF MSH-24 NOT VALUED AND MSH-3 NOT VALUED` and the destination pair)
  now write their data-absent-reason extension on the endpoint, and the
  data type rows of the same form (`XTN.3` when `XTN.4` is valued) run too.
  A row on an empty field whose condition only tests another field
  (`PID-13` with `IF PID-13.2 IS NOT VALUED`) still writes nothing. Where
  MSH-4 or MSH-6 gives the endpoint, the facility's value replaces the
  data-absent-reason, since the row's comment leaves the implementer the
  choice between a known value and the extension. The vendored corpora pass
  111 of 511 messages (107 before, the four MDM T06 and T10 samples); the
  smoke corpus stays at 187 of 379.
- A v2 message whose MSH-9.3 names a structure the definitions lack
  (`ADT^A08^ADT_A08`, `SIU^S13^SIU_S13`) is grouped by the structure the
  message definition of MSH-9.1 and MSH-9.2 names, as HL7 v2.5.1 chapter 2
  §2.15.9.9 derives it through table 0354, and counted as `other-structure`
  naming both (#319). An MSH-9.3 naming a known structure the definition
  contradicts stays refused, and so does one with no definition to fall back
  on (`ORM^O01^ORM_O01`, 10 vendored messages).
- A v2 message whose header carries no MSH-9.3 (the v2.3 senders in the
  vendored ReportStream set) resolves its structure from MSH-9.1 and MSH-9.2
  through the generated message index instead of being refused as unnamed
  (HL7 v2.5.1 chapter 2 §2.15.9.9, table 0354).
- A transaction entry with an `id` the identity map knows and a new
  `meta.versionId` commits a later version of that resource's composition
  inside the Bundle's contribution, as a single create of it does (#297).
  Before this fix it created a second composition under a second container.
  The entry goes in as an `UpdateVersion` whose `preceding_version_uid` is the
  composition's latest version, with a `modification` audit, binds to the
  resource id it already has, and answers `200 OK` in the
  `transaction-response` with a `Location` naming the new version. The
  commit-before-bind record, the `FEEDER_AUDIT` pairing and the retry after a
  failed binding hold for such an entry, and a Bundle entry now also claims
  its `resourceType` and `id` alone, as a single create does.
- A conditional create's `If-None-Exist: identifier=…` finds a resource the
  facade committed (#299). The search read the external-id table under the
  identifier's value, a key the ingest never wrote, so a conditional create
  of an existing resource committed a duplicate. Every committed resource now
  records each `Resource.identifier` it carries against its logical id (a
  sixth identity table, `identifier_internal`), and the search reads it in the
  R4 token forms `[code]`, `|[code]` and `[system]|[code]`, percent-decoded;
  the `[system]|` form answers `400 not-supported`. One match answers
  `200 OK` and commits nothing, several answer `412`.
- A single create re-sent with the `id` and `meta.versionId` the identity map
  already consumed commits nothing and answers `200 OK` with the `Location`,
  `ETag` and body of the composition the first delivery produced, as a
  re-sent transaction entry is answered (#288). Before this fix it committed a
  new version of that composition on every delivery. A create of a known `id`
  at another `meta.versionId` commits a later version of the same composition;
  before, it committed a second composition. A create of a known `id` with no
  `meta.versionId` is a replay when it maps to the content the composition
  holds now (the `uid` and the clock-filled times masked, as the transaction
  path masks them) and a later version otherwise. An `id` the map binds to two
  compositions is refused with `409 Conflict`. A single create also claims its
  `resourceType` and `id`, so two creates of one `id` at different versions
  cannot run at once. `PUT` and the transaction path are unchanged.
- Two overlapping deliveries of one transaction Bundle, or two overlapping
  creates of one resource, commit once (#273). Each delivery claims the source
  key of every entry before it reads the identity map and releases the claims
  when it answers, on every exit path including a panic. A delivery that finds
  a key claimed commits nothing and answers `409 Conflict` with a `duplicate`
  issue per entry; retried after the first delivery answers, it is recognised
  as a re-sent Bundle or resource. Before this fix both deliveries could pass
  the lookup and commit, leaving a composition no identity record named.
- A re-sent Bundle whose entries share one `FEEDER_AUDIT` item, as the entries
  of one message do, binds on retry after its first binding failed (#274).
  The content comparison that tells such entries apart now masks every
  `DV_DATE_TIME` the engine filled from its clock (the `ctx/time` default that
  reaches `EVENT_CONTEXT.start_time`, `HISTORY.origin`, `EVENT.time` and
  `ACTION.time`), where a retry mapped at a later instant failed the
  comparison with a `500` on every attempt.
- A single create of a resource that a transaction committed and did not
  finish binding binds from the contribution read back and answers `200 OK`
  with the composition the first delivery produced (#275), where it committed
  a second composition. The single and the transaction paths share the
  read-back and the `FEEDER_AUDIT` match; the single path passes over the
  versions of the transaction's other entries.
- A value a FHIR resource maps into openEHR keeps every attribute the
  reference model gives it (#241). The engine writes each data value whole as
  its canonical JSON under the FLAT `|raw` suffix (ITS-REST 1.1.0 Simplified
  Formats, master04 §Raw canonical JSON) instead of through per-class suffix
  tables, which dropped `hyperlink`, `language` and `encoding` on a
  `DV_TEXT` or `DV_CODED_TEXT` and `normal_status`, `normal_range` and
  `accuracy` on a `DV_DATE_TIME` with no error. A tail below a node is now
  admitted when the `openehr-rm` attribute model defines it, and refused at
  load (`fc-uncarried-tail`) when it runs through a list or sits below a
  structural node other than `ENTRY.provider`; a `manual` path must end on a
  string attribute. The composition defaults travel as the `ctx/` keys of
  master06, and a default setting whose code and value name two concepts of
  the openEHR `setting` group is refused. A value at `COMPOSITION.composer`,
  `language` or `territory` that the `ctx/` keys cannot carry whole is
  refused instead of losing its identifiers or its terminology. The `LINK`
  and `PARTICIPATION` lists a composition carries are read as typed values,
  and a defective one is a refusal instead of an empty list. An EHR the
  facade creates stamps `EHR_STATUS.archetype_details.rm_version` `1.2.0`, the
  release its types come from, instead of `1.1.0`.
- A transaction Bundle sent twice commits its compositions once (#264). The
  transaction path records each entry's identity binding and consumed source
  the way a single create does, asking the CDR for the committed CONTRIBUTION
  (`Prefer: return=representation`) to learn each entry's version and reading
  each version back to match it to its entry by the `FEEDER_AUDIT` the engine
  wrote, since ITS-REST states no order for `CONTRIBUTION.versions`; a
  version that matches no entry, or more than one, is a `500` naming the
  contribution and binds nothing. A committed
  transaction answers a `transaction-response` Bundle whose entries carry
  `201 Created`, the `location` `[base]/[type]/[id]/_history/[vid]` and the
  `ETag` a create answers (R4 §3.1.0.11.3), where it answered an
  `OperationOutcome`. A Bundle whose every entry an earlier delivery consumed
  commits nothing and answers `200 OK` per entry with the same locations; one
  only some of whose entries were consumed is refused with `409` naming them,
  and one carrying a resource twice is refused with `422`. The ingest service
  keys a message's entries on its control id and entry position, so a
  redelivered message commits once.

## [0.0.3] - 2026-09-25

The FHIR round-trip release. The `fhirconnect` crate runs every FHIRconnect
method over the generated FHIR model and the openEHR Web Template; the `$tofhir`
and `$toopenehr` operations and the FHIR R4 facade over a CDR are served by the
one binary; and the published KDS Diagnose chain round-trips under both lens
laws, through the operations and against a real CDR, modulo a declared set.
`v0.0.3-rc.1`, cut the same day, rehearsed the release lane with this content
and is superseded by this release.

### Added

- `scripts/vendor/its-rest.sh` also vendors the Simplified Formats and
  Simplified Data Template sources (`docs/simplified_formats/`,
  `docs/simplified_data_template/`) at the pinned ITS-REST commit, so the FLAT
  families the engine writes cite a vendored `master05-rm_mapping.adoc`.
- The KDS diagnosis round trip (#86). `scripts/vendor/kds-diagnose-opt.sh`
  vendors the published `KDS_Diagnose` operational template verbatim, pinned
  by commit, path and sha256 in `docs/VERSIONS.md`, with its provenance and
  the repository licence beside it. A FerroBRIDGE project context compiles
  the published `EVALUATION.problem_diagnosis.v1` chain of the FHIRconnect
  mapping library against it; every published file the chain reaches loads
  verbatim or has its refusal asserted by file and line, and the project
  directory carries a stand-in for each one that does not. The two lens laws
  are asserted as reviewed snapshots of the declared set, with a corrupted
  intermediate that breaks each, over the synthetic chain and over the KDS
  chain. Both laws hold on the KDS Diagnose chain in the engine, over the two
  FHIRconnect operations and through the facade against the reference CDR,
  each modulo its declared set. The end-to-end lane commits a synthetic KDS
  composition to the reference CDR and reads it back. The server logs every
  warning a compiled program carries once at load, naming the context, the
  file, the line and the code.
- Context resolution refuses two sibling mapping methods of one file that
  share a name (`fc-duplicate-method-name`, naming both positions), because an
  `overwrite` or an `appendTo` of that name has no single target, and warns
  when a listed extension extends a model the program never reaches
  (`fc-unreached-extension`). A compiled program carries its warnings.
- The carry-over wire cases on the facade (#115): `$validate` names the EHR
  the composition would be written into as well as its template, carries the
  validator's message verbatim, writes nothing either way, and refuses at the
  operation level as create does; a refused commit stores nothing; the three
  absences differ in `issue.code` and `diagnostics`; both JSON media types are
  read on every write and anything else is `415`; the feeder audit carries
  the source version and records an absent id as unknown; and an EHR created
  on first sight names its subject as a `PARTY_SELF` over a `PARTY_REF` whose
  `GENERIC_ID` scheme is the namespace, while the default policy creates none.

- The FHIRconnect engine records where a composition came from in its
  `FEEDER_AUDIT` (#187)
  (<https://specifications.openehr.org/releases/RM/Release-1.1.0/common.html#_feeder_audit_class>).
  `Defaults::with_origin` names the system and the source resource, which
  travel as `originating_system_audit` and `originating_system_item_ids`, and
  every composition field the engine defaulted travels as one
  `feeder_system_item_ids` entry, in the order of the `Warning::Defaulted`
  entries. The facade and `$toopenehr` both set the origin, so the facade no
  longer patches the audit onto the built composition.
- The FHIRconnect engine reads and writes a mapping's reference-model tail
  below the deepest template node, in both directions (#189). The resolver
  records the class of the tail's last attribute, the tail's class selects the
  data-type cell, and a tail no FLAT part of the node's class carries is
  refused with `EngineError::UnsupportedTail` instead of being dropped on the
  way to the wire.
- The FHIRconnect engine runs `reference`, `link`, `participationsFunction`
  and `hierarchy.split` (#186). What a run calls out to is `Seams`: the
  `mappingCode` registry, a `ReferenceSource` for referenced resources and an
  `IdentitySink` for the resources a run creates, whose default derives a
  stable id by digest. A reference that resolves to nothing is a declared
  skip and a reference cycle refuses. A `link` writes an openEHR `LINK` whose
  target must be an `ehr:` URI, a participation writes one
  `other_participations` entry, and a split creates one resource or one
  archetype instance per occurrence and per distinct `unique` tuple. Created
  resources travel on `Outcome::created`: `$tofhir` answers them as Bundle
  entries covered by the one `Provenance`, and the facade carries them as
  contained resources.
- The FHIRconnect operations compile against the templates the CDR serves when
  `[cdr]` is configured and `[mappings] templates` is not (#195): boot reads the
  context files, fetches each template they name at
  `GET /definition/template/adl1.4/{template_id}` (openEHR ITS-REST 1.1.0
  §Definition), and refuses the start with the template id and the upstream
  status when the CDR does not serve one. A `[mappings] templates` directory
  still wins when both are present. A `[mappings] directory` with neither
  source is refused when the configuration is read, before any upstream call,
  while `[operations] enabled` is true. A mapping set that does not load stops
  the start with "the mapping set could not be loaded" followed by the cause.
- `fhir-types` 0.1.106 carries the `isSummary` and `isModifier` flags of every
  element on `schema::FieldSchema` as `is_summary` and `is_modifier` (#213),
  read from the pinned `StructureDefinition` of each version
  (<https://hl7.org/fhir/R4/elementdefinition.html>). A server answering
  `_summary=true` (<https://hl7.org/fhir/R4/search.html#summary>) reads the
  summary set from the element table instead of keeping its own copy. The
  element-table test compares both flags with the package JSON for every
  emitted element and pins `Patient.active`, `Patient.name` and
  `Patient.photo` per version.
- `fhir-types` 0.1.105 refuses a primitive value outside its lexical form on
  decode (#204). Every primitive whose JSON form is a string carries the
  `regex` extension its own package puts on the `value` element
  (<https://hl7.org/fhir/R5/datatypes.html#primitive>), compiled once behind a
  `LazyLock` in the generated module and matched against the whole value as the
  XML Schema pattern it is (<https://www.w3.org/TR/xmlschema-2/#regexs>), so
  `"date": "yesterday"`, a `code` with a leading space, a `uri` holding a space
  and an id outside `[A-Za-z0-9\-\.]{1,64}` are a `DecodeError` with
  `BadValue` and the element path. The form is read per version and never
  copied between them: 4.0.1, 4.3.0 and 6.0.0-ballot5 require the offset with a
  time and 5.0.0 does not, and 4.0.1 types `CodeSystem.id` as `string` where
  4.3.0 and 5.0.0 type it as `id`. A primitive carried as a JSON number or a
  boolean keeps the number checks it already had.
- `fhirconnect::operations` and the `$tofhir` and `$toopenehr` HTTP surface
  (#114). The two operations the draft FHIRconnect REST API chapter defines
  (specification pull request #93, pinned by commit) are served by
  `ferrobridge serve`: `POST /fhir/$tofhir` takes a `Parameters` whose
  `composition` is the openEHR composition as a JSON string, canonical or FLAT
  with `templateId`, plus an optional `context` group of `ehr_id`, `patient`,
  `who` and `onBehalfOf`, and answers a `collection` Bundle carrying the mapped
  resources, exactly one `Provenance` and an `OperationOutcome` entry when the
  run declared a loss; `POST /fhir/$toopenehr` takes a Bundle and answers a
  `Parameters` with the composition string and an optional `outcome`. The
  direct form the chapter keeps outside the FHIR implementation guide is served
  too, as `POST /fhir/tofhir` with `Content-Type: application/openehr+json` and
  `POST /fhir/toopenehr` answering in that media type. `templateId`, `format`
  and `ehr_id` travel in the body or the query, with the body taking
  precedence; a FLAT composition with no template is `400 required`; any other
  media type is `415`; every refusal is an `OperationOutcome` with its R4 issue
  code. Strictness is the default, so a failed mapping answers an outcome and
  no Bundle or composition, a Bundle referencing more than one subject is
  refused naming the subjects, and `context.patient` takes precedence over the
  subject a mapping resolved without ever being required. The mapping set is
  compiled once at boot from `[mappings] directory` and the new
  `[mappings] templates` key, and `[operations]` carries the lane switch, the
  `Device` reference the `Provenance` defaults to and the composition defaults
  an inbound run applies.
- The FHIR R4 facade (#85), mounted under `/fhir` when `[facade] enabled` is
  set and answering nothing at all when it is not, so a disabled facade is a
  `404` rather than a `403`. It serves a `CapabilityStatement` built from the
  mapping set the server compiled at boot, creates a resource as a composition
  the CDR commits, reads one back out of its composition, updates one under
  `If-Match`, commits a `transaction` Bundle as one openEHR contribution, and
  answers `$validate` as a dry run that writes nothing. Every response is
  `application/fhir+json`, and everything the facade authors is an
  `OperationOutcome`: an openEHR error body travels verbatim inside
  `issue.diagnostics` rather than reaching the wire as its own document. One
  table maps each CDR answer to a FHIR answer with both sides cited, so a
  template refusal is a `422` carrying its `validationErrors`, a deleted
  composition is a `410`, a `401` keeps its `WWW-Authenticate`, and a CDR
  failure is a `502` naming the upstream status instead of an empty success.
- Identity for the facade (#85), in a `redb` file the lane opens at boot and
  readiness probes. A resource id comes from the entry's `LOCATABLE.uid` when
  it has one and otherwise from a digest over the version container, the entry
  path and the split occurrence, so the same composition reads back under the
  same id while `meta.versionId` moves with each new version. The map wins once
  written, which is what makes a re-sent resource update the composition it
  already produced instead of creating a second one. The store holds
  identifiers and no clinical content, and a test greps the file to prove it.
- Provenance on every inbound commit (#85): the composition carries a
  `FEEDER_AUDIT` naming the source resource's `id` and type, its
  `meta.versionId`, and the configured `system_id`, with an absent id recorded
  as unknown rather than invented.
- `[facade]` and `[mappings]` configuration sections (#85): `enabled`,
  `base_url`, `ehr_policy`, `identity_store`, `subject_namespace`, `system_id`,
  `composition_language` and `composition_territory`, plus the directory the
  mapping files are read from. An enabled facade needs `[cdr]`, a mapping
  directory, and both composition fields, and refuses to start without them.
- `fhirconnect::engine`, the bidirectional interpreter (#84).
  A data-type cell of the specification's chapter is one lens, written once:
  `get` reads an openEHR reference-model value into its FHIR element and `put`
  writes it back with the openEHR value the target already holds, and each pair
  carries the GetPut and PutGet laws as `proptest` properties over the subset
  its table declares lossless. The cells are `DV_CODED_TEXT` against
  `CodeableConcept` and against `Coding`, `CODE_PHRASE` and `TERM_MAPPING`
  against `Coding`, `DV_TEXT` against `string`, `Coding` and `CodeableConcept`,
  `DV_DATE_TIME` against `dateTime`, `DV_INTERVAL<DV_DATE_TIME>` against
  `Period`, `PARTY_IDENTIFIED` against `Reference` with `DV_IDENTIFIER` beside
  it, and `DV_PROPORTION` against `Quantity` for a percentage. A date and time
  value keeps the text it came with, so `Z`, `+00:00`, `+01:00` and fractional
  seconds survive both ways. An attribute the table marks as having no
  counterpart is carried from the value the target holds; a value the target
  would falsify refuses, so a `TERM_MAPPING` whose `match` is not `=`, a
  `DV_PROPORTION` that is not a percentage, and a `Period` collapsed into a
  `DV_DATE_TIME` where the page gives no rule are each a typed refusal naming
  the element. Beside the cells, the module carries the direction rule
  (`fhirCondition` runs when FHIR is the input, `openehrCondition` when openEHR
  is), the five condition operators with the connectives the specification
  fixes, the three recurrence rules as structured occurrences, and the closed
  set of losses a run may declare.
- One traversal runs a compiled program from either side (#84): `to_openehr`
  reads a FHIR resource and builds a canonical composition, `to_fhir` reads a
  composition and writes the resource the context names, and both walk the same
  mapping list top-down. Where a mapping writes follows one rule on whichever
  side is the output: the axes the parent bound keep their instance and every
  repeating element below them takes a fresh one per input occurrence, so a
  later mapping overwrites a single-valued output, two mappings append into a
  repeating one, and a `0..n` input into a `0..1` output leaves its last
  occurrence with the rest declared lost. A `manual` entry merges every path it
  names into one element, a `slotArchetype` recurses with the whole chain
  checked for a cycle, `type: NONE` only anchors what follows, and the composer
  and context start time are defaulted going into openEHR and recorded. Every
  refusal is typed and names the mapping: a value the element does not admit, a
  required `1..1` child the input does not carry, a slot chain that closes on
  itself, a `mappingCode` the registry does not hold, and the methods this
  milestone does not run (`reference`, `link`, `participationsFunction`).

- `fhirconnect::resolve`, context resolution into one immutable program per
  context mapping (#83). `compile` selects the start model mapping, applies the
  extensions the context declares in declaration order and file order, and
  resolves every path on both sides once: the FHIR side is bound to its anchor
  and resolved against the element table with its writability, and the openEHR
  side to a node of the Web Template with the repeating nodes on the way to it
  as its occurrence axes. The rules the specification leaves open are the
  bridge's own and each is refused rather than guessed: an `add` whose name
  collides, an `append` that carries mapping logic or names no target, an
  `overwrite` of a missing method, two extensions overwriting one name, an
  extension method on a nested mapping, a `slotArchetype` cycle, a template
  identifier or `sem_ver` the context and the template disagree on, an
  archetype revision the template's identifier contradicts, and a write side
  that names a filtering expression. A program carries the profile and template
  it was compiled against, each optional version recorded as pinned or
  unpinned, and `select` picks one by `meta.profile` membership on the FHIR
  side or by template identifier on the openEHR side, refusing an ambiguous
  selection by naming the candidates.
- The diagnosis chain of the vendored FHIRconnect mapping library compiles into
  one program, snapshot-tested, from the published model and extension files
  plus a FerroBRIDGE-authored context and extension, against a synthetic
  operational template in the testkit.
- `openehr_mapping_core::composition::NodeValue::under`, which writes a value
  under a value-internal family of its node (#84). Not every part of a data
  value is a datum suffix: Simplified Formats models an interval's `lower` and
  `upper` and a term mapping's `_mapping:0/target` as paths below the node.
- `openehr_mapping_core::index::node_id_matches` and
  `archetype_release_version`, the two archetype-identifier comparisons a
  mapping language needs outside a path: an identifier is matched in its
  interface form, and only an ADL 2 identifier states the release version below
  its major. `ResolvedNode::rm_path` hands back the `aqlPath` the index already
  parsed, so a consumer never re-parses it and the empty path of the root node
  reads as the composition root.
- A `fuzz/` crate with `cargo fuzz` targets over the YAML mapping loader and
  the openEHR mapping-path parser, seeded from the synthetic fixtures and a
  sample of the vendored mapping library, run weekly and on dispatch by
  `.github/workflows/fuzz.yml` on a nightly toolchain (#155). The lane is
  time-boxed and never a pull-request gate; a panic or a hang is the finding.
- `fhirconnect::model`, the FHIRconnect file model and its three validation
  layers (#82). `ast` carries one Rust type per construct a model, extension
  or context mapping file may hold, each node positioned at the YAML it was
  read from; `parse` lowers the positioned tree the shared loader returns and
  refuses an unknown key, a node of the wrong kind and a keyword value outside
  its documented set; `schema` compiles JSON Schema over both the schemas
  FHIRconnect publishes and the stricter pair this crate ships under
  `schemas/`; `semantic` applies the rules a schema cannot express (a
  condition's `criteria` against its operator, a `targetRoot` that names a
  child of the `with` path it filters, an extension method outside an extension
  file, a `reference` mapping without `$reference`, a `mappingCode` naming no
  registered function, and every cross-file reference against the loaded set);
  and `load` runs all of it over one file or a whole set, returning every
  diagnostic rather than the first.
- The vendored FHIRconnect mapping library is exercised by all three layers.
  One test pins the exact set the published schemas refuse (24 of the 107
  files, 34 errors, over `link`, `mappingCode` and a null `mappings`), so an
  upstream schema fix fails the test and forces a re-adjudication; another
  pins that this crate's schemas accept every file except the three that write
  `mappings` with no value; a third pins the library's own defects, including
  six duplicate `metadata.name` declarations and eleven cross-references that
  name no loaded mapping.

### Changed

- The `zizmor` pin moves from 1.29.0 to 1.30.1 in the CI lane and the pin matrix (#180). Its new `self-repository` audit is disabled in `.github/zizmor.yml` with the reason: actionlint 1.7.12 refuses the `$/` form it asks for, and the switch waits on actionlint (#223).
- The vendored draft REST API chapter of FHIRconnect gains
  `rest/sushi-config.yaml`, `rest/ig.ini` and `rest/input/pagecontent/index.md`
  at the pinned commit, fetched by `scripts/vendor/fhirconnect.sh`, so the
  implementation guide canonical behind the `$tofhir` and `$toopenehr`
  definitions is citable from the tree.
- The `openehr-*` crates move to 0.0.69, and `openehr-sdt` joins the workspace:
  the sibling split the Simplified Data Template engines (the Web Template
  builder, the FLAT and STRUCTURED codecs, the composition builder and the
  RM-instance validation) out of `openehr-its` at 0.0.68, so the mapping
  foundation and the tests reach them through `openehr_sdt` and `openehr-its`
  is taken with `opt14`, `json` and `rest-server` alone. `openehr-its` is
  Apache-2.0 again and `openehr-sdt` is BUSL-1.1, which the licence table
  records. `jsonschema` moves to 0.57.0, `thiserror` to 2.0.21, and both locks
  take every compatible update.
- The `openehr-*` crates move from 0.0.64 to 0.0.67 in the workspace, the
  fuzz manifest and every pin row, one hand-made bump for the five Dependabot
  ones (#207 to #211) that cannot build alone because the family is one
  lockstep line; 0.0.65 to 0.0.67 changed only the copyright holder in the
  source headers. `serde-saphyr` moves to 1.3.0 and `clap` to 4.6.7 with
  their pin rows (#206). Dependabot's cargo ecosystem gains an `openehr` group
  so the next family bump arrives as one pull request.
- The container base image `gcr.io/distroless/static-debian13:nonroot` moves
  to index digest `e2e927e`, in the `FROM` of `docker/Dockerfile` and its pin
  row (#199, landed by hand because the pin row lives outside the Dockerfile).
- The Licensor and copyright holder of the project's own work is Vernum
  Projecten B.V. (#197). Every `Licensor:`, copyright and
  `SPDX-FileCopyrightText` line names the company. The licence terms are
  unchanged, and maintainer credit stays a person.

- Keyword values compare case-insensitively inside their documented set, and a
  value outside the set is refused. The FHIRconnect text is case-inconsistent
  about its own keyword values, so `openEHR->fhir` and `$openEHRRoot` are
  admitted beside `openehr->fhir` and `$openehrRoot`. YAML keys stay exact,
  because the published schemas fix them with a JSON Schema `enum`.
- `fhirconnect::tree`, the bidirectional path model behind `with.fhir` (#81).
  It parses the expression FHIRconnect writes, including the two head forms the
  specification adds (`$resource` and `$fhirRoot`) and the `^` parent operator,
  resolves it against the R4 element table `fhir-types` emits, and reads and
  writes it over that crate's lexical `Value` tree. Navigation is by element
  name; a choice element resolves through `ofType()`, `as()` or the suffixed
  element name; a repeating element is an array addressed by a structured
  occurrence index; `extension(url)` selects or creates the entry carrying that
  url; and a primitive's `extension` lives in the sibling member named with a
  leading underscore, the FHIR JSON representation. `resolve()` returns a
  deferred outcome carrying the reference and the steps still to apply, and
  fetches nothing. Every expression is classified when it is parsed, so a
  mapping whose write side names a filtering expression (`where()`, `first()`,
  `last()`, an index) is refused with the offending step named, and every other
  refusal names the element path the table holds. A write applies to a copy and
  replaces the document only when every step succeeded.

### Fixed

- The FHIRconnect compiler derives the data-type pair of a mapping with no
  `type` key from its two sides, since the type "is derivable from the
  instances" (`data-mappings.adoc` §Deprecated), and the engine runs what it
  derived: an untyped `dateTime` element pairs with a `DV_DATE_TIME` node
  instead of converting as text; an untyped mapping onto a structural node
  anchors its children as `type: NONE` does, and one with no child is a
  `fc-anchor-without-children` warning; a choice element with no type filter,
  and an `Extension` against a data value through its `value[x]`, reads the
  alternative the document carries and writes the first pair of the node's
  class, refusing at load with `fc-underived-alternative` when the choice
  admits none; and a `type` key on a choice fixes the alternative both ways.
  The required-child check of `engine/Fail.adoc` counts a structural node as
  provided once a value below it is written, and skips a child its own
  condition closed. The same pass fixes four engine defects the KDS chain
  reached: one resource maps into one instance of a repeating start
  archetype, a repeating FHIR element is counted by its document path so
  `code.coding` and `verificationStatus.coding` no longer share instances, a
  `manual` entry's `openehrCondition` is evaluated going out of openEHR, and a
  node the composition does not hold is no input occurrence. `ENTRY.provider`
  travels as its `_provider` FLAT family, and the engine defaults
  `EVENT_CONTEXT.setting` to `238` "other care" as a declared default
  (`Defaults::with_setting` names another), so the declared set of a round
  trip closes.
- A mapping whose openEHR tail or `manual` path no FLAT part of the node's
  class carries is refused at load (`fc-uncarried-tail`, naming the mapping,
  the class and the tail) instead of on the request that first reaches it;
  the engine keeps its `UnsupportedTail` refusal as a backstop. The published
  `problem_qualifier.v2`, `KDS_problem_qualifier`, `problem_diagnosis.v1`,
  `multiple_coding_icd10gm.v1` and `report.v1.Condition` files name such
  tails, and the test contexts carry stand-ins for them.
- `participationsFunction` writes and reads `EVENT_CONTEXT.participations`
  (`$composition/context/participations`) as the `_participation:i` family
  under `context`, as it does `ENTRY.other_participations`.
- A mapping path now resolves to an element the operational template renames:
  the compiler matched a compacted node by the exact text of its `aqlPath`,
  so a template that constrains a name (`items[at0002,'Kodierte Diagnose']`)
  refused every mapping written by node id alone. It now applies the rule the
  index applies to an indexed node: a name the mapping does not write selects
  nothing, and one it does write must match.
- The FHIRconnect engine evaluates a program's own `openehrCondition` going out
  of openEHR and refuses a composition it does not admit with
  `EngineError::NotApplicable`, the rule it already applied to
  `fhirCondition` going in (`basics/Conditions.adoc`). A `manual` path no FLAT
  part carries refuses with `EngineError::UnsupportedTail` instead of being
  dropped, an openEHR position that does not fit is refused with its own
  `PositionError` instead of being dropped or reported as a zero, and a
  default whose template lookup fails for a reason other than a missing node
  refuses (#189, #187).
- `WebTemplateIndex::read` finds the n-th instance of a repeating node among
  that node's own occurrences (#186). It read the position as an RM
  positional predicate, which counts every element of the container (BASE
  Release 1.2.0 §Paths and Locators), so the first anatomical-location cluster
  behind a sibling element read as absent.
- `GET /fhir/metadata` declares `$tofhir` and `$toopenehr` in
  `CapabilityStatement.rest.operation` whenever the FHIRconnect operations lane
  is served beside the facade, with the canonical `OperationDefinition` URL of
  each (`http://fhirconnect.org/fhir/OperationDefinition/ToFhir` and
  `.../ToOpenEhr`), and leaves them out when the lane is off (#194). The two
  direct forms stay undeclared, because the draft REST API chapter keeps them
  outside the FHIRconnect implementation guide.
- The element table `fhir-types` emits now carries `Element` with its `id` and
  `extension`, so a table-driven consumer resolves the members of a primitive's
  underscore sibling (`_birthDate`) against the definition rather than against
  its own constants (#168). The entry is table-only: no `Element` Rust type is
  emitted, because an element typed `Element` becomes its own nested struct.
  The table types (`Schemas`, `TypeSchema`, `FieldSchema`, `Kind`, `ValueKind`)
  moved from `fhir_types::xml` to `fhir_types::schema` in the same change, and
  `Schemas::is_resource` is public.
- The conformance findings of the `fhirconnect` model and resolve review
  (#177). An openEHR path that names more than one template node is now
  `fc-ambiguous-template-node` naming the candidates instead of binding to
  their parent; the reference-model attributes a path walks below the deepest
  template node are checked against the `openehr-rm` attribute model; an
  `append` refuses every key but `followedBy`; a condition and a
  `hierarchy.split` path are read-only sites, so `where()`, `first()`,
  `last()`, an index filter and `resolve()` are accepted there; a slotted or
  extension file's `preprocessor` and a file-level `spec.conceptmap` and
  `spec.unidirectional` reach the program; `^` crosses a `reference` boundary
  into the enclosing resource; the model layer no longer refuses an `appendTo`
  that another extension's `add` supplies; the strict schema requires
  `targetAttribute` or `targetAttributes` on an `openehrCondition` again, as
  the published one does; a mapping-level data type beside a `with.type` is
  carried rather than dropped, and a disagreement between them is refused; and
  every refusal names the file it is about and the place it sits there, at any
  depth.
- The program carries what the engine would otherwise re-derive from path text
  (#177): a condition's attachment to the path it guards, a `manual` value as a
  literal or a named `$context` member, a `hierarchy.split` `create` as one of
  three elements, `FhirTarget::repeats()` beside the openEHR occurrence axes,
  and `Program::mapping_named` for a dotted method name. The profile-version
  refusal now names every program that claims the profile under another
  version instead of the last one.

## [0.0.2] - 2026-09-13

The foundation release. `v0.0.2-rc.1`, cut the same day, rehearsed the new
release lane with this content and is superseded by this release.

### Added

- `app/ferrobridge-server`, the `ferrobridge` binary shape (#21): a thin
  `main.rs` over a testable library run path, with `serve` plus the `etl run`,
  `cdm init`, `vocab load` and `mapping check` subcommands, which parse and
  exit 2 naming the issue that lands each. Configuration is an optional TOML
  file, named by `--config` or `FERROBRIDGE_CONFIG`, with
  `FERROBRIDGE__<SECTION>__<KEY>` environment variables over it; every struct
  refuses an unknown key, every default lives inline in its own `Default` impl,
  every credential is reachable through a `<key>_file` sibling read once at
  boot, and a refused configuration exits 78. A lane is off until its section
  is present, and a section that reaches identifiable data says so once at
  start-up, naming the section and never a value. The console is `tracing` with
  `auto`, `json` and `pretty` renderings, `auto` resolving by whether stdout is
  a terminal, and a filter that does not parse falling back to the default and
  logging the fallback. The HTTP surface is `GET /`, `GET /health/liveness` and
  `GET /health/readiness`, the last over a registry of per-upstream indicators
  that answers `503` while any of them is down. The middleware stack echoes an
  `X-Request-Id` only when it is printable ASCII of at most 128 characters and
  mints a version 4 UUID otherwise, renders a handler panic as a `500` with a
  JSON body carrying the request id, answers `408` past the request timeout and
  `413` past the body ceiling, and writes exactly one log line per request with
  the method, the matched route, the status, the latency and the request id.
  A body never reaches the log, and a query value only when the deployment
  named its parameter. `SIGTERM` and `SIGINT` start a bounded drain.
  The variable table is on the Operate page of the book.
- `ferrobridge-openehr` and `ferrobridge-term` each gain a `reachability`
  probe, one `GET` on the configured base and on `[base]/metadata`
  (<https://hl7.org/fhir/R4/http.html#capabilities>), so a readiness indicator
  asks whether the upstream answers at all without running an operation.
- The container image and the quickstart (#22). `docker/Dockerfile` is one
  stage on `gcr.io/distroless/static-debian13:nonroot`, pinned by the digest of
  its image index, copying the static musl binary the release lane stages at
  `dist/<os>_<arch>/ferrobridge`. It runs as uid 65532 written numerically,
  binds `0.0.0.0:8080`, exposes 8080/tcp, and carries an exec-form `ENTRYPOINT`
  with `serve` as the default command, so a Kubernetes `Job` sets `args:`
  alone. It declares no `HEALTHCHECK`, because the base has no shell: the probe
  is `GET /health/liveness` from outside, with `/health/readiness` answering
  `503` and a JSON body naming each down upstream. `compose.yaml` at the
  repository root is the quickstart: loopback port publishing with the Docker
  DNAT firewall hazard documented, a read-only root filesystem, every
  capability dropped, `no-new-privileges:true`, file secrets for the CDM URL
  and the CDR credential, and the `cdm`, `cdm-init` and `vocab-load` profiles
  over PostgreSQL 18.6. `scripts/checks/versions.sh` now checks the base-image
  digest, the quickstart image tag against the product and workspace versions,
  and the quickstart's PostgreSQL pin; the `docker` Dependabot entry points at
  `/docker`; and the book gains an Operate page for the image, the variables,
  the probe and the CDM profiles.
- The release lane at SLSA v1.2 Build Level 3 (#23). `release.yml` keeps the
  tag, the draft and the publish, and its build jobs become `uses:` calls to
  two new reusable workflows, which is what puts the signing identity out of
  reach of caller-defined steps. `release-build.yml` builds one native target
  per call on a runner of that architecture, with no cache and with
  `cargo auditable`, and produces the tarball carrying the binary, `LICENSE`,
  `NOTICE` and `README.md`, its SHA-256 checksum, a CycloneDX SBOM of the
  source graph at spec version 1.5, a syft SBOM read from the shipped binary,
  Sigstore bundles for all three attestations, and the provenance DSSE envelope
  as `.intoto.jsonl`, refused unless it carries the SLSA v1 predicate type.
  `release-image.yml` verifies this run's musl tarballs against the build
  lane's signer identity before staging them, pushes
  `ghcr.io/rubentalstra/ferrobridge` for `linux/amd64` and `linux/arm64`,
  attests the index and both platform manifests as OCI referrers, and verifies
  its own output the way a consumer would. `finalize-release` names the
  required asset set in full and refuses to publish a short release; a
  pre-release publishes with `--latest=false`. `SECURITY.md` carries the
  `gh attestation verify` commands for a tarball and for the image and says
  what each one proves, and the pinned tool versions are guarded by
  `scripts/checks/versions.sh`.

- `crates/ferrobridge-term`, the FHIR terminology client (#77):
  `CodeSystem/$lookup` resolves a code's display, `ConceptMap/$translate` maps
  a code into another system, `ValueSet/$validate-code` tests membership of a
  value set, and `batch` sends several of them as one `batch` `Bundle` that is
  answered by position. R4 and R4B are both read, over the generated
  `fhir-types` operation contracts rather than hand-written JSON; the two
  releases declare the same parameters for these operations, so the configured
  wire version selects the decoder. A negative answer an operation states in
  its own `out` parameters is an outcome, and every refusal is a typed error
  carrying the upstream status, the body, and any `tx-issue-type` coding the
  `OperationOutcome` holds. A missing display is a `NotFound` outcome, never an
  empty string; a `translate` refusal fails closed and is never a missing
  translation; every match is returned with its equivalence and `accepted()`
  yields the `equivalent` and `equal` ones alone, so a `wider` or `inexact`
  match never reaches a target system. Retry covers connect failures, timeouts
  and `5xx`, and the `POST` form is retried because the three operations
  declare `affectsState: false`. The testkit gains the `terminology()`
  container, the synthetic `CodeSystem`, `ValueSet` and `ConceptMap` the
  reference server loads, the `OperationOutcome` and `batch-response` stubs,
  and a pin row for the terminology server image.

- `openehr-mapping-core` gains the path module (#75): the Web Template built
  from either an OPT 1.4 or an ADL 2 OPT2 behind one `TemplateSource`, the
  `aqlPath` index with RM type, occurrences and node id, mapping-path
  resolution over it, the at-code versus id-code check that refuses an
  id-coded ADL 2 template, relative path derivation, composition build and
  read through `openehr-its` and `openehr-rm`, and the term-binding kind per
  generation. The ADL 2 fixtures are compiled from synthetic `.adls` sources
  with `openehr-adl` as a test-only dependency.
- The container harness, the upstream stubs and the synthetic fixtures in
  `tools/ferrobridge-testkit` (#78), with the two end-to-end tests they carry.
  `containers` starts PostgreSQL 18.6 and the reference openEHR CDR with its
  own database, each image pinned by tag and digest in `docs/VERSIONS.md`,
  which `scripts/checks/versions.sh` now compares with the harness constants,
  and torn down when the test's value drops; every container-backed test
  returns early unless `FERROBRIDGE_E2E=1`, so the ordinary suite stays
  offline.
  `stubs` carries the documented ITS-REST status shapes and the FHIR R4
  terminology `Parameters` for `wiremock`, and `fixtures` the synthetic
  operational template, composition and R4 resources. On that harness,
  `omop-cdm` applies its embedded OHDSI DDL to a real database and asserts the
  catalogue against the generated column metadata (#73), and
  `ferrobridge-openehr` commits, reads, updates, queries and deletes a
  composition against a real CDR over ITS-REST (#76). The `e2e` CI job runs
  both with the gate set. A second catalogue test pins what OHDSI's rendered
  `OMOPCDM_postgresql_5.4_constraints.sql` does at tag `v5.4.3`: PostgreSQL
  refuses it, because `vocabulary` is the one foreign-key target the rendered
  `primary_keys.sql` declares no key for.

- The generated OMOP CDM v5.4 layer and its generator (#73): `omop-cdm` carries
  a row type and a column-metadata static for every one of the 39 tables the
  OHDSI definitions declare across the `CDM`, `VOCAB` and `RESULTS` schemas,
  432 columns in definition order, with the CDM datatypes mapped to `i32`,
  `f64`, a bounded `Varchar<N>`, and the lexical `CdmDate` and `CdmDatetime`;
  OHDSI's four rendered PostgreSQL files are embedded verbatim and their
  `@cdmDatabaseSchema` placeholder is substituted through a checked PostgreSQL
  identifier. `tools/omop-cdm-codegen` emits all of it from the vendored
  definitions at tag `v5.4.3`, byte-deterministically, and the
  `omop-cdm-codegen-drift` CI job fails on any difference. Tests assert the
  generated column set of every table against OHDSI's DDL.

- `crates/openehr-mapping-core` carries the half of the mapping foundation both
  languages share (#74): the header FHIRconnect and OMOCL standardize between
  them, with `GrammarVersion`, `MappingName`, `MappingVersion`, `MappingType`
  and `ArchetypeId` as distinct types and everything a language adds under
  `spec` kept as an opaque positioned node; a YAML loader over `serde-saphyr`
  that resolves anchors, aliases and merge keys into a value tree where every
  node carries its line and column, and refuses a duplicate key, an
  unresolvable alias and a tab-indented file with a positioned diagnostic; a
  registry keyed by mapping name and by archetype id that refuses a repeated
  name naming both files; one `Diagnostic` type carrying file, position,
  mapping name, model path, severity and code; and a `MappingPath` over the
  `openehr-rm` BASE path parser that resolves the languages' own `../` step
  against an anchor and refuses a step above its root. Both vendored corpora
  load through the public seam in the test suite, which pins the exact set of
  files this crate refuses and why.
- The `fhir-types` element table (#121): every emitted type carries the path it
  is defined at, and every element carries its `ElementDefinition` path, `min`,
  `max`, the type codes the definition lists and the `contentReference` target,
  beside the XML kind the codec already read. `Schemas::element` resolves a
  dotted element path through complex types, backbone elements and content
  references, on a choice element's base path (`Observation.value[x]`) and on
  each expanded form (`Observation.valueQuantity`), and `Schemas::type_of`
  gives the type such a path resolves to. A test walks every vendored
  `StructureDefinition` of the emitted set and asserts the table agrees element
  by element.
- `fhir-types` converts between its own `codec::Value` and `serde_json::Value`
  (#122): `Value::into_serde_json` and `Value::to_serde_json` hand a document
  to `serde_json` only when every number comes back in the text the document
  carried, and otherwise return a typed error naming the element path, the
  lexical form and what `serde_json` writes, so a decimal never changes on the
  way out (FHIR regards `0.010` as different from `0.01`,
  <https://hl7.org/fhir/R4/datatypes.html#decimal>). `Value::from_serde_json`
  is the infallible other direction for the HTTP edge and test fixtures, and
  the strict codec's refusals still apply to a document that arrives that way.
- `ferrobridge-openehr` is the openEHR ITS-REST 1.1.0 client (#76): every call
  answers with an outcome enum whose variants are the statuses the governing
  operation documents, each carrying the upstream body, and a refused
  connection, a timeout, a `5xx` and a `401` are typed errors that keep the
  status, the body and the `WWW-Authenticate` challenge. It covers the EHR,
  COMPOSITION, CONTRIBUTION, AQL and template surfaces, sends `Prefer`
  explicitly on every request, sends `If-Match` as the bare quoted
  `version_uid`, sends the three 1.1.0 committal metadata headers on a commit,
  and fetches a template over both generations, `adl1.4` first and `adl2` on a
  `404` or a `406`. Timeout and bounded `backon` retry apply to idempotent
  calls only.
- The specification corpora under `docs/specs/` (#71), each fetched by a
  committed `scripts/vendor/*.sh` from the commit `docs/VERSIONS.md` pins and
  stamped with a `PROVENANCE.md`: the FHIRconnect specification source with its
  two published schemas and the unmerged REST API chapter, the FHIRconnect
  mapping library, the OMOCL corpus, the OMOP CDM v5.4 definitions with OHDSI's
  rendered PostgreSQL DDL, and the three `STABLE` openEHR ITS-REST OpenAPI
  documents. An integration test reads every tree, and
  `scripts/checks/versions.sh` fails when a provenance stamp stops naming the
  pin the matrix records.
- `fhir-types` carries a feature table (#120): `r4`, `r4b`, `r5` and `r6` gate
  the version modules, `terminology` carries the terminology root set the crate
  has always held, and `resources` widens the declared root set to every
  concrete resource each package defines with the complete closure of the
  datatypes it references. The default set is every version plus `terminology`,
  so a dependant that names no feature gets what it had. One emitted tree holds
  the union and each item carries the `cfg` of the narrowest feature that
  selects it, so the drift gate still covers the whole tree; a new
  `fhir-types-features` CI job checks each feature on its own.
- `docs/architecture.md` §3 supports both template generations (owner
  requirement, 2026-09-12): ADL 1.4 fetched as OPT 1.4 XML and ADL 2 fetched
  as AOM2 canonical JSON from the `adl2` route, decoded into the two OPT types
  and built into one Web Template by the two `openehr-its` builders behind one
  seam; the resolution order, the ADL 2 `Accept` rule, the HRID identifier
  handling, the at-code versus id-code refusal and the term-binding delta are
  recorded as FerroBRIDGE's own; `openehr-am` joins the pins and
  `openehr-adl` stays out until a CDR serves ADL 2 as text alone.
- `docs/architecture.md` carries ten mermaid diagrams: the system picture, the
  two languages over one foundation, the openEHR path pipeline, the FHIRconnect
  pipeline, the inbound create and the `$tofhir` sequences, the OMOP ETL flow,
  the crate graph, the FHIR identity derivation and the build order; the book's
  architecture tour gains the FHIRconnect pipeline and the ETL flow.
- The generated FHIR model and its generator (#72), moved in from the sibling
  terminology server by the owner decision of 2026-09-05: `crates/fhir-types`
  at 0.1.98, the one first-party crate under Apache-2.0, with the per-version
  R4, R4B, R5 and R6 modules, the strict JSON and XML codecs and the
  terminology operation contracts; `tools/fhir-codegen`, which emits the crate
  from the five vendored HL7 FHIR packages (380 MB, each with its
  `PROVENANCE.md`); `scripts/vendor/fhir-packages.sh`, which refetches those
  packages against the `docs/VERSIONS.md` pins; the `codegen-drift` CI job,
  which regenerates in check mode and fails on any difference; and the
  `regen-codegen` skill. Features, the public element table and the
  `serde_json::Value` conversion follow in the next increments of #72.
- The crates.io lane the published crate line needs (#72): the `crates` leg of
  `release.yml`, gated by the `crates-io` environment and authenticated with
  Trusted Publishing; `.github/workflows/publish-crates.yml`, the dispatch dry
  run and recovery path; `scripts/release/publish-crates.sh`, which uploads
  each member in dependency order and reads the registry back at each crate's
  own manifest version; the `publish-dry-run` CI job; and
  `scripts/checks/crate-version-guard.sh`, which fails a change that alters a
  crate's packaged content without moving its version.
- The workspace root discipline is complete (#20): a composite
  `.github/actions/setup-rust` action reads `rust-toolchain.toml` for every
  Rust-tier job, and every workspace member carries one integration binary at
  `tests/it/main.rs` (the foundation crate asserts the four `openehr-*` rows of
  the pin matrix name one line; the server test drives the library run path;
  the testkit tests its own pin-matrix reader).
- The Cargo workspace skeleton (#107): the root manifest with every lint the
  reliability rule names, the release profile, `rust-toolchain.toml`,
  `rustfmt.toml`, `clippy.toml`, `deny.toml` and a committed `Cargo.lock`;
  six placeholder library crates at version 0.0.0 (`openehr-mapping-core`,
  `fhirconnect`, `omocl`, `omop-cdm`, `ferrobridge-openehr`,
  `ferrobridge-term`), published to reserve their names, each carrying its
  pinned specification version as a constant that an integration test checks
  against the pin matrix; a thin `ferrobridge` binary over a library that does
  nothing yet; and the `ferrobridge-testkit` tool crate with the pin-matrix
  reader. CI tier 2 is active from this change on.

### Fixed

- `scripts/site/assemble.sh` renders the book into a temporary directory and
  copies from there (#58), so assembling the site no longer rebuilds
  `website/book/book/` in the source tree. The usage header says so.
- `cargo deny check` prints zero warnings (#145). The licence check now covers
  dev-dependencies (`include-dev = true`), which is what the `openehr-adl`
  exception needed to fire at all, and each of the ten `multiple-versions`
  duplicates carries a `skip` entry naming the older version and the crates
  that require it. `multiple-versions` stays at `warn`, so a new duplicate
  still shows.
- The server's request log line now covers every outcome (#21 follow-up): the
  log middleware sits outside the panic catcher, the request timeout and the
  body-size ceiling, so a caught panic, a `408` and a `413` each leave their
  one `request` line with the route, the status and the request id, where
  before they left none.
- The SonarQube Cloud coverage step compiles and instruments one workspace
  member at a time and merges the profiles into the single `lcov.info` Sonar
  imports (#146); the workspace-wide all-features form was killed on the
  runner with exit 143 and never produced a report. The step now fails when
  the report carries zero line records.

### Changed

- Two guards join the repository, and the book explains the version lines
  behind them. `scripts/checks/favicon-sync.sh` fails when a book theme favicon
  differs from the brand mark it copies, and runs in tier 1 of `ci.yml` (#52).
  `.github/workflows/pin-freshness.yml` reads every pin no Dependabot ecosystem
  covers, the analyzer versions in `ci.yml` and the documentation toolchain,
  against the newest upstream release each week, and opens one issue when a pin
  is behind rather than failing red (#35). `.claude/hooks/`
  `crate_version_bump_guard.sh` runs the crate bump guard before a `git commit`
  or a `git push`, so packaged content that moves without a version bump is
  refused where the fix is one edit (#79). The book gains an Operate page on
  the two version lines and Contribute pages on the bump rule and on cutting a
  release (#79, #66).
- `docs/ci-cd.md` records what watches each class of pin and that no Dependabot
  ecosystem is failing any more now that both manifests exist (#41), why the
  GitHub licence field reads `NOASSERTION` and why no layout change can fix it
  (#45), and a decision for each open Scorecard alert, including the
  branch-protection and code-review trade-offs a single maintainer accepts
  (#48).
- Every Rust job goes through the `./.github/actions/setup-rust` composite
  (#157), which gained `cache-shared-key` and `cache-save-if` inputs for the
  coverage lane; the `actions-rust-lang/setup-rust-toolchain` digest now lives
  in one file.

- Both generators now write the two SPDX tags directly under the
  `@generated … DO NOT EDIT.` banner, which keeps the first line (#129):
  Apache-2.0 for `crates/fhir-types`, the crate's own licence, and BUSL-1.1 for
  `crates/omop-cdm`'s generated tree and the provenance note beside the copied
  DDL. The four copied DDL files are vendored upstream material and carry no
  header of ours. `scripts/checks/versions.sh` anchors its SPDX pattern to the
  start of a line, so it still catches a header claim and no longer reads the
  emitter's own string literal as one. `fhir-types` moves to 0.1.102, its
  packaged bytes having changed. `fhir-codegen` also refuses a
  `contentReference` whose target is outside the emitted closure or behind a
  narrower feature than the element referencing it (#133), naming the element
  path and the reference; the vendored packages are consistent today, so the
  generated tree is unchanged. `deny.toml` records the rule its allow list
  follows (#134): a licence joins the list the day a dependency needs it, with
  the reason it is acceptable here, and leaves when the last crate carrying it
  does. All four licences the issue named are carried by crates in the current
  graph, so none is pruned and `cargo deny check` reports no unencountered
  licence.

- `docs/architecture.md` is rewritten as the output of the third research
  pass (2026-09-12): the `fhir-types` move is re-baselined on the crate as it
  is today (no cargo features, a lexical-precision `Value` instead of
  `serde_json::Value`, an XML-schema element table without cardinality, a
  crate line at 0.1.97 still published by the sibling); the draft FHIRconnect
  REST API (`$tofhir`, `$toopenehr`, specification pull request #93) becomes
  the engine surface beside the facade and ships ahead of it; FHIR identity
  takes the entry `uid` first per the upstream revision (pull request #94)
  with the hash as the fallback; the reference engine's 3.0.x behaviour
  changes are adjudicated (plural condition keys with OR semantics, lexical
  date and time preservation, no invented `DV_PROPORTION` extension URLs,
  refusal instead of warn-and-continue); a carry-over register records every
  decided behaviour, test invariant and known defect of the reference CDR's
  retiring FHIR connector with a disposition; the EHDS priority categories
  and the HL7 Europe guides become the planned profile targets in order (Base
  and Core, Laboratory, Medication, then Patient Summary), authored here and
  never a conformance claim; the build order gains v0.0.8 (the EU targets)
  and v0.0.9 (the change-feed adapter).
- `docs/VERSIONS.md` moves the `openehr-*` crates to 0.0.64 and the
  `fhir-types` floor to the sibling's latest release, pins the draft REST API
  chapter by pull-request commit, and gains a profile-package section that
  fills as contexts are authored. `CLAUDE.md` states the move as pending.
- `docs/architecture.md` §7 collapses the published crate set from twelve to
  seven (one crate per language, with modules), after a duplication check
  against both sibling projects; the tracker issues keep the module work units.

- `docs/architecture.md` is rewritten as the output of the second research
  pass (2026-09-05): the FHIR model is generated in this repository (the
  `fhir-types` crate and its generator move here from the sibling terminology
  server, which then consumes the crate from crates.io); the FHIRconnect
  mapping files are validated by a hand-written model, the vendored published
  schemas exercised as evidence, a strict schema of FerroBRIDGE's own, and
  semantic checks; a context mapping compiles once into an immutable program
  with pinned extension ordering; one interpreter serves both directions over
  data-type lenses; the openEHR wire is canonical JSON with the Web Template
  built locally from the OPT; FHIR ids derive from the stable composition uid
  and OMOP ids from sequences with a bridge-owned natural-key table; the OMOP
  commit unit is one composition's record graph; the library crates are
  published; the binary is one with subcommands; and the build order splits the
  round trips into v0.0.3 (FHIR) and v0.0.4 (OMOP). Every decision names its
  ground and its rejected alternatives.
- `docs/VERSIONS.md` pins the corpora by commit, the four `openehr-*` crates,
  the five HL7 FHIR packages the generator reads, and the crate line; the
  `fhir-terminology` row is removed, since the client contracts live in
  `fhir-types`. `scripts/checks/versions.sh` checks the new crate rows.
- The book's Evaluate, Operate and Integrate pages, `CLAUDE.md`,
  `docs/ci-cd.md` and the rules cite the pinned ITS-REST release and follow
  the rewritten design.

## [0.0.1] - 2026-09-05

### Added

- `.github/workflows/release.yml`, the release lane, dormant until a `v*` tag
  is pushed and running on nothing else. It validates the tag shape, refuses a
  `workflow_dispatch` that is not dispatched at the tag it names, checks the
  tag against every file that declares the product version (`CITATION.cff` and
  the `docs/VERSIONS.md` product row today, the root `Cargo.toml` as soon as it
  exists), and takes the release notes from the `## [X.Y.Z]` section of this
  changelog, failing when that section is missing or empty. The release is
  created as a draft and published only once its expected asset set is
  complete. The binary build sits behind the same root-`Cargo.toml` detection
  `ci.yml` tier 2 uses, so it is skipped on a tree with no workspace and
  activates by itself when one lands (#63).
- `docs/release.md`, the cut checklist in order, the no-retag rule, and what a
  published release is protected against: the immutable-releases setting
  freezes its notes and assets, and the `release-tags` ruleset blocks tag
  deletion and non-fast-forward updates and requires a signature (#63).
- The FerroBRIDGE brand assets under `assets/brand/`: the mark and its
  dark-tile, monochrome, and favicon variants, the three lockups
  (light, dark, and one that follows `prefers-color-scheme`), the 1200x630
  social card, the raster favicon set, the "Indigo & Iron" palette as
  `--ferrobridge-*` custom properties in `tokens.css`, and the brand README
  with the usage rules and the raster regeneration commands. The landing page
  now carries the favicon, the social card as its `og:image` and Twitter card
  image, and the mark in its header; the book gets the same favicon through
  `website/book/theme/`; and the repository README shows the lockup (#32).
- `scripts/site/assemble.sh` copies `assets/brand/` and the repository-root
  `llms.txt` into the assembled site, so the brand URLs the landing page names
  and <https://ferrobridge.eu/llms.txt> both resolve on the live host (#32).
- `.github/release.yml`, so GitHub's auto-generated release notes group pull
  requests by the tracker's own label taxonomy (Features, Fixes, Security,
  Documentation, Dependencies, Maintenance, Other changes), with
  `no-changelog` as the exclusion. The hand-curated changelog stays the primary
  record (#17).
- Two `cargo` and `docker` entries in `.github/dependabot.yml` beside the
  existing `github-actions` one, each grouping minor and patch bumps into one
  weekly pull request while majors stay individual, with the conventional
  commit prefixes `ci`, `deps` and `build` and `open-pull-requests-limit: 10`
  on cargo. Both are inert until their manifests exist (#17).
- The Rust half of `.github/workflows/sonar.yml`, gated on a root `Cargo.toml`
  at step level: the pinned toolchain with `llvm-tools-preview`, the
  instrumented `cargo llvm-cov nextest` run that writes `lcov.info`, and the
  `sonar.projectVersion` derivation that anchors the New Code window to the
  workspace version. `sonar-project.properties` names the lcov file and
  excludes build output, vendored trees, and the generated OMOP CDM subtree
  (#17).
- The documentation site at <https://ferrobridge.eu/>: a hand-written landing
  page at the root and an mdBook under `/docs/`, organised by reader intent
  (Evaluate, Operate, Integrate, Contribute). `.github/workflows/docs.yml`
  builds it on every pull request and deploys from `main` through GitHub Pages,
  `.github/actions/docs-toolchain/action.yml` installs the pinned mdBook
  toolchain, and `scripts/site/assemble.sh` places both halves and renders the
  roadmap block from the open milestones. `llms.txt` and `CITATION.cff` land
  with it, the README badge block covers CI, CodeQL, Scorecard, the Sonar
  quality gate and coverage, the licence and the latest release, and
  `scripts/checks/versions.sh` now guards the citation version and the three
  documentation-toolchain pins (#18).
- `.github/workflows/ci.yml`, the CI gate, in two tiers. Tier 1 runs on a
  repository with no code: zizmor at `--min-severity=low` with the online
  audits enabled, actionlint through its digest-pinned official image,
  shellcheck at `--severity=style` over every tracked shell program, hadolint
  over every tracked Dockerfile, and the comment-style and versions guards.
  Tier 2 is the Rust set (rustfmt, clippy, nextest and doctests, rustdoc,
  `cargo deny`, MSRV, dependency review), gated behind a `detect` job that
  looks for a root `Cargo.toml`, so it activates by itself when the workspace
  lands. The `conclusion` job reads every job's result and is the single
  required status check on `main`. Housekeeping the lanes read lands with it:
  `.hadolint.yaml`, `.dockerignore`, `.github/actionlint.yaml`, and the
  `.gitattributes` `linguist-generated` line reserved for the generated OMOP
  CDM subtree. `docs/ci-cd.md` records the design, why a mostly-skipped
  pipeline is still enforceable, and the owner actions that cannot be scripted
  (#16).
- The CI tool pins (zizmor, actionlint, shellcheck, hadolint) as a section of
  `docs/VERSIONS.md`, with `scripts/checks/versions.sh` failing when
  `ci.yml` and the matrix disagree (#16).
- `docs/VERSIONS.md`, the pin matrix: one place that records every version pin
  (the five specification pins, the published `fhir-types` and
  `fhir-terminology` crate pins, the Rust toolchain,
  edition, resolver and MSRV, the product version, and the licence) with the
  files that repeat each one. `scripts/checks/versions.sh` fails on any
  disagreement and on a first-party file claiming a licence other than
  `BUSL-1.1`, and skips with a printed reason for each file that does not
  exist yet. A `PostToolUse` hook runs the guard when a pinned file changes
  (#15).

### Changed

- `SECURITY.md` and `MAINTAINERS.md` name both protections a published release
  has: the immutable-releases setting freezes its notes and assets, and the
  `release-tags` ruleset stops its tag being moved or deleted (#68).

- The README's mark uses an absolute URL, so it renders wherever the README
  travels rather than only on the repository page (#60).

- The landing page footer shows the mark beside the wordmark, so the mark
  brackets the page instead of appearing only in the header (#56).

- The FerroBRIDGE mark is now the fork the product draws: a filled circle for
  the openEHR source, a two-way arrow to HL7 FHIR, and a plain line into a
  table for the OMOP Common Data Model. Only the FHIR branch carries
  arrowheads, because that side is an exchange and the OMOP side writes rows.
  Every file in `assets/brand/` is redrawn from the new masters, along with the
  book theme favicon, the social card, the lockups and the raster favicon set.
  The palette is unchanged. `assets/brand/README.md` describes the new
  geometry and its two drawing rules, and the landing page image alt text names
  the new shapes (#54).


- The landing page runs the approved "Indigo & Iron" palette. It carried a
  pre-brand blue that twenty-one rules read, so every link, button and
  gradient disagreed with the mark beside them. Every accent now clears
  WCAG AA against its background in both light and dark (#51).
- The social card's specification line is larger and lighter, so it stays
  legible at the size a link preview actually renders (#51).

- `SECURITY.md` links the private advisory form directly, so a reporter can
  act on the policy without navigating by hand. The document carried no
  hyperlink at all, which is what Scorecard's Security-Policy check scores
  (#47).

- `SUPPORT.md` sends a reader to the documentation site first. It still said
  there was no site, which went false the day the site went live and
  contradicted `README.md` on the same tree (#44).

- The contributor page at `/docs/contribute/checks-and-gates.html` names the
  zizmor audit path `.github/`, matching what CI runs. It still named
  `.github/workflows/`, so following it missed the Dependabot configuration
  and everything under `.github/actions/` (#40).

- The zizmor lane in `.github/workflows/ci.yml` audits `.github/` rather than
  `.github/workflows/`, so `dependabot.yml` and every composite action under
  `.github/actions/` are covered. A composite action runs with the calling
  workflow's permissions, so it is the same class of token-holding code.
  `CONTRIBUTING.md` and the pull-request template name the wider path too, so a
  local run still matches CI (#34).
- The Dependabot cooldown on the `github-actions` and `docker` ecosystems is
  7 days, up from 3, which is the floor zizmor's `dependabot-cooldown` audit
  enforces and matches the 7-day minor value already on `cargo`. Security
  updates are exempt from cooldown, so an advisory still arrives immediately.
  `docs/ci-cd.md` records why the earlier defence of the 3-day value did not
  hold and why no suppression was recorded (#34).
- `CONTRIBUTING.md` lists all six tier-1 gates `ci.yml` runs, in the same order
  and with the same flags. It named four, so a contributor who ran the listed
  commands could still fail CI on hadolint or the versions guard (#36).
- The licence of the project's own code and text is the Business Source
  License 1.1 (`LICENSE`, `NOTICE`): free for non-production use and for non-commercial production use, a commercial
  licence for any other production use, and Apache License 2.0 four years
  after each version. Every header, the README badge and licensing section,
  and the community and governance documents name it (#12).

[Unreleased]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.47...HEAD
[0.0.47]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.46...v0.0.47
[0.0.46]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.45...v0.0.46
[0.0.45]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.44...v0.0.45
[0.0.44]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.43...v0.0.44
[0.0.43]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.42...v0.0.43
[0.0.42]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.41...v0.0.42
[0.0.41]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.40...v0.0.41
[0.0.40]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.39...v0.0.40
[0.0.39]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.38...v0.0.39
[0.0.38]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.37...v0.0.38
[0.0.37]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.36...v0.0.37
[0.0.36]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.35...v0.0.36
[0.0.35]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.34...v0.0.35
[0.0.34]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.33...v0.0.34
[0.0.33]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.32...v0.0.33
[0.0.32]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.31...v0.0.32
[0.0.31]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.30...v0.0.31
[0.0.30]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.29...v0.0.30
[0.0.29]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.28...v0.0.29
[0.0.28]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.27...v0.0.28
[0.0.27]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.26...v0.0.27
[0.0.26]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.25...v0.0.26
[0.0.25]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.24...v0.0.25
[0.0.24]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.23...v0.0.24
[0.0.23]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.22...v0.0.23
[0.0.22]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.21...v0.0.22
[0.0.21]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.20...v0.0.21
[0.0.20]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.19...v0.0.20
[0.0.19]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.18...v0.0.19
[0.0.18]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.17...v0.0.18
[0.0.17]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.16...v0.0.17
[0.0.16]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.15...v0.0.16
[0.0.15]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.14...v0.0.15
[0.0.14]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.13...v0.0.14
[0.0.13]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.12...v0.0.13
[0.0.12]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.11...v0.0.12
[0.0.11]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.10...v0.0.11
[0.0.10]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.9...v0.0.10
[0.0.9]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.8...v0.0.9
[0.0.8]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.7...v0.0.8
[0.0.7]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.6...v0.0.7
[0.0.6]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.5...v0.0.6
[0.0.5]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.4...v0.0.5
[0.0.4]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/FerroHEALTH/FerroBRIDGE/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v0.0.1
