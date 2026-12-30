<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The inbound intake

The inbound intake receives patient events from a source system, such as a
care organisation's record system, and stores each one before it answers.
Workers on every replica then apply the stored work. openEHR ITS-REST 1.1.0
defines no change notification, so no specification governs the intake: it
is FerroBRIDGE's own design, built on the standard of each step. Turn it on
with [`[inbound]`](../operate/configuration.md#inbound) and declare each
source through the [operator API](../operate/operator-api.md#inbound-sources).

```mermaid
sequenceDiagram
    participant S as Source
    participant B as Bridge replica
    participant P as State store
    participant W as Worker (any replica)
    S->>B: POST /inbound/{source}
    B->>B: verify the raw body
    B->>P: store the event, bump the work item, NOTIFY
    B-->>S: 200
    P-->>W: ferrobridge_inbound
    W->>P: claim with SKIP LOCKED, take a slot
    W->>W: apply the item
    W->>P: done, or pending again if an event arrived
```

## Receive and verify

`POST /inbound/{source}` names the source. A source that does not exist, is
disabled or is not a webhook answers `404`. The body is read within the
source's `limits.body_limit` and `[inbound] body_limit`; a larger body
answers `413`. The verifier runs over the raw bytes before anything is
parsed, compares in constant time, and tries every key the source lists, so
a key rotates by adding the new one first. A request that fails answers
`401` and is not stored.

| Verifier | What it checks |
|---|---|
| `hmac` | An HMAC (RFC 2104) of the body with SHA-256 or SHA-512, in hex or base64, in one header, after an optional prefix |
| `standard-webhooks` | The `webhook-id`, `webhook-timestamp` and `webhook-signature` headers of [Standard Webhooks](https://github.com/standard-webhooks/standard-webhooks): `v1` (HMAC-SHA-256), `v1a` (Ed25519) and `v2a` (Ed25519 over the SHA-256, with the endpoint id) as release v1.4.2 defines them, where `v2a` deprecates `v1a`; the timestamp must lie within `tolerance` seconds of now |
| `static-header` | A header that carries one of the listed values |
| `mtls` | The verified TLS client certificate carries one of the listed DNS names |

## Read the event

The event map selects the tenant, the entity and the source's stamp by JSON
Pointer (RFC 6901) and picks the action by the first rule whose every pointer
holds its value: `upsert`, `remove`, `ignore` or `probe`. A probe, an ignored
event and an event for a tenant the source does not serve are answered `200`
and not stored. An event that lacks a part the map selects answers `400`.

The de-duplication key is the SHA-256 of the parts `dedupe` declares: the
source's event id where it sends one (`webhook-id`, the CloudEvents 1.0.2
`source` and `id`), or the fields that together tell one event from another
where it does not.

## Store first

One transaction stores the event, moves its entity's work item to a new
generation and notifies `ferrobridge_inbound`; then the source gets its
`200`. A repeat of a stored event changes nothing. Above the source's
`limits.max_pending` waiting items, or with the state store down, the intake
answers `503` with `Retry-After`, stores nothing, and the source sends again.

## Coalesce, claim and apply

The work is one item per entity, so ten events for one patient cost one
fetch. A worker claims a due item with `FOR UPDATE SKIP LOCKED` under a
lease, makes its remote calls with no transaction open, and gives the item
back at the generation it saw. An event that arrived during the work leaves
the item pending, so it runs again. A source that is fetched for the current
record ends in the same state whatever order its events arrive in.

The remote calls in flight per source and tenant are bounded by
`limits.concurrency` across every replica: each call holds one leased slot
row in the state store, taken and given back in two short statements.

## Resolve and apply

A worker reads the entity through the source's declared resolution and
applies it through one handler, which feeds the identity source and ensures
the patient's one EHR. [Inbound sources](inbound-sources.md) describes the
resolution and the source templates.

A patient whom the source merged into another one is merged in the identity source too. The merge waits while a registration of
the other patient is on its way, whichever source sent it, and is tried again up to `max_attempts` times. After that it is
parked with the reason `merge-awaits-registration`. While an operator is asked whose one of the two numbers is, the merge waits, and
the answer starts it: at once when it is about the number that ends, and within a minute when it is about the number the merge goes into,
since the bridge does not keep that number for a webhook source. When the message in question is discarded, the merge is parked as
`merge-behind-discarded`. The entry of such a merge shows no numbers, and a retry of several entries runs it with the others.

When the source removed a patient, the bridge tells the identity source nothing. What was registered stays: the
number, the name, the birth date and the EHR. A result that comes later still finds the patient. The
[failures queue](../operate/operator-api.md#get-operatorfailures) asks you to look, as `patient-removed-at-source` in the
state `needs-decision`. That is no failure: nothing is parked, and no notification of a parked item is sent. Dismiss the entry
when the removal is right, or retry it to read the source again. A dismissal is for that removal alone: a later
registration that parks opens the entry again, and so does a removal after the patient was registered again.

A source that declares [`removed_on`](inbound-sources.md#the-resolution) is read when it tells a removal. When it still has the
patient, the deletion can be slow to show, or the patient is back. The bridge registers nobody on the word of a removal: it
reads the source again after each wait of [`[inbound]`](../operate/configuration.md#inbound) `backoff`, up to `max_attempts`
reads (10 in about 17 minutes by default). Then it lists the removal with the words that the source still has the patient. When the
patient is back, retry the entry, and the bridge registers them. So the removal is listed at the first read that no longer
finds the patient, or after the last read. A source that does not declare `removed_on` is not read, and its removal is
listed at once.

When the read of a told removal is refused or gets no answer, the item parks as any other does.

**Before you retry or replay, check that the source still has the same person under this number.** The bridge does not
compare the person. A number that the source gave to somebody else leads to the EHR of the first person, with the name of
the second one in the identity source.

When the wrong person was registered, a dismissal repairs nothing: the EHR, what is stored in it and the entry in the
identity source all stay. Look in the EHR, correct what belongs to somebody else there, and correct the person in the
identity source.

A removal at the source is no request for erasure. For one, follow
[An erased patient](../operate/patient-numbers.md#an-erased-patient).

## Source templates

A source can start from a template shipped under `inbound-templates/`, such
as the one for Nedap Ons; [Inbound sources](inbound-sources.md#source-templates)
lists them and what each needs before you create a source from it.

## Retry, park and replay

A transient failure (the network, a `5xx`, `429` or `423`) runs again after
`backoff`, doubled for each repeat up to `max_backoff`, with jitter, until
`max_attempts`; then the item parks. A refusal parks at once. A parked item
carries a fixed reason that names no value of the record, and an operator
settles it:

- `GET /operator/sources/{id}/parked` lists the parked items.
- `POST /operator/sources/{id}/settle` with `tenant`, `entity`,
  `settlement` (`retry` or `discard`) and a `reason` settles one; the
  operator's subject and the reason are recorded.
  A discard drops one message. A merge behind it stays in the list, as `merge-behind-discarded`
  ([the order of a sender's messages](../operate/hl7v2-face.md#the-order-of-a-senders-messages)).
- `POST /operator/sources/{id}/replay` with `tenant` and `entity`, or with
  `from` and `to` (RFC 3339, the last exclusive), runs the work of one entity,
  or of every entity an event received in that range named, again.

## Recover what an outage lost

A webhook source may retry nothing on its own, so the receiver recovers. A
source declares two steps under `recovery` in its document, and one replica
runs them per source under the lane lease `inbound-recover:<source id>`:

- `redeliver` (`method`, `url`, optional `credentials`, a secret holding the
  PEM client certificate and key, and `after_unavailable`, one when left
  out) asks the source to send its failed events again. It runs when a
  replica first leads the source, and when an accepted event ends a run of
  at least `after_unavailable` `503` answers.
- `reconcile` (`every`, `overlap`, `first`, in seconds, and `polls`) reads
  what changed since a cursor, per enabled tenant with the tenant's
  `credentials`. Each poll names its `url`, the `cursor` query parameter the
  RFC 3339 instant travels in, the `items` pointer to the array of changed
  entities, the `entity` pointer within one item, and the `change` it marks
  (`upsert` or `remove`). Every returned entity's work item is due again at
  a new generation. A tenant's first poll reads from `first` seconds back;
  each next cursor is the instant the poll started, less `overlap`. A
  cursor moves only under the lease generation that read it, so a former
  leader paused past its lease cannot move it.

Each replica looks for due recovery every `[inbound] recovery_tick`.
`POST /operator/sources/{id}/reconcile` runs every poll at once, and
`POST /operator/sources/{id}/redeliver` calls the redelivery step.

## FHIR Subscription notifications

A `fhir-subscription` source receives R4 notifications of the Subscriptions
R5 Backport IG STU 1.1.0 on the same `POST /inbound/{source}`, the
`rest-hook` channel the NL Generic Functions notification page asks for.
The source authenticates with the `header` its `Subscription.channel.header`
carries, with a verified client certificate carrying one of its `mtls`
names, or both. A notification is a `history` Bundle whose first entry is the
`Parameters` subscription status; one that is not answers `400`.

- `subscriptions` maps each subscription reference to the tenant it
  serves; a notification for another subscription answers `200` unstored.
- A handshake records the subscription. Every notification records its
  status.
- Each event of an `id-only` or `full-resource` notification becomes one
  work item: the focus when it is a `Patient`, else the carried resource's
  `subject` or `patient`, else the focus, which the worker reads. The key is
  the subscription and the event number, so an event sent twice is stored
  once.
- An event count beyond the highest event stored, from a heartbeat or a
  notification, and an `empty` event, which names no focus, are a gap. The
  replica that leads the source's recovery calls
  `Subscription/{id}/$events` with `eventsSinceNumber`, `eventsUntilNumber`
  and `content=id-only` for each gap and stores what it returns. A relative
  subscription reference resolves against `base`, and the call presents the
  tenant's `credentials`.
