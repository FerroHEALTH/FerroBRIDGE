#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Version-drift guard (docs/VERSIONS.md is the single source of truth).
#
# Every file that repeats a pin must agree with the matrix. The repository is
# in its design phase, so a check whose subject file is absent SKIPS LOUDLY
# with a printed reason, and gains teeth the moment the file appears.
#
#   1. specification pins  the six rows of the docs/architecture.md pin table
#                          (FHIRconnect, FHIR, OMOCL, OMOP CDM, openEHR
#                          ITS-REST, openEHR RM) against docs/VERSIONS.md,
#                          and every openehr_rm::v1_N path in hand-written
#                          .rs under app/, crates/ and tools/ against the
#                          generation the openEHR RM row records.
#   2. model crates        fhir-types and the openehr-* crates across
#                          docs/architecture.md, docs/VERSIONS.md, and the root
#                          Cargo.toml [workspace.dependencies] requirement,
#                          and the testcontainers, tokio-postgres and sqlx
#                          rows of docs/VERSIONS.md against that requirement.
#   3. toolchain          rust-toolchain.toml channel, plus the root
#                          Cargo.toml edition, rust-version and resolver.
#   4. product version     CITATION.cff version against the docs/VERSIONS.md
#                          product-version row, and against the root Cargo.toml
#                          [workspace.package] version once that exists.
#                          The release pages: the latest release README.md
#                          and the book's Releases page name against the
#                          workspace version and its CHANGELOG.md date, so a
#                          cut cannot leave them behind. The landing page
#                          names no release: scripts/site/assemble.sh renders
#                          its badge from the workspace version.
#   5. CI tool pins        the zizmor, actionlint, shellcheck, hadolint and
#                          sqlx-cli versions .github/workflows/ci.yml installs
#                          (sqlx-cli also against the sqlx crate row), its
#                          sqlx-offline service image against the PostgreSQL
#                          row, and the
#                          cargo-auditable, cargo-cyclonedx and syft versions
#                          the three release workflows install, against
#                          docs/VERSIONS.md.
#                          The console's stack: laravel-rust, @ferrohealth/ui,
#                          Playwright and Node.js against their rows.
#   6. docs toolchain      the mdBook, mdbook-toc and mdbook-mermaid defaults of
#                          .github/actions/docs-toolchain/action.yml against
#                          docs/VERSIONS.md.
#   7. container images    the PinnedImage constants of the testkit container
#                          harness against the docs/VERSIONS.md image rows.
#   8. image and compose   the FROM of docker/Dockerfile and of
#                          docker/console/Dockerfile against the base-image
#                          row, the compose.yaml PostgreSQL image against the
#                          PostgreSQL row, and the compose.yaml bridge and
#                          console tags against the product version and the
#                          workspace version.
#                          The FerroEHR images of compose.quickstart.yaml and
#                          e2e/family/compose.yaml against the two FerroEHR
#                          rows, which name one release, so the container
#                          tests, the quickstart and the family demo run the
#                          same CDR (#3313).
#   9. vendored corpora    every docs/specs/*/PROVENANCE.md, the vendored
#                          fixtures, the HL7 v2 message sets under
#                          crates/ferrobridge-hl7v2/vendor/ and the
#                          build-time HL7 v2 definitions name
#                          the commit, tag or pin-set digest the
#                          docs/VERSIONS.md corpus row pins for them, and
#                          every sha256 or tree digest the row records.
#  10. FHIR packages       every row of the docs/VERSIONS.md FHIR-packages
#                          table against the Version line of its
#                          <dir>/<package>/PROVENANCE.md (the Repeated-in path),
#                          and a package vendored with its source repository
#                          records that repository's licence; every row of
#                          the Profile packages table against the Version,
#                          Files and digest lines of its
#                          docs/specs/fhir-packages/<package>#<version>/
#                          PROVENANCE.md.
#  11. licence            LICENSE is the Business Source License 1.1 and no
#                          first-party file claims MIT or Apache-2.0 as its
#                          own, except the open crates (OPEN_CRATES), which
#                          declare MIT OR Apache-2.0 in their manifest, ship
#                          LICENSE-MIT and LICENSE-APACHE, and carry no
#                          BUSL-1.1 header.
#  12. manifest notes     no Cargo.toml repeats a dependency's version in a
#                          "verified against crates.io" note, which a
#                          Dependabot bump leaves behind: the requirement is
#                          the one statement of the version (#1557).
#  13. fuzz workspace      every requirement of fuzz/Cargo.toml, its own
#                          workspace outside the root one, on a crate the
#                          docs/VERSIONS.md matrix pins (#2527).
#
# Usage:
#   scripts/checks/versions.sh
#   scripts/checks/versions.sh --self-test   the fuzz workspace check against
#                                            an agreeing and a drifted fixture,
#                                            the licence check against an
#                                            open and a BUSL-1.1 crate, and the
#                                            FerroEHR check against compose files
#                                            that agree and that drift
#
# Exit 0 = every present check agrees (skips are fine). Exit 1 = a real drift.

set -euo pipefail

# The root manifest table that carries the workspace version and edition.
readonly WORKSPACE_PACKAGE='[workspace.package]'
# What a check that reads the pin matrix notes before the matrix exists.
readonly NO_MATRIX='no docs/VERSIONS.md yet, skipped'

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

fail=0
note() { printf '  %s\n' "$*"; }
bad() {
  printf '  DRIFT: %s\n' "$*" >&2
  fail=1
}

# The first whitespace-separated token of the second cell of the markdown table
# row whose first cell is ITEM, with surrounding spaces and backticks removed.
pin_of() {
  local item_name="$1" source_file="$2"
  awk -F'|' -v item="$item_name" '
    NF >= 3 {
      k = $2; v = $3
      gsub(/`/, "", k); gsub(/`/, "", v)
      gsub(/^[[:space:]]+|[[:space:]]+$/, "", k)
      gsub(/^[[:space:]]+|[[:space:]]+$/, "", v)
      if (k == item) { split(v, w, /[[:space:]]/); print w[1]; exit }
    }
  ' "$source_file"
}

