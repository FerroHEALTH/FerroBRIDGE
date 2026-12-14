#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# Every CI tool pin no ecosystem watches, compared with its newest upstream
# release (#35). Dependabot's `github-actions` ecosystem reads `uses:`
# references; it does not read an image named in a `run:` block, a version
# handed to an installer as an input, or a commit a vendor script fetches from.
# scripts/checks/versions.sh catches drift between two files we control and
# cannot tell you that upstream published a newer release, which is what this
# reads.
#
#   scripts/checks/pin-freshness.sh
#   scripts/checks/pin-freshness.sh --family
#   scripts/checks/pin-freshness.sh --self-test
#
# Reads each pin from docs/VERSIONS.md and each newest release tag from the
# upstream project's GitHub releases, which is the tag the container image and
# the installer both carry: from the REST API, else from the redirect of the
# project's releases/latest page, which an organisation's IP allow list does
# not guard (#2007). A tool taiki-e/install-action installs with
# `fallback: none` is read against the newest version the manifest of the
# pinned action release lists. A corpus pinned by commit on a repository with no
# releases is read against the newest commit of the branch it follows, and a
# FHIR package (a core package, THO, the v2-to-FHIR guide, an examples package
# or a root of the profile set) against the registry's `latest` version, or
# against the current release its guide's `package-list.json` names when the
# pin comes from the guide's canonical site, and
# the Chrome for Testing release against the newest Stable version its JSON
# endpoint lists, a draft implementing act of Regulation (EU) 2025/327
# against the first document of the newest publication on its Have your say
# initiative, which moves when a new draft or the adopted act is published,
# and a MyHealth@EU CI build against the version, build date
# and bytes build-fhir.ehdsi.eu serves now, with any guide listed there that
# the matrix does not know. Needs an authenticated `gh`, curl and jq. `--self-test` runs
# the Chrome for Testing reader and the product image readers over fixtures
# and needs no network.
#
# `--family` reads every `ghcr.io/ferrohealth/*` image another FerroHEALTH
# product publishes, pinned by tag and digest in docs/VERSIONS.md, against
# the product's latest stable GitHub release and the digest of the image index
# GHCR serves for it, so a pin never falls behind a product release unseen.
# A pin on a release candidate is read against the newest candidate while
# that candidate leads to a version above the latest stable release. A
# release whose image is not published yet is reported PENDING.
#
# A pin cell that ends in `held: <reason>` records why its pin stays behind
# the newest release; such a pin is reported HELD with its reason and never
# counts as stale. A held commit pin whose repository cannot be read, as one
# that is gone, is HELD too, never unreadable. The version of a cell is the
# word after the package name when the cell reads `package <name> <version>`,
# else its first word.
#
# Every pin is read, so one unreadable source never hides another pin's line.
# Exit 0 when every pin is current or held, 1 when at least one is behind
# (each such line starts with STALE), 2 when a release could not be read (each
# such line starts with UNREADABLE), so a network failure never reads as a
# fresh pin.
set -euo pipefail
cd "$(dirname "$0")/../.."

readonly MATRIX=docs/VERSIONS.md

# One "matrix label<TAB>upstream repository" record per line. The label is the
# first cell of the row in docs/VERSIONS.md, backticks and all.
readonly WATCHED="\
zizmor	zizmorcore/zizmor
actionlint	rhysd/actionlint
shellcheck	koalaman/shellcheck
hadolint	hadolint/hadolint
cargo-semver-checks	obi1kenobi/cargo-semver-checks
trivy	aquasecurity/trivy
mdBook	rust-lang/mdBook
mdbook-toc	badboy/mdbook-toc
mdbook-mermaid	badboy/mdbook-mermaid
Standard Webhooks	standard-webhooks/standard-webhooks"

# The second cell of the matrix row whose first cell is $1, with the backticks
# stripped.
matrix_cell() {
  local row_label="$1"
  awk -F'|' -v want="$row_label" '
    NF >= 3 {
      label = $2; value = $3
      gsub(/`/, "", label); gsub(/^[ \t]+|[ \t]+$/, "", label)
      gsub(/`/, "", value); gsub(/^[ \t]+|[ \t]+$/, "", value)
      if (label == want) { print value; exit }
    }' "$MATRIX"
}

# The version a pin cell on stdin names: the word after the package name when
# the cell reads `package <name> <version>`, else its first word, the same
# token versions.sh reads.
cell_version() {
  awk '{
    if ($1 == "package" && NF >= 3) { v = $3; sub(/,$/, "", v); print v }
    else { print $1 }
    exit
  }'
}

# The reason a pin cell on stdin records for a pin held behind the newest
# release, the text after `held:` up to the end of the cell, or nothing.
cell_held() {
  sed -n 's/.*held: *\(.*\)$/\1/p' | sed 's/[[:space:]]*$//'
}

# The version the matrix row whose first cell is $1 pins.
matrix_pin() {
  local row_label="$1"
  matrix_cell "$row_label" | cell_version
}

# The newest version a registry metadata document on stdin names: its
# `latest` dist-tag, or its highest version by version order when it has
# none, as a package published only as a ballot is.
registry_newest() {
  local document tagged
  document="$(cat)"
  if tagged="$(jq -er '."dist-tags".latest' <<< "$document" 2>/dev/null)"; then
    printf '%s\n' "$tagged"
    return
  fi
  jq -er '.versions | keys[]' <<< "$document" | sort -V | tail -n 1 | grep .
}

# The release a guide's `package-list.json` on stdin marks `current`, the one
# its canonical site publishes as the current version; fails unless exactly one
# entry is marked.
package_list_current() {
  jq -er '[.list[]? | select(.current == true) | .version] | select(length == 1) | .[0]'
}

# The document id of the first attachment of the newest publication that
# carries any, in a Have your say initiative document on stdin.
initiative_newest() {
  jq -er '[.publications[]? | select((.attachments // []) | length > 0)]
    | sort_by(.publishedDate) | last | .attachments[0].documentId | select(type == "string")'
}

