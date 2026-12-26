#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Which workspace packages a change reaches, and so which CI lanes it needs.
# The CI `detect` job and the local gate (scripts/checks/fast.sh) both read it.
# No specification governs this: our own design (docs/ci-cd.md).
#
# Usage:
#   scripts/checks/affected.sh --base <rev> [--head <rev> | --worktree] [--local]
#   scripts/checks/affected.sh --all
#   scripts/checks/affected.sh --self-test
#
#   --base <rev>   the revision the change is measured from
#   --head <rev>   the revision the change ends at (default HEAD)
#   --worktree     measure to the working tree, untracked files included
#   --local        the local gate: the CI configuration under .github and
#                  this script's own pair change no cargo result, so they
#                  are inert; in CI they run everything
#   --all          every package, every lane (a push to main, a dispatch)
#   --self-test    checks the classification on synthetic paths against the
#                  real workspace graph
#
# Output: key=value lines on stdout, the form $GITHUB_OUTPUT reads:
#   all            true when a changed path reaches everything
#   packages       the affected packages, space-separated, in workspace order
#   rust           true when any package is affected
#   fhir_types     fhir-types is affected (its clippy matrix, its features)
#   codegen        fhir-codegen is affected (the drift and the emit tests)
#   omop_codegen   omop-cdm-codegen is affected (its drift)
#   sqlx           omop-cdm is affected (the sqlx metadata)
#   mappings       eehrxf is affected, which holds the shipped mapping sets and
#                  templates and builds on the engine (the mappings job)
#   conformance    a package of scripts/checks/conformance.sh is affected
#   e2e            a package of the container lane is affected
#   e2e_packages   those of them that are, space-separated
#   test_matrix    the test shards as a matrix (JSON, one line)
#   lint_matrix    the clippy and msrv shards as a matrix (JSON, one line)
#   console        ferrobridge-console is affected (the console's Node lane
#                  and its screens)
#   perf           ferrobridge-server is affected (the performance gate,
#                  which measures its release build)
#   family         ferrobridge-server is affected, or a file of the family
#                  demo or of the HL7 v2 quickstart (the family demo, which
#                  runs both)
#
# A path reaches a package in three ways. A path under a member's directory
# reaches that member and every member whose Rust source names that
# directory in a string literal (`"tools/fhir-codegen/vendor"`, or
# `"../fhirconnect/tests"` one step from the reader's own), because those
# read its files. A member reached so reaches its normal and build dependants,
# transitively, and their dev-dependants. A path outside every
# member reaches everything unless it is listed as inert below or mapped to
# the members that read it; an unknown path therefore runs every lane, so a
# new input is never silently unguarded.
#
# Exit 0 on success, 1 on a failed self-test or a graph it cannot read, 2 on a
# usage error.
set -euo pipefail
cd "$(dirname "$0")/../.."

die() {
  echo "affected: $*" >&2
  exit 1
}

usage() {
  sed -n '/^# Usage:/,/^# Output:/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//' >&2
  exit 2
}

# The members whose tests start containers behind FERROBRIDGE_E2E (the e2e
# job runs the affected ones).
readonly E2E_PACKAGES="omop-cdm ferrobridge-server ferrobridge-term ferrobridge-testkit ferrobridge-hl7v2"

# The shard counts, and each member's measured cost in tenths of a minute on
# the hosted runner (CI run 38877869687, 2026-10-16: build plus run, one
# package at a time). The shards are packed once over the whole workspace and
# then filtered, so a member always lands in the same shard and its cache.
readonly TEST_SHARDS=4
readonly LINT_SHARDS=3
# The jq program that lists the workspace members of a `cargo metadata` graph.
readonly MEMBER_NAMES='[.members[].name] | join(" ")'
test_weight() {
  case "$1" in
    fhir-codegen) echo 58 ;;
    ferrobridge-testkit) echo 51 ;;
    ferrobridge-hl7v2) echo 32 ;;
    ferrobridge-server) echo 31 ;;
    ferrobridge-validator) echo 23 ;;
    fhirconnect) echo 14 ;;
    openehr-mapping-core) echo 9 ;;
    ferrobridge-fhirpath) echo 8 ;;
    *) echo 4 ;;
  esac
}
lint_weight() {
  case "$1" in
    ferrobridge-testkit) echo 30 ;;
    fhir-codegen) echo 28 ;;
    ferrobridge-hl7v2) echo 20 ;;
    ferrobridge-server) echo 20 ;;
    ferrobridge-validator) echo 17 ;;
    fhirconnect) echo 7 ;;
    ferrobridge-fhirpath) echo 6 ;;
    openehr-mapping-core) echo 5 ;;
    *) echo 2 ;;
  esac
}

# The `corpus package` pairs of the corpus table in
# scripts/checks/conformance.sh, read from the script so the two cannot
# disagree.
conformance_rows() {
  local rows
  rows="$(sed -n "s/^  '\([a-z0-9-]*\) \([a-z0-9-]*\) conformance_[a-z0-9_]*'\$/\1 \2/p" \
    scripts/checks/conformance.sh)"
  [[ -n "$rows" ]] || die "scripts/checks/conformance.sh has no corpus table to read"
  printf '%s\n' "$rows"
}

# The packages scripts/checks/conformance.sh runs, each once, space-separated.
conformance_packages() {
  conformance_rows | awk '!seen[$2]++ { printf "%s%s", sep, $2; sep = " " } END { print "" }'
}

# The class of a path under conformance/ that belongs to corpus $1: the tests
# of the package that measures it, or every conformance package when no
# corpus has that name.
corpus_class() {
  local package
  package="$(conformance_rows | awk -v corpus="$1" '$1 == corpus { print $2 }')"
  if [[ -n "$package" ]]; then
    echo "only $package"
  else
    echo "packages $(conformance_packages)"
  fi
}