# The value of KEY inside TOML table TABLE, unquoted.
toml_val() {
  local toml_table="$1" toml_key="$2" toml_file="$3"
  awk -v table="$toml_table" -v key="$toml_key" '
    /^[[:space:]]*\[/ { h = $0; gsub(/[[:space:]]/, "", h); f = (h == table); next }
    f && $0 ~ "^[[:space:]]*" key "[[:space:]]*=" {
      if (match($0, /"[^"]*"/)) { print substr($0, RSTART + 1, RLENGTH - 2); exit }
      sub(/^[^=]*=[[:space:]]*/, "")
      gsub(/[[:space:]]/, "")
      print; exit
    }
  ' "$toml_file"
}

# The version requirement of dependency NAME in MANIFEST (the root Cargo.toml
# when none is named), in either the `name = "x.y.z"` or the
# `name = { version = "x.y.z" }` form, with the `=` of an exact requirement
# dropped.
manifest_req() {
  local crate_name="$1" manifest="${2:-Cargo.toml}"
  awk -v name="$crate_name" '
    $0 ~ "^[[:space:]]*" name "[[:space:]]*=" {
      if (match($0, /version[[:space:]]*=[[:space:]]*"[^"]+"/)) {
        s = substr($0, RSTART, RLENGTH)
      } else if (match($0, /=[[:space:]]*"[^"]+"/)) {
        s = substr($0, RSTART, RLENGTH)
      } else { next }
      match(s, /"[^"]+"/)
      v = substr(s, RSTART + 1, RLENGTH - 2)
      sub(/^=/, "", v)
      print v; exit
    }
  ' "$manifest"
}

# The names of the registry dependencies MANIFEST declares, one per line: every
# key of a [dependencies], [dev-dependencies] or [build-dependencies] table
# whose value names a version. A path-only dependency names none.
manifest_deps() {
  local manifest="$1"
  awk '
    /^[[:space:]]*\[/ {
      h = $0; gsub(/[[:space:]]/, "", h)
      f = (h == "[dependencies]" || h == "[dev-dependencies]" || h == "[build-dependencies]")
      next
    }
    f && /^[[:space:]]*[A-Za-z0-9_-]+[[:space:]]*=/ {
      if ($0 !~ /=[[:space:]]*"/ && $0 !~ /version[[:space:]]*=/) next
      n = $0; sub(/^[[:space:]]*/, "", n); sub(/[[:space:]]*=.*/, "", n)
      print n
    }
  ' "$manifest"
}

# Checks every requirement of MANIFEST on a crate MATRIX pins against that pin,
# reporting each drift through `bad` and counting the agreeing ones in
# `agreed`. It runs in this shell, never a subshell, so `fail` reaches the end.
pinned_requirements() {
  local manifest="$1" matrix_file="$2" crate pin req
  agreed=0
  while IFS= read -r crate; do
    pin="$(pin_of "$crate" "$matrix_file")"
    [[ -n "$pin" ]] || continue
    req="$(manifest_req "$crate" "$manifest")"
    if [[ "$req" != "$pin" ]]; then
      bad "$crate: $manifest requires $req, docs/VERSIONS.md pins $pin"
    else
      agreed=$((agreed + 1))
    fi
  done < <(manifest_deps "$manifest")
}

# The crates published under MIT OR Apache-2.0 (owner decision 2026-12-12);
# every other first-party file stays BUSL-1.1.
readonly OPEN_CRATES=(eehrxf fhirconnect openehr-mapping-core fhir-search ferrobridge-fhirpath
  ferrobridge-validator ferrobridge-hl7v2 ferrobridge-term fhir-types hl7v2-types)
readonly DUAL='MIT OR Apache-2.0'

# Checks the licence claims of the git tree in the current directory, with the
# named crates as the open set, reporting each through `bad`. Returns 1 when
# any claim is wrong. It runs in this shell, so `fail` reaches the end.
licence_check() {
  local -a open=("$@")
  local stale=0 hit file crate dir manifest claim
  if ! grep -q 'Business Source License 1.1' LICENSE; then
    bad "LICENSE is not the Business Source License 1.1"
    stale=1
  fi
  # An MIT or Apache-2.0 claim outside the open crates is stale. Inside one,
  # only the dual form is the crate's own. The SPDX tag is anchored to the
  # start of its line, after an optional comment marker, so a header claim is
  # caught while the same text quoted inside a string literal (the emitter that
  # writes the generated headers) is not.
  # The KDS projects (FHIRconnect fixtures and the shipped OMOCL set) are modified copies of Apache-2.0 mapping-library files, so they keep that licence.
  # So do the EU profile fixtures that copy library methods; a file there of FerroBRIDGE's own design names the crate's licence.
  # A shipped eehrxf project may hold such copies too, each named Apache-2.0 in the PROVENANCE.md beside it.
  # So may a project as a release shipped it, which the tests read under the same rule.
  # The omop-cdm era scripts are the PostgreSQL form of OHDSI's Apache-2.0 SQL, so they keep it too.
  while IFS= read -r hit; do
    [[ -n "$hit" ]] || continue
    file="${hit%%:*}"
    claim="${hit#*:*:}"
    if [[ "$file" == crates/eehrxf/mappings/* || "$file" == crates/fhirconnect/tests/fixtures/released/* ]] && [[ "$claim" != *"$DUAL"* ]] &&
      grep -q '| Apache-2.0 |$' < <(grep -F "| \`$(basename "$file")\` |" "$(dirname "$file")/PROVENANCE.md" 2>/dev/null); then
      continue
    fi
    if [[ "$file" == crates/*/* ]]; then
      crate="${file#crates/}"
      crate="${crate%%/*}"
      if [[ " ${open[*]} " == *" $crate "* ]] &&
        [[ "$claim" =~ ^[[:space:]]*([/#*]+|\<!--)?[[:space:]]*SPDX-License-Identifier:\ MIT\ OR\ Apache-2\.0([[:space:]]*(--\>|\*/))?[[:space:]]*$ ||
        "$claim" == "license = \"$DUAL\"" ]]; then
        continue
      fi
    fi
    bad "stale licence claim at $hit"
    stale=1
  done < <(git grep -n -E '^[[:space:]]*([/#*]+|<!--)?[[:space:]]*SPDX-License-Identifier: (MIT|Apache-2\.0)|License-MIT|License-Apache|^license = "(MIT|Apache-2\.0)|^license:(MIT|Apache-2\.0)|image\.licenses="?(MIT|Apache)' \
    -- ':!LICENSE' ':!CHANGELOG.md' ':!changelog.d' ':!scripts/checks/versions.sh' ':(glob,exclude)**/vendor/**' \
    ':(glob,exclude)docs/specs/**' \
    ':(glob,exclude)crates/fhirconnect/tests/fixtures/projects/ferrobridge/kds_*/**' \
    ':(glob,exclude)crates/fhirconnect/tests/fixtures/projects/ferrobridge/eu_*/**' \
    ':(glob,exclude)crates/omocl/mappings/kds-person/**' \
    ':(glob,exclude)crates/omop-cdm/sql/*.sql' || true)
  # Each open crate declares the dual licence, ships both texts and no BUSL
  # LICENSE, and no file of its own keeps a BUSL-1.1 header.
  for crate in "${open[@]}"; do
    dir="crates/$crate"
    manifest="$dir/Cargo.toml"
    if [[ ! -f "$manifest" ]]; then
      bad "$manifest is missing, so its licence cannot be read"
      stale=1
      continue
    fi
    if [[ "$(toml_val '[package]' license "$manifest")" != "$DUAL" ]]; then
      bad "$manifest does not declare license = \"$DUAL\""
      stale=1
    fi
    for file in LICENSE-MIT LICENSE-APACHE; do
      if [[ ! -f "$dir/$file" ]] || ! grep -q "\"/\{0,1\}$file\"" "$manifest"; then
        bad "$dir does not ship $file in its package"
        stale=1
      fi
    done
    if [[ -e "$dir/LICENSE" ]]; then
      bad "$dir keeps a LICENSE beside its MIT and Apache-2.0 texts"
      stale=1
    fi
    while IFS= read -r hit; do
      [[ -n "$hit" ]] || continue
      bad "BUSL-1.1 claim in the open crate $crate at $hit"
      stale=1
    done < <(git grep -n -E '^[[:space:]]*([/#*]+|<!--)?[[:space:]]*SPDX-License-Identifier: BUSL-1\.1' \
      -- "$dir" ':(glob,exclude)**/vendor/**' || true)
  done
  [[ "$stale" -eq 0 ]]
}

# Every FerroEHR image the compose files name is the one its row of MATRIX
# pins, each file names both, and the two rows name one release.
# ferroehr_images MATRIX COMPOSE...
ferroehr_images() {
  local matrix="$1" cdr database file image want found
  shift
  cdr="$(pin_of "FerroEHR CDR image" "$matrix")"
  database="$(pin_of "FerroEHR CDR database image" "$matrix")"
  if [[ -z "$cdr" ]] || [[ -z "$database" ]]; then
    bad "$matrix has no 'FerroEHR CDR image' or no 'FerroEHR CDR database image' row"
    return 0
  fi
  cdr_release="${cdr%@*}"
  cdr_release="${cdr_release##*:}"
  database="${database%@*}"
  if [[ "${database##*:}" != "$cdr_release" ]]; then
    bad "$matrix pins FerroEHR $cdr_release beside the database image of ${database##*:}"
  fi
  for file in "$@"; do
    if [[ ! -f "$file" ]]; then
      bad "$file is missing, so its FerroEHR release is not compared"
      continue
    fi
    for image in "FerroEHR CDR image|ferroehr" "FerroEHR CDR database image|ferroehr-postgres"; do
      want="$(pin_of "${image%%|*}" "$matrix")"
      found="$(sed -nE "s#^[[:space:]]*image:[[:space:]]*[\"']?(ghcr\.io/ferrohealth/${image##*|}[:@][^[:space:]\"']*).*#\1#p" "$file" | sort -u)"
      if [[ -z "$found" ]]; then
        bad "$file names no ghcr.io/ferrohealth/${image##*|} image"
      elif [[ "$found" != "$want" ]]; then
        bad "${image%%|*}: $file runs $(printf '%s' "$found" | tr '\n' ' '), $matrix pins $want"
      fi
    done
  done
}

if [[ "${1:-}" == "--self-test" ]]; then
  scratch="$(mktemp -d)"
  trap 'rm -r "$scratch"' EXIT
  printf '| Item | Pin |\n|---|---|\n| %s | 0.6.0 |\n' "\`openehr-rm\`" >"$scratch/VERSIONS.md"
  printf '[dependencies]\nlibfuzzer-sys = "0.4.13"\nlocal = { path = "../x" }\nopenehr-rm = "0.6.0"\n' >"$scratch/agrees.toml"
  printf '[dependencies]\nopenehr-rm = { version = "=0.5.2" }\n' >"$scratch/drifts.toml"
  pinned_requirements "$scratch/agrees.toml" "$scratch/VERSIONS.md"
  if [[ "$fail" -ne 0 ]] || [[ "$agreed" != 1 ]]; then
    echo "versions self-test: an agreeing fuzz manifest was refused" >&2
    exit 1
  fi
  pinned_requirements "$scratch/drifts.toml" "$scratch/VERSIONS.md" 2>/dev/null
  if [[ "$fail" -eq 0 ]]; then
    echo "versions self-test: a drifted fuzz manifest passed" >&2
    exit 1
  fi
  # The licence check: a tree that agrees passes, and each wrong claim fails.
  licence_tree() {
    rm -rf "$scratch/tree"
    mkdir -p "$scratch/tree/crates/fhirconnect/src" "$scratch/tree/crates/omocl/src"
    printf 'Business Source License 1.1\n' >"$scratch/tree/LICENSE"
    printf '[package]\nname = "fhirconnect"\nlicense = "%s"\ninclude = ["src/**", "LICENSE-MIT", "LICENSE-APACHE"]\n' "$DUAL" \
      >"$scratch/tree/crates/fhirconnect/Cargo.toml"
    printf 'MIT\n' >"$scratch/tree/crates/fhirconnect/LICENSE-MIT"
    printf 'Apache\n' >"$scratch/tree/crates/fhirconnect/LICENSE-APACHE"
    printf '// SPDX-License-Identifier: %s\n' "$DUAL" >"$scratch/tree/crates/fhirconnect/src/lib.rs"
    printf '[package]\nname = "omocl"\nlicense.workspace = true\n' >"$scratch/tree/crates/omocl/Cargo.toml"
    printf '// SPDX-License-Identifier: BUSL-1.1\n' >"$scratch/tree/crates/omocl/src/lib.rs"
  }
  licence_run() {
    (cd "$scratch/tree" && git init -q && git add -A && licence_check fhirconnect) >/dev/null 2>&1
  }
  licence_tree
  if ! licence_run; then
    echo "versions self-test: an open crate under $DUAL was refused" >&2
    exit 1
  fi
  for case in busl-crate-claims-dual open-crate-claims-busl open-manifest-apache busl-manifest-dual open-crate-keeps-license; do
    licence_tree
    case "$case" in
      busl-crate-claims-dual)
        printf '// SPDX-License-Identifier: %s\n' "$DUAL" >"$scratch/tree/crates/omocl/src/lib.rs" ;;
      open-crate-claims-busl)
        printf '// SPDX-License-Identifier: BUSL-1.1\n' >"$scratch/tree/crates/fhirconnect/src/x.rs" ;;
      open-manifest-apache)
        sed -i.bak 's/^license = .*/license = "Apache-2.0"/' "$scratch/tree/crates/fhirconnect/Cargo.toml" ;;
      busl-manifest-dual)
        sed -i.bak "s/^license.workspace = true/license = \"$DUAL\"/" "$scratch/tree/crates/omocl/Cargo.toml" ;;
      open-crate-keeps-license)
        printf 'Business Source License 1.1\n' >"$scratch/tree/crates/fhirconnect/LICENSE" ;;
      *) ;;
    esac
    if licence_run; then
      echo "versions self-test: the licence check passed $case" >&2
      exit 1
    fi
  done
  # The FerroEHR check: compose files on the pinned release pass, and another
  # tag, another digest, a missing image and two releases in the rows fail.
  ferroehr_tree() {
    printf '| Item | Pin |\n|---|---|\n| FerroEHR CDR image | ghcr.io/ferrohealth/ferroehr:6.0.0@sha256:aa |\n| FerroEHR CDR database image | ghcr.io/ferrohealth/ferroehr-postgres:%s@sha256:bb |\n' "$1" >"$scratch/cdr.md"
    printf 'services:\n  db:\n    image: %s\n  cdr:\n    image: %s\n' "$2" "$3" >"$scratch/cdr.yaml"
    fail=0
    ferroehr_images "$scratch/cdr.md" "$scratch/cdr.yaml" 2>/dev/null
  }
  db=ghcr.io/ferrohealth/ferroehr-postgres cdr=ghcr.io/ferrohealth/ferroehr
  ferroehr_tree 6.0.0 "$db:6.0.0@sha256:bb" "$cdr:6.0.0@sha256:aa"
  if [[ "$fail" -ne 0 ]]; then
    echo "versions self-test: compose files on the pinned FerroEHR were refused" >&2
    exit 1
  fi
  for case in "6.0.0 $db:6.0.0@sha256:bb $cdr:5.9.0@sha256:aa" \
    "6.0.0 $db:6.0.0@sha256:cc $cdr:6.0.0@sha256:aa" \
    "6.0.0 $db:6.0.0@sha256:bb postgres:19" \
    "5.9.0 $db:5.9.0@sha256:bb $cdr:6.0.0@sha256:aa"; do
    read -r row_release db_image cdr_image <<<"$case"
    ferroehr_tree "$row_release" "$db_image" "$cdr_image"
    if [[ "$fail" -eq 0 ]]; then
      echo "versions self-test: a drifted FerroEHR passed: $case" >&2
      exit 1
    fi
  done
  echo "versions self-test: OK"
  exit 0
