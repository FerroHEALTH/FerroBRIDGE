# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# shellcheck shell=bash
# Shared helpers for the corpora pinned file by file, by URL and sha256.
#
# A FHIR package served by the package registry or a page of a published
# specification has no git commit to pin, so each artefact is pinned by the
# URL it is fetched from and the sha256 of its bytes. A vendor script calls
# `pinned_begin` once, then for each corpus declares its artefacts with `pin`
# and calls `pinned_corpus`, which:
#
# - checks the pins against the corpus row of docs/VERSIONS.md, whose Pin
#   cell carries the pin-set digest (sha256 over the sorted
#   `mode  file  url  sha256` lines), so changing any pin changes the matrix;
# - downloads every artefact into a scratch directory, from its URL or, when
#   the URL serves other bytes, from the mirror (`pinned_fetch`), and fails,
#   before it touches the tree, when neither serves the pinned sha256;
# - writes each `commit` artefact verbatim under docs/specs/<corpus>/, each
#   `cache` artefact under the git-ignored .vendor-cache/<corpus>/, and
#   fetches nothing for a `manual` row (a source behind a login or a bot
#   challenge);
# - derives each `pdftext` artefact with `pdftotext -layout` from the PDF of
#   the same corpus its URL field names, beside that PDF and with its mode,
#   so a cached PDF yields cached text;
# - writes docs/specs/<corpus>/PROVENANCE.md, which names every artefact, its
#   URL, version, sha256 and licence, whatever its mode.
#
# A `cache` artefact is material whose licence does not allow redistribution,
# or whose licence is unclear: it is read locally and never committed.
# Re-running with unchanged pins and unchanged upstream bytes reproduces the
# tree byte for byte; only the fetch date in PROVENANCE.md moves.
#
# With PINNED_DIGESTS_ONLY=1 a script prints each corpus and its pin-set
# digest and fetches nothing, which is how a re-pin reads the digest it
# writes into docs/VERSIONS.md.
#
# Requires: curl, shasum, awk, and scripts/vendor/lib/corpus.sh sourced first.
#
# No specification governs this file; it is FerroBRIDGE's own design, taken
# from FerroFED's library of the same name with the eehrxf crate (#1314).

pinned_cache_root=".vendor-cache"
# Where the pinned bytes of an artefact its publisher rebuilds in place are
# kept: one immutable release per sha256, tagged `vendor-mirror-<sha256>`,
# whose one asset is the file (pinned_mirror_url). A re-pin adds a release
# and never changes one. It serves only bytes a pin names, and those only
# where their licence allows the copy; `scripts/vendor/mirror.sh` publishes
# and checks them.
pinned_mirror="https://github.com/FerroHEALTH/FerroBRIDGE/releases/download"
pinned_browser_ua="Mozilla/5.0"
pinned_table=""

# The scratch directory every download of this run lands in, removed when the
# script exits.
pinned_begin() {
  pinned_scratch="$(mktemp -d)"
  # shellcheck disable=SC2064 # the scratch path is fixed now, on purpose
  trap "rm -rf '$pinned_scratch'" EXIT
}

# The mirror URL of the bytes with sha256 $1 published as the file $2.
pinned_mirror_url() {
  printf '%s/vendor-mirror-%s/%s\n' "$pinned_mirror" "$1" "$2"
}

# pinned_fetch OUT URL SHA256 FILE
#
# Fetches URL into OUT and holds it to SHA256. When URL fails or serves other
# bytes, as a CI build rebuilt in place does, it fetches the mirror URL of
# SHA256 and FILE and holds that to SHA256 too. Returns 1, with each source
# and the sha256 it served on standard error, when neither serves the pinned
# bytes, and never leaves unverified bytes at OUT. A deliberate re-pin still
# moves the sha256: the mirror only serves bytes a pin already names. Reads
# the User-Agent `ua` the caller sets, as fetch_url does.
pinned_fetch() {
  local out="$1" url="$2" sha="$3" file="$4" got mirror
  if fetch_url "$out" "$url"; then
    got="$(corpus_sha256 "$out")"
    [ "$got" = "$sha" ] && return 0
    echo "   $url serves sha256 $got, the pin records $sha; reading the pinned bytes from the mirror" >&2
  else
    echo "   $url could not be read; reading the pinned bytes from the mirror" >&2
  fi
  rm -f "$out"
  mirror="$(pinned_mirror_url "$sha" "$file")"
  if fetch_url "$out" "$mirror"; then
    got="$(corpus_sha256 "$out")"
    if [ "$got" = "$sha" ]; then
      echo "   $mirror: the pinned bytes" >&2
      return 0
    fi
    echo "   $mirror serves sha256 $got, the pin records $sha" >&2
  fi
  rm -f "$out"
  return 1
}

