#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# The family demo: the released images of FerroEHR, FerroPIX, FerroTERM and
# FerroSMART with a FerroBRIDGE image, one made-up patient, and per lane one
# input and one query that finds the result. CI and a person run this same
# script. No specification governs it: our own design.
#
#   e2e/family/run.sh             start, run every lane, stop
#   e2e/family/run.sh up          start the products and leave them running
#   e2e/family/run.sh lane NAME   run one lane of lanes.tsv against them
#   e2e/family/run.sh report      print what every lane found, as a table
#   e2e/family/run.sh logs        print the state and the logs of the products
#   e2e/family/run.sh down        stop them and remove their data
#
# FAMILY_BRIDGE_IMAGE names the FerroBRIDGE image, the release of this
# checkout by default. Every other product is pinned in compose.yaml.
#
# A lane is FOUND when its result is there and MISSING when it is not. A
# missing result fails the run, unless lanes.tsv names the issue the lane
# waits on. A waiting lane that finds its result fails too, so the change that
# makes it work takes the issue out of lanes.tsv and turns the gate on.
#
# FerroEHR runs with its sign-in on, and the bridge gets the rights that
# rights.tsv lists for the lanes that work, and no other.
#
# The demo gives the bridge only files its image ships, and codes only from
# FerroTERM: no mapping, template or code map of a test directory. The OMOP
# vocabulary is a licensed download, so its lane loads a made-up one. Needs bash,
# curl, jq, openssl, tar, xxd and docker compose. Messages, patient, names
# and numbers are invented.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$here"

readonly WORK="$here/.work"
readonly SMART=http://localhost:8280
readonly PIX=http://localhost:8070/fhir
readonly CDR=http://localhost:8081/ferroehr/rest/openehr/v1
readonly TERM_BASE=http://localhost:8083
readonly BRIDGE=http://localhost:8090
readonly PATIENT_SYSTEM=urn:oid:2.999.1.1
readonly PATIENT_ID=DEMO-0001
readonly SECOND_ID=DEMO-0002
readonly THIRD_ID=DEMO-0003
readonly STAFF=https://login.hospital.example
readonly PSEUDONYMS=urn:oid:2.999.30
readonly CONDITION_PROFILE=http://hl7.eu/fhir/base/StructureDefinition/condition-eu-core
# How long a result may take to arrive, in seconds.
readonly WAIT=60

# The laboratory results in FerroEHR, as any application asks for them: the time
# of the specimen, the code and its system, the value and the unit, the two ends
# of the normal range and the normal status.
readonly RESULTS_QUERY="SELECT o/data[at0001]/events[at0002]/time/value AS time,
  a/items[at0024]/value/defining_code/code_string AS code,
  a/items[at0024]/value/defining_code/terminology_id/value AS system,
  a/items[at0001]/value/magnitude AS value,
  a/items[at0001]/value/units AS unit,
  a/items[at0001]/value/normal_range/lower/magnitude AS low,
  a/items[at0001]/value/normal_range/upper/magnitude AS high,
  a/items[at0001]/value/normal_status/code_string AS normal_status
FROM EHR e CONTAINS COMPOSITION c
  CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]
  CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1]"

version="$(sed -nE 's/^version = "([0-9.]+)"$/\1/p' "$root/Cargo.toml" | head -n1)"
export FAMILY_BRIDGE_IMAGE="${FAMILY_BRIDGE_IMAGE:-ghcr.io/ferrohealth/ferrobridge:$version}"

say() { echo "family: $*"; }

fail() {
  echo "family: FAIL $*" >&2
  if [[ -s "$WORK/answer" ]]; then
    echo "family: the last answer was: $(head -c 3000 "$WORK/answer")" >&2
  fi
  exit 1
}

# call METHOD URL [CURL_ARGS...]: prints the status, keeps the answer in
# $WORK/answer. A call that gets no answer prints 000.
call() {
  local method="$1" url="$2" status
  shift 2
  : >"$WORK/answer"
  status="$(curl -sS -m 60 -X "$method" "$url" -o "$WORK/answer" -w '%{http_code}' "$@" 2>/dev/null)" || true
  printf '%s' "${status:-000}"
}

# eventually COMMAND [ARGS...]: runs it each second until it succeeds or WAIT
# is over.
eventually() {
  local i
  for ((i = 0; i < WAIT; i++)); do
    "$@" && return 0
    sleep 1
  done
  return 1
}

answers() { [[ "$(call GET "$1")" == 200 ]]; }

wait_for() {
  local product="$1" url="$2" i
  say "waiting for $product"
  for ((i = 0; i < 90; i++)); do
    answers "$url" && return 0
    sleep 2
  done
  fail "$product does not answer $url"
}

base64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }

# ---- up ---------------------------------------------------------------------

# rights FIELD: the rights of the lanes that work, each once: field 2 of
# rights.tsv holds the SMART on openEHR permissions, field 3 the operations
# FerroEHR grants.
rights() {
  local field="$1"
  awk -F'\t' -v field="$field" '
    /^#/ { next }
    FNR == NR { if ($2 == "-") works[$1] = 1; next }
    $1 in works { count = split($field, right, " "); for (i = 1; i <= count; i++) if (right[i] != "-") print right[i] }
  ' lanes.tsv rights.tsv | sort -u
}

