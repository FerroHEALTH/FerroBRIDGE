#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/vendor/mirror.sh
#
# The vendor mirror: the pinned bytes of an artefact its publisher rebuilds
# in place, each in an immutable release of its own, tagged
# `vendor-mirror-<sha256>` with the file as its one asset, which
# scripts/vendor/lib/pinned.sh reads when the URL of a pin serves other bytes.
# A re-pin adds a release and never changes one, so the repository's
# immutable releases stay on (#2772).
#
# Usage:
#   scripts/vendor/mirror.sh publish FILE...  # each file under the release of its sha256,
#                                             # refused unless a pin names that sha256
#   scripts/vendor/mirror.sh check            # every Mirror: URL a PROVENANCE.md names serves
#                                             # the bytes of the sha256 in its tag
#
# `profile-packages.sh --mirror-stage <dir>` writes the canonical-site
# tarballs to publish; a pinned page is published from its committed copy.
# Only bytes whose licence allows the copy belong here.
#
# Requires: curl, shasum, git, and gh for publish.
#
# No specification governs this file; it is FerroBRIDGE's own design.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
# shellcheck source=scripts/vendor/lib/pinned.sh
# shellcheck disable=SC1091 # shellcheck is not run with -x; the library is checked on its own
. "$root/scripts/vendor/lib/pinned.sh"

repo="FerroHEALTH/FerroBRIDGE"

die() {
  echo "mirror: $*" >&2
  exit 1
}

sha256_of() {
  shasum -a 256 "$1" | cut -d' ' -f1
}

# Publishes each file under the release of its sha256, once a pin names it.
publish() {
  local file sha name tag held
  [[ "$#" -gt 0 ]] || die "usage: scripts/vendor/mirror.sh publish FILE..."
  for file in "$@"; do
    [[ -f "$file" ]] || die "$file is no file"
    sha="$(sha256_of "$file")"
    name="$(basename "$file")"
    git grep -qF "$sha" -- scripts/vendor docs/VERSIONS.md \
      || die "$file: no pin names its sha256 $sha"
    tag="vendor-mirror-$sha"
    if held="$(gh release view "$tag" --repo "$repo" --json assets --jq '.assets[].name' 2> /dev/null)"; then
      grep -qxF "$name" <<< "$held" || die "$tag holds no $name, and its release cannot change"
      echo "mirror: $tag already holds $name"
      continue
    fi
    gh release create "$tag" "$file" --repo "$repo" --prerelease --latest=false \
      --title "Vendor mirror: $name" \
      --notes "The pinned bytes of \`$name\`, sha256 \`$sha\`, which \`scripts/vendor/lib/pinned.sh\` reads when the URL of its pin serves other bytes."
    echo "mirror: published $name as $tag"
  done
}

# Fetches every Mirror: URL a PROVENANCE.md names and holds it to the
# sha256 in its tag.
check() {
  local url sha tmp got bad=0 count=0
  tmp="$(mktemp -d)"
  # shellcheck disable=SC2064 # the scratch path is fixed now, on purpose
  trap "rm -rf '$tmp'" EXIT
  while read -r url; do
    [[ -n "$url" ]] || continue
    count=$((count + 1))
    # shellcheck disable=SC2154 # pinned_mirror is set by pinned.sh, sourced above
    sha="$(grep -oE "^$pinned_mirror/vendor-mirror-[0-9a-f]{64}/" <<< "$url" | grep -oE '[0-9a-f]{64}' || true)"
    if [[ -z "$sha" ]]; then
      echo "mirror: $url is no vendor-mirror-<sha256> asset" >&2
      bad=1
      continue
    fi
    if ! curl --proto '=https' --tlsv1.2 -fsSL --retry 2 -m 300 -o "$tmp/asset" "$url"; then
      echo "mirror: $url is not served" >&2
      bad=1
      continue
    fi
    got="$(sha256_of "$tmp/asset")"
    if [[ "$got" != "$sha" ]]; then
      echo "mirror: $url serves sha256 $got" >&2
      bad=1
    fi
  done <<< "$(git grep -hoE '^- Mirror: https://[^,]+' -- 'docs/specs/**/PROVENANCE.md' | sed 's/^- Mirror: //' | sort -u)"
  [[ "$bad" -eq 0 ]] || die "a mirror asset a provenance file names is missing or moved"
  echo "mirror: $count asset(s) served at their sha256"
}

case "${1:-}" in
  publish)
    shift
    publish "$@"
    ;;
  check)
    [[ "$#" -eq 1 ]] || die "usage: scripts/vendor/mirror.sh check"
    check
    ;;
  *) die "usage: scripts/vendor/mirror.sh publish FILE... | check" ;;
esac
