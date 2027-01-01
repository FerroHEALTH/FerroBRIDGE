<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Configuring the server

FerroBRIDGE reads its defaults, an optional TOML file, environment variables
over it, and the `--set key=value` pairs of the command line last, through the
FerroHEALTH family's loader (`ferrohealth-config`), so every FerroHEALTH
product reads its configuration the same way. Nothing else configures the
process. No specification governs this; it is FerroBRIDGE's own design.

<!-- toc -->

## Where the file comes from

`ferrobridge serve --config /etc/ferrobridge/config.toml` names the file. With
no flag, `FERROBRIDGE_CONFIG` names it. With neither, the defaults below stand
and the server serves with no upstream configured. `--set` sets one key over
the file and the environment, and repeats:

```sh
ferrobridge serve --set server.listen=0.0.0.0:8080 --set telemetry.format=json
```

## Checking a configuration before a restart

`ferrobridge config check` reads the configuration exactly as `serve` would,
prints the running tree one key per line with where each value came from (the
default, the file, the environment or a `--set`), with every secret shown as
`***`, and then resolves it as `serve` does. It exits 0 when `serve` would
start, and 78 with every refusal on stderr when it would not:

```sh
ferrobridge config check --config /etc/ferrobridge/config.toml
```

## Checking the whole set-up

`ferrobridge check` asks every server your configuration names whether it has
what the bridge needs, and says what to do for each thing that is missing. It
changes nothing: it stores no template, makes no table and asks for no pseudonym.
Run it with the configuration of the server, on the machine the server runs on:

```sh
docker compose exec ferrobridge /usr/local/bin/ferrobridge check
```

```text
ok       CDR: https://cdr.example.org/openehr/v1/ answers, and takes the sign-in
MISSING  Templates in the CDR: the CDR lacks ferrobridge_laboratory_report.v1.1.0
         to do: set [mappings] store_templates = true, or load the files of `ferrobridge mapping templates --directory templates hl7v2-laboratory`
1 thing is missing.
```

| Part | What it asks |
|---|---|
| CDR | whether it answers and takes the sign-in, and holds the templates of your shipped sets as shipped |
| Patient index | whether it answers for each domain of `[identity_source] source_domains` |
| Terminology server | whether it answers and, with `[hl7v2]` on, holds the maps of the HL7 tables |
| State store | whether the database answers and, with `[hl7v2]` on, names a sender with its patient domains |
| OMOP database | whether it answers, has its tables and holds a vocabulary |

A part your configuration does not name is left out. The exit code is 0 when
nothing is missing and 1 otherwise, and `--format json` writes the same as JSON.
It does not check your mappings (`ferrobridge mapping check` does), nor whether a
sender can reach the bridge.

## How an environment variable maps to a key

Prefix `FERROBRIDGE__`, then the dotted key with two underscores between
levels. Case does not matter; single underscores inside a key name stay as
they are.

```text
FERROBRIDGE__SERVER__LISTEN                      -> [server] listen
FERROBRIDGE__CDR__ENDPOINT__URL                  -> [cdr] endpoint.url
FERROBRIDGE__CDR__ENDPOINT__RETRY__MAX_ATTEMPTS  -> [cdr.endpoint.retry] max_attempts
```

A value takes the type of the key it sets. A string key takes the text as it
is, whatever its characters: `FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__USER=12345` sets
the user name `12345`, and `true` or `1.5` stay text too. Quotes are part of
the value, so do not add any. A number, boolean or array key reads the text as
TOML syntax: `5` is the number 5, `true` is a boolean and `["a","b"]` is an
array. Text that does not read as the key's type is refused at boot, naming
the key.

## The sections

The [configuration reference](../reference/configuration.md) lists every
key with its type, its default, the environment variable that sets it and
its description, generated from the configuration types. The sections below
explain what each lane needs and how its keys work together. A secret also
accepts a `<key>_file` sibling naming a file the server reads once at boot,
with its trailing line ending removed; an empty file is refused.

### `[server]`

The section is the FerroHEALTH family's (`ferrohealth-server`).

`[server.tls]` serves the listener over TLS: `certificate_file` and
`key_file` (PEM), `client_auth` (`none`, `optional` or `required`) with
`client_ca_file`, `reload_interval` (unset, only `SIGHUP` reads the files
again), `healthcheck_identity_file` for `ferrobridge healthcheck` against a
listener that asks a client certificate, and `min_version` (`"1.3"` unless
lowered to `"1.2"`). Without it the listener speaks plain HTTP behind a proxy
that terminates TLS. `[server.caller_rate]` is refused: the bridge limits no
caller's rate; bound the server with `max_concurrent_requests`.

### `[telemetry]`

The section is the FerroHEALTH family's (`ferrohealth-telemetry`).

Nothing else about a request is logged. Add a name to
`logged_query_parameters` only for a parameter you know carries no identifying
content.

`[telemetry.otlp]` exports the traces and the metrics to an OpenTelemetry
collector over OTLP/gRPC:

The bridge reads `tls` with the family's outbound TLS reader and dials an
`https://` collector over it. Every outbound `tls` table of the bridge
verifies a peer by its root. A chain to a root of `trust_roots_file` is
verified by webpki on every operating system, ML-DSA certificates included,
and a connection opens only once a revocation check cleared it: the check
runs at the start and every 4 minutes, and it fails closed when no CRL or
OCSP source answers. A chain to a root of
`trust_roots_without_revocation_file` is trusted with no revocation check,
and the start names those roots. Any other chain goes to the platform's
verifier. TLS material beside an endpoint that is not `https://` refuses the
start.

### The console

Two more variables set the console for one run, and they win over the file
and over `FERROBRIDGE__TELEMETRY__FORMAT` and `FERROBRIDGE__TELEMETRY__FILTER`:

| Variable | Sets | Values |
|---|---|---|
| `FERROBRIDGE_LOG_FORMAT` | `[telemetry] format` | `auto`, `json` or `pretty`; any other value refuses the start with exit 78 |
| `RUST_LOG` | `[telemetry] filter` | A `tracing` filter directive such as `debug,hyper=warn` |

```sh
FERROBRIDGE_LOG_FORMAT=pretty RUST_LOG=debug ferrobridge serve
```

`auto` writes `pretty` on a terminal and `json` anywhere else, so a container
or a log pipeline gets one JSON object per line with no configuration.
`pretty` writes colour on a terminal unless `NO_COLOR` is set. In `pretty`, a
carriage return or line feed inside a logged value is written as the two
characters `\r` or `\n`, so no value can start a second line; `json` escapes
it inside the string.

Under `pretty`, `ferrobridge serve` prints the family's banner to stdout
before the first log line: the wordmark, the version with the commit, the
build instant and the compiler, the product line, the maintainer and the site,
the pins this build serves, and each lane with the hosts it reaches. A host is the URL's
host and port and never its user information. Under `json` nothing but log
lines reaches stdout.

The first boot events describe the process:

| Event | Fields |
|---|---|
| `console` | `format` (the rendering in effect), `colour`, `filter` |
| `build` | `version`, `commit`, `built_at`, `rustc`, `openehr_crates`, `fhir_types` |
| `lane` | `lane` (`facade`, `operations`, `etl` or `terminology`), `enabled`, `identifiable`, and where set `cdr_host`, `terminology_host`, `cdm_host`, `cdm_schema`, `bridge_schema`, `contexts`, `programs`, `templates` |

`listening` is the last boot event of the lanes, and the
[usage report](usage-report.md)'s one line, `usage report ON` or
`usage report OFF` with the reason, follows it. The `etl` lane reports what
`ferrobridge etl run` would reach; `serve` never runs it.

`GET /health/info` answers the same build facts and pins as JSON, so a scraper
reads what the banner shows:

```json
{
  "product": "FerroBRIDGE",
  "version": "0.0.3",
  "build": {
    "commit": "0123456789abcdef0123456789abcdef01234567",
    "commit_short": "0123456789ab",
    "built_at": "2026-01-01T00:00:00Z",
    "rustc": "rustc 1.100.1 (20ddd0171 2026-11-25)"
  },
  "pins": [
    { "name": "FHIRconnect", "version": "v1.0.0" },
    { "name": "FHIR", "version": "R4 (4.0.1)" }
  ]
}
```

The pin list is shortened here; the route lists every pin the banner prints.
`built_at` is the `SOURCE_DATE_EPOCH` instant when the build sets one, and the
commit is `unknown` for a build outside a git checkout.

### `[cdr]`

The openEHR CDR lane. Absent, the bridge holds no CDR client and readiness
reports no CDR indicator. This section reaches identifiable data, and the
server says so once at start-up, naming the section and never a value.

### `[cdr.endpoint.retry]` and `[terminology.endpoint.retry]`

For the CDR, the bridge calls through the generated ITS-REST client of the
`openehr-its` crate, and the three keys are that client's retry budget. Only a
`GET`, `PUT` or `DELETE` is sent again, after a failure to connect, a
timeout, or a `5xx` other than `501`; a `POST` is sent once. A `401`, a `403`
and a status the operation does not document are never retried.
`[cdr.endpoint] timeout` is the per-request timeout of the client's HTTP engine, two
minutes at most: an HL7 v2 message that has no answer of the CDR holds its document or
patient for five minutes, and its commit has to be over by then.

