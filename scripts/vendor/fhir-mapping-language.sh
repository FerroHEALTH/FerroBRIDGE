#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/vendor/fhir-mapping-language.sh
#
# Vendors the FHIR R5 (5.0.0) FHIR Mapping Language texts the StructureMap
# engine (#2051, #2919) is built and tested against into
# docs/specs/fhir-mapping-language/: the mapping language page, its ANTLR
# grammar `mapping.g4`, the mapping tutorial, the StructureMap resource page
# and the licence page.
#
# Each artefact is pinned by its URL and the sha256 of its bytes
# (scripts/vendor/lib/pinned.sh); the docs/VERSIONS.md row carries the
# pin-set digest.
#
# Usage:
#   scripts/vendor/fhir-mapping-language.sh
#
# Requires: curl, shasum, awk.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

# shellcheck source=scripts/vendor/lib/corpus.sh
# shellcheck disable=SC1091 # shellcheck is not run with -x; the library is checked on its own
. "$root/scripts/vendor/lib/corpus.sh"
# shellcheck source=scripts/vendor/lib/pinned.sh
# shellcheck disable=SC1091 # shellcheck is not run with -x; the library is checked on its own
. "$root/scripts/vendor/lib/pinned.sh"

corpus_require curl shasum awk
pinned_begin

read_by="FerroHEALTH/FerroBRIDGE#2051 and #2919 (app/ferrobridge-server/src/structuremap and its tests)"

r5=https://hl7.org/fhir/R5
cc0='Creative Commons "No Rights Reserved" (CC0 1.0), as the license.html page of the release states; HL7 keeps the "FHIR" trademark, which this copy does not use as a mark'

# pin_r5 FILE SHA256
pin_r5() {
  pin commit "$1" "FHIR R5 (5.0.0)" "$r5/$1" "$2" "$cc0"
}

pin_r5 mapping-language.html e4a6e084d824f32ee878a4a0c6d53849104a05764ed69148bcf02121bb55a7ab
pin_r5 mapping.g4 495d21be477b1abe04af2253318030b631793b7c3a763163dc6837d442bea588
pin_r5 mapping-tutorial.html 8f429291612308b78650bf33a62e5a433b05d14190d86d177e10df1315a6641c
pin_r5 structuremap.html e59eb142e333c370be60c800c9d3c699259b8b5514fc1f4a864374a40a9d8950
pin_r5 license.html e9e4977e0ed98d744098540761ec1bbdcbc2baf9cd756f7791cd51b46591670e
pinned_corpus fhir-mapping-language "FHIR R5 Mapping Language" \
  "the FHIR R5 Mapping Language" \
  "The FHIR Mapping Language page (7.8), its ANTLR grammar, the mapping
tutorial, the StructureMap resource page and the licence page of HL7 FHIR
Release 5 (5.0.0), each file whole as \`hl7.org/fhir/R5\` serves it,
committed under CC0-1.0." "" "$read_by"

say "done"
