#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/vendor/ckm-hl7v2-xml.sh
#
# Vendors the published CKM archetypes of the templates for HL7 v2 messages
# (#3079, #3087, #3088), in the CKM's own XML form (ITS-XML Archetype.xsd),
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
  grep -qF 'Creative Commons Attribution-ShareAlike 4.0' "$file" ||
    die "$name does not state CC BY-SA 4.0"
  listing="$listing
- \`$name.xml\` revision $revision from <$rest/$cid/xml>, sha256 \`$(corpus_sha256 "$file")\`"
done
corpus_download "$licence" "$tmp/out/LICENSE" || die "download of the licence failed"
grep -q 'Attribution-ShareAlike 4.0 International' "$tmp/out/LICENSE" ||
  die "the licence text is not CC BY-SA 4.0"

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
- Upstream licence: Creative Commons Attribution-ShareAlike 4.0 International,
  which each archetype states in its own description; its text is
  \`LICENSE\` beside this file, from <$licence>
- Copyright: openEHR Foundation, as each archetype states
- Use: \`tools/hl7v2-templates\` writes the operational templates
  \`ferrobridge_laboratory_report\` (#3079), \`ferrobridge_document\` (#3087) and
  \`ferrobridge_vaccination\` (#3088) from them. Each is adapted from them, so it
  carries the same licence

Files:
$listing
PROV

say "$count archetypes, tree digest $got"