# One "package<TAB>version<TAB>tarball URL<TAB>sha256" record per profile
# package row of the matrix on stdin that pins a build its publisher
# overwrites in place: a MyHealth@EU CI build or an HL7 Europe Xt-EHR preview.
ci_build_pins() {
  awk -F'|' '
    NF >= 4 && ($3 ~ /tarball `https:\/\/build-fhir\.ehdsi\.eu\// || $3 ~ /tarball `https:\/\/hl7\.eu\/fhir\/[a-z0-9-]+\/xtehr\//) {
      k = $2; v = $3
      gsub(/[ `]/, "", k); gsub(/`/, "", v)
      n = split(v, t, /[[:space:]]+/)
      ver = ""; url = ""; sum = ""
      for (i = 1; i <= n; i++) {
        if (ver == "" && t[i] != "") ver = t[i]
        if (t[i] == "tarball") url = t[i + 1]
        if (t[i] == "sha256") sum = t[i + 1]
      }
      print k "\t" ver "\t" url "\t" sum
    }'
}

# The guides the MyHealth@EU CI index page on stdin links to, one per line.
ci_guides() {
  grep -oE 'href="https://build-fhir\.ehdsi\.eu/[a-z0-9-]+/?"' | sed -E 's#.*ehdsi\.eu/([a-z0-9-]+)/?"#\1#' | LC_ALL=C sort -u
}

# The MyHealth@EU CI guides the matrix knows, pinned or not: a guide listed on
# the index and missing here is a new guide to look at.
readonly CI_GUIDES_KNOWN="core
epd
eps
euvac
hdr
imaging
laboratory
mvc-package
ncp-api"

# The Chrome for Testing release the browser journeys run Chrome and
# chromedriver at, read against the newest Stable release the Chrome for
# Testing JSON endpoints publish (#821).
readonly CHROME_LABEL="Chrome for Testing (Chrome and chromedriver)"
readonly CHROME_FEED=https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions.json

# The version of the Stable channel in the last-known-good-versions JSON on
# stdin; fails when the document names no Stable version.
chrome_stable() {
  jq -er '.channels.Stable.version | select(type == "string" and length > 0)'
}

# curl held to HTTPS and TLS 1.2 or later, for every fetch this guard makes.
https_curl() {
  curl --proto '=https' --tlsv1.2 "$@"
}

# The release tag the releases/latest redirect URL on stdin names for the
# GitHub repository $1; fails on any other URL, such as the releases page a
# repository with no release redirects to.
release_url_tag() {
  local repository="$1" url tag
  local prefix="https://github.com/$repository/releases/tag/"
  url="$(cat)"
  [[ "$url" == "$prefix"?* ]] || return 1
  tag="${url#"$prefix"}"
  [[ "$tag" != */* ]] || return 1
  printf '%s\n' "$tag"
}

# The tag of the newest release of the GitHub repository $1. On failure it
# prints what each source answered.
newest_release_tag() {
  local repo="$1" api page
  if api="$(gh api "repos/$repo/releases/latest" --jq '.tag_name' 2>&1)" && [[ -n "$api" ]]; then
    printf '%s\n' "$api"
    return
  fi
  if page="$(https_curl -fsS -o /dev/null -w '%{redirect_url}' \
    "https://github.com/$repo/releases/latest" 2>&1)" && release_url_tag "$repo" <<< "$page"; then
    return
  fi
  printf 'the API answered %s; the releases/latest page answered %s\n' "$api" "${page:-nothing}"
  return 1
}

# The line one pin LABEL at PINNED gets against the newest release LATEST read
# from SOURCE: `current` when they are equal, `STALE` when they differ.
verdict() {
  local pin_name="$1" pinned_version="$2" newest_version="$3" source="$4"
  if [[ "$pinned_version" = "$newest_version" ]]; then
    printf 'current    %s %s (%s)\n' "$pin_name" "$pinned_version" "$source"
  else
    printf 'STALE      %s: pinned %s, newest upstream release %s (%s)\n' "$pin_name" "$pinned_version" "$newest_version" "$source"
  fi
}

# commit_verdict LABEL PINNED REPO BRANCH HEAD HELD [ERROR]: the line one
# commit pin gets against the newest commit HEAD of REPO BRANCH, or, when HEAD
# is empty, against a head that could not be read (ERROR says why). A pin whose
# cell records a held reason is HELD whether the head moved or could not be
# read, as a corpus whose repository is gone is.
commit_verdict() {
  local label="$1" pinned="$2" repo="$3" branch="$4" head="$5" held="$6" error="${7:-}"
  if [[ -z "$head" && -n "$held" ]]; then
    printf 'HELD       %s: pinned %s, the head of %s %s could not be read, held: %s\n' "$label" "$pinned" "$repo" "$branch" "$held"
  elif [[ -z "$head" ]]; then
    printf 'UNREADABLE %s: could not read the head of %s %s (%s)\n' "$label" "$repo" "$branch" "$error"
  elif [[ "$pinned" = "$head" ]]; then
    printf 'current    %s %s (%s %s)\n' "$label" "$pinned" "$repo" "$branch"
  elif [[ -n "$held" ]]; then
    printf 'HELD       %s: pinned %s, newest commit on %s %s, held: %s\n' "$label" "$pinned" "$branch" "$head" "$held"
  else
    printf 'STALE      %s: pinned %s, newest commit on %s %s (https://github.com/%s/commit/%s)\n' \
      "$label" "$pinned" "$branch" "$head" "$repo" "$head"
  fi
}

# The images the other FerroHEALTH products publish, one
# "image<TAB>repository<TAB>release tag prefix" record per line: every image
# ships with a release of its repository, tagged the prefix and the version.
readonly FAMILY_IMAGES="\
ferrobridge	FerroBRIDGE	v
ferrobridge-console	FerroBRIDGE	v
ferroehr	FerroEHR	v
ferroehr-postgres	FerroEHR	v
ferroehr-viewer	FerroEHR	v
ferrofed	FerroFED	v
ferrofed-console	FerroFED	v
ferropix	FerroPIX	v
ferropix-console	FerroPIX	v
ferrosmart	FerroSMART	ferrosmart-v
ferroterm	FerroTERM	v
ferroterm-console	FerroTERM	v
ferroterm-sync	FerroTERM	v"
readonly GHCR_INDEX='application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json'

# family_pins FILE...: one "image<TAB>tag<TAB>digest<TAB>files<TAB>held reason"
# record per distinct `ghcr.io/ferrohealth/<image>:<tag>@sha256:<digest>`
# reference in FILE, sorted, with the files that carry it joined by ", " and
# the text after a `held:` on a line that carries it, up to a cell boundary.
family_pins() {
  awk '
    {
      line = $0; held = ""
      if (match(line, /held: *[^|]*/)) {
        held = substr(line, RSTART, RLENGTH); sub(/^held: */, "", held); sub(/[ \t]+$/, "", held)
      }
      while (match(line, /ghcr\.io\/ferrohealth\/[a-z0-9-]+:[A-Za-z0-9._-]+@sha256:[0-9a-f]{64}/)) {
        ref = substr(line, RSTART + 20, RLENGTH - 20); line = substr(line, RSTART + RLENGTH)
        name = ref; sub(/:.*$/, "", name)
        tag = ref; sub(/^[^:]*:/, "", tag); sub(/@.*$/, "", tag)
        digest = ref; sub(/^.*@/, "", digest)
        key = name "\t" tag "\t" digest
        if (!(key in files)) { files[key] = FILENAME; keys[++n] = key }
        else if (index(", " files[key] ", ", ", " FILENAME ", ") == 0) { files[key] = files[key] ", " FILENAME }
        if (held != "" && !(key in reason)) reason[key] = held
      }
    }
    END { for (i = 1; i <= n; i++) print keys[i] "\t" files[keys[i]] "\t" reason[keys[i]] }
  ' "$@" | LC_ALL=C sort
}

