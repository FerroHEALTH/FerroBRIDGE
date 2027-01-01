<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The operator API

The operator API lets an operator console read what the bridge runs and the
mapping files it runs from, without a shell on the host. It is off by
default. No specification governs it: it is FerroBRIDGE's own design.

## Turning it on

Set `[operator] enabled = true` (or `FERROBRIDGE__OPERATOR__ENABLED=true`).
The API needs inbound authentication, so the server refuses to start when
`[operator] enabled` is true and `[auth] enabled` is false or `[auth]` holds
no `[auth.issuer.<name>]` table. The routes are
mounted under `/operator` on the server's one listener; the bridge has no
second admin listener.

```toml
[auth.issuer.clinic]
issuer = "https://auth.example.org/realms/clinic"

[operator]
enabled = true

[state]
url_file = "/run/secrets/ferrobridge_state_url"
```

## The operator scope

Every route needs a bearer access token from the configured issuer, checked
as the FHIR facade checks one, or the Basic credential of an
`[[auth.basic.users]]` user, a person. The token's `scope` claim, or the scopes
`[basic_grants]` grants the user, must carry the operator scope, `[auth] product_scope`, which is
`__ferrobridge.operator` unless you set another. SMART scopes cover FHIR
resources only, so the operator scope is FerroBRIDGE's own, in a form SMART
App Launch 2.2.0 (Scopes and Launch Context, Extensibility) gives an
extension scope: a string starting with `__` or a full URI. Any other value
refuses the start.

| Request | Answer |
|---|---|
| no credential, or one that does not hold | `401` with `WWW-Authenticate: Bearer` (`error="invalid_token"` for a bad token) |
| two credentials, or an `Authorization` value that is no credential | `400` with `WWW-Authenticate: Bearer error="invalid_request"` |
| a valid token without the operator scope | `403` with `WWW-Authenticate: Bearer error="insufficient_scope"` |
| the issuer's keys cannot be read | `503` |

Each refusal is an RFC 9457 problem details document
([Problem types](problems.md)), served as `application/problem+json`.

The operator scope also admits the operations that commit nothing to the
CDR: `POST /fhir/{type}/$validate` beside its `c` or `u` permission, and
`$tofhir` and `$toopenehr`, which need no clinical scope. A token carrying
only the operator scope can therefore dry-run a mapping and transform with
it, and can read and write no clinical record.

## `GET /operator/state`

What the running load compiled, as one JSON document:

