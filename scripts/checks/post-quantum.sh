#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# The post-quantum inventory and its badge (#2177).
#
# conformance/post-quantum.tsv lists every cryptographic use, one row each,
# in the shape the shared badge helper reads (scripts/checks/badge-logos/logo.sh):
# use, algorithm, safe, pq_standard and location, tab-separated, which the
# helper's badge_post_quantum_count reads. The badge is the helper's
# badge_post_quantum: the safe rows out of the rows whose post-quantum form
# a standard defines (#2324), so the rows no change here can move stay out of
# the fraction and the colour; the table of docs/post-quantum.md names them. The
# script also holds every repository path a location names to the tree, and
# docs/post-quantum.md to the same rows as a table between its
# inventory:begin and inventory:end markers. No specification governs the
# badge: our own design.
#
# It also holds every committed configuration, Compose or values file, script,
# workflow and book page outside the tests to verified database TLS: a
# PostgreSQL URL to a host on the network names sslmode=verify-full, and no
# file sets unverified_transport true. A loopback host or a Unix socket
# crosses no network (PostgreSQL 19 documentation, section 32.19.1).
#
#   scripts/checks/post-quantum.sh              # fail when the badge or table disagrees
#   scripts/checks/post-quantum.sh --update     # rewrite the badge and the table
#   scripts/checks/post-quantum.sh --self-test  # the helper's cases and the location check
#
# A malformed row, a repository path in a location that does not exist, or a
# badge that says certified, compliant or conformant fails every mode. Needs
# jq.
set -euo pipefail
cd "$(dirname "$0")/../.."
# shellcheck source=scripts/checks/badge-logos/logo.sh
source scripts/checks/badge-logos/logo.sh

readonly TSV=conformance/post-quantum.tsv
readonly BADGE=conformance/badges/post-quantum.json
readonly DOC=docs/post-quantum.md

# The markdown table of the inventory $1, each location in code spans.
table_of() {
  local inventory="$1"
  echo '| Use | Algorithm | Safe | Post-quantum standard | Location |'
  echo '|---|---|---|---|---|'
  tail -n +2 "$inventory" | awk -F'\t' '{ printf "| %s | %s | %s | %s | `%s` |\n", $1, $2, $3, $4, $5 }'
}