# family_newest PREFIX: the highest stable version among the release tags on
# stdin that read PREFIX followed by a dotted version, without the prefix.
family_newest() {
  local prefix="$1"
  awk -v prefix="$prefix" '
    index($0, prefix) == 1 {
      version = substr($0, length(prefix) + 1)
      if (version ~ /^[0-9]+(\.[0-9]+)*$/) print version
    }' | sort -V | tail -n 1
}

# family_newest_candidate PREFIX STABLE: the highest pre-release version among
# the release tags on stdin that read PREFIX followed by a dotted version and a
# `-` suffix, without the prefix, when the version it leads to is above the
# stable release STABLE; nothing otherwise. A product cuts its next major as
# release candidates first, so a pin on a candidate follows the candidates
# until the stable release of that version is out.
family_newest_candidate() {
  local prefix="$1" stable="$2" candidate base
  candidate="$(awk -v prefix="$prefix" '
    index($0, prefix) == 1 {
      version = substr($0, length(prefix) + 1)
      if (version ~ /^[0-9]+(\.[0-9]+)*-[0-9A-Za-z.]+$/) print version
    }' | sort -V | tail -n 1)"
  [[ -n "$candidate" ]] || return 0
  base="${candidate%%-*}"
  [[ "$base" != "$stable" ]] || return 0
  [[ "$(printf '%s\n%s\n' "$stable" "$base" | sort -V | tail -n 1)" = "$base" ]] || return 0
  printf '%s\n' "$candidate"
}

# family_verdict IMAGE PINNED_TAG PINNED_DIGEST FILES HELD REPO RELEASE_TAG
# VERSION DIGEST: the line one product image pin gets against the latest
# release of REPO, tagged RELEASE_TAG for VERSION, whose image index GHCR
# serves at DIGEST. A pin at the latest version and digest is current; a pin
# behind it is STALE, or HELD when its line records a reason.
family_verdict() {
  local image="$1" pinned_tag="$2" pinned_digest="$3" files="$4" held="$5"
  local repo="$6" release_tag="$7" version="$8" digest="$9"
  local release="https://github.com/FerroHEALTH/$repo/releases/tag/$release_tag"
  if [[ "$pinned_tag" = "$version" && "$pinned_digest" = "$digest" ]]; then
    printf 'current    ghcr.io/ferrohealth/%s %s (%s %s; %s)\n' "$image" "$pinned_tag" "$repo" "$release_tag" "$files"
  elif [[ -n "$held" ]]; then
    printf 'HELD       ghcr.io/ferrohealth/%s: pinned %s in %s, latest release %s %s, held: %s\n' \
      "$image" "$pinned_tag" "$files" "$repo" "$release_tag" "$held"
  elif [[ "$pinned_tag" = "$version" ]]; then
    printf 'STALE      ghcr.io/ferrohealth/%s: pinned %s@%s in %s, but GHCR serves the index of %s at %s now (%s)\n' \
      "$image" "$pinned_tag" "$pinned_digest" "$files" "$version" "$digest" "$release"
  else
    printf 'STALE      ghcr.io/ferrohealth/%s: pinned %s in %s, latest release %s %s (%s) at %s@%s; check the Upgrade notes, Changed and Removed sections of every %s release after %s for configuration the pin moves with (https://github.com/FerroHEALTH/%s/releases)\n' \
      "$image" "$pinned_tag" "$files" "$repo" "$release_tag" "$release" "$version" "$digest" "$repo" "$pinned_tag" "$repo"
  fi
}

# ghcr_digest IMAGE TAG: the digest of the image index GHCR serves for
# ghcr.io/ferrohealth/IMAGE:TAG, read anonymously, or nothing when the tag is
# not published; fails when the registry could not be read.
ghcr_digest() {
  local image="$1" tag="$2" token headers status
  token="$(https_curl -fsS \
    "https://ghcr.io/token?scope=repository:ferrohealth/$image:pull" | jq -er .token)" || return 1
  headers="$(https_curl -sS -I -H "Authorization: Bearer $token" \
    -H "Accept: $GHCR_INDEX" "https://ghcr.io/v2/ferrohealth/$image/manifests/$tag" | tr -d '\r')" || return 1
  status="$(awk 'NR == 1 { print $2 }' <<< "$headers")"
  case "$status" in
    200) awk 'tolower($1) == "docker-content-digest:" { print $2 }' <<< "$headers" | grep -E '^sha256:[0-9a-f]{64}$' ;;
    404) ;;
    *) return 1 ;;
  esac
}

