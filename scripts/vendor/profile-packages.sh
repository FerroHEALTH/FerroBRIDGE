#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/vendor/profile-packages.sh
#
# Fetches the FHIR profile packages the R4 profile validator reads at run time,
# with their complete dependency closure (.claude/rules/vendored-inputs.md).
# Each row of the "Profile packages" table in docs/VERSIONS.md pins one
# package at one version, with the file count and tree digest of its unpacked
# tree; a package two dependents name at different versions has a row per
# version. The script downloads each pinned version from the FHIR package
# registry, verifies the tarball against the registry's recorded shasum,
# or, for a row that names a `tarball` URL and its `sha256`, downloads that
# URL on the guide's canonical site and verifies the pinned sha256 (a version
# its publisher released there and no registry lists), and
# extracts it verbatim into the ignored
# docs/specs/fhir-packages/<package>#<version>/package/, and checks the count
# and digest against the pin. At about 970 MB unpacked the trees are fetched at
# build time and never committed; only each PROVENANCE.md beside them is. A
# tree already on disk at its pinned count and digest is kept without a
# download, so a re-run or a cache-restored tree changes nothing. Its count and
# digest are recorded in a stamp under the ignored
# docs/specs/fhir-packages/.verified/, beside the trees so that `cargo clean`
# keeps it, with a fingerprint of every file's path, size and modification
# time to the nanosecond. A later run that finds the fingerprint unchanged
# reads the count and digest from the stamp instead of hashing the tree again;
# any added, removed, resized or rewritten file changes the fingerprint and the
# tree is hashed, and the pin is always compared afresh. A default run reads
# each tree's state once and the closure check that ends it reuses it.
#
# A dependency named by a patch range (`1.4.x`) is resolved when --stamp runs,
# to the highest version the registry publishes in the range, and the
# resolution is written into the dependent's PROVENANCE.md; the resolved
# version is pinned like any other, so nothing resolves at build time.
#
# hl7.fhir.r4.core 4.0.1, a dependency of every package here, is the tree the
# generator already vendors at tools/fhir-codegen/vendor/hl7.fhir.r4.core and
# is reused from there, never copied.
#
# Usage:
#   scripts/vendor/profile-packages.sh             # verify every pinned tree, fetch what is missing
#   scripts/vendor/profile-packages.sh --stamp     # after moving a pin: fetch every package, rewrite
#                                                  # each PROVENANCE.md whose facts moved (a new
#                                                  # pin, a count, a digest), print the count and digest
#   scripts/vendor/profile-packages.sh --check     # offline: every PROVENANCE.md against its pin, every
#                                                  # fetched tree at its count and digest, no unpinned
#                                                  # tree, and the closure complete
#   scripts/vendor/profile-packages.sh --self-test # the closure check and the fetch retry, offline
#   scripts/vendor/profile-packages.sh --cache-key # a CI cache key over the pins
#   scripts/vendor/profile-packages.sh --mirror-stage <dir>
#                                                  # every canonical-site tarball, verified, under
#                                                  # its mirror asset name, and the list to upload
#
# Requires: curl, jq, tar, shasum, and git.
#
# No specification governs this file; it is FerroBRIDGE's own design.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

# shellcheck source=scripts/vendor/lib/corpus.sh
# shellcheck disable=SC1091 # shellcheck is not run with -x; the library is checked on its own
. "$root/scripts/vendor/lib/corpus.sh"
# shellcheck source=scripts/vendor/lib/pinned.sh
# shellcheck disable=SC1091 # shellcheck is not run with -x; the library is checked on its own
. "$root/scripts/vendor/lib/pinned.sh"

registry="https://packages.fhir.org"
vendor_dir="docs/specs/fhir-packages"
pins="docs/VERSIONS.md"
ua="ferrobridge-vendor (scripts/vendor/profile-packages.sh)"
stamp_dir="${PROFILE_PACKAGES_STAMPS:-$vendor_dir/.verified}"
# One writing run at a time per checkout: a directory made atomically, holding
# the holder's process id.
lock_dir="$vendor_dir/.lock"
lock_wait="${PROFILE_PACKAGES_LOCK_WAIT:-1800}"

# The trees a default run already found at their pin, one ref per line, which
# its closing check does not read again.
kept=""

# The packages a dependency may name that another tree of this repository
# already vendors: `<package>#<version>` and the directory holding its
# `package/`.
reused="hl7.fhir.r4.core#4.0.1 tools/fhir-codegen/vendor/hl7.fhir.r4.core"

# Takes the lock at $1, waiting up to $2 seconds while a live run holds it and
# taking over a lock whose holder is gone. Fails naming the holder when the
# wait runs out.
take_lock() {
  local dir="$1" wait="$2" holder="" waited=0
  mkdir -p "$(dirname "$dir")"
  until mkdir "$dir" 2> /dev/null; do
    holder="$(cat "$dir/pid" 2> /dev/null || true)"
    if [[ -n "$holder" ]] && ! kill -0 "$holder" 2> /dev/null; then
      say "taking over the lock of run $holder, which is gone"
      rm -f "$dir/pid"
      rmdir "$dir" 2> /dev/null || true
      continue
    fi
    [[ "$waited" -lt "$wait" ]] ||
      die "run ${holder:-unknown} holds $dir; wait for it or remove the lock if that process is gone"
    [[ "$waited" -gt 0 ]] || say "waiting for run ${holder:-unknown}, which holds $dir"
    sleep 1
    waited=$((waited + 1))
  done
  echo "$$" > "$dir/pid"
}

# Releases the lock at $1 when this run holds it.
release_lock() {
  [[ "$(cat "$1/pid" 2> /dev/null || true)" = "$$" ]] || return 0
  rm -f "$1/pid"
  rmdir "$1" 2> /dev/null || true
}

# The rows of the Profile packages table of the matrix $1, one per line as
# `<package>#<version> <files> <digest>`. The package is the backticked name
# opening the Item cell; the Pin cell is the version, then
# `files <count> digest <sha256>`.
pinned_rows() {
  awk -F'|' '
    /^## / { on = ($0 ~ /^## Profile packages/); next }
    on && NF >= 4 && $2 ~ /^[[:space:]]*`/ {
      k = $2; v = $3
      sub(/^[[:space:]]*`/, "", k); sub(/`.*/, "", k)
      gsub(/`/, "", v); gsub(/^[[:space:]]+|[[:space:]]+$/, "", v)
      n = split(v, t, /[[:space:]]+/)
      files = ""; digest = ""
      for (i = 2; i < n; i++) {
        if (t[i] == "files") files = t[i + 1]
        if (t[i] == "digest") digest = t[i + 1]
      }
      print k "#" t[1] " " files " " digest
    }
  ' "$1"
}

# The tarball URL and sha256 the Profile packages row of the reference $2 in
# the matrix $1 names, as `<url> <sha256>`, or nothing for a row the registry
# serves. Such a row adds `tarball <url> sha256 <sha256>` after its digest.
pinned_source() {
  awk -F'|' -v want="$2" '
    /^## / { on = ($0 ~ /^## Profile packages/); next }
    on && NF >= 4 && $2 ~ /^[[:space:]]*`/ {
      k = $2; v = $3
      sub(/^[[:space:]]*`/, "", k); sub(/`.*/, "", k)
      gsub(/`/, "", v); gsub(/^[[:space:]]+|[[:space:]]+$/, "", v)
      n = split(v, t, /[[:space:]]+/)
      if (k "#" t[1] != want) next
      url = ""; sum = ""
      for (i = 2; i < n; i++) {
        if (t[i] == "tarball") url = t[i + 1]
        if (t[i] == "sha256") sum = t[i + 1]
      }
      if (url != "") print url " " sum
      exit
    }
  ' "$1"
}

