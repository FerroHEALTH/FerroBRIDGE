<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The operator console

The FerroBRIDGE Console is a separate binary, `ferrobridge-console`, that
serves a web console in front of the bridge. It is a Laravel for Rust app
whose pages are React components drawn with FerroUI, the FerroHEALTH
family's component library. Its server calls the bridge over the bridge's
operator API with the signed-in operator's own access token, so the bridge
checks that token as it checks any other client's. The console keeps no
clinical record and shows no clinical value. No specification governs the
console: it is FerroBRIDGE's own design.

## Configuring and checking it

The console reads its own file, the one `FERROBRIDGE_CONSOLE_CONFIG` names,
with `FERROBRIDGE_CONSOLE__<SECTION>__<KEY>` variables over it, through the
FerroHEALTH family's loader. A secret is set inline or through its
`<key>_file` sibling, whose trailing line ending is removed. The file holds
five sections:

```toml
[server]
trusted_proxies = ["10.0.0.5"]

[site]
organisation = "Acme Hospital"
profile_url = "https://smart.example.org/profile"
products = [{ id = "ferroterm", name = "FerroTERM", url = "https://term.example.org/" }]

[bridge]
base_url = "https://bridge.example.org/"
timeout = "30s"
min_version = "1.3"

[oidc]
issuer = "https://idp.example.org/realms/ferrobridge"
client_id = "ferrobridge-console"
client_secret_file = "/run/secrets/console-client-secret"
redirect_uri = "https://console.example.org/auth/callback"

[session]
idle_timeout = "30min"
```

`[server] trusted_proxies` names the proxies that end TLS in front of the
console, each an address or a CIDR block ([Serving it over HTTPS](proxy.md)).
It is empty by default, and a forwarded header from any other address is
ignored. The console reads `X-Forwarded-For` and `X-Forwarded-Proto` and no
other forwarded header. `[site]` names what the frame shows: the organisation under the product, the
operator's profile page at FerroSMART, and the other FerroHEALTH consoles
the site runs, for the product switcher. `[bridge]` names the bridge the
console calls: `base_url`, `timeout` and `min_version`. A call to an `https`
bridge speaks TLS 1.3 alone and offers X25519MLKEM768 first, as every
FerroHEALTH client does; `min_version = "1.2"` lowers the floor for a bridge
behind a proxy that cannot speak TLS 1.3 (RFC 9325 §3.1.1).

Laravel for Rust reads the rest from its own variables: `APP_KEY` (the key
that seals the session cookie, `base64:` and 32 random bytes in base64),
`APP_URL` (the address operators open), `SERVER_HOST` and `SERVER_PORT`
(where the console listens), and the log's `LOG_LEVEL` and `LOG_FORMAT`.

The console logs to standard output, at the level `LOG_LEVEL` or `RUST_LOG`
sets (`info` by default). `LOG_FORMAT` is `json` in the image and `text`
elsewhere. It writes one line for each request, with the method, the route's
template, the status, the duration and the request's id, and no line names a
path or a query. An error line of the framework carries no request id, so
match it to its request by time. The console exports no traces and no
metrics.

`ferrobridge-console config check` reads the file and checks every section
without contacting the provider, and exits 1 naming the key it refuses.
`ferrobridge-console healthcheck` asks the console on loopback for `GET /up`
and exits 0 only on `200`; the image's `HEALTHCHECK` runs it.

## Signing in

Operators sign in at your OpenID Provider. The console is an OAuth 2.0
client that uses the authorization code grant with PKCE (`S256`, RFC 7636)
and checks the ID Token against the provider's JWK Set, its issuer, its
audience and the sign-in's `nonce` (OpenID Connect Core 1.0 §3.1.3.7).
Register the console at the provider with:

- the redirect URI `https://<console>/auth/callback`;
- the post-logout redirect URI, when you set one;
- a client secret, when you run the console as a confidential client.

Then configure `[oidc]`:

```toml
[oidc]
issuer = "https://idp.example.org/realms/ferrobridge"
authorization_endpoint = "https://idp.example.org/realms/ferrobridge/protocol/openid-connect/auth"
token_endpoint = "https://idp.example.org/realms/ferrobridge/protocol/openid-connect/token"
jwks_uri = "https://idp.example.org/realms/ferrobridge/protocol/openid-connect/certs"
client_id = "ferrobridge-console"
client_secret_file = "/run/secrets/console-client-secret"
redirect_uri = "https://console.example.org/auth/callback"
offline_access = true
end_session_endpoint = "https://idp.example.org/realms/ferrobridge/protocol/openid-connect/logout"
post_logout_redirect_uri = "https://console.example.org/"
```

