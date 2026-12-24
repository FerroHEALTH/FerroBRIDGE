#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Packs one of FerroBRIDGE's terminology value packages into a FHIR package.
#
# The FHIR NPM package specification places the manifest at
# `package/package.json` inside the tarball
# (https://confluence.hl7.org/spaces/FHIR/pages/35718629/NPM+Package+Specification).
# The source tree keeps it as `terminology/<package>/fhir-package.json`,
# because a file named `package.json` is read as an npm manifest, and on npm
# the names of the FHIR packages it depends on belong to other projects (#1797).
# This script writes `<out>/package/` (the manifest as `package.json` and every
# CodeSystem, ValueSet, ConceptMap and NamingSystem of the package) and
# `<out>/<name>-<version>.tgz` holding that directory. A terminology server
# loads either. No specification governs where the manifest lives in the
# source tree: our own design.
#
#   scripts/terminology/pack-values.sh <package> <out>
#       Packs terminology/<package>/ under <out>, which must not hold a
#       package/ yet, and prints the tarball's path.
#   scripts/terminology/pack-values.sh --self-test
#       Packs every package under terminology/ into a scratch directory and
#       checks each result.
#       Holds each NamingSystem of hl7v2-values to HL7's own entry, too: the
#       entry of the pinned HL7 Terminology with one short name added.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
readonly TERMINOLOGY="$root/terminology"

die() {
  echo "pack-values: $*" >&2
  exit 1
}

# resources SOURCE: prints the resource files of SOURCE, one per line.
resources() {
  local source="$1"
  compgen -G "$source/CodeSystem-*.json" || true
  compgen -G "$source/ValueSet-*.json" || true
  compgen -G "$source/ConceptMap-*.json" || true
  compgen -G "$source/NamingSystem-*.json" || true
}

# pack PACKAGE OUT: writes OUT/package/ and the tarball, and prints the tarball path.
pack() {
  local package="$1" out="$2" name version tarball files
  local source="$TERMINOLOGY/$package"
  [[ "$package" =~ ^[a-z0-9][a-z0-9.-]*$ ]] || die "$package is no package name under terminology/"
  [[ -f "$source/fhir-package.json" ]] || die "terminology/$package holds no fhir-package.json"
  if [[ -e "$out/package" ]]; then die "$out/package already exists"; fi
  name="$(jq --raw-output '.name // empty' "$source/fhir-package.json")"
  version="$(jq --raw-output '.version // empty' "$source/fhir-package.json")"
  [[ -n "$name" && -n "$version" ]] || die "terminology/$package/fhir-package.json names no name and version"
  files="$(resources "$source")"
  [[ -n "$files" ]] || die "terminology/$package holds no CodeSystem, ValueSet, ConceptMap or NamingSystem"
  mkdir -p "$out/package"
  cp "$source/fhir-package.json" "$out/package/package.json"
  while IFS= read -r file; do cp "$file" "$out/package/"; done <<<"$files"
  tarball="$out/$name-$version.tgz"
  tar -czf "$tarball" -C "$out" package
  printf '%s\n' "$tarball"
}

# check PACKAGE WORK: packs PACKAGE into WORK and checks the tarball.
check() {
  local package="$1" work="$2" tarball listed expected
  tarball="$(pack "$package" "$work")"
  [[ -f "$work/package/package.json" ]] || die "self-test: $package has no package/package.json"
  listed="$(tar -tzf "$tarball")"
  grep -qx 'package/package.json' <<<"$listed" || die "self-test: the $package tarball holds no package/package.json"
  expected="$(resources "$TERMINOLOGY/$package" | wc -l | tr -d ' ')"
  [[ "$(grep -cE '^package/(CodeSystem|ValueSet|ConceptMap|NamingSystem)-' <<<"$listed")" -eq "$expected" ]] \
    || die "self-test: the $package tarball does not hold every resource"
  if (pack "$package" "$work") > /dev/null 2>&1; then die "self-test: a second pack of $package into one directory is not refused"; fi
}

# corrections: checks that each NamingSystem of hl7v2-values is HL7's entry of
# the pinned HL7 Terminology with the short name table 0396 gives the system
# added, and nothing else (#3083).
corrections() {
  local file entry mnemonic
  local published="$root/tools/fhir-codegen/vendor/hl7.terminology/package"
  for file in "$TERMINOLOGY"/hl7v2-values/NamingSystem-*.json; do
    mnemonic="$(jq --raw-output '[.uniqueId[] | select(.type == "other") | .value] | join(" ")' "$file")"
    jq --exit-status --arg code "$mnemonic" 'any(.concept[]; .code == $code)' \
      "$published/CodeSystem-v2-0396.json" > /dev/null \
      || die "self-test: $file adds '$mnemonic', which is no one code of HL7 table 0396"
    entry="$(grep -lE "\"url\": ?\"$(jq --raw-output '.description | capture("correction of (?<url>[^ ]+) of").url' "$file")\"" "$published"/NamingSystem-*.json)" \
      || die "self-test: $file names no entry of the pinned HL7 Terminology"
    # The type iri-stem is a code of FHIR R5 alone, and the package is R4.
    jq --exit-status --slurp '
      def kept: {name, status, kind, date, publisher, responsible,
        ids: [.uniqueId[] | select(.type != "other" and .type != "iri-stem") | {type, value, preferred}]};
      (.[0] | kept) == (.[1] | kept)' "$file" "$entry" > /dev/null \
      || die "self-test: $file differs from $entry by more than the short name"
    if jq --exit-status --arg code "$mnemonic" 'any(.uniqueId[]; .value == $code)' "$entry" > /dev/null; then
      die "self-test: HL7 Terminology publishes '$mnemonic' now, so $file goes"
    fi
  done
}

self_test() {
  local work dir package count=0
  corrections
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' RETURN
  for dir in "$TERMINOLOGY"/*/; do
    package="$(basename "$dir")"
    [[ -f "$dir/fhir-package.json" ]] || continue
    check "$package" "$work/$package"
    count=$((count + 1))
  done
  [[ "$count" -gt 0 ]] || die "self-test: terminology/ holds no package"
  if (pack ../outside "$work/outside") > /dev/null 2>&1; then die "self-test: a path outside terminology/ is not refused"; fi
  echo "pack-values: self-test OK ($count packages)"
}

case "${1:-}" in
  --self-test) self_test ;;
  "" | -*) echo "usage: pack-values.sh <package> <out> | --self-test" >&2; exit 2 ;;
  *) [[ $# -eq 2 ]] || { echo "usage: pack-values.sh <package> <out> | --self-test" >&2; exit 2; }
     pack "$1" "$2" ;;
esac