fi

# The `default:` of composite-action input KEY, unquoted. An input key sits at
# two spaces of indentation and its own keys at four, which is what the exact
# prefix comparisons below rely on.
action_default() {
  local input="$1" action_file="$2"
  awk -v key="  $input:" '
    $0 == key { inside = 1; next }
    inside && index($0, "    default:") == 1 {
      sub(/^[[:space:]]*default:[[:space:]]*/, "")
      gsub(/"/, "")
      gsub(/[[:space:]]/, "")
      print
      exit
    }
    inside && $0 ~ /^[^[:space:]]/ { exit }
  ' "$action_file"
}

echo "== specification pins (docs/architecture.md <-> docs/VERSIONS.md)"
if [[ -f docs/architecture.md ]] && [[ -f docs/VERSIONS.md ]]; then
  agreed=0
  for item in "FHIRconnect" "FHIR" "OMOCL" "OMOP CDM" "openEHR ITS-REST" "openEHR RM"; do
    arch="$(pin_of "$item" docs/architecture.md)"
    matrix="$(pin_of "$item" docs/VERSIONS.md)"
    if [[ -z "$arch" ]]; then
      bad "docs/architecture.md has no '$item' pin row"
    elif [[ -z "$matrix" ]]; then
      bad "docs/VERSIONS.md has no '$item' pin row"
    elif [[ "$arch" != "$matrix" ]]; then
      bad "$item: docs/architecture.md says $arch, docs/VERSIONS.md pins $matrix"
    else
      agreed=$((agreed + 1))
    fi
  done
  [[ "$agreed" -eq 6 ]] && note "OK: all six specification pins agree"
else
  note "no docs/architecture.md or docs/VERSIONS.md yet, skipped"
fi

echo "== openEHR RM generation (docs/VERSIONS.md <-> hand-written openehr_rm::v1_N paths)"
if [[ -f docs/VERSIONS.md ]]; then
  rm_row="$(grep -E '^\| openEHR RM \|' docs/VERSIONS.md || true)"
  generation="$(grep -oE 'openehr_rm::v1_[0-9]+' <<<"$rm_row" | head -n1 || true)"
  if [[ -z "$generation" ]]; then
    bad "docs/VERSIONS.md: the openEHR RM row names no openehr_rm::v1_N generation"
  else
    strays=0
    while IFS= read -r file; do
      # A generated file follows its generator, which is checked on its own.
      grep -q '@generated' < <(head -n1 "$file") && continue
      while IFS= read -r used; do
        if [[ "$used" != "$generation" ]]; then
          bad "$file names $used, the openEHR RM row of docs/VERSIONS.md records $generation"
          strays=$((strays + 1))
        fi
      done < <(grep -oE 'openehr_rm::v1_[0-9]+' "$file" | sort -u)
    done < <(git ls-files -z -- 'app/*.rs' 'crates/*.rs' 'tools/*.rs' | xargs -0 grep -lE 'openehr_rm::v1_[0-9]+' || true)
    [[ "$strays" -eq 0 ]] && note "OK: every hand-written openehr_rm path names $generation"
  fi
else
  note "$NO_MATRIX"
fi

echo "== model crate pins (docs/architecture.md <-> docs/VERSIONS.md <-> Cargo.toml)"
if [[ -f docs/architecture.md ]] && [[ -f docs/VERSIONS.md ]]; then
  for crate in fhir-types openehr-base openehr-rm openehr-its openehr-query; do
    arch="$(pin_of "$crate" docs/architecture.md)"
    matrix="$(pin_of "$crate" docs/VERSIONS.md)"
    if [[ -z "$arch" ]]; then
      bad "docs/architecture.md has no $crate row"
      continue
    elif [[ -z "$matrix" ]]; then
      bad "docs/VERSIONS.md has no $crate row"
      continue
    elif [[ "$arch" != "$matrix" ]]; then
      bad "$crate: docs/architecture.md says $arch, docs/VERSIONS.md pins $matrix"
      continue
    fi
    note "OK: $crate $matrix (architecture and matrix agree)"
    if [[ -f Cargo.toml ]]; then
      req="$(manifest_req "$crate")"
      if [[ -z "$req" ]]; then
        note "root Cargo.toml has no $crate requirement yet, skipped"
      elif [[ "$req" != "$matrix" ]]; then
        bad "$crate: root Cargo.toml requires $req, docs/VERSIONS.md pins $matrix"
      else
        note "OK: root Cargo.toml requires $crate $req"
      fi
    else
      note "no root Cargo.toml yet, skipped the $crate requirement"
    fi
  done
else
  note "no docs/architecture.md or docs/VERSIONS.md yet, skipped"
fi

echo "== dependency crate pins (docs/VERSIONS.md <-> Cargo.toml)"
if [[ -f docs/VERSIONS.md ]] && [[ -f Cargo.toml ]]; then
  agreed=0
  for crate in testcontainers tokio-postgres sqlx; do
    matrix="$(pin_of "$crate" docs/VERSIONS.md)"
    req="$(manifest_req "$crate")"
    if [[ -z "$matrix" ]]; then
      bad "docs/VERSIONS.md has no $crate row"
    elif [[ -z "$req" ]]; then
      bad "root Cargo.toml has no $crate requirement"
    elif [[ "$req" != "$matrix" ]]; then
      bad "$crate: root Cargo.toml requires $req, docs/VERSIONS.md pins $matrix"
    else
      agreed=$((agreed + 1))
    fi
  done
  [[ "$agreed" -eq 3 ]] && note "OK: all three dependency crate pins agree"
else
  note "no docs/VERSIONS.md or root Cargo.toml yet, skipped"
fi

echo "== toolchain (rust-toolchain.toml and Cargo.toml <-> docs/VERSIONS.md)"
if [[ -f rust-toolchain.toml ]]; then
  chan="$(toml_val "[toolchain]" channel rust-toolchain.toml)"
  pin="$(pin_of "Rust toolchain" docs/VERSIONS.md)"
  if [[ -z "$chan" ]]; then
    bad "rust-toolchain.toml has no [toolchain] channel"
  elif [[ -z "$pin" ]]; then
    bad "docs/VERSIONS.md has no 'Rust toolchain' row"
  elif [[ "$chan" != "$pin" ]]; then
    bad "toolchain: rust-toolchain.toml channel is $chan, docs/VERSIONS.md pins $pin"
  else
    note "OK: the toolchain is $chan"
  fi
else
  note "no rust-toolchain.toml yet, skipped"
fi

if [[ -f Cargo.toml ]]; then
  edition="$(toml_val "$WORKSPACE_PACKAGE" edition Cargo.toml)"
  msrv="$(toml_val "$WORKSPACE_PACKAGE" rust-version Cargo.toml)"
  resolver="$(toml_val "[workspace]" resolver Cargo.toml)"
  check_row() {
    local label="$1" found="$2" row="$3"
    local want
    want="$(pin_of "$row" docs/VERSIONS.md)"
    if [[ -z "$found" ]]; then
      note "root Cargo.toml has no $label yet, skipped"
    elif [[ -z "$want" ]]; then
      bad "docs/VERSIONS.md has no '$row' row"
    elif [[ "$found" != "$want" ]]; then
      bad "$label: root Cargo.toml says $found, docs/VERSIONS.md pins $want"
    else
      note "OK: $label is $found"
    fi
  }
  check_row edition "$edition" "Edition"
  check_row rust-version "$msrv" "MSRV"
  check_row resolver "$resolver" "Cargo resolver"
else
  note "no root Cargo.toml yet, skipped the edition, MSRV and resolver rows"
fi

echo "== product version (CITATION.cff <-> docs/VERSIONS.md <-> Cargo.toml)"
if [[ -f CITATION.cff ]]; then
  cff="$(sed -nE 's/^version:[[:space:]]*//p' CITATION.cff | head -n1 | tr -d '"'\''[:space:]')"
  matrix_ver="$(pin_of "Product version" docs/VERSIONS.md)"
  if [[ -z "$cff" ]]; then
    bad "CITATION.cff has no version"
  elif [[ -z "$matrix_ver" ]]; then
    bad "docs/VERSIONS.md has no 'Product version' row"
  elif [[ "$cff" != "$matrix_ver" ]]; then
    bad "product version: CITATION.cff says $cff, docs/VERSIONS.md pins $matrix_ver"
  else
    note "OK: CITATION.cff and docs/VERSIONS.md both name $cff"
  fi
  if [[ -f Cargo.toml ]]; then
    cargo_ver="$(toml_val "$WORKSPACE_PACKAGE" version Cargo.toml)"
    if [[ -z "$cargo_ver" ]]; then
      bad "root Cargo.toml has no [workspace.package] version"
    elif [[ -n "$cff" ]] && [[ "$cff" != "$cargo_ver" ]]; then
      bad "product version: CITATION.cff says $cff, root Cargo.toml says $cargo_ver"
    else
      note "OK: root Cargo.toml names $cargo_ver"
    fi
  else
    note "no root Cargo.toml yet, skipped its version"
  fi
else
  note "no CITATION.cff yet, skipped"
fi

echo "== release pages (README.md, website/ <-> CHANGELOG.md and the product version)"
release_ver="$(toml_val "$WORKSPACE_PACKAGE" version Cargo.toml 2>/dev/null || true)"
release_date=""
if [[ -n "$release_ver" ]] && [[ -f CHANGELOG.md ]]; then
  release_date="$(sed -nE "s/^## \\[${release_ver//./\\.}\\] - ([0-9]{4}-[0-9]{2}-[0-9]{2})\$/\\1/p" CHANGELOG.md | head -n1)"
fi
# The release a page claims, or the claims, one per line: each pattern is
# matched against the page with its lines joined, so a claim may wrap.
page_claims() {
  local page="$1" pattern="$2"
  tr '\n' ' ' <"$page" | grep -oE "$pattern" || true
}
release_claim() {
  local file="$1" what="$2" pattern="$3" expected="$4" claims claim
  claims="$(page_claims "$file" "$pattern")"
  if [[ -z "$claims" ]]; then
    bad "release pages: $file has no release claim for $what"
    return
  fi
  local agree=1
  while IFS= read -r claim; do
    if [[ "$(printf '%s' "$claim" | tr -s ' ')" != "$expected" ]]; then
      bad "release pages: $file says '$claim' for $what, expected '$expected'"
      agree=0
    fi
  done <<<"$claims"
  if [[ "$agree" = 1 ]]; then note "OK: $file, $what"; fi
}
if [[ -z "$release_ver" ]]; then
  note "no root Cargo.toml version, skipped"
elif [[ -z "$release_date" ]]; then
  bad "release pages: CHANGELOG.md has no '## [$release_ver] - YYYY-MM-DD' section"
else
  v="v$release_ver"
  tag="https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/v[0-9.]+"
  if [[ -f README.md ]]; then
    release_claim README.md "the latest release" \
      "The latest release is \[v[0-9.]+\]\($tag\), cut on [0-9-]+\." \
      "The latest release is [$v](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/$v), cut on $release_date."
    release_claim README.md "the image tag" \
      'ghcr\.io/ferrohealth/ferrobridge:[0-9.]+`' \
      "ghcr.io/ferrohealth/ferrobridge:$release_ver\`"
  fi
  order=website/book/src/operate/releases.md
  if [[ -f "$order" ]]; then
    release_claim "$order" "the row of $v" \
      "\| \[${v//./\\.}\]\($tag\) \| [0-9-]+ \|" \
      "| [$v](https://github.com/FerroHEALTH/FerroBRIDGE/releases/tag/$v) | $release_date |"
  fi
fi

echo "== CI tool pins (.github/workflows/ci.yml <-> docs/VERSIONS.md)"
if [[ -f .github/workflows/ci.yml ]]; then
  # The version each analyzer is pinned to in the workflow: an installer
  # `tool: name@version` line, or the tag of a digest-pinned image.
  ci_tool_pin() {
    local tool_name="$1"
    case "$tool_name" in
    zizmor | shellcheck | sqlx-cli | cargo-deny)
      sed -nE "s|^[[:space:]]*tool:[[:space:]]*$tool_name@([^[:space:]]+).*|\1|p" \
        .github/workflows/ci.yml | head -n1
      ;;
    actionlint)
      sed -nE 's|^[[:space:]]*rhysd/actionlint:([^@[:space:]]+)@sha256:.*|\1|p' \
        .github/workflows/ci.yml | head -n1
      ;;
    hadolint)
      sed -nE 's|^[[:space:]]*hadolint/hadolint:v([^@[:space:]]+)@sha256:.*|\1|p' \
        .github/workflows/ci.yml | head -n1
      ;;
    *) ;;
    esac
  }
  for tool in zizmor actionlint shellcheck hadolint sqlx-cli cargo-deny; do
    want="$(pin_of "$tool" docs/VERSIONS.md)"
    found="$(ci_tool_pin "$tool")"
    if [[ -z "$want" ]]; then
      bad "docs/VERSIONS.md has no '$tool' row"
    elif [[ -z "$found" ]]; then
      bad ".github/workflows/ci.yml pins no $tool version"
    elif [[ "$found" != "$want" ]]; then
      bad "$tool: ci.yml pins $found, docs/VERSIONS.md pins $want"
    else
      note "OK: $tool $found"
    fi
  done

  # The CLI that writes the query metadata and the crate that reads it are
  # released together, so they carry one version.
  cli="$(pin_of sqlx-cli docs/VERSIONS.md)"
  crate="$(pin_of sqlx docs/VERSIONS.md)"
  if [[ -n "$cli" ]] && [[ "$cli" != "$crate" ]]; then
    bad "sqlx-cli is pinned at $cli, the sqlx crate at $crate"
  fi

  ci_pg="$(sed -nE 's|^[[:space:]]*image:[[:space:]]*(postgres:[^[:space:]]+)[[:space:]]*$|\1|p' .github/workflows/ci.yml | head -n1)"
  want_pg="$(pin_of "PostgreSQL image" docs/VERSIONS.md)"
  if [[ -z "$ci_pg" ]]; then
    bad ".github/workflows/ci.yml has no digest-pinned postgres service image"
  elif [[ "$ci_pg" != "$want_pg" ]]; then
    bad "sqlx-offline service: ci.yml runs $ci_pg, docs/VERSIONS.md pins $want_pg"
  else
    note "OK: the sqlx-offline service runs $ci_pg"
  fi