# cdr_scope: those permissions as SMART on openEHR scopes, such as
# system/composition-*.cr.
cdr_scope() {
  rights 2 | awk -F: '{ held[$1] = held[$1] $2 }
    END { for (family in held) { out = ""
      for (i = 1; i <= 5; i++) { p = substr("cruds", i, 1); if (index(held[family], p)) out = out p }
      print "system/" family "-*." out } }' | sort | paste -sd " " -
}

# rsa_jwk KEY KID ALG: the public JWK of an RSA key.
rsa_jwk() {
  local modulus
  modulus="$(openssl rsa -in "$1" -noout -modulus 2>/dev/null)"
  jq -n --arg kid "$2" --arg alg "$3" --arg n "$(printf '%s' "${modulus#Modulus=}" | xxd -r -p | base64url)" \
    '{kty: "RSA", kid: $kid, alg: $alg, use: "sig", n: $n, e: "AQAB"}'
}

# basic_user NAME FILE: draws a password, keeps it for this script and writes
# its Argon2id hash (RFC 9106) to FILE. The PostgreSQL image's OpenSSL derives
# it, since a machine's own may be too old.
basic_user() {
  local name="$1" file="$2" password salt hash
  password="$(openssl rand -hex 16)"
  salt="$(openssl rand -hex 8)"
  printf '%s' "$password" >"$WORK/demo/$name"
  hash="$(docker compose exec -T net openssl kdf -keylen 32 -kdfopt "pass:$password" \
    -kdfopt "salt:$salt" -kdfopt iter:2 -kdfopt memcost:19456 -kdfopt lanes:1 -binary ARGON2ID |
    openssl base64 -A | tr -d '=')"
  # shellcheck disable=SC2016 # the dollar signs are the PHC string's own
  printf '$argon2id$v=19$m=19456,t=2,p=1$%s$%s' \
    "$(printf '%s' "$salt" | openssl base64 -A | tr -d '=')" "$hash" >"$file"
}

# client_document ID SCOPE JWK RESOURCE...: one client of FerroSMART.
client_document() {
  local id="$1" scope="$2" jwk="$3"
  shift 3
  jq -n --arg id "$id" --arg scope "$scope" --argjson jwk "$jwk" '{
    client_id: $id, client_name: $id, token_endpoint_auth_method: "private_key_jwt",
    jwks: {keys: [$jwk]}, scope: $scope, resources: $ARGS.positional,
    grant_types: ["client_credentials"]}' --args "$@"
}

make_keys() {
  local point
  mkdir -p "$WORK/smart" "$WORK/pix" "$WORK/ehr" "$WORK/bridge" "$WORK/demo"
  openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out "$WORK/smart/signing.pem" 2>/dev/null
  openssl rand -base64 32 >"$WORK/pix/data-key"
  # The production profile reads its database URL from a file alone.
  printf "%s" "postgres://ferropix@127.0.0.1:5403/ferropix?sslmode=disable" >"$WORK/pix/db-url"
  openssl rand -base64 32 | tr -d '\n' >"$WORK/bridge/lookup-key"
  openssl rand -base64 32 | tr -d '\n' >"$WORK/bridge/seal-key"
  openssl rand -base64 32 | tr -d '\n' >"$WORK/bridge/numbers-key"

  # The bridge's own key at FerroSMART, P-384: the last 96 octets of its
  # public key are the point's x and y.
  openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 -out "$WORK/bridge/client.pem" 2>/dev/null
  openssl pkey -in "$WORK/bridge/client.pem" -pubout -outform DER | tail -c 96 >"$WORK/point"
  point="$(jq -n --arg x "$(head -c 48 "$WORK/point" | base64url)" \
    --arg y "$(tail -c 48 "$WORK/point" | base64url)" \
    '{kty: "EC", crv: "P-384", kid: "ferrobridge", use: "sig", x: $x, y: $y}')"
  client_document ferrobridge "system/Patient.cruds $(cdr_scope)" "$point" "$PIX" "$CDR" >"$WORK/smart/ferrobridge.json"

  # The key of this script, the client that asks the questions.
  openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$WORK/demo/client.pem" 2>/dev/null
  client_document family-demo \
    "system/*.rs system/Patient.rs system/Condition.crs system/Observation.rs system/composition-*.r system/aql-*.s system/template-*.cr" \
    "$(rsa_jwk "$WORK/demo/client.pem" family-demo RS384)" "$PIX" "$BRIDGE/fhir" "$CDR" >"$WORK/smart/family-demo.json"

  # The key of the hospital's login, which signs the data steward's token.
  openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$WORK/demo/staff.pem" 2>/dev/null
  jq -n --argjson jwk "$(rsa_jwk "$WORK/demo/staff.pem" staff RS256)" '{keys: [$jwk]}' >"$WORK/pix/staff.jwks.json"
  cp "$WORK/pix/staff.jwks.json" "$WORK/ehr/staff.jwks.json"

  basic_user operator "$WORK/bridge/operator.phc"
  basic_user admin "$WORK/ehr/admin.phc"
  # The containers run as users of their own, which have to read the files.
  chmod -R a+rX "$WORK"
}