# Prints why the PROVENANCE.md $1 does not record the canonical-site tarball
# the pin of the reference $2 names, or nothing when it does or the registry
# serves the package.
source_gap() {
  local url sum
  read -r url sum <<< "$(pinned_source "$pins" "$2")"
  [[ -n "$url" ]] || return 0
  if ! grep -qxF -- "- Tarball: $url" "$1"; then
    echo "$1 does not record the tarball $url the pin names"
  elif ! grep -qxF -- "- SHA-256 (tarball): $sum" "$1"; then
    echo "$1 does not record the sha256 $sum the pin names"
  fi
}

# Refuses a reference that is not `<package>#<plain version>`.
check_ref() {
  local pkg="${1%%#*}" ver="${1#*#}"
  [[ "$1" = *"#"* && -n "$pkg" && -n "$ver" ]] || die "'$1' is not <package>#<version>"
  case "$pkg$ver" in
    *[!A-Za-z0-9.-]*) die "'$1' is not a plain package name and version" ;;
    *) ;;
  esac
}

# The dependency versions a package may name. FHIR R5 2.1.10.2 package.json,
# `dependencies` (<https://hl7.org/fhir/R5/packages.html>), asks for
# the whole version and allows a wildcard in the patch place alone, which a
# resolver answers with the highest patch it finds. That page says nothing of
# pre-releases; leaving one out unless the range names its label is our own
# design. Any other form (`1.x`, `*`, `current`) is refused.

# Succeeds when the version $1 is exact: major.minor.patch with an optional
# pre-release label.
is_exact() {
  [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?$ ]]
}

# Succeeds when the version $1 is a patch range: major.minor.x with an
# optional pre-release label.
is_range() {
  [[ "$1" =~ ^[0-9]+\.[0-9]+\.x(-[A-Za-z0-9.-]+)?$ ]]
}

# Succeeds when the exact version $2 matches the patch range $1: the same
# major and minor, a numeric patch, and the range's pre-release label, or no
# label when the range names none.
range_matches() {
  local range="$1" ver="$2" stem label="" rest patch got=""
  stem="${range%%.x*}"
  [[ "$range" != *.x-* ]] || label="${range#*.x-}"
  [[ "$ver" = "$stem".* ]] || return 1
  rest="${ver#"$stem".}"
  patch="${rest%%-*}"
  [[ "$rest" != *-* ]] || got="${rest#*-}"
  [[ "$patch" =~ ^[0-9]+$ && "$got" = "$label" ]]
}

