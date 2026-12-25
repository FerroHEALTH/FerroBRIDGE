<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Your first HL7 v2 message

**Audience:** integrators who connect a hospital system or a laboratory that
speaks HL7 v2 to an openEHR CDR.

In this tutorial you register a patient, send one laboratory result over HL7 v2
and read it back twice: from the CDR, and as FHIR from the bridge. Everything
runs on your own machine, with what FerroBRIDGE ships: no mapping, template or
code list of your own.

You need Docker with Docker Compose 2.24.4 or newer, `curl`, and FerroBRIDGE
v0.0.44 or later. The patient, the laboratory and the numbers are made up.

**Use it for no real patient:** it has no TLS, and its user and its token issuer
are for a demo. To install FerroBRIDGE for real, start from `compose.yaml` with
your own servers and put a proxy in front that ends TLS
([Behind a proxy](../operate/proxy.md)).

CI runs every command of this page as it stands here before a release is tagged.
Step 1 takes the files from the repository there, since the release does not exist
yet. Once it is out, the release checks that each file downloads.

<!-- toc -->

## 1. Get the files

Make an empty directory and take the files of the latest release into it: the two
compose files and two messages.

<!-- quickstart:files -->
```sh
mkdir -p ferrobridge-quickstart && cd ferrobridge-quickstart
for file in compose.yaml compose.quickstart.yaml registration.hl7 laboratory.hl7; do
  curl -fsSLO "https://github.com/FerroHEALTH/FerroBRIDGE/releases/latest/download/$file"
done
```

## 2. Start

<!-- quickstart:start -->
```sh
export COMPOSE_FILE=compose.yaml:compose.quickstart.yaml
docker compose up --wait
```

This starts FerroBRIDGE with the servers it stands between:

| Product | What it does here |
|---|---|
| [FerroEHR](https://ferroehr.eu) | the openEHR CDR that holds the patient's record |
| [FerroPIX](https://ferropix.eu) | the patient index: it knows the patient by the hospital's number and gives the record a pseudonym |
| [FerroTERM](https://ferroterm.eu) | the terminology server that translates the codes of HL7 v2 |

The bridge makes the keys and the password of its own store at the first start,
and puts the templates of its mapping sets into FerroEHR. Only two ports open,
both on this machine alone: the bridge on `8080` and FerroEHR on `8081`.

## 3. Register the patient

An `ADT^A04` registers a patient. The service `sender` plays the hospital's
system: it sends a file over MLLP and prints the answer.

<!-- quickstart:register -->
```sh
docker compose exec -T sender send < registration.hl7
```

`MSA|AA` says that the message is taken. The patient is now in FerroPIX, and has
a record in FerroEHR that names a pseudonym and neither a name nor a number.

## 4. Send a result

An `ORU^R01` carries results. This one says that the glucose was 5.4 mmol/L in a
specimen taken on 1 December 2026 at 10:00:

<!-- quickstart:result -->
```sh
docker compose exec -T sender send < laboratory.hl7
```

## 5. Read it from the record

FerroEHR answers a query in AQL, openEHR's query language:

<!-- quickstart:aql -->
```sh
curl --fail-with-body -sS http://localhost:8081/ferroehr/rest/openehr/v1/query/aql \
  -H 'Content-Type: application/json' \
  -d '{"q": "SELECT r/items[at0024]/value/value AS test, r/items[at0001]/value/magnitude AS value, r/items[at0001]/value/units AS unit FROM EHR e CONTAINS CLUSTER r[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]"}'
```

The answer holds one row, with `Glucose`, `5.4` and `mmol/L`.

## 6. Read it as FHIR

The bridge gives the same record to a FHIR client, as a `DiagnosticReport` with
its results. `2345-7` is the LOINC code of the test:

<!-- quickstart:fhir -->
```sh
curl --fail-with-body -sS --get -u demo:demo http://localhost:8080/fhir/DiagnosticReport \
  --data-urlencode 'code=http://loinc.org|2345-7' \
  --data-urlencode '_include=DiagnosticReport:result'
```

## 7. Stop

This removes the containers and everything they stored:

<!-- quickstart:stop -->
```sh
docker compose down --volumes
```

## Where to go next

- [The HL7 v2 face](../operate/hl7v2-face.md) has the senders, the TLS listener,
  the answers and what each message brings into the record.
- [Laboratory results over HL7 v2](../evaluate/hl7v2-laboratory-mapping.md) says
  where each field of a result goes.
- [What works today](../evaluate/what-works-today.md) has every lane and what is
  still open.