else
  note "no .github/workflows/ci.yml yet, skipped"
fi

echo "== release and fuzz tool pins (.github/workflows/{release-*,fuzz}.yml <-> docs/VERSIONS.md)"
# Every version of TOOL that the release workflows install, deduplicated, so a
# tool named in both files has to carry the same pin in both.
release_tool_pins() {
  local tool="$1" wf
  for wf in .github/workflows/release-build.yml .github/workflows/release-image.yml .github/workflows/release-console.yml .github/workflows/fuzz.yml; do
    [[ -f "$wf" ]] || continue
    # An installer `tool: name@version` line, or a checksummed `cargo install`.
    sed -nE -e "s|^[[:space:]]*tool:[[:space:]]*${tool}@([^[:space:]]+).*|\\1|p" \
      -e "s|.*cargo install --locked ${tool} --version ([^[:space:]]+).*|\\1|p" "$wf"
  done | sort -u
}

if [[ -f .github/workflows/release-build.yml ]] || [[ -f .github/workflows/release-image.yml ]]; then
  agreed=0
  release_tools=(cargo-auditable cargo-cyclonedx syft cargo-fuzz)
  for tool in "${release_tools[@]}"; do
    want="$(pin_of "$tool" docs/VERSIONS.md)"
    found="$(release_tool_pins "$tool")"
    if [[ -z "$want" ]]; then
      bad "docs/VERSIONS.md has no '$tool' row"
    elif [[ -z "$found" ]]; then
      bad "the release workflows pin no $tool version"
    elif [[ "$(printf '%s\n' "$found" | wc -l | tr -d '[:space:]')" != "1" ]]; then
      bad "$tool: the release workflows disagree ($(printf '%s' "$found" | tr '\n' ' '))"
    elif [[ "$found" != "$want" ]]; then
      bad "$tool: the release workflows pin $found, docs/VERSIONS.md pins $want"
    else
      agreed=$((agreed + 1))
      note "OK: $tool $found"
    fi
  done
  [[ "$agreed" -eq "${#release_tools[@]}" ]] && note "OK: all ${#release_tools[@]} release tool pins agree"
