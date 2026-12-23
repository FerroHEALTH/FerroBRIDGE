#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# caddy.sh: the quickstart behind Caddy (compose.caddy.yaml), end to end, on
# localhost with Caddy's own CA (no specification governs this: our own
# design, after FerroSMART's).
#
#   CONSOLE_BINARY=<path> PROVIDER_BINARY=<path> scripts/quickstart/caddy.sh
#
# CONSOLE_BINARY is the console and PROVIDER_BINARY the testkit's `provider`
# example, both static, since they run on the images' distroless base. The
# console's bundle is app/ferrobridge-console/public. The bridge is the newest
# published image, with every lane off. LANE_DIR (default: a new directory
# under TMPDIR) keeps the logs. It needs docker, curl, jq and openssl, and
# removes what it started.
#
# It asserts that an operator signs in over HTTPS, that Caddy alone has open
# ports, that the bridge's own surfaces reach the bridge and its operator API
# does not leave the host, and that no log names a request's address.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
readonly HOST=https://localhost
: "${CONSOLE_BINARY:?names the static console binary}"
: "${PROVIDER_BINARY:?names the static provider example}"
lane="${LANE_DIR:-$(mktemp -d)}"
mkdir -p "$lane/quickstart/secrets"
quickstart="$lane/quickstart"

# A lane is a throwaway run, never an installation, so it sends no usage report.
export FERROBRIDGE__USAGE_REPORT__ENABLED=false
export FERROBRIDGE_VERSION=latest

# The console image of this tree, under the tag the quickstart pulls.
stage="$lane/context/dist/console/linux_amd64"
mkdir -p "$stage/resources"
cp "$CONSOLE_BINARY" "$stage/ferrobridge-console"
cp -R "$root/app/ferrobridge-console/public" "$stage/public"
cp -R "$root/app/ferrobridge-console/resources/views" "$stage/resources/views"
cp "$PROVIDER_BINARY" "$lane/provider"
chmod 0555 "$lane/provider"
base="$(sed -nE 's/^FROM ([^[:space:]]+).*/\1/p' "$root/docker/console/Dockerfile")"
docker buildx build --load --platform linux/amd64 --tag ghcr.io/ferrohealth/ferrobridge-console:latest \
  -f "$root/docker/console/Dockerfile" "$lane/context"

# What an operator downloads and creates.
cp "$root/compose.yaml" "$root/compose.caddy.yaml" "$root/Caddyfile" "$quickstart/"
for secret in cdm_url cdm_password cdr_password terminology_password console_oidc_client_secret; do
  : > "$quickstart/secrets/$secret"
done
printf 'APP_KEY=base64:%s\n' "$(openssl rand -base64 32)" > "$quickstart/secrets/console.env"
cat > "$quickstart/compose.provider.yaml" << YAML
services:
  caddy:
    ports:
      - "127.0.0.1:8180:8181"
  provider:
    image: $base
    network_mode: service:caddy
    entrypoint: ["/provider"]
    volumes:
      - $lane/provider:/provider:ro
YAML
readonly PROVIDER=http://127.0.0.1:8180
export FERROBRIDGE_CONSOLE__OIDC__ISSUER="$PROVIDER"
export FERROBRIDGE_CONSOLE__OIDC__AUTHORIZATION_ENDPOINT="$PROVIDER/authorize"
export FERROBRIDGE_CONSOLE__OIDC__TOKEN_ENDPOINT="$PROVIDER/token"
export FERROBRIDGE_CONSOLE__OIDC__JWKS_URI="$PROVIDER/jwks.json"
export FERROBRIDGE_CONSOLE__OIDC__CLIENT_ID=ferrobridge-console
export FERROBRIDGE_CONSOLE__OIDC__REDIRECT_URI="$HOST/auth/callback"

compose=(docker compose --project-directory "$quickstart" -f "$quickstart/compose.yaml"
  -f "$quickstart/compose.caddy.yaml" -f "$quickstart/compose.provider.yaml" --profile console)
finish() {
  "${compose[@]}" logs --no-color > "$lane/compose.log" 2>&1 || true
  "${compose[@]}" down --volumes --remove-orphans > "$lane/down.log" 2>&1 || true
}
trap finish EXIT
fail() {
  echo "::error::quickstart behind Caddy: $*" >&2
  exit 1
}