# The corpus a badge file under conformance/badges/ is rendered from; the
# family and version badges count the HL7 v2 corpora, measured by one package.
badge_corpus() {
  local name="${1##*/}"
  name="${name%.json}"
  case "$name" in
    hl7v2-family-* | hl7v2-version-*) echo hl7v2 ;;
    *) echo "$name" ;;
  esac
}

# How one changed path is classified: `inert` (no cargo result reads it),
# `global` (it reaches everything), `ci` (global in CI, inert locally),
# `packages <names>` (it reaches the named members as their own files would),
# `only <names>` (it reaches the named members' tests and nothing beyond),
# `manifest` and `lock` (the root manifest and the lockfile, read line by
# line), or `member` (it lies under crates/, app/ or tools/ and maps to the
# member owning it).
classify() {
  local path="$1"
  case "$path" in
    Cargo.toml) echo manifest ;;
    Cargo.lock) echo lock ;;
    # Read by one test of the testkit, which checks the digests it records.
    docs/architecture.md) echo "only ferrobridge-testkit" ;;
    # Read through the testkit (`matrix_pin`) by every pins test, and by the
    # testkit's own corpus test.
    docs/VERSIONS.md) echo "packages ferrobridge-testkit" ;;
    .github/workflows/ci.yml | .github/actions/setup-rust/*) echo ci ;;
    # The operator console's rule holds what its pages and screens keep, so
    # it reaches the console as its own files would.
    .claude/rules/console-ui.md) echo "packages ferrobridge-console" ;;
    # The performance gate measures the server: its plans, its script and
    # the workflow and action that run it.
    perf/* | scripts/perf/* | .github/workflows/perf.yml | .github/actions/perf-attempt/*) echo "packages ferrobridge-server" ;;
    # Book pages a test holds to the code: the tutorial the server's tests
    # run, the generated CLI reference, the problem types `problem.rs`
    # includes, and the readiness matrix fhirconnect renders.
    website/book/src/tutorials/first-mapping.md | website/book/src/reference/cli.md | website/book/src/operate/problems.md) echo "only ferrobridge-server ferrobridge-testkit" ;;
    website/book/src/evaluate/ehds-readiness.md) echo "only fhirconnect ferrobridge-testkit" ;;
    # Read by the console's book test, which loads every configuration block.
    website/book/src/operate/operator-console.md) echo "only ferrobridge-console" ;;
    # Run by the console job, which starts the quickstart behind Caddy.
    compose.caddy.yaml | Caddyfile | scripts/quickstart/caddy.sh) echo "only ferrobridge-console" ;;
    scripts/checks/affected.sh | scripts/checks/fast.sh | scripts/checks/featured.sh) echo ci ;;
    # Run by sonar.yml on main alone, and self-tested in tier 1 on every change.
    scripts/ci/prune-target.sh | scripts/ci/cache-size.sh) echo inert ;;
    .github/*) echo inert ;;
    .claude/* | website/* | assets/* | docker/* | fuzz/* | scripts/gh/* | scripts/release/*) echo inert ;;
    docs/ci-cd.md | docs/release.md | docs/post-market.md) echo inert ;;
    docs/ehds/system-documents.env | docs/ehds/standards.tsv) echo inert ;;
    AI_STATEMENT.md | CHANGELOG.md | CITATION.cff | CLAUDE.md | CODE_OF_CONDUCT.md) echo inert ;;
    CONTRIBUTING.md | GOVERNANCE.md | MAINTAINERS.md | SECURITY.md | SUPPORT.md) echo inert ;;
    # Run by the family demo alone, which `shows_family` switches.
    e2e/family/* | compose.quickstart.yaml | scripts/quickstart/hl7v2.sh) echo inert ;;
    LICENSE | NOTICE | llms.txt | compose.yaml | sonar-project.properties) echo inert ;;
    .dockerignore | .editorconfig | .gitattributes | .gitignore | .hadolint.yaml | .mcp.json) echo inert ;;
    scripts/checks/comment-style.sh | scripts/checks/code-tables.sh | scripts/checks/code-tables.tsv) echo inert ;;
    scripts/checks/crate-version-guard.sh | scripts/checks/favicon-sync.sh) echo inert ;;
    # Read by the CI `crate-version-guard` job and the release plan alone.
    scripts/checks/semver.sh) echo inert ;;
    # Read by crate-version-guard.sh, semver.sh and public-surface.sh alone.
    scripts/checks/lib/public-deps.sh) echo inert ;;
    # Self-tested in tier 1 on every change, and run over every published
    # crate on main, where every lane runs.
    scripts/checks/public-surface.sh) echo inert ;;
    scripts/checks/file-length.sh | scripts/checks/file-length-allow.txt) echo inert ;;
    # Read by the CI `duplication` job alone, which runs on every change.
    scripts/checks/duplication.sh | scripts/checks/duplication.count | scripts/checks/duplication-baseline.txt) echo inert ;;
    # Read by the CI `forwarders` job alone, which runs on every change and
    # builds tools/forwarders itself.
    scripts/checks/forwarders.sh | scripts/checks/forwarders.count | scripts/checks/forwarders-baseline.txt) echo inert ;;
    # Read by the CI `conflict-markers` and `fhir-manifests` jobs alone, which
    # run on every change.
    scripts/checks/conflict-markers.sh | scripts/checks/fhir-manifests.sh) echo inert ;;
    scripts/checks/pin-freshness.sh | scripts/checks/versions.sh) echo inert ;;
    # The vendored family scripts' pins, checked by the guards job.
    scripts/checks/family-scripts.sh) echo inert ;;
    scripts/checks/changelog-released.sh | scripts/checks/changelog-structure.sh) echo inert ;;
    scripts/checks/changelog-security.sh | scripts/lib/guard-args.sh) echo inert ;;
    scripts/checks/changelog-guard.sh | changelog.d/*) echo inert ;;
    scripts/checks/release-window.sh) echo inert ;;
    # Read by the CI `exec-bits` job alone, which runs on every change.
    scripts/checks/exec-bits.sh) echo inert ;;
    scripts/checks/vex-advisories.sh | scripts/checks/vex-reachability.sh) echo inert ;;
    scripts/checks/vex-coverage.sh | scripts/checks/advisory-exceptions.sh) echo inert ;;
    scripts/security/* | security/* | trivy.yaml | .trivyignore.yaml) echo inert ;;
    scripts/checks/todo-issues.sh | scripts/checks/usage-report-off.sh | scripts/checks/queue-entries-green.sh | scripts/checks/spec-patches.sh) echo inert ;;
    scripts/checks/upstream-rows.sh) echo inert ;;
    scripts/deploy-probe.sh) echo inert ;;
    # The post-quantum inventory, its table and its badge are read by the CI
    # `versions` job alone, which runs on every change.
    conformance/post-quantum.tsv | conformance/badges/post-quantum.json) echo inert ;;
    scripts/checks/post-quantum.sh | docs/post-quantum.md) echo inert ;;
    # The pass lists, the badges and the README badge block are read by the
    # conformance tests and scripts/checks/conformance.sh alone: a corpus's
    # list and badge by the one package that measures it, the script and the
    # README block by every conformance package, as are the badge logos the
    # script writes into every badge.
    conformance/badges/*) corpus_class "$(badge_corpus "$path")" ;;
    conformance/*/*) corpus_class "$(cut -d/ -f2 <<<"$path")" ;;
    conformance/* | scripts/checks/conformance.sh | scripts/checks/badge-logos/* | README.md) echo "packages $(conformance_packages)" ;;
    scripts/checks/sqlx-offline.sh) echo "packages omop-cdm" ;;
    # The exchange-format validator lane judges the documents the eehrxf
    # suites write, so a change to it runs those suites and the lane.
    scripts/checks/fhir-validator.sh) echo "packages eehrxf" ;;
    # Writes only the vendored FerroPULSE schema the server's tests read.
    scripts/vendor/ferropulse-schemas.sh | scripts/vendor/apply-patches.sh) echo "packages ferrobridge-server" ;;
    # Writes only the agreement corpus's reference outcomes the validator's tests read.
    scripts/vendor/hl7-validator-agreement.sh) echo "packages ferrobridge-validator" ;;
    # Write only the KDS templates under the testkit's fixtures: the testkit
    # embeds them for every package testing with it, fhirconnect's tests too.
    scripts/vendor/kds-*-opt.sh | scripts/vendor/lib/kds-opt.sh) echo "packages ferrobridge-testkit fhirconnect" ;;
    # Write only the CKM archetypes under the testkit's fixtures, which the
    # templates the testkit carries read.
    scripts/vendor/ckm-medication.sh | scripts/vendor/ckm-imaging.sh | scripts/vendor/ckm-discharge.sh | scripts/vendor/ckm-library.sh | scripts/vendor/ckm-highmed.sh | scripts/vendor/ckm-test-report.sh | scripts/vendor/ckm-ehds.sh)
      echo "packages ferrobridge-testkit fhirconnect"
      ;;
    # The corpora only the server's access directive exchange reads, and the
    # script that writes them.
    docs/specs/fhir-consent-r4/* | docs/specs/fhir-consent-r5/* | docs/specs/ihe-consents/* | docs/specs/xacml/*)
      echo "packages ferrobridge-server"
      ;;
    scripts/vendor/consent.sh) echo "packages ferrobridge-server" ;;
    # The corpora only the eehrxf tests read, and the script that writes them.
    docs/specs/eu-xtehr-models/* | docs/specs/eu-hl7-*/* | docs/specs/fhir-r4/*) echo "only eehrxf" ;;
    docs/specs/ehdsi-mvc/* | docs/specs/ehdsi-imaging/* | docs/specs/ehdsi-euvac/* | docs/specs/fr-ans/*) echo "only eehrxf" ;;
    docs/specs/ehds-eehrxf-draft/* | docs/specs/ehds-testing-draft/* | docs/specs/xtehr-deliverables/*) echo "only eehrxf" ;;
    scripts/vendor/eehrxf.sh | scripts/vendor/ehds-drafts.sh | scripts/vendor/lib/pinned.sh) echo "only eehrxf" ;;
    crates/* | app/* | tools/*) echo member ;;
    *) echo global ;;
  esac
}

# Whether a path of the list on stdin is one the family demo runs from: its own
# files, those of the HL7 v2 quickstart and the page that shows it, and the
# image recipe.
shows_family() {
  grep -qxE 'e2e/family/.*|compose(\.quickstart)?\.yaml|scripts/quickstart/hl7v2\.sh|docker/Dockerfile|\.github/workflows/family-demo\.yml|website/book/src/tutorials/first-hl7v2-message\.md'
}

# The workspace graph from cargo metadata, as JSON:
#   {members: [{name, dir}], lib: [[a, b]], dev: [[a, b]], reads: [[a, b]]}
# where [a, b] in `lib` means b depends on a as a normal or build dependency,
# in `dev` as a dev-dependency, and in `reads` that b's source names a's
# directory in a string literal (it reads a's files).
reads_in() {
  local repo_dir="$1"
  # Every string literal in a Rust source of the working tree of the
  # repository at $1 that names a member directory, as `file<TAB>dir`:
  # tracked and untracked files alike, ignored files left out, so a file not
  # yet committed reads as it will once it is. The generated trees name none
  # and are large, so they are left out too. A literal that opens with one
  # `../` step from a member directory (`"../fhirconnect/tests"`, or
  # `"/../fhirconnect"` after `CARGO_MANIFEST_DIR`) names a sibling member
  # under the same top directory, and resolves against the reading file's.
  local excluded=(':(exclude)crates/fhir-types/src' ':(exclude)crates/hl7v2-types/src'
    ':(exclude)crates/omop-cdm/src/generated')
  {
    git -C "$repo_dir" grep --untracked -oE '"[^"]*(crates|tools|app)/[A-Za-z0-9_-]+' -- '*.rs' \
      "${excluded[@]}" |
      sed -E 's#^([^:]*):.*[^A-Za-z0-9_-]((crates|tools|app)/[A-Za-z0-9_-]+)$#\1'$'\t''\2#'
    git -C "$repo_dir" grep --untracked -oE '"/?\.\./[A-Za-z0-9_-]+' -- \
      'crates/*.rs' 'tools/*.rs' 'app/*.rs' "${excluded[@]}" |
      sed -nE 's#^((crates|tools|app)/[^:]*):"/?\.\./([A-Za-z0-9_-]+)$#\1'$'\t''\2/\3#p'
  } | sort -u || true
}

graph() {
  local metadata reads
  metadata="$(cargo metadata --no-deps --format-version 1 --locked)" ||
    die "cargo metadata failed"
  reads="$(reads_in .)"
  jq -c --arg reads "$reads" '
    .workspace_root as $root
    | [.packages[] | {name, dir: (.manifest_path | ltrimstr($root + "/") | rtrimstr("/Cargo.toml"))}] as $members
    | [.packages[] as $p | $p.dependencies[] | select(.path != null)
        | (.path | ltrimstr($root + "/")) as $dir
        | ($members[] | select(.dir == $dir) | .name) as $from
        | {kind: (.kind // "normal"), edge: [$from, $p.name]}] as $deps
    | {members: $members,
       lib: ([$deps[] | select(.kind != "dev") | .edge] | unique),
       dev: ([$deps[] | select(.kind == "dev") | .edge] | unique),
       reads: ([$reads | split("\n")[] | select(length > 0) | split("\t")
         | . as [$file, $dir]
         | ($members[] | select(.dir == $dir) | .name) as $from
         | ($members[] | select(.dir as $d | $file | startswith($d + "/")) | .name) as $to
         | select($from != $to)
         | [$from, $to]] | unique)}
  ' <<<"$metadata"
}

# The members owning each path on stdin (one per line), or the word `orphan`
# for a path under crates/, app/ or tools/ that no member owns.
owners() {
  local graph="$1"
  jq -rR --argjson g "$graph" '
    . as $path
    | [$g.members[] | select(.dir as $d | $path | startswith($d + "/")) | .name] as $hit
    | if ($hit | length) == 0 then "orphan" else $hit[0] end
  '
}

# The members the seeds (members whose files changed) reach, in workspace
# order, space-separated. A reader of a seed's files is a seed too; every
# normal or build dependant of a seed is reached, transitively, because its
# own library changes; a dev-dependant of a reached member is reached, and
# stops there, because a dev-dependency is in no library.
reach() {
  local graph="$1" seeds="$2"
  jq -rn --argjson g "$graph" --arg seeds "$seeds" '
    def hop($edges; $set): [$edges[] | select(.[0] as $f | $set | any(. == $f)) | .[1]];
    ($seeds | split(" ") | map(select(length > 0)) | unique) as $start
    | ($start + hop($g.reads; $start) | unique) as $read
    | {set: $read, grew: true}
    | until(.grew | not;
        .set as $s
        | ($s + hop($g.lib; $s) | unique) as $next
        | {set: $next, grew: (($next | length) > ($s | length))})
    | (.set + hop($g.dev; .set) | unique) as $s
    | [$g.members[].name | select(. as $n | $s | any(. == $n))]
    | join(" ")
  '
}

# A shard matrix: every member packed greedily by weight into N shards, then
# filtered to the affected ones; an empty shard is dropped.
matrix() {
  local graph="$1" affected="$2" shards="$3" weigh="$4" name weighted=""
  while IFS= read -r name; do
    weighted+="$name $("$weigh" "$name")"$'\n'
  done < <(jq -r '.members[].name' <<<"$graph")
  jq -cRn --arg affected "$affected" --argjson n "$shards" '
    ($affected | split(" ") | map(select(length > 0))) as $want
    | [inputs | select(length > 0) | split(" ") | {name: .[0], weight: (.[1] | tonumber)}]
    | sort_by(-.weight, .name)
    | reduce .[] as $m ([range($n)] | map({load: 0, packages: []});
        (to_entries | min_by(.value.load) | .key) as $i
        | .[$i].load += $m.weight | .[$i].packages += [$m.name])
    | to_entries
    | map({shard: (.key + 1), packages: ([.value.packages[] | select(. as $p | $want | any(. == $p))] | sort | join(" "))})
    | map(select(.packages != ""))
    | {include: .}
  ' <<<"$weighted"
}

has() {
  local list="$1" item="$2"
  case " $list " in *" $item "*) return 0 ;; *) return 1 ;; esac
}

# Prints the outputs for a set of affected members.
emit() {
  local graph="$1" all="$2" packages="$3" family="$4" p e2e="" conformance=false
  for p in $E2E_PACKAGES; do
    if has "$packages" "$p"; then e2e+="${e2e:+ }$p"; fi
  done
  for p in $(conformance_packages); do
    if has "$packages" "$p"; then conformance=true; fi
  done
  local flag
  echo "all=$all"
  echo "packages=$packages"
  if [[ -n "$packages" ]]; then flag=true; else flag=false; fi
  echo "rust=$flag"
  if has "$packages" fhir-types; then flag=true; else flag=false; fi
  echo "fhir_types=$flag"
  if has "$packages" fhir-codegen; then flag=true; else flag=false; fi
  echo "codegen=$flag"
  if has "$packages" omop-cdm-codegen; then flag=true; else flag=false; fi
  echo "omop_codegen=$flag"
  if has "$packages" omop-cdm; then flag=true; else flag=false; fi
  echo "sqlx=$flag"
  if has "$packages" eehrxf; then flag=true; else flag=false; fi
  echo "mappings=$flag"
  echo "conformance=$conformance"
  if [[ -n "$e2e" ]]; then flag=true; else flag=false; fi
  echo "e2e=$flag"
  echo "e2e_packages=$e2e"
  if has "$packages" ferrobridge-console; then flag=true; else flag=false; fi
  echo "console=$flag"
  if has "$packages" ferrobridge-server; then flag=true; else flag=false; fi
  echo "perf=$flag"
  if [[ "$family" = true ]]; then flag=true; fi
  echo "family=$flag"
  echo "test_matrix=$(matrix "$graph" "$packages" "$TEST_SHARDS" test_weight)"
  echo "lint_matrix=$(matrix "$graph" "$packages" "$LINT_SHARDS" lint_weight)"
}

# The zero-context diff of the root manifest, and the lockfile at the old or
# the new end of the change.
manifest_diff() {
  if [[ "$worktree" = true ]]; then
    git diff -U0 "$base" -- Cargo.toml
  else
    git diff -U0 "$base" "$head" -- Cargo.toml
  fi
}
lock_at() {
  local side="$1"
  if [[ "$side" = old ]]; then
    git show "$base:Cargo.lock"
  elif [[ "$worktree" = true ]]; then
    cat Cargo.lock
  else
    git show "$head:Cargo.lock"
  fi
}

# The members a root-manifest change reaches, or ALL. A changed line that is
# a member's own `[workspace.dependencies]` entry (the version move the crate
# bump rule asks for) reaches that member; any other line, a third-party
# requirement, a profile or a lint, reaches everything.
manifest_effect() {
  local graph="$1" names line name members
  members="$(jq -r "$MEMBER_NAMES" <<<"$graph")"
  names=""
  while IFS= read -r line; do
    case "$line" in
      '+++ '* | '--- '*) continue ;;
      '+'* | '-'*) line="${line#?}" ;;
      *) continue ;;
    esac
    name="${line%% = \{ path = \"*}"
    if [[ "$name" = "$line" ]] || ! has "$members" "$name"; then
      echo ALL
      return
    fi
    names+=" $name"
  done < <(manifest_diff)
  echo "$names"
}

# Every lockfile entry as `"name" "version" [source]`, sorted.
lock_entries() {
  awk '/^\[\[package\]\]/ { if (n != "") print n, v, s; n = v = s = "" }
       /^name = / { n = $3 } /^version = / { v = $3 } /^source = / { s = $3 }
       END { if (n != "") print n, v, s }' | sort
}

# The members a lockfile change reaches, or ALL. An entry that moved without
# a source is a member's version; a moved entry with a source is a
# third-party crate and reaches everything.
lock_effect() {
  local graph="$1" old new name version source names="" members
  members="$(jq -r "$MEMBER_NAMES" <<<"$graph")"
  old="$(lock_at old | lock_entries)" || { echo ALL; return; }
  new="$(lock_at new | lock_entries)" || { echo ALL; return; }
  while read -r name version source; do
    [[ -n "$name" ]] || continue
    name="${name//\"/}"
    if [[ -n "$source" ]] || [[ -z "$version" ]] || ! has "$members" "$name"; then
      echo ALL
      return
    fi
    names+=" $name"
  done < <(comm -3 <(printf '%s\n' "$old") <(printf '%s\n' "$new"))
  echo "$names"
}

# Answers ALL, naming on stderr the path that decided it.
everything() {
  echo "affected: $1 reaches every package" >&2
  echo ALL
}

# The affected members of a list of changed paths (stdin), or the word ALL.
affected_of() {
  local graph="$1" local_mode="$2" path class seeds="" only="" members="" effect paths
  # The whole list is read first: an early answer of ALL would otherwise close
  # the pipe on a long list and fail its writer with SIGPIPE under pipefail.
  paths="$(cat)"
  while IFS= read -r path; do
    [[ -n "$path" ]] || continue
    class="$(classify "$path")"
    case "$class" in
      inert) ;;
      ci) if [[ "$local_mode" = false ]]; then everything "$path"; return; fi ;;
      global) everything "$path"; return ;;
      manifest | lock)
        if [[ "$class" = manifest ]]; then effect="$(manifest_effect "$graph")"; else effect="$(lock_effect "$graph")"; fi
        if [[ "$effect" = ALL ]]; then everything "$path"; return; fi
        seeds+=" $effect"
        ;;
      packages\ *) seeds+=" ${class#packages }" ;;
      only\ *) only+=" ${class#only }" ;;
      member) members+="$path"$'\n' ;;
      *) ;;
    esac
  done <<<"$paths"
  if [[ -n "$members" ]]; then
    local owner
    while IFS= read -r owner; do
      if [[ "$owner" = orphan ]]; then everything "an orphan path under crates/, app/ or tools/"; return; fi
      seeds+=" $owner"
    done < <(printf '%s' "$members" | owners "$graph")
  fi
  local reached p
  reached="$(reach "$graph" "$seeds")"
  for p in $only; do
    reached+=" $p"
  done
  # Workspace order again, with the test-only members merged in.
  jq -rn --argjson g "$graph" --arg set "$reached" '
    ($set | split(" ")) as $s | [$g.members[].name | select(. as $n | $s | any(. == $n))] | join(" ")'
}

self_test() {
  command -v jq >/dev/null 2>&1 || die "jq is not installed"
  local graph failures=0 got want
  graph="$(graph)"
  # An expectation is ALL, the empty string (nothing), or `+member` tokens
  # that must be reached and `-member` tokens that must not, so a new
  # dependency edge does not break a check that is not about it.
  check() {
    local case_label="$1" case_changed="$2" case_base="$3" case_want="$4"
    got="$(printf '%s\n' "$case_changed" | affected_of "$graph" "$case_base" 2>/dev/null)"
    case "$case_want" in
      ALL | "")
        if [[ "$got" != "$case_want" ]]; then
          echo "self-test: $case_label: expected '$case_want', got '$got'" >&2
          failures=$((failures + 1))
        fi
        return
        ;;
      *) ;;
    esac
    if [[ "$got" = ALL ]]; then
      echo "self-test: $case_label: expected '$case_want', got ALL" >&2
      failures=$((failures + 1))
      return
    fi
    for want in $case_want; do
      case "$want" in
        +*) has "$got" "${want#+}" && continue ;;
        -*) has "$got" "${want#-}" || continue ;;
        *) ;;
      esac
      echo "self-test: $case_label: expected $want, got '$got'" >&2
      failures=$((failures + 1))
    done
  }
  # The manifest and lockfile readers answer from these instead of git.
  local diff_text="" lock_old="" lock_new=""
  manifest_diff() { printf '%s\n' "$diff_text"; }
  lock_at() { local side="$1"; if [[ "$side" = old ]]; then printf '%s\n' "$lock_old"; else printf '%s\n' "$lock_new"; fi; }
  local q='"'
  # The versions below are synthetic (9.9.x for a member, 8.8.x for a
  # third-party crate), never a live pin.
  diff_text="--- a/Cargo.toml
+++ b/Cargo.toml
@@ -1 +1 @@
-fhirconnect = { path = ${q}crates/fhirconnect${q}, version = ${q}9.9.8${q} }
+fhirconnect = { path = ${q}crates/fhirconnect${q}, version = ${q}9.9.9${q} }"
  check "a member's version move in the manifest reaches that member" "Cargo.toml" false \
    "+fhirconnect +ferrobridge-server -fhir-types -fhir-codegen"
  diff_text="+serde = { version = ${q}8.8.9${q} }"
  check "a third-party requirement reaches everything" "Cargo.toml" false ALL
  diff_text="+opt-level = 0"
  check "a profile line reaches everything" "Cargo.toml" false ALL
  diff_text=""
  lock_old="[[package]]
name = ${q}fhirconnect${q}
version = ${q}9.9.8${q}
[[package]]
name = ${q}serde${q}
version = ${q}8.8.8${q}
source = ${q}registry+https://github.com/rust-lang/crates.io-index${q}"
  lock_new="${lock_old/9.9.8/9.9.9}"
  check "a member's version move in the lock reaches that member" "Cargo.lock" false \
    "+fhirconnect +ferrobridge-server -fhir-types -fhir-codegen"
  lock_new="${lock_old/8.8.8/8.8.9}"
  check "a third-party move in the lock reaches everything" "Cargo.lock" false ALL
  check "a long list that opens with a global path reaches everything" \
    "$(printf 'scripts/vendor/fhir-packages.sh\n'; seq -f 'tools/fhir-codegen/vendor/p/%g.json' 1 20000)" \
    false ALL
  check "the design record reaches the testkit's own tests" "docs/architecture.md" false \
    "+ferrobridge-testkit -fhirconnect -ferrobridge-server"
  check "a doc page is inert" "docs/ci-cd.md" false ""
  check "the changelog is inert" "CHANGELOG.md" false ""
  check "a changelog fragment is inert" "changelog.d/1289-changelog-fragments.changed.md" false ""
  check "the deployment probe is inert" "scripts/deploy-probe.sh" false ""
  check "another workflow is inert" ".github/workflows/docs.yml" false ""
  # The console's page of the book reaches the console's book test; the rest
  # of the site reaches no cargo lane.
  check "the console's book page reaches the console" \
    "website/book/src/operate/operator-console.md" false \
    "+ferrobridge-console -ferrobridge-testkit -ferrobridge-server"
  check "another book page is inert" "website/book/src/index.md" false ""
  check "the book theme is inert" "website/book/theme/favicon.svg" false ""
  check "the tutorial reaches the server's tests that run it" \
    "website/book/src/tutorials/first-mapping.md" false \
    "+ferrobridge-server +ferrobridge-testkit -fhirconnect -ferrobridge-console"
  check "the CLI reference reaches the server's drift test" "website/book/src/reference/cli.md" false \
    "+ferrobridge-server +ferrobridge-testkit -fhirconnect"
  check "the readiness matrix reaches the fhirconnect test that renders it" \
    "website/book/src/evaluate/ehds-readiness.md" false \
    "+fhirconnect +ferrobridge-testkit -ferrobridge-server"
  check "the performance plan reaches the server it measures" "perf/plan.toml" false \
    "+ferrobridge-server -fhirconnect -ferrobridge-console"
  check "the performance workflow reaches the server it measures" ".github/workflows/perf.yml" false \
    "+ferrobridge-server -fhirconnect -ferrobridge-console"
  # The console's image recipe and release lane are read by tier-1 jobs and
  # the release lane alone, never by a cargo lane.
  check "the console image recipe is inert" "docker/console/Dockerfile" false ""
  check "the console release lane is inert" ".github/workflows/release-console.yml" false ""
  check "the quickstart is inert" "compose.yaml" false ""
  check "the HL7 v2 quickstart is inert" "compose.quickstart.yaml" false ""
  check "the family demo is inert" "e2e/family/run.sh" false ""
  for want in e2e/family/messages/laboratory.hl7 compose.yaml compose.quickstart.yaml \
    website/book/src/tutorials/first-hl7v2-message.md; do
    if ! shows_family <<<"$want"; then
      echo "self-test: a change to $want does not run the family demo" >&2
      failures=$((failures + 1))
    fi
  done
  if shows_family <<<"compose.caddy.yaml"; then
    echo "self-test: a change to the Caddy overlay runs the family demo" >&2
    failures=$((failures + 1))
  fi
  check "the Caddy overlay reaches the console, whose job runs it" "compose.caddy.yaml" false \
    "+ferrobridge-console -ferrobridge-server -ferrobridge-testkit"
  check "the toolchain reaches everything" "rust-toolchain.toml" false ALL
  check "the pin matrix reaches every member testing with the testkit" "docs/VERSIONS.md" false \
    "+ferrobridge-testkit +fhirconnect +omocl +omop-cdm +ferrobridge-server -fhir-codegen"
  check "the consent corpora reach the server" "docs/specs/xacml/PROVENANCE.md" false \
    "+ferrobridge-server -fhirconnect -eehrxf"
  check "the draft EEHRxF act reaches only eehrxf" "docs/specs/ehds-eehrxf-draft/annexes.txt" false \
    "+eehrxf -ferrobridge-server -fhirconnect"
  check "a vendored corpus reaches everything" "docs/specs/omocl/x.yml" false ALL
  check "a vendor script reaches everything" "scripts/vendor/v2ig.sh" false ALL
  check "an unknown root file reaches everything" "something-new.toml" false ALL
  check "an orphan crate directory reaches everything" "crates/not-a-member/src/lib.rs" false ALL
  check "ci.yml reaches everything in CI" ".github/workflows/ci.yml" false ALL
  check "the setup action reaches everything in CI" ".github/actions/setup-rust/action.yml" false ALL
  check "ci.yml is inert locally" ".github/workflows/ci.yml" true ""
  check "this script reaches everything in CI" "scripts/checks/affected.sh" false ALL
  check "a leaf member reaches itself" "app/ferrobridge-server/src/lib.rs" false \
    "+ferrobridge-server -fhirconnect -fhir-codegen"
  check "the omop codegen reaches itself" "tools/omop-cdm-codegen/src/lib.rs" false \
    "+omop-cdm-codegen -omop-cdm"
  check "omop-cdm reaches its dependants and its generator" "crates/omop-cdm/src/lib.rs" false \
    "+omocl +omop-cdm +ferrobridge-server +omop-cdm-codegen -fhir-codegen"
  # NOTE: ferrobridge-hl7v2's tests validate a mapped Patient against the R4 core package there (#1762).
  check "the codegen vendor tree reaches its readers" "tools/fhir-codegen/vendor/x.json" false \
    "+ferrobridge-fhirpath +ferrobridge-validator +fhir-codegen +ferrobridge-hl7v2 -fhir-types"
  check "hl7v2-types reaches its dependants and its generator" "crates/hl7v2-types/src/lib.rs" false \
    "+ferrobridge-hl7v2 +hl7v2-types +ferrobridge-server +fhir-codegen -fhir-types"
  check "fhir-types reaches its dependants, its dev-dependants and its generator" \
    "crates/fhir-types/src/lib.rs" false \
    "+fhir-types +ferrobridge-testkit +fhirconnect +ferrobridge-validator +ferrobridge-server +fhir-codegen -omop-cdm-codegen"
  check "the testkit reaches every member testing with it" "tools/ferrobridge-testkit/src/lib.rs" false \
    "+ferrobridge-testkit +openehr-mapping-core +omocl +omop-cdm +ferrobridge-server -fhir-types -fhir-codegen"
  check "the FerroPULSE vendor script reaches the server" \
    "scripts/vendor/ferropulse-schemas.sh" false \
    "+ferrobridge-server -ferrobridge-testkit -fhir-codegen -ferrobridge-console"
  check "the agreement vendor script reaches the validator" \
    "scripts/vendor/hl7-validator-agreement.sh" false \
    "+ferrobridge-validator -fhir-codegen -ferrobridge-console"
  check "a KDS vendor script reaches the testkit and fhirconnect" \
    "scripts/vendor/kds-diagnose-opt.sh" false \
    "+ferrobridge-testkit +fhirconnect +ferrobridge-server -fhir-codegen -fhir-types -hl7v2-types"
  check "the CKM medication vendor script reaches the testkit and fhirconnect" \
    "scripts/vendor/ckm-medication.sh" false \
    "+ferrobridge-testkit +fhirconnect +ferrobridge-server -fhir-codegen -fhir-types -hl7v2-types"
  check "the CKM library vendor script reaches the testkit and fhirconnect" \
    "scripts/vendor/ckm-library.sh" false \
    "+ferrobridge-testkit +fhirconnect +ferrobridge-server -fhir-codegen -fhir-types -hl7v2-types"
  check "the CKM HiGHmed vendor script reaches the testkit and fhirconnect" \
    "scripts/vendor/ckm-highmed.sh" false \
    "+ferrobridge-testkit +fhirconnect +ferrobridge-server -fhir-codegen -fhir-types -hl7v2-types"
  check "the CKM discharge vendor script reaches the testkit and fhirconnect" \
    "scripts/vendor/ckm-discharge.sh" false \
    "+ferrobridge-testkit +fhirconnect +eehrxf -fhir-codegen -fhir-types -hl7v2-types"
  check "the shared KDS vendor library reaches the testkit and fhirconnect" \
    "scripts/vendor/lib/kds-opt.sh" false \
    "+ferrobridge-testkit +fhirconnect +ferrobridge-server -fhir-codegen -fhir-types -hl7v2-types"
  check "the console reaches itself and nothing it does not link" \
    "app/ferrobridge-console/src/lib.rs" false \
    "+ferrobridge-console -fhir-types -openehr-mapping-core -ferrobridge-server"
  check "a page of the console reaches the console alone" \
    "app/ferrobridge-console/resources/js/pages/Overview.tsx" false \
    "+ferrobridge-console -ferrobridge-server -ferrobridge-testkit"
  check "the console's rule reaches the console" ".claude/rules/console-ui.md" false \
    "+ferrobridge-console -ferrobridge-server -fhir-types"
  check "fhir-types reaches the console, which reads the facade's CapabilityStatement" \
    "crates/fhir-types/src/lib.rs" false "+ferrobridge-console +fhir-types"
  check "the operator contract reaches the server and the console" \
    "crates/ferrobridge-operator-api/src/lib.rs" false \
    "+ferrobridge-operator-api +ferrobridge-server +ferrobridge-console -fhir-types"
  check "another rule stays inert" ".claude/rules/testing.md" false ""
  check "the sqlx script reaches omop-cdm" "scripts/checks/sqlx-offline.sh" false \
    "+omop-cdm +omocl +ferrobridge-server"
  local every_corpus_package
  # NOTE: fhir-codegen writes ferrobridge-hl7v2's src/map/generated/ (#1775), so that conformance package reaches it.
  every_corpus_package="$(for p in $(conformance_packages); do printf '+%s ' "$p"; done)+fhir-codegen"
  check "the conformance script reaches every conformance package" "scripts/checks/conformance.sh" false \
    "$every_corpus_package"
  check "the README badge block reaches every conformance package" "README.md" false "$every_corpus_package"
  check "a corpus directory no corpus names reaches every conformance package" \
    "conformance/new-corpus/pass-list.txt" false "$every_corpus_package"
  check "a pass list reaches only the package that measures it" "conformance/omocl/pass-list.txt" false \
    "+omocl -fhirconnect -ferrobridge-hl7v2 -ferrobridge-testkit -ferrobridge-server -ferrobridge-fhirpath"
  check "the facade pass list reaches only the server" "conformance/fhir-r4-facade/PROVENANCE.md" false \
    "+ferrobridge-server -fhirconnect -ferrobridge-testkit -ferrobridge-hl7v2"
  check "a model corpus list reaches only the testkit" "conformance/fhir-r4b/pass-list.txt" false \
    "+ferrobridge-testkit -fhirconnect -ferrobridge-server -omocl"
  check "a corpus badge reaches only the package that measures it" "conformance/badges/roundtrip.json" false \
    "+fhirconnect -ferrobridge-server -omocl -ferrobridge-testkit"
  check "an HL7 v2 family badge reaches only the HL7 v2 package" "conformance/badges/hl7v2-family-adt.json" false \
    "+ferrobridge-hl7v2 -ferrobridge-server -fhirconnect -ferrobridge-testkit"
  local all_members
  all_members="$(jq -r "$MEMBER_NAMES" <<<"$graph")"
  # Every member lands in exactly one shard of each full matrix.
  local kind listed
  for kind in test_weight:"$TEST_SHARDS" lint_weight:"$LINT_SHARDS"; do
    listed="$(matrix "$graph" "$all_members" "${kind#*:}" "${kind%%:*}" |
      jq -r '[.include[].packages | split(" ")[]] | sort | join(" ")')"
    if [[ "$listed" != "$(tr ' ' '\n' <<<"$all_members" | sort | tr '\n' ' ' | sed 's/ $//')" ]]; then
      echo "self-test: the ${kind%%:*} matrix does not hold every member once: $listed" >&2
      failures=$((failures + 1))
    fi
  done
  # The reads are taken from the working tree: a tracked file and an untracked
  # one both name a member directory, and an ignored one does not count.
  local scratch read_lines
  scratch="$(mktemp -d)"
  git -C "$scratch" init -q
  mkdir -p "$scratch/tools/reader/src"
  printf 'const A: &str = "../../crates/tracked";\n' > "$scratch/tools/reader/src/tracked.rs"
  printf 'const B: &str = "../../crates/untracked";\n' > "$scratch/tools/reader/src/untracked.rs"
  printf 'const C: &str = "../../crates/ignored";\n' > "$scratch/tools/reader/src/ignored.rs"
  printf 'ignored.rs\n' > "$scratch/.gitignore"
  # A relative literal names a sibling member under the reader's top directory.
  printf 'const D: &str = "../sibling/tests/fixtures";\n' > "$scratch/tools/reader/src/relative.rs"
  printf 'const E: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../joined");\n' \
    > "$scratch/tools/reader/src/joined.rs"
  printf 'const F: &str = "../../README.md";\n' > "$scratch/tools/reader/src/root.rs"
  git -C "$scratch" add .gitignore tools/reader/src/tracked.rs
  read_lines="$(reads_in "$scratch")"
  rm -rf "$scratch"
  for want in tracked:crates/tracked untracked:crates/untracked relative:tools/sibling \
    joined:tools/joined; do
    if ! grep -qx "tools/reader/src/${want%%:*}.rs"$'\t'"${want#*:}" <<<"$read_lines"; then
      echo "self-test: the ${want%%:*} file's read is missing: '$read_lines'" >&2
      failures=$((failures + 1))
    fi
  done
  if grep -q "root.rs" <<<"$read_lines"; then
    echo "self-test: a read outside every member was taken for one: '$read_lines'" >&2
    failures=$((failures + 1))
  fi
  if grep -q "crates/ignored" <<<"$read_lines"; then
    echo "self-test: an ignored file was read: '$read_lines'" >&2
    failures=$((failures + 1))
  fi
  # Every guard under scripts/checks/ has a rule of its own: one whose CI job
  # runs on every change is inert, so no guard falls through to `global`.
  local guard
  while IFS= read -r guard; do
    if [[ "$(classify "$guard")" = global ]]; then
      echo "self-test: $guard has no rule, so a change to it alone runs every lane" >&2
      failures=$((failures + 1))
    fi
  done < <(git ls-files scripts/checks)
  if [[ "$failures" -ne 0 ]]; then
    die "self-test: $failures check(s) failed"
  fi
  echo "affected: self-test passed"
}


base=""
head=HEAD
worktree=false
local_mode=false
all=false
while [[ $# -gt 0 ]]; do
  case "$1" in
    --base) [[ $# -ge 2 ]] || usage; base="$2"; shift 2 ;;
    --head) [[ $# -ge 2 ]] || usage; head="$2"; shift 2 ;;
    --worktree) worktree=true; shift ;;
    --local) local_mode=true; shift ;;
    --all) all=true; shift ;;
    --self-test) self_test; exit 0 ;;
    *) usage ;;
  esac
done

command -v jq >/dev/null 2>&1 || die "jq is not installed"
graph="$(graph)"
if [[ "$all" = true ]]; then
  emit "$graph" true "$(jq -r "$MEMBER_NAMES" <<<"$graph")" true
  exit 0
fi
[[ -n "$base" ]] || usage

if [[ "$worktree" = true ]]; then
  changed="$(git diff --name-only "$base" -- && git ls-files --others --exclude-standard)"
else
  changed="$(git diff --name-only "$base" "$head" --)"
fi
packages="$(printf '%s\n' "$changed" | affected_of "$graph" "$local_mode")"
if shows_family <<<"$changed"; then family=true; else family=false; fi
if [[ "$packages" = ALL ]]; then
  emit "$graph" true "$(jq -r "$MEMBER_NAMES" <<<"$graph")" "$family"
else
  emit "$graph" false "$packages" "$family"
fi
