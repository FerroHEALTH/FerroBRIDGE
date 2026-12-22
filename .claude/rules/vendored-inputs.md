---
paths: ["scripts/vendor/*.sh", "**/vendor/**", "docs/specs/**"]
---

<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Vendored inputs

External material enters this repository one way only: a committed fetch
script, vendored verbatim, stamped with provenance. Nine trees exist: the seven
HL7 FHIR packages under `tools/fhir-codegen/vendor/` (#72, #453), the
v2-to-FHIR guide's among them (#252, whose structure maps the generator
emits into `ferrobridge-hl7v2`, #1775), all fetched by
`scripts/vendor/fhir-packages.sh`, the
specification corpora under `docs/specs/`, one directory per corpus, fetched by
`scripts/vendor/*.sh` from the pins in `docs/VERSIONS.md` (#71; a corpus with
no commit to pin, such as the registry tarballs and FHIR R4 pages the `eehrxf`
tests read, is pinned file by file by URL and sha256 through
`scripts/vendor/lib/pinned.sh`, #1314), the three HL7
v2 message sets beside it under `crates/ferrobridge-hl7v2/vendor/` (#292, with the NIST
and AIRA sets fetched at build time beside them), the UCUM essence under
`crates/ferrobridge-fhirpath/vendor/ucum/`, embedded whole in that crate with its
licence, which forbids modified or derived copies (#459), FerroPULSE's report
envelope v2 schema and its examples under
`app/ferrobridge-server/tests/fixtures/ferropulse/` (#581), the five HL7 FHIR examples
packages fetched at build time into `tools/ferrobridge-testkit/vendor/` (#373,
#454; 680 MB unpacked, so never committed), the 37 FHIR package versions of the R4 profile
validator fetched at build time into `docs/specs/fhir-packages/` by
`scripts/vendor/profile-packages.sh` (#435; 970 MB unpacked, so never
committed), and the two build-time
trees under `tools/fhir-codegen/vendor/`: `hl7-v2ig/`, fetched by
`scripts/vendor/v2ig.sh`, and `hl7-v2-legacy/`, fetched by
`scripts/vendor/v2-legacy.sh` (#303). Neither is committed, because the
licence of HL7's content does not permit redistribution (§Licensing); only
their `PROVENANCE.md` files are tracked.

## The rule

Every external corpus (a specification's machine-readable artifacts, a mapping
schema, a test corpus, a grammar) is:

- **Fetched by a committed `scripts/vendor/*.sh` script.** Never hand-download
  into the tree, never hand-edit a vendored file, and never paste material in
  from a chat transcript. To refresh or extend a corpus, change the script,
  re-run it, and commit the result. A hand-edit of a vendored file is a defect
  to revert.
- **Vendored verbatim**, byte for byte as the publisher ships it. Reformatting,
  pretty-printing, or trimming a vendored file destroys the property that makes
  it checkable against its source.
- **Stamped with a `PROVENANCE.md`** in its own directory, recording the
  upstream source (the URL or registry), the exact version or commit pin, the
  fetch date, and the upstream licence, with the upstream `LICENSE` vendored
  alongside. A vendored tree with no provenance is unusable: nobody can tell
  what it is or whether it may be redistributed.
- **Exercised.** A vendored input is not done until something reads it: a
  codegen drift check, a schema-validation test, or a corpus test. An unread
  corpus is dead weight that rots without anyone noticing.
- **Marked in `.gitattributes`** as `linguist-vendored`, and `-text` where the
  bytes must not be line-ending normalized, so the tree matches the upstream
  archive exactly.

## Licensing

Vendored material keeps its upstream terms, and those terms are recorded in the
`PROVENANCE.md` rather than assumed. The project's own code and text are
under the Business Source License 1.1 (`CLAUDE.md` §Licence); a vendored tree
is not, and the two are never conflated. If a corpus's licence does not permit redistribution, it is
not vendored: the fetch script pulls it into an ignored directory at build time
and the repository ships none of it.

## Never commit clinical or patient data

No patient data, no identifiable health information, and no extract from a
production system belongs in this repository, in a fixture, or in a vendored
tree. Test fixtures are synthetic content invented for the test
(`testing.md`). A licence-gated code system or clinical corpus is a deployment
input, never a committed artifact, and `.gitignore` refuses its shapes so a
copy dropped into a working tree cannot be committed by accident. Widen
`.gitignore` in the same change when a genuinely new shape appears.

## A correction is a patch

A vendored file is never edited, even to fix a defect the bridge has to read
past. The correction is a zero-context patch
`docs/specs/<corpus>/patches/<issue>-<slug>.patch`, named by the
`upstream-report` issue that records the defect, with `Issue: #<issue>` and
an `Attribution:` line in its header. `scripts/vendor/apply-patches.sh`
applies the patches to a copy under the ignored `target/specs-patched/`, a
test reads that copy, and a re-vendor keeps `patches/`
(`docs/architecture.md` section 10). `scripts/checks/spec-patches.sh` holds
each patch to its issue and to the pinned text. A spec mistake is patched,
never mapped: no alias, no reader that accepts both forms.