# The FHIR packages a patient summary is validated over, as the product's own
# compose.yaml pins and fetches them; the bridge gets their paths.
fetch_packages() {
  local -a product=(docker compose -p ferrobridge-family-packages -f "$root/compose.yaml" --profile summary)
  mkdir -p "$WORK/packages"
  "${product[@]}" run --rm --no-deps --user "$(id -u):$(id -g)" -v "$WORK/packages:/packages" fhir-packages ||
    fail "the FHIR packages were not fetched"
  "${product[@]}" down -v >/dev/null 2>&1 || true
  printf 'FERROBRIDGE__FACADE__PACKAGES=%s\n' "$(
    find "$WORK/packages" -name '*.tgz' -exec basename {} \; | sort |
      jq -Rnc '[inputs | "/var/lib/ferrobridge/packages/" + .]'
  )" >>"$WORK/bridge.env"
}

# FerroEHR's first administrator: the operator admits the hospital's staff
# system, which provisions the administrator over SCIM (RFC 7644).
provision_admin() {
  local claims bearer
  docker compose exec -T ferroehr /usr/local/bin/ferroehr party-binding grant \
    --issuer "$STAFF" --client-id staff-system --operation scim_provision \
    --element binding_issuer=urn:example:hospital-login --element token_scope=ferroehr/scim >/dev/null ||
    fail "FerroEHR did not take the grant of the staff system"
  claims="$(staff_claims ferroehr-staff | jq '. + {sub: "staff-system", client_id: "staff-system", scope: "ferroehr/scim"}')"
  bearer="$(jwt "$WORK/demo/staff.pem" staff 256 "$claims")"
  jq -n '{schemas: ["urn:ietf:params:scim:schemas:core:2.0:User",
      "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:User"],
    userName: "admin", name: {formatted: "Demo Administrator"},
    "urn:ietf:params:scim:schemas:extension:ferrohealth:2.0:User": {loginIdentifier: "admin"}}' >"$WORK/admin.json"
  eventually provisioned "$bearer" || fail "FerroEHR did not provision its administrator"
}

provisioned() {
  [[ "$(call POST http://localhost:8081/scim/v2/Users -H "Authorization: Bearer $1" \
    -H 'Content-Type: application/scim+json' --data-binary "@$WORK/admin.json")" == 201 ]]
}

# grant CLIENT OPERATION...: writes the client of FerroSMART into FerroEHR as an
# AGENT that performs a ROLE with these operations, as its administrator.
grant() {
  local client="$1" party agent
  shift
  for party in agent role; do
    jq -n --arg party "$party" --arg issuer "$SMART" --arg client "$client" --arg agent "${agent:-}" \
      -f ferroehr-client.jq --args "$@" >"$WORK/party.json"
    [[ "$(call POST "$CDR/demographic/$party" -u "admin:$(cat "$WORK/demo/admin")" \
      -H 'Content-Type: application/json' -H 'Prefer: return=representation' \
      --data-binary "@$WORK/party.json")" == 201 ]] || fail "FerroEHR did not take the $party of $client"
    agent="${agent:-$(jq -r '.uid.value | split("::")[0]' "$WORK/answer")}"
  done
}

# setup_check: runs `ferrobridge check` beside the server, which asks each product
# for what the bridge needs of it, and keeps the report in $WORK/answer.
setup_check() {
  docker compose exec -T ferrobridge /usr/local/bin/ferrobridge check >"$WORK/answer" 2>"$WORK/check.log" || {
    sed "s/^/family:   /" "$WORK/answer"
    return 1
  }
  sed "s/^/family:   /" "$WORK/answer"
}

up() {
  local status tool
  local -a operations
  for tool in curl jq openssl tar xxd docker; do
    command -v "$tool" >/dev/null || fail "$tool is not installed"
  done
  [[ ! -d "$WORK/smart" ]] || fail "the demo is up already; stop it with $0 down"
  mkdir -p "$WORK"
  : >"$WORK/answer"
  : >"$WORK/report.tsv"
  say "FerroBRIDGE is $FAMILY_BRIDGE_IMAGE"
  sed -nE 's/^ +image: (ghcr.io[^@]+)@.*/family: with \1/p' compose.yaml
  docker image inspect "$FAMILY_BRIDGE_IMAGE" >/dev/null 2>&1 || docker pull -q "$FAMILY_BRIDGE_IMAGE"
  printf 'FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__SCOPE=%s\n' "$(cdr_scope)" >"$WORK/bridge.env"
  fetch_packages
  docker compose up -d net
  make_keys
  docker compose run --rm ferrosmart client apply /run/demo/ferrobridge.json /run/demo/family-demo.json ||
    fail "FerroSMART did not take its clients"
  docker compose up -d ferrosmart ferropix ferroterm ferroehr
  wait_for FerroSMART "$SMART/health/readiness"
  wait_for FerroPIX "http://localhost:8070/health/readiness"
  wait_for FerroTERM "$TERM_BASE/health"
  wait_for FerroEHR "http://localhost:8081/health/readiness"
  say "FerroBRIDGE may do this in FerroEHR: $(cdr_scope), with $(rights 3 | paste -sd " " -)"
  read -r -a operations <<<"$(rights 3 | paste -sd " " -)"
  provision_admin
  grant ferrobridge "${operations[@]}"
  grant family-demo query_system_wide
  docker compose up -d ferrobridge
  wait_for FerroBRIDGE "$BRIDGE/health/readiness"
  setup_check && fail "ferrobridge check does not miss the sender that is not named yet"
  grep -q "MISSING  HL7 v2 senders" "$WORK/answer" || fail "ferrobridge check does not name the missing sender"
  say "adding the hospital as a sender of messages"
  status="$(call POST "$BRIDGE/operator/sources" -u "operator:$(cat "$WORK/demo/operator")" \
    -H 'Content-Type: application/json' -H 'Ferrobridge-Reason: the hospital of the demo' \
    --data-binary @source.json)"
  [[ "$status" == 201 ]] || fail "FerroBRIDGE answered $status to the new source"
  setup_check || fail "ferrobridge check misses something in a complete set-up"
  : >"$WORK/answer"
}

