#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/vendor/ckm-hl7v2-xml.sh
#
# Vendors the published CKM archetypes of the templates for HL7 v2 messages
# (#3079, #3086, #3087, #3088), in the CKM's own XML form (ITS-XML Archetype.xsd),
# into crates/eehrxf/templates/ckm/hl7v2-xml/
# (.claude/rules/vendored-inputs.md). The OPT 1.4 writer of openehr-its reads
# this form; tools/hl7v2-templates writes the templates from it.
#
# The CKM serves the current revision of an archetype and no older one, so the
# pin is the revision of each archetype below with the tree digest the
# "CKM archetypes of the HL7 v2 templates (XML)" row of docs/VERSIONS.md records. A
# published change fails the fetch, and the pin moves on purpose.
#
# Usage:
#   scripts/vendor/ckm-hl7v2-xml.sh
#
# Requires: curl, shasum, awk.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

# shellcheck source=scripts/vendor/lib/corpus.sh
# shellcheck disable=SC1091 # shellcheck is not run with -x; the library is checked on its own
. "$root/scripts/vendor/lib/corpus.sh"

corpus_require curl shasum awk

item="CKM archetypes of the HL7 v2 templates (XML)"
dest="crates/eehrxf/templates/ckm/hl7v2-xml"
rest="https://ckm.openehr.org/ckm/rest/v1/archetypes"
licence="https://creativecommons.org/licenses/by-sa/4.0/legalcode.txt"
# reason_for_encounter states the 3.0 licence, whose section 4(b) lets an adaptation
# take a later version, so a template of it is under 4.0 as the others are.
licence3="https://creativecommons.org/licenses/by-sa/3.0/legalcode.txt"
# CKM id, archetype id, revision.
archetypes=(
  "1013.1.1324 openEHR-EHR-COMPOSITION.report-result.v1 1.1.0"
  "1013.1.2191 openEHR-EHR-OBSERVATION.laboratory_test_result.v1 1.2.8"
  "1013.1.2881 openEHR-EHR-CLUSTER.laboratory_test_analyte.v1 1.2.3"
  "1013.1.331 openEHR-EHR-CLUSTER.specimen.v1 1.1.3"
  "1013.1.17 openEHR-EHR-CLUSTER.device.v1 1.1.6"
  "1013.1.1800 openEHR-EHR-CLUSTER.media_file.v1 1.0.6"
  "1013.1.677 openEHR-EHR-COMPOSITION.report.v1 1.3.1"
  "1013.1.123 openEHR-EHR-ACTION.medication.v1 1.6.0"
  "1013.1.5947 openEHR-EHR-CLUSTER.medication.v2 2.0.6"
  "1013.1.5948 openEHR-EHR-CLUSTER.dosage.v2 2.0.3"
  "1013.1.120 openEHR-EHR-COMPOSITION.encounter.v1 1.0.12"
  "1013.1.290 openEHR-EHR-EVALUATION.reason_for_encounter.v1 1.0.3"
  "1013.1.5605 openEHR-EHR-EVALUATION.death_summary.v1 1.0.0"
  "1013.1.371 openEHR-EHR-CLUSTER.organisation.v1 1.0.4"
  "1013.1.273 openEHR-EHR-CLUSTER.address.v1 1.1.3"
)

pin="$(corpus_pin_cell "$item")"
want="$(corpus_pin_field digest "$pin")"
grep -qE '^[0-9a-f]{64}$' <<< "$want" || die "the pin '$pin' names no pin-set digest"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/out"
listing=""
for row in "${archetypes[@]}"; do
  read -r cid name revision <<< "$row"
  file="$tmp/out/$name.xml"
  corpus_download "$rest/$cid/xml" "$file" || die "download of $name failed"
  grep -qF "<value>$name</value>" "$file" || die "$cid is not $name"
  grep -qF "id=\"revision\">$revision<" "$file" ||
    die "$name is no longer at revision $revision"
  case "$name" in
    openEHR-EHR-EVALUATION.reason_for_encounter.v1) version=3.0 ;;
    *) version=4.0 ;;
  esac
  grep -qF "Creative Commons Attribution-ShareAlike $version" "$file" ||
    die "$name does not state CC BY-SA $version"
  listing="$listing
- \`$name.xml\` revision $revision, CC BY-SA $version, from <$rest/$cid/xml>, sha256 \`$(corpus_sha256 "$file")\`"
done
corpus_download "$licence" "$tmp/out/LICENSE" || die "download of the licence failed"
grep -q 'Attribution-ShareAlike 4.0 International' "$tmp/out/LICENSE" ||
  die "the licence text is not CC BY-SA 4.0"
corpus_download "$licence3" "$tmp/out/LICENSE-CC-BY-SA-3.0" || die "download of the 3.0 licence failed"
grep -q 'ShareAlike 3.0' "$tmp/out/LICENSE-CC-BY-SA-3.0" || die "the licence text is not CC BY-SA 3.0"

got="$(corpus_tree_digest "$tmp/out")"
[ "$got" = "$want" ] || die "the archetypes hash to $got, the pin records $want"

rm -rf "$dest"
mkdir -p "$(dirname "$dest")"
mv "$tmp/out" "$dest"
fetched="$(corpus_fetched)"
count="${#archetypes[@]}"

cat > "$dest/PROVENANCE.md" << PROV
<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the CKM archetypes of the HL7 v2 templates in XML

$count published archetypes of the international openEHR Clinical Knowledge
Manager, each in the CKM's own XML form, vendored verbatim by
\`scripts/vendor/ckm-hl7v2-xml.sh\` (.claude/rules/vendored-inputs.md).
Never edit a file here: change the revisions in the script and the pin in
docs/VERSIONS.md, and re-run the script.

- Source: <$rest>, the CKM's REST interface
- Pin: the revision of each archetype below; the CKM serves only the current one
- Tree digest (sha256 over the sorted per-file \`sha256  path\` listing,
  \`PROVENANCE.md\` excluded): \`$got\`
- Fetched: $fetched
- Upstream licence: Creative Commons Attribution-ShareAlike, 4.0 International or
  3.0 as each archetype states in its own description and the list below repeats;
  the texts are \`LICENSE\` (4.0, from <$licence>) and
  \`LICENSE-CC-BY-SA-3.0\` (from <$licence3>)
  beside this file
- Copyright: openEHR Foundation, as each archetype states
- Use: \`tools/hl7v2-templates\` writes the operational templates of
  laboratory reports (#3079), visits (#3086, #3138), documents (#3087) and vaccinations
  (#3088) from them. Each is adapted from them and is under the 4.0 licence,
  which section 4(b) of the 3.0 licence admits

Files:
$listing
PROV

say "$count archetypes, tree digest $got"
