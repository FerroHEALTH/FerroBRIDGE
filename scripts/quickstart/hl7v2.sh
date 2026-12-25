#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# hl7v2.sh: the HL7 v2 quickstart of the book, run as its page shows it (no
# specification governs this: our own design, after FerroEHR's).
#
#   scripts/quickstart/hl7v2.sh               run the page's commands
#   scripts/quickstart/hl7v2.sh --self-test   check the page and the files alone
#
# Every command comes from the page: the fenced block under each
# `<!-- quickstart:STEP -->` line. One thing differs from a reader's machine:
# `curl` serves the addresses of a release from this checkout, the files the
# release attaches, and fails for a file that is not among them.
#
# QUICKSTART_IMAGE names the FerroBRIDGE image to run, the release of
# compose.yaml by default. The run needs docker, curl and jq, writes under a new
# directory, and removes what it started.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
readonly PAGE="$root/website/book/src/tutorials/first-hl7v2-message.md"
readonly STEPS=(files start register result aql fhir stop)
readonly RELEASE=https://github.com/FerroHEALTH/FerroBRIDGE/releases/latest/download/
# The files of a release the page downloads, and where each is here.
readonly MESSAGES="$root/e2e/family/messages"

fail() {
  echo "::error::the HL7 v2 quickstart: $*" >&2
  exit 1
}

# block STEP: the commands the page shows for the step.
block() {
  local step="$1"
  awk -v name="<!-- quickstart:$step -->" '
    $0 == name { want = 1; next }
    want && $0 == "```sh" { want = 0; p = 1; next }
    p && $0 == "```" { exit }
    p { print }' "$PAGE"
}

# images FILE: the family's images the compose file pins, one per line.
images() {
  local file="$1"
  sed -nE 's|^[[:space:]]*image:[[:space:]]*(ghcr\.io/ferrohealth/ferro(ehr\|ehr-postgres\|pix\|term):[^[:space:]]+)[[:space:]]*$|\1|p' "$file" | sort -u
}

self_test() {
  local step marked set file pinned
  bash -n "$0" || fail "the script does not parse"
  marked="$(sed -n 's/^<!-- quickstart:\([a-z0-9]*\) -->$/\1/p' "$PAGE")"
  [[ "$marked" == "$(printf '%s\n' "${STEPS[@]}")" ]] ||
    fail "the page marks the steps $(paste -sd ' ' - <<< "$marked"), and the script runs ${STEPS[*]}"
  for step in "${STEPS[@]}"; do
    block "$step" | bash -n || fail "the step $step does not parse"
    [[ -n "$(block "$step")" ]] || fail "the step $step has no commands"
  done
  # A site that follows an example gets every message family we store: with no
  # set named all of them run, and an example that names sets names them all.
  if sed 's/#.*//' "$root/compose.quickstart.yaml" | grep -q 'shipped *='; then
    fail "compose.quickstart.yaml names shipped sets, so a new set for messages would not run"
  fi
  for set in "$root"/crates/eehrxf/mappings/hl7v2-*/; do
    set="$(basename "$set")"
    for file in compose.yaml website/book/src/operate/configuration.md; do
      grep -E '^(#   )?shipped = ' "$root/$file" | grep -qF "\"$set\"" ||
        fail "the example of $file leaves out the shipped set $set"
    done
  done
  pinned="$(images "$root/compose.quickstart.yaml")"
  [[ -n "$pinned" ]] || fail "compose.quickstart.yaml pins no image of the family"
  while IFS= read -r file; do
    images "$root/e2e/family/compose.yaml" | grep -qxF "$file" ||
      fail "compose.quickstart.yaml runs $file, and e2e/family/compose.yaml another"
  done <<< "$pinned"
  echo "the HL7 v2 quickstart: self-test OK."
}

if [[ "${1:-}" == --self-test ]]; then
  self_test
  exit 0
elif [[ $# -gt 0 ]]; then
  echo "usage: $0 [--self-test]" >&2
  exit 2
fi

work="$(mktemp -d)"
readonly ANSWER="$work/answer"

# A run is a throwaway, never an installation, so it sends no usage report.
export FERROBRIDGE__USAGE_REPORT__ENABLED=false
if [[ -n "${QUICKSTART_IMAGE:-}" ]]; then
  docker tag "$QUICKSTART_IMAGE" ghcr.io/ferrohealth/ferrobridge:quickstart
  export FERROBRIDGE_VERSION=quickstart
fi

finish() {
  local code=$?
  if [[ $code -ne 0 ]]; then
    echo "::group::the products"
    docker compose ps --all || true
    docker compose logs --no-color --tail 60 || true
    echo "::endgroup::"
    docker compose down --volumes --remove-orphans > /dev/null 2>&1 || true
  fi
  exit "$code"
}
trap finish EXIT

# The commands of the page call this in place of curl.
curl() {
  local arg name
  local -a args=()
  for arg in "$@"; do
    if [[ "$arg" == "$RELEASE"* ]]; then
      name="${arg#"$RELEASE"}"
      case "$name" in
        *.hl7) arg="file://$MESSAGES/$name" ;;
        *) arg="file://$root/$name" ;;
      esac
    fi
    args+=("$arg")
  done
  command curl "${args[@]}"
}

# follow STEP: runs the step in this shell, so a directory or a variable of one
# step is there for the next.
follow() {
  local step="$1" commands
  commands="$(block "$step")"
  echo "==> $step"
  printf '%s\n' "$commands"
  eval "$commands" > "$ANSWER"
  head -c 3000 "$ANSWER"
  echo
}

cd "$work"
follow files
follow start
follow register
grep -q '^MSA|AA|' "$ANSWER" || fail "the registration was not answered AA"
follow result
grep -q '^MSA|AA|' "$ANSWER" || fail "the result was not answered AA"
follow aql
jq -e '.rows == [["Glucose", 5.4, "mmol/L"]]' "$ANSWER" > /dev/null || fail "the record does not hold the result"
follow fhir
jq -e '[.entry[]?.resource | select(.resourceType == "DiagnosticReport")] | length == 1' "$ANSWER" > /dev/null ||
  fail "the bridge does not find one report"
jq -e '[.entry[]?.resource | select(.resourceType == "Observation") | .valueQuantity | [.value, .unit]]
  == [[5.4, "mmol/L"]]' "$ANSWER" > /dev/null || fail "the report does not come with its result"
follow stop
cd "$root"
rm -r "$work"
echo "the HL7 v2 quickstart: every step answered as the page says."