# The highest of the versions on stdin, one per line, that the patch range $1
# matches, or nothing when none does.
highest_match() {
  local range="$1" ver patch best="" best_patch=-1
  while IFS= read -r ver; do
    range_matches "$range" "$ver" || continue
    patch="${ver#"${range%%.x*}".}"
    patch="${patch%%-*}"
    if ((10#$patch > best_patch)); then
      best="$ver"
      best_patch=$((10#$patch))
    fi
  done
  printf '%s' "$best"
}

# The version the PROVENANCE.md of the tree directory $1 records for the
# dependency $2 at the patch range $3, or nothing when it records none.
resolution_of() {
  [[ -f "$1/PROVENANCE.md" ]] || return 0
  # shellcheck disable=SC2016 # the backticks are literal Markdown, never a substitution
  sed -n 's/^- Resolved ranges ([^)]*): //p' "$1/PROVENANCE.md" |
    grep -oE '`[^`]+` [A-Za-z0-9.-]+ as [A-Za-z0-9.-]+' |
    awk -v p="\`$2\`" -v r="$3" '$1 == p && $2 == r { print $4; exit }' || true
}

# Prints why the PROVENANCE.md $1 does not record the version $2, the file
# count $3 and the digest $4, or nothing when it does.
provenance_gap() {
  if [[ ! -f "$1" ]]; then
    echo "no $1 (run scripts/vendor/profile-packages.sh --stamp)"
  elif ! grep -qxF -- "- Version: $2" "$1"; then
    echo "$1 does not record version $2"
  elif ! grep -qxF -- "- Files: $3" "$1"; then
    echo "$1 does not record the $3 files the pin records"
  elif ! grep -qE '^[0-9a-f]{64}$' <<< "$4" || ! grep -qF "$4" "$1"; then
    echo "$1 does not name the digest '$4' the pin records"
  fi
}

# The file name the mirror publishes the tarball of package $1 at version $2
# under, beside its sha256 (pinned_mirror_asset).
mirror_file() {
  printf '%s-%s.tgz\n' "$1" "$2"
}

# Writes into the directory $1 the tarball of every pin docs/VERSIONS.md takes
# from a canonical site, each under its mirror asset name and held to its
# pinned sha256, and prints one `asset  sha256  tarball URL` line each, the
# list the mirror release is filled from.
mirror_stage() {
  local out="$1" ref files digest tarball_url sha asset
  mkdir -p "$out"
  while read -r ref files digest; do
    [[ -n "$ref" ]] || continue
    read -r tarball_url sha <<< "$(pinned_source "$pins" "$ref")"
    [[ -n "$tarball_url" ]] || continue
    asset="$(pinned_mirror_asset "$sha" "$(mirror_file "${ref%%#*}" "${ref#*#}")")"
    pinned_fetch "$out/$asset" "$tarball_url" "$sha" "$(mirror_file "${ref%%#*}" "${ref#*#}")" \
      || die "neither $tarball_url nor the mirror serves the pinned sha256 $sha of $ref"
    printf '%s  %s  %s\n' "$asset" "$sha" "$tarball_url"
  done <<< "$(pinned_rows "$pins")"
}

# Fetches the package reference $1 into $vendor_dir/$1. With $2 = 1 it takes
# the registry's bytes as they are, rewrites the PROVENANCE.md and prints the
# count and digest to record; otherwise the staged tree must match the pinned
# count $3 and digest $4, which the committed PROVENANCE.md must name.
fetch_one() {
  local ref="$1" stamp="$2" want_files="$3" want_digest="$4"
  local pkg="${ref%%#*}" ver="${ref#*#}" dest="$vendor_dir/$1"
  local origin meta shasum tarball_url pinned_sha256 tmp got sha256 license files digest gap
  echo "== $pkg $ver"
  read -r tarball_url pinned_sha256 <<< "$(pinned_source "$pins" "$ref")"
  if [[ -n "$tarball_url" ]]; then
    [[ "$pinned_sha256" =~ ^[0-9a-f]{64}$ ]] || die "the $ref pin names the tarball $tarball_url and no sha256"
  else
    origin="the FHIR package registry, $registry/$pkg"
    meta="$(fetch_text "$registry/$pkg")" \
      || die "cannot read registry metadata for $pkg"
    shasum="$(jq -r --arg v "$ver" '.versions[$v].dist.shasum // empty' <<< "$meta")"
    tarball_url="$(jq -r --arg v "$ver" '.versions[$v].dist.tarball // empty' <<< "$meta")"
    [[ -n "$shasum" ]] || die "the registry lists no version $ver of $pkg"
    [[ -n "$tarball_url" ]] || die "the registry lists no tarball for $pkg $ver"
  fi
  tmp="$(mktemp -d)"
  trap 'rm -rf "$tmp"; trap - RETURN' RETURN
  if [[ -n "$pinned_sha256" ]]; then
    # NOTE: no specification governs the mirror: our own design (#2654). A canonical-site
    # tarball its publisher rebuilt in place is read from the mirror, held to the same sha256.
    pinned_fetch "$tmp/pkg.tgz" "$tarball_url" "$pinned_sha256" "$(mirror_file "$pkg" "$ver")" \
      || die "checksum mismatch for $pkg $ver: neither $tarball_url nor the mirror serves the pinned sha256 $pinned_sha256"
  else
    fetch_url "$tmp/pkg.tgz" "$tarball_url" \
      || die "download of $pkg $ver failed"
  fi
  sha256="$(shasum -a 256 "$tmp/pkg.tgz" | cut -d' ' -f1)"
  if [[ -n "$pinned_sha256" ]]; then
    shasum="$(shasum -a 1 "$tmp/pkg.tgz" | cut -d' ' -f1)"
  else
    got="$(shasum -a 1 "$tmp/pkg.tgz" | cut -d' ' -f1)"
    [[ "$got" = "$shasum" ]] || die "checksum mismatch for $pkg $ver: registry $shasum, downloaded $got"
  fi
  mkdir -p "$tmp/x"
  tar -xzf "$tmp/pkg.tgz" -C "$tmp/x"
  rm -f "$tmp/pkg.tgz"
  [[ -f "$tmp/x/package/package.json" ]] || die "$pkg $ver has no package/package.json"
  [[ "$(jq -r '.name' "$tmp/x/package/package.json")" = "$pkg" ]] || die "the $pkg $ver tarball names another package"
  [[ "$(jq -r '.version' "$tmp/x/package/package.json")" = "$ver" ]] || die "the $pkg $ver tarball names another version"
  # A FHIR package never carries SNOMED CT release files; refuse anything that
  # looks like RF2 before it can reach the tree (.claude/rules/vendored-inputs.md).
  if grep -q . < <(find "$tmp/x" -type f \( -name 'sct2_*' -o -name 'der2_*' -o -name '*.rf2' \)); then
    die "$pkg $ver contains RF2-shaped files; SNOMED CT content is never vendored"
  fi
  license="$(jq -r '.license // "unstated"' "$tmp/x/package/package.json")"
  if [[ -n "$pinned_sha256" ]]; then
    origin="the guide's canonical site, $(jq -r '.canonical // "unstated"' "$tmp/x/package/package.json")"
  fi
  read -r files digest <<< "$(corpus_tree_state "$tmp/x")"
  if [[ "$stamp" -eq 0 ]]; then
    [[ "$files" = "$want_files" ]] || die "$pkg $ver stages $files files, the pin records $want_files"
    [[ "$digest" = "$want_digest" ]] || die "$pkg $ver stages the digest $digest, the pin records $want_digest"
    gap="$(provenance_gap "$dest/PROVENANCE.md" "$ver" "$files" "$digest")"
    [[ -n "$gap" ]] || gap="$(source_gap "$dest/PROVENANCE.md" "$ref")"
    [[ -z "$gap" ]] || die "$gap"
  fi
  mkdir -p "$dest"
  rm -rf "$dest/package"
  mv "$tmp/x/package" "$dest/package"
  git check-ignore -q "$dest/package" || die "$dest/package is not ignored by git; the tree must never be committed"
  if [[ "$stamp" -eq 1 ]]; then
    write_provenance "$pkg" "$ver" "$origin" "$tarball_url" "$shasum" "$sha256" "$license" "$files" "$digest"
    echo "   record in the $pkg $ver row of docs/VERSIONS.md: $ver files $files digest $digest"
  fi
  echo "   $pkg $ver: $files files at digest $digest, license $license"
}

# Writes the PROVENANCE.md of the package $1 at version $2 from what its fetch
# read ($3 names where it came from; the sha256 it was pinned by, when that
# is set, marks a canonical-site tarball), and leaves a file that already records the same facts as it is: only
# its `Stamped:` date would differ, and a pin that did not move keeps its file
# byte for byte.
write_provenance() {
  local pkg="$1" ver="$2" origin="$3" tarball_url="$4" shasum="$5" sha256="$6" license="$7" files="$8" digest="$9"
  local dir="$vendor_dir/$pkg#$ver" author deps fhir resolved canonical="${pinned_sha256:-}"
  author="$(jq -r '.author // "unstated"' "$dir/package/package.json")"
  fhir="$(jq -r '(.fhirVersions // .["fhir-version-list"] // []) | join(", ")' "$dir/package/package.json")"
  deps="$(jq -r '.dependencies // {} | to_entries | map("`\(.key)` \(.value)") | join(", ")' "$dir/package/package.json")"
  resolved="$(resolve_ranges "$dir/package/package.json")"
  render_provenance > "$dir/PROVENANCE.md.new"
  keep_or_replace "$dir/PROVENANCE.md"
}

# The line PROVENANCE.md adds under its declared dependencies when the
# package.json $1 names a patch range: each range resolved against the
# registry to the highest published version it matches, opened with a newline,
# or nothing when it names no range. A range no published version matches
# fails the pin.
resolve_ranges() {
  local dep range meta best pairs=""
  while IFS= read -r dep; do
    [[ -n "$dep" ]] || continue
    range="${dep#*#}"
    is_range "$range" || continue
    meta="$(fetch_text "$registry/${dep%%#*}")" \
      || die "cannot read registry metadata for ${dep%%#*}"
    best="$(jq -r '.versions // {} | keys[]' <<< "$meta" | highest_match "$range")"
    [[ -n "$best" ]] || die "the registry lists no version of ${dep%%#*} in the range $range"
    pairs="${pairs:+$pairs, }\`${dep%%#*}\` $range as $best"
  done < <(jq -r '.dependencies // {} | to_entries[] | "\(.key)#\(.value)"' "$1")
  if [[ -n "$pairs" ]]; then
    printf '\n- Resolved ranges (the highest published version each matches): %s' "$pairs"
  fi
}

# Prints every `## ` section of the PROVENANCE.md $1 whose heading the
# rendering $2 does not carry, from its heading to the next heading or the
# end, byte for byte: the record a person added after the generated part,
# such as a rebuild's comparison.
written_sections() {
  awk -v rendered="$2" '
    BEGIN {
      while ((getline line < rendered) > 0) if (line ~ /^## /) known[line] = 1
    }
    /^## / { carry = !($0 in known) }
    carry { print }
  ' "$1"
}

# Moves $1.new over $1, unless $1 exists and differs from it in its
# `Stamped:` line alone, in which case $1.new is dropped. Every section of $1
# the rendering does not carry is first appended to $1.new after a blank
# line, so a stamp keeps it.
keep_or_replace() {
  local written
  if [[ -f "$1" ]]; then
    written="$(written_sections "$1" "$1.new"; printf x)"
    written="${written%x}"
    [[ -z "$written" ]] || printf '\n%s' "$written" >> "$1.new"
  fi
  if [[ -f "$1" ]] && cmp -s <(grep -v '^- Stamped: ' "$1") <(grep -v '^- Stamped: ' "$1.new"); then
    rm -f "$1.new"
    return 0
  fi
  mv "$1.new" "$1"
}

# Prints the PROVENANCE.md write_provenance writes, from its locals.
render_provenance() {
  local sha1_note="registry shasum" built="" ci="" mirror=""
  [[ -z "$canonical" ]] || sha1_note="tarball"
  if [[ -n "$canonical" && "$license" = "CC0-1.0" ]]; then
    mirror="
- Mirror: $pinned_mirror/$(pinned_mirror_asset "$sha256" "$(mirror_file "$pkg" "$ver")"), the
  same bytes, read when the tarball URL serves others; CC0-1.0 allows the copy"
  fi
  # A canonical-site tarball whose URL names no version is a CI build, which
  # its publisher overwrites in place.
  if [[ -n "$canonical" && "$tarball_url" != *"/$ver/"* ]]; then
    ci=1
    built="
- Built: $(jq -r '.date // "unstated"' "$dir/package/package.json") (the \`date\` field of \`package/package.json\`), a CI build"
  fi
  cat << PROV
<!-- This file describes third-party material fetched at build time; the bytes
     it describes keep their upstream terms and are never committed. -->

# Provenance: $pkg $ver

Fetched verbatim at build time by \`scripts/vendor/profile-packages.sh\` into
\`package/\` beside this file, which \`.gitignore\` refuses, as a run-time input
of the R4 profile validator (.claude/rules/vendored-inputs.md). Never commit a
file from there and never edit one: change the pin in docs/VERSIONS.md, run the
script with \`--stamp\`, and record the count and digest it prints.

- Package: $pkg
- Version: $ver
- Source: $origin
- Tarball: $tarball_url
- SHA-1 ($sha1_note): $shasum
- SHA-256 (tarball): $sha256$mirror
- Upstream license: $license (the \`license\` field of \`package/package.json\`)
- Author: $author (the \`author\` field of \`package/package.json\`)
- Layout: the tarball's \`package/\` directory, extracted unchanged
- Files: $files
- Tree digest (sha256 over the sorted per-file \`sha256  path\` listing,
  \`PROVENANCE.md\` excluded): \`$digest\`$built
- Declared dependencies (\`package/package.json\`): $deps$resolved
- FHIR versions (\`fhirVersions\` of \`package/package.json\`): ${fhir:-none declared}
- Stamped: $(corpus_fetched)

Each declared dependency is fetched beside this tree at the version named,
except \`hl7.fhir.r4.core\` 4.0.1, which is read from the committed
\`tools/fhir-codegen/vendor/hl7.fhir.r4.core/\`, and except the
dependencies of a package of another FHIR release, which the R4 set holds
and never reads. The two lines above let \`--check\` assert the closure from
the committed files alone.

## Why build time

The package set holds several versions of large packages,
\`hl7.terminology.r4\` and \`hl7.fhir.uv.xver-r5.r4\` among them, for input only
the validator and its tests read; docs/VERSIONS.md lists every pin. The
licences would permit vendoring; the size decides. CI restores the trees from
a cache keyed on \`scripts/vendor/profile-packages.sh --cache-key\`, and the
script verifies the count and digest of a restored tree as it does of a
download.
PROV
  if [[ -n "$ci" ]]; then
    cat << PROV

## Why a CI build

The FHIR package registry lists no $ver of $pkg: the version is a
continuous-integration build of the guide, served at an unversioned URL its
publisher overwrites with every build. The pin is the sha256 in
docs/VERSIONS.md, so a moved build is refused here and reported by
\`scripts/checks/pin-freshness.sh\`, and a re-pin records the new build.
PROV
  elif [[ "$ver" == *-preview* ]]; then
    cat << PROV

## Why a preview

The version is a preview of the guide, published to the FHIR package
registry ahead of a release and not a release itself, built
$(jq -r '.date // "unstated"' "$dir/package/package.json") (the \`date\` field of \`package/package.json\`). The registry's
tarball is the pin; a later preview or the release is a new pin with its own
row.
PROV
  elif [[ -n "$canonical" ]]; then
    cat << PROV

## Why the canonical site

The FHIR package registry (packages.fhir.org and packages2.fhir.org) lists
no $ver of $pkg. The guide's publisher released it on the guide's canonical
site, whose \`package-list.json\` names the release, so the tarball comes from
the versioned path there, pinned by URL and sha256 in docs/VERSIONS.md; any
other bytes are refused. Once the registry lists the version, the row drops
its \`tarball\` and \`sha256\` and the package is fetched like any other.
PROV
  fi
}

# The trees under the vendor directory $1, one `<package>#<version>` per line;
# the hidden stamp directory is none of them.
vendored_refs() {
  if [[ -d "$1" ]]; then
    find "$1" -mindepth 1 -maxdepth 1 -type d ! -name '.*' -exec basename {} \; | LC_ALL=C sort
  fi
}

# The `<package>#<version>` the tree directory $1 holds: its package.json when
# fetched, else the Package and Version lines of its PROVENANCE.md.
identity_of() {
  if [[ -f "$1/package/package.json" ]]; then
    jq -r '"\(.name // "")#\(.version // "")"' "$1/package/package.json"
  elif [[ -f "$1/PROVENANCE.md" ]]; then
    printf '%s#%s\n' "$(sed -n 's/^- Package: //p' "$1/PROVENANCE.md" | head -n1)" \
      "$(sed -n 's/^- Version: //p' "$1/PROVENANCE.md" | head -n1)"
  fi
}

# The dependencies of the tree directory $1, one `<package>#<version>` per
# line: its package.json when fetched, else the Declared dependencies line of
# its PROVENANCE.md, which --stamp wrote from that package.json.
dependencies_of() {
  if [[ -f "$1/package/package.json" ]]; then
    jq -r '.dependencies // {} | to_entries[] | "\(.key)#\(.value)"' "$1/package/package.json"
  elif [[ -f "$1/PROVENANCE.md" ]]; then
    # shellcheck disable=SC2016 # the backticks are literal Markdown, never a substitution
    sed -n 's/^- Declared dependencies (`package\/package.json`): //p' "$1/PROVENANCE.md" |
      grep -oE '`[^`]+` [A-Za-z0-9.-]+' | sed -E 's/^`([^`]+)` (.*[^.])\.?$/\1#\2/' || true
  fi
}

# Answers whether the tree directory $1 holds a package of a FHIR release
# other than R4, the release the set is read in: its `fhirVersions` (or the
# older `fhir-version-list`) name no 4.0 version, or, when it declares none,
# it depends on a core package and on no `hl7.fhir.r4.core`. A package of
# another release is held and never read, so its own dependencies are not
# part of the R4 closure (FHIR 6.0.0-ballot4 packages.html 2.1.10.3; where
# that text is silent, our own design, #1604).
other_release() {
  local versions cores
  if [[ -f "$1/package/package.json" ]]; then
    versions="$(jq -r '(.fhirVersions // .["fhir-version-list"] // [])[]' "$1/package/package.json")"
  elif [[ -f "$1/PROVENANCE.md" ]]; then
    # shellcheck disable=SC2016 # the backticks are literal Markdown, never a substitution
    versions="$(sed -n 's/^- FHIR versions (`fhirVersions` of `package\/package.json`): //p' "$1/PROVENANCE.md" |
      grep -v '^none declared$' | tr ',' '\n' | tr -d ' ' || true)"
  fi
  if [[ -n "$versions" ]]; then
    if grep -qE '^4\.0(\.|$)' <<< "$versions"; then
      return 1
    fi
    return 0
  fi
  cores="$(dependencies_of "$1" | sed 's/#.*//' | grep -E '^hl7\.fhir\.r[0-9a-z]+\.core$' || true)"
  [[ -n "$cores" ]] && ! grep -qx 'hl7.fhir.r4.core' <<< "$cores"
}

# The directory holding the reference $1 against the vendor directory $2 and
# the reuse list $3, or nothing when neither has it.
tree_of() {
  local ref="$1" dir="$2" list="$3" name path
  if [[ -f "$dir/$ref/package/package.json" || -f "$dir/$ref/PROVENANCE.md" ]]; then
    printf '%s\n' "$dir/$ref"
    return
  fi
  while read -r name path; do
    if [[ "$name" = "$ref" && -f "$path/package/package.json" ]]; then
      printf '%s\n' "$path"
      return
    fi
  done <<< "$list"
}

# The closure check: every dependency of every tree under the vendor directory
# $1, a patch range read as the version its PROVENANCE.md resolves it to,
# names a package at a version that is itself there, fetched or recorded by
# its PROVENANCE.md, or is one the reuse list $2 points at, and every tree
# holds the package and version its directory names. The dependencies of a
# tree of another FHIR release (other_release) are not checked. Prints each
# gap and returns 1 when there is one.
closure_gaps() {
  local dir="$1" list="$2" ref id dep ver resolved held gaps=0
  while IFS= read -r ref; do
    [[ -n "$ref" ]] || continue
    id="$(identity_of "$dir/$ref")"
    if [[ -z "$id" ]]; then
      echo "   $ref: no package/package.json and no PROVENANCE.md"
      gaps=1
      continue
    fi
    if [[ "$id" != "$ref" ]]; then
      echo "   $ref: the tree holds $id"
      gaps=1
    fi
    if other_release "$dir/$ref"; then
      continue
    fi
    while IFS= read -r dep; do
      [[ -n "$dep" ]] || continue
      ver="${dep#*#}"
      if is_range "$ver"; then
        resolved="$(resolution_of "$dir/$ref" "${dep%%#*}" "$ver")"
        if [[ -z "$resolved" ]]; then
          echo "   $ref depends on the range $dep, which its PROVENANCE.md resolves to no version (run --stamp)"
          gaps=1
          continue
        fi
        if ! range_matches "$ver" "$resolved"; then
          echo "   $ref depends on the range $dep, which its PROVENANCE.md resolves to $resolved, outside the range"
          gaps=1
          continue
        fi
        dep="${dep%%#*}#$resolved"
      elif ! is_exact "$ver"; then
        echo "   $ref depends on $dep, which is neither an exact version nor a patch range"
        gaps=1
        continue
      fi
      held="$(tree_of "$dep" "$dir" "$list")"
      if [[ -z "$held" ]]; then
        echo "   $ref depends on $dep, which is not vendored"
        gaps=1
      elif [[ "$(identity_of "$held")" != "$dep" ]]; then
        echo "   $ref depends on $dep, and $held holds another version"
        gaps=1
      fi
    done < <(dependencies_of "$dir/$ref")
  done < <(vendored_refs "$dir")
  return "$gaps"
}

# The offline check against the pins: every PROVENANCE.md, every fetched tree,
# no unpinned tree, and the closure.
check_all() {
  local rows ref files digest gap failed=0 expected=0 fetched=0 stamps=0 reread=0 vendored
  rows="$(pinned_rows "$pins")"
  [[ -n "$rows" ]] || die "$pins has no Profile packages rows"
  while read -r ref files digest; do
    [[ -n "$ref" ]] || continue
    check_ref "$ref"
    expected=$((expected + 1))
    gap="$(provenance_gap "$vendor_dir/$ref/PROVENANCE.md" "${ref#*#}" "$files" "$digest")"
    [[ -n "$gap" ]] || gap="$(source_gap "$vendor_dir/$ref/PROVENANCE.md" "$ref")"
    if [[ -n "$gap" ]]; then
      echo "   $gap"
      failed=1
    elif [[ -d "$vendor_dir/$ref/package" ]]; then
      fetched=$((fetched + 1))
      if grep -qxF -- "$ref" <<< "$kept"; then
        reread=$((reread + 1))
        continue
      fi
      corpus_stamped_state "$vendor_dir/$ref" "$stamp_dir/$ref"
      [[ "$corpus_from_stamp" -eq 0 ]] || stamps=$((stamps + 1))
      if [[ "$corpus_stamped" != "$files $digest" ]]; then
        echo "   $ref: the fetched tree is not at the pinned $files files and digest $digest"
        failed=1
      fi
    fi
  done <<< "$rows"
  vendored="$(vendored_refs "$vendor_dir")"
  while IFS= read -r ref; do
    [[ -n "$ref" ]] || continue
    if ! awk -v r="$ref" '$1 == r { found = 1 } END { exit !found }' <<< "$rows"; then
      echo "   $vendor_dir/$ref has no row in $pins"
      failed=1
    fi
  done <<< "$vendored"
  closure_gaps "$vendor_dir" "$reused" || failed=1
  [[ "$failed" -eq 0 ]] || die "the profile package set does not match its pins"
  say "OK: $expected pins with their provenance, $fetched fetched trees at their count and digest ($stamps read from a stamp, unchanged since verified; $reread kept earlier in this run), the closure complete"
}

# Writes a synthetic package.json for $2#$3 under the vendor directory $1, with
# the dependencies $4 given as a jq object literal and the fhirVersions $5, a
# jq array literal, when given.
fixture_package() {
  mkdir -p "$1/$2#$3/package"
  jq -n --arg n "$2" --arg v "$3" --argjson d "$4" --argjson f "${5:-null}" \
    '{name: $n, version: $v, dependencies: $d} + (if $f == null then {} else {fhirVersions: $f} end)' \
    > "$1/$2#$3/package/package.json"
}

# Writes a synthetic PROVENANCE.md alone for $2#$3 under the vendor directory
# $1, declaring the dependencies $4 and, when given, the FHIR versions $5 as
# the --stamp lines spell them.
fixture_provenance() {
  mkdir -p "$1/$2#$3"
  # shellcheck disable=SC2016 # the backticks are literal Markdown, never a substitution
  printf -- '- Package: %s\n- Version: %s\n- Declared dependencies (`package/package.json`): %s\n' \
    "$2" "$3" "$4" > "$1/$2#$3/PROVENANCE.md"
  if [[ -n "${5:-}" ]]; then
    # shellcheck disable=SC2016 # the backticks are literal Markdown, never a substitution
    printf -- '- FHIR versions (`fhirVersions` of `package/package.json`): %s\n' "$5" >> "$1/$2#$3/PROVENANCE.md"
  fi
}

# Writes the resolved-ranges line $3 alone into the PROVENANCE.md of the tree
# $2 under the vendor directory $1.
resolved_fixture() {
  printf -- '- Resolved ranges (x): %s\n' "$3" > "$1/$2/PROVENANCE.md"
}

# Stands in for curl in the self-test: answers each call with the next line
# of $answers (an HTTP status and an optional `Retry-After`), writing the
# headers to the -D file, and counts the calls in $tries.
fake_curl() {
  local headers="" out="" line code retry
  while [[ "$#" -gt 0 ]]; do
    case "$1" in
      -D) headers="$2"; shift ;;
      -o) out="$2"; shift ;;
    esac
    shift
  done
  printf 'x' >> "${tries:?}"
  line="$(sed -n "$(wc -c < "$tries" | tr -d ' ')p" "${answers:?}")"
  read -r code retry <<< "$line"
  printf 'HTTP/1.1 %s\r\n' "$code" > "$headers"
  [[ -z "$retry" ]] || printf 'Retry-After: %s\r\n' "$retry" >> "$headers"
  printf 'body' > "$out"
  printf '%s' "$code"
}

self_test() {
  local work out
  work="$(mktemp -d)"
  trap 'rm -rf "$work"; trap - RETURN' RETURN
  mkdir -p "$work/core/package"
  jq -n '{name: "example.core", version: "1.0.0"}' > "$work/core/package/package.json"
  local list="example.core#1.0.0 $work/core"

  fixture_package "$work/complete" example.root 1.0.0 '{"example.core": "1.0.0", "example.dep": "2.0.0"}'
  fixture_package "$work/complete" example.dep 2.0.0 '{"example.core": "1.0.0"}'
  closure_gaps "$work/complete" "$list" > "$work/out" || die "self-test: a complete set reports a gap: $(cat "$work/out")"

  fixture_package "$work/missing" example.root 1.0.0 '{"example.dep": "2.0.0"}'
  if closure_gaps "$work/missing" "$list" > "$work/out"; then
    die "self-test: a missing dependency passes"
  fi
  grep -qF "example.root#1.0.0 depends on example.dep#2.0.0, which is not vendored" "$work/out" \
    || die "self-test: a missing dependency is not named: $(cat "$work/out")"

  fixture_package "$work/version" example.root 1.0.0 '{"example.dep": "2.0.0"}'
  fixture_package "$work/version" example.dep 2.0.1 '{}'
  if closure_gaps "$work/version" "$list" > "$work/out"; then
    die "self-test: a dependency vendored at another version passes"
  fi

  fixture_package "$work/core-version" example.root 1.0.0 '{"example.core": "1.0.1"}'
  if closure_gaps "$work/core-version" "$list" > "$work/out"; then
    die "self-test: a reused package at another version passes"
  fi

  fixture_package "$work/misnamed" example.root 1.0.0 '{}'
  mv "$work/misnamed/example.root#1.0.0" "$work/misnamed/example.root#1.0.1"
  if closure_gaps "$work/misnamed" "$list" > "$work/out"; then
    die "self-test: a tree whose directory names another version passes"
  fi

  # A tree not fetched is read from its PROVENANCE.md alone.
  local tick='`'
  fixture_provenance "$work/unfetched" example.root 1.0.0 \
    "${tick}example.core${tick} 1.0.0, ${tick}example.dep${tick} 2.0.0-ballot"
  fixture_provenance "$work/unfetched" example.dep 2.0.0-ballot "${tick}example.core${tick} 1.0.0"
  closure_gaps "$work/unfetched" "$list" > "$work/out" \
    || die "self-test: a complete unfetched set reports a gap: $(cat "$work/out")"
  fixture_provenance "$work/unfetched-missing" example.root 1.0.0 \
    "${tick}example.core${tick} 1.0.0, ${tick}example.dep${tick} 2.0.0"
  if closure_gaps "$work/unfetched-missing" "$list" > "$work/out"; then
    die "self-test: a missing dependency of an unfetched tree passes"
  fi
  grep -qF "example.root#1.0.0 depends on example.dep#2.0.0, which is not vendored" "$work/out" \
    || die "self-test: a missing dependency of an unfetched tree is not named: $(cat "$work/out")"

  # A package of another FHIR release is held, and its own dependencies are
  # not part of the R4 closure; an R4 package's still are.
  fixture_package "$work/release" example.root 1.0.0 '{"example.core": "1.0.0", "example.models": "1.0.0"}' '["4.0.1"]'
  fixture_package "$work/release" example.models 1.0.0 '{"example.r5.terminology": "7.1.0"}' '["5.0.0"]'
  closure_gaps "$work/release" "$list" > "$work/out" \
    || die "self-test: the dependencies of a package of another release are required: $(cat "$work/out")"
  fixture_package "$work/release-r4" example.models 1.0.0 '{"example.r4.terminology": "7.4.0"}' '["4.0.1", "5.0.0"]'
  if closure_gaps "$work/release-r4" "$list" > "$work/out"; then
    die "self-test: a package that also uses 4.0.1 is read as another release"
  fi
  fixture_package "$work/release-core" example.models 1.0.0 '{"hl7.fhir.r5.core": "5.0.0"}'
  closure_gaps "$work/release-core" "$list" > "$work/out" \
    || die "self-test: a package whose core dependency is R5 is read as R4: $(cat "$work/out")"
  fixture_provenance "$work/release-unfetched" example.models 1.0.0 "${tick}example.r5.terminology${tick} 7.1.0" "5.0.0"
  closure_gaps "$work/release-unfetched" "$list" > "$work/out" \
    || die "self-test: an unfetched package of another release has its dependencies required: $(cat "$work/out")"
  fixture_provenance "$work/release-unfetched-r4" example.models 1.0.0 "${tick}example.r4.terminology${tick} 7.4.0" "4.0.1"
  if closure_gaps "$work/release-unfetched-r4" "$list" > "$work/out"; then
    die "self-test: an unfetched R4 package with a missing dependency passes"
  fi

  # A patch range resolves to the highest patch, leaves pre-releases out
  # unless it names their label, and refuses any other wildcard.
  local versions=$'4.2.0\n4.2.0-ballot\n4.2.9\n4.2.10\n4.2.11-comment\n4.3.0\n4.20.1'
  [[ "$(highest_match 4.2.x <<< "$versions")" = "4.2.10" ]] \
    || die "self-test: 4.2.x resolves to '$(highest_match 4.2.x <<< "$versions")', not 4.2.10"
  [[ "$(highest_match 4.2.x-ballot <<< "$versions")" = "4.2.0-ballot" ]] \
    || die "self-test: 4.2.x-ballot resolves to '$(highest_match 4.2.x-ballot <<< "$versions")'"
  [[ -z "$(highest_match 5.0.x <<< "$versions")" ]] || die "self-test: a range no version matches resolves"
  is_range 1.4.x || die "self-test: 1.4.x is not read as a range"
  if is_range 1.x || is_range '*' || is_exact 1.4.x || is_exact current; then
    die "self-test: a wildcard outside the patch place is accepted"
  fi

  # A range a dependent names closes on the version its PROVENANCE.md
  # resolves it to; an unresolved range, or one resolved outside itself, is
  # a gap, and so is any other wildcard.
  fixture_package "$work/range" example.root 1.0.0 '{"example.dep": "2.0.x"}'
  resolved_fixture "$work/range" example.root#1.0.0 "${tick}example.dep${tick} 2.0.x as 2.0.3"
  fixture_package "$work/range" example.dep 2.0.3 '{}'
  closure_gaps "$work/range" "$list" > "$work/out" || die "self-test: a resolved range reports a gap: $(cat "$work/out")"
  rm "$work/range/example.root#1.0.0/PROVENANCE.md"
  if closure_gaps "$work/range" "$list" > "$work/out"; then
    die "self-test: an unresolved range passes"
  fi
  grep -qF "example.root#1.0.0 depends on the range example.dep#2.0.x, which its PROVENANCE.md resolves to no version" "$work/out" \
    || die "self-test: an unresolved range is not named: $(cat "$work/out")"
  resolved_fixture "$work/range" example.root#1.0.0 "${tick}example.dep${tick} 2.0.x as 2.1.0"
  if closure_gaps "$work/range" "$list" > "$work/out"; then
    die "self-test: a range resolved outside itself passes"
  fi
  resolved_fixture "$work/range" example.root#1.0.0 "${tick}example.dep${tick} 2.0.x as 2.0.4"
  if closure_gaps "$work/range" "$list" > "$work/out"; then
    die "self-test: a range resolved to a version not vendored passes"
  fi
  fixture_package "$work/wildcard" example.root 1.0.0 '{"example.dep": "2.x"}'
  if closure_gaps "$work/wildcard" "$list" > "$work/out"; then
    die "self-test: a wildcard outside the patch place passes"
  fi

  cat > "$work/pins.md" << 'PINS'
## Profile packages (x)

| Item | Pin | Repeated in |
|---|---|---|
| `example.dep` | 2.0.0 files `3` digest `abc` | x |

## Next

| `other` | 1 | x |
PINS
  out="$(pinned_rows "$work/pins.md")"
  [[ "$out" = "example.dep#2.0.0 3 abc" ]] || die "self-test: the pin rows read as '$out'"

  # A provenance file whose facts did not move keeps its Stamped date; one
  # whose facts moved, or that is new, is written.
  printf -- '- Files: 3\n- Stamped: 2026-01-01\n' > "$work/prov.md"
  printf -- '- Files: 3\n- Stamped: 2026-10-25\n' > "$work/prov.md.new"
  keep_or_replace "$work/prov.md"
  grep -qx -- '- Stamped: 2026-01-01' "$work/prov.md" || die "self-test: an unchanged provenance file was rewritten"
  [[ ! -e "$work/prov.md.new" ]] || die "self-test: the dropped provenance rendering was left behind"
  printf -- '- Files: 4\n- Stamped: 2026-10-25\n' > "$work/prov.md.new"
  keep_or_replace "$work/prov.md"
  grep -qx -- '- Files: 4' "$work/prov.md" || die "self-test: a provenance file whose facts moved was kept"
  printf -- '- Files: 5\n- Stamped: 2026-10-25\n' > "$work/fresh.md.new"
  keep_or_replace "$work/fresh.md"
  grep -qx -- '- Files: 5' "$work/fresh.md" || die "self-test: a new provenance file was not written"
  # A stamp keeps, byte for byte, a section a person added after the
  # generated part, whether the facts moved or not (#2659).
  printf -- '- Files: 5\n- Stamped: 2026-10-25\n\n## Why a CI build\n\nGenerated.\n\n## The rebuild of 2026-12-04\n\nCompared file by file:\n\n- one\n  two\n' > "$work/fresh.md"
  sed -n '/^## The rebuild/,$p' "$work/fresh.md" > "$work/kept.md"
  printf -- '- Files: 6\n- Stamped: 2026-12-05\n\n## Why a CI build\n\nGenerated again.\n' > "$work/fresh.md.new"
  keep_or_replace "$work/fresh.md"
  grep -qx -- '- Files: 6' "$work/fresh.md" || die "self-test: a stamp with an added section kept the old facts"
  grep -qx -- 'Generated again.' "$work/fresh.md" || die "self-test: a stamp kept a generated section's old text"
  cmp -s "$work/kept.md" <(sed -n '/^## The rebuild/,$p' "$work/fresh.md") \
    || die "self-test: a stamp did not keep the added section byte for byte"
  [[ "$(grep -c '^## The rebuild' "$work/fresh.md")" = 1 ]] || die "self-test: the added section is carried twice"
  printf -- '- Files: 6\n- Stamped: 2026-12-06\n\n## Why a CI build\n\nGenerated again.\n' > "$work/fresh.md.new"
  keep_or_replace "$work/fresh.md"
  grep -qx -- '- Stamped: 2026-12-05' "$work/fresh.md" || die "self-test: a stamp whose facts did not move rewrote a file with an added section"
  cmp -s "$work/kept.md" <(sed -n '/^## The rebuild/,$p' "$work/fresh.md") \
    || die "self-test: the added section moved when nothing else did"

  # A stamp answers an unchanged tree, and a changed file is hashed again.
  mkdir -p "$work/stamped/package"
  printf 'one\n' > "$work/stamped/package/a.json"
  local first
  corpus_stamped_state "$work/stamped" "$work/stamps/tree"
  [[ "$corpus_from_stamp" -eq 0 ]] || die "self-test: a tree with no stamp is read from one"
  first="$corpus_stamped"
  [[ "$first" = "$(corpus_tree_state "$work/stamped")" ]] || die "self-test: the first stamped state is not the tree's"
  corpus_stamped_state "$work/stamped" "$work/stamps/tree"
  [[ "$corpus_from_stamp" -eq 1 && "$corpus_stamped" = "$first" ]] || die "self-test: an unchanged tree is hashed again"
  printf 'two\n' >> "$work/stamped/package/a.json"
  corpus_stamped_state "$work/stamped" "$work/stamps/tree"
  [[ "$corpus_from_stamp" -eq 0 ]] || die "self-test: a changed file is read from the stamp"
  [[ "$corpus_stamped" != "$first" && "$corpus_stamped" = "$(corpus_tree_state "$work/stamped")" ]] \
    || die "self-test: a changed file keeps the old digest"
  printf 'three\n' > "$work/stamped/package/b.json"
  corpus_stamped_state "$work/stamped" "$work/stamps/tree"
  [[ "$corpus_from_stamp" -eq 0 ]] || die "self-test: an added file is read from the stamp"
  # A metadata change that moves only the change time keeps the stamp.
  chmod 600 "$work/stamped/package/b.json"
  corpus_stamped_state "$work/stamped" "$work/stamps/tree"
  [[ "$corpus_from_stamp" -eq 1 ]] || die "self-test: a mode change alone hashes the tree again"
  mkdir -p "$work/listed/.verified" "$work/listed/a.pkg#1.0.0"
  [[ "$(vendored_refs "$work/listed")" = "a.pkg#1.0.0" ]] || die "self-test: the stamp directory is listed as a tree"

  # A 429 waits what its Retry-After names, capped, and an absent or
  # HTTP-date Retry-After waits the doubling pause; one that never answers
  # fails after the last attempt.
  # shellcheck disable=SC2034 # read by fetch_url in lib/corpus.sh
  local tries="$work/tries" answers="$work/answers" ua=self-test fetch_pause=2 fetch_wait_cap=120
  curl() { fake_curl "$@"; }
  sleep() { printf '%s ' "$1" >> "$work/slept"; }
  printf '429 7\n429 600\n503\n200\n' > "$answers"
  : > "$tries"
  : > "$work/slept"
  fetch_url "$work/got" "https://example.invalid/p" 2> "$work/out" \
    || die "self-test: a fetch that answers on its fourth attempt fails: $(cat "$work/out")"
  [[ "$(cat "$work/slept")" = "7 120 8 " ]] || die "self-test: the fetch waited $(cat "$work/slept"), not 7 120 8"
  printf '200\n' > "$answers"
  : > "$tries"
  [[ "$(fetch_text "https://example.invalid/p")" = "body" ]] || die "self-test: fetch_text prints no body"
  printf '429 Wed, 21 Oct 2026 07:28:00 GMT\n500\n500\n500\n' > "$answers"
  : > "$tries"
  : > "$work/slept"
  if fetch_url "$work/got" "https://example.invalid/p" 2> "$work/out"; then
    die "self-test: a fetch that never answers passes"
  fi
  [[ "$(wc -c < "$tries" | tr -d ' ')" = "4" ]] || die "self-test: the failing fetch ran $(wc -c < "$tries") times, not 4"
  [[ "$(cat "$work/slept")" = "2 4 8 " ]] || die "self-test: the failing fetch waited $(cat "$work/slept"), not 2 4 8"
  # A tarball rebuilt in place under its URL is read from the mirror at its
  # pinned sha256, and a mirror that serves other bytes is refused, leaving
  # nothing behind (#2654).
  local mirror_body want
  printf 'pinned' > "$work/pinned.bin"
  want="$(corpus_sha256 "$work/pinned.bin")"
  curl() {
    local out="" url=""
    while [[ "$#" -gt 0 ]]; do
      case "$1" in
        -o) out="$2"; shift ;;
        -D | -A | -w) shift ;;
        -*) ;;
        *) url="$1" ;;
      esac
      shift
    done
    case "$url" in
      "$pinned_mirror"/*) printf '%s' "${mirror_body:?}" > "$out" ;;
      *) printf 'rebuilt' > "$out" ;;
    esac
    printf '200'
  }
  mirror_body=pinned
  pinned_fetch "$work/m.tgz" "https://example.invalid/ig/package.tgz" "$want" "a-1.0.0.tgz" 2> "$work/out" \
    || die "self-test: a rebuilt tarball is not read from the mirror: $(cat "$work/out")"
  [[ "$(cat "$work/m.tgz")" = pinned ]] || die "self-test: the mirror's bytes are not the ones kept"
  grep -qF "$pinned_mirror/$want-a-1.0.0.tgz" "$work/out" || die "self-test: the mirror asset is not named by its sha256 and file"
  mirror_body=other
  if pinned_fetch "$work/m.tgz" "https://example.invalid/ig/package.tgz" "$want" "a-1.0.0.tgz" 2> "$work/out"; then
    die "self-test: a mirror that serves other bytes is accepted"
  fi
  [[ ! -e "$work/m.tgz" ]] || die "self-test: unverified bytes are left behind"
  unset -f curl sleep
  # The rendered provenance names no figure of the whole set, which every
  # pin that moves would leave stale in the files whose own pin did not.
  local pkg=example.dep ver=2.0.0 origin=o tarball_url=t shasum=s sha256=h license=CC0-1.0
  local author=a deps=d resolved="" files=3 digest=abc canonical=""
  render_provenance > "$work/rendered.md"
  if grep -nE '[0-9]+ ?[MG]B|(two|three|four|five|six|seven|eight|nine|ten|[0-9]+) versions' "$work/rendered.md" > "$work/out"; then
    die "self-test: the rendered provenance names a figure of the set: $(cat "$work/out")"
  fi
  grep -qxF -- '- SHA-1 (registry shasum): s' "$work/rendered.md" || die "self-test: a registry tarball is not named by its registry shasum"
  ! grep -q '^- Mirror: ' "$work/rendered.md" || die "self-test: a registry tarball names a mirror"
  ! grep -q '^## Why the canonical site' "$work/rendered.md" || die "self-test: a registry tarball says it came from a canonical site"
  canonical=h tarball_url=https://example.org/ig/2.0.0/package.tgz
  render_provenance > "$work/rendered.md"
  grep -qxF -- '- SHA-1 (tarball): s' "$work/rendered.md" || die "self-test: a canonical-site tarball names a registry shasum"
  grep -q '^## Why the canonical site' "$work/rendered.md" || die "self-test: a canonical-site tarball does not say why"
  grep -qxF -- "- Mirror: $pinned_mirror/h-example.dep-2.0.0.tgz, the" "$work/rendered.md" \
    || die "self-test: a CC0 canonical-site tarball names no mirror asset"
  license=CC-BY-4.0 render_provenance > "$work/rendered.md"
  ! grep -q '^- Mirror: ' "$work/rendered.md" || die "self-test: a tarball whose licence does not allow the copy names a mirror"
  ! grep -q '^- Built: ' "$work/rendered.md" || die "self-test: a released tarball is named a CI build"
  # A canonical-site tarball at an unversioned URL is a CI build, named with
  # its build date.
  local dir="$work/ci"
  mkdir -p "$dir/package"
  printf '{"date":"20261124114216"}' > "$dir/package/package.json"
  tarball_url=https://example.org/ig/package.tgz
  render_provenance > "$work/rendered.md"
  grep -q '^## Why a CI build' "$work/rendered.md" || die "self-test: a CI build does not say why"
  grep -q '^- Built: 20261124114216 ' "$work/rendered.md" || die "self-test: a CI build does not name its build date"
  ! grep -q '^## Why the canonical site' "$work/rendered.md" || die "self-test: a CI build says it is a release"

  # A row with a tarball and its sha256 is fetched from that URL; any other
  # row from the registry.
  local sum
  sum="$(printf 'a%.0s' {1..64})"
  cat > "$work/matrix.md" << MATRIX
## Profile packages

| Item | Pin | Repeated in |
|---|---|---|
| \`example.reg\` | 1.0.0 files \`3\` digest \`$sum\` | p |
| \`example.site\` | 0.3.0 files \`8\` digest \`$sum\` tarball \`https://example.org/ig/0.3.0/package.tgz\` sha256 \`$sum\` | p |

## Next
MATRIX
  [[ -z "$(pinned_source "$work/matrix.md" example.reg#1.0.0)" ]] || die "self-test: a registry row names a tarball"
  [[ "$(pinned_source "$work/matrix.md" example.site#0.3.0)" = "https://example.org/ig/0.3.0/package.tgz $sum" ]] \
    || die "self-test: a canonical-site row does not name its tarball and sha256"
  [[ "$(pinned_rows "$work/matrix.md" | tail -n 1)" = "example.site#0.3.0 8 $sum" ]] \
    || die "self-test: a canonical-site row is not read as its version, count and digest"

  # The lock: a live holder makes a second run wait and then fail naming it;
  # a holder that is gone hands the lock over; the holder releases it.
  command sleep 30 &
  local live=$!
  mkdir "$work/held.lock"
  echo "$live" > "$work/held.lock/pid"
  out="$( (take_lock "$work/held.lock" 0) 2>&1)" && die "self-test: a held lock was taken"
  grep -q "run $live holds" <<< "$out" || die "self-test: a held lock does not name its holder: $out"
  kill "$live"
  wait "$live" 2> /dev/null || true
  take_lock "$work/held.lock" 0 > /dev/null || die "self-test: the lock of a finished run was not taken over"
  [[ "$(cat "$work/held.lock/pid")" = "$$" ]] || die "self-test: a taken lock does not name this run"
  release_lock "$work/held.lock"
  [[ ! -e "$work/held.lock" ]] || die "self-test: a released lock stays"
  say "self-test: OK"
}

corpus_require curl jq tar shasum git

case "${1:-}" in
  --self-test)
    [[ "$#" -eq 1 ]] || die "usage: scripts/vendor/profile-packages.sh --self-test"
    self_test
    exit 0
    ;;
  --check)
    [[ "$#" -eq 1 ]] || die "usage: scripts/vendor/profile-packages.sh --check"
    check_all
    exit 0
    ;;
  --cache-key)
    [[ "$#" -eq 1 ]] || die "usage: scripts/vendor/profile-packages.sh --cache-key"
    pinned_rows "$pins" | shasum -a 256 | cut -c1-16
    exit 0
    ;;
  --stamp)
    [[ "$#" -eq 1 ]] || die "usage: scripts/vendor/profile-packages.sh --stamp"
    stamp=1
    ;;
  --mirror-stage)
    [[ "$#" -eq 2 ]] || die "usage: scripts/vendor/profile-packages.sh --mirror-stage <directory>"
    mirror_stage "$2"
    exit 0
    ;;
  "") stamp=0 ;;
  *) die "usage: scripts/vendor/profile-packages.sh [--stamp | --check | --self-test | --cache-key | --mirror-stage <directory>]" ;;
esac

take_lock "$lock_dir" "$lock_wait"
trap 'release_lock "$lock_dir"' EXIT
rows="$(pinned_rows "$pins")"
[[ -n "$rows" ]] || die "$pins has no Profile packages rows"
while read -r ref files digest; do
  [[ -n "$ref" ]] || continue
  check_ref "$ref"
  if [[ "$stamp" -eq 0 ]]; then
    grep -qE '^[0-9]+$' <<< "$files" || die "the $ref pin names no file count"
    grep -qE '^[0-9a-f]{64}$' <<< "$digest" || die "the $ref pin names no tree digest"
    corpus_stamped_state "$vendor_dir/$ref" "$stamp_dir/$ref"
    if [[ "$corpus_stamped" = "$files $digest" ]]; then
      kept+="$ref"$'\n'
      if [[ "$corpus_from_stamp" -eq 1 ]]; then
        echo "   $ref: $files files at digest $digest, kept (verified before, unchanged since)"
      else
        echo "   $ref: $files files at digest $digest, kept"
      fi
      continue
    fi
  fi
  fetch_one "$ref" "$stamp" "$files" "$digest"
done <<< "$rows"
if [[ "$stamp" -eq 0 ]]; then
  check_all
fi
say "done"
