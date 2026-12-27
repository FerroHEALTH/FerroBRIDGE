#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Keeps in a cargo profile directory only the dependency units one run used
# (#2531, #2597, #3389).
#
# The coverage lane's build cache restores from the newest entry of an older
# Cargo.lock and saves a new one, and the cache action keeps every artifact
# whose package name matches a dependency's, whatever its version or features.
# So an artifact a dependency bump superseded is carried into every later
# entry, and so is a workspace member that shares its name with a registry
# dependency (the path `fhir-types` 0.8 beside the registry 0.7), although a
# fresh checkout rebuilds every workspace member. Cargo keeps every unit in a
# folder of its own, `build/<package>/<unit hash>/` (rust-lang/cargo#17258).
# This script reads the cargo JSON messages of the run (`compiler-artifact`
# filenames and `build-script-executed` out dirs), all of them paths inside
# such a folder, and removes every unit folder that no message of a non-path
# package names. A folder without a unit hash is kept. No specification
# governs this: our own design.
#
#   scripts/ci/prune-target.sh <profile-dir> <messages.jsonl>   prune, print the sizes
#   scripts/ci/prune-target.sh --self-test                      a used, a stale, a
#                                                    workspace and an unhashed entry
#
# Exit 0 on success, 1 when the messages name no dependency unit (a run that
# built nothing would otherwise empty the cache), 2 on a usage error.

set -euo pipefail

# Prints the unit hashes the messages in FILE name, one per line, sorted:
# those of path packages (the workspace members) when the second argument is
# `path`, those of every other package when it is `dependency`.
unit_hashes() {
  local messages="$1" kind="$2"
  jq -rR --arg kind "$kind" '
    fromjson? | select(.reason == "compiler-artifact" or .reason == "build-script-executed")
    | select(((.package_id // "") | startswith("path+")) == ($kind == "path"))
    | (.filenames[]?, .out_dir? // empty)
    | capture("/build/[^/]+/(?<hash>[0-9a-f]{16})/").hash
  ' "$messages" | sort -u
}

prune() {
  local profile="$1" messages="$2" kept removed=0 entry hash
  [[ -d "$profile" ]] || { echo "prune-target: no profile directory $profile" >&2; return 2; }
  [[ -f "$messages" ]] || { echo "prune-target: no messages file $messages" >&2; return 2; }
  kept="$(unit_hashes "$messages" dependency)"
  if [[ -z "$kept" ]]; then
    echo "prune-target: the messages name no dependency unit, nothing pruned" >&2
    return 1
  fi
  echo "prune-target: before $(du -sh "$profile" | cut -f1), $(wc -l <<<"$kept") dependency units used," \
    "$(unit_hashes "$messages" path | grep -c . || true) workspace units built"
  for entry in "$profile"/build/*/*; do
    [[ -d "$entry" ]] || continue
    hash="${entry##*/}"
    [[ "$hash" =~ ^[0-9a-f]{16}$ ]] || continue
    if ! grep -qx "$hash" <<<"$kept"; then
      rm -r "$entry"
      removed=$((removed + 1))
      # The last unit of a package leaves no empty package folder behind.
      rmdir "${entry%/*}" 2>/dev/null || true
    fi
  done
  echo "prune-target: removed ${removed} stale or workspace units, after $(du -sh "$profile" | cut -f1)"
}

self_test() {
  local scratch
  scratch="$(mktemp -d)"
  # shellcheck disable=SC2064 # the path is fixed now, on purpose
  trap "rm -r '$scratch'" RETURN
  local profile="$scratch/debug"
  local registry="registry+https://github.com/rust-lang/crates.io-index#us-ed@1.0.0"
  local member="path+file:///work/crates/us-ed#0.8.0"
  # The layout cargo 1.100 writes: a compiled unit holds fingerprint/ and
  # out/, a build script that ran holds run/ beside them. The registry
  # package and the workspace member share the name `us-ed`.
  local script=build/us-ed/1111111111111111 ran=build/us-ed/2222222222222222
  local library=build/us-ed/3333333333333333 superseded=build/us-ed/4444444444444444
  local workspace=build/us-ed/5555555555555555 workspace_ran=build/us-ed/6666666666666666
  local stale=build/stale/7777777777777777 unhashed=build/us-ed/unhashed
  local path
  for path in "$script" "$ran" "$library" "$superseded" "$workspace" "$workspace_ran" "$stale" "$unhashed"; do
    mkdir -p "$profile/$path/fingerprint" "$profile/$path/out"
  done
  mkdir -p "$profile/$ran/run" "$profile/$workspace_ran/run" "$profile/incremental/us_ed-0abc"
  touch "$profile/$library/out/libus_ed-3333333333333333.rlib"
  cat >"$scratch/messages.jsonl" <<JSONL
{"reason":"compiler-artifact","package_id":"$registry","filenames":["$profile/$script/out/build-script-build"]}
{"reason":"build-script-executed","package_id":"$registry","out_dir":"$profile/$ran/out"}
{"reason":"compiler-artifact","package_id":"$registry","filenames":["$profile/$library/out/libus_ed-3333333333333333.rlib","$profile/$library/out/libus_ed-3333333333333333.rmeta"]}
{"reason":"compiler-artifact","package_id":"$member","filenames":["$profile/libus_ed.rlib","$profile/$workspace/out/libus_ed-5555555555555555.rmeta"]}
{"reason":"build-script-executed","package_id":"$member","out_dir":"$profile/$workspace_ran/out"}
{"reason":"build-finished","success":true}
not a JSON line
JSONL
  prune "$profile" "$scratch/messages.jsonl" >/dev/null
  for path in "$script" "$ran/run" "$library/out/libus_ed-3333333333333333.rlib" "$library/fingerprint" \
    "$unhashed" incremental/us_ed-0abc; do
    [[ -e "$profile/$path" ]] || { echo "prune-target self-test: $path was removed" >&2; return 1; }
  done
  for path in "$superseded" "$workspace" "$workspace_ran" build/stale; do
    [[ ! -e "$profile/$path" ]] || { echo "prune-target self-test: $path was kept" >&2; return 1; }
  done
  printf '{"reason":"build-finished","success":true}\n' >"$scratch/empty.jsonl"
  if prune "$profile" "$scratch/empty.jsonl" 2>/dev/null; then
    echo "prune-target self-test: messages naming no unit pruned" >&2
    return 1
  fi
  printf '{"reason":"compiler-artifact","package_id":"%s","filenames":["%s"]}\n' \
    "$member" "$profile/$library/out/libmember-3333333333333333.rlib" >"$scratch/members.jsonl"
  if prune "$profile" "$scratch/members.jsonl" 2>/dev/null; then
    echo "prune-target self-test: messages naming only workspace units pruned" >&2
    return 1
  fi
  echo "prune-target self-test: OK"
}

case "${1:-}" in
  --self-test) self_test ;;
  *)
    [[ $# -eq 2 ]] || { sed -n '21,23p' "$0" >&2; exit 2; }
    prune "$1" "$2"
    ;;
esac