`[cdr] demographic` turns on the client of the ITS-REST 1.1.0 Demographic API,
DEVELOPMENT: the reads, creates, updates and deletes of `PERSON`,
`ORGANISATION` and `ROLE`, and the facade serves every party context's
resource type from it ([Party resources](../integrate/fhir-facade.md#party-resources)).
With the key off, a party context of your own is a boot refusal, and a
shipped set runs without its party contexts. To recognise a patient whom the
CDR holds already, the bridge also needs a `system_query` for `Patient` under
[`[facade.party_search]`](#facadeparty_search). Without one a `POST Patient` stores such a patient
a second time, and the bridge warns of that at its start. A Release
1.1.0 `PARTY` may carry `reverse_relationships`, which the development line
removed; the bridge drops the member before it reads the party and counts the
entries it dropped. Each entry restates a relationship the demographic
repository already holds (RM Demographic IM Release 1.1.0 §2.2.1).

### `[cdr.endpoint.credentials]` and `[terminology.endpoint.credentials]`

The bridge authenticates to an upstream in one of two modes: RFC 7617 basic
authentication with `user` and `password`, or a token it obtains itself with
the OAuth 2.0 client credentials grant
([`[cdr.endpoint.credentials.oauth]` and `[terminology.endpoint.credentials.oauth]`](#cdrendpointcredentialsoauth-and-terminologyendpointcredentialsoauth)). It takes no static
bearer token: a `bearer_token` key is an unknown key and refuses the start.
An inline value beside its `_file` sibling is a boot error too.

The table is the one `ferrohealth-smart`, the FerroHEALTH resource-server
crate, defines for every upstream of every product. A `password` without a
`user` is a boot error, and so is a `user_file` key: the user-id is read
inline only.

The user and the password become the `Authorization` header of every call,
`Basic` over `user:password`.

### `[cdr.endpoint.credentials.oauth]` and `[terminology.endpoint.credentials.oauth]`

The bridge can obtain its token for the CDR, and for the terminology server,
itself with the OAuth 2.0 client credentials grant (RFC 6749 §4.4) and renew
it before it expires. The bridge always reaches an upstream under its own
token for that upstream's audience and never forwards a caller's token,
because an access token names the resource server it is for (RFC 9068 §4).
Setting the section beside `user` is a boot error. The two sections take the
same keys, and each lane keeps its own token.

Use this section when the FHIR facade and the CDR are separate audiences of
one authorization server. Callers then hold tokens for the FHIR audience, and
the bridge obtains and renews its own for the CDR's. Set `audience` or
`resource` to whichever parameter that authorization server reads to select
the CDR. A terminology server that checks tokens, such as one that validates
SMART tokens on writes, takes the same arrangement under
`[terminology.endpoint.credentials.oauth]`.

Set exactly one of `token_endpoint` and `issuer`; both, or neither, is a boot
error. With an `issuer`, the bridge reads the RFC 8414 metadata at
`/.well-known/oauth-authorization-server` inserted before the issuer's path,
and on a `404` the OpenID Connect discovery document at the issuer followed
by `/.well-known/openid-configuration`. The document's `issuer` must equal
the configured value exactly, or no token is requested (RFC 8414 §3.3).

The bridge fetches the token on the first call to that upstream, not at boot,
and every call to it shares it. It fetches a new one `refresh_margin` before `expires_in`
runs out; the margin is capped at half the token's lifetime, so a short-lived
token is still reused. A token without `expires_in` is reused until the
upstream refuses it. Calls that find no usable token at the same time share
one request to the token endpoint. When the upstream answers `401`, the bridge
drops the token, fetches a new one and sends the call once more, a `POST`
included, since a `401` means the upstream applied nothing (RFC 9110
§15.5.2). A second `401` reaches the caller as any refused credential does.

A token request that fails is an error naming the token endpoint's status
and, when the body carries one, the OAuth `error` and `error_description`
(RFC 6749 §5.2), for example `the token endpoint answered 401 Unauthorized:
invalid_client (unknown client)`. A failed fetch is not cached: the next call
asks again. The `cdr` or `terminology` readiness indicator reports down with
that reason while no token can be obtained. The bridge sends bearer tokens only; a token
response with another `token_type` is refused. Point `token_endpoint` and
`issuer` at `https` URLs outside a network you control, because the client
secret travels in the token request.

```toml
[cdr.endpoint.credentials.oauth]
issuer = "https://auth.example.org/realms/clinic"
client_id = "ferrobridge"
client_secret_file = "/run/secrets/cdr_client_secret"
scope = "openehr"
```

As environment variables, the same section reads
`FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__ISSUER`,
`FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_ID` and
`FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET_FILE`. The terminology
section reads the same names under `FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__OAUTH__`.

### `[cdr.endpoint.credentials.onward]`

With this table, each FHIR facade request reaches the CDR under the person
who made it. The bridge exchanges the caller's access token for a token of
the CDR's issuer that names the same person, and sends that token on every
CDR call of the request. The bridge authenticates the exchange with its own
client of `[cdr.endpoint.credentials.oauth]`, which the table requires and which must ask
for the CDR alone, by `resource` (RFC 8707 §2) or by `scope` (such as
`api://<cdr>/.default`), because a machine's request reaches the
CDR under that token; one naming neither refuses the start. Only the CDR
lane takes the table: an `onward` table under `[terminology.endpoint.credentials]` or
another lane refuses the start, and so does one on a server whose `[auth]` is
off, because no caller then holds a token to exchange.

The profile keys of the onward table pick the grant:

- By default, OAuth 2.0 Token Exchange (RFC 8693 §2.1). The caller's token is
  the `subject_token`, an access token, and the CDR is named by `resource`,
  or by `audience` with `onward_indicator = "audience"`.
- With `onward_grant = "jwt_bearer"`, the JWT bearer grant (RFC 7523 §2.1).
  The caller's token is the `assertion` and `scope` names the CDR; the
  Microsoft identity platform's on-behalf-of flow adds
  `onward_parameters = { requested_token_use = "on_behalf_of" }` and
  `onward_client_id = true`.

Each issued token is decoded and refused unless its issuer is the one asked,
its `aud` lies inside `audiences`, it lives no longer than
`max_onward_lifetime`, it names the bridge's client as its actor (`act`, or
its `client_id`), and it names the caller by `iss` and `sub` (OpenID Connect
Core 1.0 §5.7). For a patient's token it must also name a `Patient` as its
`fhirUser` and carry the caller's `patient` launch context unchanged. Unless
`cache = false`, the bridge caches the token under the caller's token and the
target until
`refresh_margin` before the earlier of its own and the caller's token's
expiry, and checks it again on every use. The caller's token appears in no
log, span or metric.

Who reaches the CDR how:

| Caller | Reaches the CDR |
|---|---|
| A machine (a client credentials token) | Under the bridge's own token of `[cdr.endpoint.credentials.oauth]`, never exchanged; its composition names the machine's client in `originating_system_audit.system_id` |
| A user of this organisation, whatever their `fhirUser` and with or without an actor | Under the token the SMART issuer exchanges |
| A professional of another party | Under the token the `federation` issuer exchanges |
| A caller no issuer of the lane carries, another party's organisation, a Basic user | Refused with `403` |

A failed exchange fails the request, and the bridge's own token is never sent
in its place. The token endpoint's `400` or `403` (RFC 8693 §2.2.2,
`invalid_request` or `invalid_target`) is the facade's answer too, with the
OAuth error in the `OperationOutcome`. An on-behalf-of `interaction_required`
answer is a `401` whose `WWW-Authenticate` carries the error and the claims
challenge, so the client signs in again. A token endpoint that fails, refuses
the bridge's own client (`401`), or issues a token the checks above refuse,
is a `502`.

```toml
[cdr.endpoint.credentials.oauth]
token_endpoint = "https://login.microsoftonline.com/<tenant>/oauth2/v2.0/token"
client_id = "<bridge application id>"
client_auth = "private_key_jwt"
private_key_file = "/run/secrets/bridge_key.pem"

[cdr.endpoint.credentials.onward]
issuer = "https://login.microsoftonline.com/<tenant>/v2.0"
token_endpoint = "https://login.microsoftonline.com/<tenant>/oauth2/v2.0/token"
audiences = ["<cdr application id>"]
scope = "api://<cdr application id>/.default"

[cdr.endpoint.credentials.onward.profile]
max_onward_lifetime = "1h"
onward_grant = "jwt_bearer"
onward_client_id = true
onward_parameters = { requested_token_use = "on_behalf_of" }
```

As environment variables, the table reads
`FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__ONWARD__ISSUER`,
`FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__ONWARD__TOKEN_ENDPOINT` and the other keys
the same way.

### `[[cdr.onward]]`

Each `[[cdr.onward]]` table adds one more onward issuer beside
`[cdr.endpoint.credentials.onward]`, with the same keys. The bridge then carries
each caller through the issuer that carries it: a user of this organisation
to the SMART issuer and a professional of another party to the `federation`
issuer. Every table authenticates with the client of
`[cdr.endpoint.credentials.oauth]`, which it requires. Two SMART issuers or
two `federation` issuers refuse the start, across
`[cdr.endpoint.credentials.onward]` and the array, and so does the array on a
server whose `[auth]` is off.

```toml
[cdr.endpoint.credentials.onward]
issuer = "https://smart.example.org"
audiences = ["https://cdr.example.org/openehr/v1"]
indicators = ["https://cdr.example.org/openehr/v1"]

[cdr.endpoint.credentials.onward.profile]
max_onward_lifetime = "5min"

[[cdr.onward]]
issuer = "https://sts.partner.example.org"
kind = "federation"
audiences = ["https://cdr.example.org/openehr/v1"]

[cdr.onward.profile]
max_onward_lifetime = "5min"

# The [cdr.onward.federation] table, as the ferrohealth-smart book describes
# it for a federation issuer.
```

### `[terminology]`

The FHIR terminology lane. The facade, the `$tofhir` and `$toopenehr`
operations and the HL7 v2 face translate every `conceptmap` code through it.
Going into openEHR, they also resolve the display of a coding that carries
none through `CodeSystem/$lookup`, because a `DV_CODED_TEXT` needs a value.
The HL7 v2 face does not start without this section. For the other lanes it
may be absent: the bridge then holds no terminology client, and the engines fail closed on
anything that would need one: a `conceptmap` mapping refuses, and a coding
with no display keeps its code as the value.

As an environment variable, `display_fallback` reads
`FERROBRIDGE__TERMINOLOGY__DISPLAY_FALLBACK`.

### `[terminology.cache]`

The terminology server's answers, kept across requests so a code that
several requests translate or look up is asked once. Every kept answer is
one the server sent with a `2xx` status, and it is reused only while the
freshness the server stated holds: `s-maxage`, then `max-age`, then `Expires`
less `Date`, less the `Age` it arrived with (RFC 9111 §4.2). An answer the
server marks `no-store`, `no-cache` or `private`, a refusal and a failed call
are never kept. Within one request every answer is reused regardless, as
before.

The usage report counts the questions the cache answered as
`terminology_cache_hits` and the ones it sent to the server as
`terminology_cache_misses`. As environment variables, the keys read
`FERROBRIDGE__TERMINOLOGY__CACHE__MAX_ENTRIES` and
`FERROBRIDGE__TERMINOLOGY__CACHE__MAX_TTL`.

### `[cdm]`

The OMOP CDM database lane. This section reaches identifiable data, and the
server says so once at start-up. Under `serve`, readiness carries a `cdm`
indicator that reports whether the database answers.

Two clients open the database: the concept resolver's pool and the CDM
writer's own connection. Both read the `sslmode` of `url` and the PEM CA file
its `sslrootcert` names, as libpq does, and both handshake with one TLS
configuration: the writer directly, and the pool through a relay on a Unix
socket in a private directory under the temporary directory (`TMPDIR`, `/tmp`
when unset), which the bridge starts beside it. A container with a read-only
root filesystem mounts a small tmpfs there. With a CA set, both trust that CA and
nothing else; without one, `verify-ca` and `verify-full` trust the webpki
root set. A URL that asks for TLS names one host and one port, the server the
relay reaches; a list of hosts is refused. The modes are the libpq ones that never fall
back to plaintext
(<https://www.postgresql.org/docs/current/libpq-ssl.html>):

| `sslmode` | What the clients do |
|---|---|
| `disable` | Connect without TLS. A CA with `disable` is refused |
| `require` | Connect over TLS. With a CA, the certificate must chain to it, as libpq checks when a root certificate is present; without one, it is not checked |
| `verify-ca` | Connect over TLS; the certificate must chain to the CA, or to the webpki root set when no CA is set |
| `verify-full` | As `verify-ca`, and the certificate must name the host in `url` |

`prefer` and `allow` are refused when the configuration is read, naming the
mode: a client that honours them connects in plaintext when the server offers
no TLS, and that fallback is silent. A URL that names no `sslmode` is refused
the same way, because libpq's default is `prefer`.

A URL to a host on the network must say `verify-full`, the one mode that checks
both the chain and the host name (PostgreSQL 19 documentation, section
32.19, Table 32.1): `disable`, `require` and `verify-ca` are refused at start,
naming the key and the mode. `require` encrypts and verifies nothing, and
`verify-ca` takes any certificate the CA signed. A loopback host (`localhost`,
`127.0.0.0/8`, `::1`) or a Unix socket crosses no network, so any of the four
modes passes there. Switching on `unverified_transport` in the section accepts
a weaker mode for a host on the network, and the server then warns at every
start, naming the section and the mode. As environment variables, the keys read
`FERROBRIDGE__CDM__UNVERIFIED_TRANSPORT` and
`FERROBRIDGE__STATE__UNVERIFIED_TRANSPORT`. It is an operator's escape hatch for a
database that cannot present a verifiable certificate; no example the project
ships sets it, and a guard fails on any committed file that does.

Any other `ssl` parameter in the URL (`sslcert`, `sslkey` and the rest) is
refused too, and so are `sslrootcert` named twice, a file it names that cannot
be read, and `sslrootcert=system`: the clients read no operating-system store,
and a URL without `sslrootcert` trusts the webpki root set. The bridge sends no
client certificate. For the
same reason the bridge refuses to start when `PGSSLROOTCERT`, `PGSSLCERT` or
`PGSSLKEY` is set in its environment: the pool's PostgreSQL client reads
those variables whatever the configuration says, so the TLS settings stay in
one place. Both clients speak TLS 1.3 alone; `tls_min_version = "1.2"`
lowers the floor for a database that cannot speak TLS 1.3, with the
semantics of `[server.tls] min_version`. A typical production URL, with the CA mounted beside it:

```toml
[cdm]
url_file = "/run/secrets/cdm_url"
# postgres://bridge:...@cdm.internal:5432/omop?sslmode=verify-full&sslrootcert=/run/secrets/cdm_ca.pem
```

Both clients start every session with the three timeouts, sent in the
startup packet's `options` parameter as `-c name=value`
(<https://www.postgresql.org/docs/current/libpq-connect.html#LIBPQ-CONNECT-OPTIONS>),
so the timeouts hold before the first statement runs. A URL that carries its
own `options` is refused: the timeouts come from the configuration alone.
Once a client connects, it reads the three settings back from `pg_settings`
and refuses a server that does not hold them, which is what a connection
pooler that drops startup options looks like. A pooler between the bridge
and the server must pass `options` through; one that lists it in PgBouncer's
`ignore_startup_parameters` drops it, and the bridge refuses to start. In
transaction pooling mode, PgBouncer 1.21 or newer with
`max_prepared_statements` keeps the prepared statements of
`statement_cache_capacity` working
(<https://www.pgbouncer.org/config.html#max_prepared_statements>), and
`statement_cache_capacity = 0` turns them off.

### What `cdm init` does

`ferrobridge cdm init` reads which CDM tables `[cdm] schema` already holds
before it applies anything:

| The schema holds | `cdm init` |
|---|---|
| none of the 39 CDM v5.4 tables, or does not exist | Creates the schema when absent, then applies OHDSI's tables, primary keys and indices in one transaction, and exits 0 |
| every CDM v5.4 table | Applies nothing, prints that the schema is already initialised with the `cdm_version` its `CDM_SOURCE` rows record, and exits 0 |
| some of the tables | Applies nothing and exits 1, naming every missing table |

It then creates the bridge schema, which is safe to repeat, and brings a
bridge schema an earlier release created to the current shape, so run it once
after an upgrade. Tables outside the
CDM's 39 are left alone and do not count. The check reads table names only,
so a schema whose tables exist without their keys or indices counts as
initialised.

OHDSI's fourth file, `OMOPCDM_postgresql_5.4_constraints.sql`, carries the
foreign keys and is left out by default. `cdm init --with-constraints`
applies it after the tables, statement by statement in one transaction of its
own. At the pinned OHDSI tag `v5.5.0` PostgreSQL refuses line 157, a foreign
key onto `vocabulary (vocabulary_id)` that the primary keys file gives no key
(SQLSTATE `42830`), so the flag exits 1, prints that statement, and leaves the
tables in place and no foreign key behind.

### `[cdm.pseudonymisation]`

With this section present, the CDM writer pseudonymises every row before it
reaches the CDM: each column the CDM field definitions describe as a link
back to the source carries a keyed pseudonym, the provider's name, `npi` and
`dea` and a location's address are written as NULL, and every date of a
person moves by that person's shift. The result is pseudonymised data, still
personal data: free text, the code `*_source_value` columns and the concepts
of rare conditions are written as mapped, and the bridge schema keeps the
source identifiers it needs to replace a composition's rows, so never hand it
out with the CDM ([Pseudonymisation](../integrate/omop-etl.md#pseudonymisation)).

### `[state]`

The PostgreSQL database the bridge keeps its own state in, shared by every
replica. It is a database of its own, apart from the OMOP CDM: the CDM is a
research target with its own `cdm init` lifecycle, and the state store holds
the bridge's working records. The server needs PostgreSQL 19 or newer and
refuses to start against an older server. `serve` opens the store at start
and applies the migrations the binary carries under a PostgreSQL advisory
lock, so replicas that start together migrate once; readiness carries a
`state` indicator that reports whether the database answers.

The URL and the CA follow the rules of `[cdm]` above: the same four
`sslmode` values, the same refusals of `prefer`, `allow`, a missing mode,
the same `verify-full` rule for a host on the network and its
`unverified_transport` escape hatch, `options` and any other `ssl` parameter, the CA from `sslrootcert`, the same relay for TLS, the same
`tls_min_version`, and the same session timeouts, read back once the store connects. Give the bridge a
role that owns the database it migrates. When a role named
`ferrobridge_state_reader` exists, the migrations grant it read access to
every table of the store, for a support account that must never write.

```toml
[state]
url_file = "/run/secrets/state_url"
# postgres://bridge:...@state.internal:5432/ferrobridge?sslmode=verify-full&sslrootcert=/run/secrets/state_ca.pem
```

### `[state.seal]`

The keys the store seals stored values under, and the key it digests
identifier values under. Each key is 32 random bytes
written as base64 (`openssl rand -base64 32`) and named by an id that every
sealed row records. The first key seals; every listed key opens what was
sealed under it, so a rotation adds the new key first and keeps the old one
until no row names it.

```toml
[state.seal]
lookup_key_file = "/run/secrets/state_lookup_key"

[[state.seal.keys]]
id = "2026-11"
key_file = "/run/secrets/state_seal_2026_11"

[[state.seal.keys]]
id = "2026-05"
key_file = "/run/secrets/state_seal_2026_05"
```

### `[state.numbers]`

The keys the patient numbers are sealed under. The bridge keeps under which
number each composition came in, so that a result can be found again when two
persons were merged by mistake
([The patient numbers FerroBRIDGE keeps](patient-numbers.md)). The FHIR facade
and the HL7 v2 face refuse to start without them.

The keys are written and rotated as those of `[state.seal]`, and are apart from
them. Use keys of their own.

```toml
[[state.numbers.keys]]
id = "2026-12"
key_file = "/run/secrets/state_numbers_2026_12"
```

### `[secrets]`

The directory the secrets an inbound source names are read from: one file
per secret, named by the secret's name, read at start and read again every
`poll_seconds`, so a secret added or rotated reaches every replica without a
restart. A source names a secret (`{"secret": "nedap-ons-prod-hmac"}`) and
never holds its value; a write that names a secret the directory does not
hold is refused, and a secret missing at runtime fails the source closed with
`503`. On Kubernetes, mount one Secret as a volume without `subPath`, since a
`subPath` mount never updates; in compose, write a new file beside the old one
and rename it over it.

```toml
[secrets]
dir = "/run/secrets/ferrobridge-sources"
```

### `[inbound]`

The intake every inbound source shares, off until the section turns it on.
It needs `[state]`: `POST /inbound/{source}` stores each verified event in
the state store before it answers, and the workers on every replica apply
the stored work ([The inbound intake](../integrate/inbound.md)). A source's
own limits (`limits.body_limit`, `limits.concurrency`, `limits.max_pending`)
live in its document, within these. A source's recovery calls speak TLS 1.3
alone; `min_version = "1.2"` lowers the floor for a source that cannot speak
TLS 1.3.

`lease` has to be longer than `endpoint.timeout` of [`[identity_source]`](#identity_source) (1 minute and
10 seconds unless you set them), and the bridge refuses to start otherwise. A worker renews its lease just before it
sends a patient to the index, so a call that ends within the lease is over before another replica can take the item.

```toml
[inbound]
enabled = true
workers = 8
```

### `[etl]`

The OMOP ETL jobs `ferrobridge etl run` and `ferrobridge etl fhir` run. Both queries are parsed and
checked when the configuration loads, so a query the runner cannot read
refuses every job.

`time_zone` is required: the IANA name of the zone both jobs write every date and
datetime in. `ferrobridge etl fhir` also needs `source`, your name for the system
it loads, which `etl run` does not read. One database holds one zone, and
as many sources as you load, each with a run of its own; [Loading FHIR into the CDM with no CDR](../integrate/omop-fhir-load.md#running-a-load) says how to choose them.

### `[etl.visits]`

The visit derivation, off until the section is present. The rows are grouped
by EHR and source, each visit spanning the earliest start to the latest end.

### `[mappings]`

The mapping sets this deployment runs. The facade, the two FHIRconnect
operations and the mapping subcommands run the sets `shipped` names and the
FHIRconnect set in `directory`; `etl run` reads the OMOCL sets `shipped_omocl` names and the files in `omocl`. The FHIRconnect set
and its templates are read once at boot, and a mapping that does not compile
refuses the start rather than the first request that touches it. The OMOCL
set is read once when `etl run` starts and compiled against each template
the first time a composition of it arrives, because an OMOCL file names an
archetype and no template.

`shipped` names mapping sets that come with FerroBRIDGE. The server holds
their files and their templates itself, so a set needs no path:

| Set | What it maps |
|---|---|
| `annex-x` | single FHIR resources, with their searches: conditions, allergies, medication, procedures, laboratory results, vaccinations, patients and the other groups of draft `EEHRxF` Annex X |
| `eps` | the HL7 Europe Patient Summary |
| `euvac` | the MyHealth@EU vaccination history |
| `hdr` | the HL7 Europe Hospital Discharge Report |
| `hl7v2-document` | [documents over HL7 v2](../evaluate/hl7v2-document-mapping.md) |
| `hl7v2-laboratory` | [laboratory results over HL7 v2](../evaluate/hl7v2-laboratory-mapping.md) |
| `hl7v2-vaccination` | [vaccinations over HL7 v2](../evaluate/hl7v2-vaccination-mapping.md) |
| `hl7v2-allergy` | [allergies over HL7 v2](hl7v2-face.md#allergies). `annex-x` holds the same mapping, so name one of the two |
| `hl7v2-visit` | the visits that the ADT messages of HL7 v2 senders tell of |
| `imaging` | the HL7 Europe Imaging Report |
| `laboratory` | the HL7 Europe Laboratory Report |
| `mpd` | the HL7 Europe Medication Prescription and Dispense |
| `test-report` | spirometry and electrocardiogram reports |

```toml
[mappings]
shipped = ["annex-x", "hl7v2-document", "hl7v2-laboratory", "hl7v2-vaccination", "hl7v2-visit"]
directory = "/etc/ferrobridge/mappings"
```

With `[hl7v2]` on and neither `shipped` nor `directory` named, the `hl7v2-` sets run.
Name the ones you want yourself when you name anything else.

`annex-x` serves patients, professionals, related persons and organisations
only with `[cdr] demographic` on. Leave it off when FerroPIX, or another
identity source, holds your patients: the clinical resources then name a
patient by the pseudonym of the record.

**One mapping answers one profile.** A resource says which profile it claims and
no more, so the start refuses two mappings nobody could choose between, and
`config check` says the same:

- **`annex-x` and `laboratory`** both map the HL7 Europe laboratory report
  (`DiagnosticReport-eu-lab`), each into a template of its own. Name `annex-x` to
  write, read and search single resources, laboratory reports among them. Name
  `laboratory` to build the HL7 Europe Laboratory Report as one document.
- **Two contexts of your own over one template** are refused too. Give each a
  profile of its own.

Two contexts of your own for one profile over two templates do start, since
FHIRconnect gives the caller a pin for it (`templateId`). The log names both at the
start. A write that claims the profile is refused with `422` until it names the
template in the header `X-FerroBRIDGE-Template-Id`.

The two contexts of `test-report` have profiles of FerroBRIDGE's own, since none is
published. A client that writes such a report claims
`https://ferrobridge.eu/fhir/StructureDefinition/spirometry-report` or
`https://ferrobridge.eu/fhir/StructureDefinition/ecg-report` in `meta.profile`.

Each set loads on its own, beside the files of `directory`, so a file of your
own may carry the name of a shipped one. A context name is one program over
all of them: two contexts of one name refuse the start.

The CDR has to hold the templates of the named sets, each as FerroBRIDGE ships
it. When the facade runs, or the operations with no `templates`, the server checks
that at the start and on every reload. openEHR says how a client stores a
template and leaves open who does it, so you choose:

- **FerroBRIDGE stores them.** Set `store_templates = true`. A template the
  CDR lacks is stored with `POST /definition/template/adl1.4` or
  `/definition/template/adl2` (openEHR ITS-REST 1.1.0 §Definition), and the
  credentials of `[cdr]` must allow it.
- **The administrator of the CDR loads them.** This is the default. Write the
  templates to files, review them and load each one:

  ```sh
  ferrobridge mapping templates --directory templates annex-x laboratory
  curl -fsS -H 'Content-Type: application/xml' --data-binary @templates/KDS_Laborbericht.opt https://cdr.example.org/openehr/v1/definition/template/adl1.4
  curl -fsS -H 'Content-Type: text/plain' --data-binary @templates/openEHR-EHR-COMPOSITION.ferrobridge_patient_summary.v1.1.0.opt2 https://cdr.example.org/openehr/v1/definition/template/adl2
  ```

An `.opt` file goes to the first route and an `.opt2` file to the second. An
`.opt2` file is an operational template, so the CDR needs none of its
archetypes.

**Versions.** A CDR keeps a template for good once a record names it, so a
template whose content changes gets a new version. openEHR gives a change that
only adds nodes or widens a constraint a new minor version, and one that makes
earlier data invalid a new major version (AM Identification §4.4.2 and §4.4.3).
So a mapping over `….v1.1.0` writes under that version and reads and finds the
records under every `….v1`, an earlier one and a later one. An update of a record
under an earlier version stays under that one, since openEHR wants one root id in
every version of a composition, and the CDR refuses what that version has no place
for. An element that R4 requires, such as the class of a visit, is then left out and named
in the answer, and the rest is stored. What only a later version holds is named by its place, in the
tag `SUBSETTED` of the resource and among the issues of `$tofhir`.
An update of such a record is refused with `422` and changes nothing. So do not
run two releases beside each other for longer than an upgrade takes. Before a
search the bridge asks the CDR which versions it holds. An identifier that does
not end in such a version, such as `KDS_Laborbericht`, is read as it stands. So is
each other OPT 1.4 template, except that `ferrobridge_laboratory_report.v1.1.0` reads and finds
the records under its `v1.0.0`, and an update moves such a record to `v1.1.0`, which FerroEHR takes
from 6.0.0-rc19 on.

A template the CDR already holds is never replaced. One with the same definition, rules and
code meanings as the shipped one is used as it is, whatever its terminology bindings,
translations, annotations and descriptions. While one is missing, differs from the shipped one
or is refused by the CDR, the mappings that need it wait and everything else runs:

- A FHIR request that needs it gets `503`, and an HL7 v2 message the answer `AR`,
  so the sender sends it again. Nothing of it is stored.
- `/health/readiness` still answers `200` and names `shipped_templates` as
  degraded.
- The log names the template and what to do. The operator API's
  `GET /operator/templates` and the console show it too, with the reason and
  since when.
- The server looks again every 15 seconds. Once the CDR serves the template, the
  mappings run without a restart.

`annex-x` maps patients, practitioners and organisations as well, so it needs
`[cdr] demographic`.

`shipped_omocl` names the OMOCL sets of the server itself: `library`, the
published OMOCL library, and `kds-person`. With `[etl] aql` or
`[omop_incremental]` set and neither key named, `library` runs; `shipped_omocl =
[]` turns that off. [The OMOCL files](../integrate/omop-etl.md#the-omocl-files)
says how they combine with your own.

The three directories are walked the same way. Every real subdirectory is
read, a symlink to a file is followed, and a symlink to a directory is not.
An entry whose name starts with `..` is skipped, so a Kubernetes ConfigMap
mounted as a whole directory is read once: its files sit in a hidden
`..<timestamp>` directory behind a `..data` symlink, and each key appears at
the top level as a file symlink.

The facade always takes its templates from the CDR and needs `shipped` or
`directory`. The two FHIRconnect operations take theirs from one of two sources:

- With `templates` set, the templates of that directory are read. An `.opt`
  file is an operational template in OPT 1.4 XML. An `.adl` file is an
  archetype in ADL 1.4, the form CKM publishes, and an `.adls` or `.adlt`
  file is an archetype or template in ADL 2: every ADL 2 file is built into an
  operational template (OPT2) against the archetypes of the whole directory,
  the way an ADL 2 CDR builds the template it serves. A node an
  ADL 1.4 archetype states no occurrences of is mandatory, as that language
  says. A file that does not parse, convert to ADL 2 or build ends the start of the
  operations, also one that no mapping uses, and the error names each such file.
  `ferrobridge mapping check` names them without a start: repair the file or take it out of
  the directory. This
  source wins when `[cdr]` is configured too, because the directory is the
  explicit choice, and the operations then run with no CDR at all.
- With `templates` unset and `[cdr]` configured, the server reads the context
  files first and fetches each template they name from the CDR
  (`GET /definition/template/adl1.4/{template_id}`, openEHR ITS-REST 1.1.0
  §Definition). A template the CDR does not hold, or any other refused fetch,
  stops the start with an error naming the template and the status the CDR
  answered, so the lane never comes up with part of its mappings. A CDR that
  does not answer yet is waited for, with readiness at `503` meanwhile
  ([the health probe](container.md#the-health-probe)).

A `directory` with neither `templates` nor `[cdr]` is refused while the
operations are enabled. The server checks this when it reads the
configuration, before it calls any upstream, and the refusal names both
sources. With `[operations] enabled = false`, `directory` alone
is enough for the facade.

```toml
# The operations compile against local templates and reach no CDR.
[mappings]
directory = "/etc/ferrobridge/mappings"
templates = "/etc/ferrobridge/templates"
```

The release tarball and the image carry the FHIRconnect projects of the
`eehrxf` crate with the templates they compile against, under `eehrxf/` in
the tarball and `/usr/share/ferrobridge/eehrxf` in the image. Each project is
a directory under `mappings/`, and every project except `laboratory`, which
ships its own OPT 1.4 beside its files, compiles against `templates/`:

```toml
# The HL7 Europe Hospital Discharge Report project, as the image ships it.
[mappings]
directory = "/usr/share/ferrobridge/eehrxf/mappings/hdr"
templates = "/usr/share/ferrobridge/eehrxf/templates"
```

The OMOCL files lie beside it, under `omocl/`, to read or to copy one and change
it. The server holds them itself, so no key names that directory.

```toml
# The operations compile against the templates the CDR serves.
[cdr]
endpoint.url = "https://cdr.example.org/openehr/v1"

[mappings]
directory = "/etc/ferrobridge/mappings"
```

### `[identity_source]`

The identity source every EHR subject comes from: a PIXm Manager such as
FerroPIX. The facade and the inbound engine ask it for the patient's
pseudonym in `pseudonym_domain` over ITI-83 by `POST`, so the patient's
identifier never sits in a URL (PIXm 3.1.0 §2:3.83.4.1.2.2), and each EHR's
`EHR_STATUS.subject.external_ref` names that pseudonym. An enabled facade
refuses to start without this table.

A write names `pseudonym_domain` in its question (`targetSystem`), and FerroPIX then
gives a patient without a pseudonym one. A read, such as a search, a `$summary`, a
consent or a dry run, names no domain. FerroPIX answers it with the pseudonyms that
exist and makes none, so looking a patient up leaves nothing behind, and a patient
without a pseudonym reads as one without a record. The answer to a read also carries
the patient's identifiers in the other domains. The bridge keeps and logs none of
them. That a question without a domain makes no pseudonym is how FerroPIX answers.
PIXm does not say it, so another identity source can differ.

Each domain is an absolute URI and is named once; a missing, relative or
repeated domain is a boot error naming the key. The order of
`source_domains` decides because ITI-83 takes one source identifier and the
order of `Patient.identifier` means nothing.

`source_domains` holds for the callers of the FHIR facade alone. An inbound
source names the domains of its own patients in its document, which an
operator changes without a restart, and it reads nothing from this list:

| Who names the patient | Where its accepted domains stand |
|---|---|
| A caller of the FHIR facade | `source_domains` |
| An MLLP source | [`patient_domains`](hl7v2-face.md#the-senders) of the source |
| A tenant of a webhook or a FHIR Subscription source | `identifier_system` of the tenant |

```toml
[identity_source]
endpoint.url = "https://pix.example.org/fhir"
pseudonym_domain = "https://example.org/fhir/sid/pseudonym"
source_domains = ["http://fhir.nl/fhir/NamingSystem/bsn", "https://example.org/fhir/sid/mrn"]
pdqm = true
```

The identity source has to be a Patient Demographics Supplier under the same base too
(PDQm 3.2.0 ITI-78), as FerroPIX is: the bridge asks it who has a number before it stores
anything ([A number of another person](hl7v2-face.md#a-number-of-another-person)). Give the
bridge's client the right to search patients. `ferrobridge check` says whether it has it, and the log names a missing right at the start.
An index that does not offer the question needs `offers_patient_search = false`, and
[its patients are not protected](hl7v2-face.md#a-patient-index-without-iti-78). It cannot stand beside `pdqm = true`, which asks the same question.

`pdqm` is about reads. When it is on, a read of a `Patient` then asks it whether
that patient was merged into another one, and the answer has `active` false and names
the survivor in `Patient.link` with `replaced-by`: by its address when the bridge knows
one, and by its identifier. FHIR R4 says that such a resource "must no longer be used".
An identity source that does not answer refuses the read with `502`. Off, the default,
a read asks nothing and says nothing of a merge. A read of the survivor does not name the merged patients, because the
identity source does not say them.

#### After a merge

Two persons who turn out to be one keep two EHRs in the CDR, each under its own
pseudonym. The bridge finds both when the identity source answers ITI-83 with every
pseudonym of the person (PIXm 3.1.0 §2:3.83.4.2.2.1 asks "for each business
identifier") and states those of the merged persons with `Identifier.use` `old`. PIXm
does not say how the current one is told from the others, so reading `use` for it is
our own design. More than one that is not `old` is refused. Old ones alone are read,
and nothing is written under them.

FerroEHR names the other EHR too, from 6.0.0-rc17 on. A lookup by subject answers one
EHR and names each other one the caller may read in a `Link` header with
`rel="related"`. After an undone merge `GET /ehr/{ehr_id}` answers with the header
`ferroehr-notices: undone-merge=<since>`, from 6.0.0-rc19 on, until somebody decided
whose the documents of that time are: show it to who opens the record. Both need
FerroEHR's `[pix]`, by which it follows the merges of the patient index. Without it
FerroEHR says nothing of another record. FerroBRIDGE reads neither: it asks the
patient index.

Upgrade in this order: FerroEHR to 6.0.0-rc17, then FerroBRIDGE to v0.0.44, and
FerroPIX to v0.0.74 right after it. FerroBRIDGE up to v0.0.43 does not find a merged
patient beside FerroPIX v0.0.74, and until FerroPIX is upgraded a search by pseudonym
fails with `502`. Stop every FerroPIX server before you start the new one.

A search that names the patient by a pseudonym (`patient=[pseudonym]`, where no
`Patient` party context is loaded) asks the identity source too, with that pseudonym
as `sourceIdentifier` and its own domain as the one `targetSystem`. The answer holds
the other pseudonyms of the person, or none. It is a plain ITI-83 query, which every
Patient Identifier Cross-reference Manager that serves the domain can answer; FerroPIX
does from v0.0.74.

| The identity source answers | The search |
|---|---|
| `200` with other pseudonyms | covers the EHR of each |
| `200` without one | covers the one EHR: no other person was merged |
| `404`, or a `200` with an empty Bundle | covers the EHR the CDR holds under that pseudonym, and an `OperationOutcome` entry in the answer warns that the patient index does not know it, so another record cannot be ruled out |
| `400`, `403`, a `5xx`, no answer, or one that cannot be read | fails with `502` or `503` |

A write to `Patient/<pseudonym>` asks the same question. It goes to the EHR of the
pseudonym the person has now, so after a merge to the survivor's, and after the undo
to their own again. The bridge takes the pseudonym whose others are all marked `old`.
The index is asked for each write, whatever `[identity_source.cache]` holds. The write is
refused in these cases:

| The identity source answers | The write |
|---|---|
| `404`, or a `200` with an empty Bundle: it knows nobody by the pseudonym, or deleted the patient | `422`. Nothing is written for a patient the index does not know |
| other pseudonyms, and none of them marked `old` | `422`. Sending it again, or naming the patient by a number, changes nothing: the index has to mark the older identifiers with `use` `old`, or say itself who survived |
| `400`, `403`, a `5xx`, no answer, or one that cannot be read | `502` or `503` |

One case the bridge cannot see. A survivor who has no pseudonym of their own yet is known
by the old ones of the merged patients alone. Asked with one of those, FerroPIX names the
others as `old` and does not say that the one asked with is old too, so the write goes to
the EHR of that one. A read covers it, and nothing is lost. Name such a patient by a
number: the index then gives them a pseudonym of their own.

At its start the bridge asks this once with a pseudonym it makes up, and logs a
warning when the identity source refuses the question. Let the bridge's client ask it
then, or load a `Patient` party context, under which the bridge asks by number.

A question by a patient's number is different: an identity source that answers the
current pseudonym alone cannot be told from one that knows of no merge. A search or a
summary then covers the EHR of that pseudonym, and the bridge cannot say that there is
another. Ask the supplier of your patient index what it answers for a merged patient
before you rely on it.

### `[identity_source.cache]`

Each replica can keep the pseudonyms the identity source answered, so a
repeated subject costs no ITI-83 round trip. An answer changes when the
identity source merges, unmerges, links or deletes a patient, so the cache
serves only while the identity source's PMIR feed reaches the bridge:

- One replica holds the deployment's ITI-94 subscription, which asks for
  every Patient change to be sent to `feed_url`. It reads the subscription's
  status every `status_every`.
- The bridge receives each ITI-93 message at `POST /pmir/feed`. It forgets
  the identifiers of every updated patient on every replica before it
  acknowledges the message. A merge or a delete may name the person without
  the identifiers that resolved to it, so it forgets every pseudonym. An undone
  merge arrives as an update, so every update also forgets whoever another patient
  was merged into, and nobody else.
- While the subscription is not `active`, its status is older than two
  periods, or a replica's `LISTEN` session is down, every lookup asks the
  identity source, and the replica drops what it held, since a message may
  have been missed meanwhile. An entry also lives at most `max_age`.

How long an answer from before a merge can stand, so that a search shows one of a
person's two records:

| | Longest |
|---|---|
| This table is left out | not at all: every lookup asks the identity source |
| The feed runs | until the message of the merge arrives |
| The subscription is no longer `active`, or cannot be read | two times `status_every`, one minute by default: then nothing is served from the cache |
| The subscription says `active` and the message never comes | `max_age`, five minutes by default |

The bridge cannot see the last case. Set `max_age` to the longest time you accept
for it.

The receiver admits only an access token whose `client_id` is in
`feed_clients`, so the table needs `[auth]`. It also needs `[state]` with
`[state.seal]`: the subscription is held there, and a source identifier is
kept as its HMAC under the lookup key.

```toml
[identity_source.cache]
feed_url = "https://bridge.example.org/pmir/feed"
feed_clients = ["ferropix"]
```

### `[facade]`

The FHIR R4 facade. It is off until `enabled` is true, and a disabled facade
mounts no route, so a request to `/fhir` answers `404` rather than `403`. An
enabled facade needs `[cdr]`, `[mappings] shipped` or `directory`, and
[`[identity_source]`](#identity_source): it compiles the
mapping set at boot against the templates the CDR holds, so a mapping that does
not compile refuses the start rather than the first request that touches it.
This lane reaches identifiable data, and the server says so once at start-up.

`[facade.custodian]` names the custodian of every document the bridge
writes, `Composition/$document`, the documents the MHD Document Responder
describes, and `Patient/$summary`: the healthcare provider that holds the
records behind the CDR, the health data holder of Regulation (EU) 2025/327,
never the bridge. A FHIR write that states no healthcare provider is recorded
as this one's ([Healthcare provider](../integrate/fhir-facade.md#healthcare-provider)).
FHIR R4 `Composition.custodian` is the organisation
"responsible for ongoing maintenance of and access to the
composition/document information", and HL7 Europe EU Health Data API
`EehrxfMhdDocumentReference` requires `DocumentReference.custodian`. An
enabled facade refuses to start without each of the three keys.

`packages` names the FHIR packages the facade validates over:
`hl7.fhir.r4.core` and the dependency closure of every profile it validates
against, each a `.tgz` or an unpacked directory. The server reads them once
at boot, and a set with a dependency missing refuses the start. The patient
summary validates each document over them, and the operator API validates a
resource against one of their profiles (`POST /operator/validate`). Empty, the
facade validates nothing.

The facade finds an EHR with `GET /ehr?subject_id=&subject_namespace=`, and
every subject is the patient's pseudonym that [`[identity_source]`](#identity_source)
holds, so the facade keeps no patient identity of its own. The `Patient`
logical id depends on the mapping set:

- **With a `Patient` party context:** the id is the party's
  `versioned_object_uid`. Creating or updating the `Patient` asks the identity
  source for its pseudonym before the party is committed, and the state store
  records the party against it, so a resource naming `Patient/<uid>` finds the
  EHR without asking again. A party the store has not recorded is read once,
  asked for, and recorded.
- **Without one:** the id is the pseudonym itself, so `Patient/<pseudonym>`
  needs no question to the identity source.

A subject named by `identifier`, and a `Patient` resource, is asked for by
its identifier in the first domain of `source_domains` it carries. One with no
identifier in an accepted domain, or an identifier with no `system`, answers
`422` naming the list. A failed question is never an EHR under another
subject: `422` when the identity source knows no such patient, does not know
the domain, or holds no single pseudonym for the patient, `503` when it timed out, could not be reached or
answered `429` or `5xx`, and `502` for any other answer, each naming the
status it answered.

A mapping can offer the resource's identifiers as the subject of the EHR,
as the published `KDS_admin_entry_person.yml` does with
`ehrStatusAddExternalREF`. The openEHR RM leaves which identifier
`EHR_STATUS.subject.external_ref` holds to the deployment, so
`ehr_status_identifier_system` names its `system`. A CDR that takes subject
pseudonyms only (FerroEHR with `[privacy] subject_namespaces`) takes the
system its pseudonyms are issued in. The reference is written the way the
facade writes the subject of an EHR it creates: namespace and scheme from the
`system`, id from the `value`, type `PERSON`. Before the
composition is committed the facade reads the `EHR_STATUS`: one that already
holds the reference is left as it is, one with no subject reference takes it
with `If-Match` on the version read, and one that names another subject
answers `409`. A CDR refusal of the write answers through the same status
table as a composition write, a `412` with the latest version as its `ETag`,
and nothing is committed after it. With the key unset, a write whose mapping
offers identifiers answers `422` naming the key; identifiers of another
system are left out of the subject reference, and two distinct identifiers of
the configured system answer `422`.

The two composition fields have no default. FHIRconnect puts them on the
project performing the mapping, and there is no correct language for a clinical
record you did not write, so an enabled facade with either key unset is a boot
error naming the key.

The identity map holds identifiers: a subject to its `ehr_id`, a `Patient`
party to its pseudonym, a resource id to the composition it came from, and the
source identity of every resource the facade consumed. It lives in the state store, so the facade needs `[state]` and
`[state.seal]`, and every replica shares it. No clinical content and no
identifier value in clear is written into it. Back the database up with the
CDR, because a lost map means the next create writes a second composition for a
resource the CDR already holds ([the identity store](container.md#the-state-store)).

### `[facade.references]`

How the facade resolves a reference a request names and does not carry, for a
`reference` mapping that reads the referenced resource. A relative reference
(`Observation/abc`), or an absolute one under `[facade] base_url`, names a
resource this server committed, and the facade reads it through the identity
map and the CDR as a read answers it. An absolute reference to another server
is fetched only from a base listed in `fetch_bases`, with redirects refused,
so by default nothing is fetched. A reference whose resource is absent,
because its base is not listed, the server answered `404` or `410`, or this
server holds no such resource, is a declared skip: the mapping proceeds
without it and the log line names the reference, the base and the upstream
status. A fetch that failed, because the server answered another status, the
fetch timed out or the body is not the referenced resource, refuses a request
whose mapping reads that reference with `502 Bad Gateway`, and the
`OperationOutcome` names the reference and the upstream status. FHIRconnect
says only that the engine "should attempt to GET it from the sending site. If
not possible, the engine proceeds with the mapping"; its strictness chapter
asks that "either all data should be mapped, or the mapping should fail", so
an upstream failure refuses. The allow-list, the depth and the timeout are
FerroBRIDGE's own design. A fetch speaks TLS 1.3 alone; `min_version = "1.2"`
lowers the floor for a sending site that cannot speak TLS 1.3.

Each key is settable as `FERROBRIDGE__FACADE__REFERENCES__<KEY>`, and
`fetch_bases` takes a TOML array:
`FERROBRIDGE__FACADE__REFERENCES__FETCH_BASES='["https://sender.example/fhir"]'`.
A base that is no `http` or `https` URL, or that carries a query or a
fragment, is a boot error naming `facade.references.fetch_bases`.

### `[facade.cors]`

The origins a browser app may call the facade's REST routes from, through
cross-origin resource sharing (the Integrate page,
[Browser apps](../integrate/facade-security.md#browser-apps-cors)). SMART App
Launch 2.2.0 asks a server that supports purely browser-based apps to admit
a client's registered origins on its FHIR REST API; the facade holds no
client registry, so this list is that registration. The
`CapabilityStatement` and the SMART discovery document answer any origin
with `Access-Control-Allow-Origin: *` whatever the list holds, and with
`[facade]` off the discovery document still does.

The key is settable as `FERROBRIDGE__FACADE__CORS__ALLOWED_ORIGINS` and takes
a TOML array: `FERROBRIDGE__FACADE__CORS__ALLOWED_ORIGINS='["https://app.example"]'`.
An origin is compared in its serialized form, so `https://App.Example/` admits
the browser's `https://app.example`. A value that is no `http` or `https`
origin, a wildcard `*`, `null`, or a URL with a path, a query or a user, is a
boot error naming `facade.cors.allowed_origins`: the REST routes carry the
caller's token, so they answer only an origin you name.

### `[facade.consent]`

The exchange of a patient's access directives as FHIR `Consent`, IHE BPPC and
IHE APPC (the Integrate page, [Consent and access directives](../integrate/facade-consent.md#consent-and-access-directives)).
Off, `Consent` is no resource type of the facade and the `CapabilityStatement`
lists none. On, the facade reads and writes the `EHR_ACCESS` of the patient's
EHR on the CDR, through the CDR's `EHR_ACCESS` read and a CONTRIBUTION, always
under the token the onward lane exchanges for the facade's caller, so the CDR
decides for the patient or the gate-keeper who asked. An enabled exchange
needs `[cdr.endpoint.credentials.onward]` or a `[[cdr.onward]]` table, and the
bridge refuses to start without one (`facade.consent.enabled` needs
`cdr.endpoint.credentials.onward`): it never reads or writes a patient's
directives under its own credential. Only the controller's `ACCESS_POLICY`,
which the CDR serves to its administrators, is read under the bridge's own
token.

Each key is settable as `FERROBRIDGE__FACADE__CONSENT__<KEY>`. The access
default has no default value, because it decides who reaches an EHR the
exchange writes first; an enabled exchange without it, or with another value,
is a boot error naming `facade.consent.default_access`. This is FerroBRIDGE's
own design.

### `[facade.app_state]`

SMART App State (SMART App Launch 2.2.0, Persisting App State), served as
`Basic` at the facade's base (the Integrate page,
[SMART App State](../integrate/facade-smart.md#smart-app-state)). Off, `Basic`
is an ordinary resource type a program may map. On, `Basic` is the App State
endpoint, the discovery document lists `smart-app-state`, and the
`CapabilityStatement` instantiates `smart-app-state-server`; a context that
maps `Basic` is then a boot error, and a reload that adds one is refused.

Each key is settable as `FERROBRIDGE__FACADE__APP_STATE__<KEY>`. The resources
live in the state store, so the endpoint needs `[state]`. App State can hold an
app's keys, so protect the state database as you protect the CDR's. The store
is FerroBRIDGE's own design.

### `[facade.launch_task]`

SMART launch `Task`s (SMART App Launch 2.2.0, Task profile for requesting a
SMART launch), served as `Task` at the facade's base (the Integrate page,
[SMART launch Tasks](../integrate/facade-smart.md#smart-launch-tasks)). Off,
`Task` is an ordinary resource type a program may map. On, `Task` serves the
`task-ehr-launch` and `task-standalone-launch` profiles; a context that maps
`Task` is then a boot error, and a reload that adds one is refused.

Each key is settable as `FERROBRIDGE__FACADE__LAUNCH_TASK__<KEY>`. The `Task`s
live in the state store, so the endpoint needs `[state]`. The store is
FerroBRIDGE's own design.

### `[facade.endpoint]`

The bridge's technical endpoints, the draft EEHRxF Annex X group
EHDSEndpoint, served read-only as `Endpoint` at the facade's base. No
openEHR content carries an endpoint, so which ones the bridge publishes is
FerroBRIDGE's own design. Off, `Endpoint` is an ordinary resource type a
program may map. On, `Endpoint/fhir` is the FHIR base and
`Endpoint/dicom-wado-rs` the DICOMweb service below; a context that maps
`Endpoint` is then a boot error.

Each key is settable as `FERROBRIDGE__FACADE__ENDPOINT__<KEY>`.

### `[facade.mhd]`

The IHE MHD 4.2.3 Document Responder over the documents the Composition
contexts assemble (the Integrate page,
[The IHE MHD Document Responder](../integrate/facade-documents.md#the-ihe-mhd-document-responder)).
Off, `DocumentReference` and `List` are ordinary resource types a program may
map. On, the facade serves them itself, a context that maps either is a boot
error, and `[facade.identifier_search]` must be on, since both searches take a
chained `patient.identifier`.

Each key is settable as `FERROBRIDGE__FACADE__MHD__<KEY>`.

### `[facade.summary]`

The patient summary, `GET /fhir/Patient/$summary?identifier=[system]|[value]`
and `GET /fhir/Patient/{id}/$summary` (HL7 IPS 2.0.1,
`OperationDefinition/summary`; the Integrate page,
[Patient summary](../integrate/facade-documents.md#patientsummary-writes-the-patient-summary)).
On, the server needs `[facade] packages`. It takes the `eehrxf` patient
summary template from the shipped sets `annex-x` and `eps`, or else from the
CDR at boot, where a missing template refuses the start. The form with an id
needs `[cdr] demographic` and a loaded `Patient` party context as well, and so
does `[shl]`.

Each key is settable as `FERROBRIDGE__FACADE__SUMMARY__<KEY>`.

### `[facade.identifier_search]`

The chained search through a patient's identifier:
`Condition?patient.identifier=MRN-1` and `subject.identifier`. A client
usually holds a patient number, not an EHR id. The facade looks the
identifier up in the CDR's demographic data with an AQL query rooted at a
demographic class, the way Cadasto's experimental AQL demographic extension
documents it. AQL 1.1.0 defines no demographic semantics, so both queries
are configuration, and the CDR must serve the extension. The reference CDR,
FerroEHR, serves the `PERSON`, `ORGANISATION` and `ROLE` roots from version
5.1.0.

A query's first column is the party's `uid/value`, and a versioned uid
counts as its party. The facade treats each party's uid as a patient's
logical id and finds its EHR the way every subject is found: through the
identity map, then `GET /ehr?subject_id=&subject_namespace=` under the
`[facade] subject_` keys. So the CDR's owner links each EHR to its party's
uid. An identifier that several parties carry matches the resources of each
of them, because R4 matches a bare value "irrespective of the value of the
system property" (FHIR R4 search §3.1.1.4.10); narrow it with
`[system]|[value]`. An identifier no party carries, or a party with no EHR,
adds nothing. Put no `LIMIT` in the query, because every row counts.

A query that does not bind the parameters it is handed is a boot error naming
the key. A CDR that refuses the query does not serve the extension, or not
this query of it: the search answers `501` with `not-supported`, naming the
extension and carrying the CDR's words, as the party search does.

### `[facade.party_search]`

The search on the types a party context serves: `Patient`, `Practitioner`,
`PractitionerRole` and `Organization`, by `identifier`, `name` or `_id`
(`Patient?identifier=MRN-1`, `Patient?name=jans`). The ITS-REST Demographic
API has no search, so for `identifier` and `name` the facade runs an AQL
query rooted at a demographic class, the Cadasto experimental AQL
demographic extension, and reads each party it names over the Demographic
API. `_id` needs no query: the facade reads the party the id names. The
reference CDR, FerroEHR, serves the `PERSON`, `ORGANISATION` and `ROLE`
roots from version 5.1.0 and answers `400` to a query rooted at `GROUP`,
`AGENT` or `PARTY_RELATIONSHIP`, which the search answers as `501`.

Each type has its own queries and none has a default, because the archetypes
a tenant stores and the dialect both move. A query's first column is the
party's `uid/value`, and a versioned uid counts as its party. Leave `LIMIT`
and `OFFSET` out: the facade pages the query with the query API's `offset`
and `fetch`. Keep to the forms the extension documents or Cadasto observed as
stable: a demographic root, `WHERE` and `LIKE` over the parameters,
`ORDER BY`, and a `CONTAINS` of a `CLUSTER` or an `ELEMENT`.

- **`identifier`** matches a bare value whatever its system, so two parties
  that carry it are two entries, and `[system]|[value]` runs `system_query`.
  Write it for `Patient`: the bridge finds out with it whether the CDR holds a
  patient already, before each create of one it does not know and
  [after a create the CDR gave no answer to](../integrate/fhir-facade.md#party-resources).
  Name the `ELEMENT` of the number once, as the example does, so that the
  value and the system are those of one number.
- **`name`** matches a name that starts with the value, ignoring case, as R4
  string search asks. The extension's `LIKE` is case-sensitive, so the value
  is bound three times as a prefix pattern (`jans*`): `$name` as typed,
  `$name_lower` in lower case and `$name_capitalised` with its first letter
  in upper case. Write the query to compare the name with each. A name in
  another case (`JANSEN` for `jans`) and an accent difference are not
  matched until the dialect can fold them. A value carrying `*` or `?` is a
  `400`.
- **`_id`** matches the one party with that id, and a party of another
  template matches nothing.
- **`_count`** is capped at `search_count_max`, and `_count=0` answers the
  number of matches in `total` with no entries.

A search takes one of these parameters, plus `_count` and the paging cursor.
A second one, or any other parameter, is a `400`, unless the client sends
`Prefer: handling=lenient`, which ignores it and reports it. A CDR that
answers `400` to a query does not serve the extension, or not this query of
it: the search answers `501` with `not-supported`, naming the extension and
carrying the CDR's words.

```toml
[facade.party_search]
enabled = true

[facade.party_search.types.Patient]
query = "SELECT p/uid/value FROM PERSON p WHERE p/details[id2]/items[id3]/value/id = $identifier ORDER BY p/uid/value ASC"
system_query = "SELECT p/uid/value FROM PERSON p CONTAINS ELEMENT n[id3] WHERE n/value/id = $identifier AND n/value/issuer = $system ORDER BY p/uid/value ASC"
name_query = "SELECT p/uid/value FROM PERSON p WHERE p/identities[id6]/details[id7]/items[id8]/value/value LIKE $name OR p/identities[id6]/details[id7]/items[id8]/value/value LIKE $name_lower OR p/identities[id6]/details[id7]/items[id8]/value/value LIKE $name_capitalised ORDER BY p/uid/value ASC"
```

The example fits the `Patient` of the shipped mappings, which is stored under
`openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0`. For persons under another definition, write the paths of
that one. **Try the queries on a patient you know before you use them:** search
`Patient?identifier=<system>|<number>`. A query that does not fit the definition finds nobody and gives
no error. The bridge then takes "nobody" for an answer and stores a second person. A query the CDR
refuses stops the create of each patient the bridge does not know.

A type with only `_id` needs no query: write its table empty. On with no
type, a `system_query` with no `query`, a query that does not bind its
parameters, and a type no party context serves are boot errors naming the
key. `enabled` is settable as `FERROBRIDGE__FACADE__PARTY_SEARCH__ENABLED`;
write the `types` tables in the file, because an environment key is read in
lower case and a resource type name does not survive it.

### `[auth]`

Inbound authentication: the FHIR routes and the operator API as a SMART App
Launch 2.x resource server. The section is the one `ferrohealth-smart`, the
FerroHEALTH resource-server crate, defines for every product, and it is **on
by default**: `serve` refuses to start a facade, an operator API or a
FHIRconnect operations lane until `[auth]` names an issuer in an
`[auth.issuer.<name>]` table, or until `enabled = false` says the bridge runs on a
network only trusted callers reach. A server that serves only `/` and the
health routes, and the jobs (`cdm init`, `etl run`, `mapping check`), read no
`[auth]`. **While it is off, the facade authenticates no caller and serves
every request that reaches it**, reads and writes of patient data included,
and the server logs a warning saying so at start-up. The
[FHIR facade](../integrate/facade-security.md#security) page says what a caller
sends and what each refusal looks like.

#### `[auth.issuer.<name>]`

Each trusted authorization server is one table named for it, such as
`[auth.issuer.clinic]`, and every setting of an issuer lives on its table or
the tables nested under it. A name is a lower-case letter followed by at most
63 lower-case letters, digits and `_`; any other refuses the start, and so
does a key that names an issuer table no table carries, listing the names
there are. The tables are read in the order of their names, and that order
decides nothing.

A token carries `typ: at+jwt` or `application/at+jwt` and the claims `iss`,
`exp`, `aud`, `sub`, `client_id`, `iat`, `jti` and `scope` (RFC 9068 §2.2
and §4). The authorization server's client registry is the one list of
clients: a token of a trusted issuer whose `aud` names the bridge admits its
client, and the bridge keeps no client list. The caller is read from the
token's standard claims. A token whose `sub` equals its `client_id` is a
machine's client credentials token (RFC 9068 §2.2). Any other token is a
user's, named by the resource type of its `fhirUser` (`Patient`,
`Practitioner`, `PractitionerRole`, `RelatedPerson` or `Person`, SMART App
Launch 2.2.0, Scopes and Launch Context), with its `patient` claim as the
launch context and an RFC 8693 `act` as the actor who acts for them. A valid
token that reads as none of these is refused with `401`. A token is checked
by the issuer its `iss` names.

The `[auth.issuer.<name>.profile]` table sets the profile keys:

#### `[auth.issuer.<name>.assurance]`

What the issuer's tokens say about the authentication behind them. The
issuer writes the authentication context class as a claim (`acr`, OpenID
Connect Core 1.0 §2), and the table maps each value to an eIDAS level of
assurance (Regulation (EU) No 910/2014 Art 8(2)). A token with no mapped
value carries no level, and so does a Basic credential. The
[`[assurance]`](#assurance) section names the level each route class
requires.

```toml
[auth.issuer.ferrosmart.assurance]
levels = { "http://eidas.europa.eu/LoA/low" = "low", "http://eidas.europa.eu/LoA/substantial" = "substantial", "http://eidas.europa.eu/LoA/high" = "high" }
```

#### The described issuer

The discovery document and the `CapabilityStatement` describe one
authorization server: a user launch starts at its authorization endpoint,
and a backend client takes its tokens from its token endpoint (SMART App
Launch 2.2.0, Conformance, Metadata, and Backend Services, Retrieve
`.well-known/smart-configuration`). SMART does not say which of several
trusted issuers that is, so `ferrohealth-smart` fixes one rule for the
FerroHEALTH servers, and the order of the issuer tables never decides:

- With `described_issuer`, the bridge describes that issuer once it is a
  trusted issuer whose metadata it holds.
- Otherwise it describes the one SMART issuer whose metadata it holds. A
  `federation` issuer is another party's, so it is never described unnamed.
  Several SMART issuers refuse the start, naming them and the key, and so
  does none: an issuer read from a `jwks_file` names no authorization
  endpoint.

```toml
[auth.issuer.clinic]
issuer = "https://auth.example.org/realms/clinic"
algorithms = ["RS256"]

[auth.issuer.partner]
issuer = "https://partner.example.net"
role_claims = []
```

Both issuers take the facade's `base_url` as their audience.

`[[auth.basic.users]]` tables admit HTTP Basic callers (RFC 7617) beside the
tokens. A Basic credential is always a person's, never a machine's: each
table names one person and holds the credential alone, `user` and the
Argon2id PHC string of the password as `password_hash` or in the file
`password_hash_file`. A `scopes` or `roles` key in the table is refused as
unknown: what the person is granted is set in
[`[basic_grants]`](#basic_grants). `[auth.basic]
cache_ttl` (default `"5min"`) is how long a password that verified is
remembered, so a repeat request skips the Argon2id derivation; `"0s"`
remembers none.

```toml
[[auth.basic.users]]
user = "operator"
password_hash_file = "/run/secrets/operator.phc"

[basic_grants.operator]
scopes = ["__ferrobridge.operator"]
```

A machine that calls the facade, such as an ETL client or another
FerroHEALTH product, holds a client credentials token (RFC 6749 §4.4) that
its authorization server issues: register it as a client of an issuer the
section trusts, grant it the SMART `system/` scopes it
needs, and send the token as `Authorization: Bearer`. The bridge is a
resource server and issues no token itself.

At start-up the server reads each issuer's metadata, at
`/.well-known/oauth-authorization-server` inserted before the issuer's path and
on a `404` at the issuer followed by `/.well-known/openid-configuration`, and
the key set its `jwks_uri` names. Metadata naming another issuer, metadata
without a `jwks_uri`, a first issuer without a `token_endpoint`, and a key
set that cannot be read each refuse the start. A key set older than
`jwks_max_age` is read again before a token is checked against it. A
token whose `kid` the key set does not hold makes the server read the key set
once more, which is how a key rotation arrives, and never more often than
`jwks_refresh_interval`.

An authorization server whose access tokens are opaque, so the bridge cannot
check them against a key set, is checked by OAuth 2.0 Token Introspection
(RFC 7662) instead: `mode = "introspection"` on its issuer table, with an
`[auth.issuer.<name>.introspection]` table. The bridge posts each token to
the issuer's introspection endpoint under its own credential, admits it when
the answer is `active: true` with `scope`, `client_id` and `exp` (SMART App
Launch 2.2.0, Token Introspection), checks an `iss` and an `aud` the answer
carries against `issuer` and `audience`, and reads the scopes and the
`patient` launch context as it reads a JWT's. An answer is held until its
`exp` and never longer than `cache_max_age`, so a revoked token
passes for at most that long. An inactive token is refused with `401`; an
endpoint that fails answers `503`. An introspected issuer takes no
`jwks_file`, and sits beside issuers checked by their key sets.

```toml
[auth.issuer.clinic]
issuer = "https://auth.example.org/realms/clinic"
mode = "introspection"

[auth.issuer.clinic.introspection]
cache_max_age = "30s"

[auth.issuer.clinic.introspection.client]
client_id = "ferrobridge-rs"
client_secret_file = "/run/secrets/introspection-secret"
```

An environment variable addresses an issuer by its name, such as
`FERROBRIDGE__AUTH__ISSUER__CLINIC__CLOCK_SKEW`, and `FERROBRIDGE__AUTH__ISSUER`
set to a URL is refused, since `issuer` is a table of tables. The section's own keys read from the environment, such as
`FERROBRIDGE__AUTH__ENABLED` and `FERROBRIDGE__AUTH__PRODUCT_SCOPE`.
Apart from the Basic users' hashes and the introspection credential the
section holds no secret: the resource server checks signatures with the
issuer's public keys.

### `[basic_grants]`

What each Basic user of `[[auth.basic.users]]` is granted, one table per
user named by its user-id, `[basic_grants.<user-id>]`. The facade and the
operator API check the scopes as they check a token's. A user with no table
is granted nothing.

A table naming a user `[[auth.basic.users]]` does not list refuses the start,
naming the user, so a misspelt user-id never grants anything. The section
holds no secret.

```toml
[basic_grants.clinician]
scopes = ["user/Condition.rs", "user/Observation.rs"]
```

### `[assurance]`

The eIDAS level of assurance each guarded route class requires of a caller,
read from the token as its issuer's
[`[auth.issuer.<name>.assurance]`](#authissuernameassurance) table maps it.
Both keys are off by default.

A request below the level answers `401` with an `OperationOutcome` and the
RFC 9470 §3 step-up challenge, which names the values of the caller's
issuer that meet it, so the client can ask the authorization server for a
stronger login:

```http
WWW-Authenticate: Bearer error="insufficient_user_authentication", error_description="assurance-below-minimum", acr_values="http://eidas.europa.eu/LoA/high http://eidas.europa.eu/LoA/substantial"
```

A token with no `acr`, a value its issuer's `levels` does not name, and a
Basic credential carry no level, so each is refused whenever a minimum is
set. An issuer's own `minimum` holds beside the route class, and the higher
of the two decides. A minimum no issuer's `levels` reaches refuses the
start, and so does a minimum while `[auth]` is off. The facade's access
record carries the level each admitted caller reached. Which routes need
which level is the deployment's: RFC 9470 §3 leaves it to the resource
server. The xShare Yellow Button deployment sets `substantial` on both:
Implementing Regulation (EU) 2026/2099 Art 6(3) holds a health professional
to that level in cross-border exchange, and the bridge holds the person to
the same.

```toml
[assurance]
fhir = "substantial"
shl = "substantial"
```

### `[hl7v2]`

The HL7 v2 face's listeners: MLLP whose messages are written into the CDR
through the facade's ingest service. It is off until `enabled` is true, and
an enabled face needs `[facade] enabled`, [`[state]`](#state),
[`[terminology]`](#terminology) and at least one listener. This lane reaches identifiable data. The senders are MLLP
sources the operator API writes ([inbound sources](operator-api.md#inbound-sources)),
each with its routes by MSH-3 and MSH-4 and how its messages are read and
committed, so adding a device needs no restart and no new port. The
[HL7 v2 face](hl7v2-face.md) page states what it does with a message and how
it answers.

A table that names some TLS files and not others, a `frame_limit` of
`"0B"`, a `max_connections` of `0`, and a plain listener on the TLS listener's port are each a boot
error naming the key. The TLS listener speaks TLS 1.3 alone until
`[hl7v2.tls] min_version = "1.2"` lowers the floor for senders that speak
only TLS 1.2 ([HL7 v2 face](hl7v2-face.md)).

### `[change_feed]`

The source the change-feed consumers follow: the commits of the CDR, read
after each consumer's own watermark. It is off until `enabled` is true, and
an enabled feed is a boot error without a `[cdr]` section, without a
[`[state]`](#state) section, which keeps the watermarks of the `aql` source,
the dead letters and the reader leases, and while no consumer section is
switched on. The [change feed](../integrate/change-feed.md)
page states what each source reads and what it cannot guarantee. No
specification governs the change feed: it is FerroBRIDGE's own design.

An unknown `source`, a `start` that names no
instant, a `page_size` or `max_attempts` outside 1 to 1000, a wait or a `lease` of `"0s"`,
a `max_poll_interval` below `poll_interval`, a `max_backoff` below `backoff`,
and a `url` that is no http or https base without a query or a fragment are
each a boot error naming the key. Both sources call
the CDR with the `[cdr]` credentials.

### `[events]`

The AMQP publisher of the commit events: a consumer of the change feed that
republishes each event to a RabbitMQ topic exchange. It is off until
`enabled` is true, and an enabled lane is a boot error without
`[change_feed] enabled`. The [events lane](../integrate/events.md) page
states the message, the routing keys and the delivery guarantees. No
specification governs the lane: it is FerroBRIDGE's own design.

A missing `reader`, `url` or `exchange`, a reader name outside its alphabet,
a URL that is not `amqp://` or `amqps://` (the refusal never repeats the URL,
which may carry a password), a `confirm_timeout` of `"0s"`, and a queue named
twice or with no binding are each a boot error naming the key. An `amqps`
connection speaks TLS 1.3 alone and trusts the webpki root set;
`min_version = "1.2"` lowers the floor for a broker that cannot speak TLS
1.3. Over
`[change_feed] source = "ferroehr"`, a CDR that answers `404` for the reader
refuses the start.

### `[fhir_outbound]`

The outbound FHIR lane: a consumer of the change feed that maps each changed
composition to FHIR R4 through the facade's programs and delivers it to a FHIR
endpoint as one `transaction` Bundle per event. It is off until `enabled` is
true, and an enabled lane needs `[change_feed] enabled` and `[facade]
enabled`. It carries identifiable clinical data: the start logs a warning
naming the endpoint host. The [outbound FHIR lane](../integrate/fhir-outbound.md)
page states what an event delivers and the delivery guarantees. No
specification governs the lane: it is FerroBRIDGE's own design.

The `endpoint` table is the family's outbound endpoint table, sent through
`ferrohealth-smart`'s outbound client, which follows no redirect and renews a
token the endpoint refuses with `401` once.

A missing `reader`, `endpoint.url` or `emitted`, a reader name outside its
alphabet or another consumer's, an `http` base without `cleartext`, the
facade's own base, an `endpoint.timeout` of `"0s"`, and the lane without the change
feed or the facade are each a boot error naming the key. A record file that
cannot be opened refuses the start.

### `[omop_incremental]`

The incremental OMOP load: a consumer of the change feed that commits each
changed composition to the CDM database through the same step `etl run`
commits it with. It is off until `enabled` is true, and an enabled load is a
boot error without `[change_feed] enabled`, `[etl]`, `[cdm]` and an OMOCL
directory (`[mappings] omocl`, or `[operator] enabled` with `[state]`). It reads the
`[etl]` concepts, visits, derived-table scope and deletion policy, and leaves
`[etl] aql` unused. The [OMOP ETL](../integrate/omop-etl.md#the-incremental-load)
page states what it reads and writes. No specification governs the
incremental load: it is FerroBRIDGE's own design.

A missing `reader`, a reader name outside its alphabet or equal to the
events lane's, and a missing section the load runs over are each a boot error
naming the key. The OMOCL set that does not load and a CDM database the
concept resolver cannot reach refuse the start. Over `[change_feed] source =
"ferroehr"`, a CDR that answers `404` for the reader refuses the start.

### `[shl]`

The person's SMART Health Links, the one-time share of their patient
summary (SMART Health Cards and Links 1.0.0; the Integrate page,
[The Yellow Button API](../integrate/yellow-button.md)). On, the server needs
`[facade.summary]`, `[auth]`, `[state]` and `[state.seal]`. The links live in
the state store, so every replica serves and revokes the same ones: each
change of a link holds its row, so a file location is served once and the
passcode attempts and the answers are counted across replicas. A link's
manifest id, its handle and each location token are stored as their SHA-256,
the handle also sealed so its owner can list it, and the sweep of expired
links runs on one replica at a time.

Each key is settable as `FERROBRIDGE__SHL__<KEY>`.

### `[audit]`

The bridge's own access records: one Regulation (EU) 2025/327 Annex II 3.2
record per facade access an authenticated caller makes, and one system import
record per message the HL7 v2 face commits, each sent as a FHIR R4
`AuditEvent` over the IHE ITI-20 ATX: FHIR Feed to an Audit Record
Repository. It is off until `enabled` is true, and an enabled lane needs
`[facade] enabled`, `[auth]` and [`[state]`](#state), whose audit outbox
the records wait in. The [access record](access-record.md) page
states what each surface records and where. The section's shape is
FerroBRIDGE's own design.

The category map the records are classified by is the `audit-categories`
settings register, which the operator API reads and writes
([settings registers](operator-api.md#settings-registers)). A missing
`endpoint.url`, an `http` base without `cleartext`, a zero timeout, and the
lane without the facade, `[auth]` or `[state]` are each a boot error naming
the key.

### `[operator]`

The operator API under `/operator`, which an operator console reads the
engine state and the mapping files through. It is off until `enabled` is
true, and it needs `[auth]`: an `[operator]` section turned on while
`[auth]` is off, or names no issuer, refuses the start. With `[state]`, it
saves the console's mapping files as revisions in the state store; without
it, it checks and saves nothing. The [operator API](operator-api.md) page
has the routes and the scope.

### `[notifications]`

The mail server the notifier mails through. Which events are sent, and to
which addresses and webhook, is the `notifications` register's, changed at
runtime through the [operator API](operator-api.md#settings-registers);
the server is the file's, so the register shows it and refuses a write of
it. Without `[notifications.smtp]` the notifier posts to a webhook alone,
and the register refuses an email address.

| Key | Default | Meaning |
|---|---|---|
| `smtp.host` | none | The mail server's host name |
| `smtp.port` | `587` | Its port, `465` by convention for `implicit` |
| `smtp.tls` | `starttls` | `starttls` (RFC 3207), refusing a server that does not offer it, or `implicit` TLS (RFC 8314 §3.3); never in the clear |
| `smtp.from` | none | The sender every message names, such as `FerroBRIDGE <bridge@example.org>` |
| `smtp.username` | none | The user name the server takes, set with a password |
| `smtp.password`, `smtp.password_file` | none | Its password, inline or from a file |

### `[operations]`

The `$tofhir` and `$toopenehr` lane. Both operations are pure transformations
and reach no CDR on a request, so they are served whenever `[mappings]
directory` or `shipped` is set and the templates load, from `[mappings] templates` or from
the CDR at boot. Without a mapping directory the two routes answer `503`.

The FHIRconnect engine chapter puts the composer and the context start time on
the engine and the composition language and territory on the project performing
the mapping, so set the last two: a template whose reference model requires
them refuses to build a composition without them, and `$toopenehr` then answers
an `OperationOutcome` naming the missing field.

### `[usage_report]`

The installation report `serve` sends to FerroPULSE. It is on by default and
sends nothing until `state_dir` names a writable directory, and a CI
environment (`GITHUB_ACTIONS` or `CI` set to `true` or `1`) keeps it off
whatever `enabled` says. [The usage report](usage-report.md) lists every field
it carries.
The report travels over TLS 1.3 alone; `min_version = "1.2"` lowers the
floor for a collector that cannot speak TLS 1.3.

## The secrets, in one place

| Variable | File sibling |
|---|---|
| `FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__PASSWORD` | `FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__PASSWORD_FILE` |
| `FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET` | `FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET_FILE` |
| `FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__PASSWORD` | `FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__PASSWORD_FILE` |
| `FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET` | `FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET_FILE` |
| `FERROBRIDGE__CDM__URL` | `FERROBRIDGE__CDM__URL_FILE` |
| `FERROBRIDGE__STATE__URL` | `FERROBRIDGE__STATE__URL_FILE` |
| `FERROBRIDGE__STATE__SEAL__LOOKUP_KEY` | `FERROBRIDGE__STATE__SEAL__LOOKUP_KEY_FILE` |
| `FERROBRIDGE__EVENTS__URL` | `FERROBRIDGE__EVENTS__URL_FILE` |
| `FERROBRIDGE__NOTIFICATIONS__SMTP__PASSWORD` | `FERROBRIDGE__NOTIFICATIONS__SMTP__PASSWORD_FILE` |
| `FERROBRIDGE__FHIR_OUTBOUND__ENDPOINT__CREDENTIALS__PASSWORD` | `FERROBRIDGE__FHIR_OUTBOUND__ENDPOINT__CREDENTIALS__PASSWORD_FILE` |
| `FERROBRIDGE__FHIR_OUTBOUND__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET` | `FERROBRIDGE__FHIR_OUTBOUND__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET_FILE` |
| `FERROBRIDGE__AUDIT__ENDPOINT__CREDENTIALS__PASSWORD` | `FERROBRIDGE__AUDIT__ENDPOINT__CREDENTIALS__PASSWORD_FILE` |
| `FERROBRIDGE__AUDIT__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET` | `FERROBRIDGE__AUDIT__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_SECRET_FILE` |

Prefer the `_file` route: a Docker or Kubernetes secret arrives as a file, and
a file never shows up in `docker inspect` or a process listing.

## What a bad configuration does

The server refuses to start and prints the refusal on stderr naming the key,
the variable that set it and, for an unknown key, the closest known one, then
exits 78, `EX_CONFIG`; up to several refused keys are reported at once. These
are refused:

- an unknown key or an unknown section;
- a value of the wrong type, or one that is not a socket address, a URL, a
  release name or a `tracing` filter;
- `[server.caller_rate]`;
- a user beside the OAuth section of the same credentials section, an OAuth
  section with both an `issuer` and a `token_endpoint` or neither, an
  `issuer` that is not an `https` URL free of a query and a fragment, a
  `scope` that is not scope tokens, a `resource` with a fragment, and a
  `private_key_jwt` client without a readable `private_key_file`;
- an `[auth]` section with no issuer or audience while a guarded surface is
  served, an algorithm that is symmetric or unknown, a clock skew over 300
  seconds, a `token_profile` other than `rfc9068` and `jwt`, a Basic user
  whose hash is no Argon2id PHC string, a capability SMART App Launch 2.2.0
  does not define that is no full URI, a `scopes_supported` value that is
  not one scope token, and a `product_scope` outside the two SMART
  extension forms;
- a `[basic_grants]` table naming a user `[[auth.basic.users]]` does not
  list, or granting a `system/` scope;
- a `[cdm] url` that names no `sslmode`, or one that falls back to plaintext
  or is not a libpq mode, a `[cdm] url` to a host on the network whose `sslmode` is
  short of `verify-full` while `unverified_transport` is off, an `sslrootcert` file that cannot be read or holds no PEM certificate, and a
  `PGSSLROOTCERT`, `PGSSLCERT` or `PGSSLKEY` in the environment;
- the same faults of the `[state]` URL and its CA, a `[state] max_connections`
  of 0 or an `acquire_timeout` of `0s`, and a `[state.seal]` key that is not
  the base64 of 32 bytes, an id outside its alphabet, an id listed twice, or
  a section with no key;
- a secret set both inline and through its `_file` sibling;
- a section that is present and names no value for a key it needs.
- `[operator] enabled` while `[auth]` is off.

## An example

```toml
[server]
listen = "0.0.0.0:8080"

[telemetry]
format = "json"

[cdr]
endpoint.url = "https://cdr.example.org/ehrbase/rest/openehr/v1"

[cdr.endpoint.credentials]
user = "ferrobridge"
password_file = "/run/secrets/cdr-password"

[terminology]
endpoint.url = "https://tx.example.org/r4"
wire_version = "r4"

[mappings]
directory = "/etc/ferrobridge/mappings"

[identity_source]
endpoint.url = "https://pix.example.org/fhir"
pseudonym_domain = "https://example.org/fhir/sid/pseudonym"
source_domains = ["http://fhir.nl/fhir/NamingSystem/bsn", "https://example.org/fhir/sid/mrn"]

[facade]
enabled = true
base_url = "https://bridge.example.org/fhir"
ehr_policy = "create_on_first_write"
composition_language = "en"
composition_territory = "GB"

[facade.custodian]
name = "Example Hospital"
identifier_system = "urn:oid:2.999.1.1"
identifier_value = "example-hospital"

[state]
url_file = "/run/secrets/state-url"

[state.seal]
lookup_key_file = "/run/secrets/state-lookup-key"

[[state.seal.keys]]
id = "2026-11"
key_file = "/run/secrets/state-seal-2026-11"

[[state.numbers.keys]]
id = "2026-12"
key_file = "/run/secrets/state-numbers-2026-12"

[auth.issuer.clinic]
issuer = "https://auth.example.org/realms/clinic"
```

The issuer's tokens are for the facade when their `aud` names
`[facade] base_url`, the default `audience` of an issuer table.
