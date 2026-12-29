<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# CI: the two tiers and the one required check

No specification governs this; it is FerroBRIDGE's own design, grounded in the
OWASP GitHub Actions Security Cheat Sheet, OpenSSF Scorecard, and the zizmor
audit set. The enforceable discipline is `.claude/rules/ci-cd.md`, which this
document does not repeat. What follows is the design of
`.github/workflows/ci.yml` and the reason it is shaped this way. The release
lane is three files of its own and is documented in `docs/release.md`; what it
shares with this one is the pinning discipline and the tool pins below.

## The problem

The repository is in its design phase. There is no Cargo workspace, so a
conventional CI workflow would have nothing to run, and a workflow added later
would arrive after the files it is meant to guard. The workflows themselves
hold tokens, and the shell scripts under `scripts/` are the tracker helpers and
the committed guards, so both are live code from day one and both need a gate.

## The two tiers

`ci.yml` splits on whether a check needs Rust.

**Tier 1 runs today, on a tree with no code.**

| Job | Runs |
|---|---|
| `zizmor` | `zizmor --min-severity=low .github/`, with `GH_TOKEN` so the online audits (`impostor-commit`) work |
| `actionlint` | the official digest-pinned image, with `SHELLCHECK_OPTS='-e SC2016'` |
| `shellcheck` | `--severity=style` over every tracked `*.sh` and every tracked extensionless file with a shell shebang |
| `hadolint` | every tracked Dockerfile under `.hadolint.yaml` (`failure-threshold: warning`) |
| `container-config` | `docker compose --profile console config` and the same over every profile and with the Caddy overlay, with empty secret files, then `docker buildx build --check` and a one-platform build with no output of `docker/console/Dockerfile` over placeholder files at the staged paths |
| `comment-style` | `scripts/checks/comment-style.sh --all` |
| `versions` | `scripts/checks/versions.sh`, and `scripts/checks/changelog-released.sh`: every released `CHANGELOG.md` section from 0.0.9 on reads as it does at its tag; the changelog structure, the `--self-test`, `--check` and `--check-preview` of `scripts/release/changelog.sh` (every fragment under `changelog.d/` well formed, and the structure and Security rules over `[Unreleased]` with the fragments folded in) |
| `profile-packages` | `scripts/vendor/profile-packages.sh` over a cache keyed on `--cache-key` (the profile packages fetched at build time and never committed, each checked at its pinned count and digest), then `--self-test` and `--check`: every `PROVENANCE.md` against its pin, no unpinned tree, and every `dependencies` entry of every fetched `package.json` pinned too. It is the one job that fetches on a cache miss; `test`, `conformance`, `e2e` and `fhir-validator` need it, restore its entry with `fail-on-cache-miss` and check each tree's count and digest without a request. A registry `429` or `503` is retried after the delay its `Retry-After` names, at most 120 seconds |
| `favicon-sync` | `scripts/checks/favicon-sync.sh` |
| `usage-report-off` | `scripts/checks/usage-report-off.sh --self-test`, then the guard itself: every launcher of the server in a script, a workflow or a Rust test switches the usage report off |
| `todo-issues` | `scripts/checks/todo-issues.sh` with the job token at `issues: read`: every `TODO(#N)` names an open issue |
| `file-length` | `scripts/checks/file-length.sh`: a hand-written Rust file stays at most 1000 lines, after its `--self-test`; a listed breach may shrink and never grow |
| `duplication` | the pinned jscpd image pulled once with a bounded retry (`scripts/checks/duplication.sh --pull`), then `scripts/checks/duplication.sh --self-test`, then the guard: jscpd from its pinned image over the hand-written Rust, the duplicated lines held to `scripts/checks/duplication.count`; a rise fails and names both places of each new block, a fall passes with a note (#1359) |
| `forwarders` | `scripts/checks/forwarders.sh --self-test`, then the guard: `tools/forwarders` lists the functions whose whole body forwards to one other call, held to `scripts/checks/forwarders.count`; a rise fails and names each new forwarder with its target, a fall passes with a note (#1414) |
| `changelog-guard` | `scripts/checks/changelog-guard.sh --self-test`, then the guard on a pull request: a change to `app/`, `crates/`, `docker/`, `compose.yaml` or the root Cargo manifests adds a fragment under `changelog.d/` unless it carries `no-changelog`, and no change writes under `[Unreleased]` |
| `exec-bits` | `scripts/checks/exec-bits.sh --self-test`, then the guard: every script under `scripts/` that a workflow, a composite action or a book command block runs directly, with no `bash` in front, is mode `100755` in the index (`git ls-files -s`) (#1833) |
| `tracker-helpers` | the `--self-test` of `scripts/gh/fields.sh`, `labels.sh` and `migrate-fields.sh` and of `scripts/checks/queue-entries-green.sh`, each driven against a stub `gh` on `PATH`, and of `scripts/deploy-probe.sh` against a stub `curl` |
| `queue-entries-green` | in a merge group only, `scripts/checks/queue-entries-green.sh` with the job token at `contents: read` and `checks: read`: every pull request of the group (the one its head ref names and each whose squash commit lies between the base and the group head) has a passed `conclusion` on its exact head commit (#2918) |

`hadolint` runs against the two tracked recipes, `docker/Dockerfile` (#22)
and `docker/console/Dockerfile` (#603), whose digest-pinned `FROM` lines the
`versions` job checks against the one `docs/VERSIONS.md` row in the same
tier. `versions` still skips the checks
whose subject file is absent, reporting each skip with its reason, so it gains
teeth as files appear.

`favicon-sync` covers a duplication the other guards cannot see. The book's
mdBook theme reads its favicon from `website/book/theme/favicon.svg` and
`favicon.png`, which are copies of `assets/brand/favicon.svg` and its 32-pixel
raster. The mark therefore exists twice, the regeneration block in
`assets/brand/README.md` writes both, and nothing checked that someone had run
it. The guard compares each copy with its source byte for byte and names the
file that differs (#52).

**Tier 2 is written now and gated off.** A `detect` job checks out and looks
for a root `Cargo.toml`, publishing a boolean output. Every Rust job carries
`needs: detect` and `if: needs.detect.outputs.cargo == 'true'`: rustfmt,
clippy at `-D warnings`, nextest plus doctests, rustdoc at `-D warnings`,
`cargo deny check`, MSRV through `cargo hack check --rust-version`, and
`dependency-review-action` on pull requests. Each lane mirrors the local
command in `.claude/rules/ci-cd.md` verbatim. The workspace pull request
therefore changes nothing in CI; the lanes activate by themselves.

## Lanes that run only when their inputs change

A pull request runs a Rust lane only when the change reaches what that lane
reads. The `detect` job computes the reach with
`scripts/checks/affected.sh`, from GitHub's merge commit (`HEAD^1..HEAD`), and
publishes it as job outputs. A merge-group run measures the reach of the
whole group, from where it forked from the base branch (`git merge-base`) to
the group head: the queue's `base_sha` is the head of the entry ahead, and
GitHub merges every entry of a group once its last entry passes, so a diff
from it would check only the last entry (#2740). A base that does not
resolve selects every package. The crate-version guard and
cargo-semver-checks still read the queue base, for the reason their section
gives. A push to `main` and a dispatch pass `--all`
and run every lane over every package, so `main` is always verified in
full; to run everything on a pull request, dispatch the workflow on its
branch.

A changed path reaches packages in one of these ways:

| Path | Reaches |
|---|---|
| a file under a member's directory (`crates/*`, `app/*`, `tools/*`) | that member, every member whose Rust source names that directory in a string literal (`"tools/fhir-codegen/vendor"`, `"../../crates/omop-cdm"`, or a sibling of the reader's top directory one `../` step away, `"../fhirconnect/tests"`), then their normal and build dependants transitively, then the dev-dependants of all of those. A literal that goes on into one folder of the directory (`crates/eehrxf/templates/x.opt`) reads that folder alone, and `fhir-codegen` reads `src/map/generated/` of `ferrobridge-hl7v2` alone, the maps it writes there |
| a file under a member's `tests/` or `benches/` | that member and the readers of the file, and no dependant: no library holds a test (#3350). A reader that names a path only in its own tests is reached the same way. An example counts as a source, since other lanes build one |
| the root `Cargo.toml` | a line that is a member's own `[workspace.dependencies]` entry reaches that member; any other line (a third-party requirement, a profile, a lint) reaches everything |
| `Cargo.lock` | a moved entry without a `source` (a member's version) reaches that member; a moved third-party entry reaches everything |
| `conformance/<corpus>/**` and that corpus's badge under `conformance/badges/` | the tests of the one package that measures the corpus (read from the corpus table in `conformance.sh`); the HL7 v2 family and version badges count as the `hl7v2` corpus |
| `scripts/checks/conformance.sh`, `README.md`, a `conformance/` path no corpus names | the packages `conformance.sh` runs |
| `docs/VERSIONS.md` | `ferrobridge-testkit`, and through it every member testing with it (`matrix_pin`) |
| `docs/architecture.md` | the testkit's own tests |
| `perf/**`, `scripts/perf/**`, `.github/workflows/perf.yml`, `.github/actions/perf-attempt/**` | `ferrobridge-server` (the performance gate measures its release build) |
| `scripts/checks/sqlx-offline.sh` | `omop-cdm` |
| `.claude/rules/console-ui.md`, `website/book/src/operate/operator-console.md` | `ferrobridge-console` (the rule holds what its pages and screens keep, and the console's book test loads every configuration block of its page) |
| `.github/workflows/ci.yml`, `.github/actions/setup-rust/**`, `scripts/checks/affected.sh`, `scripts/checks/fast.sh`, `scripts/checks/featured.sh` | everything |
| the rest of `.github/`, the rest of `.claude/`, the rest of `website/`, `assets/`, `docker/`, `fuzz/`, `scripts/gh/`, the rest of `scripts/release/`, `docs/ci-cd.md`, `docs/release.md`, the root community files, and the guard scripts tier 1 runs | nothing |
| anything else (`docs/specs/**`, `scripts/vendor/**`, `rust-toolchain.toml`, `rustfmt.toml`, `clippy.toml`, `deny.toml`, a new root file) | everything |

The last row is the default, so a new input runs every lane until someone
maps it. Each lane then reads one output:

| Lane | Runs when |
|---|---|
| `clippy`, `test`, `msrv` | any package is reached; each runs the reached packages only, in shards |
| `rustdoc` | the change builds a package anew (`built`): more than tests changed |
| `publish-dry-run` | the change builds a published crate anew |
| `public dependencies` | the change builds a published crate anew; it builds the rustdoc JSON of the reached published crates with every feature and holds each crate's `public-dependencies` declaration to the third-party crates its API names (`scripts/checks/public-surface.sh`, #1851) |
| `clippy-fhir-types`, `fhir-types-features` | `fhir-types` is reached |
| `codegen-drift`, `codegen-emit-tests` | `fhir-codegen` is reached (its sources, its vendored packages, `fhir-types` or `hl7v2-types`) |
| `omop-cdm-codegen-drift` | `omop-cdm-codegen` is reached (its sources or `omop-cdm`) |
| `sqlx-offline` | `omop-cdm` is reached |
| `console` | `ferrobridge-console` is reached: the Node lane (Vite Plus lint and format, the type check, the bundle, `npm audit`) and the Playwright screens of every page on a desktop and a phone, each held to WCAG 2.2 AA by axe, against the console over invented data; the `console-screens` artifact holds the captures. Then the quickstart behind Caddy (`scripts/quickstart/caddy.sh`): the console image of the tree with the newest published bridge, an operator's sign-in over HTTPS and every plain port closed |
| `perf` | something `ferrobridge-server` is built or measured from changed (next section): the performance gate of `perf.yml`, `ferrohealth-perf`'s A/B mode judging the release build of the head against its base on the same runner, each over its own pinned FerroEHR CDR, the head's idle transactions judged as what the bridge adds over its CDR measured alone in the same run (#2755), both arms built once, in two build jobs on two runners at once (#2468), a base that `main` built before taken from that run (section "One build of each kind"), and measured by each attempt on a fresh runner, retried after a run that could not be judged on any CPU model, and after a breach only on a CPU model listed as stall-prone, on which only the last attempt measures (the book's Contribute page "The performance gate") |
| `perf / hot path instructions (callgrind)` | the same, in the same call of `perf.yml` |
| `build tests` | `conformance` or `e2e` runs: it archives the test binaries both run |
| `family demo` | `ferrobridge-server` is built anew, or a file of the demo, of the HL7 v2 quickstart or of the image recipe changed |
| `perf base` | a push to `main` that reaches `ferrobridge-server`: names the gate's base, the newest commit of `main` whose own push run passed the gate (`scripts/perf/last-measured.sh`, #2313). GitHub keeps one pending run per concurrency group and cancels the run it replaces, so many commits on `main` get no run of their own; measured from the last commit that passed, every change on `main` falls inside some push run's measurement, and a breach fails every later push until it is fixed. With no such run among the 50 newest the gate takes the previous release, and a failure to read the API fails `conclusion` |
| `conformance` | a package `conformance.sh` runs is reached |
| `e2e (containers N/4)` | one of `omop-cdm`, `ferrobridge-server`, `ferrobridge-term`, `ferrobridge-testkit` is reached; four shards run those of them that are |
| `e2e (every case in one shard)` | the e2e shards passed: `scripts/checks/e2e-parts.sh` holds the lists of cases they wrote to the whole of the lane, so none is left out and none runs twice (#3742) |
| `rustfmt`, `cargo-deny`, `dependency-review` and every tier-1 job | always (`cargo-deny` because the advisory database moves without a change) |

**The lanes that read the built server.** The performance gate, the callgrind
lane and the family demo cost about 100 job minutes together, and a change of
tests, of a guard or of the book gives them the same server as before.
`affected.sh` decides them apart from the rest (#3350): each runs when the
change builds `ferrobridge-server` anew. The gate and the callgrind lane
measure one release build and share one decision. The gate also runs for a file its
scripts or the callgrind binary name (the fixtures they seed with lie among
the tests), for a moved row of `docs/VERSIONS.md` that `gate.sh` reads, and for
an edit of `ci.yml` to its own jobs, to `detect` or to anything outside the
jobs. A path without a known reader counts as changed, and a push to `main`
and a dispatch always measure. `conclusion` accepts a skipped gate only when
`detect` succeeded and answered `false`, and writes the reason to its summary.

A gate that could not be judged fails with exit 2 as its last attempt, on a
green attempt job. "Re-run failed jobs" then repeats the verdict over the same
numbers, so the verdict names the job that measures again: `perf / perf
(attempt 1)`.

A skipped lane reports `skipped`, which `conclusion` counts as a pass, and a
lane that runs and fails still fails `conclusion`. The `detect` job runs
`affected.sh --self-test` first, which checks the classification against the
real workspace graph, so a regression in the script fails the pipeline
instead of skipping lanes.

**Shards.** `test` runs in up to four shards and `clippy` and `msrv` in up to
three. `affected.sh` packs every member into the shards once, greedily by its
measured cost on the hosted runner, then keeps the reached members and drops
an empty shard, so a member always lands in the same shard and that shard's
build cache (`test-<n>`, `clippy-<n>`, `msrv-<n>`) fits it. Within a shard
`cargo hack` still builds one package at a time, for the memory reason below.

**The server's suites run once.** The e2e shards run every suite of
`ferrobridge-server`, the cases behind the container gate and the others, and
its doctests, so outside a merge group the `test` shard leaves the package out
(#3372). The one part they leave out is its `conformance_` cases, which the
`conformance` job runs by the same expression. A case behind the gate returns
early without it, so the run with the gate open covers the run with it closed.
The server's one feature, `schema`, adds derives and lint attributes alone:
the `clippy` lane compiles every target with it, the tests of
`config-reference` read the schema it writes, and a step of the first e2e
shard fails when the feature gates anything else. The merge group still
compiles the server's test targets in its `test` shard.

**One build of each kind** (#3487). A job that runs what another job built
downloads it, and fails when it is not there.

| Build | Built by | Run by |
|---|---|---|
| The test binaries of the container packages and of the corpus packages, one nextest archive | `build tests` | `e2e (containers N/4)`, `conformance` |
| The release binary of the head | `perf / perf build (head)` | every attempt of the gate; on `main`, for seven days, also the base of a later run |
| The callgrind binary | `perf / perf build (head)`, linked from the crates it just built | `perf / hot path instructions (callgrind)` |
| The release binary of the base | the push run of `main` for that commit, or `perf / perf build (base)` when no such run holds it | every attempt of the gate |

`gate.sh take-base` asks for push runs of `ci.yml` on `main` with the base's
commit alone, so nothing a pull request built becomes a base. The release lane
passes `cache: false`, takes no binary from another run and builds both arms.
The callgrind target is a binary because an example links the
dev-dependencies: `testcontainers`, `rcgen` and `wiremock` turn on features of
`tokio`, `rustls` and `hyper`, and every crate above them compiled a second
time.

The callgrind count holds the C library's own `malloc` and `memcpy`, so the
lane runs on `ubuntu-latest`, the image its ceilings hold on, and not on the
gate's `ubuntu-24.04`.

These builds stay apart, each for its reason: a `test` shard builds one
package at a time with that package's own features, which a shared build would
hide; `config-reference` builds the server with its `schema` feature; the
family demo builds a static musl binary, since the image it tests holds no C
library; `clippy`, `msrv` and `rustdoc` build no code to run, `msrv` with an
older compiler; and the coverage lane instruments its build.

**Caches.** Every lane's build cache is saved from `main` only
(`cache-save-if`), so pull requests restore `main`'s caches and never evict
them out of the repository's ten-gigabyte cache quota. `rustfmt` and
`cargo-deny` compile nothing and keep no build cache, and neither does
`crate-version-guard`, which runs on no push to `main`. A lane that builds what
another lane saves restores that entry and saves none: `sqlx-offline` and
`public-surface` read `check`, `perf build (base)` reads `perf-build`, and the
family demo reads `dev`. The `setup-rust` action exports
`CARGO_BUILD_WARNINGS=warn`, cargo's own default, so a warning fails the build
only where a command denies it.

**The full-emit tests.** `codegen-emit-tests` builds under the `emit` profile
of the root manifest: `fhir-codegen` optimised, and `fhir-types` and
`hl7v2-types`, which its test binary links but no full-emit test runs, at
opt-level 0. Building them optimised at `CARGO_BUILD_JOBS=1` took 35 of the
lane's 47 minutes on 2026-10-16. One job builds the test binary once and
runs every test. Three shards each built the same binary for 6 to 7 minutes
(run 42560647228). Each full emit runs one `rustfmt` at a time, so the two
longest tests (four and three full emits of `hl7v2-types`, about 466 seconds
each) run side by side with the rest on the four cores. A priority in
`.config/nextest.toml` starts them before every other test. The job's
45-minute timeout is room for a slow runner, and a run that reaches it is a
stalled runner to look into. The banner test reads the committed
`crates/fhir-types` tree, which the sync check holds equal to the emitter's
output, so the job runs one all-versions emit fewer.

**Red and hanging tests.** `.config/nextest.toml` lets a run go on after a red
test, and the test job goes on to the next package and to the all-features
suites, so one run names every red test. It ends a test after 15 minutes, 30 in
`fhir-codegen`, and names it. The slowest honest tests take 3 and 12 minutes
(run 51560857335).

**The local gate.** Each checkout, a worktree included, builds into its own
`target/`. A `CARGO_TARGET_DIR` shared with another checkout at a different
commit makes cargo reuse that checkout's output, so a build fails on two
versions of one crate or a test runs a binary built from the other tree.
`scripts/checks/fast.sh` reads the same reach, measured
from the merge base with `origin/main` to the working tree, and runs
rustfmt, clippy, nextest and the doctests on the reached packages, each as
one cargo invocation over the whole set with cargo's default job count, the
full-emit tests when `fhir-codegen` is reached, and the `omop-cdm-codegen`
drift check when that is. Every clippy run, the all-features one of each
package with features its default set leaves off included, comes before the
first nextest run, so a lint failure shows before the long tests start. On
every run it also resolves the fuzz crate's
own `fuzz/Cargo.lock` with `--locked`, as the `cargo-deny` job does, and
names `cargo update --manifest-path fuzz/Cargo.toml --workspace` when a
moved path dependency left it stale. One invocation builds a shared dependency once,
where a run per package rebuilt it under each package's feature set; the
cost is that features unify across the set, so a feature one package
forgets is caught by the CI lanes, which run each package on its own
through cargo hack. It treats the CI configuration
and its own pair as inert, since they change no cargo result. CI stays the
full gate.

**A local Linux run.** A test gated to Linux, such as the platform-root
case of `app/ferrobridge-server/tests/it/post_quantum.rs`, runs on a macOS
checkout only in a Linux container. In a 16 GiB podman VM, linking the
`ferrobridge` binary at cargo's default job count runs out of memory and the
linker is killed (`ld terminated with signal 9`), so set
`CARGO_BUILD_JOBS=2` for that build and give it its own `CARGO_TARGET_DIR`
outside every checkout.

In a linked worktree, `fast.sh` first copies each build-time corpus tree
the worktree lacks from the primary checkout of the repository, with the file
times kept. On macOS one `clonefile(2)` call clones a whole tree copy-on-write;
elsewhere, or when the clone is refused, it falls back to a per-file clone
(`cp -c`), then hard links, then a copy. The stamps under each `.verified/`
come with the trees. The vendor scripts then check every tree against its pin
and fetch only a tree that is missing or does not match, so a fresh worktree
does not download about 2 GB before rustfmt starts. `--no-fetch` skips the
copy with the fetch.

Measured on 2026-12-04 on an APFS laptop, with the primary checkout at its
pins: the copy of the about 90,000 files took 24 s with a clone per file
(383 s on a cold first run) and takes 2 to 3 s as whole-tree clones. The second run
in a worktree copies nothing. `fhir-packages.sh --build-time` hashed the five
examples packages (about 680 MB) on every run, 216 s and 221 s; it now reads
each tree's stamp and takes 18 s. A tree the primary holds off its pin is
fetched again in each fresh worktree until the primary's own run fetches it.

When the change reaches `ferrobridge-validator` or `fhirconnect`, `fast.sh`
runs `scripts/vendor/profile-packages.sh`, which hashes each profile package
tree (about 970 MB) only when its stamp no longer describes it, and
`scripts/vendor/fhir-packages.sh --build-time` does the same for the examples
packages, with its stamps under `tools/ferrobridge-testkit/vendor/.verified/`.
The stamp, one file per tree under the ignored
`docs/specs/fhir-packages/.verified/`, holds
the count and digest the last hash found and a fingerprint of every file's
path, size and modification time to the nanosecond. A tree whose fingerprint
still matches is trusted without a hash: an added, removed, resized or
rewritten file changes the fingerprint and the tree is hashed again and
refused on a mismatch with its pin. The change time is left out of the
fingerprint, since an extended attribute write moves it without changing a
byte. The stamps sit beside the trees, so `cargo clean` keeps them, and CI,
which restores the trees from a cache without their stamps, hashes every tree.
`--check` reads the same stamps and still checks every pin, every tree and the
closure.

No specification governs any of this: our own design.

## The end-to-end lane and its gate

`e2e` is the one job that starts real servers. The container harness in
`tools/ferrobridge-testkit` reads the environment variable `FERROBRIDGE_E2E`,
and every container-backed test returns before it touches Docker unless that
variable is exactly `1`. The ordinary `test` job therefore stays offline and
fast, and `e2e` sets the variable and runs the packages that own those
tests, `omop-cdm`, `ferrobridge-server`, `ferrobridge-term`,
`ferrobridge-testkit` and `ferrobridge-hl7v2`, with
`cargo nextest run --archive-file … --no-tests=pass`
(on a pull request, those of them the change reaches). For
`ferrobridge-server` it is the only job that runs the suites, those that need
no container included. The server's lanes
cover the CDR client, the facade and the ETL. `build tests` archives the test binaries, and four
shards, `e2e (containers 1/4)` to `4/4`, each run one part of that archive
through nextest's `--partition count:N/4`. The partition deals the cases of a
suite out one by one, so the families of slow cases are spread evenly over the
shards. Each shard lists the cases of the lane and its own before it runs them,
and `e2e (every case in one shard)` holds the parts to the whole. A part is to
take less than 20 of the job's 30 minutes: one runner takes nearly twice as
long as another for the same cases. The number of parts is the length of the
matrix, so one more shard is one more number there.

Most of a case is what it starts from: a CDR with a database of its own, and a
shipped mapping set compiled against its templates. The crates that read and
compile a set are therefore optimised in the `dev` profile (the root manifest),
with their debug assertions and overflow checks, and a case that maps many
documents through one set loads it once.

A shard uploads the patient summaries its summary and link suites served as
`eehrxf-documents-e2e-N`, and `fhir-validator` fails when no shard wrote one of
the link suites. `build tests` runs the server's doctests and
saves the shared `dev` build cache on `main`.

Three properties of the job are deliberate. It names packages rather than
`--workspace`, because a workspace-wide compile schedules the generated crates
side by side and the runner runs out of memory. It uses no `services:` block:
`testcontainers` talks to the runner's own Docker daemon, and the harness
creates the network, starts PostgreSQL and the reference CDR, and tears both
down when the test's value drops. It needs no registry credential, because
every image is a public package, pinned by tag and by digest in
`docs/VERSIONS.md` and in the harness constants the versions guard compares.

The trade the gate makes: a gated-off test is reported by nextest as passed,
not as skipped, because it returns `Ok(())` rather than being `#[ignore]`d. An
`#[ignore]` would show honestly as skipped but would also need a second
invocation flag to run at all, which puts the lane one forgotten flag away from
never running. The gate variable is the single switch instead, and this job is
where it is on.

## The conformance gate

`conformance` runs `scripts/checks/conformance.sh --check` (#24). There is no
external conformance suite for FHIRconnect or OMOCL, so the corpus tests are
the instrument (`docs/architecture.md` §11). Four tests, one per corpus, give
each case a verdict and write it to `target/conformance/<corpus>.json` through
`ferrobridge_testkit::conformance`:

| Corpus | Case | Test |
|---|---|---|
| `fhirconnect-mapping-lib` | a file of `docs/specs/fhirconnect-mapping-lib/` | `crates/fhirconnect/tests/it/corpus.rs` |
| `omocl` | a file of `docs/specs/omocl/` | `crates/omocl/tests/it/corpus.rs` |
| `roundtrip` | a round-trip chain | `crates/fhirconnect/tests/it/roundtrip.rs` |
| `rest-api` | an FSH operation definition of the REST API chapter | `crates/fhirconnect/tests/it/operations/definitions.rs` |

Each test compares its verdicts with the committed
`conformance/<corpus>/pass-list.txt` and fails when a listed case no longer
passes, so a regression fails the ordinary `test` job too. The script adds the
rest under `--check`: a passing case the list does not record, a corpus whose
size moved from the list's `total` line, a badge under `conformance/badges/`
that disagrees with its list, and a README conformance badge that names no
committed badge file. `scripts/checks/conformance.sh --update` rewrites the
lists and the badges from one run, and `--update <corpus>` or `--check
<corpus>` runs and rewrites or checks one corpus alone. The script runs
every corpus package in one `cargo nextest` invocation, so each workspace
crate compiles once with the features of the whole set. One run per package
compiled `fhir-types` five times and `ferrobridge-testkit` six (run
42560647228). The largest unit, `fhir-types` with every release and every
resource, is the one `ferrobridge-testkit` already compiles in the `test`
job, and the `test` job still runs these tests one package at a time with
each package's own features. The script needs `jq`, which the hosted runner
carries.

The README shows each badge through
`https://img.shields.io/endpoint?url=<raw URL of the badge JSON on main>`, the
shields.io endpoint schema (<https://shields.io/badges/endpoint-badge>):
`schemaVersion` 1, a label, the message `k / n`, a colour by the count
(`brightgreen` when all pass, `yellow` when some do, `red` when none do),
and a logo. A failing case an open `upstream-report` issue holds is a row of
`conformance/<corpus>/upstream.tsv`: the message names their count
(`k / n, h upstream`) and the colour counts `k` against `n - h` (owner
decision on #2333). `scripts/checks/upstream-rows.sh`, in the `todo-issues`
job, fails a row whose issue the tracker does not answer as open and labelled
`upstream-report`. A badge measured against an EU act shows the EU emblem (`namedLogo`
`europeanunion`) on an EU blue label; every other badge shows a pictogram
from the FerroHEALTH badge set under `scripts/checks/badge-logos/` as
`logoSvg`, whose master copy lives in FerroSMART. Every static badge in the
README carries a `logo=` parameter, and `--check` fails a badge without a
logo, as does a counted badge in a colour its count does not give. No
specification governs the gate: our own design, following the
sibling terminology server's pass lists.

## The sqlx query metadata

`omop-cdm` checks its SQL at compile time with `sqlx`, from the query metadata
committed under `crates/omop-cdm/.sqlx/`, so no build needs a database.
`sqlx-offline` keeps that metadata honest. It runs the PostgreSQL image the
matrix pins as a `services:` container that trusts local connections, and
runs `scripts/checks/sqlx-offline.sh --check` with `DATABASE_URL` pointing at
it. The script applies the vendored OHDSI DDL into a `cdm` schema through
`psql` and runs `cargo sqlx prepare --check`, which fails when the committed
metadata no longer describes the queries. Without `DATABASE_URL` the same
script starts the pinned image in Docker, which is how you regenerate the
metadata locally. The versions guard compares the service image and the
`sqlx-cli` pin with `docs/VERSIONS.md`.

`fhir-types-features` runs `cargo hack check -p fhir-types --each-feature
--locked` plus one wide combination, because the generated crate
holds the union of its declared root sets and its features select inside it
(`crates/fhir-types/README.md`).

Three tier-2 jobs guard what is published rather than what compiles.
`codegen-drift` runs `cargo run --locked -p fhir-codegen -- emit --check`, so
the committed `crates/fhir-types` tree always matches what the emitter produces
from the vendored HL7 packages. When it does not, the job attaches what the
emitter writes as the `generated-patch` artifact: read it, `git apply` it and
commit it, where the emitter cannot run. `publish-dry-run` runs `cargo publish
--workspace --dry-run --locked` with no cache, so a packaging failure surfaces
on the pull request instead of in a release. `crate-version-guard` runs on pull
requests and again on the merge group against the queue base, and fails a
change that alters a crate's packaged content while that crate's version is
not above its newest release on crates.io, or is below the base's. A version
steps once per publish, so a change to a crate whose base already holds an
unpublished version bumps nothing, and two such changes never race in the
merge queue (#2367, `.claude/rules/crates-publishing.md`); the guard reads the
releases from the crates.io sparse index and fails when it cannot, and the
`no-crate-bump` label is its escape. It also refuses a minor step that keeps
its patch, a step out of 0.x and a README whose stated caret range is not the
manifest's line. It then installs the toolchain and the pinned
`cargo-semver-checks` to judge every changed crate against the same base, or
against its newest release while the base holds an unpublished version
(`scripts/checks/semver.sh`), on the judge's default feature set and with no
default features: the judge runs every lint and a breaking change on a patch
step fails it (#1745, #1830, #2675).

`hashFiles()` cannot do this work. It is evaluated before checkout, when the
workspace is empty, so a `if: hashFiles('Cargo.toml') != ''` gate never sees
the file. A detection job that checks out and tests for the file is the
correct primitive, and `codeql.yml` already uses the same one for its Rust
analysis.

## Why a mostly-skipped pipeline is still enforceable

A branch ruleset requires status checks by name, and a job that GitHub reports
as `skipped` satisfies a required check without having verified anything. Ten
skipped Rust lanes named individually in the ruleset would read as ten green
checks over a tree nobody compiled, and re-listing the checks would be an owner
action every time a job is added or renamed.

The `conclusion` job removes both problems. It `needs` every other job, runs
under `if: always()` so it reports even when its dependencies were skipped, and
reads `join(needs.*.result, ' ')` through `env:`. It fails when any result is
`failure` or `cancelled`, and passes when every result is `success` or
`skipped`.

**`conclusion` is the single required status check on `main`.** That gives one
name in the ruleset that never changes as jobs come and go, and it collapses
the whole matrix into one honest verdict: a skip is a skip because the gate
decided the lane had nothing to check, while a real failure anywhere still
fails the required check. A job added to `ci.yml` must be added to the
`conclusion` job's `needs` list in the same change, or its result is not
counted.

Reading the results through `env:` rather than splicing them into the `run:`
block is the same template-injection rule every other workflow follows
(`.claude/rules/ci-cd.md`).

## What zizmor audits, and the cooldown decision

The zizmor lane audits `.github/`, not `.github/workflows/`. zizmor reads more
than workflow files: it audits `dependabot.yml` and the composite actions under
`.github/actions/`, and a composite action runs with the calling workflow's
permissions, so it is the same class of token-holding code. Auditing only the
workflows left both invisible.

Widening the path surfaced one finding, `dependabot-cooldown` at medium
severity and high confidence: `default-days: 3` on the `github-actions` entry,
below the 7-day floor the audit enforces. The three-day value had a recorded
defence, that an action runs in CI rather than shipping in the product, that
every action is digest-pinned so a bump is a reviewed change of digest, and
that Dependabot applies no cooldown to advisory-driven bumps. Only the third
leg survives inspection. CI is where the release-signing identity lives, so
"runs in CI" understates the consequence rather than reducing it, and a
maintainer approving a digest bump does not read the action's diff, so
digest pinning records what changed without reviewing it.

The cooldown was raised to 7 days on `github-actions` and `docker`, matching
the 7-day minor and 14-day major values already on `cargo`. The cost is a week
of delay on convenience bumps that arrive on a weekly schedule anyway, and
security updates are exempt from cooldown by design, so an advisory still
arrives immediately. The benefit is four more days of community detection
window on a compromised release, which is the attack this control exists for.
No suppression was recorded and the audit path was not narrowed
(`.claude/rules/ai-code-review.md`).

## Every pin, and what watches it

A pin nothing watches goes stale silently, so each class of pin names its
mechanism here.

| Pin | Watched by |
|---|---|
| `uses:` references in `.github/workflows/**` and `.github/actions/**` | Dependabot, `github-actions` ecosystem |
| the workspace dependency table in the root `Cargo.toml` | Dependabot, `cargo` ecosystem |
| the digest-pinned `FROM` of `docker/Dockerfile` | Dependabot, `docker` ecosystem at `/docker` |
| the analyzer versions in `ci.yml` and the documentation toolchain in `.github/actions/docs-toolchain` | `pin-freshness.yml`, weekly |
| the commit-pinned corpora and the version-pinned FHIR packages of `docs/VERSIONS.md` | `pin-freshness.yml`, weekly |
| the container image tags in `compose.yaml` and the harness constants | `scripts/checks/versions.sh` against `docs/VERSIONS.md` |
| the `ghcr.io/ferrohealth/*` images of the other products in `docs/VERSIONS.md` | `pin-freshness.yml` (`family` job), weekly |

All three Dependabot ecosystems resolve something today. The `cargo` and
`docker` entries were inert until their manifests landed, and inert meant
failing: each weekly job ended `dependency_file_not_found`, which is the noise
#41 was filed against. The root `Cargo.toml` landed with #107 and
`docker/Dockerfile` with #22, and the `docker` entry now names the real path
rather than covering two candidates, so no expected failure remains. Dependabot
update runs are not exposed by the REST API; read them under Insights,
Dependency graph, Dependabot.

**Dependabot does not cover an analyzer version**, and that is the gap
`pin-freshness.yml` fills (#35). The `github-actions` ecosystem reads a `uses:`
reference. It does not read `rhysd/actionlint:1.7.12@sha256:…` inside a `run:`
block, it does not read `tool: zizmor@1.29.0` passed to an installer as an
input, and it does not read a commit a vendor script fetches an asset from.
`taiki-e/install-action` carries neither actionlint nor hadolint in its
manifest list, and neither is a crate, so its `cargo-binstall` fallback cannot
reach them either; both stay on their official images, pinned by tag and by
digest.

`scripts/checks/pin-freshness.sh` reads each of those pins from
`docs/VERSIONS.md` and compares it with the newest release of the upstream
project, which is the tag the image and the installer both carry. A corpus
pinned by commit on a repository with no releases is compared with the head of
the branch it follows, and a FHIR package (the core packages, THO, the
v2-to-FHIR guide, the examples packages, the two profile-set roots that
carry a `latest` tag, and every package the `eehrxf` crate reads) with the
`latest` dist-tag of its registry, or with its highest version when it is
published as a ballot only; the `versions` job runs its verdicts over
fixtures with `--self-test`. The two KDS
fixture rows pin one file each and the UCUM row a release tag, so the script
leaves them out. A pin cell that ends in `held: <reason>` records why the pin
stays behind the newest release; the script reports it as HELD with that
reason and never as stale. A held commit pin whose repository cannot be read
is HELD too, so a corpus whose upstream is gone, as the ReportStream samples
are since 2026-12-07, keeps its committed tree and fails nothing. The workflow runs it every Monday and on dispatch. When a pin is behind it opens one issue
carrying the report, and when an open issue already carries that report it
rewrites that issue's body with the new report. The issue goes through `scripts/gh/fields.sh new` as a Task at Low
priority and Low effort. The job's default token may not read the
organisation's issue types; then the issue lands with its `ci` label alone,
and whoever picks it up sets the type, the priority and the effort. A release
tag is read from the REST API, else from the redirect of the project's
`releases/latest` page, since an organisation's IP allow list refuses the
runner's token on the API (#2007). A pin it could not read is an UNREADABLE row
in the report and fails the job after the issue is written, so a network
failure never reads as a fresh pin and never hides a stale one.

The `family` job runs `scripts/checks/pin-freshness.sh --family`, which reads
every `ghcr.io/ferrohealth/*` image another product publishes, pinned by tag
and digest in `docs/VERSIONS.md`, against the newest stable GitHub release of
that product and the digest of the image index GHCR serves for its tag. A pin
behind either opens one issue per image, titled `Pin behind the product's
latest release: <image>`, which names the pin, the release and the release
notes to read for the configuration the pin moves with; while that issue is
open, each run rewrites its body and opens no second one. A release whose
image is not published yet is PENDING and opens nothing. It runs as its own
job, so a tool release that could not be read never hides a product pin.

It opens an issue rather than failing red. A weekly red job on a lint version
teaches a maintainer to ignore red jobs, which is the habit #41 identified as
the actual risk.

## Why the GitHub licence field reads NOASSERTION

`gh api repos/FerroHEALTH/FerroBRIDGE --jq .license` returns `NOASSERTION`
("Other"), and it will keep returning it. This is not a defect in `LICENSE`
(#45).

GitHub detects a repository licence with
[licensee](https://github.com/licensee/licensee), which matches the licence
file against the crowdsourced set on
[choosealicense.com](https://github.com/github/choosealicense.com/tree/gh-pages/_licenses).
That set holds 46 licences and BUSL-1.1 is not one of them; the nearest
identifier in it, `bsl-1.0`, is the Boost Software License. With no BUSL-1.1
entry to match, no layout of the file can produce a match, and a layout change
would be a change to the licence text for a detector rather than for a reader.
The same call returns `NOASSERTION` for `hashicorp/terraform` and
`hashicorp/vault`, which carry the canonical BUSL-1.1 template in full, and for
FerroEHR and FerroTERM.

What the licence field cannot say, other channels do: `LICENSE` and `NOTICE`
carry the terms, every first-party file carries an
`SPDX-License-Identifier: BUSL-1.1` header that `scripts/checks/versions.sh`
enforces, and each published crate carries `license = "BUSL-1.1"` in its
manifest, which is what crates.io and `cargo deny` read. Do not change a term
to satisfy a detector.

## Scorecard alerts: the decisions

OpenSSF Scorecard reports seven checks against this repository. Each is decided
rather than left open (#48). The dismissals in the Security tab are the owner's
to apply; this table is the reasoning behind each.

| Check | Decision |
|---|---|
| `BranchProtectionID` | accepted as is. The four warnings (settings do not apply to administrators, no required approvers, no required CODEOWNERS review, last-push approval off) each cost a single maintainer the ability to merge their own work. The enforcement that does hold is the `conclusion` required check, the pull-request requirement, signed commits, and the `release-tags` ruleset. Revisit when the maintainer set grows |
| `CodeReviewID` | accepted as is, the same root cause: a solo maintainer approves no changesets |
| `MaintainedID` | clears with time. It scores 0 only because the repository is under 90 days old |
| `CIIBestPracticesID` | registered on 2026-09-13 as bestpractices.dev project 14612; the check reads the registration and clears on the next run |
| `FuzzingID` | `cargo fuzz` targets over the YAML mapping loader and the openEHR mapping-path parser run weekly from `fuzz.yml` (#155); Scorecard detects OSS-Fuzz and ClusterFuzzLite registrations, so the check scores only once the project registers there, a second step worth taking when the targets prove useful |
| `SASTID` | already satisfied. CodeQL runs on every push to `main` and on the weekly schedule, and on a pull request whenever the change touches Rust (its actions analysis on every pull request); the score lagged because its Rust job was gated off until the workspace landed |
| `SecurityPolicyID` | fixed in #47, which gave `SECURITY.md` the link the check looks for |

## Configuration this workflow reads

- `.github/actionlint.yaml`: no self-hosted runner labels, and the
  configuration-variables check disabled.
- `.hadolint.yaml`: `failure-threshold: warning` plus the trusted registries.
- `.dockerignore`: denies everything but a staged `dist/` tree, so no source
  or build output enters a container build context. `docker/Dockerfile` copies
  exactly one file out of it, `dist/<os>_<arch>/ferrobridge`.

Each tier-2 job installs the toolchain through the composite
`./.github/actions/setup-rust` action, which wraps a digest-pinned
`actions-rust-lang/setup-rust-toolchain` step, reads the channel from
`rust-toolchain.toml`, and takes the `components` a job asks for (`rustfmt`,
`clippy`), so the pin lives in one file.

Every cargo invocation in the workflow runs with `CARGO_BUILD_JOBS=2` (a
workflow-level `env:`), and the `clippy` job lints one package at a time
through `cargo hack clippy`, the way the `msrv` job compiles: a workspace-wide
`cargo check` or `cargo clippy` schedules the two generated giants
(`fhir-types` with its five versions, `openehr-am` behind the client) side by
side, the hosted runner's seven gigabytes run out, and the runner kills the
job with exit 143 and no diagnostic; per package the two never meet. The
`clippy-fhir-types` matrix lints `fhir-types` per version with its
`<version>-resources` feature, which is what a consumer builds; the all-features union (five versions, every
resource, one crate) is no consumer's surface and is not linted in CI. A
package with a feature its default set leaves off (`scripts/checks/featured.sh`
names them: `eehrxf`, `ferrobridge-term` and `ferrobridge-server` today) is
also linted and tested with `--all-features`, in the `clippy` and `test` jobs
and in `fast.sh`, so a file only those features compile cannot hide a broken
import; the server is linted with them and tested without ("The server's
suites run once"). No
specification governs this: our own design.

## The advisory analyzers beside this one

`sonar.yml` (SonarQube Cloud) and `codeql.yml` (CodeQL) gate no merge
(`.claude/rules/ai-code-review.md`), so neither is a `conclusion` input, and
neither runs on a merge group. The organisation shares 20 concurrent jobs,
and on 2026-11-25 eight of them were held by analyses of pull requests
while the gates waited.

**SonarQube Cloud.** By the owner decision of 2026-11-25 it runs on a push
to `main` and on a Monday schedule, never on a pull request, and a newer
push to `main` cancels a running analysis. The `analyze` job instruments
every package one at a time with `cargo llvm-cov nextest`, leaving out
`fhir-types` and `hl7v2-types`, whose sources the scan excludes, and fetches
the build-time corpora those packages read (the same rule `fast.sh`
applies).

Its build cache restores from the newest entry of an older `Cargo.lock`,
since a crate bump changes the lock on nearly every push, and the cache
action keeps every dependency artifact whose crate it knows, so the
artifacts a bump superseded used to ride along into every later entry
(1.39 GB to 1.97 GB over three pushes, #2531). Before the cache is saved,
`scripts/ci/prune-target.sh` removes every dependency unit
(`build/<package>/<unit hash>/`, the layout of rust-lang/cargo#17258, #3389) the
run's cargo messages do not name; the first run removed 241 (run 46648304972).
It also removes every unit of a path package. The cache action keeps an
artifact whose name a dependency carries, so once the workspace
`fhir-types` 0.8 sat beside the registry 0.7, the workspace crate's units
rode along in the entry (1.72 GB to 2.46 GB between two cold saves,
#2597), although a fresh checkout rebuilds every workspace member.
The setup action already builds without debuginfo (it exports
`CARGO_PROFILE_DEV_DEBUG=0` when the variable is unset), so that was never
a source of the growth (#2533).

The lane saves no cache from a failed or cancelled job: a cancelled run
once saved its unpruned target as the entry of a new key, which no later
run could replace, because the cache action skips the save on an exact key
match (run 47020735494). After the scan, the `cache-size` job reads the
repository's cache list through `scripts/ci/cache-size.sh`. It fails when
the entry the run saved is over 2.25 GB and warns when an older entry is
over that bound or the cache total is within 1 GB of the 10 GB limit
(#2486). The bound sits above the 1.72 GB entry measured before the
workspace units rode along and below the 2.46 GB one measured with them.

`sonar-project.properties` excludes every generated tree, the same rule it
already applied to `crates/omop-cdm/src/generated`. Before that, the
copy-paste detector spent 625 of the scan's 968 seconds on the 4711
generated files of `fhir-types` and `hl7v2-types` (run 39007151631).
It also excludes every `.sql` file: they are PostgreSQL, and the analyzer
reads `.sql` as Oracle PL/SQL. `sonar.coverage.exclusions` keeps the test
code, `fuzz/` and the shell, CSS and JavaScript trees out of the coverage
denominator; they stay analyzed for findings (#1572).

**CodeQL.** It keeps its pull-request run (owner decision, 2026-11-25),
triggered only by a change under `.github/workflows/`, `.github/actions/`, a `.rs`
file, a `Cargo.toml`, `Cargo.lock` or `rust-toolchain.toml`, and a newer
push to a pull request cancels its running analysis. It runs on no merge
group. The Rust analysis runs on a pull request only when the change
touches a `.rs` file, a `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml` or
`codeql.yml`, and then over the hand-written tree: a `paths-ignore` list
leaves out the three generated trees, which held the job at 24 to 32
minutes. A push to `main` and the Monday schedule analyze the whole tree,
generated code included. The actions analysis is unchanged.

The measured durations before and after are on #703. No specification
governs this: our own design.

## The release lane beside this one

`release.yml` is dormant until a `v*` tag is pushed, and it calls these reusable
workflows, which this one never touches. They are named here because they share
this file's pinning rules and because Dependabot's `github-actions` ecosystem
bumps their actions along with `ci.yml`'s: all of them live under
`.github/workflows/`, which is the directory Dependabot and the zizmor and
actionlint lanes read.

| Workflow | Runs | Tools it pins |
|---|---|---|
| `release.yml` | on a `v*` tag: plan, draft, the calls below, publish, crates.io | none of its own |
| `release-build.yml` | called once per target, on a runner of that architecture | `cargo-auditable`, `cargo-cyclonedx`, `syft` |
| `release-image.yml` | called once the musl binaries exist | `syft` |
| `release-console.yml` | called once the draft exists: the console binaries and its image | `cargo-auditable`, `syft` |
| `family-demo.yml` | called by `release.yml` once the image is pushed, and by the `family` job of `ci.yml`, which gates the merge, on a pull request that touches a lane: the family's released images with this bridge, one step per lane (`e2e/family/run.sh`), then the HL7 v2 quickstart as its page shows it (`scripts/quickstart/hl7v2.sh`) | none |

Those versions are rows of `docs/VERSIONS.md`, and
`scripts/checks/versions.sh` reads every `tool:` line of the three release
workflows back against them, the same way it reads `ci.yml`'s four analyzers.
They decide what a consumer can prove about a published binary, so a floating
version would change the contents of a release with no reviewed change.

The composite `./.github/actions/setup-rust` is shared with `ci.yml` and takes
a `target` and a `cache` input for this reason: a publishing lane passes
`cache: "false"`, because a cache an untrusted run could poison must never feed
a release.

## The fuzz lane beside this one

`.github/workflows/fuzz.yml` runs the two `cargo fuzz` targets of the `fuzz/`
crate (the YAML mapping loader and the openEHR mapping-path parser of
`openehr-mapping-core`) every Wednesday and on dispatch, five minutes per
target by default. It is a time-boxed search rather than a pass-or-fail check,
so it is never a pull-request gate and never a `conclusion` input. A panic, an
abort or a hang is a defect: the run fails and uploads the reproducing input as
an artifact for 90 days, and the finding becomes a `Bug` issue with the input
attached. An `Err` from the parser is the correct answer and is never a
finding. The lane is the one job on a nightly toolchain, through the
`toolchain` input of the `setup-rust` composite, because cargo-fuzz needs
sanitizer flags stable does not carry; the `fuzz/` crate is excluded from the
workspace so the product stays on the pinned stable toolchain. Its
`cargo-fuzz` pin is a `docs/VERSIONS.md` row the versions guard checks.

## The ratchet lane beside this one

The duplication, forwarders and file-length guards are ratchets: each file
of theirs holds the count the tree may still hold, a rise fails the guard's
job, and a fall passes with a one-line note. A pull request that lowers a
count therefore leaves the file alone, and two such pull requests never
conflict on it. `.github/workflows/ratchet-tighten.yml` writes the fall
down instead. Once a day and on dispatch it checks that nothing rose on
`main`, runs each guard's `--update`, and pushes one branch,
`chore/ratchet-tighten`, that holds only the lowered ratchet files. GitHub
Actions may not open a pull request in this repository and the owner keeps it
that way, so the run ends with a notice and the pull request body in its step
summary, and a maintainer opens the pull request from the branch (#1396).

The counts hold only for the commit they were measured on, so the lane also
runs on every push to `main` while a tightening pull request is open or the
hand-off branch exists (#1590, #1593). It moves the pull request or the branch
to the counts measured at the pushed commit, dispatches CI on the moved branch
(a push with the workflow token starts no `pull_request` run), and arms
auto-merge on the pull request again. When nothing falls there any more, or a
guard fails there, it closes the pull request and deletes its branch, or
deletes a branch no pull request was opened from. A push never creates the
branch; only the schedule and a dispatch do.

A lowered count lands only through the merge queue. The merge group holds
every pull request merged after the measurement, and the `duplication`,
`forwarders` and `file-length` jobs run on it like any
other, so a count below what that tree carries is a rise there, and the queue
refuses it. That is how it went on 2026-11-06 (#1633): the merge groups of
#1627 failed `duplication` with 1758 duplicated lines against a count of 1748,
and the pull request reached `main` only because it was merged around the
queue ten seconds after its second group started. Never merge a tightening
pull request by hand or with an administrator bypass. The duplication
guard's self-test holds the case: a lowered count on a tree that grew since
the measurement fails as a rise.

The lane commits through the Git Data REST API, so GitHub signs the commit,
and it never pushes to `main` (#1363, the rule FerroEHR adopted in
FerroHEALTH/FerroEHR#4554). No specification governs this: our own design.

The duplication guard (`scripts/checks/duplication.sh`), the file-length
allow-list (`scripts/checks/file-length.sh`, #1359) and the forwarder guard
(`scripts/checks/forwarders.sh`, #1414) are ratchets of the same kind: each
fails a rise, passes a fall with a note, and has an `--update` that never
raises, and the lane lowers them all in its one pull request.

## Triggers and concurrency

`push` to `main`, `pull_request` against `main`, `merge_group`, and
`workflow_dispatch`. `cancel-in-progress` is true for pull requests only: a
push to `main` and a merge-group run each verify a commit that must keep its
own result, while a superseded pull-request run verifies a commit nobody will
merge.

The merge queue proves that the merged tree builds and its guards hold. The
pull request already ran the full suite on the same change, so a merge-group
run is light (the owner's ruling of 2026-11-25, #2128): every tier-1 job,
`rustfmt`, `cargo-deny`, the crate-version guard, the `clippy` shards and
`clippy-fhir-types` over the packages the group reaches with every feature
sweep the pull request runs, and the `test` shards over
the packages the group reaches, each compiling every test target of them in
the dev profile (with every feature too where a package has more) and
running only their unit tests (`--lib`, or `--bins` for a binary-only
package), with no doctest run and one integration suite: `one_place` of
`ferrobridge-server`, which holds the list of the places where a FHIR list
ends in one openEHR value over every shipped set. It needs no container and
takes 18 seconds, and two pull requests that each passed left that list
wrong on `main` (#3366). Compiling every test
target stays in the queue: two pull requests that each passed alone can
break a test binary together, and clippy runs in the queue for the same
reason (the owner's decision of 2026-12-09, #2734, after two pull requests
that each passed clippy put a lint failure on FerroEHR's `main`). Every other
Rust lane (msrv, rustdoc, public dependencies, the codegen drift and
full-emit tests, the conformance pass lists, e2e, sqlx-offline, the FHIR
Validator, the console's Node lane and screens, perf and the publish dry
run) is skipped in
the merge group and runs on the pull request and on every push to `main`.
`conclusion` reads the skipped lanes as passes, so it judges the merge group
on the light set and the pull request on the full one under the same name.
Queues of about ten entries ran into the 60-minute check timeout when every
group repeated the full suite.

The merge group leans on each pull request's own run for the rest, and a
pull request can enter the queue before that run has ended
(FerroHEALTH/FerroEHR#7938). The `queue-entries-green` job, which runs in
the merge group only and feeds `conclusion`, holds every entry of the group
to a `conclusion` that passed on its own head commit, so nothing merges
without its full pull-request run green (#2918). It waits up to 30 minutes
for a run still going and fails on a run that failed or never started.

The pull-request trigger lists `opened`, `synchronize` and `reopened` only, so
a commit gets one run. An `edited`, `labeled` or `unlabeled` event would start a
second run on the same commit, the concurrency group would cancel the first,
and that run's `conclusion` would report a failure on the head commit. The
guards read the `no-changelog` and `no-crate-bump` labels from the API when
they run. `pr-guards.yml` listens for `labeled` and `unlabeled` and for the
completion of a pull request's CI run (`workflow_run`), and re-runs a guard
whose label changed after the guard job started when the labels now flip its
verdict, which re-runs `conclusion` with it
(<https://docs.github.com/en/rest/actions/workflow-runs#re-run-a-job-from-a-workflow-run>).
It never waits for CI: on a label event while the CI run is in flight it
exits, and that run's completion starts it again, so it holds a runner for
seconds (#1869). The `workflow_run` job runs main's copy with a write token,
checks nothing out and reads the pull request through the API only.

## Owner actions (one-time, not scriptable)

These are repository settings only the owner can change. Issue #19 is the
checklist and the record; this table is the same list for the next reader, with
the state on 2026-09-05.

| Setting | State |
|---|---|
| `main` ruleset: requires a pull request, signed commits, and the `conclusion` status check, and merges through the merge queue (squash, up to 5 entries per build, enabled 2026-10-17 in place of the strict up-to-date policy); deletions and non-fast-forward pushes blocked | done |
| Code scanning in advanced setup, with the CodeQL default setup off so `codeql.yml` is the analysis path | done |
| Secret scanning with push protection, Dependabot alerts, and Dependabot security updates | done |
| Artifact attestations, which the release lane's provenance and SBOM bundles are stored against | done |
| The `SONAR_TOKEN` secret, with SonarQube Cloud's Automatic Analysis off (`.claude/rules/ai-code-review.md`) | done |
| Pages publishes from GitHub Actions and serves `ferrobridge.eu` with HTTPS enforced; the apex A records point at the four GitHub Pages addresses, `www` is a CNAME to `ferrohealth.github.io`, and the domain is verified for the `FerroHEALTH` organization | done 2026-10-01: set again after the transfer to `FerroHEALTH` cleared it |
| The roadmap board and the label bootstrap (`scripts/gh/labels.sh`) | done |
| Registration at bestpractices.dev | done 2026-09-13: project 14612 (<https://www.bestpractices.dev/en/projects/14612>). The badge stays out of the README while the level reads "in progress"; it joins when the self-assessment is filled in from the draft on #19 and the level is worth showing (#62). The passing level is out of reach under BUSL-1.1, since `floss_license` is a MUST |
| Dismissing the Scorecard alerts decided above as accepted trade-offs, in the Security tab | open: the decisions are recorded here; only the owner can dismiss an alert |
| Immutable releases, the repository setting that stops a published release's notes and assets from being edited | done: enabled by the owner. It is not reported by the REST API, so read it in Settings rather than from `gh api` (`docs/release.md`) |
| A `crates-io` environment with a required reviewer, and crates.io Trusted Publishing entries per crate for `release.yml` and `publish-crates.yml` | open: both lanes exist and call `scripts/release/publish-crates.sh` (#72), so what is left is the owner's side. The first version of each crate (0.0.0, the name reservation) was published locally by the owner on 2026-09-05 (#107), since a crate's first release cannot use OIDC; `fhir-types` already exists on crates.io and its Trusted Publisher entries move here from the sibling terminology server |

`conclusion` is the contract for the required-checks list. Add no other CI check
to it: a job added to `ci.yml` joins the `conclusion` job's `needs` list
instead, which keeps the ruleset stable as the pipeline grows.

## Sources

- GitHub Actions security hardening:
  <https://docs.github.com/en/actions/security-for-github-actions/security-hardening-for-github-actions>
- OWASP GitHub Actions Security Cheat Sheet:
  <https://cheatsheetseries.owasp.org/cheatsheets/GitHub_Actions_Security_Cheat_Sheet.html>
- zizmor: <https://docs.zizmor.sh/>
- actionlint: <https://github.com/rhysd/actionlint>
- hadolint: <https://github.com/hadolint/hadolint>
- Dependabot options reference:
  <https://docs.github.com/en/code-security/dependabot/working-with-dependabot/dependabot-options-reference>
- Licensing a repository, and what licensee looks at:
  <https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/licensing-a-repository>
  and
  <https://github.com/licensee/licensee/blob/main/docs/what-we-look-at.md>
- CodeQL configuration, `paths-ignore`:
  <https://docs.github.com/en/code-security/code-scanning/creating-an-advanced-setup-for-code-scanning/customizing-your-advanced-setup-for-code-scanning>
- Scorecard checks:
  <https://github.com/ossf/scorecard/blob/main/docs/checks.md>
- Required status checks and rulesets:
  <https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets>
