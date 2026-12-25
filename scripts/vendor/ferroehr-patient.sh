#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/vendor/ferroehr-patient.sh
#
# Vendors the reference CDR's patient PERSON definitions into
# crates/eehrxf/templates/ferroehr-patient/
# (.claude/rules/vendored-inputs.md): the present ADL 2 archetype and the first
# one, each pinned by a row of docs/VERSIONS.md by repository, commit, path and
# sha256. From the commit of the present one come FerroEHR's record of the texts
# earlier releases shipped under its id (former.sha256) and the PROVENANCE.md it
# keeps beside the archetype.
#
# The Patient party contexts of `annex-x` map them: the server ships both and
# writes the present one.
#
# Usage:
#   scripts/vendor/ferroehr-patient.sh
#
# Requires: curl, shasum, awk.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

# shellcheck source=scripts/vendor/lib/corpus.sh
# shellcheck disable=SC1091 # shellcheck is not run with -x; the library is checked on its own
. "$root/scripts/vendor/lib/corpus.sh"

corpus_require curl shasum awk

# The present definition last: its commit gives the record and the provenance.
items=(
  "FerroEHR first patient PERSON definition"
  "FerroEHR patient PERSON definition"
)
dest="crates/eehrxf/templates/ferroehr-patient"

tmp="$(mktemp -d)"
# shellcheck disable=SC2064 # the directory is fixed now, so expand it now
trap "rm -rf '$tmp'" EXIT

files=""
commit=""
repo=""
for item in "${items[@]}"; do
  pin="$(corpus_pin_cell "$item")"
  repo="$(corpus_pin_repo "$pin")"
  pinned="$(corpus_pin_commit "$pin")"
  commit="$pinned"
  # The pin cell reads `<repo> commit <sha> path <path> sha256 <digest>`.
  path="$(awk '{ for (i = 1; i < NF; i++) if ($i == "path") { print $(i + 1); exit } }' <<< "$pin")"
  want="$(awk '{ for (i = 1; i < NF; i++) if ($i == "sha256") { print $(i + 1); exit } }' <<< "$pin")"
  [ -n "$path" ] || die "the pin '$pin' names no path"
  grep -qE '^[0-9a-f]{64}$' <<< "$want" || die "the pin '$pin' names no sha256"

  raw="https://raw.githubusercontent.com/$repo/$commit"
  name="$(basename "$path")"
  say "$repo at $commit: $path"
  corpus_download "$raw/$path" "$tmp/$name" || die "download of $path failed"
  got="$(corpus_sha256 "$tmp/$name")"
  [ "$got" = "$want" ] || die "$path hashes to $got, the pin records $want"
  grep -q 'Creative Commons Attribution-ShareAlike 3.0' "$tmp/$name" \
    || die "$name no longer states the CC-BY-SA 3.0 licence"
  bytes="$(wc -c < "$tmp/$name" | tr -d '[:space:]')"
  files="$files
- File: \`$name\`, $bytes bytes, sha256 \`$got\`, commit \`$commit\`, path \`$path\`"
  upstream_provenance="$(dirname "$path")/PROVENANCE.md"
  record="$(dirname "$(dirname "$path")")/former.sha256"
done

corpus_download "$raw/$upstream_provenance" "$tmp/UPSTREAM-PROVENANCE.md" \
  || die "download of $upstream_provenance failed"
corpus_download "$raw/$record" "$tmp/former.sha256" || die "download of $record failed"
grep -qvE '^[0-9a-f]{64}  [^ ]+\.adls$' "$tmp/former.sha256" \
  && die "$record holds a line that is no digest of a definition"

rm -rf "$dest"
mkdir -p "$dest"
mv "$tmp"/*.adls "$dest/"
mv "$tmp/former.sha256" "$dest/former.sha256"
mv "$tmp/UPSTREAM-PROVENANCE.md" "$dest/UPSTREAM-PROVENANCE.md"

fetched="$(corpus_fetched)"

cat > "$dest/PROVENANCE.md" << PROV
<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the FerroEHR patient PERSON definitions

Two ADL 2 archetypes and \`former.sha256\`, vendored verbatim by \`scripts/vendor/ferroehr-patient.sh\`
(.claude/rules/vendored-inputs.md), with the provenance its publisher keeps
beside it as \`UPSTREAM-PROVENANCE.md\`. Never edit a file here: change the
pin in docs/VERSIONS.md and re-run the script.

- Source: <https://github.com/$repo>, the definitions the reference CDR loads
  before it serves$files
- File: \`former.sha256\`, commit \`$commit\`, path \`$record\`: the texts earlier
  releases of FerroEHR shipped under the id of a definition that has gained
  something since
- Fetched: $fetched
- Licence: each archetype states its own in \`other_details["licence"]\`, the
  Creative Commons Attribution-ShareAlike 3.0 License, as an adaptation of the
  openEHR CKM archetypes its \`derived_from\` entry and \`UPSTREAM-PROVENANCE.md\`
  name (copyright openEHR Foundation).
- Use: the templates of the Patient party contexts of \`annex-x\`, embedded in the
  server, and the fixtures of its cases. The server writes the present one and
  reads both. It takes a CDR that holds a text \`former.sha256\` lists as one that
  holds the present text.
PROV

say "done"