else
  note "no release-build.yml or release-image.yml yet, skipped"
fi

echo "== trivy (.github/workflows/{release,scan-and-tag,image-scan}.yml <-> docs/VERSIONS.md)"
trivy_want="$(pin_of trivy docs/VERSIONS.md)"
trivy_seen=0
for wf in .github/workflows/release.yml .github/workflows/scan-and-tag.yml .github/workflows/image-scan.yml; do
  [[ -f "$wf" ]] || continue
  found="$(sed -nE 's|^[[:space:]]*TRIVY_VERSION:[[:space:]]*"([^"]+)".*|\1|p' "$wf" | sort -u)"
  if [[ -z "$found" ]]; then
    bad "$wf pins no TRIVY_VERSION"
  elif [[ "$(printf '%s\n' "$found" | wc -l | tr -d '[:space:]')" != "1" ]]; then
    bad "trivy: $wf pins more than one version ($(printf '%s' "$found" | tr '\n' ' '))"
  elif [[ -z "$trivy_want" ]]; then
    bad "docs/VERSIONS.md has no 'trivy' row"
  elif [[ "$found" != "$trivy_want" ]]; then
    bad "trivy: $wf pins $found, docs/VERSIONS.md pins $trivy_want"
  else
    trivy_seen=$((trivy_seen + 1))
    note "OK: trivy $found ($wf)"
  fi
done
[[ "$trivy_seen" -gt 0 ]] || note "no workflow installs trivy yet, skipped"
if [[ -n "$trivy_want" ]]; then
  if trivy_sha="$(bash scripts/release/install-trivy.sh --sha256 "$trivy_want" 2>/dev/null)"; then
    note "OK: trivy $trivy_want is pinned by sha256 in scripts/release/install-trivy.sh ($trivy_sha)"
  else
    bad "trivy: scripts/release/install-trivy.sh pins no sha256 for $trivy_want"
  fi
fi

echo "== the console's stack (Cargo.toml, package.json, .node-version <-> docs/VERSIONS.md)"
if [[ -f app/ferrobridge-console/package.json ]]; then
  # Compares FOUND, read from WHERE, with the docs/VERSIONS.md row ROW.
  console_pin() {
    local row="$1" found="$2" where="$3" want
    want="$(pin_of "$row" docs/VERSIONS.md)"
    want="${want#=}"
    if [[ -z "$want" ]]; then
      bad "docs/VERSIONS.md has no '$row' row"
    elif [[ -z "$found" ]]; then
      bad "$where pins no $row version"
    elif [[ "$found" != "$want" ]]; then
      bad "$row: $where pins $found, docs/VERSIONS.md pins $want"
    else
      note "OK: $row $found ($where)"
    fi
  }
  package=app/ferrobridge-console/package.json
  console_pin "Laravel for Rust (laravel-rust)" "$(manifest_req laravel-rust)" "the root Cargo.toml"
  console_pin "FerroUI (@ferrohealth/ui)" "$(jq -r '.dependencies["@ferrohealth/ui"] // empty' "$package")" "$package"
  console_pin Playwright "$(jq -r '.devDependencies["@playwright/test"] // empty' "$package")" "$package"
  console_pin Node.js "$(tr -d '[:space:]' < app/ferrobridge-console/.node-version)" app/ferrobridge-console/.node-version
else
  note "no app/ferrobridge-console/package.json yet, skipped"
fi

echo "== docs toolchain (.github/actions/docs-toolchain <-> docs/VERSIONS.md)"
action=.github/actions/docs-toolchain/action.yml
if [[ -f "$action" ]]; then
  agreed=0
  for tool in mdbook mdbook-toc mdbook-mermaid; do
    if [[ "$tool" = mdbook ]]; then row=mdBook; else row="$tool"; fi
    found="$(action_default "$tool-version" "$action")"
    want="$(pin_of "$row" docs/VERSIONS.md)"
    if [[ -z "$found" ]]; then
      bad "$action has no $tool-version default"
    elif [[ -z "$want" ]]; then
      bad "docs/VERSIONS.md has no '$row' row"
    elif [[ "$found" != "$want" ]]; then
      bad "$tool: $action installs $found, docs/VERSIONS.md pins $want"
    else
      agreed=$((agreed + 1))
    fi
  done
  [[ "$agreed" -eq 3 ]] && note "OK: the three docs-toolchain pins agree"
else
  note "no $action yet, skipped"
fi

echo "== container images (tools/ferrobridge-testkit <-> docs/VERSIONS.md)"
harness=tools/ferrobridge-testkit/src/containers.rs
if [[ -f "$harness" ]] && [[ -f docs/VERSIONS.md ]]; then
  # The repository, tag and digest of the PinnedImage literal named CONST,
  # composed into the one reference the matrix row carries.
  image_pin_of() {
    local image_name="$1" source_file="$2"
    awk -v name="$image_name" '
      $0 ~ "^pub const " name ": PinnedImage = PinnedImage \\{" { inside = 1; next }
      inside {
        if ($0 ~ /^\};/) { exit }
        if (match($0, /repository: "[^"]+"/)) { repo = substr($0, RSTART + 13, RLENGTH - 14) }
        if (match($0, /tag: "[^"]+"/)) { tag = substr($0, RSTART + 6, RLENGTH - 7) }
        if (match($0, /digest: "[^"]+"/)) { digest = substr($0, RSTART + 9, RLENGTH - 10) }
      }
      END { if (repo != "" && tag != "" && digest != "") print repo ":" tag "@" digest }
    ' "$source_file"
  }

  agreed=0
  expected=0
  for image in \
    "PostgreSQL image|POSTGRES" \
    "FerroEHR CDR image|CDR" \
    "FerroEHR CDR database image|CDR_POSTGRES" \
    "FerroTERM terminology server image|TERMINOLOGY" \
    "FerroSMART authorization server image|FERROSMART" \
    "FerroPIX identity source image|FERROPIX"; do
    item="${image%%|*}"
    constant="${image##*|}"
    expected=$((expected + 1))
    want="$(pin_of "$item" docs/VERSIONS.md)"
    found="$(image_pin_of "$constant" "$harness")"
    if [[ -z "$want" ]]; then
      bad "docs/VERSIONS.md has no '$item' row"
    elif [[ -z "$found" ]]; then
      bad "$harness has no $constant PinnedImage with a repository, tag and digest"
    elif [[ "$found" != "$want" ]]; then
      bad "$item: $harness pins $found, docs/VERSIONS.md pins $want"
    else
      agreed=$((agreed + 1))
    fi
  done
  [[ "$agreed" -eq "$expected" ]] && note "OK: all $expected container image pins agree"
else
  note "no $harness yet, skipped"
fi

echo "== container recipes and quickstart (docker/Dockerfile, docker/console/Dockerfile, compose.yaml <-> docs/VERSIONS.md)"
# The bridge image and the console image build on the one base the matrix
# pins, so a bump moves both FROM lines or this fails.
for recipe in docker/Dockerfile docker/console/Dockerfile; do
  if [[ ! -f "$recipe" ]] || [[ ! -f docs/VERSIONS.md ]]; then
    note "no $recipe yet, skipped"
    continue
  fi
  base="$(sed -nE 's|^FROM[[:space:]]+([^[:space:]]+).*|\1|p' "$recipe" | head -n1)"
  want_base="$(pin_of "Container base image" docs/VERSIONS.md)"
  if [[ -z "$base" ]]; then
    bad "$recipe has no FROM"
  elif [[ -z "$want_base" ]]; then
    bad "docs/VERSIONS.md has no 'Container base image' row"
  elif [[ "$base" != "$want_base" ]]; then
    bad "base image: $recipe builds on $base, docs/VERSIONS.md pins $want_base"
  else
    note "OK: $recipe builds on $base"
  fi
  # The digest belongs to the FROM alone; the base.name label names the tag it
  # came from, so a bump that moves one and not the other is caught here.
  label_base="$(sed -nE 's|.*org\.opencontainers\.image\.base\.name="([^"]+)".*|\1|p' "$recipe" | head -n1)"
  if [[ -n "$label_base" ]] && [[ "${base%%@*}" != "$label_base" ]]; then
    bad "base image: the base.name label of $recipe says $label_base, the FROM is ${base%%@*}"
  fi
done

if [[ -f compose.yaml ]] && [[ -f docs/VERSIONS.md ]]; then
  # Every ferrobridge image reference in the quickstart, the console's
  # included, carries the same tag default, so the set is collapsed and a
  # second value is drift by itself.
  tags="$(sed -nE 's|^[[:space:]]*image:[[:space:]]*ghcr\.io/ferrohealth/ferrobridge(-console)?:\$\{[A-Za-z_][A-Za-z0-9_]*:-([^}]+)\}[[:space:]]*$|\2|p' compose.yaml | sort -u)"
  count="$(printf '%s\n' "$tags" | grep -c . || true)"
  matrix_product="$(pin_of "Product version" docs/VERSIONS.md)"
  if [[ "$count" -eq 0 ]]; then
    bad "compose.yaml has no ghcr.io/ferrohealth/ferrobridge image tag default"
  elif [[ "$count" -ne 1 ]]; then
    bad "compose.yaml names more than one ferrobridge tag default: $(printf '%s' "$tags" | tr '\n' ' ')"
  elif [[ "$tags" != "$matrix_product" ]]; then
    bad "quickstart tag: compose.yaml pulls $tags, docs/VERSIONS.md pins the product version $matrix_product"
  else
    note "OK: the quickstart pulls $tags"
    if [[ -f Cargo.toml ]]; then
      workspace_ver="$(toml_val "$WORKSPACE_PACKAGE" version Cargo.toml)"
      if [[ -z "$workspace_ver" ]]; then
        note "root Cargo.toml has no [workspace.package] version yet, skipped"
      elif [[ "$tags" != "$workspace_ver" ]]; then
        bad "quickstart tag: compose.yaml pulls $tags, root Cargo.toml is at $workspace_ver"
      else
        note "OK: the quickstart tag matches the workspace version"
      fi
    else
      note "no root Cargo.toml yet, skipped the quickstart tag comparison"
    fi
  fi

  cdm_image="$(sed -nE 's|^[[:space:]]*image:[[:space:]]*(postgres:[^[:space:]]+)[[:space:]]*$|\1|p' compose.yaml | head -n1)"
  want_pg="$(pin_of "PostgreSQL image" docs/VERSIONS.md)"
  if [[ -z "$cdm_image" ]]; then
    bad "compose.yaml has no digest-pinned postgres image"
  elif [[ -z "$want_pg" ]]; then
    bad "docs/VERSIONS.md has no 'PostgreSQL image' row"
  elif [[ "$cdm_image" != "$want_pg" ]]; then
    bad "CDM image: compose.yaml runs $cdm_image, docs/VERSIONS.md pins $want_pg"
  else
    note "OK: the CDM service runs $cdm_image"
  fi

  caddy_image="$(sed -nE 's|^[[:space:]]*image:[[:space:]]*(caddy:[^[:space:]]+)[[:space:]]*$|\1|p' compose.caddy.yaml | sort -u)"
  want_caddy="$(pin_of "Caddy image" docs/VERSIONS.md)"
  want_caddy_version="$(pin_of "Caddy" docs/VERSIONS.md)"
  if [[ -z "$want_caddy" ]]; then
    bad "docs/VERSIONS.md has no 'Caddy image' row"
  elif [[ "$caddy_image" != "$want_caddy" ]]; then
    bad "Caddy image: compose.caddy.yaml runs $caddy_image, docs/VERSIONS.md pins $want_caddy"
  elif [[ "$want_caddy" != "caddy:$want_caddy_version-alpine@sha256:"* ]]; then
    bad "Caddy: docs/VERSIONS.md pins $want_caddy_version beside the image $want_caddy"
  else
    note "OK: the Caddy overlay runs $caddy_image"
  fi
else
  note "no compose.yaml yet, skipped"
fi

echo "== one FerroEHR (compose.quickstart.yaml, e2e/family/compose.yaml <-> docs/VERSIONS.md)"
before="$fail"
fail=0
ferroehr_images docs/VERSIONS.md compose.quickstart.yaml e2e/family/compose.yaml
[[ "$fail" -eq 0 ]] && note "OK: the quickstart and the family demo run FerroEHR $cdr_release"
[[ "$before" -eq 0 ]] || fail="$before"

echo "== vendored corpora (docs/specs/*/PROVENANCE.md and the vendored fixtures <-> docs/VERSIONS.md)"
# A corpus row carries the repository and its commit or immutable tag in one
# cell, so this reads the whole cell rather than its first token.
pin_cell_of() {
  local item_name="$1" source_file="$2"
  awk -F'|' -v item="$item_name" '
    NF >= 3 {
      k = $2; v = $3
      gsub(/`/, "", k); gsub(/`/, "", v)
      gsub(/^[[:space:]]+|[[:space:]]+$/, "", k)
      gsub(/^[[:space:]]+|[[:space:]]+$/, "", v)
      if (k == item) { print v; exit }
    }
  ' "$source_file"
}

# The reference a pin cell names: its first 40-hex token, else the token after
# the word `tag`, else the token after the words `pin-set digest`, which a
# corpus pinned file by file carries (scripts/vendor/lib/pinned.sh).
pinned_ref_of() {
  local text="$1"
  awk '{
    for (i = 1; i <= NF; i++) if ($i ~ /^[0-9a-f]{40}$/) { print $i; exit }
    for (i = 1; i < NF; i++) if ($i == "tag") { t = $(i + 1); gsub(/[,.;:]+$/, "", t); print t; exit }
    for (i = 1; i + 1 < NF; i++) if ($i == "pin-set" && $(i + 1) == "digest") { t = $(i + 2); gsub(/[,.;:]+$/, "", t); print t; exit }
  }' <<< "$text"
}

corpora="docs/specs/fhirconnect|FHIRconnect specification source
crates/fhirconnect/tests/fixtures/rest-api|FHIRconnect specification source
docs/specs/fhirconnect-mapping-lib|FHIRconnect mapping library (corpus, never an oracle)
docs/specs/omocl|OMOCL corpus
docs/specs/omop-cdm|OMOP CDM definitions and PostgreSQL DDL
docs/specs/dqd|OHDSI Data Quality Dashboard
docs/specs/fhir-to-omop-suite|HL7 FHIR to OMOP reference test suite
docs/specs/its-rest|openEHR ITS-REST OpenAPI
docs/specs/openehr-rm/release-1.1.0|openEHR Reference Model class definitions (Release 1.1.0)
docs/specs/openehr-rm/development|openEHR Reference Model class definitions (development)
docs/specs/ietf-oauth|IETF OAuth RFCs
docs/specs/entra-docs|Microsoft Entra documentation
docs/specs/keycloak-docs|Keycloak documentation
docs/specs/fhirpath-tests|FHIRPath test suite (R4)
docs/specs/eu-xtehr-models|Xt-EHR EHDS Logical Information Models
docs/specs/eu-hl7-base|HL7 Europe Base and Core
docs/specs/eu-hl7-eps|HL7 Europe Patient Summary
docs/specs/eu-hl7-mpd|HL7 Europe Medication Prescription and Dispense
docs/specs/eu-hl7-laboratory|HL7 Europe Laboratory Report
docs/specs/eu-hl7-imaging|HL7 Europe Imaging Report
docs/specs/eu-hl7-hdr|HL7 Europe Hospital Discharge Report
docs/specs/ehdsi-mvc|MyHealth@EU Master Value Sets Catalogue
docs/specs/ehdsi-imaging|MyHealth@EU Imaging
docs/specs/ehdsi-ci-builds|MyHealth@EU CI builds
docs/specs/ehdsi-euvac|MyHealth@EU Vaccination
docs/specs/fr-ans|HL7 France FR Core
docs/specs/fhir-r4|FHIR R4 core specification pages
crates/ferrobridge-fhirpath/vendor/ucum|UCUM essence
app/ferrobridge-server/tests/fixtures/ferropulse|FerroPULSE report envelope v2
tools/ferrobridge-testkit/fixtures/opt/kds|KDS Diagnose operational template (fixture)
tools/ferrobridge-testkit/fixtures/opt/kds-person|KDS Person operational template (fixture)
crates/eehrxf/templates/kds-laborauftrag|KDS Laborauftrag operational template (fixture)
tools/ferrobridge-testkit/fixtures/opt/kds-fall-einfach|KDS Fall einfach operational template (fixture)
crates/eehrxf/templates/kds-laborbericht|KDS Laborbericht operational template (fixture)
tools/ferrobridge-testkit/fixtures/opt/kds-medikationseintrag|KDS Medikationseintrag operational template (fixture)
tools/ferrobridge-testkit/fixtures/opt/kds-medikamentenverabreichungen|KDS Medikamentenverabreichungen operational template (fixture)
tools/ferrobridge-testkit/fixtures/opt/kds-person-pseudonymisiert|KDS Person Pseudonymisiert operational template (fixture)
tools/ferrobridge-testkit/fixtures/opt/kds-prozedur|KDS Prozedur operational template (fixture)
tools/ferrobridge-testkit/fixtures/opt/kds-studienteilnahme|KDS Studienteilnahme operational template (fixture)
tools/ferrobridge-testkit/fixtures/opt/kds-todesursache|KDS Todesursache operational template (fixture)
tools/ferrobridge-testkit/fixtures/opt/kds-vitalstatus|KDS Vitalstatus operational template (fixture)
crates/eehrxf/templates/ckm/medication|CKM medication archetypes (fixture)
crates/eehrxf/templates/ckm/library|CKM library archetypes (fixture)
crates/eehrxf/templates/ckm/hl7v2-xml|CKM archetypes of the HL7 v2 templates (XML)
tools/ferrobridge-testkit/fixtures/ckm/highmed|CKM HiGHmed archetypes (fixture)
crates/eehrxf/templates/ckm/imaging|CKM imaging archetypes (fixture)
crates/eehrxf/templates/ckm/ehds|CKM EHDS archetypes (fixture)
crates/eehrxf/templates/ckm/discharge|CKM discharge archetypes (fixture)
crates/eehrxf/templates/ckm/test-report|CKM medical test report archetypes (fixture)
tools/fhir-codegen/vendor/hl7-v2ig|HL7 v2 definitions (v2ig source of truth, never committed)
tools/fhir-codegen/vendor/hl7-v2ig|HL7 v2+ licence page
tools/fhir-codegen/vendor/hl7-v2-legacy|HL7 v2 legacy tables (NIST IGAMT export, never committed)
tools/fhir-codegen/vendor/hl7-v2-legacy|HL7 v2+ licence page
crates/ferrobridge-hl7v2/vendor/fhir-converter|HL7 v2 samples: Microsoft FHIR-Converter
crates/ferrobridge-hl7v2/vendor/reportstream|HL7 v2 samples: CDC ReportStream data tests
crates/ferrobridge-hl7v2/vendor/v2-to-fhir|HL7 v2 samples: HL7 v2-to-FHIR benchmark messages
crates/ferrobridge-hl7v2/vendor/nist|HL7 v2 samples: NIST LRI (build time, never committed)
crates/ferrobridge-hl7v2/vendor/nist|HL7 v2 samples: NIST LOI (build time, never committed)
crates/ferrobridge-hl7v2/vendor/nist|HL7 v2 samples: NIST syndromic surveillance (build time, never committed)
crates/ferrobridge-hl7v2/vendor/aira-mqe|HL7 v2 samples: AIRA MQE (build time, never committed)"

if [[ -f docs/VERSIONS.md ]]; then
  agreed=0
  expected=0
  while IFS='|' read -r dir item; do
    [[ -n "$dir" ]] || continue
    expected=$((expected + 1))
    if [[ ! -f "$dir/PROVENANCE.md" ]]; then
      note "no $dir/PROVENANCE.md yet, skipped (run scripts/vendor/)"
      continue
    fi
    cell="$(pin_cell_of "$item" docs/VERSIONS.md)"
    want="$(pinned_ref_of "$cell")"
    if [[ -z "$cell" ]]; then
      bad "docs/VERSIONS.md has no '$item' row"
    elif [[ -z "$want" ]]; then
      bad "the docs/VERSIONS.md pin for '$item' names no commit and no tag"
    elif ! grep -qF "$want" "$dir/PROVENANCE.md"; then
      bad "$dir/PROVENANCE.md does not name the pin $want that docs/VERSIONS.md records for '$item'"
    else
      # A file hash or tree digest in the row is the proof of the bytes, so
      # the provenance has to carry each one too.
      missing=""
      while IFS= read -r hash; do
        [[ -n "$hash" ]] || continue
        grep -qF "$hash" "$dir/PROVENANCE.md" || missing="$missing $hash"
      done < <(grep -oE '\b[0-9a-f]{64}\b' <<< "$cell" || true)
      if [[ -n "$missing" ]]; then
        bad "$dir/PROVENANCE.md does not name the digest$missing that docs/VERSIONS.md records for '$item'"
      else
        agreed=$((agreed + 1))
      fi
    fi
  done <<< "$corpora"
  [[ "$agreed" -eq "$expected" ]] && note "OK: all $expected corpus provenance stamps name their pin"
else
  note "$NO_MATRIX"
fi

echo "== FHIR packages (each row's PROVENANCE.md <-> docs/VERSIONS.md)"
if [[ -f docs/VERSIONS.md ]]; then
  # The rows of the FHIR-packages table: the package is the backticked name
  # opening the Item cell, the pin is the whole Pin cell, and the stamp is
  # the backticked path opening the Repeated-in cell.
  packages="$(awk -F'|' '
    /^## / { on = ($0 ~ /^## FHIR packages/); next }
    on && NF >= 5 && $2 ~ /^[[:space:]]*`/ {
      k = $2; v = $3; r = $4
      sub(/^[[:space:]]*`/, "", k); sub(/`.*/, "", k)
      sub(/,[[:space:]]*held:.*$/, "", v)
      gsub(/^[[:space:]]+|[[:space:]]+$/, "", v)
      sub(/^[^`]*`/, "", r); sub(/`.*/, "", r)
      if (k != "Item") print k "|" v "|" r
    }
  ' docs/VERSIONS.md)"
  agreed=0
  expected=0
  while IFS='|' read -r pkg ver prov; do
    [[ -n "$pkg" ]] || continue
    expected=$((expected + 1))
    if [[ "$prov" != */"$pkg"/PROVENANCE.md ]]; then
      bad "docs/VERSIONS.md names '$prov' as the stamp of $pkg, which is no <dir>/$pkg/PROVENANCE.md"
    elif [[ ! -f "$prov" ]]; then
      bad "no $prov for the pinned package $pkg (run scripts/vendor/fhir-packages.sh $pkg)"
    elif ! grep -qxF -- "- Version: $ver" "$prov"; then
      bad "$prov does not record version $ver, which docs/VERSIONS.md pins for $pkg"
    elif [[ -d "$(dirname "$prov")/repository" ]] && ! grep -q '^- Repository licence: ' "$prov"; then
      bad "$prov vendors its source repository and records no repository licence"
    else
      agreed=$((agreed + 1))
    fi
  done <<< "$packages"
  if [[ "$expected" -eq 0 ]]; then
    bad "docs/VERSIONS.md has no FHIR-packages rows"
  elif [[ "$agreed" -eq "$expected" ]]; then
    note "OK: all $expected FHIR package provenance stamps record their pinned version"
  fi
else
  note "$NO_MATRIX"
fi

echo "== Profile packages (docs/specs/fhir-packages/*/PROVENANCE.md <-> docs/VERSIONS.md)"
if [[ -f docs/VERSIONS.md ]]; then
  # The rows of the Profile packages table: the package opens the Item cell,
  # and the Pin cell is the version, then `files <count> digest <sha256>`. One
  # package may have a row per version, so the tree is <package>#<version>.
  profiles="$(awk -F'|' '
    /^## / { on = ($0 ~ /^## Profile packages/); next }
    on && NF >= 4 && $2 ~ /^[[:space:]]*`/ {
      k = $2; v = $3
      sub(/^[[:space:]]*`/, "", k); sub(/`.*/, "", k)
      gsub(/`/, "", v); gsub(/^[[:space:]]+|[[:space:]]+$/, "", v)
      print k "|" v
    }
  ' docs/VERSIONS.md)"
  agreed=0
  expected=0
  while IFS='|' read -r pkg cell; do
    [[ -n "$pkg" ]] || continue
    expected=$((expected + 1))
    ver="$(awk '{ print $1; exit }' <<< "$cell")"
    files="$(awk '{ for (i = 1; i < NF; i++) if ($i == "files") { print $(i + 1); exit } }' <<< "$cell")"
    digest="$(awk '{ for (i = 1; i < NF; i++) if ($i == "digest") { print $(i + 1); exit } }' <<< "$cell")"
    prov="docs/specs/fhir-packages/$pkg#$ver/PROVENANCE.md"
    if [[ ! -f "$prov" ]]; then
      bad "no $prov for the pinned profile package $pkg $ver (run scripts/vendor/profile-packages.sh --stamp)"
    elif ! grep -qxF -- "- Version: $ver" "$prov"; then
      bad "$prov does not record version $ver, which docs/VERSIONS.md pins for $pkg"
    elif ! grep -qxF -- "- Files: $files" "$prov"; then
      bad "$prov does not record the $files files docs/VERSIONS.md pins for $pkg $ver"
    elif ! grep -qE '^[0-9a-f]{64}$' <<< "$digest" || ! grep -qF "$digest" "$prov"; then
      bad "$prov does not name the digest '$digest' docs/VERSIONS.md pins for $pkg $ver"
    else
      agreed=$((agreed + 1))
    fi
  done <<< "$profiles"
  if [[ "$expected" -eq 0 ]]; then
    bad "docs/VERSIONS.md has no Profile packages rows"
  elif [[ "$agreed" -eq "$expected" ]]; then
    note "OK: all $expected profile package provenance stamps record their pinned version, count and digest"
  fi
