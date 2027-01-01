<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The outbound FHIR lane

The outbound FHIR lane pushes each change in the CDR to a FHIR R4 server as
it happens: every composition a contribution changed is mapped to FHIR
through the loaded FHIRconnect programs and delivered to the endpoint you
configure. No specification governs the lane: it is FerroBRIDGE's own design.

The lane is a consumer of the [change feed](change-feed.md), so it runs
against any CDR, and it maps through the [FHIR facade](fhir-facade.md)'s
programs and identity map, so a resource the lane delivers has the content and
the subject a facade read of it answers. Its id is the one of a read as well, with
one exception: a laboratory result or specimen goes out under the id it has beside
its report, which is not the id a search for `Observation` or `Specimen` gives
([#3397](https://github.com/FerroHEALTH/FerroBRIDGE/issues/3397)). The lane is off by
default and is switched on with `[change_feed]`, `[facade]` and `[fhir_outbound]`
([configuration](../operate/configuration.md#fhir_outbound)).

The lane sends what the facade can map, so it needs what the facade needs: a
mapping, and its template in the CDR
([What works today](../evaluate/what-works-today.md)).

**The lane carries identifiable clinical data.** Every resource names its
patient. Point it only at an endpoint that is allowed to hold that data, over
TLS, and keep it apart from any stream that carries identifiers alone, such as
the [events lane](events.md). The server logs a warning naming the endpoint
host each time it starts the lane.

## What one event delivers

Each event becomes one FHIR R4 `transaction` Bundle posted to the endpoint's
base ([R4 http.html, transaction](https://hl7.org/fhir/R4/http.html#transaction)):

- **A created or updated composition:** the lane reads its latest version
  from the CDR and maps it. Every resource it maps to is a `PUT [type]/[id]`
  entry, carrying its `id`, `meta.versionId` (the composition's
  `version_tree_id`) and `meta.source` (the CDR URL of the composition
  version). A resource the composition's earlier delivery carried and this
  version no longer maps to is a `DELETE` entry.
- **A [draft](fhir-facade.md#drafts):** the finished version below it. With none,
  nothing is sent until the author finishes it, and what an earlier release sent
  of the draft is a `DELETE` entry.
- **A composition marked `inactive`**, so no longer valid for use: a `DELETE` entry for every
  resource its last delivery carried, the same as for a deletion. The receiver is given no reason,
  and cannot tell it from a deletion. Once a later version is `complete`, its resources are `PUT`
  entries again, with the same ids ([what else leaves it out](fhir-facade.md#drafts)).
- **A deleted composition:** a `DELETE` entry for
  every resource its last delivery carried.
- **An erasure** of a composition or of a whole EHR: a `DELETE` entry for
  every resource the lane delivered for it.

The lane keeps a record of what it delivered for each composition in the
state store ([`[state]`](../operate/configuration.md#state)), identifiers
only, so a deletion and an erasure can retract what the content no longer
shows.

## Delivery guarantees

- **Each effect once:** exactly-once delivery to a remote endpoint is not
  possible, so the lane combines three parts. Every entry is an idempotent
  `PUT` or `DELETE`, so a delivery sent again changes nothing at the
  endpoint. One replica leads the lane at a time, under its lease
  ([one leader per reader](change-feed.md#one-leader-per-reader)). After the
  endpoint answered `2xx`, one transaction writes the delivery record and
  moves the lane's watermark under its lease generation. A lane stopped
  before the endpoint answers, or after it answers and before that
  transaction, sends the same Bundle again; a lane stopped after it sends
  nothing again.

```mermaid
sequenceDiagram
    participant L as Outbound lane (leader)
    participant E as FHIR endpoint
    participant S as State store
    L->>E: transaction Bundle (PUT and DELETE)
    E-->>L: 2xx
    L->>S: one transaction: delivery record and watermark, fenced by the lease
    Note over L,S: a stop before this commit redelivers the same Bundle
```
- **A failure that may pass** (no answer, `401`, `408`, `429`, a `5xx` to
  anything but a deletion, the CDR or the terminology server not answering) leaves the event to be read
  again on the next pass, and never counts toward parking it.
- **A refusal of the content** (any other `4xx`, a composition no mapping
  admits) is retried `[change_feed] max_attempts` passes and then parked in
  the dead-letter store, where the operator API and the console can inspect
  it and retry or discard it.
- **A deletion the endpoint refuses** (a server may answer `409`, or fail with a `500`, for a
  resource that something still refers to) never holds back anything else of the event. The lane sends
  the resources of the event without the deletions, and then each deletion on its own, also when
  the event has deletions alone. When one is refused again, the event is parked, and its cause
  names each resource that stays at the endpoint. Remove what refers to it there, then retry the
  event; the next version of the composition tries the deletion again too.
- **A `5xx` to a deletion** is a refusal once the endpoint took something else of the event. When it
  took nothing, a `502`, `503` or `504` leaves the event waiting, as a server that is down does. After any
  other `5xx`, such as a `500`, the lane reads the resource (`GET [type]/[id]`): a `410` says that it is
  gone already, another answer that the endpoint is up and refused, and a failure that may pass leaves
  the event waiting.
- **Nothing missed goes unsaid:** when the reference CDR [removed events the
  lane had not read](change-feed.md#when-events-were-removed-unread), the lane
  delivers what was committed since and retracts what was deleted.
- **No resource without a subject:** a composition of an EHR the identity map
  binds to no patient, or a resource of a type that names its subject and
  carries none, is refused and parked; nothing of the event reaches the
  endpoint.