# ---- the questions ----------------------------------------------------------

# jwt KEY KID DIGEST CLAIMS: a JWT under an RSA key, RS256 or RS384.
jwt() {
  local key="$1" kid="$2" digest="$3" claims="$4" signed
  signed="$(jq -cjn --arg kid "$kid" --arg alg "RS$digest" --arg typ "$([[ "$kid" == staff ]] && echo at+jwt || echo JWT)" \
    '{alg: $alg, typ: $typ, kid: $kid}' | base64url).$(jq -cj . <<<"$claims" | base64url)"
  printf '%s.%s' "$signed" \
    "$(printf '%s' "$signed" | openssl dgst "-sha$digest" -sign "$key" -binary | base64url)"
}

# token RESOURCE SCOPE: a token of FerroSMART by SMART Backend Services, under
# an RS384 client assertion.
token() {
  local resource="$1" scope="$2" assertion
  assertion="$(jwt "$WORK/demo/client.pem" family-demo 384 "$(
    jq -n --arg aud "$SMART/token" --arg jti "$(openssl rand -hex 16)" \
      '{iss: "family-demo", sub: "family-demo", aud: $aud, jti: $jti, exp: (now | floor + 240)}')")"
  [[ "$(call POST "$SMART/token" -d grant_type=client_credentials --data-urlencode "scope=$scope" \
    --data-urlencode "resource=$resource" \
    -d client_assertion_type=urn:ietf:params:oauth:client-assertion-type:jwt-bearer \
    -d "client_assertion=$assertion")" == 200 ]] || return 1
  jq -er .access_token "$WORK/answer"
}

# staff_claims AUDIENCE: the claims every token of the hospital's login shares.
staff_claims() {
  jq -n --arg iss "$STAFF" --arg aud "$1" --arg jti "$(openssl rand -hex 16)" \
    '{iss: $iss, aud: $aud, jti: $jti, iat: (now | floor), exp: (now | floor + 240)}'
}

# steward METHOD PATH [CURL_ARGS...]: a call to FerroPIX as its data steward, a
# person, under a token of the hospital's login.
steward() {
  local method="$1" path="$2" bearer
  shift 2
  bearer="$(jwt "$WORK/demo/staff.pem" staff 256 "$(staff_claims "$PIX" |
    jq '. + {sub: "demo-steward", client_id: "demo-console", fhirUser: "Practitioner/demo-steward",
      scope: "openid __ferropix.steward"}')")"
  call "$method" "http://localhost:8070/operator/$path" -H "Authorization: Bearer $bearer" "$@"
}

# send MESSAGE: sends messages/MESSAGE.hl7 over MLLP and keeps the
# acknowledgment, one segment a line, in $WORK/MESSAGE.ack.
send() {
  local message="$1"
  # shellcheck disable=SC2016 # expanded by the shell in the container
  tr '\n' '\r' <"messages/$message.hl7" | docker compose exec -T net bash -c '
    exec 3<>/dev/tcp/127.0.0.1/2576
    { printf "\x0b"; cat; printf "\x1c\r"; } >&3
    IFS= read -r -d $'"'\x1c'"' -t 60 answer <&3 && printf "%s" "$answer"' |
    tr -d '\013' | tr '\r' '\n' >"$WORK/$message.ack" || return 1
  sed 's/^/family:   /' "$WORK/$message.ack"
}

cdr_token() { token "$CDR" "system/aql-*.s system/composition-*.r"; }

aql() {
  local bearer
  bearer="$(cdr_token)" || return 1
  [[ "$(call POST "$CDR/query/aql" -H "Authorization: Bearer $bearer" -H 'Content-Type: application/json' \
    --data "$(jq -n --arg q "$1" '{q: $q}')")" == 200 ]]
}

# person VALUE: the person FerroPIX cross-references the number VALUE to (ITI-83),
# which for a merged number is the person that survived.
person() {
  local value="$1" bearer
  bearer="$(token "$PIX" system/Patient.rs)" || return 1
  jq -n --arg source "$PATIENT_SYSTEM|$value" --arg target "$PATIENT_SYSTEM" '{resourceType: "Parameters",
    parameter: [{name: "sourceIdentifier", valueString: $source}, {name: "targetSystem", valueString: $target}]}' >"$WORK/pix.json"
  [[ "$(call POST "$PIX/Patient/\$ihe-pix" -H "Authorization: Bearer $bearer" \
    -H 'Content-Type: application/fhir+json' -H 'Accept: application/fhir+json' \
    --data-binary "@$WORK/pix.json")" == 200 ]] || return 1
  jq -er '[.parameter[]? | select(.name == "targetId") | .valueReference.reference]
    | select(length == 1) | .[0]' "$WORK/answer"
}