# family_check FILE...: compares every product image pin of FILE with the
# latest release of the product that publishes it; images of SELF_REPO are
# this repository's own and are skipped. Sets stale and unreadable.
family_check() {
  local pins image tag digest files held record repo prefix tags version candidate newest line
  pins="$(family_pins "$@")"
  while IFS=$'\t' read -r image tag digest files held; do
    [[ -n "$image" ]] || continue
    record="$(awk -F'\t' -v want="$image" '$1 == want { print $2 "\t" $3; exit }' <<< "$FAMILY_IMAGES")"
    repo="${record%%$'\t'*}"
    prefix="${record#*$'\t'}"
    if [[ -z "$repo" ]]; then
      printf 'UNREADABLE ghcr.io/ferrohealth/%s: pinned in %s, but no product of FAMILY_IMAGES publishes it\n' "$image" "$files"
      unreadable=1
      continue
    fi
    [[ "$repo" != "$SELF_REPO" ]] || continue
    if ! tags="$(gh api --paginate "repos/FerroHEALTH/$repo/releases?per_page=100" \
      --jq '.[] | select(.draft == false) | "\(.prerelease)\t\(.tag_name)"' 2>&1)"; then
      printf 'UNREADABLE ghcr.io/ferrohealth/%s: could not read the releases of FerroHEALTH/%s (%s)\n' "$image" "$repo" "$tags"
      unreadable=1
      continue
    fi
    version="$(awk -F'\t' '$1 == "false" { print $2 }' <<< "$tags" | family_newest "$prefix")"
    if [[ "$tag" == *-* && -n "$version" ]]; then
      candidate="$(awk -F'\t' '$1 == "true" { print $2 }' <<< "$tags" | family_newest_candidate "$prefix" "$version")"
      [[ -z "$candidate" ]] || version="$candidate"
    fi
    if [[ -z "$version" ]]; then
      printf 'UNREADABLE ghcr.io/ferrohealth/%s: FerroHEALTH/%s has no release tagged %s<version>\n' "$image" "$repo" "$prefix"
      unreadable=1
      continue
    fi
    if ! newest="$(ghcr_digest "$image" "$version")"; then
      printf 'UNREADABLE ghcr.io/ferrohealth/%s: could not read the digest of %s from GHCR\n' "$image" "$version"
      unreadable=1
      continue
    fi
    if [[ -z "$newest" ]]; then
      printf 'PENDING    ghcr.io/ferrohealth/%s: pinned %s in %s, latest release %s %s%s has no published image yet\n' \
        "$image" "$tag" "$files" "$repo" "$prefix" "$version"
      continue
    fi
    line="$(family_verdict "$image" "$tag" "$digest" "$files" "$held" "$repo" "$prefix$version" "$version" "$newest")"
    printf '%s\n' "$line"
    [[ "$line" != STALE* ]] || stale=1
  done <<< "$pins"
}

# The files whose product image pins `--family` reads, and the repository
# whose own images it skips.
readonly FAMILY_SOURCES=("$MATRIX")
readonly SELF_REPO=FerroBRIDGE

# The taiki-e/install-action commit pinned on the step of the workflow $2 that
# installs the tool $1 at a version, or nothing.
install_action_commit() {
  local tool="$1" workflow="$2"
  awk -v tool="$tool" '
    /uses: taiki-e\/install-action@[0-9a-f]+/ {
      commit = $0; sub(/.*install-action@/, "", commit); sub(/[^0-9a-f].*/, "", commit)
    }
    /^[ \t]*tool:/ {
      line = $0; sub(/^[ \t]*tool:[ \t]*/, "", line); n = split(line, tools, /[ ,]+/)
      for (i = 1; i <= n; i++) if (index(tools[i], tool "@") == 1) { print commit; exit }
    }' "$workflow"
}

# The version the workflow $2 installs the tool $1 at through
# taiki-e/install-action, or nothing.
install_action_pin() {
  local tool="$1" workflow="$2"
  awk -v tool="$tool" '
    /^[ \t]*tool:/ {
      line = $0; sub(/^[ \t]*tool:[ \t]*/, "", line); n = split(line, tools, /[ ,]+/)
      for (i = 1; i <= n; i++) if (index(tools[i], tool "@") == 1) { print substr(tools[i], length(tool) + 2); exit }
    }' "$workflow"
}

# The newest version of the tool $1 the manifest of the taiki-e/install-action
# commit $2 lists, the newest the action installs against its checksum.
install_action_latest() {
  local tool="$1" commit="$2"
  https_curl -fsS \
    "https://raw.githubusercontent.com/taiki-e/install-action/$commit/manifests/$tool.json" \
    | jq -er '.latest.version | select(type == "string" and length > 0)'
}