With `issuer` alone the console discovers the provider's endpoints when it
starts (OpenID Connect Discovery 1.0), and each endpoint you write takes the
place of the discovered one. `config check` never contacts the provider: it
checks the written keys, and builds the sign-in only when the authorization,
token and key-set endpoints are all written. `revocation_endpoint` names
where a sign-out revokes the operator's token (RFC 7009), `tls.trust_roots_file` adds PEM
trust roots for a provider behind a private certificate authority (or
`tls.trust_roots_without_revocation_file` for one that publishes no
revocation service)
(`tls.client_identity_file` and `tls.min_version` complete the table),
`timeout` (default `"10s"`) bounds one call to the provider, and
`algorithms` lists the signature algorithms an ID Token may be signed with,
ML-DSA-44, ML-DSA-65 and ML-DSA-87 among them (RFC 9964); unset, the
console's own list applies. No symmetric algorithm and no `none` is
accepted.

In place of a client secret, `private_key_file` (or `private_key`) with
`kid` names the key the console signs an RFC 7523 client assertion with at
the token endpoint (`private_key_jwt`, SMART App Launch 2.2.0, Client
Authentication: Asymmetric). The console refuses to start when the provider
does not offer `private_key_jwt` or no signing algorithm of that key.
`[oidc.launch]` takes SMART App Launch 2.2.0 launches:
`trusted_issuers` lists the FHIR base URLs an EHR launch at `GET /launch`
may name as its `iss`, `audience` is the `aud` a standalone sign-in asks
with, and `context_scopes` the `launch/<type>` scopes both ask for. Left
empty, the console signs in by OpenID Connect alone and refuses every EHR
launch.

The access token the provider issues is the one the bridge receives, so its
audience and scopes must be ones the bridge's `[auth]` accepts, the console
must be a client the provider registers for the bridge, and the operator API
needs the operator scope (see
[The operator API](operator-api.md)).

## Sessions

The sign-in and the session are those of `ferrohealth-session`, the crate
every FerroHEALTH console signs in with. The browser holds one `HttpOnly`,
`SameSite=Lax` cookie, under the `__Host-` prefix, and never a token. With
`offline_access = true` the provider issues a refresh token, and the console
refreshes the access token on its server shortly before it expires. A
refresh the provider refuses ends the session, and the operator signs in
again; a provider that does not answer leaves the session for the next
request to try again. Without a refresh token the session ends when its
access token expires. `[session]` sets the store, the bounds and the
timeouts:

| Key | Default | Meaning |
|---|---|---|
| `store` | `"memory"` | `memory`, the one store, keeps sessions in the console's process |
| `secure_cookie` | `true` | Cookies carry `Secure` and the `__Host-` prefix; `false` only for a console on `http` loopback |
| `sign_in_timeout` | `"5min"` | How long a started sign-in waits for the provider |
| `max_sign_ins` | `1000` | Pending sign-ins a `memory` store holds; a new one drops the oldest |
| `idle_timeout` | `"30min"` | How long a session lives without activity |
| `absolute_timeout` | `"12h"` | How long a session lives from its sign-in; at least `idle_timeout` |
| `max_sessions` | `10000` | Sessions a `memory` store holds; a sign-in past it is refused |

A `memory` store loses its sessions on a restart, so every operator signs in
again, and replicas behind a load balancer need sticky sessions.

A signed-in page carries FerroUI's session watch. It asks `GET /session`,
which reads what the session has left and never counts as activity, and
warns two minutes before the idle timeout with Stay signed in, which posts
to `/session` to extend it. When the session ends, every tab of the console
leaves for the sign-in, which signs in and comes back to the page the
operator was on (`/login?return=<page>`).


## The console's pages