is_indexed() { person "$1" >/dev/null; }

one_person() {
  local first second
  first="$(person "$PATIENT_ID")" && second="$(person "$SECOND_ID")" && [[ "$first" == "$second" ]]
}

# tell_persons: prints what FerroPIX answers each number with.
tell_persons() {
  local value
  for value in "$PATIENT_ID" "$SECOND_ID"; do
    person "$value" >/dev/null || true
    say "  $value: $(jq -c . "$WORK/answer")"
  done
}

two_persons() {
  local first second
  first="$(person "$PATIENT_ID")" && second="$(person "$SECOND_ID")" && [[ "$first" != "$second" ]]
}

subjects() {
  aql "SELECT s/subject/external_ref/namespace AS namespace, s/subject/external_ref/id/value AS id FROM EHR e CONTAINS EHR_STATUS s"
}

patient_has_one_record() {
  subjects &&
    P="$PSEUDONYMS" jq -e '.rows | length == 1 and .[0][0] == env.P' "$WORK/answer" >/dev/null
}

# record_holds FILTER: whether a composition of the patient's record satisfies
# the jq filter.
record_holds() {
  aql "SELECT c FROM EHR e CONTAINS COMPOSITION c" &&
    jq -e "[.rows[][0] | select($1)] | length > 0" "$WORK/answer" >/dev/null
}

record_names() { record_holds "[.. | strings | select(contains(\"$1\"))] | length > 0"; }

bridge_fhir() {
  local method="$1" path="$2" scope="$3" bearer
  shift 3
  bearer="$(token "$BRIDGE/fhir" "$scope")" || return 1
  call "$method" "$BRIDGE/fhir/$path" -H "Authorization: Bearer $bearer" \
    -H 'Accept: application/fhir+json' "$@"
}

# ---- the lanes --------------------------------------------------------------
# Each sends its input and answers whether its result is there.

lane_registration() {
  send registration
  eventually is_indexed "$PATIENT_ID" || { say "FerroPIX does not hold the patient"; return 1; }
  eventually patient_has_one_record || { say "FerroEHR does not hold one record for the patient"; return 1; }
}

lane_registration_answer() {
  [[ -s "$WORK/registration.ack" ]] || send registration
  grep -q '^MSA|AA|' "$WORK/registration.ack"
}

# tell_compositions: prints what the asking client can read, each composition as the
# archetypes in it, so a missing result says where it stopped.
tell_compositions() {
  aql "SELECT c FROM EHR e CONTAINS COMPOSITION c" || return 0
  say "  the client reads $(jq ".rows | length" "$WORK/answer") compositions"
  jq -r '.rows[][0] | [.. | .archetype_node_id? // empty | select(startswith("openEHR-"))] | join(", ")' \
    "$WORK/answer" | sed 's/^/family:     /'
}

# FerroPIX tells the pseudonym of a person to the bridge alone, so the record is
# known by being the one record there is: the one the registration opened.
lane_laboratory() {
  send laboratory
  patient_has_one_record || { say "FerroEHR does not hold one record for the patient"; return 1; }
  aql "$RESULTS_QUERY" || return 1
  say "  $(jq -c .rows "$WORK/answer")"
  jq -e '[.rows[] | del(.[2])] == [["2026-12-01T10:00:00+01:00", "2345-7", 5.4, "mmol/L", 3.9, 5.8, "N"]]' "$WORK/answer" >/dev/null && return 0
  tell_compositions
  return 1
}

# The code of that result says that it is a LOINC code, by LOINC's own address.
lane_laboratory_code() {
  aql "$RESULTS_QUERY" || return 1
  jq -e '[.rows[][2]] == ["http://loinc.org"]' "$WORK/answer" >/dev/null
}

# omop_steps STEP...: runs docker compose, or a script that calls it, over the
# product's own compose.yaml in the folder a reader would make.
omop_steps() {
  (
    cd "$WORK/omop"
    export COMPOSE_PROJECT_NAME=ferrobridge-family-omop
    export COMPOSE_FILE="compose.yaml:$here/omop.compose.yaml"
    export FAMILY_WORK="$WORK" CDR_PASSWORD="" FERROBRIDGE_VOCAB_DIR="$root/tools/ferrobridge-testkit/fixtures/vocabulary"
    FAMILY_CDR_SCOPE="$(cd "$here" && cdr_scope)"
    export FAMILY_CDR_SCOPE
    export FERROBRIDGE__CDR__ENDPOINT__URL="$CDR"
    export FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__ISSUER="$SMART"
    export FERROBRIDGE__CDR__ENDPOINT__CREDENTIALS__OAUTH__CLIENT_ID=ferrobridge
    "$@"
  )
}

# The steps of the book's page about the OMOP load, as it shows them. The first
# run finds no person with a year of birth and says so, the second writes a
# placeholder person, and the laboratory result is a row a researcher can count.
lane_omop() {
  mkdir -p "$WORK/omop"
  cp "$root/compose.yaml" "$WORK/omop/"
  omop_steps bash "$root/scripts/quickstart/omop.sh" 2>&1 | tee "$WORK/answer" || return 1
  grep -q '^NOTHING WAS WRITTEN\.$' "$WORK/answer" || { say "the first run does not say that it wrote nothing"; return 1; }
  grep -Eq '2026-12-01 .*\| +5\.4 \| mmol/L +\| +3\.9 \| +5\.8' "$WORK/answer"
}

