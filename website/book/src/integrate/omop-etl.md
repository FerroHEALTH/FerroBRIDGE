<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The OMOP ETL

**Audience:** integrators and data stewards who load an OMOP CDM from an
openEHR CDR.

The OMOP side of FerroBRIDGE turns openEHR content into rows in an OMOP Common
Data Model v5.4 database, driven by OMOCL mapping files. OMOP is a relational
analytics schema, so the deliverable is populated tables. `ferrobridge cdm
init` creates the tables and `ferrobridge etl run` maps each composition with the
shipped OMOCL sets, the files in `[mappings] omocl` and, when the operator API is on with `[state]`, the
OMOCL files of the console's running revision. A provisioned file owns a path
that the console or a shipped set also holds, and two files that define the same mapping refuse the
run.

The published OMOCL library comes with FerroBRIDGE. The vocabulary is a licensed
download, which you bring.

Two tasks have pages of their own: [loading FHIR into the CDM with no
CDR](omop-fhir-load.md), and [checking the CDM](omop-quality.md) with the
Data Quality Dashboard and the vocabulary check of OMOCL files.

<!-- toc -->

## A first load, step by step

Six steps take the compositions of your CDR into an OMOP database of your own.
You need Docker, the `compose.yaml` of a
[release](https://github.com/FerroHEALTH/FerroBRIDGE/releases) in an empty
folder, and what this table names.

| You bring | Where it comes from | Where it goes |
|---|---|---|
| The address and sign-in of your CDR | your CDR's administrator; the rights are on [The rights FerroBRIDGE needs in the CDR](../operate/cdr-rights.md) | `FERROBRIDGE__CDR__ENDPOINT__URL` and the credentials beside it, in `.env` |
| The OHDSI vocabulary | a download from [Athena](https://athena.ohdsi.org), unpacked. Select the vocabularies your records are coded in, such as LOINC, SNOMED, UCUM and ICD10, and keep the ones Athena selects itself. Some need a licence | the folder `FERROBRIDGE_VOCAB_DIR` names |
| The time zone of your records | you decide it once: one database holds one zone | `[etl] time_zone` |
| A year of birth and a sex per person | an `openEHR-EHR-ADMIN_ENTRY.person_data.v0` in each record. A person without one is not loaded, or gets a placeholder: see [The PERSON row](#the-person-row) | `[cdm] person_policy` |
| OMOCL files, only for archetypes the library lacks | you write them; the published library [comes with FerroBRIDGE](#the-omocl-files) | `[mappings] omocl` |
| A visit query, if you want visits | an AQL query of your own, with the visit concepts of your site | [`[etl.visits]`](../operate/configuration.md#etlvisits) |

**1. Name your CDR** in a file `.env`. This is a sign-in with a password; every
other form is on [Configuring the server](../operate/configuration.md):

```text
FERROBRIDGE__CDR__ENDPOINT__URL=https://cdr.example.org/openehr/v1
FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__USER=ferrobridge
FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__PASSWORD_FILE=/run/secrets/cdr_password
FERROBRIDGE_VOCAB_DIR=/srv/athena/download
```

**2. Make the secrets.** `$CDR_PASSWORD` is the password of that user:

```sh
{{#include ../../../../scripts/quickstart/omop.sh:secrets}}
```

**3. Say what to load.** Change the time zone to your own:

```sh
{{#include ../../../../scripts/quickstart/omop.sh:settings}}
```

**4. Make the database** and load the vocabulary:

```sh
{{#include ../../../../scripts/quickstart/omop.sh:database}}
```

**5. Load:**

```sh
{{#include ../../../../scripts/quickstart/omop.sh:load}}
```

The job prints what it read, wrote and refused. When it opens with `NOTHING WAS
WRITTEN.`, none of your records says when its person was born. To look at the
rows all the same, let it write placeholder persons:

```sh
{{#include ../../../../scripts/quickstart/omop.sh:placeholders}}
```

**6. Look at the rows:**

```sh
{{#include ../../../../scripts/quickstart/omop.sh:look}}
```

Run step 5 again whenever you like: a run replaces its rows and never doubles
them. The family demo runs these same steps against FerroEHR before every
release, with a made-up vocabulary in place of the licensed one.

## The OMOCL files

FerroBRIDGE comes with the published
[OMOCL library](https://github.com/SevKohler/OMOCL) of Severin Kohler and
contributors, under the Apache License 2.0, unchanged and at the commit
[`PROVENANCE.md`](https://github.com/FerroHEALTH/FerroBRIDGE/blob/main/docs/specs/omocl/PROVENANCE.md)
names. The load uses it by itself, so you name no file. `[mappings]
shipped_omocl` names the sets to run:

| Set | What it holds |
|---|---|
| `library` | the published library: 196 files, each for one archetype |
| `kds-person` | the persons of the German KDS template `KDS_Person`, whose sex the published file does not read. Name it after `library` |

Files of your own go in the directory `[mappings] omocl` names. They run beside
the sets you name:

```toml
[mappings]
shipped_omocl = ["library", "kds-person"]
omocl = "/etc/ferrobridge/omocl"
```

A file of yours at the same path below its directory, such as
`medical_data/cluster/Specimen_v1.yml`, takes the place of the shipped one. Two
files for one archetype at two paths refuse the run.

Eight published files do not run, because a value would be lost or read wrong:

| File | Why |
|---|---|
| `Esas_r_v1`, `Nine_hole_peg_test_v1`, `Paced_auditory_serial_addition_test_v1`, `Urinalysis_v1` | they write a `qualifier`, and `MEASUREMENT` has no such column |
| `Demo_v1`, `Medication_screening_v1` | one path is not an openEHR path |
| `Inspired_oxygen_v1` | one column names no source for its value |
| `Menstrual_diary_v1` | one key stands five times, with five values |

An archetype with no file writes no row.


## A batch job, not a listener

The ETL runs as a job over AQL. It queries the CDR with `POST /query/aql`,
converts each EHR's compositions through the loaded OMOCL files, and writes
typed CDM rows. It pulls; the CDR does not push.

That follows from the specification surface rather than from taste: change
notification is not part of openEHR ITS-REST 1.1.0, so there is nothing
conformant to subscribe to. The [incremental load](#the-incremental-load)
follows the [change feed](change-feed.md), which is a FerroBRIDGE
extension, and the batch path stays the conformant baseline.

## The tables in play

PERSON, OBSERVATION_PERIOD, VISIT_OCCURRENCE, VISIT_DETAIL,
CONDITION_OCCURRENCE, DRUG_EXPOSURE, PROCEDURE_OCCURRENCE, DEVICE_EXPOSURE,
MEASUREMENT, OBSERVATION, DEATH, SPECIMEN, FACT_RELATIONSHIP, NOTE, and
NOTE_NLP, beside the vocabulary tables.

Some of those come from mappings and some are derived. PERSON rows come per
EHR ([The PERSON row](#the-person-row)). VISIT_OCCURRENCE comes from a configured AQL query, checked when the
configuration loads, grouped by `ehr_id` and source. OBSERVATION_PERIOD is
derived from the first and last clinical event per person, and the ERA tables
run the SQL the CDM publishes. The CDM leaves each of these to the ETL's
discretion, so each is labelled as FerroBRIDGE's own.

An OMOCL record names its target table in `type`. The CDM says the domain of
the resolved standard concept decides the table, so FerroBRIDGE validates the
two against each other: a literal concept whose domain disagrees with `type`
refuses the mapping at load, and a resolved concept whose domain disagrees
refuses the record. A row is never moved to a table the mapping did not name.
A source code the vocabulary maps to several standard concepts in the record's
domain writes one row per concept, each with the same source value and source
concept, as the CDM conventions ask.

## The row types are generated

The CDM v5.4 row types are generated from the OHDSI `CommonDataModel` field
definitions, which publish the model in machine-readable form. The PostgreSQL
DDL is not regenerated: OHDSI renders it through a dialect layer that sits
outside those definitions, so the rendered files are vendored verbatim and
applied by `ferrobridge cdm init`, and a test asserts the generated columns
equal the DDL's. Nothing hand-transcribes a column list. The foreign keys of
OHDSI's constraints file are applied only by `cdm init --with-constraints`,
which PostgreSQL refuses at the pinned OHDSI tag; see
[What `cdm init` does](../operate/configuration.md#what-cdm-init-does).

Both clients the ETL opens to the CDM database, the concept resolver and the
writer, connect over the TLS the `sslmode` of `[cdm] url` names: `disable`,
`require`, `verify-ca` or `verify-full`, with the CA file the URL names in
`sslrootcert`.
The URL must name one, and a database host on the network takes
`verify-full` alone; see [Configuring the server](../operate/configuration.md#cdm).

## Concept resolution is SQL, not terminology

A source code becomes a `concept_id` through the locally loaded OHDSI
vocabulary: the CONCEPT table, the `standard_concept` flag, the domain, and the
CONCEPT_RELATIONSHIP "Maps to" traversal. This is SQL over the vocabulary
tables in the same database as the CDM rows. It never goes to the FHIR
terminology server, which is a different component serving the FHIR side.

The lookup requires a valid standard concept, or a "Maps to" that still holds
(`invalid_reason` empty). The date of the record does not matter, so a diagnosis
of 1965 keeps its concept, and a retired source code keeps its mapping. Only when
a vocabulary gave one code to two concepts over time does the record date choose
the one in force. The order is deterministic, and an ambiguous
match is an error rather than the first row. An unmapped code lands as
`concept_id = 0` with the source value kept in its source column and is counted
in the run report. The CDM defines `0` as "no matching concept", and keeping
the source value is what makes the gap auditable later.

Each composition's rows are written together or not at all, through binary
`COPY`, and a re-run of the same input replaces its rows rather than adding
duplicates.

## Keys, re-runs and watermarks

Every CDM v5.4 primary key is a 32-bit `integer`, so the bridge assigns ids
from one PostgreSQL sequence per table, kept in a schema of its own beside the
CDM (`[cdm] bridge_schema`, `ferrobridge` by default). A side table there maps
each row's natural key (the EHR, the versioned composition, the archetype root,
the occurrence, and the mapping entry that wrote it) to its id, so a later
version of a composition keeps the ids of the rows it still has and deletes
the ones it no longer has. One
`ehr_id` is one `PERSON`; the bridge does not reconcile a person across EHRs.
An exhausted sequence refuses the composition with a typed error.

The `PERSON` row belongs to the person, not to the composition whose mapping
wrote it. Every clinical table names its person through a `person_id` foreign
key to `PERSON` (CDM v5.4), so when a later version of that composition no
longer writes the person, or the composition is removed, the `PERSON` row
stays while any row of the person remains. It goes only when no composition
writes it and no row of the person is left; the person map keeps the EHR's
`person_id`, so a later row of the EHR takes the same id. The newest version
that writes the `PERSON` row rewrites its columns. This is FerroBRIDGE's own
design.

## The PERSON row

Every clinical table names its person through `person_id`, a required
foreign key to `PERSON` (CDM v5.4), so every `person_id` a run writes names a
`PERSON` row. Its columns come from the first of these that applies:

1. A `PERSON` row an OMOCL mapping writes. The OMOCL corpus maps the
   `openEHR-EHR-ADMIN_ENTRY.person_data.v0` archetype to `PERSON`
   (`person_data/person_data_v0.yml`); when one of the person's compositions
   carries it, its row replaces whatever row the person held, keeping the
   `person_id`. Several compositions of one EHR may write it; the one
   committed last rewrites the columns, and the row stays while any of them
   or any row of the person remains.
   The corpus file reads gender at `items[at0019]` of
   `openEHR-EHR-EVALUATION.gender.v1`, a node the KDS person template
   (`KDS_Person`) does not carry, so on KDS data every person takes
   `gender_concept_id` 0. For KDS data, name the set `kds-person` after `library`
   ([The OMOCL files](#the-omocl-files)): it reads the administrative gender at
   `items[at0022]`, resolves its code through the loaded vocabulary and keeps
   the code in `gender_source_value`.
2. Otherwise, `[cdm] person_policy`:
   - `existing`, the default, refuses every row whose EHR has no `PERSON`
     row: the composition is rolled back and counted in the run report, so
     the person contributes no data. A composition the query answers before the one
     that writes the `PERSON` row waits for it: the run reads it again after all
     others, so a first load can take up to twice as long. The visits of the person are
     written then too. A visit whose person
     has no row at the end of the run is not written, and the report lists it.
   - `create_on_first_sight` writes a placeholder row the first time a row or
     a visit names the EHR: `gender_concept_id`, `race_concept_id` and
     `ethnicity_concept_id` 0 (the CDM's concept for "no matching concept"),
     `year_of_birth` 0, and `person_source_value` the `ehr_id` when it fits
     the column's 50 characters.

The CDM requires `year_of_birth`, and its ETL convention reads "If no year of
birth is available all the person's data should be dropped from the CDM
instance" (`OMOP_CDMv5.4_Field_Level.csv`, `person.year_of_birth`).
`existing` follows that convention, which is why it is the default.
`create_on_first_sight` departs from it, so set it only when you want the
clinical rows of persons with no demographic source and accept rows the CDM
would drop. The placeholder's 0 is a value no person was born in: a year
taken from the person's first event would look real and corrupt every age
computed from it, while 0 fails the Data Quality Dashboard's plausible-value
check for `year_of_birth`, so every placeholder shows up there. The run report
prints the `PERSON` rows and the placeholders among them (`persons` in the
JSON).

Each committed composition leaves a watermark naming the version written.
`ferrobridge etl run --resume` skips every composition whose watermark names
the version the query answers and runs the rest, so a run that stopped part
way through continues exactly. A composition the mapper or the database
refuses is rolled back, counted in the run report with the reason, and the
run goes on.

The run report counts, per mapping and in total, the rows written per table,
the `concept_id = 0` assignments, the `FACT_RELATIONSHIP` rows written with
`relationship_concept_id = 0`, the source fields no mapping wrote, and every
refused record with its table, column and openEHR element. It also counts the
deletion checks below and lists each composition they removed, kept or could
not find, by its versioned object id, never with a clinical value. `etl run`
prints it as text and as JSON.

### The run history

Each run of `etl run` or `etl fhir` is in the run table of the bridge schema
(`[cdm] bridge_schema`) from its start, and keeps its report there once it finished,
so `ferrobridge serve` can show it: the operator API
answers them at [`GET /operator/etl/runs`](../operate/operator-api.md#get-operatoretlruns),
and the operator console lists them on the OMOP ETL page's Runs tab. A
bridge schema an earlier release created gets this release's run table from
`ferrobridge cdm init`, which keeps the runs it holds. Until then no run starts,
since a run that cannot be recorded would go on unseen.

A run ends in one of three ways:

- **Finished.** Its report is whole. The last line on standard error says how many
  compositions it read and refused. The exit code is 0, also when it refused some.
- **Broken off.** Something stopped it, and the history names what: the CDR, the
  OMOP database, the terminology server, the settings, the closing checks, or
  another replica that took over. The log has the reason. What the run committed
  before stays, and its counts are not known.
- **Never ended.** Its process died and recorded no end.

After the last two, start a full run: it reads everything again. When only the final
record is refused, the job still prints its report and then exits with the
refusal, so the load it committed is never hidden. No specification governs
the history: it is FerroBRIDGE's own design.

## Deleted compositions

A deletion in openEHR is a new version whose data is Void (openEHR RM Common
1.1.0 §6.2.5), so the `LATEST_VERSION` query stops answering a deleted
composition and the run never reads it again. ITS-REST 1.1.0 has no change
feed, so after the compositions a full run checks every composition an
earlier run committed and this run's query did not answer. For each batch of
up to 100 it first asks one AQL query which of them still has a composition
at its latest version, selecting only their versioned object ids
(`vo/uid/value MATCHES {$vo_0, ...}`, each id bound as a parameter). A
composition that query answers is extant and is not read. Each one it does
not answer is read with `GET /ehr/{ehr_id}/composition/{versioned_object_uid}`,
which answers a deletion with no body, and the run acts on the answer:

| Answer | Meaning (`composition_get`) | What the run does |
|---|---|---|
| `204` | the composition is deleted | removes its rows, its `FACT_RELATIONSHIP` links and its watermark in one transaction (under `deletions = "remove"`), or lists it and keeps them (under `deletions = "report"`) |
| `200` | the composition exists, though the existence query did not answer it | keeps the rows and lists it as extant but unqueried, a disagreement to look into, never a deletion |
| `404` | the CDR knows no such EHR or composition | keeps the rows and lists it, because no deletion is confirmed |
| anything else | no documented answer | ends the run with an error naming the composition |

A composition missing from the query because the query changed is never
removed: only the CDR's `204` removes rows. The EHR keeps its `person_id`.
The checks run in batches of `page_size` watermarks, the reads eight in flight, and
a removal takes the same per-composition lock a commit takes. The derived
tables are rebuilt after the removals, so the observation period and the eras
of the person no longer count the deleted rows, and the visits come from the
visit query, which no longer reads the deleted composition's context. A
visit the visit query no longer answers at all is removed after the
removals, so the observation period shrinks with it ([The visits the query
no longer answers](#the-visits-the-query-no-longer-answers)). A second run finds no watermark left for the composition and changes nothing.

The CDM defines no deletion, so the removal is FerroBRIDGE's own design.
With `--since`, the query answers only the changed compositions, so the run
checks none and the report says the sweep was skipped (`deletions.mode` is
`skipped_incremental`). Run without `--since` from time to time, or keep the
CDM current with `[omop_incremental]`, which removes a deletion when the change
feed names it.

## The derived tables

`OBSERVATION_PERIOD` spans the first to the last clinical event of each
person, one period per person. The CDM's EHR guidance suggests more (an end
60 days after the last event, gaps from a persistence window); FerroBRIDGE
applies none of it, and says so.

`CONDITION_ERA` and `DRUG_ERA` run the two scripts on the CDM's SQL scripts
page. The page publishes them in OHDSI SQL for SqlRender, which PostgreSQL does
not run, so the bridge carries their PostgreSQL form, changed only in dialect,
and a test fails when the published scripts change. The drug era script reads
ingredients of the `RxNorm` vocabulary only, as published.

`VISIT_OCCURRENCE` comes from the `[etl.visits]` query, grouped by EHR and
source, from the earliest start to the latest end. The CDM `datetime` has no
zone, so every date and time is written in the one zone `[etl] time_zone` names,
those of the visits and those a mapping reads from a composition. A time with an
offset is converted to it. A time with no offset, which openEHR allows, is taken
as the clock of that zone, and a date alone stays as it is. The zone is recorded,
and a run in another zone is refused. A database filled by an earlier release
recorded none: make the CDM and its bridge schema again. The visit concept
and the visit type concept are configuration with no default.

## The visits the query no longer answers

Each run writes the visits the `[etl.visits]` query answers before the
compositions, and those of a person whose `PERSON` row the run still has to write
right after that row. After the compositions and the deletion check, and before the
derived tables, it removes every visit an earlier run wrote that the query no
longer answers, with the bridge's record of its key, unless a CDM row still
names it through `visit_occurrence_id`. Such a visit stays, counted in the
run report as unanswered and kept, so no row names a missing visit; once the
rows that name it are written again without it, a later run removes it.

The visit query is never bound to `--since`, so its answer holds every visit
the deployment derives, and only a visit the whole query no longer answers is
a candidate. A visit query that names `$since` refuses the start, since the
parameter would reach the CDR unbound. A run whose visit query refused a row removes no visit, because
the refused row may belong to a visit the query did answer. This is
FerroBRIDGE's own design.

## Tying a composition to its visit

The CDM asks every clinical event to carry its visit where one exists, and
leaves the tie to the ETL. No specification governs the rule below: it is
FerroBRIDGE's own design.

- A composition belongs to the visit of its own EHR whose window, from the
  visit's start to its end, contains the composition's `context/start_time`.
  Both bounds are inclusive.
- A composition without a context, a persistent one, is tied by the first date
  its mapping resolved on its first row, with that row's time when it has one.
- When several visits contain the moment, the visit whose source (the
  `visit_source` the `[etl.visits]` query selects) equals the name of the
  composition's `context/health_care_facility` wins. When no source matches,
  or no facility is recorded, the bridge does not guess: the composition's
  rows carry no visit.
- A composition inside no visit window carries no visit either.
- Times are compared to the second in the zone of `[etl] time_zone`, the same
  reading the visits get. Where one side carries a date
  and no time, the two dates are compared.

The run report counts the committed compositions tied to a visit, those
inside no visit, and those inside several that the facility did not decide.
A run without `[etl.visits]` ties nothing and counts nothing.

## What is left out

An OMOP row says that something happened to the person it names. An entry that says
something else writes no row, and the run report counts it under `left_out` by reason:

- An entry about someone else, such as a foetus, a donor or a relative
  (`ENTRY.subject`).
- A composition that is a [draft](fhir-facade.md#drafts) with no finished version
  below it. It is counted once, as a whole. When a finished version stands below
  the draft, that version is loaded. Rows an earlier release loaded from a draft go
  under `[etl] deletions`.
- A composition marked `inactive`, so [no longer valid for use](fhir-facade.md#drafts). It is
  counted once, as a whole and apart from the drafts, and no older version is loaded in its place. Rows
  that were loaded from it go under `[etl] deletions`. What happened to the person did happen, so a
  cohort can miss it: `left_out` says how many there are.
- A value that summarises an interval: a mean, a median, a total or a change. A
  minimum, maximum or mode did occur, so it is written with its day when the interval
  lies in one day, and left out otherwise.
- An action that was not performed (planned, scheduled, postponed or cancelled), that
  expired, or that records a stop (suspended or aborted). If your system records only
  the stop, the start is lost with it: check that count against your data.
- A laboratory result that is not final: Registered, Partial, Preliminary, Cancelled or
  Entered in error (`CLUSTER.laboratory_test_analyte.v1`, Result status). So is each
  result of a report that was entered in error or of a test that was cancelled
  (`OBSERVATION.laboratory_test_result.v1`, Overall test status), also one that says itself
  that it is final. A laboratory that cancels the rest of a test after it measured one result
  has to send the status per result (HL7 v2 OBX-11 `X`), and not that of the whole test.
- A laboratory result that nothing says is final. Its own Result status counts, and where
  it states none, the Overall test status of its test. Several statuses can stand beside
  each other: one finished status (Final, Corrected, Amended or Appended) is enough, and one
  that is not finished decides against it. A status in words or with a code of your own
  decides nothing, so a result with nothing else is left out. A row reads as final, and no
  CDM column says otherwise. If your system leaves the status out in both places or writes
  its own, have it write a code of the archetype, and run the whole ETL again, without
  `--resume` and `--since`: both pass over what did not change.

An action in the state active counts as performed. That is a limit of what the state can
say: a step such as a review also leaves an action active, and each archetype gives its
steps codes of its own, so the state does not tell a dose given from a review done.

## Results below or above a limit

A `DV_QUANTITY` or `DV_COUNT` can be bounded: "< 5 mg/L" holds 5 with the
`magnitude_status` `<`. It is never written as an exact 5.

| Target | What is written |
|---|---|
| `MEASUREMENT` | the number, and its operator in `operator_concept_id`, whether or not the mapping names that key; `~` writes concept 0 |
| `OBSERVATION`, which has no operator column | the text `<5` in `value_as_string`, and no number |
| Any other numeric column, such as a drug quantity | nothing: the record is refused and listed in the run report |

`value_source_value` holds the number with its bound. Read `operator_concept_id` before
you average `value_as_number`.

A date the record marks as approximate (`~`) is written as the date it names, since no
CDM column can say otherwise. The run report counts it among the source fields no
mapping wrote, by its `magnitude_status`.

## The DEATH row

The OMOCL `Death` target writes DEATH, which the CDM gives no key of its own:
a person has at most one DEATH row, identified by `person_id`. When several
compositions of a person write one, the composition committed last gives the
row its columns. When that composition is removed, or a new version of it no
longer writes a death, the newest of the remaining writers rewrites the row,
and the row goes when none remains. This rule is FerroBRIDGE's own design:
the CDM leaves the choice among several death records to the ETL.

## Providers and visit details

An OMOCL mapping may write `provider_id` (under `ConditionOccurrence` and
`DrugExposure`) and `visit_detail_id` (under `ConditionOccurrence` and
`DeviceExposure`). The CDM keys PROVIDER and VISIT_DETAIL by integers no
composition carries, so the bridge keys them by the text the mapping's path
reads. No specification governs these keys: they are FerroBRIDGE's own design.

- **A provider** is keyed by that text alone. The first composition that
  names it creates a PROVIDER row with the text in `provider_source_value`
  (when it fits the column's 50 characters), and every later row that names
  the same text refers to that row.
- **A visit detail** is keyed by the composition's visit and the text. The
  first row that names it creates a VISIT_DETAIL row inside the visit, taking
  the person, `visit_detail_concept_id`, dates and type concept from the
  visit as it stands at that moment, with the text in
  `visit_detail_source_value`. A composition tied to no visit cannot name a
  visit detail, so such a row is refused and counted in the run report.

Both rows are created in the composition's own transaction, and the bridge
schema keeps their keys in `provider` and `visit_detail`. Neither row is
removed when a composition that named it is removed, because other
compositions may still name it.

## Pseudonymisation

An OMOP database is usually handed to researchers, and the identifiers and
dates the bridge writes are personal data. With `[cdm.pseudonymisation]` set
([the section](../operate/configuration.md#cdmpseudonymisation)), the writer
transforms every row before it reaches the CDM. The CDM defines no
pseudonymisation, so what is transformed is FerroBRIDGE's own design over the
CDM field definitions:

- `person_source_value`, `provider_source_value`, `care_site_source_value`,
  `location_source_value`, `specimen_source_id`, `visit_source_value`,
  `visit_detail_source_value` and `family_source_value`, the columns the field
  definitions describe as a link back to the source, carry an HMAC-SHA-256
  pseudonym under the configured key, 40 hex characters. The placeholder
  `PERSON` row's EHR id and every derived visit's source are pseudonymised the
  same way.
- The provider's `provider_name`, `npi` and `dea`, and a location's
  `address_1`, `address_2`, `zip`, `latitude` and `longitude`, are NULL.
- With `date_shift_days = N`, every date and datetime of a person's rows moves
  by one whole number of days in `[-N, N]`, taken from the key and the
  person's EHR id. The birth year, month and day move with it when all three
  are known. Intervals within a person stay as they were, and the derived
  tables, rebuilt from the shifted rows, agree with them.

What it does not de-identify: free text (`note_text`, `value_as_string`), the
code `*_source_value` columns, a year of birth with no month or day, and the
concepts of rare conditions. The bridge schema keeps the source identifiers it
needs to replace a composition's rows. Treat the CDM as pseudonymised personal
data, and apply your own suppression where you need anonymised data.

## The composition query

The `[etl] aql` query selects each composition whole beside its `ehr_id` and
`version_uid`, aliased by those names, with an `ORDER BY` and no `LIMIT`. It
may also select the `versioned_object_uid`; when it does, the bridge checks it
against the version, and when it does not, the bridge reads it from the
`version_uid`, whose first part names the versioned object (openEHR RM
Common 1.1.0, `OBJECT_VERSION_ID`).

The bridge reads the answer page by page with the `fetch` of the query API,
and starts each page after the last row it read: the next page runs the query
with its `ORDER BY` keys compared to that row's values, so a composition
deleted during a run moves no other row out of the read. That takes a total
order. Every version committed in one contribution carries the
contribution's commit time (openEHR RM Common 1.1.0, Contributions), so two
rows can tie on the commit instant. The `ORDER BY` of both queries therefore
ends in `v/uid/value`, the uid of the `VERSION v[LATEST_VERSION]` variable,
which names one row each, and the bridge refuses to load a query whose order
ends in anything else.

`[cdr.endpoint] timeout` is two minutes at most, and a longer one stops `etl run` too, so give a slow
query a smaller `page_size`.

The bridge also refuses a query that orders by a path it does not select
under an alias, since it reads each key's value from the row, and a query
that names a parameter starting `keyset_`, which the paging binds. Order by
mandatory paths only: a row with no value in an `ORDER BY` key has no place
between two pages, so `etl run` stops on it with an error that names the key
and the version uid.

Both queries read every `COMPOSITION` below `VERSION v[LATEST_VERSION]`, and
the bridge refuses to load a query that reads one without that scope. A
deleted composition's newest version holds no data (openEHR RM Common 1.1.0
§6.2.5), so that scope leaves it out. A superseded version neither feeds a
mapping nor widens a visit, so a changed composition is written once. AQL
1.1.0 names `LATEST_VERSION` and `ALL_VERSIONS` and does not say which scope
a query without a `VERSION` gets, so the scope is written out:

```text
SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid,
       vo/uid/value AS versioned_object_uid, c AS composition,
       v/commit_audit/time_committed/value AS committed
FROM EHR e CONTAINS VERSIONED_OBJECT vo
     CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c
WHERE v/commit_audit/time_committed/value > $since
ORDER BY v/commit_audit/time_committed/value, v/uid/value
```

A CDR that does not take `VERSIONED_OBJECT` in the `FROM` runs the same query
without the `vo` step and its column; the bridge then reads the versioned
object from the `version_uid`.

The query selects the composition whole, and the mappings read its leaves.
Leave leaf paths through a repeated node, such as two values of one
`events` list, out of the `SELECT`: AQL 1.1.0 does not define which node
each of them comes from, and a CDR may pair values of two different nodes in
one row.

The bridge adds one column of its own to both queries,
`v/lifecycle_state/defining_code/code_string`, and reads from it which rows come
from a draft or from an inactive version. You do not select it yourself.

## The incremental load

`[omop_incremental]` ([configuration](../operate/configuration.md#omop_incremental))
turns on a consumer of the [change feed](change-feed.md) that keeps the CDM
database current between batch runs. It runs on either change-feed source
and commits through the same per-composition step `etl run` uses: the
template read from the CDR, the validation, the tie to a visit, the OMOCL
mapping and the one-transaction commit. For each composition an event names,
the load reads its latest version over ITS-REST 1.1.0 `GET
/ehr/{ehr_id}/versioned_composition/{versioned_object_uid}/version`:

- a finished version: the composition is committed as a batch run commits it;
- a [draft](fhir-facade.md#drafts): the finished version below it is committed,
  and with none the composition waits until its author finishes it;
- a version marked `inactive`: nothing is committed, and its rows go under `[etl] deletions`;
- a version without data: the latest version is a deletion, and the composition's rows go
  under `[etl] deletions`, as the batch run's [deletion
  sweep](#deleted-compositions) removes them;
- `404`: the CDR does not know the composition, and the CDM keeps what it
  holds.

An erasure from the reference CDR's feed removes the rows of every
composition it names, or of every composition of an erased EHR. The load
reads every visit once, on the first commit that needs them, and keeps them
across passes; after that a pass reads again only the visits of the EHRs its
events name, with the visit query narrowed to them
(`e/ehr_id/value MATCHES {$keyset_ehr_0, ...}` on the column the query
aliases `ehr_id`). Before the pass acknowledges anything it retires the
visits those EHRs no longer have and derives the observation period and the
eras again for the persons of those EHRs alone: the derivation statements of
a full rebuild run unchanged over a schema of views that shows only those
persons, created and dropped inside one transaction, and the derived rows of
every other person stay as they are. A pass that touches no person reads and
derives nothing, and a pass whose derivation fails is read again. A batch run
numbers the derived rows from one, so after an incremental pass it writes the
same derived rows under other ids. A composition the mapper or the writer
refuses is a poisoned event, parked in the [dead-letter
store](change-feed.md#poisoned-events-and-the-dead-letter-store) after
`[change_feed] max_attempts` passes; a CDR or CDM database that does not
answer is transient, and the load reconnects to the database on its next
event. When the reference CDR [removed events the load had not
read](change-feed.md#when-events-were-removed-unread), the load commits what
was committed since and checks every composition the CDM holds for a deletion.

The load ignores `[etl] aql`: it commits every composition the feed names.
A batch run after an incremental run over the same compositions writes the
same rows, which the container lane checks. The load is degraded on the
readiness page while it cannot follow, under the name `omop-incremental`,
and the console's Events page lists it beside the events lane.
