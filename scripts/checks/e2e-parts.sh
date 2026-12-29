#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Every case of the container lane runs in exactly one of its shards (#3742).
# Each e2e shard of ci.yml writes two listings of cargo nextest before it runs
# its cases (https://nexte.st/docs/machine-readable/list/): every case the lane
# holds, and the cases of its own part, chosen by the arguments of its run. This
# guard holds the parts to the whole. No specification governs this: our own
# design.
#
#   scripts/checks/e2e-parts.sh <directory>   one directory for each shard, with
#                                             its all.json and its part.json
#   scripts/checks/e2e-parts.sh --self-test
#
# Exit 0 when each case is in one part, 1 naming each that is in none, in two or
# in no listing of the whole, 2 on a usage error.

set -euo pipefail

# The cases the listing $1 selects, one `binary case` line each, sorted.
cases() {
  jq -r '."rust-suites" | to_entries[] | .key as $binary | .value.testcases | to_entries[]
    | select(."value"."filter-match".status == "matches") | "\($binary) \(.key)"' "$1" | LC_ALL=C sort
}

# Prints the lines on stdin under the heading $1, and fails when there is one.
none() {
  local found
  found="$(cat)"
  [[ -z "$found" ]] && return 0
  echo "e2e-parts: $1:"
  printf '  %s\n' "${found//$'\n'/$'\n'  }"
  return 1
}

check() {
  local directory="$1" work part whole="" bad=0 count=0
  work="$(mktemp -d)"
  for part in "$directory"/*/; do
    [[ -f "$part/all.json" && -f "$part/part.json" ]] || {
      echo "e2e-parts: ${part%/} holds no all.json and part.json"
      return 1
    }
    count=$((count + 1))
    cases "$part/all.json" >"$work/all.$count"
    cases "$part/part.json" >"$work/part.$count"
    echo "e2e-parts: $(basename "$part"): $(wc -l <"$work/part.$count" | tr -d ' ') cases"
    [[ -n "$whole" ]] || whole="$work/all.$count"
    cmp -s "$whole" "$work/all.$count" || {
      echo "e2e-parts: $(basename "$part") lists another whole than the first shard"
      bad=1
    }
  done
  if [[ "$count" -eq 0 || ! -s "$whole" ]]; then
    echo "e2e-parts: no case is listed under $directory"
    return 1
  fi
  LC_ALL=C sort "$work"/part.* >"$work/parts"
  LC_ALL=C uniq -d "$work/parts" | none "in more than one part" || bad=1
  LC_ALL=C sort -u "$work/parts" | LC_ALL=C comm -23 "$whole" - | none "in no part" || bad=1
  LC_ALL=C sort -u "$work/parts" | LC_ALL=C comm -13 "$whole" - | none "in a part and not in the whole" || bad=1
  [[ "$bad" -eq 0 ]] || return 1
  echo "e2e-parts: OK, each of the $(wc -l <"$whole" | tr -d ' ') cases is in one of the $count parts."
  rm -rf "$work"
}

self_test() {
  local work out
  work="$(mktemp -d)"
  fail() {
    echo "e2e-parts: self-test FAILED: $*" >&2
    exit 1
  }
  # listing <file> <case>...: a listing of `it` that selects each <case>, and
  # holds one that another part runs and one that is ignored.
  listing() {
    local file="$1"
    shift
    mkdir -p "$(dirname "$file")"
    printf '%s\n' "$@" | jq -Rn '{"rust-suites": {"synthetic::it": {testcases: (
      {"left::out": {ignored: false, "filter-match": {status: "mismatch", reason: "partition"}},
       "set::aside": {ignored: true, "filter-match": {status: "mismatch", reason: "ignored"}}}
      + ([inputs | {key: ., value: {ignored: false, "filter-match": {status: "matches"}}}] | from_entries)
    )}}}' >"$file"
  }
  # refused <tree> <text>: the guard refuses <tree> and says <text>.
  refused() {
    if out="$(check "$work/$1")"; then fail "$1 passed"; fi
    grep -qF "$2" <<<"$out" || fail "$1 did not say '$2': $out"
  }
  local tree
  for tree in whole missing twice unknown other lost; do
    listing "$work/$tree/one/all.json" a::1 a::2 b::1
    listing "$work/$tree/one/part.json" a::1 b::1
    listing "$work/$tree/two/all.json" a::1 a::2 b::1
    listing "$work/$tree/two/part.json" a::2
  done
  out="$(check "$work/whole")" || fail "parts that make the whole were refused: $out"
  grep -qF "each of the 3 cases is in one of the 2 parts" <<<"$out" || fail "the whole was miscounted: $out"
  rm -r "$work/missing/two"
  refused missing "in no part:"
  grep -qF "  synthetic::it a::2" <<<"$out" || fail "the case that is left out is not named: $out"
  listing "$work/twice/two/part.json" a::2 b::1
  refused twice "in more than one part:"
  listing "$work/unknown/two/part.json" a::2 c::1
  refused unknown "in a part and not in the whole:"
  listing "$work/other/two/all.json" a::1 a::2
  refused other "two lists another whole"
  rm "$work/lost/two/part.json"
  refused lost "holds no all.json and part.json"
  mkdir "$work/empty"
  refused empty "holds no all.json and part.json"
  rm -rf "$work"
  echo "e2e-parts: self-test OK (the whole passes; a case in no part, in two or unknown, another whole, a lost listing and an empty directory are refused)."
}

case "${1:-}" in
  --self-test) self_test ;;
  "" | -*)
    echo "usage: $0 <directory> | --self-test" >&2
    exit 2
    ;;
  *) check "$1" ;;
esac