# The admission, a transfer, the discharge and its cancel are one visit: one
# composition, open again, with a version for each message.
lane_visit() {
  local message ehr visit
  for message in admission transfer discharge discharge-cancelled; do
    send "visit-$message"
  done
  aql "SELECT e/ehr_id/value AS ehr, c FROM EHR e CONTAINS COMPOSITION c" || return 1
  read -r ehr visit < <(jq -r '[.rows[] | select([.[1] | .. | strings | select(contains("DEMO-VISIT-1"))] | length > 0)]
    | select(length == 1) | .[0] | select(.[1].context.end_time == null and (.[1] | tojson | contains("WARD-2")))
    | "\(.[0]) \(.[1].uid.value | split("::")[0])"' "$WORK/answer") || return 1
  [[ "$(call GET "$CDR/ehr/$ehr/versioned_composition/$visit/revision_history" \
    -H "Authorization: Bearer $(cdr_token)" -H 'Accept: application/json')" == 200 ]] &&
    jq -e '.items | length >= 4' "$WORK/answer" >/dev/null
}

# A document stands in the record as the bytes the sender wrote, in base64.
lane_documents() {
  send document
  record_names "$(printf DEMO-LETTER-TEXT | base64)"
}

lane_vaccinations() {
  send vaccination
  record_names DEMO-LOT-1
}

lane_fhir_in() {
  local status
  jq -n --arg profile "$CONDITION_PROFILE" --arg system "$PATIENT_SYSTEM" --arg id "$PATIENT_ID" '{
    resourceType: "Condition", meta: {profile: [$profile]},
    clinicalStatus: {coding: [{system: "http://terminology.hl7.org/CodeSystem/condition-clinical", code: "active"}]},
    code: {coding: [{system: "http://hl7.org/fhir/sid/icd-10", code: "J45.9", display: "Asthma, unspecified"}], text: "Asthma"},
    subject: {identifier: {system: $system, value: $id}}, onsetDateTime: "2026-12-01"}' >"$WORK/condition.json"
  status="$(bridge_fhir POST Condition system/Condition.crs -H 'Content-Type: application/fhir+json' \
    --data-binary "@$WORK/condition.json")" || return 1
  say "FerroBRIDGE answered $status"
  [[ "$status" == 201 ]] && record_names J45.9
}

