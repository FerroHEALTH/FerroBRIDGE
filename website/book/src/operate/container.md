<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The container image

FerroBRIDGE ships as one image carrying one binary, and the
[operator console](operator-console.md) as a second image beside it. This
page describes both images, the quickstart `compose.yaml`, the variables the
server reads, and the health probe you point your orchestrator at. Each
release publishes the bridge to `ghcr.io/ferrohealth/ferrobridge` and the
console to `ghcr.io/ferrohealth/ferrobridge-console` under its version tag,
with provenance and SBOM attestations, beside the release binaries on the
GitHub release page.

No specification governs packaging, the process model, or health probes: this
page is FerroBRIDGE's own design.

<!-- toc -->

## What the image is

| Fact | Value |
|---|---|
| Registry and repository | `ghcr.io/ferrohealth/ferrobridge` |
| Tag | the product version, for example `0.0.1`; each release publishes its own |
| Base | `gcr.io/distroless/static-debian13:nonroot`, pinned by index digest |
| Platforms | `linux/amd64` and `linux/arm64` |
| User | uid 65532, gid 65532, written numerically |
| Entrypoint | `/usr/local/bin/ferrobridge`, exec form, with `serve` as the default command |
| Port | 8080/tcp |

The base is distroless static: CA certificates, time zone data, an
`/etc/passwd` carrying the non-root user, and a `/tmp`. There is no shell, no
package manager, and no HTTP client, so the image cannot run a script and
nothing can be installed into it at runtime. The binary is a static musl build
that the release lane produces, attests, and stages before the image is built;
the image compiles nothing.

The user is written as `65532:65532` rather than as a name because the kubelet
cannot resolve a name against an image it does not read, so a named `USER`
makes `runAsNonRoot: true` refuse the pod.

Every build-independent OCI label is set in the recipe
(`org.opencontainers.image.title`, `.description`, `.url`, `.documentation`,
`.source`, `.vendor`, `.licenses`, `.base.name`). The release lane adds the
version, revision and creation labels at build time, so the same file produces
a correctly labelled image at every cut.

The tag scheme follows the product version, and a version is never rebuilt: a
bad cut ships forward as the next patch version.

## Running it with compose

`compose.yaml` at the repository root is the quickstart, and every release
attaches it with its `.sha256sum`. It is one self-contained file that mounts
nothing from the repository, so it needs Docker Compose 2.23.1 or newer and
no checkout. Download it, create the secret files beside it, and start:

```sh
curl -fsSLO https://github.com/FerroHEALTH/FerroBRIDGE/releases/latest/download/compose.yaml
mkdir -p secrets && chmod 700 secrets
printf '%s' "$CDM_PASSWORD" > secrets/cdm_password
printf 'postgresql://ferrobridge:%s@cdm:5432/omop?sslmode=verify-full&sslrootcert=/etc/cdm-ca/ca.pem' "$CDM_PASSWORD" > secrets/cdm_url
printf '%s' "$CDR_PASSWORD" > secrets/cdr_password
printf '%s' "$TX_PASSWORD" > secrets/terminology_password
chmod 644 secrets/*

docker compose up --wait
curl http://127.0.0.1:8080/health/liveness
```

Compose refuses to start a service whose secret source file is missing, so
create all four even when a lane is off; a file nothing reads may be empty.
Compose mounts each file with the mode it has on your machine and the bridge
runs as uid 65532, so the files are `0644`, in a directory only you can open.
Never commit them.

