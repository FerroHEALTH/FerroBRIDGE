<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Running the Nedap Ons template

This guide is for an operator who has access to the Ons API Dashboard and a
Nedap Ons customer environment. It takes the shipped template
`inbound-templates/nedap-ons.json` ([Nedap Ons](inbound-sources.md#nedap-ons))
to a running source that receives the environment's `client` webhooks,
feeds each client to the identity source and ensures its EHR. Every Nedap
fact below comes from the Ons API documentation at <https://ons-api.nl/english/>;
check it there before you rely on it, since Nedap changes the API without
versions.

```mermaid
sequenceDiagram
    participant O as Ons webhook service
    participant B as FerroBRIDGE
    participant A as Ons API
    participant P as Identity source
    participant C as CDR
    O->>B: POST /inbound/nedap-ons (X-Signature-SHA512)
    B-->>O: 200 once the event is stored
    B->>A: GET /v0/administration/clients/{id} and /bsn (the tenant's certificate, X-Customer-Code)
    B->>P: ITI-104 feed of the rendered Patient
    B->>P: ITI-83 pseudonym
    B->>C: ensure the one EHR
```

## What you need

- A connector in the Ons API Dashboard with a version that subscribes to
  webhooks, and a customer environment whose organisation approved that
  version. `TE1002` is Nedap's development environment.
- Ons API access to the client and BSN data: Ons answers only the fields its
  configuration grants the connector, within the template's
  `X-Field-Whitelist`.
- A bridge reachable over HTTPS from the Ons webhook service, with
  [`[state]`](../operate/configuration.md), [`[inbound]`](../operate/configuration.md#inbound),
  [`[secrets]`](../operate/configuration.md#secrets), `[terminology]`, the
  identity source and the CDR configured, and an operator token for the
  [operator API](../operate/operator-api.md#inbound-sources).

Ons runs three stages, each with its own API host:

| Stage | Use | API host |
|---|---|---|
| Development | Fictional data | `https://api-development.ons.io` |
| Staging | A customer's test environment | `https://api-staging.ons.io` |
| Production | A customer's production environment | `https://api.ons.io` |

A certificate works only on the host of its own stage. Run one source per
stage, each named for it, since the webhook URL carries the source's name.

## 1. Request the certificates

The template's calls send the tenant's customer code in `X-Customer-Code`,
so a tenant can present any of Ons' three certificate scopes:

| Scope | Covers | What the tenants' `credentials` name |
|---|---|---|
| Environment | One customer environment | One secret per tenant |
| Connector | Every environment of the connector with approved consent in one stage | One secret every tenant of the stage names |
| Global | Every connector of the supplier in one stage | One secret, and add `"X-Connector-Technical-Name": "<technical name>"` to the headers of both calls |

Ons accepts only an environment certificate for the redelivery call, so a
source needs at least one environment certificate whatever its tenants
present. The steps below request an environment certificate; for a connector
or global certificate, the common name is
`{connector_technical_name}-{STAGE}-{identifier}` or
`{supplier_code}-{STAGE}-{identifier}`, and you upload the CSR on the
connector's or the global certificate card.

1. Generate a key and a CSR with an RSA key of at least 4096 bits. The common
   name is `{connector_technical_name}-{customer_code}-{identifier}`:

   ```sh
   openssl req -out example_connector-TE1002-bridge.csr -new -newkey rsa:4096 \
     -nodes -keyout example_connector-TE1002-bridge.key \
     -subj "/CN=example_connector-TE1002-bridge"
   ```

2. In the Dashboard, open the connector, then Customers, then the
   environment, and upload the CSR in its Certificates section. Signing may
   wait for the organisation's consent. Download the signed PEM file from the
   same place.
3. Write the secret file, `nedap-ons-te1002-certificate` in this guide: the
   signed certificate first, then the stage's CA chain from Nedap's
   Certificate requirements page, then the private key. The bridge presents
   the certificates in that order.
4. Test the certificate on the stage's host before you go on. A `200` means it
   works; a `403` means the certificate does not fit that host.

   ```sh
   curl --cert nedap-ons-te1002-certificate https://api-development.ons.io/ping
   ```

The key never leaves your side, Nedap included. If it leaks, revoke the
certificate in the Dashboard and request a new one.

## 2. Generate the connector secret

Generate the webhook secret on the connector's page in the Dashboard. Ons
signs every notification with it: the HMAC-SHA512 of the body, in lowercase
hex, in `X-Signature-SHA512`.

## 3. Put the secrets in the secrets directory

Write one file per secret in the `[secrets]` directory
([Named secrets](../operate/secrets.md)); each file's name is the name the
source document uses:

| File | Holds |
|---|---|
| `nedap-ons-connector-secret` | The connector secret, one line |
| `nedap-ons-te1002-certificate` | The PEM certificate, chain and key of step 1: one file per tenant for environment certificates, or one file the tenants share for a connector or global certificate, named as you like |
| `nedap-ons-environment-certificate` | One of the stage's environment certificates, for the redelivery call |

Every replica reads the directory again at its poll interval. A source
write that names a secret the directory does not hold answers `422`.

## 4. Load the gender value maps

The template's map translates the client's gender (`M`, `F`, `X`, `U`)
through the terminology server's `ConceptMap/$translate`. Load the FHIR
package `terminology/nedap-ons-values/` of the release you run into the
terminology server. The source tree keeps its manifest as
`fhir-package.json`, so pack it first, which writes `package/package.json`
beside the CodeSystem and the ConceptMap, and the package tarball:

```sh
scripts/terminology/pack-values.sh nedap-ons-values /srv/ferrobridge-nedap-ons-values
# /srv/ferrobridge-nedap-ons-values/package/ and
# /srv/ferrobridge-nedap-ons-values/eu.ferrobridge.nedap-ons.values-0.1.0.tgz
```

For FerroTERM, add `/srv/ferrobridge-nedap-ons-values/package` to
`terminology.code_systems` in FerroTERM's own configuration, as for the
[HL7 v2 value maps](../operate/hl7v2-face.md#loading-the-value-maps).

## 5. Save the map and its logical models

Save the two logical models first, then the map, under the `structuremap`
root of the mapping revision, through the operator console or the operator
API:

```sh
for file in client.json bsn.json client-patient.map; do
  curl --fail -X PUT -H "Authorization: Bearer $TOKEN" \
    -H 'If-None-Match: *' -H 'Ferrobridge-Reason: Nedap Ons template' \
    --data-binary "@inbound-templates/nedap-ons/$file" \
    "https://bridge.example/operator/mappings/structuremap/$file"
done
```

Every replica runs the new revision. A source whose map the running revision
does not hold is refused.

## 6. Create the source

Copy the template and fill in what it leaves to you:

- `name`: the source's name, which is the last segment of the webhook URL.
- `enabled`: `true`.
- `document.tenants`: one entry per customer environment, with its
  `customerCode` as `tenant`, the `identifier_system` the identity source
  holds that environment's client ids under, the stage's API host as `base`,
  and its certificate secret as `credentials`.
- `document.recovery`: the template names the production host; for another
  stage, change the host of the `redeliver` URL and of both `reconcile` polls
  to that stage's host.

For Nedap's development environment the changed parts read:

```json
{
  "name": "nedap-ons-development",
  "enabled": true,
  "document": {
    "tenants": [{
      "tenant": "TE1002",
      "identifier_system": "urn:oid:2.16.840.1.113883.2.4.3.11.999.1",
      "base": "https://api-development.ons.io",
      "credentials": {"secret": "nedap-ons-te1002-certificate"}
    }],
    "recovery": {
      "redeliver": {
        "method": "PUT",
        "url": "https://api-development.ons.io/webhooks/redeliver",
        "credentials": {"secret": "nedap-ons-environment-certificate"}
      },
      "reconcile": {
        "every": 900, "overlap": 60, "first": 86400,
        "polls": [
          {"url": "https://api-development.ons.io/v0/xstream/clients/updates", "cursor": "since", "items": "/clients", "entity": "/id", "change": "upsert"},
          {"url": "https://api-development.ons.io/v0/xstream/clients/deletes", "cursor": "since", "items": "/clients", "entity": "/id", "change": "remove"}
        ]
      }
    }
  }
}
```

The identifier system above is a placeholder: use the one your identity
source assigns to the environment. Then create the source with
`POST /operator/sources` and a reason in the `Ferrobridge-Reason` header; a
`201` carries its `Location` and `ETag`.

## 7. Configure the webhook URL and the subscriptions

1. In the Dashboard, set the stage's webhook URL to
   `https://<bridge host>/inbound/<source name>`. Ons sends two NOP events
   when you save it, one with a good HMAC and one with a bad one. The bridge
   answers `200` to the first and `401` to the second, which is what Ons
   checks.
2. In the connector version, subscribe to `client` with `CREATE`, `UPDATE`
   and `DELETE`. The template ignores every other model, so a wider
   subscription only costs requests.

Ons may take up to 5 minutes after a save before events start, and it sends
events only for environments with approved consent and an active
certificate.

## 8. The checks to watch

Run these on the stage's environment, with a test client you create for the
purpose.

| Check | Where you see it | What it should show |
|---|---|---|
| The certificate works | `curl … /ping` of step 1 | `200` |
| The NOP pair passes | The Dashboard accepts the URL; the request log | `POST /inbound/{source}` with `200` and with `401` |
| The secret matches | The log | No line `an inbound request failed verification` for a real event |
| A new client arrives | The request log; `GET /operator/sources/{id}/parked` | `200` within Ons' 3 seconds; no parked item |
| The client is fed | The identity source; the [access record](../operate/access-record.md) | One `Patient` with the BSN and the local identifier, and one EHR in the CDR |
| An update changes nothing twice | Change the test client's name | The same patient updated, no second EHR |
| A delete changes nothing | Delete the test client | Ons answers `404` for the client, nothing is fed and the EHR stays; the failures queue asks you to look, as `patient-removed-at-source` |

An event whose `customerCode` the source has no tenant for is answered `200`
and not stored, so a missing tenant shows as no work at all. A source that is
disabled answers `404`, which Ons counts as a failed delivery.

A parked item names a fixed reason. The ones this source raises:

| Reason | What it means |
|---|---|
| `source-answered-403`, `source-answered-495` | The certificate does not fit the host, has expired, or lacks consent for the environment |
| `source-answered-401` | The connector lacks the rights to the client or BSN data |
| `credentials-invalid` | The tenant's secret file holds no usable PEM certificate and key |
| `map-unknown` | The running revision dropped the map; save it again (step 5) |
| `terminology-unavailable`, `map-failed` | The terminology server did not answer, or holds no gender map (step 4) |

Settle a parked item with `POST /operator/sources/{id}/settle` once its cause
is fixed ([Retry, park and replay](inbound.md#retry-park-and-replay)).

## 9. Recover after an outage

Ons does not retry a notification on its own. It keeps the failed ones for
24 hours, up to 1,000,000 events, and redelivers them on request:

- `POST /operator/sources/{id}/redeliver` asks Ons to send the stage's failed
  notifications again; `204` once Ons accepted the call. The bridge also
  asks by itself when a replica first leads the source and after a run of
  `503` answers ([Recover what an outage lost](inbound.md#recover-what-an-outage-lost)).
- `POST /operator/sources/{id}/reconcile` runs both xstream polls of every
  enabled tenant now; `202` with the number of clients marked due. The polls
  also run every 15 minutes, and each reads from the last cursor, so they
  cover an outage longer than Ons' 24 hours.
- `POST /operator/sources/{id}/replay` runs one client, or every client
  whose events arrived in a time range, again.

## What a first run on a tenant answers

The template rests on Nedap's published documents. A run on a tenant answers
what they leave open; record what you find on the tracker issue that
follows the template.

- Whether a change of a client's BSN or name raises a `client` `UPDATE`. If
  not, the reconciliation polls still catch it within 15 minutes.
- Whether Ons computes the HMAC over the exact bytes it sends. A good event
  answered `401` says it does not.
- Whether a redelivered event keeps its `timestamp`. The de-duplication key
  includes it, so a changed stamp makes a redelivery a second event of the
  same work item, which costs one more fetch and changes nothing.
- The exact body of a NOP event. The bridge answers any NOP by its signature
  alone.
- Whether the webhook service sends from fixed address ranges you can admit
  at your firewall.