# Fails for each repository path a location of the inventory $1 names that
# does not exist; a family crate or a note in parentheses is no path.
locations_exist() {
  local inventory="$1" location entry path failures=0
  while IFS= read -r location; do
    IFS=',' read -ra entries <<<"$location"
    for entry in "${entries[@]}"; do
      path="${entry# }"
      path="${path%% *}"
      if [[ "$path" == */* || "$path" == Cargo.toml ]] && [[ ! -e "$path" ]]; then
        echo "post-quantum: $inventory names $path, which does not exist" >&2
        failures=$((failures + 1))
      fi
    done
  done < <(tail -n +2 "$inventory" | cut -f5)
  [[ "$failures" -eq 0 ]]
}

# The text of file $1 with the lines between its inventory markers replaced
# by the file $2.
with_table() {
  local file="$1" table="$2"
  awk -v table="$table" '
    $0 == "<!-- inventory:begin -->" { print; while ((getline line < table) > 0) print line; skipping = 1; next }
    $0 == "<!-- inventory:end -->" { skipping = 0 }
    !skipping { print }
  ' "$file"
}

# The committed files the database transport rule reads: configuration,
# Compose and Helm values, scripts, workflows and the book, outside the tests,
# the test harness and the vendored or historical trees. $@ = the listing.
transport_candidates() {
  "$@" | grep -E '\.(toml|ya?ml|sh|md|env|conf)$' |
    grep -vE '(^|/)tests/|^tools/ferrobridge-testkit/|^docs/specs/|^vendor/|/vendor/|^\.claude/|^changelog\.d/|^CHANGELOG\.md$|^scripts/checks/post-quantum\.sh$' |
    sort
}

# Prints file:line: finding for each PostgreSQL URL to a host on the network
# whose sslmode is not verify-full or is missing (libpq then reads prefer), and each unverified_transport set true,
# in the files $@ lists. A loopback host or a Unix socket crosses no network
# (PostgreSQL 19 documentation, section 32.19.1).
transport_findings() {
  local f
  while IFS= read -r f; do
    [[ -f "$f" ]] || continue
    awk -v file="$f" '
      function local_host(h, rest) {
        if (h == "") return rest ~ /[?&]host=(%2[Ff]|\/)/
        return h == "localhost" || h ~ /^127\./ || h == "[::1]" || h ~ /^(%2[Ff]|\/)/
      }
      {
        line = $0
        if (line ~ /[Uu][Nn][Vv][Ee][Rr][Ii][Ff][Ii][Ee][Dd]_[Tt][Rr][Aa][Nn][Ss][Pp][Oo][Rr][Tt]["\047]?[[:space:]]*[=:][[:space:]]*["\047]?[Tt][Rr][Uu][Ee]/) {
          printf "%s:%d: unverified_transport is set true\n", file, FNR
        }
        while (match(line, /postgres(ql)?:\/\/[^[:space:]"\047`<>]*/)) {
          url = substr(line, RSTART, RLENGTH)
          line = substr(line, RSTART + RLENGTH)
          rest = url
          sub(/^postgres(ql)?:\/\//, "", rest)
          if (rest == "") continue
          authority = rest
          sub(/[\/?].*$/, "", authority)
          sub(/^.*@/, "", authority)
          host = authority
          if (host ~ /^\[/) { sub(/\].*$/, "]", host) } else { sub(/:.*$/, "", host) }
          mode = ""
          if (match(rest, /[?&]sslmode=[^&#]*/)) {
            mode = substr(rest, RSTART, RLENGTH)
            sub(/^[?&]sslmode=/, "", mode)
          }
          if (mode != "verify-full" && !local_host(host, rest)) {
            if (mode == "") printf "%s:%d: %s reached with no sslmode, which libpq reads as prefer\n", file, FNR, host
            else printf "%s:%d: %s reached with sslmode=%s\n", file, FNR, host, mode
          }
        }
      }' "$f"
  done < <(transport_candidates "$@")
}

# Lists the self-test's fixture tree the way `git ls-files` lists the repo.
# shellcheck disable=SC2329 # transport_findings runs it by name
transport_fixtures() { find . -type f | sed 's|^\./||'; }

transport_self_test() {
  local scratch found failures=0 name
  scratch="$(mktemp -d)"
  mkdir -p "$scratch/website" "$scratch/app/x/tests" "$scratch/scripts"
  printf '%s\n' "url = \"postgres://u@db.example.org/x?sslmode=require\"" >"$scratch/a.toml"
  printf '%s\n' "printf 'postgresql://u:%s@cdm:5432/omop?sslmode=disable' x" >"$scratch/website/b.md"
  printf '%s\n' "unverified_transport = true" >"$scratch/c.toml"
  printf '%s\n' "      FERROBRIDGE__CDM__UNVERIFIED_TRANSPORT: \"true\"" >"$scratch/d.yaml"
  # shellcheck disable=SC2016 # the fixture is literal shell text, never expanded here
  printf '%s\n' 'DSN=postgres://u@${db}:5432/x?sslmode=verify-ca' >"$scratch/scripts/e.sh"
  printf '%s\n' "url = \"postgres://u@db.example.org/x\"" >"$scratch/f.toml"
  printf '%s\n' "url = \"postgres:///x?sslmode=require\"" >"$scratch/g.toml"
  printf '%s\n' "url = \"postgres://u@db.example.org/x?sslmode=verify-full\"" >"$scratch/ok1.toml"
  printf '%s\n' "url = \"postgres://u@127.0.0.1/x\" and ''postgres://'' in prose" >"$scratch/ok7.md"
  printf '%s\n' "url = \"postgres:///x?host=/var/run/postgresql&sslmode=disable\"" >"$scratch/ok8.toml"
  printf '%s\n' "url = \"postgres://u@127.0.0.1:5432/x?sslmode=disable\"" >"$scratch/ok2.toml"
  printf '%s\n' "url = \"postgres://u@localhost/x?sslmode=require\" # and [::1]" >"$scratch/ok3.toml"
  printf '%s\n' "url = \"postgres://u@[::1]:5432/x?sslmode=disable\"" >"$scratch/ok4.toml"
  printf '%s\n' "url = \"postgres://u@db.example.org/x?sslmode=disable\"" >"$scratch/app/x/tests/ok5.toml"
  printf '%s\n' "unverified_transport = false" >"$scratch/ok6.toml"
  found="$(cd "$scratch" && transport_findings transport_fixtures)"
  for name in a.toml:1 website/b.md:1 c.toml:1 d.yaml:1 scripts/e.sh:1 f.toml:1 g.toml:1; do
    grep -q "^$name:" <<<"$found" || {
      echo "post-quantum self-test: $name was not caught" >&2
      failures=$((failures + 1))
    }
  done
  for name in ok1 ok2 ok3 ok4 ok5 ok6 ok7 ok8; do
    if grep -q "$name" <<<"$found"; then
      echo "post-quantum self-test: $name was wrongly caught" >&2
      failures=$((failures + 1))
    fi
  done
  find "$scratch" -type f -delete
  find "$scratch" -depth -type d -empty -delete
  [[ "$failures" -eq 0 ]]
}

self_test() {
  local scratch failures=0
  badge_post_quantum_self_test || return 1
  transport_self_test || return 1
  scratch="$(mktemp -d)"
  trap 'rm -rf "$scratch"' RETURN
  printf '%s\n%s\n' "$badge_post_quantum_header" \
    $'a\tA\tyes\tRFC 10024\tCargo.toml (rustls), scripts/checks/post-quantum.sh, ferrohealth-server tls' >"$scratch/located.tsv"
  printf '%s\n%s\n' "$badge_post_quantum_header" \
    $'a\tA\tyes\tRFC 10024\tcrates/no-such-crate/src/lib.rs' >"$scratch/missing.tsv"
  if ! locations_exist "$scratch/located.tsv" 2>/dev/null; then
    echo "post-quantum self-test: existing locations are refused" >&2
    failures=$((failures + 1))
  fi
  if locations_exist "$scratch/missing.tsv" 2>/dev/null; then
    echo "post-quantum self-test: a missing location is accepted" >&2
    failures=$((failures + 1))
  fi
  pq_expect() {
    local want="$1" case_name="$2" got
    got="$(badge_post_quantum "$scratch/pq.tsv" | jq -r '.message + " " + .color')"
    if [[ "$got" != "$want" ]]; then
      echo "post-quantum self-test: $case_name reads $got, not $want" >&2
      failures=$((failures + 1))
    fi
  }
  printf '%s\n' "$badge_post_quantum_header" $'a\tA\tyes\tRFC 10024\tx' $'b\tB\tno\tno standard yet\tx' >"$scratch/pq.tsv"
  pq_expect "1/1 brightgreen" "a row without a standard beside a safe one"
  printf '%s\n' "$badge_post_quantum_header" $'a\tA\tyes\tRFC 10024\tx' $'b\tB\tno\tRFC 9964\tx' >"$scratch/pq.tsv"
  pq_expect "1/2 yellow" "an unsafe row with a standard"
  printf '%s\n' "$badge_post_quantum_header" $'a\tA\tyes\tno standard yet\tx' $'b\tB\tno\tRFC 9964\tx' >"$scratch/pq.tsv"
  pq_expect "0/1 red" "a no-standard-yet row marked yes"
  badge_post_quantum "$scratch/pq.tsv" >"$scratch/pq.json"
  if ! badge_length_check "$scratch/pq.json" 2>/dev/null; then
    echo "post-quantum self-test: the badge runs past the length limits" >&2
    failures=$((failures + 1))
  fi
  if ! badge_post_quantum_check "$scratch/pq.tsv" "$scratch/pq.json" 2>/dev/null; then
    echo "post-quantum self-test: a fresh badge is refused" >&2
    failures=$((failures + 1))
  fi
  jq -c '.message = "0/2"' "$scratch/pq.json" >"$scratch/pq.stale.json"
  if badge_post_quantum_check "$scratch/pq.tsv" "$scratch/pq.stale.json" 2>/dev/null; then
    echo "post-quantum self-test: a badge that counts the rows without a standard passes" >&2
    failures=$((failures + 1))
  fi
  printf '%s\n' "$badge_post_quantum_header" $'a\tA\tmaybe\tRFC 10024\tx' >"$scratch/pq.tsv"
  if badge_post_quantum "$scratch/pq.tsv" >/dev/null 2>&1; then
    echo "post-quantum self-test: a malformed row renders a badge" >&2
    failures=$((failures + 1))
  fi
  [[ "$failures" -eq 0 ]] && echo "post-quantum self-test: locations and badge ok, database transport ok"
  [[ "$failures" -eq 0 ]]
}

mode=check
case "${1:-}" in
  "") ;;
  --update) mode=update ;;
  --self-test) self_test; exit $? ;;
  *) echo "usage: $0 [--update|--self-test]" >&2; exit 2 ;;
