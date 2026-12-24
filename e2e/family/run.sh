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
# The demo gives the bridge only files the image ships and packages HL7
# publishes: no mapping, template or code map of a test directory. Needs bash,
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
readonly PSEUDONYMS=urn:oid:2.999.30
readonly CONDITION_PROFILE=http://hl7.eu/fhir/base/StructureDefinition/condition-eu-core
# How long a result may take to arrive, in seconds.
readonly WAIT=60

# HL7's published packages: HL7 Terminology and the v2-to-FHIR maps.
readonly PACKAGES=(
  "hl7.terminology.r4 https://packages2.fhir.org/web/hl7.terminology.r4-7.5.0.tgz 1da3004587602c3f5120061abc2309fef1f96668a477a9964354fa9af6fa6e60"
  "hl7.fhir.uv.v2mappings https://packages2.fhir.org/web/hl7.fhir.uv.v2mappings-1.0.0.tgz 49004948e7589ccc663b3df89f831b3cbf4c2dd1ef67c859633dd50cc81581a0"
)

# The FHIRconnect projects under /usr/share/ferrobridge/eehrxf/mappings of the
# image that the bridge runs, and the OPT 1.4 templates, below templates/, the
# CDR needs for them. A lane that needs a shipped set names it here.
readonly PROJECTS=()
readonly TEMPLATES=()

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

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -c1-64
}

base64url() { openssl base64 -A | tr '+/' '-_' | tr -d '='; }

# ---- up ---------------------------------------------------------------------

fetch_packages() {
  local entry name url want
  mkdir -p "$WORK/packages"
  for entry in "${PACKAGES[@]}"; do
    read -r name url want <<<"$entry"
    [[ -d "$WORK/packages/$name/package" ]] && continue
    say "fetching $name"
    curl --proto '=https' --proto-redir '=https' --retry 3 -fsSL "$url" -o "$WORK/$name.tgz" ||
      fail "$url could not be fetched"
    [[ "$(sha256 "$WORK/$name.tgz")" == "$want" ]] || fail "$url is not the pinned file"
    mkdir -p "$WORK/packages/$name"
    tar -xzf "$WORK/$name.tgz" -C "$WORK/packages/$name" package
  done
  if [[ ! -d "$WORK/packages/hl7v2-values" ]]; then
    bash "$root/scripts/terminology/pack-values.sh" hl7v2-values "$WORK/packages/hl7v2-values" >/dev/null
  fi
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
  local point modulus password salt hash
  mkdir -p "$WORK/smart" "$WORK/pix" "$WORK/bridge/mappings" "$WORK/demo"
  openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:3072 -out "$WORK/smart/signing.pem" 2>/dev/null
  openssl rand -base64 32 >"$WORK/pix/data-key"
  # The production profile reads its database URL from a file alone.
  printf "%s" "postgres://ferropix@127.0.0.1:5403/ferropix?sslmode=disable" >"$WORK/pix/db-url"
  openssl rand -base64 32 | tr -d '\n' >"$WORK/bridge/lookup-key"
  openssl rand -base64 32 | tr -d '\n' >"$WORK/bridge/seal-key"

  # The bridge's own key at FerroSMART, P-384: the last 96 octets of its
  # public key are the point's x and y.
  openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 -out "$WORK/bridge/client.pem" 2>/dev/null
  openssl pkey -in "$WORK/bridge/client.pem" -pubout -outform DER | tail -c 96 >"$WORK/point"
  point="$(jq -n --arg x "$(head -c 48 "$WORK/point" | base64url)" \
    --arg y "$(tail -c 48 "$WORK/point" | base64url)" \
    '{kty: "EC", crv: "P-384", kid: "ferrobridge", use: "sig", x: $x, y: $y}')"
  client_document ferrobridge "system/Patient.cruds" "$point" "$PIX" >"$WORK/smart/ferrobridge.json"

  # The key of this script, the client that asks the questions.
  openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "$WORK/demo/client.pem" 2>/dev/null
  modulus="$(openssl rsa -in "$WORK/demo/client.pem" -noout -modulus 2>/dev/null)"
  client_document family-demo "system/Patient.rs system/Condition.crs" \
    "$(jq -n --arg n "$(printf '%s' "${modulus#Modulus=}" | xxd -r -p | base64url)" \
      '{kty: "RSA", kid: "family-demo", use: "sig", n: $n, e: "AQAB"}')" \
    "$PIX" "$BRIDGE/fhir" >"$WORK/smart/family-demo.json"

  # The operator's password and its Argon2id hash (RFC 9106), which the
  # PostgreSQL image's OpenSSL derives, since a machine's own may be too old.
  password="$(openssl rand -hex 16)"
  salt="$(openssl rand -hex 8)"
  printf '%s' "$password" >"$WORK/demo/operator"
  hash="$(docker compose exec -T net openssl kdf -keylen 32 -kdfopt "pass:$password" \
    -kdfopt "salt:$salt" -kdfopt iter:2 -kdfopt memcost:19456 -kdfopt lanes:1 -binary ARGON2ID |
    openssl base64 -A | tr -d '=')"
  # shellcheck disable=SC2016 # the dollar signs are the PHC string's own
  printf '$argon2id$v=19$m=19456,t=2,p=1$%s$%s' \
    "$(printf '%s' "$salt" | openssl base64 -A | tr -d '=')" "$hash" >"$WORK/bridge/operator.phc"
  # The containers run as users of their own, which have to read the files.
  chmod -R a+rX "$WORK"
}