# pin MODE FILE VERSION URL SHA256 LICENCE [NOTE]
#
# Adds one artefact to the corpus being declared. MODE is commit, cache,
# manual or pdftext; SHA256 is `-` for a manual or a pdftext row, and the URL
# of a pdftext row is the file name of the PDF it is extracted from. LICENCE is the licence statement as
# the publisher makes it (quoted verbatim where it is quoted) or the legal
# ground on which the text is free.
pin() {
  local mode="$1" file="$2" version="$3" url="$4" sha="$5" licence="$6" note="${7:--}"
  case "$mode" in
    commit | cache)
      grep -qE '^[0-9a-f]{64}$' <<< "$sha" || die "$file: '$sha' is not a sha256"
      ;;
    manual | pdftext) [ "$sha" = "-" ] || die "$file: a $mode row pins no sha256" ;;
    *) die "$file has mode '$mode', not commit, cache, manual or pdftext" ;;
  esac
  case "$file" in
    */* | .* | '') die "'$file' is not a plain file name" ;;
    *) ;;
  esac
  case "$version$url$licence$note" in
    *$'\t'* | *$'\n'*) die "$file: a pin field carries a tab or a line break" ;;
    *) ;;
  esac
  local line
  printf -v line '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$mode" "$file" "$version" "$url" "$sha" "$licence" "$note"
  pinned_table="$pinned_table$line"
}

# The pin-set digest of the table $1: sha256 over its sorted
# `mode  file  url  sha256` lines.
pinned_digest() {
  awk -F'\t' 'NF >= 5 { print $1 "  " $2 "  " $4 "  " $5 }' <<< "$1" |
    LC_ALL=C sort | shasum -a 256 | cut -d' ' -f1
}

# Escapes the pipes of a value for Markdown.
pinned_md() {
  local text="$1"
  printf '%s' "${text//|/\\|}"
}

# pinned_corpus DIR ITEM TITLE ABOUT AGENT READ_BY
#
# Vendors the artefacts declared with `pin` since the last call. DIR is the
# corpus directory under docs/specs/, ITEM the Item cell of its
# docs/VERSIONS.md row, TITLE the provenance heading, ABOUT the Markdown
# paragraphs that say what the corpus is and on what ground each part is or
# is not redistributed, AGENT `browser` for a publisher that refuses a
# non-browser User-Agent (empty otherwise), and READ_BY the issue and code
# that read the corpus.
pinned_corpus() {
  local dir="$1" item="$2" title="$3" about="$4" agent="${5:-}" read_by="${6:-}"
  [ -n "$read_by" ] || die "$dir: no READ_BY names what reads the corpus"
  local pins="$pinned_table"
  local dest="docs/specs/$dir" cache="$pinned_cache_root/$dir"
  # shellcheck disable=SC2154 # corpus_ua is set by corpus.sh, sourced first
  local ua="$corpus_ua" cell want digest tmp
  local mode file version url sha licence note got bad=0
  pinned_table=""
  [ "$agent" = "browser" ] && ua="$pinned_browser_ua"
  [ -d "${pinned_scratch:-}" ] || die "pinned_begin was not called"
  [ -n "$pins" ] || die "$dir: no artefact is pinned"

  digest="$(pinned_digest "$pins")"
  # A re-pin reads the new digest for docs/VERSIONS.md here, with nothing
  # fetched and nothing written.
  if [ "${PINNED_DIGESTS_ONLY:-}" = "1" ]; then
    printf '%s %s\n' "$dir" "$digest"
    return 0
  fi

  cell="$(corpus_pin_cell "$item")"
  want="$(grep -oE '[0-9a-f]{64}' <<< "$cell" | head -n1)"
  # shellcheck disable=SC2154 # corpus_matrix is set by corpus.sh, sourced first
  [ -n "$want" ] || die "the '$item' row of $corpus_matrix names no pin-set digest"
  [ "$digest" = "$want" ] \
    || die "$dir: the pins have pin-set digest $digest, $corpus_matrix records $want"

  tmp="$pinned_scratch/$dir"
  mkdir -p "$tmp"

  while IFS=$'\t' read -r mode file version url sha licence note; do
    case "$mode" in
      commit | cache) ;;
      *) continue ;;
    esac
    say "$dir: fetching $file"
    if ! pinned_fetch "$tmp/$file" "$url" "$sha" "$file"; then
      # shellcheck disable=SC2154 # corpus_script is set by corpus.sh, sourced first
      printf '%s: %s: neither %s nor the mirror serves %s at sha256 %s\n' \
        "$corpus_script" "$dir" "$url" "$file" "$sha" >&2
      bad=1
    fi
  done <<< "$pins"
  [ "$bad" -eq 0 ] || die "$dir: an upstream hash moved; the tree is unchanged"

  rm -rf "$dest" "$cache"
  mkdir -p "$dest"
  while IFS=$'\t' read -r mode file version url sha licence note; do
    case "$mode" in
      commit) cp "$tmp/$file" "$dest/$file" ;;
      cache)
        mkdir -p "$cache"
        cp "$tmp/$file" "$cache/$file"
        ;;
      *) ;;
    esac
  done <<< "$pins"
  pinned_pdftext "$dir" "$pins"

  pinned_provenance "$dir" "$title" "$about" "$pins" "$digest" "$ua" "$read_by"
}

# Extracts the text of each pdftext row of the pins $2 of the corpus $1 from
# its source PDF, into the directory that PDF was written to.
pinned_pdftext() {
  local dir="$1" pins="$2" mode file version url sha licence note src out
  while IFS=$'\t' read -r mode file version url sha licence note; do
    [ "$mode" = "pdftext" ] || continue
    corpus_require pdftotext
    src=""
    for out in "docs/specs/$dir" "$pinned_cache_root/$dir"; do
      [ -f "$out/$url" ] && src="$out/$url" && break
    done
    [ -n "$src" ] || die "$dir: $file extracts from $url, which this corpus does not pin"
    say "$dir: extracting $file from $url"
    pdftotext -layout -enc UTF-8 "$src" "$out/$file" || die "$dir: pdftotext failed on $url"
  done <<< "$pins"
}

# Writes the PROVENANCE.md of one corpus.
pinned_provenance() {
  local dir="$1" title="$2" about="$3" pins="$4" digest="$5" ua="$6" read_by="$7"
  local dest="docs/specs/$dir" cache="$pinned_cache_root/$dir"
  local mode file version url sha licence note heading
  local n_commit=0 n_cache=0 n_manual=0 n_text=0 fetched files tree body="" tool

  while IFS=$'\t' read -r mode file version url sha licence note; do
    [ -n "$mode" ] || continue
    case "$mode" in
      commit)
        n_commit=$((n_commit + 1))
        heading="committed"
        ;;
      cache)
        n_cache=$((n_cache + 1))
        heading="cache only, not redistributed"
        ;;
      pdftext)
        n_text=$((n_text + 1))
        heading="text extracted from \`$url\`"
        ;;
      *)
        n_manual=$((n_manual + 1))
        heading="needs manual retrieval"
        ;;
    esac
    if [ "$mode" != "pdftext" ]; then
      body="$body

### \`$file\` ($heading)

- Source: <$url>
- Version: $(pinned_md "$version")"
    fi
    if [ "$mode" = "pdftext" ]; then
      tool="$(pdftotext -v 2>&1 | head -n1)"
      body="$body

### \`$file\` ($heading)

- Source: \`$url\` of this corpus, extracted with \`pdftotext -layout -enc UTF-8\`
  ($tool), kept beside its PDF and with its mode, so that code and
  documentation can cite a line; the PDF is the authority
- Version: $(pinned_md "$version")
- Licence: $(pinned_md "$licence")"
      continue
    elif [ "$mode" = "manual" ]; then
      body="$body
- sha256: none, nothing is fetched"
    else
      body="$body
- sha256: \`$sha\`"
    fi
    body="$body
- Licence: $(pinned_md "$licence")"
    case "$mode" in
      cache)
        body="$body
- Not redistributed: the script fetches it into \`$cache/\`, which git
  ignores; this repository carries none of its content."
        ;;
      manual)
        body="$body
- Needs manual retrieval: the source answers an automated client with a
  login or a bot challenge, so the script fetches nothing and this
  repository carries none of its content."
        ;;
      *) ;;
    esac
    if [ "$note" != "-" ]; then
      body="$body
- Note: $(pinned_md "$note")"
    fi
  done <<< "$pins"

  fetched="$(corpus_fetched)"
  files="$(corpus_file_count "$dest")"
  tree="$(corpus_tree_digest "$dest")"

  cat > "$dest/PROVENANCE.md" << PROV
<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: $title

Vendored by \`scripts/vendor/$corpus_script.sh\`, each artefact pinned by its
URL and the sha256 of its bytes. Never edit a file here: change the pins in
the script and the pin-set digest in docs/VERSIONS.md, and re-run the script.

- Pin-set digest (sha256 over the sorted \`mode  file  url  sha256\` lines of
  the pins): \`$digest\`
- Fetched: $fetched, with the User-Agent \`$ua\`
- Artefacts: $n_commit committed, $n_cache cache only, $n_manual needing
  manual retrieval$( [ "$n_text" -eq 0 ] || printf ', %s extracted text' "$n_text")
- Files in this directory: $files besides this one, each verbatim as the
  publisher serves it$( [ "$n_text" -eq 0 ] || printf ' or the text extracted from such a file')
- Tree digest (sha256 over the sorted per-file \`sha256  path\` listing,
  \`PROVENANCE.md\` excluded): \`$tree\`
- Read by: $read_by

$about

## Artefacts$body
PROV

  say "$dir: $n_commit committed, $n_cache cache only, $n_manual manual"
}
