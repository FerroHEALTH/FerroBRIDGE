#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/vendor/fhir-to-omop-suite.sh
#
# Vendors the R4 part of the reference tooling the HL7 FHIR to OMOP guide
# points to into docs/specs/fhir-to-omop-suite/
# (.claude/rules/vendored-inputs.md): the test file that holds the R4 inputs
# and what each transform has to write, the R4 sample fixtures, the licence
# and the third-party notices. The `fhir-omop-suite` corpus test of
# app/ferrobridge-server reads the inputs from these files (issue #2960).
#
# The guide gives the suite no version, so the "HL7 FHIR to OMOP reference
# test suite" row of docs/VERSIONS.md pins a commit.
#
# Usage:
#   scripts/vendor/fhir-to-omop-suite.sh
#
# Requires: curl, tar, shasum, jq.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

# shellcheck source=scripts/vendor/lib/corpus.sh
# shellcheck disable=SC1091 # shellcheck is not run with -x; the library is checked on its own
. "$root/scripts/vendor/lib/corpus.sh"

corpus_require curl tar shasum jq

dest="docs/specs/fhir-to-omop-suite"
paths=(
  "LICENSE"
  "NOTICES.md"
  "tests/test_r4_fml_transforms.py"
  "sample_fixtures_r4"
)

pin="$(corpus_pin_cell "HL7 FHIR to OMOP reference test suite")"
repo="$(corpus_pin_repo "$pin")"
commit="$(corpus_pin_commit "$pin")"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

say "$repo at $commit"
tree_root="$(corpus_fetch "$repo" "$commit" "$tmp")"

grep -q "Apache License" "$tree_root/LICENSE" ||
  die "LICENSE is no longer the Apache License; read the new terms before vendoring"

corpus_clear "$dest"
corpus_take "$tree_root" "$dest" "${paths[@]}"

files="$(corpus_file_count "$dest")"
digest="$(corpus_tree_digest "$dest")"
fetched="$(corpus_fetched)"

cat > "$dest/PROVENANCE.md" << PROV
<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the reference test suite of the HL7 FHIR to OMOP guide

Vendored verbatim by \`scripts/vendor/fhir-to-omop-suite.sh\`
(.claude/rules/vendored-inputs.md). Never edit a file here: change the pin in
docs/VERSIONS.md and re-run the script.

- Source: <https://github.com/$repo>
- Pin: commit \`$commit\`
- Fetched: $fetched
- Upstream licence: \`Apache-2.0\`, the repository's \`LICENSE\` file, vendored
  beside this file
- Layout: the upstream paths, unchanged
- Files: $files
- Tree digest (sha256 over the sorted per-file \`sha256  path\` listing,
  \`PROVENANCE.md\` excluded): \`$digest\`

## What is here

The guide (\`hl7.fhir.uv.omop\` 2.0.0) requires a transformation engine to pass
the reference test suite it publishes (§f2o-120). Its page "Technical
Artifacts" points to the working group's reference tooling at
<https://github.com/croeder-fhir-to-omop>, links no other suite and gives this
one no version, so the commit is the version FerroBRIDGE names.

\`tests/test_r4_fml_transforms.py\` holds the R4 inputs and the assertions.
FerroBRIDGE never runs it: the corpus test reads the inputs and the names of
the assertions from the file, and states each expectation in Rust. The R5
half of the repository and its scripts are left out.

## Terms of the codes

\`NOTICES.md\` names the terminologies the inputs take codes from. The files
hold single codes with their display text, as the FHIR examples do, and no
part of a code system's hierarchy or release:

- LOINC: "Use of LOINC content is free" with the notice kept, which
  \`NOTICES.md\` carries.
- SNOMED CT: use needs a licence from SNOMED International or a national
  member. A reader outside a member country arranges their own.
- RxNorm, CVX, UCUM and the HL7 code systems: the terms \`NOTICES.md\` states.

No resource here is patient data: the authors wrote them for the tests.
PROV

say "$files files, tree digest $digest"
say "done"