# Runs the Chrome for Testing reader, the product image readers and the
# verdicts over fixtures, and the matrix reader over the Chrome row, with no
# network.
self_test() {
  local failures=0 got
  expect() {
    local expected="$1" actual="$2" case_label="$3"
    if [[ "$actual" != "$expected" ]]; then
      printf 'pin-freshness: self-test: %s gave "%s", wanted "%s"\n' "$case_label" "$actual" "$expected" >&2
      failures=$((failures + 1))
    fi
  }
  got="$(chrome_stable <<< '{"timestamp":"2026-10-17T00:00:00Z","channels":{"Stable":{"channel":"Stable","version":"155.0.8059.84","revision":"1"},"Beta":{"channel":"Beta","version":"156.0.8100.10","revision":"2"}}}')"
  expect "155.0.8059.84" "$got" "the Stable channel of a feed"
  if got="$(chrome_stable <<< '{"channels":{"Beta":{"version":"156.0.8100.10"}}}' 2>/dev/null)"; then
    expect "a failure" "$got" "a feed with no Stable channel"
  fi
  if got="$(chrome_stable <<< 'not json' 2>/dev/null)"; then
    expect "a failure" "$got" "a feed that is no JSON"
  fi
  got="$(verdict "$CHROME_LABEL" 1.2.3.4 1.2.3.4 feed | cut -c1-10)"
  expect "current   " "$got" "an equal pin"
  got="$(verdict "$CHROME_LABEL" 1.2.3.4 1.2.3.5 feed | cut -c1-10)"
  expect "STALE     " "$got" "a pin behind the newest Stable"
  got="$(cell_version <<< 'package hl7.fhir.eu.laboratory 2.1.0, pin-set digest ab, tarball sha256 cd')"
  expect "2.1.0" "$got" "the version of a package cell"
  got="$(cell_version <<< 'v1.0.0 (grammar)')"
  expect "v1.0.0" "$got" "the first word of another cell"
  got="$(cell_held <<< 'package a 2.0.0, pin-set digest ab, held: 2.1.0 needs THO 7.4.0')"
  expect "2.1.0 needs THO 7.4.0" "$got" "the reason of a held pin"
  got="$(cell_held <<< 'package a 2.0.0, pin-set digest ab')"
  expect "" "$got" "a pin with no reason"
  got="$(commit_verdict L "$(printf 'a%.0s' {1..40})" o/r main "" "the repository is gone" "HTTP 404" | cut -c1-10)"
  expect "HELD      " "$got" "a held commit pin whose head cannot be read"
  got="$(commit_verdict L "$(printf 'a%.0s' {1..40})" o/r main "" "" "HTTP 404" | cut -c1-10)"
  expect "UNREADABLE" "$got" "a commit pin whose head cannot be read"
  got="$(commit_verdict L "$(printf 'a%.0s' {1..40})" o/r main "$(printf 'b%.0s' {1..40})" "" | cut -c1-10)"
  expect "STALE     " "$got" "a commit pin behind its branch"
  got="$(commit_verdict L "$(printf 'a%.0s' {1..40})" o/r main "$(printf 'a%.0s' {1..40})" "" | cut -c1-10)"
  expect "current   " "$got" "a commit pin at its branch head"
  got="$(registry_newest <<< '{"dist-tags":{"latest":"2.1.0"},"versions":{"2.0.0":{},"2.1.0":{}}}')"
  expect "2.1.0" "$got" "the latest tag of a package"
  got="$(registry_newest <<< '{"versions":{"0.9.0-ballot":{},"1.0.0-ballot":{}}}')"
  expect "1.0.0-ballot" "$got" "the highest version of a ballot-only package"
  got="$(package_list_current <<< '{"list":[{"version":"current"},{"version":"0.3.0","current":true},{"version":"0.2.0"}]}')"
  expect "0.3.0" "$got" "the current release of a package list"
  got="$(initiative_newest <<< '{"publications":[{"publishedDate":"2026/03/30 18:08:00","attachments":[]},{"publishedDate":"2026/11/23 09:17:20","attachments":[{"documentId":"090166e5374c0181"},{"documentId":"090166e5374c0182"}]},{"publishedDate":null,"attachments":[]}]}')"
  expect "090166e5374c0181" "$got" "the newest draft of an initiative"
  got="$(initiative_newest <<< '{"publications":[{"publishedDate":"2026/11/23 09:17:20","attachments":[{"documentId":"a"}]},{"publishedDate":"2027/05/02 10:00:00","attachments":[{"documentId":"b"}]}]}')"
  expect "b" "$got" "the adopted act of an initiative"
  # shellcheck disable=SC2016 # the backticks are the matrix's own text
  got="$(ci_build_pins <<< '| `myhealth.eu.fhir.core` | 1.0.1 files `134` digest `ab` tarball `https://build-fhir.ehdsi.eu/core/package.tgz` sha256 `cd` | x |
| `hl7.fhir.eu.base` | 2.0.1 files `75` digest `ef` | y |' | tr '\t' ' ')"
  expect "myhealth.eu.fhir.core 1.0.1 https://build-fhir.ehdsi.eu/core/package.tgz cd" "$got" "the CI build pins of the matrix"
  # shellcheck disable=SC2016 # the backticks are the matrix's own text
  got="$(ci_build_pins <<< '| `hl7.fhir.eu.imaging` | 1.0.0-alpha files `186` digest `ab` tarball `https://hl7.eu/fhir/imaging/xtehr/package.tgz` sha256 `cd` | x |
| `hl7.eu.fhir.xshare-yb` | 0.3.0 files `13` digest `ab` tarball `https://hl7.eu/fhir/ig/xshare-yb/0.3.0/package.tgz` sha256 `cd` | y |' | tr '\t' ' ')"
  expect "hl7.fhir.eu.imaging 1.0.0-alpha https://hl7.eu/fhir/imaging/xtehr/package.tgz cd" "$got" "an Xt-EHR preview pin of the matrix"
  got="$(ci_guides <<< '<a href="https://build-fhir.ehdsi.eu/hdr">x</a><a href="https://build-fhir.ehdsi.eu/core/">y</a><a href="https://example.org/z">' | paste -sd ' ' -)"
  expect "core hdr" "$got" "the guides of the CI index"
  got="$(package_list_current <<< '{"list":[{"version":"0.2.0"}]}' || echo none)"
  expect "none" "$got" "a package list that marks no current release"
  local fixture d1 d2
  fixture="$(mktemp)"
  d1="sha256:$(printf '1%.0s' {1..64})"
  d2="sha256:$(printf '2%.0s' {1..64})"
  printf '%s\n' \
    "| A | \`ghcr.io/ferrohealth/ferroterm:0.4.2@$d1\` | x |" \
    "    image: \${FERROPIX_IMAGE:-ghcr.io/ferrohealth/ferropix:0.0.26@$d2}  # held: the PIX configuration" \
    "| B | \`ghcr.io/ferrohealth/ferroterm:0.4.2@$d1\` | y |" \
    "    image: ghcr.io/ferrohealth/ferrobridge:\${FERROBRIDGE_VERSION:-0.0.27}" > "$fixture"
  got="$(family_pins "$fixture" | cut -f1,2,5 | tr '\t' ' ' | paste -sd ';' -)"
  expect "ferropix 0.0.26 the PIX configuration;ferroterm 0.4.2 " "$got" "the product image pins of a file"
  got="$(family_pins "$fixture" "$fixture" | awk -F'\t' '$1 == "ferroterm" { print $4 }')"
  expect "$fixture" "$got" "a file named once for a pin it carries twice"
  rm -f "$fixture"
  got="$(printf '%s\n' v0.0.9 v0.0.10 v0.0.11-rc1 ferrohealth-smart-v0.33.1 | family_newest v)"
  expect "0.0.10" "$got" "the newest stable release of a v-tagged product"
  got="$(printf '%s\n' ferrohealth-smart-v0.33.1 ferrosmart-v0.3.0 ferrosmart-v0.2.0 | family_newest ferrosmart-v)"
  expect "0.3.0" "$got" "the newest server release among crate releases"
  got="$(printf '%s\n' v6.0.0-rc9 v6.0.0-rc10 v5.8.0-rc1 | family_newest_candidate v 5.7.0)"
  expect "6.0.0-rc10" "$got" "the newest candidate of a version above the stable release"
  got="$(printf '%s\n' v6.0.0-rc9 v6.0.0-rc10 | family_newest_candidate v 6.0.0)"
  expect "" "$got" "no candidate once its version is released"
  got="$(printf '%s\n' v5.7.0-rc1 | family_newest_candidate v 5.7.1)"
  expect "" "$got" "no candidate of a version below the stable release"
  got="$(family_verdict ferroterm 0.4.7 "$d1" f "" FerroTERM v0.4.7 0.4.7 "$d1" | cut -c1-10)"
  expect "current   " "$got" "a pin at the latest release and digest"
  got="$(family_verdict ferroterm 0.4.7 "$d1" f "" FerroTERM v0.4.7 0.4.7 "$d2" | cut -c1-10)"
  expect "STALE     " "$got" "a pin whose tag now serves another digest"
  got="$(family_verdict ferroterm 0.4.2 "$d1" f "" FerroTERM v0.4.7 0.4.7 "$d2")"
  case "$got" in
    "STALE      ghcr.io/ferrohealth/ferroterm: pinned 0.4.2 in f, latest release FerroTERM v0.4.7 "*"Upgrade notes"*) ;;
    *) expect "a STALE line naming the release and the upgrade notes" "$got" "a pin behind the latest release" ;;
  esac
  got="$(family_verdict ferroterm 0.4.2 "$d1" f "a reason" FerroTERM v0.4.7 0.4.7 "$d2" | cut -c1-10)"
  expect "HELD      " "$got" "a held pin behind the latest release"
  got="$(release_url_tag aquasecurity/trivy <<< 'https://github.com/aquasecurity/trivy/releases/tag/v0.76.2')"
  expect "v0.76.2" "$got" "the tag of a releases/latest redirect"
  if got="$(release_url_tag aquasecurity/trivy <<< 'https://github.com/aquasecurity/trivy/releases')"; then
    expect "a failure" "$got" "a redirect to a repository with no release"
  fi
  if got="$(release_url_tag aquasecurity/trivy <<< 'https://github.com/rhysd/actionlint/releases/tag/v1.7.12')"; then
    expect "a failure" "$got" "a redirect to another repository"
  fi
  got="$(matrix_pin "$CHROME_LABEL")"
  case "$got" in
    [0-9]*.[0-9]*.[0-9]*.[0-9]*) ;;
    *) expect "a four-part version" "$got" "the Chrome for Testing row of $MATRIX" ;;
  esac
  local workflow_fixture
  workflow_fixture="$(mktemp)"
  printf '%s\n' '      - uses: taiki-e/install-action@1111111111111111111111111111111111111111 # v2.0.0' \
    '        with:' '          tool: zizmor@1.2.3,shellcheck@0.11.0' \
    '      - uses: taiki-e/install-action@2222222222222222222222222222222222222222 # v2.0.1' \
    '        with:' '          tool: cargo-deny@0.22.1' '          fallback: none' >"$workflow_fixture"
  expect 2222222222222222222222222222222222222222 "$(install_action_commit cargo-deny "$workflow_fixture")" "the action commit of a step"
  expect 1111111111111111111111111111111111111111 "$(install_action_commit shellcheck "$workflow_fixture")" "the action commit of a tool list"
  expect 0.11.0 "$(install_action_pin shellcheck "$workflow_fixture")" "the pin of a tool list"
  expect 0.22.1 "$(install_action_pin cargo-deny "$workflow_fixture")" "the pin of a step"
  expect "" "$(install_action_pin cargo-fuzz "$workflow_fixture")" "a tool no step installs"
  rm "$workflow_fixture"
  if [[ "$failures" -gt 0 ]]; then
    echo "pin-freshness: self-test: $failures check(s) failed" >&2
    exit 1
  fi
  echo "pin-freshness: self-test passed"
}