# Copies what the image ships to where the bridge and this script read it.
take_shipped_files() {
  local container project
  container="$(docker create "$FAMILY_BRIDGE_IMAGE")"
  # The image keeps its directories read-only, which tar sets last and
  # `docker cp` into a directory does not.
  mkdir -p "$WORK/shipped"
  docker cp "$container:/usr/share/ferrobridge/eehrxf" - | tar -x -C "$WORK/shipped" --strip-components 1
  docker rm "$container" >/dev/null
  chmod -R u+w "$WORK/shipped"
  for project in ${PROJECTS[@]+"${PROJECTS[@]}"}; do
    cp -R "$WORK/shipped/mappings/$project" "$WORK/bridge/mappings/"
  done
  chmod -R a+rX "$WORK/bridge/mappings"
}

upload_templates() {
  local template status
  for template in ${TEMPLATES[@]+"${TEMPLATES[@]}"}; do
    status="$(call POST "$CDR/definition/template/adl1.4" -H 'Content-Type: application/xml' \
      --data-binary "@$WORK/shipped/templates/$template")"
    [[ "$status" == 201 ]] || fail "FerroEHR answered $status to the template $template"
  done
}

up() {
  local status tool
  for tool in curl jq openssl tar xxd docker; do
    command -v "$tool" >/dev/null || fail "$tool is not installed"
  done
  [[ ! -d "$WORK/smart" ]] || fail "the demo is up already; stop it with $0 down"
  mkdir -p "$WORK"
  : >"$WORK/answer"
  say "FerroBRIDGE is $FAMILY_BRIDGE_IMAGE"
  sed -nE 's/^ +image: (ghcr.io[^@]+)@.*/family: with \1/p' compose.yaml
  docker image inspect "$FAMILY_BRIDGE_IMAGE" >/dev/null 2>&1 || docker pull -q "$FAMILY_BRIDGE_IMAGE"
  fetch_packages
  docker compose up -d net
  make_keys
  take_shipped_files
  docker compose run --rm ferrosmart client apply /run/demo/ferrobridge.json /run/demo/family-demo.json ||
    fail "FerroSMART did not take its clients"
  docker compose up -d ferrosmart ferropix ferroterm ferroehr
  wait_for FerroSMART "$SMART/health/readiness"
  wait_for FerroPIX "http://localhost:8070/health/readiness"
  wait_for FerroTERM "$TERM_BASE/health"
  wait_for FerroEHR "http://localhost:8081/health/readiness"
  upload_templates
  docker compose up -d ferrobridge
  wait_for FerroBRIDGE "$BRIDGE/health/readiness"
  say "adding the hospital as a sender of messages"
  status="$(call POST "$BRIDGE/operator/sources" -u "operator:$(cat "$WORK/demo/operator")" \
    -H 'Content-Type: application/json' --data-binary @source.json)"
  [[ "$status" == 201 ]] || fail "FerroBRIDGE answered $status to the new source"
  : >"$WORK/answer"
}

# ---- the questions ----------------------------------------------------------

# token RESOURCE SCOPE: a token of FerroSMART by SMART Backend Services, under
# an RS384 client assertion.
token() {
  local resource="$1" scope="$2" now signed
  now="$(date +%s)"
  signed="$(printf '{"alg":"RS384","typ":"JWT","kid":"family-demo"}' | base64url).$(
    jq -cjn --arg aud "$SMART/token" --arg jti "$(openssl rand -hex 16)" --argjson exp "$((now + 240))" \
      '{iss: "family-demo", sub: "family-demo", aud: $aud, jti: $jti, exp: $exp}' | base64url)"
  signed="$signed.$(printf '%s' "$signed" | openssl dgst -sha384 -sign "$WORK/demo/client.pem" -binary | base64url)"
  [[ "$(call POST "$SMART/token" -d grant_type=client_credentials --data-urlencode "scope=$scope" \
    --data-urlencode "resource=$resource" \
    -d client_assertion_type=urn:ietf:params:oauth:client-assertion-type:jwt-bearer \
    -d "client_assertion=$signed")" == 200 ]] || return 1
  jq -er .access_token "$WORK/answer"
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