else
  note "$NO_MATRIX"
fi

echo "== FHIR examples packages (tools/ferrobridge-testkit/vendor/*/PROVENANCE.md <-> docs/VERSIONS.md)"
if [[ -f docs/VERSIONS.md ]]; then
  # The rows of the examples table: the package opens the Item cell, and the
  # Pin cell is the version, then `files <count> digest <sha256>`.
  examples="$(awk -F'|' '
    /^## / { on = ($0 ~ /^## FHIR examples packages/); next }
    on && NF >= 4 && $2 ~ /^[[:space:]]*`/ {
      k = $2; v = $3
      sub(/^[[:space:]]*`/, "", k); sub(/`.*/, "", k)
      gsub(/`/, "", v); sub(/,[[:space:]]*held:.*$/, "", v); gsub(/^[[:space:]]+|[[:space:]]+$/, "", v)
      print k "|" v
    }
  ' docs/VERSIONS.md)"
  agreed=0
  expected=0
  while IFS='|' read -r pkg cell; do
    [[ -n "$pkg" ]] || continue
    expected=$((expected + 1))
    prov="tools/ferrobridge-testkit/vendor/$pkg/PROVENANCE.md"
    ver="$(awk '{ print $1; exit }' <<< "$cell")"
    files="$(awk '{ for (i = 1; i < NF; i++) if ($i == "files") { print $(i + 1); exit } }' <<< "$cell")"
    digest="$(awk '{ for (i = 1; i < NF; i++) if ($i == "digest") { print $(i + 1); exit } }' <<< "$cell")"
    if [[ ! -f "$prov" ]]; then
      bad "no $prov for the pinned examples package $pkg (run scripts/vendor/fhir-packages.sh --build-time --stamp)"
    elif ! grep -qxF -- "- Version: $ver" "$prov"; then
      bad "$prov does not record version $ver, which docs/VERSIONS.md pins for $pkg"
    elif ! grep -qxF -- "- Files: $files" "$prov"; then
      bad "$prov does not record the $files files docs/VERSIONS.md pins for $pkg"
    elif ! grep -qE '^[0-9a-f]{64}$' <<< "$digest" || ! grep -qF "$digest" "$prov"; then
      bad "$prov does not name the digest '$digest' docs/VERSIONS.md pins for $pkg"
    else
      agreed=$((agreed + 1))
    fi
  done <<< "$examples"
  if [[ "$expected" -eq 0 ]]; then
    bad "docs/VERSIONS.md has no FHIR examples rows"
  elif [[ "$agreed" -eq "$expected" ]]; then
    note "OK: all $expected FHIR examples provenance stamps record their pinned version, count and digest"
  fi
