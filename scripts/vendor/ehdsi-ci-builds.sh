#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/vendor/ehdsi-ci-builds.sh
#
# Vendors the MyHealth@EU CI builds the profile validator reads: the five
# guides of the profile package set that no package registry lists at the
# version the validator tracks, each a continuous-integration build that
# build-fhir.ehdsi.eu serves at an unversioned URL and overwrites in place
# with every build of the same version. Once overwritten, a build's bytes are
# gone, so each tarball is committed whole under docs/specs/ehdsi-ci-builds/
# and scripts/vendor/profile-packages.sh reads the committed copy, never the
# live URL (#2931). The fetch date in PROVENANCE.md, with the sha256, names
# the build: the version alone does not.
#
# Each tarball is pinned by URL and sha256 (scripts/vendor/lib/pinned.sh),
# and the corpus row of docs/VERSIONS.md carries the pin-set digest. Every
# package declares CC0-1.0 in its manifest.
#
# Refresh: when build-fhir.ehdsi.eu serves a new build, this script refuses
# it and names both sha256 values. Set the new sha256 and build date below,
# run `PINNED_DIGESTS_ONLY=1 scripts/vendor/ehdsi-ci-builds.sh` for the new
# pin-set digest, record it and each tarball's sha256 in docs/VERSIONS.md
# (the corpus row and the package's Profile packages row), run this script,
# then `scripts/vendor/profile-packages.sh --stamp` for the tree's count and
# digest.
#
# Usage:
#   scripts/vendor/ehdsi-ci-builds.sh
#   PINNED_DIGESTS_ONLY=1 scripts/vendor/ehdsi-ci-builds.sh   # print the pin-set digest
#
# Requires: curl, shasum, awk.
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

corpus_require curl shasum awk
pinned_begin

site=https://build-fhir.ehdsi.eu
cc0='CC0-1.0: the license of the package manifest'
ci='A CI build that build-fhir.ehdsi.eu overwrites in place under the same version, committed whole so its sha256 stays the pin.'

pin commit myhealth.eu.fhir.core-1.0.1.tgz "1.0.1, a CI build (FHIR 4.0.1, built 2026-12-21, fetched 2026-12-21)" \
  "$site/core/package.tgz" \
  00c0386933fdca788767b16c80bbe108410e1b53cd97d278645d4977151488bb "$cc0" "$ci"
pin commit myhealth.eu.fhir.laboratory-9.2.0.tgz "9.2.0, a CI build (FHIR 4.0.1, built 2026-12-21, fetched 2026-12-21)" \
  "$site/laboratory/package.tgz" \
  72e036373d88cd884a89bdd7cb9d8edba112b1f8cab6f5ae82a9f344f017a252 "$cc0" "$ci"
pin commit myhealth.eu.fhir.hdr-9.2.0.tgz "9.2.0, a CI build (FHIR 4.0.1, built 2026-12-17, fetched 2026-12-21)" \
  "$site/hdr/package.tgz" \
  6415152de35f682044a9927a63aecf6d42ff3318f493f119bee232c80aa1ab64 "$cc0" "$ci"
pin commit myhealth.eu.fhir.mvc-package-10.1.0.tgz "10.1.0, a CI build (FHIR 4.0.1, built 2026-12-18, fetched 2026-12-21)" \
  "$site/mvc-package/package.tgz" \
  cc0e0dd5a02e83b645efc80b86e540e2d6cc69393a8a11e4a7d671efb83955d3 "$cc0" "$ci"
pin commit myhealth.eu.fhir.imaging-9.1.1.tgz "9.1.1, a CI build (FHIR 4.0.1, built 2026-12-16, fetched 2026-12-21)" \
  "$site/imaging/package.tgz" \
  359d43ef1d85ce71eebaef388cb1b4704bf18b6f4f439faf044c00d55b81c353 "$cc0" "$ci"
pinned_corpus ehdsi-ci-builds "MyHealth@EU CI builds" \
  "the MyHealth@EU CI builds of the profile package set" \
  "The MyHealth@EU Core, Laboratory, Hospital Discharge Report, Master Value
Sets Catalogue and Imaging guides as build-fhir.ehdsi.eu served them on the
fetch date, each a CI build and not a release, committed under CC0-1.0. The
publisher rebuilds a version in place, so these copies are the only lasting
source of the bytes the profile validator is pinned to." "" \
  $'#2931 (scripts/vendor/profile-packages.sh, which unpacks these\n  tarballs for the R4 profile validator)'