case "${1:-}" in
  "") ;;
  --self-test)
    self_test
    exit 0
    ;;
  --family)
    stale=0
    unreadable=0
    family_check "${FAMILY_SOURCES[@]}"
    [[ "$unreadable" -eq 0 ]] || exit 2
    exit "$stale"
    ;;
  *)
    echo "usage: scripts/checks/pin-freshness.sh [--family | --self-test]" >&2
    exit 2
    ;;
esac

stale=0
unreadable=0
while IFS=$'\t' read -r label repo; do
  [[ -n "$label" ]] || continue

  pinned="$(matrix_pin "$label")"
  if [[ -z "$pinned" ]]; then
    printf 'UNREADABLE %s: no pin row in %s\n' "$label" "$MATRIX"
    unreadable=1
    continue
  fi

  if ! tag="$(newest_release_tag "$repo")"; then
    printf 'UNREADABLE %s: could not read the newest release of %s (%s)\n' "$label" "$repo" "$tag"
    unreadable=1
    continue
  fi
  # A leading v is a version prefix only before a digit (v1.2.3, never a
  # tag such as version_133).
  latest="$tag"
  [[ $tag =~ ^v[0-9] ]] && latest="${tag#v}"

  if [[ "$pinned" = "$latest" ]]; then
    printf 'current    %s %s (%s)\n' "$label" "$pinned" "$repo"
  else
    printf 'STALE      %s: pinned %s, newest upstream release %s (https://github.com/%s/releases/tag/%s)\n' \
      "$label" "$pinned" "$latest" "$repo" "$tag"
    stale=1
  fi
done <<< "$WATCHED"

# One "tool<TAB>workflow" record per line: a CI tool taiki-e/install-action
# installs with `fallback: none`, read against the newest version the manifest
# of the pinned action release lists (FerroPIX #921). A newer upstream release
# reaches the pin through an action bump.
readonly WATCHED_INSTALLS="\
cargo-deny	.github/workflows/ci.yml"
while IFS=$'\t' read -r tool workflow; do
  [[ -n "$tool" ]] || continue
  pinned="$(install_action_pin "$tool" "$workflow")"
  commit="$(install_action_commit "$tool" "$workflow")"
  if [[ -z "$pinned" || -z "$commit" ]]; then
    printf 'UNREADABLE %s: %s installs it at no version through taiki-e/install-action\n' "$tool" "$workflow"
    unreadable=1
  elif ! latest="$(install_action_latest "$tool" "$commit")"; then
    printf 'UNREADABLE %s: could not read its manifest at taiki-e/install-action@%s\n' "$tool" "$commit"
    unreadable=1
  elif [[ "$pinned" = "$latest" ]]; then
    printf 'current    %s %s (the manifest of taiki-e/install-action@%s)\n' "$tool" "$pinned" "$commit"
  else
    printf 'STALE      %s: pinned %s, the manifest of taiki-e/install-action@%s lists %s\n' "$tool" "$pinned" "$commit" "$latest"
    stale=1
  fi