else
  note "$NO_MATRIX"
fi

echo "== licence (LICENSE <-> SPDX headers, manifests, badges, labels)"
if [[ -f LICENSE ]]; then
  if licence_check "${OPEN_CRATES[@]}"; then
    note "OK: every first-party file names BUSL-1.1, and ${#OPEN_CRATES[@]} open crates name $DUAL in their manifest, licence files and every header (the KDS and EU project fixtures, the eehrxf project files their PROVENANCE.md lists as library copies and the omop-cdm era scripts excepted, Apache-2.0)"
  fi
else
  note "no LICENSE yet, skipped"
fi

echo "== manifest notes (Cargo.toml comments <-> their requirements)"
noted=0
while IFS= read -r hit; do
  [[ -n "$hit" ]] || continue
  bad "a verified-on note repeats a version its requirement states, at $hit"
  noted=1
done < <(git grep -n -i -E '^[[:space:]]*#.*verified([[:space:]]|$)' -- ':(glob)**/Cargo.toml' ':(glob,exclude)**/vendor/**' || true)
[[ "$noted" -eq 0 ]] && note "OK: no manifest repeats a dependency's version in a verified-on note"

echo "== fuzz workspace (fuzz/Cargo.toml <-> docs/VERSIONS.md)"
if [[ -f fuzz/Cargo.toml ]] && [[ -f docs/VERSIONS.md ]]; then
  before="$fail"
  pinned_requirements fuzz/Cargo.toml docs/VERSIONS.md
  [[ "$fail" -eq "$before" ]] && note "OK: $agreed fuzz/Cargo.toml requirements on pinned crates agree"
else
  note "no fuzz/Cargo.toml or docs/VERSIONS.md yet, skipped"
fi

echo
if [[ "$fail" -ne 0 ]]; then
  echo "versions: DRIFT detected" >&2
  exit 1
fi
echo "versions: OK (every present check agrees)"
