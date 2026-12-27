#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# A shipped template never changes under an id it was released with (#3198).
#
# A CDR keeps a template for good once a record names it, and the server holds
# back what maps over a template whose content differs from its own copy. So a
# template with another text gets another version (openEHR AM Identification
# §4.4, the versions of an artefact).
#
# published-templates.sha256 beside this guard holds one line per released
# template, `<sha256>  <template id>`, the form of FerroEHR's
# published.sha256, below the release it was last recorded for. The digest is
# over the template's text and, for an ADL 2 template, the text of every
# archetype it is built on, since its operational template holds their nodes
# too. A line that holds a comment alone does not count.
#
# A listed template is never edited or taken off the list. The text that was
# released stands at the release's tag; the tree need not keep it, since a
# mapping reads the records of every version of its template with the same
# major version. A template that is
# not listed is in no release yet and may still change. The change that cuts a
# release records them, and the guard is red until it has. No specification
# governs the guard: our own design.
#
# The list begins with v0.0.44, the first release that stores its templates in
# the CDR, and holds the ids only v0.0.43 had beside it.
#
#   scripts/checks/published-templates.sh                     check the tree
#   scripts/checks/published-templates.sh --digests [ROOT]    print each digest
#   scripts/checks/published-templates.sh --record            record the version
#                                                             of the root Cargo.toml
#   scripts/checks/published-templates.sh --self-test
set -euo pipefail

readonly LIST=scripts/checks/published-templates.sha256
readonly CRATE=crates/eehrxf

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum; else shasum -a 256; fi | cut -d' ' -f1
}

# text FILE: the file without the lines that hold an ADL comment alone.
text() { sed '/^[[:space:]]*--/d' "$1"; }

# template_id FILE: the id the file declares.
template_id() {
  case "$1" in
    *.opt) tr '\n' ' ' <"$1" | sed -n 's/.*<template_id>[[:space:]]*<value>\([^<]*\)<.*/\1/p' ;;
    *) grep -m1 -oE '^[[:space:]]*openEHR-[A-Za-z_]+-[A-Z_]+\.[A-Za-z0-9_-]+\.v[0-9.]+' "$1" | tr -d '[:space:]' ;;
  esac
}

# archetypes ROOT FILE: every archetype file the artefact is built on. A
# template names each it uses; an archetype names the one it specialises.
archetypes() {
  local root="$1" todo="$2" seen="" file id found names
  while [[ -n "$todo" ]]; do
    file="${todo%%$'\n'*}"
    if [[ "$todo" == *$'\n'* ]]; then todo="${todo#*$'\n'}"; else todo=""; fi
    case "$file" in
      *.adl) names="$(text "$file" | grep -iA1 '^[[:space:]]*speciali[sz]e' || true)" ;;
      *) names="$(text "$file")" ;;
    esac
    while IFS= read -r id; do
      [[ -n "$id" ]] || continue
      found="$(find "$root/$CRATE/templates" -name "$id.adl" | sort | head -1)"
      [[ -n "$found" && $'\n'"$seen"$'\n' != *$'\n'"$found"$'\n'* ]] || continue
      seen="${seen:+$seen$'\n'}$found"
      todo="${todo:+$todo$'\n'}$found"
    done < <(grep -oE 'openEHR-[A-Za-z_]+-[A-Z_]+\.[A-Za-z0-9_-]+\.v[0-9]+' <<<"$names" | sort -u)
  done
  [[ -z "$seen" ]] || sort <<<"$seen"
}

# digests ROOT: `<sha256>  <template id>` of every template the crate ships.
digests() {
  local root="$1" file id built
  while IFS= read -r file; do
    id="$(template_id "$file")"
    if [[ -z "$id" ]]; then
      echo "published-templates: $file declares no template id" >&2
      return 1
    fi
    built="$({
      text "$file"
      [[ "$file" == *.opt ]] || archetypes "$root" "$file" | while IFS= read -r archetype; do
        echo "== ${archetype##*/}"
        text "$archetype"
      done
    } | sha256)"
    echo "$built  $id"
  done < <(find "$root/$CRATE/templates" "$root/$CRATE/mappings" \
    -name '*.opt' -o -name '*.adlt' -o -name '*.adls' 2>/dev/null | sort)
}

# version ROOT: the version of the root Cargo.toml.
version() { sed -n 's/^version = "\([^"]*\)"$/\1/p' "$1/Cargo.toml" | head -1; }

# recorded ROOT: the release the list was last recorded for.
recorded() { sed -n 's/^# released: v\(.*\)$/\1/p' "$1/$LIST"; }

# listed ROOT ID: the digest the list has for the template ID.
listed() { awk -v id="$2" '$1 != "#" && $2 == id { print $1 }' "$1/$LIST"; }

# compare ROOT: every listed template the tree ships has its listed digest.
compare() {
  local root="$1" now digest id released failed=0
  now="$(digests "$root")" || return 1
  while read -r digest id; do
    released="$(listed "$root" "$id")"
    [[ -z "$released" || "$released" == "$digest" ]] && continue
    cat >&2 <<MESSAGE
published-templates: $id was released with another text.
  A CDR that has it keeps the released one, so this change needs a new version:
  a minor one when every record under $id stays valid, a major one otherwise.
  Either the template changed or an archetype it is built on.
MESSAGE
    failed=1
  done <<<"$now"
  return "$failed"
}

