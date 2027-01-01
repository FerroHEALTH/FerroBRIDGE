<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The events lane

The events lane publishes a small message for every commit of the CDR to an
AMQP 0.9.1 broker (RabbitMQ), so downstream systems learn about a change
without polling: an analytics pipeline, a care-coordination service, a cache
that needs invalidating. No specification governs eventing: the lane is
FerroBRIDGE's own design.

The lane is a consumer of the [change feed](change-feed.md), so it runs
against any CDR: on the AQL source it publishes composition versions, and on
the reference CDR's outbox feed it publishes every commit of either outbox,
deletions and erasures included. It is off by default and is switched on with
`[change_feed]` and `[events]` ([configuration](../operate/configuration.md#events)).

## The message

Each changed version is one message, published persistently to a durable
topic exchange. The body is JSON: the event as the change feed served it, plus
the `version_index` of the version the message names.

| Member | Meaning |
|---|---|
| `contribution_id` | The contribution the change belongs to; absent on an erasure |
| `ehr_id` | The EHR; `null` for a demographic change |
| `committed_at` | The commit instant; absent on an erasure |
| `versions[]` | One entry per changed object: `vo_id`, `kind`, `sys_version`, `version_tree_id`, `change_type`, `template_id` |
| `seq` | The delivery sequence number of the reference CDR's outbox; absent on the AQL source |
| `event` | `erase` on an erasure tombstone of the reference CDR, `missed` when [events were missed](#missed-events); absent otherwise |
| `version_index` | Which entry of `versions` this message is for |

The message carries identifiers and provenance, never clinical content. A
consumer that needs the content reads it from the CDR's REST API with its own
credentials, for example `GET /ehr/{ehr_id}/composition/{vo_id}`.

A message says that a version was committed, and a [draft](fhir-facade.md#drafts)
is a version too. A consumer that must not act on a draft reads
`lifecycle_state` from
`GET /ehr/{ehr_id}/versioned_composition/{vo_id}/version`, or reads the resource
through the facade, which gives the finished version. A version marked `inactive` (code `800`) is one
too: its content is no longer valid for use, and the facade answers `404` with the reason
([what goes out of it](fhir-facade.md#drafts)).

## Routing keys and queues

Every message is published under a three-word routing key:

```text
<kind>.<change_type>.<template_id>
```

For example `COMPOSITION.249.openEHR-EHR-COMPOSITION_encounter_v1`. AMQP topic
keys use `.` between words, so every character of a value outside
`[A-Za-z0-9_-]` becomes `_`, and an absent template is `-`
(`EHR_STATUS.251.-`, and `EHR.erase.-` for the erasure of an EHR). The change
type is the openEHR audit change type code: `249` creation, `250` amendment,
`251` modification, `523` deleted.

Bind a queue with the topic wildcards to pick what you need:
`COMPOSITION.*.*` for every composition change, `*.523.*` for every deletion,
`#` for everything. The lane declares the topology `[events]` names whenever it
opens a connection: the durable topic exchange, then each queue in `queues`,
durable, bound with its `binding`. Declaring them again changes nothing, so a
broker that was replaced gets its queues back on the next connection. There is
no subscription API: the configuration is the topology, and the operator API
shows it read-only in the running configuration.

## Delivery

- **At least once.** The lane publishes the messages of an event in order and
  waits for the broker's confirm of each. The change feed's watermark moves
  only after every message of an event was confirmed, so a crash or a refusal
  publishes the event again. Deduplicate on the `vo_id` with the
  `sys_version` of the version the message names. `contribution_id` with
  `version_index` is not enough: the AQL source gives each version an event of
  its own, so two compositions of one contribution both have index 0.
- **In order.** Events are published in the order of their source: `seq` order
  per outbox on the reference CDR's feed, commit-instant order on the AQL
  source, which gives no order across EHRs when instants tie
  ([the AQL source's limits](change-feed.md)).
- **No event is dropped.** A broker that is down, a broker that refuses a
  message, a confirm that does not arrive within `confirm_timeout`, and a
  CDR that refuses the feed each stop the lane where it is: the events wait at
  the source, the `events` health indicator reports `degraded`, and readiness
  stays up, since nothing else the server serves depends on the lane.

### Missed events

When the reference CDR removed events the lane had not read
([when events were removed unread](change-feed.md#when-events-were-removed-unread)),
the lane first publishes every composition version committed since, read from
the record, so without a `seq`. It then publishes one message for each kind of
object that outbox tells of, under `<kind>.missed.-`: `COMPOSITION`, `EHR`,
`EHR_ACCESS`, `EHR_STATUS` and `FOLDER` for the clinical outbox, and `AGENT`,
`GROUP`, `ORGANISATION`, `PARTY_RELATIONSHIP`, `PERSON` and `ROLE` for the
party outbox:

```json
{
  "event": "missed",
  "domain": "clinical",
  "kind": "EHR_STATUS",
  "since": "2026-11-01T10:00:00.000000Z",
  "pruned_through": 40
}
```

A subscriber that keeps a copy of such objects then reads them again from the
CDR, changed since `since`, or all of them when it is `null`. For
`COMPOSITION` and `EHR` the message means that a deletion or an erasure may
have been missed: check the ones you hold. A binding with a template in its
key, such as `COMPOSITION.*.vital_signs`, does not match these messages, so
bind `*.missed.*` beside it.

The usage report counts each confirmed message as `events_published`, and no
log line carries a message body.

## Securing the broker URL

The broker URL carries credentials, so keep it in a secret: `url_file` reads
it once at boot from a mounted file, and the running configuration and every
refusal leave it out. Use TLS for anything beyond a local broker, with an
`amqps://` URL or `tls = true`.
