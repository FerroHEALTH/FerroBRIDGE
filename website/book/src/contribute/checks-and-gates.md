<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Checks and gates

CI runs in two tiers. The first covers the workflow files, the shell scripts,
the Dockerfiles and the committed guards. The second is the Rust set. One
`conclusion` job reads every result and is the single required status check
on `main`.

<!-- toc -->

## Tier 1: workflows, shell and guards

| Check | Command | What it protects |
|---|---|---|
| Workflow security | `zizmor --min-severity=low .github/` | every `uses:` pinned to a commit SHA, no credential-persisting checkout, no context spliced into a shell, and the Dependabot cooldown window |
| Workflow correctness | `actionlint` | expressions that cannot evaluate, a `needs:` naming no job, unknown runner labels |
| Shell | `shellcheck --severity=style` over every tracked shell program | shellcheck's lowest floor, so every finding gates |
| Containers | `hadolint` over every tracked Dockerfile (`docker/Dockerfile`, `docker/console/Dockerfile`) | container-recipe defects |
| Comment style | `scripts/checks/comment-style.sh --all` | line comments only, `// TODO(#NNNN):` naming its issue, `// NOTE:` as a citation plus one sentence |
| Version drift | `scripts/checks/versions.sh` | every file that repeats a pin agrees with `docs/VERSIONS.md`, and no first-party file claims a licence other than BUSL-1.1 |
| Favicon sync | `scripts/checks/favicon-sync.sh` | the book theme favicons stay byte-identical to the brand mark they are copies of |
| Usage report off in tests | `scripts/checks/usage-report-off.sh` | every launcher of the server in a script, a workflow or a Rust test sets `FERROBRIDGE__USAGE_REPORT__ENABLED=false`, so a CI runner never counts as an installation |
| The book | `mdbook build website/book` | a page that does not build fails the pull request |

Run the same commands locally before you push. A finding costs a local run
rather than a CI round trip.

## Tier 2: the Rust set

`cargo fmt --all --check`, `cargo clippy --workspace --all-targets
--all-features -- -D warnings`, `cargo nextest run --workspace --locked` with
`cargo test --doc --locked` (CI runs both one package at a time through
`cargo hack`, so the generated giants never compile side by side on the
hosted runner), `cargo doc` under `RUSTDOCFLAGS=-D warnings`,
`cargo deny check`, an MSRV check, and dependency review on pull requests.
Every cargo lane runs `--locked`, so CI fails on lockfile drift rather than on
registry drift.

## The end-to-end lane, and running it locally

One more job, `e2e`, starts real servers in containers: a PostgreSQL for the
OMOP CDM catalogue test and the reference openEHR CDR with its own database for
the ITS-REST client test. It is gated on the environment variable
`FERROBRIDGE_E2E`, and every container-backed test returns without touching
Docker unless that variable is `1`, so your ordinary test run stays offline.
To run the lane yourself, start Docker and set the variable:

```bash
FERROBRIDGE_E2E=1 cargo nextest run --locked -p omop-cdm -p ferrobridge-server -p ferrobridge-term -p ferrobridge-testkit
```

The first run pulls the images, which are pinned by digest in
`docs/VERSIONS.md`; later runs start in a few seconds. Each test owns its
containers and stops them when it ends.

## The conformance pass lists

Neither FHIRconnect nor OMOCL has an external conformance suite, so the corpus
tests are the instrument. `scripts/checks/conformance.sh` runs the corpus
tests its table names and reads the results the `fhir-validator` job (the
MyHealth@EU corpora) and the test job (the EEHRxF draft corpora and the
Xt-EHR crosswalk) write; its usage line lists them all.
Each keeps a committed pass list under `conformance/<corpus>/pass-list.txt`: one passing
case id per line, then a `total` line with the corpus size, and, beside it,
`upstream.tsv` when an open `upstream-report` issue holds a failing case. The HL7 v2
messages count twice: the vendored sets are the `hl7v2` corpus and the sets
fetched at build time the `hl7v2-smoke` corpus. HL7's examples package of each
FHIR version is fetched at build time too, and six corpora read it: one per
version through the `fhir-types` model (`fhir-stu3`, `fhir-r4`, `fhir-r4b`,
`fhir-r5`, `fhir-r6`) and the R4 package through the facade (`fhir-r4-facade`). HL7's FHIRPath test suite for R4 counts twice: the tests that call a function FHIRPath 3.0.0 adds as STU are the `fhirpath-r4-stu3` corpus, run with the evaluator's opt-in, and every other test is the `fhirpath-r4` corpus, run as N1 2.0.0. The R4 profile validator is held to the HL7 FHIR Validator 7.0.8 on a synthetic corpus as `validator-agreement`. The FHIR to OMOP route is held to the reference test suite its guide points to as `fhir-omop-suite`, at the commit the badge names.