esac

failed=0
transport="$(transport_findings git ls-files)"
if [[ -n "$transport" ]]; then
  echo "post-quantum: a PostgreSQL connection is not verified TLS (sslmode=verify-full for a host on the network, no unverified_transport):" >&2
  while IFS= read -r finding; do printf '  %s\n' "$finding" >&2; done <<<"$transport"
  failed=1
fi
document="$(badge_post_quantum "$TSV")" || exit 1
locations_exist "$TSV" || failed=1
table="$(mktemp)"
trap 'rm -f "$table"' EXIT
table_of "$TSV" >"$table"
if ! grep -qx '<!-- inventory:begin -->' "$DOC" || ! grep -qx '<!-- inventory:end -->' "$DOC"; then
  echo "post-quantum: $DOC has no inventory:begin and inventory:end markers" >&2
  exit 1
fi
rendered="$(with_table "$DOC" "$table")"
if [[ "$mode" = update ]]; then
  printf '%s\n' "$document" >"$BADGE"
  printf '%s\n' "$rendered" >"$DOC"
else
  if [[ ! -f "$BADGE" ]] || ! badge_post_quantum_check "$TSV" "$BADGE"; then
    echo "post-quantum: run $0 --update" >&2
    failed=1
  fi
  if [[ "$(cat "$DOC")" != "$rendered" ]]; then
    echo "post-quantum: the table in $DOC disagrees with $TSV; run $0 --update" >&2
    failed=1
  fi
fi
if grep -qiE 'certified|compliant|conformant' < <(jq -r '.label, .message' "$BADGE"); then
  echo "post-quantum: $BADGE claims a certification; the badge counts safe rows" >&2
  failed=1
fi
badge_logo_check "$BADGE" || failed=1
badge_color_check "$BADGE" || failed=1
exit "$failed"