aql() {
  [[ "$(call POST "$CDR/query/aql" -H 'Content-Type: application/json' \
    --data "$(jq -n --arg q "$1" '{q: $q}')")" == 200 ]]
}

patient_is_indexed() {
  local bearer
  bearer="$(token "$PIX" system/Patient.rs)" || return 1
  [[ "$(call GET "$PIX/Patient" -G --data-urlencode "identifier=$PATIENT_SYSTEM|$PATIENT_ID" \
    -H "Authorization: Bearer $bearer" -H 'Accept: application/fhir+json')" == 200 ]] || return 1
  jq -e '[.entry[]? | .resource | select(.resourceType == "Patient" and .name[0].family == "Voorbeeld")]
    | length == 1' "$WORK/answer" >/dev/null
}

patient_has_one_record() {
  aql "SELECT s/subject/external_ref/namespace AS namespace, s/subject/external_ref/id/value AS id FROM EHR e CONTAINS EHR_STATUS s" &&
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
  eventually patient_is_indexed || { say "FerroPIX does not hold the patient"; return 1; }
  eventually patient_has_one_record || { say "FerroEHR does not hold one record for the patient"; return 1; }
}

lane_registration_answer() {
  [[ -s "$WORK/registration.ack" ]] || send registration
  grep -q '^MSA|AA|' "$WORK/registration.ack"
}

lane_laboratory() {
  send laboratory
  record_holds '[.. | objects | select(.magnitude? == 5.4 and .units? == "mmol/L")] | length > 0'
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
  [[ "$(call GET "$CDR/ehr/$ehr/versioned_composition/$visit/revision_history" -H 'Accept: application/json')" == 200 ]] &&
    jq -e '.items | length >= 4' "$WORK/answer" >/dev/null
}

lane_documents() {
  send document
  record_names DEMO-LETTER-TEXT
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
  [[ "$(bridge_fhir GET "Condition?code=J45.9" system/Condition.crs)" == 200 ]] &&
    jq -e '[.entry[]?.resource | select(.resourceType == "Condition")] | length > 0' "$WORK/answer" >/dev/null
}

lane_summary() {
  local id
  patient_has_one_record || return 1
  id="$(jq -r '.rows[0][1]' "$WORK/answer")"
  [[ "$(bridge_fhir GET "Patient/$id/\$summary" system/Patient.rs)" == 200 ]] &&
    jq -e '.type == "document" and ([.. | strings | select(contains("J45.9"))] | length > 0)' "$WORK/answer" >/dev/null
}

# ---- running them -----------------------------------------------------------

lanes() { grep -v '^#' lanes.tsv; }

report() {
  say "$1"
  if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then echo "- $1" >>"$GITHUB_STEP_SUMMARY"; fi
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
      report "FOUND, $name: the result is there, and lanes.tsv still says it waits on $waits. Put - in its place."
      return 1
    fi
    report "FOUND, $name: $asks"
  elif [[ "$waits" != - ]]; then
    report "MISSING, $name: $asks. Waits on $waits."
    if [[ -n "${GITHUB_ACTIONS:-}" ]]; then echo "::warning title=$name is missing::waits on $waits"; fi
  else
    report "MISSING, $name: $asks"
    fail "$name: the result is not there"
  fi
}

logs() {
  docker compose ps -a >&2
  docker compose logs --no-color --tail=200 >&2
}

# Keeps the packages, which a next run need not fetch again.
down() {
  docker compose down -v --remove-orphans
  rm -rf "${WORK:?}/smart" "${WORK:?}/pix" "${WORK:?}/bridge" "${WORK:?}/demo" "${WORK:?}/shipped"
  rm -f "${WORK:?}"/*.ack
}

all() {
  local name failed=0
  trap 'down >/dev/null 2>&1' EXIT
  bash "$here/run.sh" up || { logs; exit 1; }
  while IFS=$'\t' read -r name _; do
    bash "$here/run.sh" lane "$name" </dev/null || failed=1
  done < <(lanes)
  if [[ "$failed" -ne 0 ]]; then
    logs
    exit 1
  fi
}

case "${1:-all}" in
  all) all ;;
  up) up ;;
  lane) lane "${2:?name a lane of lanes.tsv}" ;;
  logs) logs ;;
  down) down ;;
  *)
    echo "usage: e2e/family/run.sh [up | lane NAME | logs | down]" >&2
    exit 2
    ;;
esac