- `contexts`: one entry per compiled FHIRconnect context with `context`,
  `file`, `template`, `profile`, `profile_version`, `resource_type`,
  `models` (each with `name`, `file` and the `extensions` applied, in the
  order they applied) and `search`, the search declaration the facade
  answers the context's searches with. A file of a [shipped
  set](configuration.md#mappings) reads `shipped/<set>/<file>`, so this says
  which sets are in use;
- `templates`: each template the contexts compiled against, with `source`
  (`directory` and its `file`, `cdr`, or `shipped` for one that comes with
  FerroBRIDGE);
- `omocl`: the OMOCL files and whether they `valid`ate; `serve` loads and
  validates them and does not run them;
- `counts` and `diagnostics`: what `ferrobridge mapping check` reports for
  the same configuration, read once at start-up.

## `GET /operator/overview`

What the console's Overview draws, as one JSON document:

- `at`: the instant the bridge read it;
- `today` and `yesterday`: the records every lane `mapped`, `refused` and
  `delivered` since the bridge's local midnight, and the day before
  (`null` when the bridge did not run through its end), with `lanes`
  giving today's counts of `fhir`, `omop`, `hl7v2` and `change-feed`;
- `hours`: the records mapped per hour for the last 24 hours, oldest first,
  each with its `start`, its `fhir` count (the facade and the change feed),
  its `omop` count and its `hl7v2` count of the messages accepted;
- `mappings`: the FHIRconnect contexts that compiled, the OMOCL files, and
  the errors and warnings of the running set;
- `connections`: the readiness checks `up` of the `total`, and when the
  bridge `checked` them;
- `change_feed`: the change feed's `consumers`, those `following` and the
  events they hold `parked`, `null` when the bridge runs no change feed;
- `attention`: what needs the operator, each with its `kind` (`connection`,
  `mapping`, `change-feed`, `run` or `version`), its `state`, the `subject`
  it names, a `count`, `since` and the operator `resource` it points at.

The FHIR facade counts each resource it writes or renders, the HL7 v2 face
each message it acknowledges (`AA` mapped, `AE` and `AR` refused), the
change feed each event it publishes or parks, and the incremental OMOP load
each composition it commits or refuses; a batch ETL run counts from the run
history, at the instant it finished, however many runs the two days hold. A
run history that cannot be read refuses the overview with `503`
([`run-history-unavailable`](problems.md#run-history-unavailable)). The bridge keeps its own counts in
memory, so a restart starts them again. No count carries a clinical value
or an identifier of a patient.

## `GET /operator/readiness`

The readiness document `GET /health/readiness` answers, with why each
indicator that is down is down: `state` (`up`, `degraded` or `down`), `phase`
(`booting`, `serving` or `draining`) and `indicators`, each with its `name`,
its `state` and, when it is not up, its `detail`, which names the upstream
status or the reason the call never reached it and never a body, a
credential, or clinical content. It answers `200` while the bridge is ready
and `503` otherwise. The operator console reads it, and falls back to the
open route, which names no detail, while the operator API is off.

## `GET /operator/connections`

Every system the bridge talks to or listens for, one per readiness
indicator, in the order of their ids: `id` (the indicator's name), `kind`
(`cdr`, `change-feed`, `hl7v2-listener`, `terminology`, `identity-store`,
`omop-database` or `state-store`), `address` with no userinfo, query or
secret, `direction` (`read-write`, `in`, `out` or `lookup`), `lanes`, the
lanes that reach it, `section`, the part of `GET /operator/configuration`
that describes it, and `checked`, its last check once one ran: `at`,
`state` (`up`, `degraded` or `down`), `latency_ms` and, when it was not up,
`detail`. The bridge keeps the last six checks of each in memory, the ones
readiness runs and the ones an operator asks for.

### `GET /operator/connections/{id}`

One connection, `connection`, with its last checks, `checks`, the newest
first, and `calls`, today's calls to it by operation, the ones with the
most refused first; `404` for an id no indicator carries. The bridge counts
the calls to the CDR and the terminology server: each entry names its
`operation` (the ITS-REST method and route template, such as
`GET /ehr/{id}/composition/{id}`, or the FHIR operation, such as
`ConceptMap/$translate`, never an identifier), `calls`, `p95_ms` over the
last 4096 calls, `refused` (failed or answered outside 2xx) and `lanes`, the
lanes that made them. The day is the traffic record's, and the counts start
again at midnight and on a restart.

### `POST /operator/connections/{id}/check`

Runs the connection's check now, keeps it, and answers as
`GET /operator/connections/{id}` does. Each check writes an audit line.

### `POST /operator/connections/check`

Runs every check at once and answers as `GET /operator/connections` does,
with one audit line.

## `GET /operator/facade`

The FHIR facade's requests: `today` (`requests` and `refused`, a status of
400 or above, since local midnight), `hours` (the reads and the writes of
each hour of the last 24 that counted one), `p95_ms` over today's last 4096
requests, `refusals` (today's refusals by `status` and the `OperationOutcome`
issue `code`, the most frequent first) and `resources` (each resource type a
mapping serves, with the contexts that serve it). A refusal at the SMART
gate counts too. The capability is `GET /fhir/metadata`'s and the issuers
and CORS origins are `GET /operator/configuration`'s. `404` on a bridge
that mounts no facade.

### `GET /operator/facade/security`

Today's requests by SMART scope: each scope the admitted requests' tokens
granted, with its `requests`, `refused` and the number of distinct
`clients`, and `uncredited`, the requests no admitted caller made. No count
names a token, a client secret or a patient.

## `GET /operator/events`

The change-feed consumers and the AMQP topology of the
[events lane](../integrate/events.md), as one JSON document. A bridge whose
lane is off answers `200` with no consumer and a `null` topology.

- `consumers`: each consumer with its `name` (the readiness indicator it
  reports as), its `source` (`aql` or `ferroehr`), its `reader`, its
  `positions` (one per stream: `clinical` or `party` with the last
  acknowledged `seq` in `at`, or `committed` with the watermark instant in
  `at` and `versions_at_instant`), its `state` (`starting`, `standby` while
  another replica leads its reader, `following` or `stalled`), the messages
  it `published` since the bridge started, the instant it `last_published`,
  its `last_error`, the `at` and `cause` of the last failed pass, kept after
  it recovers, and its open `parked` events, each with its `id`, position,
  identifiers, `cause`, `attempts`, `at`, `replay_requested` and the last
  `decision` an operator recorded (`retry` or `discard`, `by` and `reason`);
- `topology`: the `exchange`, the `routing_key` grammar
  (`<kind>.<change_type>.<template_id>`) and the bound `queues`, each a
  `name` and a `binding`.

The document carries identifiers, instants and counts, never an event body,
and never the broker URL.

### `POST /operator/events/{consumer}/parked/{id}/{decision}`

Settles one open parked event: `retry` offers it to its consumer again
before the consumer's next page (`202`), and `discard` settles it without
offering it again (`204`). The `ferrobridge-reason` header carries why, one
line of at most 200 characters, and the subject of the operator's token is
recorded as who decided. A settlement without a reason answers `400`
[`reason-required`](problems.md#reason-required); a consumer that does not
run, an event that is not open or another decision answers `404`.

## `GET /operator/omop`

The OMOP CDM the ETL writes, read at each request over the run history's
connection: its `schema`, the database's `server_version`, the `rows` of
every CDM table together, the `persons`, the rows at `concept_zero`, the
`tables_with_rows`, the newest run as `last_run` (`id`, `finished`, the
`rows` it wrote), the vocabulary `release` and the `concepts` loaded.
Whether the database answers is the `cdm` connection's last check. A
table's rows are exact, so the read scans every CDM table once. `404` on a
bridge with no `[cdm]`, `503` when the CDM or its run history cannot be
read.

### `GET /operator/omop/tables`

Each table of the CDM schema with its `rows`, the rows the newest run wrote
(`last_run`), its `concept_column` (its first mandatory column referencing
`concept`) and the rows at `concept_zero` in it.

### `GET /operator/omop/vocabulary`

The `release` (the version of the vocabulary `None`), the `concepts` and
each vocabulary of the `vocabulary` table with its `version` and
`concepts`.

## `GET /operator/etl/runs`

The [OMOP ETL](../integrate/omop-etl.md#the-run-history) runs the bridge schema
keeps, newest first, as `{"runs": [...], "total": <count>}`. The query takes
`kind`, `state` (`finished` for a finished run that refused no record, `refusals`
for one that did, `running`, `broken_off` or `never_ended`), `offset` (0 by default) and `limit` (50 by default and at
most), and `total` counts the runs the filters select over every page. Each
run names its `id`, its `kind` (`compositions` for `etl run`, `fhir` for
`etl fhir`), its `progress` (`running`, `finished`, `broken_off`, or `never_ended`
for a run whose process died), what `stopped` a run that broke off (`cdr`, `cdm`,
`terminology`, `settings`, `checks` or `lease`), when it `started` and `finished`
or broke off (RFC 3339 UTC; no `finished` while it goes on or when it never ended), its `compositions` (`read`,
`committed`, `skipped` and `refused`), the `rows` it wrote over every table,
its `refusals`, and the compositions it `removed` because the CDR reports
them deleted. A bridge with no `[cdm]` answers `404`, and one whose CDM
database does not answer, or holds no run table yet, answers `503`
([`run-history-unavailable`](problems.md#run-history-unavailable)).

### `GET /operator/etl/runs/{run_id}`

One run whole: the facts of the listing, the `rows` it wrote by CDM table,
its `concept_zero` assignments, every refused record in `refusals` (its
`composition`, or the FHIR `resource` of an `etl fhir` run, its `mapping`, `table`,
`column`, openEHR `element` and `reason`), how many records it left out for each reason in `left_out` (what they say did not
happen to the patient, or no map reads them; absent when none), and its `deletions` (`checked`, `extant`, the `removed`, `kept`
and `unknown` compositions by versioned object id, and the `rows` removed by
table). A run the history does not hold answers `404`. A run names
compositions by their versioned object id and never carries a clinical
value.
`versions` holds what the run was made with: the FerroBRIDGE version (`software`),
the OMOP CDM version (`cdm`), the release of the OHDSI `vocabulary` that gave the
concepts, and for `etl fhir` the `guide` and its version. It is absent from a run
that goes on or broke off, and from one an earlier release recorded, and `vocabulary` when the loaded vocabulary names no
release.
A retry names the run it `retries`, and its `deletions` carry the mode
`skipped_retry`.

### `GET /operator/etl/runs/{run_id}/report`

The same document as a file to keep, with `Content-Disposition: attachment`
and the name `ferrobridge-run-<id>.json`.

### `POST /operator/etl/runs`

Run now: starts the `etl run` job in the server's process, over the
configured `[etl]` query and the OMOCL set of the running revision, and
answers `202` with `{"id": "<run id>"}` once the listing shows the run. A run the
history cannot record does not start and answers `503`
([`run-history-unavailable`](problems.md#run-history-unavailable)). A second start while a run goes on answers `409`
([`run-in-progress`](problems.md#run-in-progress)); with `[state]` the run
holds the `omop-etl-run` lease, so no other replica starts one beside it,
and a lease the state store cannot give answers `503`
([`run-lease-unavailable`](problems.md#run-lease-unavailable)). A bridge
that lacks `[etl]`, `[cdm]`, `[cdr]` or an OMOCL set answers `404`. The
audit line names the operator and the run.

### `POST /operator/etl/runs/{run_id}/retry`

Starts a run that reads the configured query and maps again only the
compositions the run `run_id` refused, under the running revision, skipping
every other one and checking no deletion. It answers `202` with the started
run's `id` and the run it `retries`, `404` for a run the history does not
hold, and `422` when that run refused no composition
([`nothing-to-retry`](problems.md#nothing-to-retry)). A refusal of a row
that named no composition is not retried. The audit line names the
operator, the run and the run it retries.

## `GET /operator/failures`

The failures queue: one entry per record a lane could not map or deliver,
newest seen first. An open entry after which a result that its laboratory withdrew
can still stand in the record comes before all others. An OMOP ETL run adds each composition it refused, and each
refusal that names no composition once per mapping and reason, an `etl fhir` each
resource it refused by its system and `type/id`, a
change-feed consumer each event it parked, the inbound engine each work
item it parked and each patient its source removed, the FHIR facade each write its mapping refused (by
`Type/id`, or by type, mapping and cause when the resource has no id), and
the HL7 v2 face each message it answered `AE` or `AR` (by sender,
MSH-10 and a digest of its content, so a message without a number is kept too) and what of an accepted message is not in the record (by sender,
segment and reason code), once per record: a lane that fails the record again counts one
more try. An entry names its `lane` (`omop-etl`, `fhir-facade`, `hl7v2`,
`change-feed`, `inbound`, `patient-record`), the `record` by id, the `mapping`, a
`reason_code` (`mapping-refused`, `resource-refused`, `record-unnamed`, `parked`, `reference-unfetched`,
`terminology-failed`, `a-create-got-no-answer`, `message-refused`, `message-rejected`, `clinician-not-named`, `source-paused`, `version-not-read`, `death-not-registered`, `visit-unknown`, `visit-time-missing`, `visit-cancelled`, `visit-changed-since`, `visit-ends-before-start`, `visit-ended`, `visit-shared`, `visit-place-unnamed`, `visit-place-differs`, `visit-begins-at-its-end`, `visit-to-be-ended`, `visit-before-of-another-patient`, `death-still-stated`, `death-taken-back`, `death-in-visit`, `death-denied-since`, `death-not-in-index`, `patient-not-updated`, `patient-detail-lost`, `visit-not-in-record`, `visit-of-another-patient`,
`not-production`, `processing-id-missing`, `not-a-patient-specimen`, `message-number-reused`, `message-stored-in-part`, `an-earlier-message-is-not-finished`, `an-earlier-message-gets-no-answer`, `may-stand-twice`, `left-out-at-first-delivery`, `differs-from-first-delivery`, `visit-not-withdrawn`, `document-empty`, `document-number-stands-once`, `value-lost`, `file-type-unknown`, `file-encoding-unknown`, `file-unreadable`, `result-taken-back`, `changed-result-replaced`, `changed-result-stands`, `changed-result-unclear`, `changed-document-replaced`, `changed-document-unclear`, `withdrawn-copy-stands`, `result-withdrawn-before`, `withdrawal-without-original`, `withdrawal-unclear`, `withdrawal-original-unfound`, `withdrawal-unnumbered`, `withdrawal-older`, `withdrawal-other-patient`, `withdrawal-changed-since`, `withdrawal-in-part`, `organism-unclear`, `organism-renamed`, `organism-taken-back`, `organism-beside-final`, `organism-beside-earlier`, `result-group-unstored`, `result-already-final`, `correction-older`, `result-status-alone`, `result-pending-with-value`, `result-absent-with-value`, `result-status-missing`, `report-status-missing`, `pending-text-not-stored`, `verified-part-replaced`, `result-value-left-out`, `result-stands-twice`, `result-not-found-again`, `correction-unnumbered`, `correction-unclear`, `changed-while-stored`, `correction-ambiguous`, `correction-other-patient`, `correction-original-gone`, `correction-other-collection`, `correction-other-measurement`, `correction-in-part`, `result-still-final`, `correction-original-unfound`, `order-busy`, `document-event-not-taken`, `patient-not-registered`, `patient-being-registered`, `registration-parked`, `identity-source-refused`, `patient-number-missing`, `patient-number-without-domain`, `time-zone-missing`, `result-time-after-message`, `time-unreadable`, `vaccination-time-after-message`, `vaccination-before-birth`, `document-time-after-message`,
`number-of-another-person`, `number-still-in-question`, `number-of-two-patients`, `number-names-another-record`, `patient-index-without-patient-search`, `merge-awaits-registration`, `merge-older-than-applied`, `merge-behind-discarded`, `merge-number-changed-since`, `merge-number-in-question`, `merge-into-another-person`, `merges-into-each-other`, `patient-unknown`, `vaccination-changed`, `vaccination-deleted`, `vaccination-number-reused`, `vaccination-differs`, `vaccination-awaits-move`, `vaccination-awaits-decision`, `vaccination-date-left-out`, `test-map-unanswered`, `document-number-reused`, `document-number-of-another-patient`, `document-time-left-out`, `sent-at-the-same-time`, `patient-domain-unknown`, `patient-domains-missing`, `authority-without-universal-id`, `authority-id-of-wrong-type`, `awaits-a-decision`, `patient-merged-without-record`, `patient-with-two-records`, `patient-removed-at-source`, `draft-open`, `marked-inactive`,
`allergy-left-out`, `allergy-awaits-earlier-message`, `allergies-deleted`, `allergy-without-allergen`, `allergy-action-unknown`, `allergy-in-words`, `allergy-stored-in-words`, `allergy-in-words-beside-another`, `allergy-not-taken`, `allergy-erroneous`, `allergy-called-erroneous`, `allergy-update-unknown`, `allergy-delete-unknown`, `allergy-unclear`, `allergy-contradicted`, `allergy-not-the-same`, `allergy-list-differs`, `allergy-late`, `allergy-changed-in-record`, `allergy-without-template`, `allergy-refused`, `allergy-awaits-decision`, `allergy-in-other-record`, `allergy-not-changed`,
`segment-not-in-record`, `result-not-in-record`, `result-without-value`, `result-value-deleted`, `range-not-in-record`, `file-not-in-record`, `field-not-in-record`, `disposition-not-in-record`, `death-not-in-record`, `restriction-not-kept`,
`another-persons-record`, `number-of-another-patient-now`, `mixed`, `number-not-kept`) and the
lane's `reason`, when
it was first and last seen, its `tries`, its `state` and its `assignee`. A
resolved or dismissed entry names how it was `settled`: the newest
`resolved` or `dismissed` step of its history, with when, by whom and why. An
open entry whose record the last run did not read names that step in `not_seen`.
A refused HL7 v2 message that is sent again unchanged and taken resolves its
entry. Another message under the same MSH-10, a corrected one too, leaves the entry
open: dismiss it once the correction is in the record.
It never carries a clinical value. The bridge keeps the queue in the state
store, so a bridge without `[state]` answers `404`.

The query takes `state` (`open`, the default, for `needs-mapping-change`,
`waiting-to-retry`, `parked` and `needs-decision`, or one of those or `resolved` or
`dismissed`), `lane`, `mapping`, `reason_code` (one of those above, such as
`visit-place-differs`), `offset` and `limit` (50 by default, 200
at most). The answer holds the page, the `total` the filters select and the
`counts` of open, resolved and dismissed failures over every lane, and the
`mappings` that hold a failure in the selected states, lane and reason, whatever
`mapping` picks. A state
or a lane the queue does not know answers `400`
([`bad-failures-request`](problems.md#bad-failures-request)).

A failure is resolved when a later run of its lane takes the record: an
`etl run` or a retry that commits the composition or finds it committed, a
replayed event that finishes, a work item that is applied. A run that would have
read the composition and did not resolves nothing, since the composition may be
deleted, moved or out of the query; the failure stays open with a `not-seen` step
until an operator dismisses it. A resolved
failure the lane refuses again is open again. A dismissed one stays
dismissed while the `reason_code` is the same, and opens again for another. A
dismissed `patient-removed-at-source` is resolved when the patient is applied again, so
a later removal asks again. These entries never close by themselves: filter them with
`reason_code`, and dismiss up to 200 in one call.

### `GET /operator/failures/{id}`

One failure with where it failed (the CDM `table` and `column` and the
openEHR `element`, as far as the lane knows), the `composition` version
and the ETL `run` that refused it last, its `history` (each refusal,
retry, assignment, dismissal, note and the resolution, with who acted),
and the numbers of the `similar` open failures of its lane with the same
reason. An entry on allergies that came in words (`allergy-stored-in-words`,
`allergy-in-words-beside-another`) also names what it `asks` about: each `composition`, the `ehr` it stands in and what a person
`says` of it, once somebody did. It lists at most 50 without an answer and then at most 50 with one,
the newest first, and `waiting` counts all without one. No document here holds the words.
An open entry about a merge of two patients names both numbers in `merge`, `from` for the one that ends and `into` for the one that goes on.
`into_applied_since` is `true` when something about the number that goes on was applied after the merge was sent: look whose number it is now before you retry.
`needs_confirmation` is `true` when the bridge compares nobody before it applies the merge, since the message does not
name the patient it goes into by a given name and a birth date, or since the patient index offers no search. `changes`
counts what came about the number that goes on.
An open entry of a patient event also says what waits `behind` it: how many `messages`, how many of them say that the patient died (`deaths`), how many more said so and were cleared after `[inbound] parked_body_retention` (`deaths_gone`), and how many of them are `merges`,
with the merges of other patients into this number that wait for the answer
([the order of a sender's messages](hl7v2-face.md#the-order-of-a-senders-messages)).

### `POST /operator/failures/retry`

Runs each selected failure again through its lane. The body names the
`ids` (one to 200) and the `reason`. The OMOP ETL failures of the selection
go into one retry run of their compositions, which starts as
[`POST /operator/etl/runs`](#post-operatoretlruns) does and answers `409`
while a run goes on, retrying nothing; a change-feed failure asks its dead
letter for a retry, and an inbound failure its work item, which reads the source again after a removal. Each retried
failure waits to retry until its lane runs it. The facade and the HL7 v2
face keep no copy of a record, so only its sender can send it again: such
a failure answers `sender-resends` and nothing changes. A `record-unnamed` failure
names nothing to read again, and a `resource-refused` one was in a file a load was
given, so both answer `not-readable`. The answer names what became of
each failure (`done`, `unknown`, `closed` for one already resolved or dismissed,
`sender-resends`, `not-readable`, `report-not-reached` or `report-changed` for a dismissed HL7 v2 result whose report
still says that it is in dispute, `merge-stays` for a dismissed patient event with a merge behind it, which stays open for a decision about the
merge, and for one with an HL7 v2 merge in it that was retried together with others, which only a retry of its own applies, or `needs-decision` for one of the lane
`patient-record`, which a person moves or dismisses) and the started `run`.

A merge whose `needs_confirmation` is `true` puts two patients together that nobody compared. Look in the source system
whether both numbers are of one patient, and send the entry's `merge` back unchanged as `confirmed`, with that entry alone in `ids`. Without it, or when
something came about the number that goes on after you read the entry, the outcome is `not-confirmed` and the entry
stays as it was: read it again. The same holds for `/same-patient`.

A
missing reason answers `400`
([`reason-required`](problems.md#reason-required)).

### `POST /operator/failures/same-patient`

Says of each selected `number-of-another-person` failure that both are one patient, although the
given name and the birth date differ. The body and the answer are those of a retry, and the
history keeps who said it and why. A registration in the lane `inbound` runs again and
answers `done`. The bridge keeps no refused HL7 v2 message, so that one answers `sender-resends`: have it
sent again. It holds for that message and for one other about the same two people, after which the failure stays open with a note, or for that registration. A failure for another
reason answers `needs-decision`. See
[A number of another person](hl7v2-face.md#a-number-of-another-person).

The outcome `answered-in-the-index` says that nothing was recorded: the patient index decides whose the number is, and a data steward
answers it there. When no question stands there, a registration under the number was refused: correct and retry it, or dismiss it, or
have the source register the person whole, as with an A31.

### `POST /operator/failures/one-patient-now`

Says of each selected entry, dismissed while it asked whose a patient number is, why that number has one patient now. The body names the
`ids` (one to 200), the `reason` and `because`, one of two:

- `other-has-own-number`: the other person has a number of their own now.
- `was-one-patient`: the two were one patient all the time.

Results under the number are then compared as they were before the question, and the history keeps who said it and why. An entry of
which this is still to be said has `holds_results` `true`. An open entry answers `needs-decision`: dismiss it first. One with nothing
left to say answers `closed`. See [A number of another person](hl7v2-face.md#a-number-of-another-person).

### `POST /operator/failures/dismiss`

Settles each selected failure without running it again, through its lane:
a change-feed failure discards its dead letter and an inbound failure its
work item. The body and the answer are those of a retry. An entry of the lane
`patient-record` whose move stopped half way answers `needs-decision` and stays open: move
it again to end the move.
An HL7 v2 result that a report calls in dispute closes after the report no longer says so.
When that did not work the failure stays open, and its history says why:
`report-not-reached` when the CDR or the state store did not answer, so ask again, and
`report-changed` when somebody else changed the report in the CDR, so correct it by hand first.
An entry on allergies that came in words answers `needs-decision` and stays open: an
[answer](#post-operatorfailuresidanswer) closes it.

### `POST /operator/failures/assign`

Assigns each selected failure (`ids`) to `assignee`, the subject of an
operator's token, or takes the assignment away when the body names no
assignee. The answer names what became of each failure.

### `POST /operator/failures/{id}/notes`

Adds the operator's note (`text`, at most 2000 characters) to the
failure's history and answers `204`.

### `POST /operator/failures/{id}/move`

Moves the composition of an open failure of the lane `patient-record` to the record
of the person it belongs to ([After an undone merge](undone-merge.md)), or goes on
with a move that stopped. The body names the `reason`, which the CDR keeps in both
audits. The answer names the version it moved (`from`) and the one the composition
has now (`to`). It answers `409` ([`not-movable`](problems.md#not-movable)) when it
cannot be moved, and `502` ([`move-stopped`](problems.md#move-stopped)) when it
stopped halfway. An entry that is not to be moved keeps its reason. When a move stopped halfway and the bridge does not
know whose the composition is, the answer is `409` too and nothing is deleted: the history names the composition in both
records. Delete the wrong one in the CDR, and ask for the move again.

### `POST /operator/failures/{id}/answer`

Records what a person says of an allergy whose allergen came in words, which they read in the
application that shows the record
([allergies in words](hl7v2-face.md)). The body names the `composition`, one of those the failure
`asks` about, what its words say (`says`) and the `reason`, without anything from the record:

- `names-an-allergen`: the allergy stays. An `allergy-stored-in-words` closes as dismissed, so the same
  words of the sender open it for no later patient. It closes nothing for others when the allergy is no
  longer in the record.
- `says-there-is-none`: that one composition has to be deleted from the record first, and no other. The
  failure closes as resolved once it waits for no other answer, and opens again otherwise. The next
  patient with these words opens it again too.

Any other value is refused. The answer says whether the failure `is_closed` and whether the allergy
`is_in_record`: one that names an allergen and is not has to be entered there by hand. Another open
failure that asks about the same composition gets the answer too. While the allergy still stands,
`says-there-is-none` answers `409` ([`still-in-record`](problems.md#still-in-record)). A composition the
failure does not ask about, also since the sender changed the allergy meanwhile, answers `400`
([`bad-failures-request`](problems.md#bad-failures-request)), and it answers `502` when the CDR did not say
whether the allergy stands. These record nothing. A closed failure takes the other answer, for who erred.
The history keeps each answer with its composition, who gave it and when.

### `POST /operator/failures/patient-records/check`

Looks now at every record a merge may have reached, and puts what stands with the
wrong person into the queue. The body may name patient `numbers` (each a `system` and
a `value`, 200 at most) to ask the patient index about as well, which proves a person
nothing came in for ([Undecided](undone-merge.md#what-ferrobridge-cannot-see)). The answer counts the `records` it looked at, the
compositions that belong to another person (`misfiled`), those whose number is another patient's
now (`passed_on`), the `mixed` ones and the `undecided` ones. It answers `503` when the patient index or the state store does not
answer.

Each action writes an audit line naming the operator, the action and how
many failures it selected.

## `GET /operator/audit`

The operator action record, newest first: every change an operator made
through the operator API (a save, an import, an apply, a reload, a register
write, a connection check, a run start, a failure retry, dismissal,
assignment, note or move, a source change, a parked event's settlement) and every
console sign-in. An entry names its `id`, the instant `at`, the `actor`
(the subject of the operator's token), the `action`, the `object` as the
`name=value` fields of its audit line, the `reason` the operator gave when
the action takes one, and the `status` it was answered with. It never
carries a clinical value or a token.

The query takes `from` and `to` (RFC 3339 instants, `to` exclusive),
`actor`, `action`, `offset` (0 by default) and `limit` (50 by default,
10000 at most). The answer holds the page as `actions`, the number of
actions the filters select over every page as `total`, and the values the
facets offer: `actors`, the actors in the date range and the action filter,
and `action_names`, the actions in the date range and the actor filter, each
in name order. `GET /operator/audit.csv` answers the same selection as
`text/csv`, every action of it from the newest and never a page, with the
columns `at`, `actor`, `action`, `object`, `reason` and `status`.
`POST /operator/audit/sign-in` records the sign-in of the operator whose
token it carries and answers `204`; the console sends it once an operator
has signed in. The record lives in the state store, so a bridge without
`[state]` answers `404` on each route. A read the state store does not
answer is `503` (`audit-unavailable`). The audit lines still go to the
hospital's audit repository.

### `GET /operator/operators`

Each operator who signed in to the console, the most recent sign-in first:
`subject` (the subject of the token), `name` (the token's `name` claim,
when it carries one), `roles` (the roles the token carried, as the
authorization server named them, such as the FerroSMART groups) and
`last_sign_in`. A sign-in updates the operator's row. The bridge sets no
role of its own: who may operate is the authorization server's grant of
the operator scope. A read the state store does not answer is `503`
(`audit-unavailable`).

## `GET /operator/hl7v2`

Today's messages on the HL7 v2 face since local midnight: `messages`, the
ones it acknowledged, `refused`, the ones it answered `AE` or `AR`, and
`types`, each message type of MSH-9 (`ORU^R01`) with its `accepted`,
`refused` and the instant of the `last`, the busiest first. A message counts
once, under its type alone. The listener's address and last check are the
`hl7v2-listener` connection's, and its settings are
`GET /operator/configuration`'s `[hl7v2]`. `404` on a bridge that runs no
face.

## `POST /operator/hl7v2/transform`

A dry run of the [HL7 v2 face](hl7v2-face.md): the one message the body
holds, its segments each ended by a carriage return and without the MLLP
envelope, run down the listener's own path. The message is routed by MSH-3
and MSH-4 to its MLLP source, read in that source's character set when
MSH-18 is empty, parsed, mapped by the v2-to-FHIR guide's maps with every
table value translated on the terminology server, checked for a PID-3
authority the identifier registry does not settle, given the source's
profiles and subject links, and checked for its facility and its clinician
or device. The run stops where the listener stores the patient event and
commits: nothing is stored or committed, no acknowledgment is sent, and
the message counts in no traffic, message record, failures queue or map
directory. The checks that belong to a connection (the client certificate,
the peer's network) and the face's switch in the `general` register do not
apply.

The answer names the `message_type` of MSH-9, the `structure` the parse
grouped it by and its `version` (MSH-12), the `source` the route names, the
`outcomes` of the guide's run counted by kind, and the message `bundle` once
the run and its checks passed. A message the listener would refuse carries
`refused`: the acknowledgment `code` (`AE` or `AR`) and its `errors`, each
with the `location`, the table 0357 `code` and the `text` its `ERR` would
carry. No byte of the message reaches a log line, so send synthetic data
only.

A body with no readable MSH segment answers `bad-sample` (`400`), a bridge
that runs no face `404`, and a Bundle that cannot be written as JSON
`bundle-unwritable` (`500`).

## `GET /operator/hl7v2/concept-maps`

The [HL7 v2 face](hl7v2-face.md)'s ConceptMap directory, as one JSON
document. A bridge whose face is off answers `404`.

- `counted_since`: the instant the face started, RFC 3339 UTC, since when
  the `messages` counts run;
- `maps`: every map the face runs, by id, each with its `id`, canonical
  `url` and `title`, its `kind` (`message`, `segment`, `datatype`, `table`
  or `other`, from the first word of the id), its `origin` (`guide`,
  `supplement` for a FerroBRIDGE correction that adds a map, or `override`
  for one that replaces a map of the guide), its `ends`, what it maps from and to (each
  group's source and target code system for a table map, else the
  `source` and `target` the id names before and after `-to-`), the `rows`
  the face reads from it, and the `messages` whose mapping applied it.

A message counts once for each map its mapping applied, whether or not its
ingest then committed, and the counts start again at zero when the bridge
restarts. The document carries no message content.

## `GET /operator/templates`

Every operational template of the running set, and every template a
FHIRconnect context names, as one JSON array in id order. Each entry holds
the template `id`; its `source`, `cdr` for a template fetched from the CDR
at the load or `directory` with the template `file` it was read from, and
neither for a template the load could not read; the `archetypes` it holds,
by id; the `contexts` that name it and the OMOCL files whose archetype it
holds (`mappings`), each by its `metadata.name`; and its `state`:
`compiled`, `warnings` or `errors` from the load's diagnostics about the
contexts that name it, or `unavailable` for a template a context names and
the load could not read. Fetching the templates from the CDR again is a
reload (`POST /operator/reload`), which reads every template a context
names afresh.

## `GET /operator/templates/{id}/example`

A synthetic example composition of the template `id`, one the running set
compiled against, in canonical JSON. The bridge generates it from the
template's Web Template: each leaf holds a value its constraint admits,
such as the first entry of a coded list or the lower bound of a range, and
the composition is validated against the template before it is answered.
When not every leaf can be filled together, the example holds the mandatory
leaves alone. Every value is synthetic. A template the set does not hold
answers `404`, and one with no example, such as a party template,
`no-example` (`422`).

## `POST /operator/omop/transform`

An OMOP dry run: the canonical composition the body holds, mapped by the
running OMOCL set as `etl run` maps a composition, with its concepts
resolved over the vocabulary of `[cdm]`. The answer names the template, the
rows the set would write for each CDM table, each column as a value or as
the reference the writer would resolve, and the refusals it would record,
with the engine's diagnostic. A composition refused whole, or one that names
no template of the running set or breaks its template, is one refusal that
names no table. Nothing is written: no row, no side-table entry and no run
record. The composition stands for a synthetic version in a synthetic EHR
and ties to no visit, so send synthetic data only.

A body that is no JSON object answers `bad-sample` (`400`); a bridge
without `[cdm]` and `[etl]`, or with no OMOCL set, `404`; and a vocabulary
the dry run cannot reach, `dry-run-unavailable` (`503`).

## `POST /operator/validate?profile={url}`

Validates the FHIR resource the body holds against the profile `url` names,
a canonical with an optional `|version`, in the package set of
`[facade] packages`, and answers the R4 `OperationOutcome` as
`application/fhir+json`: each issue with its severity, its message and its
FHIRPath location. A body that is no JSON object, or a request without
`profile`, answers `bad-sample` (`400`); a bridge with no package set, or a
profile the set does not hold, `404`; and a profile that cannot be read,
`profile-unreadable` (`500`). Nothing is kept.

## Test cases

A test case is a synthetic sample with the output it is expected to give,
in one direction: `to-fhir` (`$tofhir`), `to-openehr` (`$toopenehr`),
`to-omop` (the dry run) or `validate`. Its `target` is the template id the
sample is mapped through, or the profile URL it is validated against. The
cases live in the state store, so every route answers `not-configured`
(`409`) without `[state]`, and `test-cases-unavailable` (`503`) when the
store fails. A save and a removal are in the operator action record as
`save-test-case` and `remove-test-case`.

### `GET /operator/test-cases`

The newest 500 cases, newest first, each with its id, name, direction,
target, author and creation time.

### `GET /operator/test-cases/{id}`

One case whole, with its sample and its expected output; `404` when no case
has the id.

### `POST /operator/test-cases`

Saves the case the body holds (`name`, `direction`, `target`, `sample`,
`expected`) and answers its summary with `201` and its `Location`. A case
without a name or a target, or with a name longer than 200 characters,
answers `bad-test-case` (`400`).

### `DELETE /operator/test-cases/{id}`

Removes the case; `204`, or `404` when no case has the id.

### `POST /operator/test-cases/{id}/run`

Maps or validates the case's sample again and answers the `output` and
whether it `matches` the expected output, compared as JSON. A mapping that
refuses the sample answers its `OperationOutcome` as the output, so a case
can expect a refusal. The run is kept nowhere. A run whose direction this
bridge does not serve answers `404`, and one whose terminology server or
vocabulary does not answer, `test-run-failed` (`502`).

## `GET /operator/configuration`

The configuration the bridge started on, as one JSON document. The bridge
reads `ferrobridge.toml` and the environment once, at start, so the answer
holds what it runs on until the next start:

- `file`: the configuration file it read, as `--config` or
  `FERROBRIDGE_CONFIG` named it, or `null` when it read none;
- `read_at`: when it read the configuration, RFC 3339 UTC;
- `entries`: every key the configuration holds a value for, in key order,
  each with its dotted `key` (`cdr.endpoint.credentials.oauth.client_id`), its
  `value` and its `source`: `file`, `environment` (a `FERROBRIDGE__`
  variable, `FERROBRIDGE_LOG_FORMAT` or `RUST_LOG`, which win over the
  file), `set` (a `--set` argument, which wins over both) or `default`.

A `value` carries its `kind` (`string`, `integer`, `float`, `boolean`,
`list`, `table` or `secret`) beside it. A secret is never answered by value.
A secret and its `_file` sibling are one entry, keyed by the secret
(`cdm.url`, `cdr.endpoint.credentials.password`,
`cdr.endpoint.credentials.oauth.client_secret`, the same two of `[terminology]`, and
`password_hash` of each `[[auth.basic.users]]` user), whose value is its
`state`: `set` (set as a value, in the file or the environment), `file` with
the `path` it is read from, or `unset`. The file of a private key
(`private_key_file`, `tls.client_identity_file`) is answered as a secret read from
that file. A key the configuration leaves unset and that has no default is
absent from `entries`.

## `GET /operator/mappings`

Every mapping file, provisioned or of the running revision, as a JSON
array. A file is named by a path that opens with its root, so the answer
never names a host directory:

| Root | Files | Extensions and media types | Provisioned from |
|---|---|---|---|
| `fhirconnect/` | FHIRconnect models, extensions, contexts and search declarations | `.yml`, `.yaml`: `application/yaml` | `[mappings] directory` |
| `omocl/` | OMOCL mappings | `.yml`, `.yaml`: `application/yaml` | `[mappings] omocl` |
| `structuremap/` | FHIR Mapping Language maps and the logical models they read ([Logical models](../integrate/inbound-sources.md#logical-models)) | `.map`: `text/fhir-mapping; charset=utf-8` (FHIR R5 mapping-language.html, §Syntax); `.json`: `application/json` | none: only the running revision holds them |

| Field | Meaning |
|---|---|
| `path` | The file's path under its root, such as `fhirconnect/condition.context.yml` |
| `language` | `fhirconnect`, `omocl` or `structuremap` |
| `kind` | `model`, `extension`, `context` or `search` for FHIRconnect, `mapping` for OMOCL, `map` or `logical-model` for the FHIR Mapping Language; `null` for a file the running load did not read |
| `sha256` | The lowercase hexadecimal SHA-256 of the file's bytes |
| `owner` | `provisioned` for a file under a configured mapping directory, `console` for one of the running revision in the state store |
| `read_only` | `true` for a provisioned file, `false` for a console file |
| `diagnostics` | The diagnostics the running load raised about the file |

## `GET /operator/mappings/{path}`

The file's bytes, verbatim, under the media type of its root and extension
(the table above), with the SHA-256 as a
strong `ETag`. A path is plain names under a root: an empty, `.`, `..` or
`..`-prefixed segment answers `404`, and so does a file that resolves outside
its root once every symlink is followed, a path under no root, and a file
without an extension of its root.

## Saving mapping files

With [`[state]`](configuration.md) configured, the console checks drafts,
saves them and reloads the running set, and every replica runs what one
saves. Without it, the three routes below answer `409`.

- **One owner per file.** The files under `[mappings] directory` and
  `[mappings] omocl` are provisioned and never written. A console file lives
  in the state store, in a revision, and a save whose path names a
  provisioned file answers `409`. Console files join the set beside the
  provisioned ones, at every save and at start-up, where a running revision
  that does not compile refuses the start. A file with the path of a
  provisioned one is ignored in favour of the provisioned file.
- **Every replica runs the running revision.** A save notifies every
  replica in the transaction that records it, and each replica compiles the
  new revision and swaps it in. A replica that cannot compile it, or cannot
  reach the store, keeps its running set and tries again every five seconds.
- **OMOCL files reach `etl run`.** `serve` checks OMOCL files and does not
  run them. `etl run` reads the running revision's OMOCL files beside
  `[mappings] omocl` when its configuration turns the operator API on and
  names `[state]`, with the same ownership rule, so a file saved here maps
  the next run. Two files that define the same mapping refuse the save and
  the run.
- **Search declarations save beside their context.** A `*.search.yml` file
  under `fhirconnect/` is checked against the context it names, with every
  other declaration of the set, and swapped in with the facade's programs, so
  the `CapabilityStatement` and search answer with it after the save. A
  declaration that names no compiled context, or that the facade's search
  checks refuse, answers `422` with an `fb-search-declaration` diagnostic and
  changes nothing.
- A file without an extension of its root answers `400`.

### `POST /operator/mappings/check?path={path}`

The body is a draft of the file at `path`, under `fhirconnect/`, `omocl/`
or `structuremap/`. The bridge compiles it with every other file of the running set,
for every lane, and answers `200` with `clean`, `counts` and `diagnostics`,
the draft's diagnostics named by `path`. Nothing is recorded.

### `PUT /operator/mappings/{path}`

The body is the file's new bytes, saved verbatim. A save carries:

| Header | Meaning |
|---|---|
| `If-Match` | The `ETag` the file has now, from the file route or a previous save; `*` matches any existing file |
| `If-None-Match: *` | Instead of `If-Match`, for a file that does not exist yet |
| `Ferrobridge-Reason` | Why the file changes: one line of at most 200 characters |

| Answer | When |
|---|---|
| `200` | The set compiled with the draft; a new running revision holds it and the running set is replaced. The body is the new set's report and the `ETag` the new SHA-256 |
| `400` | No reason, or a path the console cannot write |
| `409` | A provisioned file holds the path, or no `[state]` is configured |
| `412` | The file changed since the `ETag` given, or `If-None-Match: *` names an existing file |
| `422` | The set does not compile with the draft; the body names every diagnostic. No revision is recorded and the running set stays |
| `428` | Neither `If-Match` nor `If-None-Match: *` |
| `503` | The CDR did not serve a template, so the set could not be compiled |

A save holds the running revision for its whole transaction, so saves from
every replica run one at a time. The draft is compiled in memory with the
running revision's other files and the provisioned ones; only a set that
compiles is recorded, as one transaction. The set is then swapped in one
step: the facade's programs and search declarations, the FHIRconnect
operations and the operator state, so the `CapabilityStatement` names the new
set at once. A request in flight finishes on the set it started with.

### `POST /operator/reload`

Compiles the provisioned files and the running revision again and swaps
them in, with the answers of a save: `200` with the report, `422` with the
diagnostics and the running set unchanged, `503` when an upstream did not
answer. A reload records no revision; use it after you change a provisioned
file.

## Mapping-set revisions

With `[state]` configured, the bridge keeps every set of console files as a
revision in the state store. A revision holds the whole set of console
files, each by its wire path and SHA-256 digest, with who recorded it, when
and why. Each save and each apply records one that runs, and an import
records one that waits for an apply. The provisioned files belong to the
deployment: they are in no revision, and an apply leaves them as they are.
Without `[state]` the routes below answer `409`.

### `GET /operator/revisions`

Answers `running`, the id of the revision the bridge runs, and `revisions`,
newest first. Each names its `id` (a number that grows with each revision),
its `parent` (the revision that ran when it was recorded), the `author` (the
token's subject), the `time`, the `reason`, the `origin` (`baseline`,
`save`, `apply` or `import`), whether it was `applied`, and how many `files`
it holds. The baseline is revision 1: the provisioned tree at the bridge's
first start, with no console file, recorded once by whichever replica
starts first on an empty store.

### `GET /operator/revisions/{id}`

One revision whole, with `files`, every wire path and its digest, and
`source`, the revision an apply restored. An id no revision has answers
`404`.

### `GET /operator/revisions/{id}/diff`

How the revision differs from the running one: `from` (the running id),
`to`, and `files`, each changed file with its `change` (`added`, `removed`
or `changed`), its two digests and `unified`, a unified diff of its lines
with three lines of context. A file both revisions hold unchanged is left
out.

### `POST /operator/revisions/{id}/apply`

Runs the revision's files on every replica, recorded as a new revision. A
rollback is the apply of an earlier revision; an apply of the baseline runs
the provisioned tree alone. The request carries:

| Header | Meaning |
|---|---|
| `If-Match` | The id of the running revision, in quotes, such as `"3"` |
| `Ferrobridge-Reason` | Why: one line of at most 200 characters |

| Answer | When |
|---|---|
| `200` | The set compiled with the revision's files, which now run. The body is the new set's report and the `ETag` the id of the revision the apply recorded |
| `400` | No reason |
| `404` | No revision has the id |
| `409` | No `[state]` is configured |
| `412` | The running revision is not the one `If-Match` names |
| `422` | The set does not compile with the revision's files; the body names every diagnostic, and nothing changes |
| `428` | No `If-Match` |
| `503` | The CDR did not serve a template, so the set could not be compiled |

The revision's files are compiled in memory with the provisioned files
first, while the apply holds the running revision. Only a set that compiles
is recorded and runs.

### `GET /operator/revisions/{id}/export`

The revision's console files as one ZIP (`application/zip`), each entry
named by its wire path, such as `fhirconnect/condition.context.yml`. The
entries are in path order, deflated at one level, with the ZIP epoch as
their time and fixed permissions, so the same files always give the same
bytes: an import of an export, exported again, answers the archive it read.
Provisioned files stay out.

### `POST /operator/revisions/import`

The body is a ZIP, sent as it is with `Content-Type: application/zip` and a
`Ferrobridge-Reason`. The bridge reads at most 4096 entries and 64 MiB of
content, inside the `[server]` body ceiling, and every entry names a file
under one of the three roots, with an extension of its root. It compiles the
set with the archive's files standing in for the console's, as a dry run,
and records them as a revision with `origin` `import` that does not run
until an apply.

| Answer | When |
|---|---|
| `201` | The set compiles with the archive's files. The body is the check's report, `Location` the new revision and the `ETag` its id |
| `400` | No reason, or a body that is no archive the bridge reads (`bad-archive`) |
| `409` | No `[state]` is configured |
| `422` | The set does not compile with the archive's files; the body names every diagnostic, and nothing is recorded |
| `503` | The CDR did not serve a template, so the set could not be checked |

## Settings registers

With [`[state]`](configuration.md) configured, operational policy you
change at runtime lives in a register: every write appends one version with
its committer, and the change is in force on every replica without a
restart. A register with no version holds its default, version `0`. Without
`[state]` the routes below answer `409`.

| Register | Document |
|---|---|
| `audit-categories` | The category of the data under each template and archetype (Regulation (EU) 2025/327 Annex II 3.2(c)): `national`, the national categories the map may name, each `<system>\|<code>`, and `templates` and `archetypes`, each id to its Art 14(1) categories or `none`. The default maps nothing |
| `general` | `display_name`, the name notifications and the console show the bridge by (one line, at most 80 characters, `FerroBRIDGE` by default), and `lanes`, the switches `facade`, `hl7v2` and `change_feed`, each `true` by default. A facade switched off answers `503` with a `transient` `OperationOutcome`; an HL7 v2 face switched off answers `AR`, so the sender sends again; a change feed switched off reads nothing and moves no cursor, and its consumer reads `switched_off`. A replica that cannot read the register keeps the lanes off |
| `logging` | `level`: `null` (the file's `[telemetry] filter` alone), `error`, `warn`, `info` or `debug`, applied to the bridge's own targets within 15 seconds. `debug` holds for one hour after its commit and then reads as `info`. The audit target stays at `info` |
| `notifications` | `events`: `mapping_refusals` (a mapping refused more than 10 records within an hour), `parked` (an event or an item parked after its last try), `run_refusals` (an OMOP ETL run ended with refusals), `connection_down` (a connection failed its last 3 checks) and `withdrawal_refused` (a message was refused after which a result that its laboratory withdrew can still stand in the record, once while its entry is open), each `false` by default; `email`, at most 20 addresses, mailed through [`[notifications.smtp]`](configuration.md#notifications), refused while no server is configured; `webhook`, an `https` URL (or `http` to a loopback address) the message is posted to as JSON. A message names its event, the bridge, counts, lanes and ids, never a clinical value |

A key the configuration file owns is shown beside the register in `file`
and refused on a write (`bad-register`): the bridge's URL, the retry limits
of the change feed and the inbound intake, and the usage report in
`general`; the filter, the format and the OTLP export in `logging`; the
mail server and its sender in `notifications`.

### `GET /operator/registers/{register}`

The version in force: `register`, `version`, `document`, `committer` and
`committed_at` (both absent for the default), and `file`, the values of the
keys the configuration file owns (absent when it owns none), with the
version as the `ETag`. A name no register has answers `404`.

### `PUT /operator/registers/{register}`

The body is the whole new document, as JSON. The write names, in
`If-Match`, the version it replaces, as the read's `ETag` gave it, such as
`"0"` for the default.

| Answer | When |
|---|---|
| `200` | The version is committed and every replica classifies by it from its next request on. The body is the new version and the `ETag` its number |
| `400` | The document is no JSON, is not the register's shape, names a key the file owns, or breaks its rules (`bad-register`); the version in force stays |
| `404` | No register has the name |
| `409` | No `[state]` is configured |
| `412` | The register changed since the version `If-Match` names: read it again |
| `428` | No `If-Match` |
| `503` | The state store did not answer (`registers-unavailable`) |

A write notifies every replica in the transaction that commits it, and each
replica drops its copy of the register. While a replica's listener is
disconnected, every request on it reads the register from the store, so a
lost notification never leaves an old version in force.

### `GET /operator/registers/{register}/history`

Every committed version, newest first.

### `POST /operator/notifications/test`

Sends a test message to every destination the `notifications` register
names, now, whether or not an event is on.

| Answer | When |
|---|---|
| `200` | Every destination took the message; `destinations` names each (`webhook`, `email`) |
| `409` | No `[state]` is configured, or the register names no destination (`not-configured`) |
| `502` | A destination did not take it (`notification-failed`); the detail names the destination and the kind of failure, never the webhook's URL or the mail server's answer |
| `503` | The register could not be read (`registers-unavailable`) |

A webhook took the message when it answered `2xx` within 10 seconds; a
redirect is not followed. The test is recorded in the operator action
record.

## Inbound sources

The systems that send patient events to the bridge are inbound sources, each
a versioned row of the state store ([`[state]`](configuration.md#state)), so
an operator adds, changes, disables or deletes one without a restart and
without a new port. A bridge without `[state]` answers `404` to every route
below. Every version is kept with its committer, the subject of the
operator's token, and the reason, a deletion included, which is the record of
who configured each flow (GDPR Art 30).

A source carries a `name` (`A-Z`, `a-z`, `0-9`, `.`, `_` and `-`, at most
128 characters, unique), a `kind` (`webhook`, `fhir-subscription` or
`mllp`), `enabled`, and the kind's `document`:

| Kind | Document |
|---|---|
| `webhook` | `verify`: the verifier, by `kind` (`hmac` with `algorithm`, `header`, `encoding` and `prefix`; `standard-webhooks` with `schemes`, `tolerance` and `endpoint_id`; `static-header` with `header`; `mtls` with `subjects`); `keys`: the secrets the verifier checks with, any of which verifies, newest first, none for `mtls`; `events`: the event map (`tenant`, `entity`, `rules`, `otherwise`, `dedupe` and `stamp`); `recovery`: the optional `redeliver` and `reconcile` steps; `resolve`: the optional `calls` (each a `path` with `{entity}` and `headers` whose values may name `{tenant}`), `removed_on`, `map` and `answer_limit` that read the entity as an R4 `Patient`, the map one the running revision holds; `tenants`: each `tenant`, `identifier_system`, optional `credentials` (a secret), optional `base` (the URL the `resolve` calls lie below, required with `resolve`) and `enabled`; `limits`: `body_limit` (`65536`), `concurrency` (`4`) and `max_pending` (`100000`). [The inbound intake](../integrate/inbound.md) describes each part |
| `fhir-subscription` | optional `header`: `name` and `keys`, the `Subscription.channel.header` the sender authenticates with; optional `mtls`: the `subjects` its client certificate must carry, at least one of the two; `subscriptions`: the tenant of each subscription reference; optional `base`: the FHIR base a relative reference resolves against; `tenants` as above ([FHIR Subscription notifications](../integrate/inbound.md#fhir-subscription-notifications)) |
| `mllp` | `routes`: each `sending_application` (MSH-3) and `sending_facility` (MSH-4), bound to a `certificate_subject`, to `source_cidrs`, or to both, every one of which a connection must prove; `patient_domains`: the identifier systems the senders' patients are numbered in, at least one, which count for this source alone; the rest under [the senders](hl7v2-face.md#the-senders) |

A secret is named, never written: `{"secret": "<name>"}` resolves through
[`[secrets]`](configuration.md#secrets) when the source uses it.

Every create, change and deletion names its reason in the
`Ferrobridge-Reason` header, one line of at most 200 characters. A write
without one answers `400` [`reason-required`](problems.md#reason-required)
and changes nothing. The reason stands in the version, in the operator action
record and in the audit line, so never name a patient in it.

One write is one transaction: it validates the document, appends the
version, updates the head row with its tenants and routes, and notifies
every replica. Each replica's `LISTEN` session reloads the source into its
snapshot; while the session is down, every lookup reads the row.

```mermaid
sequenceDiagram
    participant O as Operator
    participant A as Replica A
    participant S as State store
    participant B as Replica B
    O->>A: PUT /operator/sources/{id} (If-Match)
    A->>S: one transaction: validate, append the version, update the head, pg_notify
    S-->>B: NOTIFY ferrobridge_sources '<id>:<version>'
    B->>S: reload the source into the snapshot
```

### `GET /operator/sources`

Every source at its head version, by name. `missing` names a setting a source
has to have and lacks, such as `patient_domains` on an MLLP source stored by an
earlier release; until a change adds it, the source takes no message.

### `GET /operator/sources/{id}`

One source, with its version as its `ETag` (`"<version>"`).

### `GET /operator/sources/{id}/versions`

Every version of one source, oldest first, a deleted source included, each
with its `committer`, `committed_at` and `reason`. A version written before a
reason was asked for has no `reason`.

### `GET /operator/sources/{id}/tests-without-unit`

The tests an MLLP source sent a number of without a unit (OBX-6), the one most messages brought
so first: `system` and `code` as OBX-3 has them, the accepted `messages` without a unit, those
`with_unit`, `first_seen` and `last_seen`. It names no value and no patient. One that the source
names in [`tests_without_unit`](hl7v2-face.md#tests-without-a-unit) is listed when messages bring
it with a unit. A test that comes with one has one, so do not name it. The bridge counts the
messages with a unit from the moment a test is on the list or named. The bridge keeps the 500 tests of a source
it saw last.

### `POST /operator/sources`

Creates a source from `{"name", "kind", "enabled", "document"}` as version 1;
`201` with its `Location` and `ETag`. A document that breaks a rule of its
kind, names a secret the directory does not hold, or is an MLLP source
without `patient_domains` answers `422`
[`invalid-source`](problems.md#invalid-source); a name or an MLLP route
another source holds answers `409` [`source-conflict`](problems.md#source-conflict).

### `PUT /operator/sources/{id}`

Changes a source to its next version; the body is that of a create and keeps
the kind. `If-Match` names the `ETag` it replaces: a stale one answers `412`
and a missing one `428`. Disabling is a `PUT` with `"enabled": false`.

### `DELETE /operator/sources/{id}`

Deletes a source under `If-Match`, recording the deletion as its last
version; `204`.

### `POST /operator/sources/{id}/try`

Tries one HL7 v2 message with the settings of an MLLP source, also a paused
one, and stores nothing of it. The body is the message without its MLLP
envelope. It takes the steps of a delivery up to the first write: the route,
the guide's maps, the source's checks, the patient, the mapping and the lookup
of the record. The checks that belong to a connection are left out. The answer
holds the message's own values for the caller, and the bridge keeps none:

| Field | What it says |
|---|---|
| `refused`, `failure` | The acknowledgment the sender would get with each `ERR`, and the `reason_code` and `reason` the failures queue would show; both `null` for a message that is taken |
| `paused` | Whether the source is paused, so a delivery is refused now |
| `patient` | `known` or `unknown` to the identity source, never who it is |
| `record` | `held` or `absent` in the CDR, or `not-asked` |
| `patient_event` | Whether the inbound intake would store the patient of the message |
| `visit` | What an ADT message does to the composition of its visit: `opened`, `changed`, `withdrawn` or `unchanged`; `null` without a visit the bridge keeps |
| `repeated` | Whether the message is stored already, so a delivery stores nothing |
| `results` | Each result: `test`, `codes`, `value`, `unit`, `at` and `status` |
| `compositions` | Each composition a delivery would commit, with its `template_id` |
| `losses` | Each thing that would not be stored: the `step` (`message`, `resource` or `composition`), where (`at`) and `what` |
| `bundle` | The message as a FHIR Bundle |

The bridge asks the identity source what it holds and names no target domain,
since a question that names one may make a pseudonym (PIXm 3.1.0
§2:3.83.4.1.2.2). When the answer names the patient and no pseudonym, the
record cannot be looked up and reads `not-asked`. The question and the lookup
are recorded in the audit trail as any other. The CDR validates a composition
when it is committed, so a trial does not show a refusal of the CDR itself.

A source of another kind answers `422` [`invalid-source`](problems.md#invalid-source),
a message with no readable header `400` [`bad-sample`](problems.md#bad-sample),
and a bridge with no HL7 v2 face `404`.

### `GET /operator/patients-to-look-at`

The registered patients of whom something changed, or of whom the patient index warned, over all sources
([Patients to look at](../integrate/inbound.md#patients-to-look-at)). `counts` holds how many `patients` each `source` has of each
`kind` (`given-name`, `birth-date`, `patient`, `number`, `link`, `last-day`). `patients` holds the newest 200, each with its `source`, `tenant`,
`entity`, `kinds` and `seen_at`, and never a name, a date or another number. Without a query these are the patients who can be
another person: `given-name`, `birth-date` and `patient`. `?kind=number` lists one kind. An unknown kind answers `400`. With
`[inbound]` off it answers `404` [`not-found`](problems.md#not-found).

### `GET /operator/sources/{id}/parked`

The parked inbound work items of one source, oldest first, each with its
`tenant`, `entity`, fixed `reason`, `attempts` and `since`
([The inbound intake](../integrate/inbound.md#retry-park-and-replay)). With
`[inbound]` off it answers `404` [`not-found`](problems.md#not-found).

### `POST /operator/sources/{id}/settle`

Settles one parked item from `{"tenant", "entity", "settlement", "reason"}`,
`settlement` being `retry` or `discard`; `204`. The subject of the
operator's token and the reason are recorded with it. A blank reason answers
`400` [`reason-required`](problems.md#reason-required), and an entity with no
parked item `404` [`not-parked`](problems.md#not-parked). The retry of a merge whose failure says
`needs_confirmation` takes that `merge` as `confirmed`, and answers `409`
[`merge-not-confirmed`](problems.md#merge-not-confirmed) without it.

### `POST /operator/sources/{id}/replay`

Runs inbound work again at a new generation, for one entity
(`{"tenant", "entity"}`) or for every entity an event received in a range
named (`{"from", "to"}`, RFC 3339, `to` exclusive); `202` with
`{"items": <n>}`. A range whose `from` is not before its `to` answers `400`.

### `POST /operator/sources/{id}/reconcile`

Runs every reconciliation poll of the source now, whatever its cursors'
schedule, under the source's recovery lease; `202` with `{"items": <n>}`,
the entities marked due. While another replica holds the lease it answers
`409` [`recovery-leased`](problems.md#recovery-leased), and a poll the
source refuses or fails answers `502` [`recovery-failed`](problems.md#recovery-failed).

### `POST /operator/sources/{id}/redeliver`

Calls the source's redelivery step now; `204` once the source accepted it,
`404` when the source declares none, and `502`
[`recovery-failed`](problems.md#recovery-failed) when the source refused or
failed the call.

## What the log records

Every operator request leaves one audit line on the
`ferrohealth_smart::audit` target, the record every FerroHEALTH product
writes: the token's `sub` as `principal`, its `client_id` and issuer, the
caller's `kind`, the scheme (`via`), the method, the matched route (such as
`/operator/mappings/{*path}`), the interaction `operator`, the status, the
duration and the request id, beside the ordinary request line. A save adds
one more line on the `ferrobridge::audit` target with the caller's `subject`,
`action` `save`, the `file` it wrote, `old_sha256` (`-` for a new file),
`new_sha256`, the `reason` and the status; a reload adds `action` `reload`.
An apply adds `action` `apply` with the `revision` it applied, the
`running` revision it replaced, the revision it `recorded` and the
`reason`. An import adds `action` `import` with the archive's
`archive_sha256`, the number of `files`, the revision it `recorded` and the
`reason`.
No line carries a token or any mapping content.