done <<< "$WATCHED_INSTALLS"

# One "matrix label<TAB>upstream repository<TAB>branch" record per line: a
# corpus pinned by commit on a repository that publishes no releases, read
# against the newest commit of the branch the pin follows. Each KDS fixture
# row pins one file, and the UCUM row a release tag, so none of them is read
# here.
readonly WATCHED_COMMITS="\
FHIRconnect specification source	SevKohler/FHIRconnect-spec	main
FHIRconnect mapping library (corpus, never an oracle)	SevKohler/FHIRconnect-mapping-lib	main
OMOCL corpus	SevKohler/OMOCL	main
HL7 v2 definitions (v2ig source of truth, never committed)	HL7/v2ig	main
FHIRPath test suite (R4)	FHIR/fhir-test-cases	master
HL7 v2+ licence page	HL7/v2plus	master
HL7 v2 samples: Microsoft FHIR-Converter	microsoft/FHIR-Converter	main
HL7 v2 samples: CDC ReportStream data tests	CDCgov/prime-reportstream	main
HL7 v2 samples: HL7 v2-to-FHIR benchmark messages	HL7/v2-to-fhir	master
HL7 v2 samples: NIST LRI (build time, never committed)	usnistgov/hit-mu-tools-resource-bundles	lri-r2
HL7 v2 samples: NIST LOI (build time, never committed)	usnistgov/hit-mu-tools-resource-bundles	loi-r1
HL7 v2 samples: NIST syndromic surveillance (build time, never committed)	usnistgov/hit-mu-tools-resource-bundles	ss-r2
HL7 v2 samples: AIRA MQE (build time, never committed)	immregistries/mqe	master
HL7 v2 legacy tables (NIST IGAMT export, never committed)	usnistgov/igamt-hl7Tools-service	master"