| Corpus | A case passes when |
|---|---|
| FHIRconnect mapping library | the file parses; it validates against the published schemas (`modules/ROOT/attachments/`, `schema/schema.adoc`) or is in the pinned rejection set; it validates against FerroBRIDGE's strict schemas; it loads into the library set with no refusal naming it; and a program the suites compile against a template carrying its archetype reaches it (`types-of-mapping-files/context-mappings.adoc`) |
| OMOCL mapping library | the file parses, validates against the authored schema, passes the rules of one file, and loads into the library set with every `Include` resolved |
| FHIR to OMOP reference suite | the assertion of the suite holds on the row `etl fhir` makes of the suite's own R4 input, with the testkit's synthetic vocabulary. The four assertions on `MedicationRequest`, for which the guide has no map, are left out; one that contradicts the guide is held by an `upstream-report` issue |
| FHIR round-trip laws | `PutGet` and `GetPut` both run on the chain and each declares exactly the set its reviewed snapshot pins |
| FHIRconnect REST API | the wire contract reads every `in` parameter and part the FSH operation definition declares, and the operation answers only the `out` parameters it declares, each `min = 1` one present (`rest-api.adoc`) |
| HL7 v2 message corpora, HL7 v2 smoke corpora | the message is framed, decoded and parsed with no refusal, and the Bundle the map writes decodes as R4 and opens with its `MessageHeader` (`bdl-12`); an acknowledgment passes when it parses |
| FHIR STU3, FHIR R4, FHIR R4B, FHIR R5, FHIR R6 | the example decodes through the strict JSON codec of its version, re-encodes to the same document, and goes through the XML codec and back unchanged, compared as the lexical document model (members by name, numbers in their written text); a refusal or the first difference is the failure reason |
| FHIRPath R4 test suite, N1 and 3.0.0 STU functions | for a test expecting the expression refused (`invalid`), the expression fails to parse, fails the static check against the input's resource type, or fails to evaluate; for any other test, the evaluation answers the expected outputs, in order unless the test says `ordered="false"` (HL7 `tests-fhir-r4.xml`; FHIRPath N1, and the functions FHIRPath 3.0.0 adds as STU for `fhirpath-r4-stu3`) |
| R4 profile validator, agreement with the HL7 FHIR Validator | the error and fatal findings of `ferrobridge-validator` on the synthetic case equal those the HL7 FHIR Validator 7.0.8 recorded for it, each compared as its location and its rule (an invariant key, a slice a slice cardinality names); a disagreement the owning test adjudicates against the specification is listed as failing with the adjudication as its reason. `scripts/vendor/hl7-validator-agreement.sh` regenerates the recorded outcomes |
| FHIR R4 facade | for each context that maps the example's type (the suite's and the KDS diagnosis project), the create answers `201` and the read `200`; the read decodes as an R4 instance; no element the example carries comes back with another value (`PutGet`); and a second create and read of the answer gives it back unchanged. The identity, `meta` and the subject are the facade's and leave the comparison. An example of a type no context maps is counted by type under `set_aside` in the result file, never a case |
| Xt-EHR models 1.0.0 crosswalk, EEHRxF draft 2026-11-23 | the annex element of the draft EEHRxF implementing act is resolved: it sits in the Xt-EHR models 1.0.0 under the same name and cardinality (the `same` verdict of `crates/eehrxf/src/draft/annexes.tsv`), or it differs and the component records where it goes, following the draft (the category crosswalk, the draft corpus's path table, or for Annex III Table 1 the `DocumentReference` table). A divergence with no recorded decision fails with its verdict as the reason. The `differ` line counts every divergence, named on `conformance/README.md`. The CI test job measures it with every `eehrxf` feature on |
| EEHRxF draft 2026-11-23, one corpus per priority category | a document the eehrxf suites emitted holds an annex element its HL7 Europe profile carries: the element is followed through the draft crosswalk to the Xt-EHR models and through the category crosswalk to its profile element, and fails as missing when the annex requires it under required parents and the document holds none, or as wrong in cardinality when the annex allows one under single parents and the document holds more. An element the crosswalks follow to no profile element is unmapped, counted apart and named on `conformance/README.md`. The CI test job measures these after the eehrxf suites have written their documents (`EEHRXF_DRAFT_CORPUS_DIR`) |

A case the list records that no longer passes fails the corpus test itself, so
a regression fails CI. When your change makes a case pass, or the corpus
changes size, the `conformance` job fails until you record it:

```bash
scripts/checks/conformance.sh --update
```

Commit the rewritten lists and badges with the change. Without a flag the
script compares and reports without failing on new passes; `--check` is what
CI runs. When your change moves one corpus, name it after the flag
(`scripts/checks/conformance.sh --update fhir-r4b`): the script runs that
corpus's test alone and rewrites only its list, its badge and the README
block. Naming either HL7 v2 corpus also runs the other one, because the family
and version badges count both. It needs `cargo-nextest` and `jq`. Never edit a list by hand, and
never remove a case from one to make CI green. After a change to how a badge
or the page is drawn, `scripts/checks/conformance.sh --render` rewrites every
corpus badge, `conformance/README.md` and the README block from the committed
lists and upstream rows, running no test; it keeps the HL7 v2 family and
version badges, which only a measured run counts.

### The badges and the README block

The script writes one shields.io endpoint badge per file under
`conformance/badges/`. A badge's message is the passing and the total count
(`68/120`), at most with one word for what it counts (`78/80 valid`), and its
colour follows the count: brightgreen when every case passes, yellowgreen
when every case that does not pass is held upstream (below), yellow when
some pass, red when none do. A badge stays short: the script fails a label
past 30 characters or a message past 20 in every mode, the static badges of
the README included. Everything else a
count holds is on `conformance/README.md`, the page every corpus badge links
to, which the script renders from the same lists and rows and `--check`
holds to them.

A failing case that an open `upstream-report` issue holds (the corpus, guide
or tool contradicts its own specification) stays in the total, as
`5295/5309`, and the page names the count and its issues. That badge is
yellowgreen when every other case passes, and green only once the upstream
fix lands and every case passes. Each one is a row of `conformance/<corpus>/upstream.tsv`, a
`case<TAB>issue` header and then the case id and the issue number,
tab-separated:

```text
case	issue
Questionnaire-qs1	632
```

`conformance.sh` refuses a malformed row, a case named twice and a case the
corpus does not hold. A held case that passes fails `--check`, and `--update`
drops its row. `scripts/checks/upstream-rows.sh` asks the tracker for every
issue a row names and fails when one is closed or carries no `upstream-report`
label; it runs in the CI `todo-issues` job. When an upstream issue closes,
remove its rows: the cases then count as plain failures again. The page
names an unmapped count (`8 unmapped`) the same way, and the count of codes
outside an `extensible` MyHealth@EU binding that a review found no concept
of the value set for (`4 extensible misses reviewed`): FHIR R4
terminologies §4.1.5.3 admits such a code, so the case passes, and each one
is a row of `conformance/myhealth-eu-mvc/extensible-reviewed.tsv` with its
reason.

- `<corpus>.json`: one per corpus, counted from its pass list.
- `hl7v2-family-<family>.json`: one per HL7 v2 message family with at least
  one case in either HL7 v2 corpus, ordered by family code, labelled with the
  family and counted over both corpora. A family the face maps none of shows
  red with its passing count at zero. The corpus
  test records each case's family, MSH-9.1 or else the code before `_` in
  MSH-9.3, in the result file.
- `hl7v2-version-<version>.json`: one per MSH-12 version a case of either HL7
  v2 corpus declares, labelled `v2.5.1` and so on.

The script also generates the README block between `<!-- badges:begin -->`
and `<!-- badges:end -->` from those files, in a fixed order, so never edit
it by hand: the build badges, a blank line, then one row per standard
(FHIRconnect 1.0.0 with the mapping library and the REST API, OMOCL
1.0.0, FHIR with the four model corpora, the round-trip laws and the R4
facade, and HL7 v2 with its two corpora, its
family badges and its version badges). Every badge links to its pass list,
and the family and version badges link to the `hl7v2` list. `--update`
rewrites the block and removes a family or version badge no case counts any
more; `--check` fails when a badge file or the block disagrees with what
`--update` would write.

## Vendored inputs and the build-time fetch

Every external corpus enters through a committed script under
`scripts/vendor/`, which reads its pin from `docs/VERSIONS.md` and writes a
`PROVENANCE.md` beside what it fetches. The HL7 FHIR packages, the v2-to-FHIR
implementation guide among them, go to `tools/fhir-codegen/vendor/<package>/`
through `scripts/vendor/fhir-packages.sh`, and the specification corpora go to
`docs/specs/`. `scripts/checks/versions.sh` reads every provenance file back
against its pin.

The FHIR examples packages are CC0, but at about 600 MB unpacked they would
more than double the committed FHIR packages, so
`scripts/vendor/fhir-packages.sh --build-time` fetches them into
`tools/ferrobridge-testkit/vendor/<package>/package/`, which `.gitignore`
refuses except for each committed `PROVENANCE.md`. The script checks the file
count and tree digest the pin records, keeps a tree already at both, and
`--cache-key` names the key CI restores them under. Run it before the FHIR
corpus tests; without the packages those tests say they skipped.

The FHIR profile packages the R4 profile validator reads (the HL7 Europe
guides and their dependency closure) are fetched the same way, by
`scripts/vendor/profile-packages.sh`, into
`docs/specs/fhir-packages/<package>#<version>/package/`. Run it before the
`eehrxf`, `ferrobridge-validator` and `fhirconnect` tests;
`scripts/checks/fast.sh` runs it for you when your change reaches one of them.
Without the packages every `eehrxf` test that validates a document fails and
names the script, so a run cannot pass without validating anything. To run the
rest of the suite locally without them, set `FERROBRIDGE_SKIP_PROFILE_PACKAGES=1`;
those tests then return early. CI ignores the variable.

```bash
scripts/vendor/profile-packages.sh
cargo nextest run --locked -p eehrxf --all-features
```

The HL7 v2 definitions are the one input whose terms do not permit
redistribution, so they are never committed. `scripts/vendor/v2ig.sh` fetches
them at build time into `tools/fhir-codegen/vendor/hl7-v2ig/`, which
`.gitignore` refuses except for its committed `PROVENANCE.md`. The script
checks the file count and tree digest the pin records on every run. Run it
before the codegen drift check, as the `codegen-drift` job does:

```bash
scripts/vendor/v2ig.sh
cargo run --locked -p fhir-codegen -- emit --check
```

To move the pin, change the commit in `docs/VERSIONS.md`, run
`scripts/vendor/v2ig.sh --stamp`, and copy the file count and digest it prints
into the same row.

## The sqlx query metadata

`omop-cdm` checks its SQL at compile time from the metadata committed under
`crates/omop-cdm/.sqlx/`, and the `sqlx-offline` job fails when that metadata
is stale. After you change a query in `omop-cdm`, start Docker, install
`sqlx-cli` at the version `docs/VERSIONS.md` pins, and regenerate:

```bash
scripts/checks/sqlx-offline.sh
```

Commit the rewritten `.sqlx/` files with the query change. With
`DATABASE_URL` set in your environment the `sqlx` macros connect to that
database instead of reading the metadata, so leave it unset for an ordinary
build.

## Workflow security rules

Every workflow follows the same four rules, and the analysers above check them:

- Every `uses:` is pinned to a full commit SHA with a trailing version comment.
- `permissions: {}` at workflow level, with the minimum granted per job.
- `persist-credentials: false` on every checkout that does not push with git.
- No `${{ }}` interpolation inside a `run:` block; context travels through
  `env:`.

## Advisory analysers

CodeQL scans the workflow files, because a workflow that holds a token is code.
SonarQube Cloud runs a multi-language sweep over shell, YAML, and JSON. OpenSSF
Scorecard scores the repository's security posture. All three are advisory:
they gate no merge, and a finding never outranks a specification citation or a
project rule. A wrong finding is recorded on the tracker, never suppressed.

## Building this book

```console
$ cargo install mdbook mdbook-toc mdbook-mermaid
$ mdbook serve website/book
```

Use the versions pinned in `docs/VERSIONS.md`, which are the ones CI installs.
The site as GitHub Pages serves it, the landing page at the root and the book
under `/docs/`, is assembled by `scripts/site/assemble.sh _site`.