lane_fhir_out() {
  [[ "$(bridge_fhir GET "Condition?code=http://hl7.org/fhir/sid/icd-10%7CJ45.9" system/Condition.crs)" == 200 ]] &&
    jq -e '[.entry[]?.resource | select(.resourceType == "Condition")
      | select(any(.code.coding[]?; .system == "http://hl7.org/fhir/sid/icd-10" and .code == "J45.9"))
      | select(.onsetDateTime == "2026-12-01")] | length > 0' "$WORK/answer" >/dev/null
}

lane_summary() {
  [[ "$(bridge_fhir GET "Patient/\$summary?identifier=$PATIENT_SYSTEM%7C$PATIENT_ID" "system/*.rs")" == 200 ]] &&
    ID="$PATIENT_ID" jq -e '.type == "document"
      and ([.. | strings | select(contains("J45.9"))] | length > 0)
      and any(.entry[].resource | select(.resourceType == "Patient");
        any(.identifier[]?; .value == env.ID) and (.name[0].family | length > 0))' "$WORK/answer" >/dev/null
}

second_has_a_record() { subjects && jq -e '.rows | length == 2' "$WORK/answer" >/dev/null; }

# results_are PSEUDONYM VALUES: whether a FHIR search finds exactly these result
# values, a sorted JSON array, for the person.
results_are() {
  local person="$1" want="$2"
  [[ "$(bridge_fhir GET "Observation?patient=$person" system/Observation.rs)" == 200 ]] || return 1
  WANT="$want" jq -e '[.entry[]?.resource | select(.resourceType == "Observation") | .valueQuantity.value // empty]
    | sort == (env.WANT | fromjson)' "$WORK/answer" >/dev/null
}

# A second person is registered and has a result, the two numbers turn out to be
# one person, and a result comes in under the old number.
lane_merge() {
  patient_has_one_record || return 1
  jq -r '.rows[0][1]' "$WORK/answer" >"$WORK/first.person"
  send registration-second
  eventually two_persons || { say "FerroPIX does not hold two persons"; return 1; }
  eventually second_has_a_record || { say "FerroEHR holds no record for the second person"; return 1; }
  jq -r --arg first "$(cat "$WORK/first.person")" '.rows[][1] | select(. != $first)' "$WORK/answer" >"$WORK/second.person"
  send laboratory
  send laboratory-before
  send merge
  eventually one_person || { say "FerroPIX did not merge the two persons"; tell_persons; return 1; }
  say "FerroPIX answers both numbers with one person"
  send laboratory-after
  # Either pseudonym stands for the one person.
  eventually results_are "$(cat "$WORK/first.person")" "[5.4, 6.1, 7.2]" &&
    results_are "$(cat "$WORK/second.person")" "[5.4, 6.1, 7.2]"
}

lane_merge_undone() {
  local merge version
  [[ -s "$WORK/second.person" ]] || { say "run the lane merge first"; return 1; }
  [[ "$(steward GET "merges?state=active")" == 200 ]] || { say "FerroPIX does not list its merges"; return 1; }
  merge="$(jq -er '.rows[0].id' "$WORK/answer")" || { say "FerroPIX holds no merge to undo"; return 1; }
  [[ "$(steward GET "merges/preview?revert=$merge")" == 200 ]] || { say "FerroPIX does not preview the undo"; return 1; }
  version="$(jq -er .survivor.version "$WORK/answer")"
  [[ "$(steward POST "merges/$merge/revert" -H 'Content-Type: application/json' \
    --data "$(jq -n --arg version "$version" '{survivor_version: $version, reason: "two persons after all"}')")" == 200 ]] ||
    { say "FerroPIX did not undo the merge"; return 1; }
  eventually two_persons || { say "FerroPIX still answers one person"; tell_persons; return 1; }
  say "FerroPIX answers each number with its own person again"
  # What came in under the second number during the merge is still in the first record.
  eventually results_are "$(cat "$WORK/second.person")" "[6.1]" &&
    results_are "$(cat "$WORK/first.person")" "[5.4, 7.2]"
}

# record_holds_results PSEUDONYM VALUES: whether the person's own record in
# FerroEHR holds exactly these result values, a sorted JSON array.
record_holds_results() {
  local person="$1" want="$2" ehr
  aql "SELECT e/ehr_id/value AS ehr, s/subject/external_ref/id/value AS id FROM EHR e CONTAINS EHR_STATUS s" || return 1
  ehr="$(P="$person" jq -er '.rows[] | select(.[1] == env.P) | .[0]' "$WORK/answer")" || { say "FerroEHR holds no record for one of them"; return 1; }
  aql "$RESULTS_QUERY WHERE e/ehr_id/value = '$ehr'" || return 1
  say "  one record holds $(jq -c '[.rows[][3]] | sort' "$WORK/answer")"
  WANT="$want" jq -e '[.rows[][3]] | sort == (env.WANT | fromjson)' "$WORK/answer" >/dev/null
}

# decide METHOD PATH [CURL_ARGS...]: a call to FerroBRIDGE's failures queue as its
# operator, the person who decides about a record.
decide() {
  local method="$1" path="$2"
  shift 2
  call "$method" "$BRIDGE/operator/failures$path" -u "operator:$(cat "$WORK/demo/operator")" "$@"
}

# What came in under the second number during the merge stands with the first
# person, until the operator moves it.
lane_merge_undone_results() {
  local id found
  [[ -s "$WORK/second.person" ]] || { say "run the lane merge first"; return 1; }
  two_persons || { say "FerroPIX still answers one person"; return 1; }
  [[ "$(decide POST /patient-records/check)" == 200 ]] || { say "FerroBRIDGE did not look at the records"; return 1; }
  [[ "$(decide GET "?lane=patient-record")" == 200 ]] || { say "FerroBRIDGE does not list them"; return 1; }
  found="$(jq -r '.failures[] | select(.reason_code == "another-persons-record") | .id' "$WORK/answer")"
  [[ -n "$found" ]] || { say "FerroBRIDGE lists nothing that stands with the wrong person"; return 1; }
  for id in $found; do
    [[ "$(decide POST "/$id/move" -H 'Content-Type: application/json' --data '{"reason": "two persons after all"}')" == 200 ]] ||
      { say "FerroBRIDGE did not move entry $id"; return 1; }
    say "moved to $(jq -r .to "$WORK/answer")"
  done
  record_holds_results "$(cat "$WORK/first.person")" "[5.4]" &&
    record_holds_results "$(cat "$WORK/second.person")" "[6.1, 7.2]"
}

# new_person: prints the pseudonym of the one person who has a record in FerroEHR
# now and is not among those in $WORK/known.persons.
new_person() {
  subjects && jq -er --slurpfile known "$WORK/known.persons" '[.rows[][1]] - $known[0]
    | select(length == 1) | .[0]' "$WORK/answer"
}
has_a_new_person() { new_person >/dev/null; }

# A panel of four results and the correction of one of them, for a person of
# their own: one report, the corrected value and the others as they were, for an
# application that asks FerroEHR and for one that asks FerroBRIDGE as FHIR. It
# runs last, since the lanes before it count the records there are.
lane_laboratory_corrected() {
  local person ehr want='[["2823-3", 4.6], ["2951-2", 140], ["34714-6", 2.4], ["6301-6", null]]'
  # The source names one INR as a test without a unit (source.json), so it is a number with the
  # unit 1. It does not name the other, whose number is a text that says so.
  local inr="2.4 (no unit given)"
  subjects && jq '[.rows[][1]]' "$WORK/answer" >"$WORK/known.persons" || return 1
  send registration-third
  eventually is_indexed "$THIRD_ID" || { say "FerroPIX does not hold the patient"; return 1; }
  eventually has_a_new_person || { say "FerroEHR holds no record for the patient"; return 1; }
  person="$(new_person)"
  send laboratory-panel
  send laboratory-corrected
  aql "SELECT e/ehr_id/value AS ehr, s/subject/external_ref/id/value AS id FROM EHR e CONTAINS EHR_STATUS s" || return 1
  ehr="$(P="$person" jq -er '.rows[] | select(.[1] == env.P) | .[0]' "$WORK/answer")" || { say "FerroEHR holds no record for the patient"; return 1; }
  aql "$RESULTS_QUERY WHERE e/ehr_id/value = '$ehr'" || return 1
  say "  the record holds $(jq -c '[.rows[] | [.[1], .[3]]] | sort' "$WORK/answer")"
  WANT="$want" jq -e '[.rows[] | [.[1], .[3]]] | sort == (env.WANT | fromjson)' "$WORK/answer" >/dev/null || return 1
  aql "SELECT a/items[at0001]/value/value AS text FROM EHR e CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1] WHERE e/ehr_id/value = '$ehr' AND a/items[at0024]/value/defining_code/code_string = '6301-6'" || return 1
  say "  the INR the source does not name reads $(jq -c .rows "$WORK/answer")"
  WANT="$inr" jq -e '.rows == [[env.WANT]]' "$WORK/answer" >/dev/null || return 1
  aql "SELECT a/items[at0001]/value/magnitude AS value, a/items[at0001]/value/units AS unit FROM EHR e CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1] WHERE e/ehr_id/value = '$ehr' AND a/items[at0024]/value/defining_code/code_string = '34714-6'" || return 1
  say "  the INR the source names reads $(jq -c .rows "$WORK/answer")"
  jq -e '.rows == [[2.4, "1"]]' "$WORK/answer" >/dev/null || return 1
  [[ "$(bridge_fhir GET "DiagnosticReport?patient=$person&_include=DiagnosticReport:result" \
    "system/DiagnosticReport.rs system/Observation.rs")" == 200 ]] || return 1
  INR="$inr" WANT="$want" jq -e '([.entry[]?.resource | select(.resourceType == "DiagnosticReport")] | length == 1) and
    ([.entry[]?.resource | select(.resourceType == "Observation") | [.code.coding[0].code, .valueQuantity.value]]
      | sort == (env.WANT | fromjson)) and
    ([.entry[]?.resource.valueString // empty] == [env.INR])' "$WORK/answer" >/dev/null
}

# ---- running them -----------------------------------------------------------

lanes() { grep -v '^#' lanes.tsv; }

# found LANE RESULT ASKS WAITS: prints the outcome and keeps it for the table.
found() {
  say "$2, $1: $3${4:+. Waits on $4.}"
  printf '%s\t%s\t%s\t%s\n' "$@" >>"$WORK/report.tsv"
}

# The table of every lane, in CI the summary of the run.
report() {
  {
    echo "### The family demo, lane by lane"
    echo
    echo "| Lane | Result | What it asks | Waits on |"
    echo "|---|---|---|---|"
    awk -F'\t' '
      FNR == NR { result[$1] = $2; next }
      /^#/ { next }
      { found = $1 in result ? result[$1] : "not run"
        print "| `" $1 "` | " (found == "FOUND" ? "found" : found == "MISSING" ? "**missing**" : found) " | " $3 " | " ($2 == "-" ? "" : $2) " |" }
    ' "$WORK/report.tsv" lanes.tsv
  } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
}

lane() {
  local name="$1" waits asks
  IFS=$'\t' read -r _ waits asks < <(lanes | awk -F'\t' -v name="$name" '$1 == name') ||
    fail "lanes.tsv has no lane $name"
  [[ -f "$WORK/demo/operator" ]] || fail "the demo is not up; start it with $0 up"
  say "$name: $asks"
  : >"$WORK/answer"
  if "lane_${name//-/_}"; then
    if [[ "$waits" != - ]]; then
      found "$name" FOUND "$asks" "$waits"
      echo "family: FAIL $name works, and lanes.tsv still says it waits on $waits. Put - in its place." >&2
      return 1
    fi
    found "$name" FOUND "$asks" ""
  elif [[ "$waits" != - ]]; then
    found "$name" MISSING "$asks" "$waits"
    if [[ -n "${GITHUB_ACTIONS:-}" ]]; then echo "::warning title=$name is missing::waits on $waits"; fi
  else
    found "$name" MISSING "$asks" ""
    fail "$name: the result is not there"
  fi
}

logs() {
  docker compose ps -a >&2
  docker compose logs --no-color --tail=1000 >&2
}

down() {
  if [[ -f "$WORK/omop/compose.yaml" ]]; then omop_steps docker compose --profile etl down -v; fi
  docker compose down -v --remove-orphans
  rm -rf "${WORK:?}/smart" "${WORK:?}/pix" "${WORK:?}/ehr" "${WORK:?}/bridge" "${WORK:?}/demo" "${WORK:?}/omop"
  rm -f "${WORK:?}"/*.ack "${WORK:?}"/*.person "${WORK:?}/report.tsv" "${WORK:?}/bridge.env"
}

all() {
  local name failed=0
  trap 'down >/dev/null 2>&1' EXIT
  bash "$here/run.sh" up || { logs; exit 1; }
  while IFS=$'\t' read -r name _; do
    bash "$here/run.sh" lane "$name" </dev/null || failed=1
  done < <(lanes)
  report
  if [[ "$failed" -ne 0 ]]; then
    logs
    exit 1
  fi
}

case "${1:-all}" in
  all) all ;;
  up) up ;;
  lane) lane "${2:?name a lane of lanes.tsv}" ;;
  report) report ;;
  logs) logs ;;
  down) down ;;
  *)
    echo "usage: e2e/family/run.sh [up | lane NAME | report | logs | down]" >&2
    exit 2
    ;;
esac