check() {
  local root="$1"
  compare "$root" || return 1
  if [[ "$(version "$root")" != "$(recorded "$root")" ]]; then
    echo "published-templates: the version is $(version "$root") and the list is recorded for $(recorded "$root"); run scripts/checks/published-templates.sh --record" >&2
    return 1
  fi
}

# record ROOT: adds each template that is in no release yet.
record() {
  local root="$1" digest id added
  compare "$root" || return 1
  added="$(mktemp)"
  while read -r digest id; do
    [[ -n "$(listed "$root" "$id")" ]] || echo "$digest  $id"
  done < <(digests "$root") >"$added"
  {
    sed "s/^# released: v.*/# released: v$(version "$root")/" "$root/$LIST"
    cat "$added"
  } >"$added.list"
  cat "$added.list" >"$root/$LIST"
  rm -f "$added" "$added.list"
}

self_test() {
  local root failed=0
  root="$(mktemp -d)"
  # shellcheck disable=SC2064  # the path is this call's own
  trap "rm -rf '$root'" EXIT
  expect() {
    local want="$1" what="$2" got=0
    shift 2
    "$@" >/dev/null 2>&1 || got=1
    if [[ "$got" != "$want" ]]; then
      echo "self-test: $what: expected $want, got $got" >&2
      failed=1
    fi
  }
  mkdir -p "$root/$CRATE/templates/ckm" "$root/$CRATE/mappings" "$root/scripts/checks"
  printf 'version = "1.0.0"\n' >"$root/Cargo.toml"
  printf '# released: v0.9.0\n' >"$root/$LIST"
  local base="$root/$CRATE/templates/ckm/openEHR-EHR-CLUSTER.base.v1.adl"
  local child="$root/$CRATE/templates/ckm/openEHR-EHR-CLUSTER.child.v1.adl"
  local other="$root/$CRATE/templates/ckm/openEHR-EHR-CLUSTER.other.v1.adl"
  local template="$root/$CRATE/templates/a.adlt" opt="$root/$CRATE/mappings/b.opt"
  printf 'archetype\n\topenEHR-EHR-CLUSTER.base.v1\nbase\n' >"$base"
  printf 'archetype\n\topenEHR-EHR-CLUSTER.child.v1\nspecialize\n\topenEHR-EHR-CLUSTER.base.v1\n' >"$child"
  printf 'archetype\n\topenEHR-EHR-CLUSTER.other.v1\nother\n' >"$other"
  printf -- '-- a comment\ntemplate\n    openEHR-EHR-COMPOSITION.a.v1.0.0\nuse_archetype CLUSTER[at1, openEHR-EHR-CLUSTER.child.v1]\n' >"$template"
  printf '<template>\n <template_id>\n  <value>B.v1</value>\n </template_id>\n x\n</template>\n' >"$opt"

  expect 1 "a version that is not recorded is refused" check "$root"
  expect 0 "a release is recorded" record "$root"
  expect 0 "a recorded tree passes" check "$root"
  if [[ "$(grep -c '^[0-9a-f]\{64\}  ' "$root/$LIST")" != 2 ]] ||
    ! grep -q '  openEHR-EHR-COMPOSITION.a.v1.0.0$' "$root/$LIST" || ! grep -q '  B.v1$' "$root/$LIST"; then
    echo "self-test: the list does not hold both templates by their ids" >&2
    failed=1
  fi
  sed -i.kept 's/a comment/another comment/' "$template"
  expect 0 "a comment is no change" check "$root"
  sed -i.kept 's/^other$/changed/' "$other"
  expect 0 "an archetype no released template uses may change" check "$root"
  sed -i.kept 's/^base$/changed/' "$base"
  expect 1 "a changed archetype under a template that is built on it is refused" check "$root"
  expect 1 "a changed template is not recorded over the released one" record "$root"
  sed -i.kept 's/^changed$/base/' "$base"
  sed -i.kept 's/ x$/ y/' "$opt"
  expect 1 "a changed operational template under a released id is refused" check "$root"
  sed -i.kept 's/B.v1/B.v2/' "$opt"
  expect 0 "the same change under a new version passes" check "$root"
  sed -i.kept 's/ y$/ z/' "$opt"
  expect 0 "a template in no release may still change" check "$root"
  printf 'version = "1.1.0"\n' >"$root/Cargo.toml"
  expect 0 "the next release records it" record "$root"
  expect 0 "and passes" check "$root"
  rm "$template"
  expect 0 "a released template that is no longer shipped stays on the list" check "$root"
  ((failed == 0)) || return 1
  echo "published-templates: self-test OK"
}

case "${1:-}" in
  "") check . && echo "published-templates: OK" ;;
  --digests) digests "${2:-.}" ;;
  --record) record . ;;
  --self-test) self_test ;;
  *)
    sed -n '/^#   scripts/p' "$0" >&2
    exit 2
    ;;
esac