The published port binds `127.0.0.1` by default. A published port is DNAT'd
ahead of the host firewall's own chains, so a port published on `0.0.0.0` is
reachable from the network even when the firewall says otherwise
([Docker: packet filtering and
firewalls](https://docs.docker.com/engine/network/packet-filtering-firewalls/)).
To serve another machine, run the [Caddy overlay](proxy.md), or name the
interface a proxy of your own reaches:

```sh
FERROBRIDGE_BIND_HOST=10.0.0.7 docker compose up
```

The service runs with a read-only root filesystem, every Linux capability
dropped, and `no-new-privileges:true`. There is no `tmpfs` beside it because
the quickstart's server writes almost nothing: no cache, no scratch file, no
upload directory, and every secret is read once at boot. It keeps the
[usage report](usage-report.md)'s instance id on the named volume
`ferrobridge-state`, mounted at `/home/nonroot`, the image's home directory,
which its runtime user owns. The FHIR facade keeps its identity map in the
state store, a PostgreSQL database, and the facade is off until you turn it on.

### The FHIR facade

The facade stands between FHIR clients and four servers you name: the openEHR
CDR, the patient index, the authorization server and the terminology server.
Its state store comes with the compose file. The header of `compose.yaml` shows
a complete configuration; save it as `config/ferrobridge.toml`, put your
servers in it, and start:

```sh
FERROBRIDGE_CONFIG=/etc/ferrobridge/ferrobridge.toml \
  docker compose --profile facade up --wait
```

- **The state store** gets its certificate, its password and its three keys on the
  first start. They stay on the volumes `state-ca`, `state-tls` and
  `state-keys`. Back up `state-keys` with the database: without the keys the
  store cannot be opened.
- **The mappings** are the shipped set `annex-x`, and `store_templates = true`
  lets the bridge put its templates into the CDR. Leave it out when the
  administrator of the CDR loads them
  ([`[mappings]`](configuration.md#mappings)).
- **The patients** stay in the patient index. The CDR knows each by a pseudonym,
  so it needs no names. When your CDR holds the patients itself, set
  `[cdr] demographic = true`, and the set serves them as `Patient` too.

The patient summary is checked against the published HL7 packages before it is
served. They keep their publishers' licences and are no part of the image, so
the `summary` profile fetches each one and holds it to its sha256. Add this to
the configuration and start with both profiles:

```toml
[facade]
packages = [
  "/var/lib/ferrobridge/packages/hl7.fhir.eu.base-2.0.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.eu.eps-1.0.0-ballot.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.eu.extensions.r4-1.3.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.r4.core-4.0.1.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.uv.extensions.r4-5.2.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.uv.extensions.r4-5.3.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.uv.ipa-1.1.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.uv.ips-2.0.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.uv.ips-2.0.1.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.uv.smart-app-launch-2.0.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.fhir.uv.xver-r5.r4-0.1.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.terminology.r4-6.2.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.terminology.r4-6.3.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.terminology.r4-6.5.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.terminology.r4-7.1.0.tgz",
  "/var/lib/ferrobridge/packages/hl7.terminology.r4-7.2.0.tgz",
  "/var/lib/ferrobridge/packages/ihe.pharm.mpd.r4-1.0.0-comment-2.tgz",
]
summary.enabled = true
summary.operator = "Example clinic"
```

```sh
FERROBRIDGE_CONFIG=/etc/ferrobridge/ferrobridge.toml \
  docker compose --profile facade --profile summary up --wait
```

[The state store](#the-state-store) says what it needs outside compose.

## The state store

The facade, and every other lane that keeps state, needs the state store
([`[state]`](configuration.md#state) and
[`[state.seal]`](configuration.md#stateseal)), a PostgreSQL 19 database every
replica shares; [The state store and high availability](high-availability.md)
says what it holds. In the container:

- **What it needs:** the `[state]` URL, the `[state.seal]` keys and the
  [`[state.numbers]`](configuration.md#statenumbers) keys, each through its `_file` sibling from a mounted secret. The container writes no
  file for the store, so a read-only root filesystem needs no volume for it.
- **The lookup key never changes:** every stored digest depends on it, so
  the server pins its fingerprint in the store and refuses to start under
  another key. Back the key up with the database.
- **Backups:** back the database up with the CDR. A lost identity map makes
  the next create of a resource the CDR already holds write a second
  composition, and a client's FHIR ids stop resolving
  ([Failure and identity behaviour](failure-and-identity.md)).

A Kubernetes pod spec mounts the secrets as files:

```yaml
containers:
  - name: ferrobridge
    securityContext:
      readOnlyRootFilesystem: true
    env:
      - name: FERROBRIDGE__STATE__URL_FILE
        value: /run/secrets/ferrobridge/state_url
      - name: FERROBRIDGE__STATE__SEAL__LOOKUP_KEY_FILE
        value: /run/secrets/ferrobridge/lookup_key
    volumeMounts:
      - name: secrets
        mountPath: /run/secrets/ferrobridge
        readOnly: true
volumes:
  - name: secrets
    secret:
      secretName: ferrobridge
```

The sealing keys are lists (`[[state.seal.keys]]` and `[[state.numbers.keys]]`),
so name them in the configuration file, each with its `key_file`.

## The environment variables

Every key is settable as `FERROBRIDGE__<SECTION>__<KEY>`, and
[Configuring the server](configuration.md) is the complete reference with every
default and every refusal. This section covers the variables the quickstart
names.

The image sets one of them itself: `FERROBRIDGE__SERVER__LISTEN=0.0.0.0:8080`,
because the binary's own default is loopback and no container can publish a
loopback port.

The quickstart passes the upstream variables through from your shell or your
`.env` file rather than defaulting them, because an empty base URL is a boot
error while an absent one is a lane the server never starts. Set the ones you
use:

```sh
FERROBRIDGE__CDR__ENDPOINT__URL=https://cdr.example.org/openehr/v1
FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__USER=ferrobridge
FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__PASSWORD_FILE=/run/secrets/cdr_password
FERROBRIDGE__TERMINOLOGY__ENDPOINT__URL=https://tx.example.org/r4
FERROBRIDGE__TERMINOLOGY__WIRE_VERSION=r4
FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__USER=ferrobridge
FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__PASSWORD_FILE=/run/secrets/terminology_password
FERROBRIDGE__CDM__URL_FILE=/run/secrets/cdm_url
```

The CDR takes basic authentication, as above, or a token the bridge obtains
with the OAuth 2.0 client credentials grant: leave the two basic variables
unset and set the `FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__` variables
([`[cdr.endpoint.credentials.oauth]`](configuration.md#cdrendpointcredentialsoauth-and-terminologyendpointcredentialsoauth)), with the
client secret in a compose secret of your own.

The terminology server takes the same two modes under its own names:
`FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__USER` and
`FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__PASSWORD_FILE`, read from the
`terminology_password` secret as above, or
`FERROBRIDGE__TERMINOLOGY__ENDPOINT__CREDENTIALS__OAUTH__ISSUER` (or `__TOKEN_ENDPOINT`),
`__CLIENT_ID`, `__CLIENT_SECRET_FILE` and `__AUDIENCE`
([`[terminology.endpoint.credentials.oauth]`](configuration.md#cdrendpointcredentialsoauth-and-terminologyendpointcredentialsoauth)).
The CDR takes the same five OAuth variables under
`FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__`. Leave every credential variable of a
server that checks no credentials unset.

Inbound authentication is on by default
([`[auth]`](configuration.md#auth)), so a bridge that serves the FHIR facade,
the operator API or the FHIRconnect operations refuses to start until it
names the authorization server that issues its callers' tokens:

```sh
FERROBRIDGE__AUTH__ISSUER__CLINIC__ISSUER=https://auth.example.org/realms/clinic
```

The issuer is named `clinic` here, and its audience is the facade's
`base_url` (`FERROBRIDGE__FACADE__BASE_URL`).

On a network only trusted callers reach, `FERROBRIDGE__AUTH__ENABLED=false`
serves those routes open instead.

Every credential is reachable through a `_file` sibling read once at boot, and
that is what the compose secrets are for: a secret mounts at
`/run/secrets/<name>`, so the `_file` variable names that path and the value
never enters the environment, where `docker inspect` would show it. Setting a
value together with its `_file` sibling is a boot error, and a refused
configuration exits 78.

`FERROBRIDGE_CONFIG` names a TOML file instead, for a deployment that mounts
its configuration rather than setting variables.

A container's stdout is no terminal, so the default `auto` format writes one
JSON object per line with no colour and no banner, and you configure nothing
for a log collector to read it. Set `FERROBRIDGE_LOG_FORMAT=pretty` to read
the banner and human-readable lines in `docker compose logs`
([The console](configuration.md#the-console)).

## The health probe

A distroless image has no shell and no HTTP client, so the image's
`HEALTHCHECK` runs the binary itself: `ferrobridge healthcheck` asks the
running server for `GET /health/readiness` on loopback (where
`FERROBRIDGE__SERVER__LISTEN` says, over TLS when `[server.tls]` is set) and
exits 0 only on `200`. It checks every 30 seconds after a 60-second start
period. Kubernetes ignores the instruction and keeps its own probes. The
endpoints, the FerroHEALTH family's (`ferrohealth-server`):

- `GET /health/liveness` answers `200` while the process is up. Restart the
  container when it stops answering.
- `GET /health/readiness` runs one bounded check per configured upstream and
  answers `200` when every one of them answered. Each check sends the
  configured credentials: the CDR check lists the ADL 1.4 templates
  (`GET /definition/template/adl1.4`, filtered so the answer is empty), and a
  `401` or `403` from either upstream counts as down, because every real call
  would be refused the same way. With a `[cdm]` section, a `cdm` check opens
  one connection to the CDM database over the configured TLS and asks
  `SELECT 1`; a refused connection or a failed query counts as down. Take the
  instance out of the load balancer when it does not answer `200`.

Readiness answers `200` only while the process serves and no indicator is
down, and `503` otherwise, also while it boots and while it drains after
`SIGTERM`. The body names the aggregate, the phase and every indicator with
its state, sorted by name, and never why an indicator is down, since anyone
who reaches the port reads it:

```json
{
  "state": "down",
  "phase": "serving",
  "indicators": [
    { "name": "cdr", "state": "up" },
    { "name": "terminology", "state": "down" }
  ]
}
```

`GET /health` answers the same status with the aggregate alone. The operator
API answers the same document with each indicator's `detail` at
`GET /operator/readiness`, behind its scope ([The operator
API](operator-api.md)): the detail names the upstream status or the reason the
call never reached it, and never a body, a credential, or clinical content. A probe that reaches the
upstream counts it up, `401` and `404` included; a `5xx` and a failure to
connect count it down. Each check is bounded, so a wedged upstream cannot hang
the probe. In Kubernetes, point `livenessProbe` at `/health/liveness` and
`readinessProbe` at `/health/readiness`.

The server opens its port once the state store is migrated. A release that builds indexes
over a large store can take minutes for it, and a `livenessProbe` that finds no port kills
the pod, which rolls the migration back and begins again. Give the pod a `startupProbe`:
Kubernetes asks no other probe until it succeeds. This one allows an hour:

```yaml
startupProbe:
  httpGet: { path: /health/liveness, port: 8080 }
  periodSeconds: 10
  failureThreshold: 360
```

The server fetches the templates its mappings name from the CDR before it
serves. When the CDR does not answer that fetch yet (a refused connection, a
timeout, or a `5xx` other than `501`), the process stays up: it binds the
listen address at once, answers liveness with `200` and readiness with `503`,
and tries the start again after 1 second, doubling the wait up to 30 seconds.
Readiness then carries a `startup` indicator whose `detail` names the attempt
and why it failed, beside the `cdr` indicator. A documented answer such as a
`404` for a template the CDR does not hold still stops the start. On
Kubernetes this keeps a pod that starts before its CDR out of a crash loop.

## The operator console image

The console is a separate binary, `ferrobridge-console`, that calls the
bridge over its public HTTP surface. Its image follows the bridge image's
rules:

| Fact | Value |
|---|---|
| Registry and repository | `ghcr.io/ferrohealth/ferrobridge-console` |
| Tag | the product version, the same as the bridge image of that release |
| Base | the bridge image's base, at the same index digest |
| Platforms | `linux/amd64` and `linux/arm64` |
| User | uid 65532, gid 65532, written numerically |
| Entrypoint | `/usr/local/bin/ferrobridge-console`, exec form |
| Working directory | `/app`, with the pages' bundle under `public/` and the root view under `resources/views/`, root-owned and read-only |
| Port | 3000/tcp |
| Health check | `HEALTHCHECK` through `ferrobridge-console healthcheck` |

The image compiles nothing and carries no Node runtime: the release lane
builds the static console binary and the pages' bundle per architecture,
attests them, and stages them before the image is built. The pages render
in the browser. The image sets `APP_ENV=production`, `SERVER_HOST=0.0.0.0`
and `SERVER_PORT=3000`; you give it `APP_KEY`, the key that seals the
session cookie (`base64:` and 32 random bytes in base64), and `APP_URL`,
the address operators open.

Unlike the bridge image, the console image declares a `HEALTHCHECK`. The base
still has no shell and no HTTP client, so the probe is the binary's own
`healthcheck` job: it asks `GET /up` on `SERVER_PORT` over loopback within
5 seconds, and exits 0 on a `200` and 1 otherwise. Docker and Compose read
the instruction; Kubernetes ignores it, so point a probe at `GET /up` on
port 3000 there.

Every key of the console's configuration is settable as
`FERROBRIDGE_CONSOLE__<SECTION>__<KEY>`, and every secret through its `_file`
sibling, the same way the bridge reads its own
([The operator console](operator-console.md) lists the keys).

## The console profile

The `console` profile of `compose.yaml` runs the console beside the bridge:

```sh
printf '%s' "$CLIENT_SECRET" > secrets/console_oidc_client_secret
printf 'APP_KEY=base64:%s\n' "$(openssl rand -base64 32)" > secrets/console.env
docker compose --profile console up
```

It publishes port 3000 on `127.0.0.1` (`FERROBRIDGE_CONSOLE_PORT` moves it,
and `FERROBRIDGE_BIND_HOST` names another interface, as for the bridge), and
reaches the bridge at `http://ferrobridge:8080/` over the compose network.
The service runs with a read-only root filesystem, every Linux capability
dropped, and `no-new-privileges:true`. The console keeps its sessions in
memory and writes no file, so it mounts no volume.

Sign-in stays off until you name your OpenID Provider. Register the console
there as a confidential client with the redirect URI
`http://127.0.0.1:3000/auth/callback` (or the address you publish), write
its client secret to `secrets/console_oidc_client_secret`, and set the
provider in your shell or `.env`:

```sh
FERROBRIDGE_CONSOLE__OIDC__ISSUER=https://idp.example.org/realms/ferrobridge
FERROBRIDGE_CONSOLE__OIDC__AUTHORIZATION_ENDPOINT=https://idp.example.org/realms/ferrobridge/protocol/openid-connect/auth
FERROBRIDGE_CONSOLE__OIDC__TOKEN_ENDPOINT=https://idp.example.org/realms/ferrobridge/protocol/openid-connect/token
FERROBRIDGE_CONSOLE__OIDC__JWKS_URI=https://idp.example.org/realms/ferrobridge/protocol/openid-connect/certs
FERROBRIDGE_CONSOLE__OIDC__CLIENT_ID=ferrobridge-console
FERROBRIDGE_CONSOLE__OIDC__CLIENT_SECRET_FILE=/run/secrets/console_oidc_client_secret
FERROBRIDGE_CONSOLE__OIDC__REDIRECT_URI=http://127.0.0.1:3000/auth/callback
FERROBRIDGE_CONSOLE__SESSION__SECURE_COOKIE=false
```

The client secret reaches the console as a compose secret mounted at
`/run/secrets/console_oidc_client_secret`, so the value never enters the
environment. `FERROBRIDGE_CONSOLE__SESSION__SECURE_COOKIE=false` is for a
console served over plain `http` on loopback, as above, and the console
refuses it for any other redirect URI; behind an `https` proxy
([Serving it over HTTPS](proxy.md)), leave
it unset so the session cookie carries `Secure`. The quickstart passes each
of these variables through only when you set it, because an absent issuer is
a console without sign-in while an empty one is a boot error.

The console calls the bridge with the operator's own access token, so the
bridge must validate it: name the issuer and the audience in the bridge's
`[auth]` section, and turn on `[operator]` for the mapping files ([The operator API](operator-api.md)).

## The OMOP CDM profiles

Two compose profiles cover the OMOP target, and neither runs on a plain
`docker compose up`.

The `cdm` profile stands up the CDM database on PostgreSQL 19.0, pinned by
digest, with its password read from `secrets/cdm_password` rather than from the
environment, and a `pg_isready` health check that gates the jobs below:


```sh
docker compose --profile cdm up -d cdm
docker compose --profile cdm run --rm cdm-init
```

`cdm-init` runs the bridge image with `cdm init`, which applies the OMOP CDM
v5.4 tables, primary keys and indices to `[cdm] schema` in one transaction,
then creates the bridge schema (`[cdm] bridge_schema`) with its side table,
watermarks and one id sequence per CDM table. Running it again is safe: on a
schema that already holds every CDM table it applies nothing, says the schema
is initialised and exits 0, and on one that holds only some of them it exits
1 naming the missing tables. The OHDSI foreign keys are applied only with
`cdm init --with-constraints`, which PostgreSQL refuses at the pinned OHDSI
tag; the configuration page's `cdm init` section has the three states and the
refused statement.

The database speaks TLS 1.3 alone, and its `pg_hba.conf` admits a TCP
connection over TLS only. Before it starts, the one-shot `cdm-tls` service
runs the same pinned PostgreSQL image with no network and makes a development
CA, which is not for anything real, and a certificate it signs for the name
`cdm`. The certificate and its key (mode `0600`, owned by the `postgres` user)
go onto the `cdm-tls` volume the database mounts, the CA's certificate onto
the `cdm-ca` volume, and the CA's key is deleted. `cdm-init`, `vocab-load` and
the bridge mount `cdm-ca` at `/etc/cdm-ca`, and the URL in `secrets/cdm_url`
says `sslmode=verify-full&sslrootcert=/etc/cdm-ca/ca.pem`, so each checks the
chain and that the certificate names `cdm` ([PostgreSQL 19 documentation,
section 32.19.1](https://www.postgresql.org/docs/19/libpq-ssl.html)). Each also
mounts a 1 MB tmpfs at `/tmp` for the socket of the TLS relay its connection
pool goes through, so the root filesystem stays read-only. To check from inside
the database:

```sh
docker compose exec cdm psql -U ferrobridge -d omop \
  -c 'SELECT ssl, version, cipher FROM pg_stat_ssl JOIN pg_stat_activity USING (pid) WHERE backend_type = ''client backend'''
```

For your own database, mount its CA and name that path in `sslrootcert`.

The `vocab` profile loads an OHDSI Athena vocabulary export. The export is a
licensed download you obtain yourself; it is bind-mounted read only and no
vocabulary byte enters the image, the build context, or a release asset:

```sh
FERROBRIDGE_VOCAB_DIR=/srv/athena/2026-09 \
  docker compose --profile vocab run --rm vocab-load
```

`vocab load DIR --schema NAME` replaces each vocabulary table from the download; the
[deployment shape](deployment-shape.md#loading-the-vocabulary) page has the
files it reads and the licences you accept.

The `etl` profile runs the load itself, from your CDR into that database. [A
first load, step by step](../integrate/omop-etl.md#a-first-load-step-by-step)
shows every command.

## Sources

- distroless: <https://github.com/GoogleContainerTools/distroless>
- The Dockerfile reference: <https://docs.docker.com/reference/dockerfile/>
- The Compose file reference: <https://docs.docker.com/reference/compose-file/>
- Docker packet filtering and firewalls:
  <https://docs.docker.com/engine/network/packet-filtering-firewalls/>
