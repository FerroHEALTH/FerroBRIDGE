<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Loading FHIR into the CDM with no CDR

**Audience:** integrators whose site exposes FHIR R4 and runs no openEHR CDR.

`ferrobridge etl fhir` loads FHIR R4 resources into the CDM through the R4
maps of the HL7 FHIR to OMOP Implementation Guide 2.0.0
(<https://hl7.org/fhir/uv/omop/2.0.0/>), run on the bridge's FHIR Mapping
Language engine. No openEHR composition is built on this route. The CDM side
works as [The OMOP ETL](omop-etl.md) describes.

## Loading the value maps

The value package is `terminology/omop-values/` in the repository. Pack it from
the FerroBRIDGE release you run, then load it into the terminology server
beside HL7 Terminology (`hl7.terminology`):

```sh
scripts/terminology/pack-values.sh omop-values /tmp/omop-values
# /tmp/omop-values/package/ and /tmp/omop-values/eu.ferrobridge.omop.values-0.2.0.tgz
```

For FerroTERM, name the `package/` directory in `terminology.code_systems` of
FerroTERM's own configuration file. `etl fhir` asks the server for a code of
each map before it reaches the database, and stops when one is not answered.

## Running a load

`ferrobridge etl fhir PATH...` reads Bundles, single resources and NDJSON files of
resources (the FHIR Bulk Data format) and runs each resource, a Bundle's
entries one by one, through the guide's maps for its type. Several files are one
input. Name all files of one export together, so a medication statement finds its
`Medication`:

```sh
ferrobridge etl fhir export/*.ndjson
```

FerroBRIDGE corrects some of the maps and adds what they leave out.
[Departures from the FHIR to OMOP guide](omop-fhir-departures.md) lists each change with
its reason, and the tables a load fills.

The maps are:

| FHIR R4 resource | Map | CDM table |
|---|---|---|
| `Patient` | `PersonMapV4` | `PERSON` |
| `Encounter` | `EncounterVisitV4` | `VISIT_OCCURRENCE` |
| `Condition` | `ConditionMapV4` | `CONDITION_OCCURRENCE` |
| `Procedure` | `ProcedureV4` | `PROCEDURE_OCCURRENCE` |
| `Immunization` | `ImmunizationMapV4` | `DRUG_EXPOSURE` |
| `MedicationStatement` | `medicationV4` | `DRUG_EXPOSURE` |
| `AllergyIntolerance` | `AllergyV4` | `OBSERVATION` |
| `Observation` | `MeasurementV4`, `SimpleVitalSignsMapV4`, `BloodPressureVitalSignsMapV4` | `MEASUREMENT` |
| `Observation` | `ObservationV4` | `OBSERVATION` |

The job reads the maps, the guide's logical models and its ConceptMaps from the
directory `[mappings] fhir_omop` names, which holds the patched copy of the guide
`scripts/vendor/apply-patches.sh --into DIR fhir-omop-ig` writes. It reads
`[etl]` and `[cdm]` for the database and the vocabulary, and `[terminology]`
for the value sets; it needs no `[cdr]`.

Name the source and set the time zone first, since the job refuses to start without
them:

```toml
[etl]
source = "clinic-a"
time_zone = "Europe/Amsterdam"
```

`source` is your name for the system the resources come from. Two systems can both
hold a `Patient/1` that names different people, so the name is part of the key of every
row. Keep it the same for every load of one system: under another name, the same
resources are loaded a second time. To bring several systems together in one
database, run the job once for each with its own `source`. A person two systems both
know stays two persons, since nothing in the data says for certain that they are one.

A CDM `datetime` carries no zone, so one database holds one. Every time in your
data is converted to it, and the date beside it is the day in that zone: a visit
that starts at `2026-04-01T22:30:00Z` starts on 2 April at 00:30 in Amsterdam. A
date with no time stays as it is. The zone is recorded with the first load, and a
later load in another zone is refused. A local zone repeats one hour each autumn,
when summer time ends, so two events an hour apart can carry the same time.
Choose `UTC` when that order matters more to you than the local day.

### Your code systems

A code in FHIR names its system by an address, and OHDSI names a vocabulary by
an id. Nobody publishes which address belongs to which id, so you state it:

```toml
[etl.code_systems]
"https://example.org/fhir/CodeSystem/example" = ["EXAMPLE"]
"https://example.org/fhir/CodeSystem/local" = []
```

- **On the left:** the address your data uses in `Coding.system`, and in
  `Quantity.system` for a unit.
- **On the right:** the `vocabulary_id` as your `VOCABULARY` table writes it.
  Name two when one address covers both. An empty list says that OHDSI has no
  vocabulary for the system.

You find the address of a vocabulary on FHIR's page
[Code systems](https://hl7.org/fhir/R4/terminologies-systems.html), at
[HL7 Terminology](https://terminology.hl7.org/external_code_systems.html), or
with the organisation that owns it.

Four systems need no line when your vocabulary holds them: SNOMED CT, LOINC,
RxNorm and CVX. The guide's ConceptMaps name the OMOP concept of some of their
codes. When your `CONCEPT` table holds that concept under the same code, its
vocabulary is the vocabulary of the system. The job works this out on every run.
When you state another vocabulary than your table shows, yours is used and the
log names both.

**State the system of your units too.** Without it no measurement gets a
`unit_concept_id`.

The run report counts the codes of every system without a vocabulary. It names
the system when you, the guide or your terminology server know it. Any other text
is counted as "other code system" and never shown, since a sender can type
anything there.

### What is written

- **Concepts.** Every `*_concept_id` is the answer of the OHDSI vocabulary
  loaded into the CDM database for the code and system the resource carries,
  whatever the date of the row. Which vocabulary a code system is looked up in,
  you state ([Your code systems](#your-code-systems)). A code of any other
  system, or of none, writes concept 0 with its source value, and the run report
  counts it by code system.
- **Several codings.** All codings of an element count, whatever their order:
  a condition coded in SNOMED CT and in your own system gets the SNOMED CT
  concept. When SNOMED CT and ICD-10 name different concepts, SNOMED CT
  decides; RxNorm decides for drugs and LOINC for measurements. After that the
  more specific code of one system wins, then the coding marked
  `userSelected`. Codings that still differ refuse the resource. The source value holds the code the concept came from, and your own
  code when no coding has a concept.
- **Text with no code.** A diagnosis, procedure, test, vaccine or medicine given as
  text alone gets concept 0, and the text is its source value, cut at 50
  characters. The run report counts these rows. An allergy keeps the text of its
  substance the same way.
- **Results below or above a limit.** "< 5 mg/L" is never written as 5. In
  `MEASUREMENT` the number stands beside its operator in `operator_concept_id`, so read
  that column before you average. The run report counts an operator your vocabulary
  lacks. `OBSERVATION` has no operator column: there the value is the text `<5` in
  `value_as_string`, and `value_as_number` is empty.
- **Long text results.** A text result that does not fit its column goes whole to a
  `NOTE` row of the same person, visit and time, and the value column stays
  empty. No result is ever cut. The note names its row in
  `note_event_id` when the vocabulary you loaded holds the vocabulary `CDM`, which
  Athena offers among the others. The run report counts the notes, and those that
  could not name their row.
- **Medicines by reference.** A medication statement that points to a `Medication`
  gets that medicine's code. When the `Medication` is not in the input, the
  statement is refused and counted.
- **Value sets.** The terminology server translates the gender, the encounter
  class, the admit source, the discharge disposition, the immunization route
  and origin, the allergy category and the clinical status, through the value
  package below. A code the package does not hold, or whose concept your
  vocabulary release does not hold as Standard, writes concept 0.
  The end of the run report lists those codes with their count, one line per
  value set, so you see what was not mapped. A text the terminology
  server does not know as a code is counted as "not a known code" and never
  shown. When the server stops answering
  during a load, the load stops; run it again over the same input to finish
  it, and the rows are those of one load.
- **Race and ethnicity.** The job reads the US Core extensions for race and
  ethnicity. One value goes to the person. Several races give the person the
  concept "More than one race" and an `OBSERVATION` row for each race, dated by the
  patient's last visit. Load the encounters in the same command as the patients:
  without a visit these rows are left out, and the run report counts them.
  "Unknown" and "declined to answer" get concept 0 and keep their source value. The
  extensions of other countries are not read.
- **Identity.** Each row is keyed by its resource's type and id, so running
  the job again over the same input writes the same rows under the same ids,
  and a resource whose `meta.versionId` moves replaces its rows. A
  `person_id` names the `PERSON` row of the `Patient` the resource names, and
  a `visit_occurrence_id` the visit row of the `Encounter`. The job loads the
  `Patient` resources first and the `Encounter` resources next; a resource
  whose patient or encounter is not in the load is refused. A performer gets
  a `PROVIDER` row of its own, holding only its source and its id.
- **Record numbers stay out.** The business identifiers of a resource, a medical
  record number for one, name no key and stand in no column, as the guide
  requires.
- **Ends your data leaves out.** The CDM requires an end date for a visit and for a
  medication. A patient still admitted and a medication still taken are written
  up to the day of the extract, and the visit gets the type concept 32220
  ("Still patient"). Any other visit with no end ends when it starts. A
  medication statement ends after the duration its dosage states, or on its
  one day. The run report counts these ends by rule, and `verbatim_end_date`
  holds only an end your data states. Load a newer export and the same row gets
  its new end. When you load an older export, name its day, since the job takes
  today otherwise:

  ```sh
  ferrobridge etl fhir --extracted 2026-11-30 export.ndjson
  ```

- **Only what happened.** The status of a resource decides whether it reaches
  a map, as the guide's "Status and Intent Elements in FHIR Resources" lists
  them: a completed `Procedure` or `Immunization`, an active or completed
  `MedicationStatement`, a final, amended or corrected `Observation` whose
  value is not absent, an `Encounter` that has begun, a confirmed `Condition`
  and an `AllergyIntolerance` that is neither refuted nor entered in error.
  A `Condition` or `AllergyIntolerance` with no `verificationStatus` is
  loaded. The rules are fixed. Every other resource is counted under
  `excluded` by type and reason, and when an earlier version of it was
  loaded, its rows are removed. A resource with a `modifierExtension` or
  `implicitRules` the bridge does not know is refused.
- **The concept decides the table.** A procedure code that is a measurement in
  the OHDSI vocabulary is written to `MEASUREMENT`, and an ICD-10 code for a
  finding or a circumstance often to `OBSERVATION`. The run report counts the
  rows that moved and every column their new table has no place for, such as the
  status of a condition.
- **Only the patient.** An observation about a foetus, a donor or a relative
  (`Observation.focus`), and a resource whose subject is a group, a device or a
  location, is excluded and counted by reason. A component whose value is absent for a
  stated reason writes no row, and is counted too.
- **The wrong row is never written.** A vaccine dose marked as subpotent and a
  patient record that another one replaces are refused. The run report counts
  them by resource type and reason, and lists each one.
- **Deaths.** A patient with a date of death gets a `DEATH` row. A death known by
  its month or year is written on the last day of it, as THEMIS asks. A patient
  marked as deceased with no date gets no row, since the CDM requires the date. The
  run report counts both. When a newer version of the record states no death, the
  row goes.
- **Records no longer in use.** A patient record marked as not active is loaded like
  any other and counted in the run report, so you can decide what to do with it.
- **Conditions and allergies that are over.** A condition keeps its row and its
  status. When it is resolved, inactive or in remission and your data states no end
  date, the run report counts it, because an analysis reads it as ongoing. An allergy
  keeps its status in `qualifier_source_value`: filter on it before you count active
  allergies.
- **What the load was made with.** The run report names the FerroBRIDGE version, the
  CDM version, the release of the OHDSI vocabulary and the guide's version, with the
  time the run started. The run history keeps them, so you can tell later why two
  loads of one export gave different concepts.
- **Nothing disappears.** A resource no map of the guide reads
  (`MedicationRequest` and `DiagnosticReport` among them), one for which no
  map writes a row, one a map or the writer refuses, and one with no id or
  no subject are each counted and listed in the run report's `resources`
  line. A row without a start date the CDM requires is refused, never filled in.
- **Every row names its resource.** The bridge schema's `resource_origin`
  table ties each resource to its type, id and `meta.versionId`, and through
  the natural-key side table each CDM row to that resource. To find where a
  row came from, or every row a resource became:

  ```sql
  SELECT o.resource_type, o.resource_id, o.resource_version
  FROM ferrobridge.record r
  JOIN ferrobridge.resource_origin o USING (versioned_object_uid)
  WHERE r.cdm_table = 'condition_occurrence' AND r.surrogate_id = 1;

  SELECT r.cdm_table, r.surrogate_id
  FROM ferrobridge.resource_origin o
  JOIN ferrobridge.record r USING (versioned_object_uid)
  WHERE o.resource_type = 'Condition' AND o.resource_id = 'c-1';
  ```

## Resources that are refused

A load that refuses a resource goes on with the others. Each refused resource is in
three places, named by its `type/id`, or by its place in the input when it has no id:

- in the report the command prints, with the reason and the counts by type;
- on the run's page in the operator console;
- in the [failures queue](../operate/operator-console.md), with `[state]` configured,
  where you can assign, note or dismiss it.

A retry cannot read a file again. Correct the resource at its source, or fix the
mapping, and load the file again: a load that takes the resource resolves its
failure. A load that was not given the resource leaves the failure open.

The last line on standard error says how many were read and refused, with no id, so a
scheduled load shows it without its report:

```text
ferrobridge: run 5b0c2e94-6d5e-4f3a-9a51-2f0f7c1d8e11 finished; resources: 120 read, 3 refused; refusals in the report: 3
```

The exit code is 0 when the load finished, also when it refused resources, and 1 when
something stopped it.

A resource id may point at a person, so the server's log never names one. The
report on standard output does name it: keep that output where you keep patient data.

## What this route does not do yet

Check these limits against your own data before you use the load for real
work. Unless it says otherwise, each one leaves data out and says so in the run
report:

- **An end that is over but not stated.** A finished admission and a completed
  medication with no end are refused, since nothing says on which day they ended.
- **One person in several sources.** A person two sources both know is loaded as two
  persons. The run report does not say so.
- **Two routes in one database.** `ferrobridge etl run`, the load from an
  openEHR CDR, writes in the same zone, but it knows its persons by their EHR and
  this job by their `Patient`. A person both routes load becomes two persons, and
  this one is not in the run report. Do not fill one database from both routes.
- **Uncertain diagnoses.** A provisional, differential or refuted condition is
  excluded, since the guide publishes no map for it.