A signed-in operator reads a sidebar and a top bar. The sidebar groups
Bridge (Overview and Connections), Mapping (Mappings, Templates, Test and
Versions) and Operations (Runs, Failures and Audit trail), with Settings and
Help at its foot and the user menu below them: Profile, Preferences, the
language and the theme, Keyboard shortcuts and Log out. Failures carries
the count of open failures when the bridge keeps a queue. On a phone the
sidebar is a menu sheet, and every list fits the screen: its secondary
columns sit under the row's first cell, and the rest are left out. The top
bar holds the breadcrumb, the bridge's status and ⌘K, which opens every
page by its title. The status is a word as well as a colour, from the
bridge's readiness document: `Bridge up`, `Bridge degraded`, `Bridge not
ready` or `Bridge unreachable`.

The console draws each page in the browser from the props its server sends,
and every page's history entry is encrypted, so the browser's back button
never shows a page after its session ended. Every answer carries
`Cache-Control: no-store` and `Referrer-Policy: no-referrer`, and no link
loads a page ahead of a click.

- **Overview** (`/`): four figures (the mappings running, today's records
  against yesterday's, the open failures with when the newest was last seen,
  and the connections up), then what needs the operator (a connection whose
  readiness check is not up, a mapping file with errors or warnings, a
  change-feed consumer holding parked events, a run that refused records and
  a revision waiting to be applied), the records mapped per hour to FHIR and
  to the OMOP CDM and the HL7 v2 messages accepted, over the last 24, 12 or
  6 hours, the FHIR facade, the OMOP ETL, the HL7 v2 listener and the change
  feed (its consumers following and its parked events), each with its state
  and a link to its page,
  and the five newest OMOP ETL runs (`GET /operator/overview`, `GET
  /health/info`, `GET /operator/failures` and `GET /operator/etl/runs`, which
  need `[operator] enabled = true` and an operator token that carries the
  operator scope). A bridge without a failures queue says so on its figure,
  and one without an OMOP ETL shows no runs. Review failures leads to the
  failures queue.
- **Runs** (`/runs`): the OMOP ETL runs the bridge keeps, newest first, with
  the rows each wrote and the records it refused as a chart of the newest
  50, a table that pages over every recorded run and filters by state (going on,
  finished, with refusals, broken off, never ended) and kind, and Run now (`GET` and `POST /operator/etl/runs`). A bridge without an OMOP ETL says so. A start goes
  back to the list with a notice, since a run shows there from its start,
  and a run that is going on already is a notice too.
- **A run** (`/runs/{run}`): its state, with what stopped a run that broke off, and
  for a finished run its facts, the records it refused (reason,
  composition, mapping, column and element), the rows it wrote and removed
  per table, the deletion check, Download report
  (`/runs/{run}/report`, the run's document as a file) and Retry of its
  refused records (`GET /operator/etl/runs/{run_id}` and `POST
  /operator/etl/runs/{run_id}/retry`).
- **Failures** (`/failures`): the failures queue by tab, Open, Resolved and
  Dismissed, each with its count, newest seen first (`GET
  /operator/failures`). Each row names the reason, the failure and its
  record by id, the lane and the mapping. On the open tab a row adds when it
  was first seen, the tries and the state, with Last seen and Assigned to
  behind the View menu; on Resolved and Dismissed it names who or what
  settled the failure, why and when. A failure the last run did not read says so, and
  the open tab with no failure names the last ETL run and its state. The list filters by lane and by the
  mappings the tab holds, and the open tab by state. Selecting failures on the open
  tab offers Retry, Assign and Dismiss: a retry and a dismissal ask for a
  reason, an assignment picks one of the operators who signed in (`GET
  /operator/operators`), and each goes back with a notice of how many
  failures the bridge reached (`POST /operator/failures/retry`, `/dismiss`
  and `/assign`). A bridge without a failures queue says so.
- **Patients to look at** (`/failures/patients`): the registered patients whose given name or birth date changed, or of
  whom the patient index warned, newest first, with what it can mean and what to do (`GET /operator/patients-to-look-at`). It
  shows those who can be another person, or one kind you pick, with how many there are of it. Nothing failed, so there is
  nothing to retry or dismiss. A bridge without `[inbound]` says so.
- **A failure** (`/failures/{failure}`): why it failed and what to do in its
  state, where it failed (mapping, column and element), the record by id
  only, the diagnostic as the bridge reported it, the similar open failures,
  its history and a note (`GET /operator/failures/{id}` and `POST
  /operator/failures/{id}/notes`), with Open mapping when a file of the
  running set holds the mapping. Retry is the primary action and Assign
  and Dismiss sit in the More menu while it is open.
- **Connections** (`/connections`): every system the bridge talks to or
  listens for, with its address, direction, the lanes that use it, today's
  calls where the bridge counts them, its state and when it was last
  checked, and Check all (`GET /operator/connections`, each
  `GET /operator/connections/{id}` and `POST /operator/connections/check`).
- **A connection** (`/connections/{id}`): its state, the keys of its
  section of the running configuration with where each value came from (a
  secret by its state alone), its last health checks, today's calls by
  operation and Check now (`GET /operator/configuration` and `POST
  /operator/connections/{id}/check`). A check's reason stays on the bridge.
- **FHIR server** (`/connections/fhir`, `/capability` and `/security`): the
  facade's requests today, its latency, the refused share and the requests
  per hour, the resource types its `CapabilityStatement` declares with the
  mappings that serve them, the issuers and the top refusals; the
  capability as `GET /fhir/metadata` answers it; and the issuers, the
  transport and today's requests by SMART scope (`GET /operator/facade` and
  `/operator/facade/security`). A bridge that mounts no facade says so.
- **OMOP database** (`/connections/omop`, `/tables` and `/vocabulary`):
  whether the database answers, its rows, persons and rows at concept 0, the
  largest tables, the connection and the loaded vocabulary; every table with
  the last run's rows; and the loaded vocabularies with how to load one with
  `ferrobridge vocab load` (`GET /operator/omop`, `/tables` and
  `/vocabulary`). A bridge with no `[cdm]` says so.
- **HL7 v2** (`/connections/hl7v2`): the listener's state and address,
  today's messages by type with how many were accepted and refused (a
  refused count leads to the failures queue) and when the last was
  answered, the `[hl7v2]` settings, and the concept maps the face runs with
  their kind, ends, origin, rows and messages (`GET /operator/hl7v2` and
  `/operator/hl7v2/concept-maps`). Check now checks the listener. Test FHIR to
  openEHR opens the test of the mappings a message's Bundle goes through. A bridge
  that runs no face says so.
- **Change feed** (`/connections/change-feed`): the parked events with the
  consumer, the cause, the passes and when each was parked, with Replay,
  which asks for a reason (`POST /operator/events/{consumer}/parked/{id}/retry`);
  the consumers with their position, published messages, last publish and
  state; the bound queues; and the newest failed pass (`GET
  /operator/events`). A bridge whose lane is off says so.
- **Mappings** (`/mappings`, `/omocl`, `/files` and `/diagnostics`): the
  running set by mapping, with its language, template, target, owner and
  state, filtered by state, language and owner; the OMOCL mappings with the
  OMOP table and the rows of the last run; every file with its check; and
  what the last load reported per file, with what it read and the running
  version (`GET /operator/mappings`, `/operator/state` and
  `/operator/revisions`). Reload set reloads the set
  (`POST /operator/reload`).
- **A mapping file** (`/mappings/flow/{path}`, `/source/{path}` and
  `/program/{path}`): the flow, a view-only graph from the openEHR source
  through the file's mappings and terminology look-ups to its FHIR or OMOP
  targets, each node with its count and open issues and the picked one's
  fields beside it; the file's text with the lines its diagnostics name,
  its facts and diagnostics; and the program the load compiled from it, step
  by step (`GET /operator/programs/{path}/graph`,
  `/operator/mappings/{path}` and `/operator/programs/{path}`). Below 40 rem
  the flow is an outline of the same nodes. A file the installation
  provisioned is read-only.
- **The editor** (`/mappings/edit/{path}` and `/mappings/new`): a draft of a
  console file, checked against the running set without writing anything,
  and saved with a reason, replacing the digest it was opened at
  (`POST /operator/mappings/check` and `PUT /operator/mappings/{path}`).
  The bridge refuses a draft the set does not compile with, and the editor
  shows why. When somebody else saved the file since, the editor shows the
  newest text against your draft and saves nothing until you start from the
  newest text or keep your draft.
- **Templates** (`/templates`): the operational templates the running set
  compiled against, filtered by state, with where each came from, its
  archetypes, contexts and OMOCL files and its state; the picked template's
  archetypes and the contexts and OMOCL files that name it, each linked to
  its file (`GET /operator/templates` and `GET /operator/mappings`). Fetch
  from CDR reloads the set, which reads every template a context names
  afresh (`POST /operator/reload`).
- **Test** (`/test`, `/test/to-omop`, `/test/to-openehr` and
  `/test/validate`): a synthetic sample run in one direction, openEHR to
  FHIR, openEHR to OMOP, FHIR to openEHR or a validation against a profile,
  with what the bridge answered: the Bundle, the rows each CDM table would
  get with the refusals, the composition in its canonical or FLAT form, or
  the `OperationOutcome`. A sample is a template's generated example
  (`GET /operator/templates/{id}/example`), a saved test case or text you
  paste. A run posts it to the direct form of `$tofhir` or `$toopenehr`, to
  `POST /operator/omop/transform` or to `POST /operator/validate`, and a
  saved case runs on the bridge (`POST /operator/test-cases/{id}/run`),
  which compares its output with the expected one; the page then shows the
  difference line by line. Save as test case keeps the sample with the
  output it gave (`POST /operator/test-cases`). Nothing is committed, and
  only a saved case is kept. A bridge without a state store keeps no test
  cases, and the page offers none.
- **Versions** (`/versions` and `/versions/{revision}`): every recorded
  version of the console files, with its origin, author and state, and the
  files it changes against the running one; Apply or Roll back with a
  reason, Export as a ZIP, and Import of such a ZIP, kept or applied at once
  (`GET /operator/revisions`, `/{id}`, `/{id}/diff` and `/{id}/export`,
  `POST /operator/revisions/{id}/apply` and `/import`). A bridge without a
  state store keeps no versions and says so.
- **Audit trail** (`/audit`): every change an operator made through the
  console and every sign-in, newest first, with the actor, the action, its
  object by ids and the reason; the Actor, Action and Date filters, and
  Export CSV of the selection (`GET /operator/audit` and
  `/operator/audit.csv`), every action of it. A day is a day in the time zone
  the page shows times in: the one of your Preferences, else the browser's.
  A bridge without a state store keeps no trail and says so.
- **Settings** (`/settings`, `/settings/users`, `/settings/notifications`
  and `/settings/logging`): the `general`, `notifications` and `logging`
  registers (`GET /operator/registers/{register}`), each beside what the
  configuration file sets, which shows its source and stays read-only.
  General names the bridge and switches each running lane off and on;
  Notifications picks the events and where they go, with Send a test
  message (`POST /operator/notifications/test`); Logging sets the level of
  the bridge's own lines, and Debug falls back to Info after an hour. A save
  sends the whole document with the version it read in `If-Match`
  (`PUT /operator/registers/{register}`), so a save over a newer version is
  refused, and the audit trail records it. Users and roles lists who signed
  in, with the FerroSMART groups their token carried
  (`GET /operator/operators`). A bridge without a state store keeps no
  register and says so.
- **Preferences** (`/preferences`): the operator's language, theme, density,
  date format, time zone and single-key shortcuts, kept in this browser: the
  theme in its local storage and the rest in one encrypted cookie, so they
  outlive a sign-out and hold nothing about a patient. `G` then a letter
  opens Overview, Connections, Mappings, Runs, Failures or Help.
- **Help** (`/help`): search the book, the first tasks, the guides, the
  keyboard shortcuts, a diagnostic to copy into a report, and About with the
  console's version and the bridge's version, build and pins
  (`GET /health/info`). A bridge that does not answer leaves its part out.

![The Overview of a busy day](img/console/overview.png)

The Overview over a synthetic bridge whose OMOP database answers degraded.

A path the console does not serve answers its Not found page, a bridge that
refuses the operator's token answers the Forbidden page with the bridge's
status, and a bridge that does not answer answers the Unavailable page with
the request id.

## Signing out

Sign out, in the user menu, is a `POST` to `/logout`. It ends the session
and, when `end_session_endpoint` is set, sends the browser to the provider
with the ID Token hint (OpenID Connect RP-Initiated Logout 1.0); without
one it lands on `/signed-out`, whether or not the console has a provider.
When the provider has a revocation endpoint, the sign-out revokes the
operator's refresh token, or its access token when it has none (RFC 7009).
The console takes a `POST` only with the CSRF token of its own pages; an
expired form goes back to its page with a notice.