"${compose[@]}" up --detach --pull missing --quiet-pull > "$lane/up.log" 2>&1 ||
  fail "it did not come up: $(tail -n 5 "$lane/up.log")"
root_made=false
for _ in $(seq 1 30); do
  if "${compose[@]}" cp caddy:/data/caddy/pki/authorities/local/root.crt "$lane/caddy-root.crt" > /dev/null 2>&1; then
    root_made=true
    break
  fi
  sleep 2
done
[[ "$root_made" = true ]] || fail "Caddy made no CA for localhost"
export CURL_CA_BUNDLE="$lane/caddy-root.crt"

status_of() { curl -s -o /dev/null --max-time 10 -w '%{http_code}' "$1" || true; }
for _ in $(seq 1 60); do
  [[ "$(status_of "$HOST/up")" != 200 ]] || break
  sleep 2
done
[[ "$(status_of "$HOST/up")" = 200 ]] || fail "the console did not answer behind Caddy"

# 1. Caddy alone has open ports, and http goes on to https.
for closed in 3000 8080; do
  code=0
  curl -s -o /dev/null --max-time 5 "http://127.0.0.1:$closed/" || code=$?
  # NOTE: curl's manual, EXIT CODES: 7, "Failed to connect to host".
  [[ "$code" -eq 7 ]] || fail "port $closed is open beside Caddy (curl exit $code)"
done
[[ "$(curl -s -o /dev/null -w '%{redirect_url}' http://localhost/sign-in)" = "$HOST/sign-in" ]] ||
  fail "Caddy does not send http to https"

# 2. The operator signs in, as a browser without script would take it.
jar="$lane/cookies"
redirect() { curl -sS -c "$jar" -b "$jar" -o /dev/null -w '%{redirect_url}' "$1"; }
location="$(redirect "$HOST/login")"
case "$location" in "$PROVIDER/authorize?"*) ;; *) fail "the login did not go on to the provider" ;; esac
location="$(redirect "$location")"
case "$location" in "$HOST/auth/callback?"*) ;; *) fail "the provider did not return to the console" ;; esac
location="$(redirect "$location")"
[[ "$location" = "$HOST/" ]] || fail "the callback sent the browser elsewhere"
grep -q '__Host-' "$jar" ||
  fail "the session's cookie has no __Host- prefix"
page="$(curl -sS -b "$jar" -w '\n%{http_code}' "$HOST/preferences")"
[[ "${page##*$'\n'}" = 200 ]] || fail "the signed-in operator got ${page##*$'\n'} on /preferences"
grep -q '"component":"Preferences"' <<< "$page" || fail "the console did not draw the preferences"

# 3. The bridge's own surfaces reach the bridge, whose lanes are off, and
#    its operator API and health answers stay inside.
fhir="$(curl -s -o /dev/null -w '%{http_code} %{content_type}' "$HOST/fhir/metadata")"
case "$fhir" in "404 text/html"* | 5*) fail "/fhir/metadata did not reach the bridge ($fhir)" ;; *) ;; esac
for inside in /operator/overview /health/readiness; do
  answered="$(curl -s -o /dev/null -w '%{http_code} %{content_type}' -b "$jar" "$HOST$inside")"
  case "$answered" in "404 text/html"*) ;; *) fail "$inside is reachable from outside ($answered)" ;; esac
done

# 4. No log names a request's address.
"${compose[@]}" logs --no-color --no-log-prefix caddy > "$lane/caddy.log" 2>&1
"${compose[@]}" logs --no-color --no-log-prefix console > "$lane/console.log" 2>&1
! grep -qE '[?&](code|state)=|"uri"' "$lane/caddy.log" || fail "Caddy's log names a request's address"
! grep -qE '[?&](code|state)=|laravel::request' "$lane/console.log" ||
  fail "the console's log names a request's address"
jq -e -sR '[split("\n")[] | fromjson? | tostring | select(contains("ferrobridge_console::request"))] | length > 0' \
  "$lane/console.log" > /dev/null || fail "the console logged no request"
echo "quickstart behind Caddy: an operator signs in over HTTPS, and no plain port is open."
