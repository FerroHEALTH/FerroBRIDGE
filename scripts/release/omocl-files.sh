#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
#
# omocl-files.sh DIR: puts the OMOCL files a release carries into DIR.
#
# DIR/library is the published library, unchanged, with its licence and where
# it comes from. DIR/kds-person is FerroBRIDGE's own set. The binary holds the
# same files; these are the copies a person reads or changes. No specification
# governs what a release carries: our own design.
set -euo pipefail

target="${1:?name the directory to write}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"

mkdir -p "$target/library"
for part in LICENSE PROVENANCE.md README.md medical_data person_data; do
  cp -R "$root/docs/specs/omocl/$part" "$target/library/"
done
cp -R "$root/crates/omocl/mappings/kds-person" "$target/"
