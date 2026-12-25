#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# No table of codes of our own (#3098): codes and code systems are the
# terminology server's to know, or are read from a published source.
#
# 1. A hand-written Rust file that names two or more code systems by their
#    address stands in code-tables.tsv with their number and its ground. A
#    file that is not listed, or names more than its line says, fails: a
#    person judges whether the new address belongs to a table.
# 2. No entry of a shipped mapping writes codes of two clinical terminologies,
#    one on each side: that is a translation, which the terminology server
#    does.
#
# What it cannot see is a table of bare codes with no address beside it, or a
# pair whose sides differ in meaning. Review holds those. No specification
# governs this: our own design.
#
#   scripts/checks/code-tables.sh
#   scripts/checks/code-tables.sh --self-test
set -euo pipefail

readonly SYSTEMS='"(http://(terminology\.hl7\.org/CodeSystem|snomed\.info|loinc\.org|unitsofmeasure\.org|www\.whocc|www\.nlm|www\.ama|www\.cms|www\.ada|hl7\.org/fhir/sid|standardterms|npu)|https?://(www\.)?(orpha|meddra|nlm|spor)|urn:oid:2\.16\.840\.1\.113883\.6)'
readonly CLINICAL='snomed|loinc|/sid/icd|/sid/cvx|/sid/ndc|whocc|rxnorm|orpha|edqm|npu-terminology|ICD10|SNOMED-CT|LOINC'

# addresses FILE: how many code systems the file names outside comments and
# its inline tests.
addresses() {
  awk '/^#\[cfg\(test\)\]/ { exit } !/^[[:space:]]*\/\// { print }' "$1" | { grep -oE "$SYSTEMS" || true; } | wc -l | tr -d ' '
}

# rust LIST FILE...: part 1 over the files, LIST the allow-list.
rust() {
  local list="$1" file count allowed failed=0
  shift
  for file in "$@"; do
    IFS= read -r allowed <"$file" || true
    [[ "$allowed" == *@generated* ]] && continue
    count="$(addresses "$file")"
    ((count >= 2)) || continue
    allowed="$(awk -F'\t' -v path="$file" '$1 == path { print $2 }' "$list")"
    if [[ -z "$allowed" ]]; then
      echo "code-tables: $file names $count code systems and is not in code-tables.tsv" >&2
      failed=1
    elif ((count > allowed)); then
      echo "code-tables: $file names $count code systems, where code-tables.tsv says $allowed" >&2
      failed=1
    fi
  done
  return "$failed"
}

# pairs FILE...: part 2 over the mapping files. An entry of a `manual` table
# is a list item with an `fhir` and an `openehr` part.
pairs() {
  awk -v clinical="$CLINICAL" '
    function flush() {
      if (fhir != "" && openehr != "") {
        printf "code-tables: %s: the entry %s joins %s and %s\n", FILE, name, fhir, openehr
        failed = 1
      }
      name = ""; fhir = ""; openehr = ""; side = ""
    }
    FNR == 1 { flush(); FILE = FILENAME; table = 0 }
    /^[[:space:]]*(#|$)/ { next }
    { match($0, /^ */); indent = RLENGTH; line = substr($0, indent + 1) }
    table && indent <= at && line !~ /^- / { flush(); table = 0 }
    table && indent < at { flush(); table = 0 }
    line ~ /^(- )?manual:/ { at = indent + (line ~ /^- / ? 2 : 0); table = 1; next }
    !table { next }
    line ~ /^- name:/ { flush(); name = line; sub(/^- name: */, "", name) }
    line ~ /^fhir:/ { side = "fhir" }
    line ~ /^openehr:/ { side = "openehr" }
    line ~ /^(fhir|openehr)Condition:/ { side = "" }
    side != "" && line ~ /^value:/ && line ~ clinical {
      value = line; sub(/^value: */, "", value)
      if (side == "fhir") fhir = value; else openehr = value
    }
    END { flush(); exit failed }' "$@" >&2
}

self_test() {
  local dir
  dir="$(mktemp -d)"
  trap 'rm -r "$dir"' RETURN
  printf 'const A: &str = "http://loinc.org";\n// "http://snomed.info/sct"\n#[cfg(test)]\nconst B: &str = "http://snomed.info/sct";\n' >"$dir/one.rs"
  printf 'const A: &str = "http://loinc.org";\nconst B: &str = "http://snomed.info/sct";\n' >"$dir/two.rs"
  printf 'x\t9\tground\n' >"$dir/none.tsv"
  printf '%s\t2\tground\n' "$dir/two.rs" >"$dir/two.tsv"
  printf '%s\t1\tground\n' "$dir/two.rs" >"$dir/fewer.tsv"
  rust "$dir/none.tsv" "$dir/one.rs" || { echo "self-test: one address, a comment and a test are no table" >&2; return 1; }
  rust "$dir/two.tsv" "$dir/two.rs" || { echo "self-test: a listed file passes" >&2; return 1; }
  ! rust "$dir/none.tsv" "$dir/two.rs" 2>/dev/null || { echo "self-test: an unlisted file fails" >&2; return 1; }
  ! rust "$dir/fewer.tsv" "$dir/two.rs" 2>/dev/null || { echo "self-test: a file that grew fails" >&2; return 1; }
  entry() {
    printf 'mappings:\n  - name: "m"\n    manual:\n      - name: "e"\n        fhir:\n          - path: "system"\n            value: "%s"\n        openehr:\n          - path: "defining_code/terminology_id/value"\n            value: "%s"\n' "$1" "$2"
  }
  # A list item writes its value on a line of its own, as the files do.
  entry http://loinc.org local >"$dir/format.yml"
  entry http://loinc.org SNOMED-CT >"$dir/clinical.yml"
  pairs "$dir/format.yml" || { echo "self-test: a local code of the archetype passes" >&2; return 1; }
  ! pairs "$dir/clinical.yml" 2>/dev/null || { echo "self-test: two clinical terminologies fail" >&2; return 1; }
  echo "code-tables: self-test OK (6 checks)"
}

if [[ "${1:-}" == --self-test ]]; then
  self_test
  exit
elif [[ $# -gt 0 ]]; then
  echo "usage: $0 [--self-test]" >&2
  exit 2
fi

cd "$(dirname "$0")/../.."
sources=()
while IFS= read -r file; do sources+=("$file"); done < <(git ls-files 'app/*/src/*.rs' 'crates/*/src/*.rs')
mappings=()
while IFS= read -r file; do mappings+=("$file"); done < <(git ls-files 'crates/eehrxf/mappings/*.yml')
status=0
rust scripts/checks/code-tables.tsv "${sources[@]}" || status=1
pairs "${mappings[@]}" || status=1
while IFS=$'\t' read -r file _ ground; do
  [[ -f "$file" && -n "$ground" ]] || { echo "code-tables: the line of $file in code-tables.tsv names no file or no ground" >&2; status=1; }
done <scripts/checks/code-tables.tsv
if ((status)); then
  echo "Ask the terminology server, or read the published file. A fixed value of a specification gets a line with its ground." >&2
  exit 1
fi
echo "code-tables: OK (${#sources[@]} Rust files, ${#mappings[@]} mapping files)."