# The first 40-hex commit in the second cell of the matrix row whose first cell
# is $1.
matrix_commit() {
  local row_label="$1"
  awk -F'|' -v want="$row_label" '
    NF >= 3 {
      label = $2; value = $3
      gsub(/`/, "", label); gsub(/^[ \t]+|[ \t]+$/, "", label)
      if (label == want && match(value, /[0-9a-f]{40}/)) { print substr(value, RSTART, RLENGTH); exit }
    }' "$MATRIX"
}

while IFS=$'\t' read -r label repo branch; do
  [[ -n "$label" ]] || continue

  pinned="$(matrix_commit "$label")"
  if [[ -z "$pinned" ]]; then
    printf 'UNREADABLE %s: no commit pin in %s\n' "$label" "$MATRIX"
    unreadable=1
    continue
  fi

  held="$(matrix_cell "$label" | cell_held)"
  if head="$(gh api "repos/$repo/commits/$branch" --jq '.sha' 2>&1)"; then
    line="$(commit_verdict "$label" "$pinned" "$repo" "$branch" "$head" "$held")"
  else
    line="$(commit_verdict "$label" "$pinned" "$repo" "$branch" "" "$held" "$head")"
  fi
  printf '%s\n' "$line"
  case "$line" in
    STALE*) stale=1 ;;
    UNREADABLE*) unreadable=1 ;;
  esac
done <<< "$WATCHED_COMMITS"

# One "matrix label<TAB>registry metadata URL" record per line: a FHIR package
# pinned by version, read against the `latest` dist-tag the FHIR package
# registry publishes for it (the npm registry shape both registries speak),
# or, for a package with ballot versions only and no `latest` tag, against its
# highest version. Of the profile set only the two roots with a `latest` tag
# are read: every other row is pinned at the version a dependent names. The
# corpora the eehrxf crate reads are read by their package rows (#1335). A
# guide no registry lists at its pinned version is read at its canonical
# site's `package-list.json`, the source its pin is fetched from (#2029).
readonly WATCHED_PACKAGES="\
hl7.fhir.r3.core	https://packages.fhir.org/hl7.fhir.r3.core
hl7.fhir.r4.core	https://packages.fhir.org/hl7.fhir.r4.core
hl7.fhir.r4b.core	https://packages.fhir.org/hl7.fhir.r4b.core
hl7.fhir.r5.core	https://packages.fhir.org/hl7.fhir.r5.core
hl7.fhir.r6.core	https://packages2.fhir.org/packages/hl7.fhir.r6.core
hl7.terminology (THO)	https://packages.fhir.org/hl7.terminology
hl7.fhir.uv.v2mappings (the v2-to-FHIR IG)	https://packages.fhir.org/hl7.fhir.uv.v2mappings
hl7.fhir.eu.base	https://packages.fhir.org/hl7.fhir.eu.base
hl7.fhir.uv.ips	https://packages.fhir.org/hl7.fhir.uv.ips
hl7.fhir.r3.examples	https://packages.fhir.org/hl7.fhir.r3.examples
hl7.fhir.r4.examples	https://packages.fhir.org/hl7.fhir.r4.examples
hl7.fhir.r4b.examples	https://packages.fhir.org/hl7.fhir.r4b.examples
hl7.fhir.r5.examples	https://packages.fhir.org/hl7.fhir.r5.examples
hl7.fhir.r6.examples	https://packages2.fhir.org/packages/hl7.fhir.r6.examples
Xt-EHR EHDS Logical Information Models	https://packages.fhir.org/xtehr.eu.ehds.models
HL7 Europe Base and Core	https://packages.fhir.org/hl7.fhir.eu.base
HL7 Europe Patient Summary	https://packages.fhir.org/hl7.fhir.eu.eps
HL7 Europe Medication Prescription and Dispense	https://packages.fhir.org/hl7.fhir.eu.mpd
HL7 Europe Laboratory Report	https://packages.fhir.org/hl7.fhir.eu.laboratory
HL7 Europe Imaging Report	https://packages.fhir.org/hl7.fhir.eu.imaging
HL7 Europe Hospital Discharge Report	https://packages.fhir.org/hl7.fhir.eu.hdr
MyHealth@EU Master Value Sets Catalogue	https://packages.fhir.org/myhealth.eu.fhir.mvc-package
HL7 France FR Core	https://packages.fhir.org/hl7.fhir.fr.core
hl7.eu.fhir.xshare-yb	https://hl7.eu/fhir/ig/xshare-yb/package-list.json"


while IFS=$'\t' read -r label url; do
  [[ -n "$label" ]] || continue

  pinned="$(matrix_pin "$label")"
  if [[ -z "$pinned" ]]; then
    printf 'UNREADABLE %s: no pin row in %s\n' "$label" "$MATRIX"
    unreadable=1
    continue
  fi

  reader=registry_newest
  [[ "$url" != */package-list.json ]] || reader=package_list_current
  if ! latest="$(https_curl -fsSL "$url" | "$reader" 2>&1)"; then
    printf 'UNREADABLE %s: could not read the latest version at %s (%s)\n' "$label" "$url" "$latest"
    unreadable=1
    continue
  fi

  held="$(matrix_cell "$label" | cell_held)"
  if [[ "$pinned" = "$latest" ]]; then
    printf 'current    %s %s (%s)\n' "$label" "$pinned" "$url"
  elif [[ -n "$held" ]]; then
    printf 'HELD       %s: pinned %s, the registry names %s latest, held: %s (%s)\n' "$label" "$pinned" "$latest" "$held" "$url"
  else
    printf 'STALE      %s: pinned %s, the registry names %s latest (%s)\n' "$label" "$pinned" "$latest" "$url"
    stale=1
  fi
done <<< "$WATCHED_PACKAGES"

# One "matrix label<TAB>initiative id" record per line: a draft implementing
# act pinned by the document ids Have your say serves it under.
readonly WATCHED_INITIATIVES="\
EHDS draft EEHRxF implementing act	17512
EHDS draft testing environment implementing act	17513"

while IFS=$'\t' read -r label initiative; do
  [[ -n "$label" ]] || continue
  url="https://ec.europa.eu/info/law/better-regulation/brpapi/groupInitiatives/$initiative"
  pinned="$(matrix_pin "$label")"
  if [[ -z "$pinned" ]]; then
    printf 'UNREADABLE %s: no pin row in %s\n' "$label" "$MATRIX"
    unreadable=1
    continue
  fi
  if ! latest="$(https_curl -fsSL "$url" | initiative_newest 2>&1)"; then
    printf 'UNREADABLE %s: could not read the newest publication at %s (%s)\n' "$label" "$url" "$latest"
    unreadable=1
    continue
  fi
  verdict "$label" "$pinned" "$latest" "$url"
  [[ "$pinned" = "$latest" ]] || stale=1
done <<< "$WATCHED_INITIATIVES"
# Each MyHealth@EU CI build and HL7 Europe Xt-EHR preview, read against the
# build its URL serves now: the version and date of its package.manifest.json,
# and the sha256 of its bytes, since the publisher overwrites a build in place.
readonly CI_INDEX=https://build-fhir.ehdsi.eu/
while IFS=$'\t' read -r package version url sum; do
  [[ -n "$package" ]] || continue
  manifest_url="${url%/package.tgz}/package.manifest.json"
  if ! manifest="$(https_curl -fsSL "$manifest_url" 2>&1)" \
    || ! served="$(jq -er '"\(.version) \(.date)"' <<< "$manifest" 2>&1)"; then
    printf 'UNREADABLE %s: could not read %s (%s)\n' "$package" "$manifest_url" "${served:-$manifest}"
    unreadable=1
    continue
  fi
  if ! got="$(https_curl -fsSL "$url" | shasum -a 256 | cut -d' ' -f1)" || [[ "$got" = "$(printf '' | shasum -a 256 | cut -d' ' -f1)" ]]; then
    printf 'UNREADABLE %s: could not download %s\n' "$package" "$url"
    unreadable=1
    continue
  fi
  if [[ "${served%% *}" = "$version" && "$got" = "$sum" ]]; then
    printf 'current    %s %s, CI build %s (%s)\n' "$package" "$version" "${served#* }" "$url"
  else
    printf 'STALE      %s: pinned the CI build %s with sha256 %s, %s now serves %s built %s with sha256 %s\n' \
      "$package" "$version" "$sum" "$url" "${served%% *}" "${served#* }" "$got"
    stale=1
  fi
done < <(ci_build_pins < "$MATRIX")

if ! guides="$(https_curl -fsSL "$CI_INDEX" | ci_guides)" || [[ -z "$guides" ]]; then
  printf 'UNREADABLE MyHealth@EU CI guides: could not read the index at %s\n' "$CI_INDEX"
  unreadable=1
elif new_guides="$(LC_ALL=C comm -23 <(printf '%s\n' "$guides") <(printf '%s\n' "$CI_GUIDES_KNOWN" | LC_ALL=C sort))" && [[ -n "$new_guides" ]]; then
  printf 'STALE      MyHealth@EU CI guides: %s lists guides this script does not know: %s\n' "$CI_INDEX" "$(paste -sd ' ' - <<< "$new_guides")"
  stale=1
else
  printf 'current    MyHealth@EU CI guides (%s)\n' "$CI_INDEX"
fi

pinned="$(matrix_pin "$CHROME_LABEL")"
if [[ -z "$pinned" ]]; then
  printf 'UNREADABLE %s: no pin row in %s\n' "$CHROME_LABEL" "$MATRIX"
  unreadable=1
elif ! latest="$(https_curl -fsSL "$CHROME_FEED" | chrome_stable 2>&1)"; then
  printf 'UNREADABLE %s: could not read the newest Stable release from %s (%s)\n' \
    "$CHROME_LABEL" "$CHROME_FEED" "$latest"
  unreadable=1
else
  verdict "$CHROME_LABEL" "$pinned" "$latest" "$CHROME_FEED"
  [[ "$pinned" = "$latest" ]] || stale=1
fi

# Each family script pinned in docs/VERSIONS.md, against the newest commit of
# its master for that path (scripts/checks/family-scripts.sh --stale).
family_code=0
family_out="$(bash scripts/checks/family-scripts.sh --stale)" || family_code=$?
[[ -z "$family_out" ]] || printf '%s\n' "$family_out"
case "$family_code" in
  0) ;;
  1) stale=1 ;;
  *) unreadable=1 ;;
esac

[[ "$unreadable" -eq 0 ]] || exit 2
exit "$stale"
