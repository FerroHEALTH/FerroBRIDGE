#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Watches the size of the coverage lane's build cache (#2486, #2597).
#
# Reads the repository's Actions cache list and prints the newest
# `v0-rust-sonar-` entry on main and the total of every entry. It fails when
# the run that calls it saved a coverage entry larger than SONAR_BOUND, and
# warns when an older entry is over that bound or when the total comes within
# 1 GB of the 10 GB a repository's cache holds by default (GitHub Actions
# documentation, "Dependency caching reference", usage limits and eviction).
# No specification governs the bound: our own design, from the measured
# entries (1.46 to 2.47 GB, #2486 and #2597).
#
#   scripts/ci/cache-size.sh --check       read the cache list of $REPO and the
#                                          start of run $RUN_ID through gh
#   scripts/ci/cache-size.sh --self-test   a saved entry under and over the
#                                          bound, and an older one over it
#
# Exit 0 within the bound, 1 when this run saved an entry over it, 2 on a usage
# or read error.

set -euo pipefail

SONAR_BOUND=2250000000
TOTAL_WARN=9000000000
PREFIX=v0-rust-sonar-

# Prints the verdict for the cache list in FILE (the `actions_caches` array of
# the REST answer) and the run start SINCE (ISO 8601), and returns 1 when an
# entry created at or after SINCE is over the bound.
evaluate() {
  local caches="$1" since="$2" newest total key size created
  total="$(jq '[.[].size_in_bytes] | add // 0' "$caches")"
  newest="$(jq -r --arg prefix "$PREFIX" '
    [.[] | select((.key | startswith($prefix)) and .ref == "refs/heads/main")]
    | sort_by(.created_at) | last // empty
    | "\(.key) \(.size_in_bytes) \(.created_at)"
  ' "$caches")"
  printf 'cache-size: %s entries, %s bytes in all (warning at %s)\n' \
    "$(jq length "$caches")" "$total" "$TOTAL_WARN"
  if [[ "$total" -gt "$TOTAL_WARN" ]]; then
    echo "::warning::the Actions cache holds ${total} bytes, within 1 GB of the 10 GB limit (#2486)"
  fi
  if [[ -z "$newest" ]]; then
    echo "cache-size: no ${PREFIX} entry on main"
    return 0
  fi
  read -r key size created <<<"$newest"
  printf 'cache-size: %s is %s bytes (bound %s), saved %s\n' "$key" "$size" "$SONAR_BOUND" "$created"
  if [[ "$size" -le "$SONAR_BOUND" ]]; then
    return 0
  fi
  # ISO 8601 UTC stamps of one shape compare as strings.
  if [[ ! "$created" < "$since" ]]; then
    echo "::error::this run saved ${key} at ${size} bytes, over the ${SONAR_BOUND} byte bound (#2597)"
    return 1
  fi
  echo "::warning::${key} is ${size} bytes, over the ${SONAR_BOUND} byte bound; an earlier run saved it"
}

check() {
  local scratch since status=0
  : "${REPO:?REPO names the repository}" "${RUN_ID:?RUN_ID names the run}"
  scratch="$(mktemp -d)"
  # shellcheck disable=SC2064 # the path is fixed now, on purpose
  trap "rm -r '$scratch'" RETURN
  since="$(gh api "repos/${REPO}/actions/runs/${RUN_ID}" --jq .run_started_at)" || return 2
  gh api --paginate "repos/${REPO}/actions/caches?per_page=100" --jq '.actions_caches[]' \
    | jq -s . >"$scratch/caches.json" || return 2
  evaluate "$scratch/caches.json" "$since" || status=$?
  return "$status"
}

self_test() {
  local scratch out
  scratch="$(mktemp -d)"
  # shellcheck disable=SC2064 # the path is fixed now, on purpose
  trap "rm -r '$scratch'" RETURN
  entry() { printf '{"key":"%s","ref":"%s","size_in_bytes":%s,"created_at":"%s"}' "$@"; }
  {
    echo '['
    entry v0-rust-sonar-Linux-x64-a-1 refs/heads/main 1700000000 2026-12-01T00:00:00Z
    echo ','
    entry v0-rust-sonar-Linux-x64-a-2 refs/heads/main 2000000000 2026-12-03T01:00:00Z
    echo ','
    entry v0-rust-sonar-Linux-x64-a-3 refs/pull/1/merge 5400000000 2026-12-03T02:00:00Z
    echo ']'
  } >"$scratch/under.json"
  out="$(evaluate "$scratch/under.json" 2026-12-03T00:30:00Z)" \
    || { echo "cache-size self-test: an entry under the bound failed" >&2; return 1; }
  [[ "$out" == *"a-2 is 2000000000"* && "$out" == *"::warning::the Actions cache"* ]] \
    || { echo "cache-size self-test: wrong report for the entry under the bound: $out" >&2; return 1; }
  {
    echo '['
    entry v0-rust-sonar-Linux-x64-b-1 refs/heads/main 2460000000 2026-12-03T01:29:00Z
    echo ']'
  } >"$scratch/over.json"
  if evaluate "$scratch/over.json" 2026-12-03T00:46:00Z >/dev/null; then
    echo "cache-size self-test: an entry this run saved over the bound passed" >&2
    return 1
  fi
  out="$(evaluate "$scratch/over.json" 2026-12-03T03:07:00Z)" \
    || { echo "cache-size self-test: an older entry over the bound failed" >&2; return 1; }
  [[ "$out" == *"::warning::v0-rust-sonar-Linux-x64-b-1"* ]] \
    || { echo "cache-size self-test: no warning for an older entry over the bound: $out" >&2; return 1; }
  echo '[]' >"$scratch/empty.json"
  evaluate "$scratch/empty.json" 2026-12-03T00:00:00Z >/dev/null \
    || { echo "cache-size self-test: an empty cache list failed" >&2; return 1; }
  echo "cache-size self-test: OK"
}

case "${1:-}" in
  --check) check ;;
  --self-test) self_test ;;
  *)
    sed -n '15,18p' "$0" >&2
    exit 2
    ;;
esac
