#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Keeps in a cargo profile directory only the dependency units one run used
# (#2531, #2597).
#
# The coverage lane's build cache restores from the newest entry of an older
# Cargo.lock and saves a new one, and the cache action keeps every artifact
# whose crate name matches a dependency's, whatever its version or features.
# So an artifact a dependency bump superseded is carried into every later
# entry, and so is a workspace member that shares its name with a registry
# dependency (the path `fhir-types` 0.8 beside the registry 0.7), although a
# fresh checkout rebuilds every workspace member. This script reads the cargo
# JSON messages of the run (`compiler-artifact` filenames and
# `build-script-executed` out dirs) and removes from deps/, build/ and
# .fingerprint/ every entry whose unit hash names no unit of a non-path
# package. An entry without a unit hash is kept. No specification governs
# this: our own design.
#
#   scripts/ci/prune-target.sh <profile-dir> <messages.jsonl>   prune, print the sizes
#   scripts/ci/prune-target.sh --self-test                      a used, a stale, a
#                                                    workspace and an unhashed entry
#
# Exit 0 on success, 1 when the messages name no dependency unit (a run that
# built nothing would otherwise empty the cache), 2 on a usage error.

set -euo pipefail

# The unit hash an entry name carries: the 16 hex digits after its last `-`
# and before its first `.` (`libserde-0123456789abcdef.rlib`,
# `serde-0123456789abcdef`), or nothing.
unit_hash() {
  local name="${1%%.*}"
  local hash="${name##*-}"
  if [[ "$name" == *-* ]] && [[ "$hash" =~ ^[0-9a-f]{16}$ ]]; then
    printf '%s\n' "$hash"
  fi
}

# Prints the unit hashes the messages in FILE name, one per line, sorted:
# those of path packages (the workspace members) when the second argument is
# `path`, those of every other package when it is `dependency`.
unit_hashes() {
  local messages="$1" kind="$2" path
  jq -rR --arg kind "$kind" '
    fromjson? | select(.reason == "compiler-artifact" or .reason == "build-script-executed")
    | select(((.package_id // "") | startswith("path+")) == ($kind == "path"))
    | (.filenames[]?, .out_dir? // empty)
  ' "$messages" | while IFS= read -r path; do
    case "$path" in
      */build/*/out) path="${path%/out}" ;;
      */build/*/*) path="${path%/*}" ;;
      *) ;;
    esac
    unit_hash "${path##*/}"
  done | sort -u
}

prune() {
  local profile="$1" messages="$2" kept removed=0 entry hash dir
  [[ -d "$profile" ]] || { echo "prune-target: no profile directory $profile" >&2; return 2; }
  [[ -f "$messages" ]] || { echo "prune-target: no messages file $messages" >&2; return 2; }
  kept="$(unit_hashes "$messages" dependency)"
  if [[ -z "$kept" ]]; then
    echo "prune-target: the messages name no dependency unit, nothing pruned" >&2
    return 1
  fi
  echo "prune-target: before $(du -sh "$profile" | cut -f1), $(wc -l <<<"$kept") dependency units used," \
    "$(unit_hashes "$messages" path | grep -c . || true) workspace units built"
  for dir in deps build .fingerprint; do
    [[ -d "$profile/$dir" ]] || continue
    for entry in "$profile/$dir"/*; do
      [[ -e "$entry" ]] || continue
      hash="$(unit_hash "${entry##*/}")"
      [[ -n "$hash" ]] || continue
      if ! grep -qx "$hash" <<<"$kept"; then
        rm -r "$entry"
        removed=$((removed + 1))
      fi
    done
  done
  echo "prune-target: removed ${removed} stale or workspace entries, after $(du -sh "$profile" | cut -f1)"
}

self_test() {
  local scratch
  scratch="$(mktemp -d)"
  # shellcheck disable=SC2064 # the path is fixed now, on purpose
  trap "rm -r '$scratch'" RETURN
  local profile="$scratch/debug"
  local registry="registry+https://github.com/rust-lang/crates.io-index#used@1.0.0"
  local member="path+file:///work/crates/used#0.8.0"
  mkdir -p "$profile/deps" "$profile/build/used-1111111111111111/out" \
    "$profile/build/stale-2222222222222222" "$profile/.fingerprint/used-3333333333333333" \
    "$profile/.fingerprint/stale-4444444444444444" "$profile/build/used-5555555555555555/out" \
    "$profile/.fingerprint/used-6666666666666666"
  touch "$profile/deps/libused-3333333333333333.rlib" "$profile/deps/used-3333333333333333.d" \
    "$profile/deps/libstale-4444444444444444.rlib" "$profile/deps/unhashed.txt" \
    "$profile/deps/libused-6666666666666666.rlib" "$profile/deps/used-6666666666666666"
  cat >"$scratch/messages.jsonl" <<JSONL
{"reason":"compiler-artifact","package_id":"$registry","filenames":["$profile/deps/libused-3333333333333333.rlib"]}
{"reason":"build-script-executed","package_id":"$registry","out_dir":"$profile/build/used-1111111111111111/out"}
{"reason":"compiler-artifact","package_id":"$member","filenames":["$profile/deps/libused-6666666666666666.rlib","$profile/deps/used-6666666666666666"]}
{"reason":"build-script-executed","package_id":"$member","out_dir":"$profile/build/used-5555555555555555/out"}
{"reason":"build-finished","success":true}
not a JSON line
JSONL
  prune "$profile" "$scratch/messages.jsonl" >/dev/null
  local present=(deps/libused-3333333333333333.rlib deps/used-3333333333333333.d deps/unhashed.txt
    build/used-1111111111111111 .fingerprint/used-3333333333333333)
  local gone=(deps/libstale-4444444444444444.rlib build/stale-2222222222222222
    .fingerprint/stale-4444444444444444 deps/libused-6666666666666666.rlib
    deps/used-6666666666666666 build/used-5555555555555555 .fingerprint/used-6666666666666666)
  local path
  for path in "${present[@]}"; do
    [[ -e "$profile/$path" ]] || { echo "prune-target self-test: $path was removed" >&2; return 1; }
  done
  for path in "${gone[@]}"; do
    [[ ! -e "$profile/$path" ]] || { echo "prune-target self-test: $path was kept" >&2; return 1; }
  done
  printf '{"reason":"build-finished","success":true}\n' >"$scratch/empty.jsonl"
  if prune "$profile" "$scratch/empty.jsonl" 2>/dev/null; then
    echo "prune-target self-test: messages naming no unit pruned" >&2
    return 1
  fi
  printf '{"reason":"compiler-artifact","package_id":"%s","filenames":["%s"]}\n' \
    "$member" "$profile/deps/libmember-7777777777777777.rlib" >"$scratch/members.jsonl"
  if prune "$profile" "$scratch/members.jsonl" 2>/dev/null; then
    echo "prune-target self-test: messages naming only workspace units pruned" >&2
    return 1
  fi
  echo "prune-target self-test: OK"
}

case "${1:-}" in
  --self-test) self_test ;;
  *)
    [[ $# -eq 2 ]] || { sed -n '20,22p' "$0" >&2; exit 2; }
    prune "$1" "$2"
    ;;
esac
