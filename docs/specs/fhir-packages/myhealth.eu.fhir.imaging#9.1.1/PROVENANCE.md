<!-- This file describes third-party material fetched at build time; the bytes
     it describes keep their upstream terms and are never committed. -->

# Provenance: myhealth.eu.fhir.imaging 9.1.1

Fetched verbatim at build time by `scripts/vendor/profile-packages.sh` into
`package/` beside this file, which `.gitignore` refuses, as a run-time input
of the R4 profile validator (.claude/rules/vendored-inputs.md). Never commit a
file from there and never edit one: change the pin in docs/VERSIONS.md, run the
script with `--stamp`, and record the count and digest it prints.

- Package: myhealth.eu.fhir.imaging
- Version: 9.1.1
- Source: the guide's canonical site, http://fhir.ehdsi.eu/imaging
- Tarball: https://build-fhir.ehdsi.eu/imaging/package.tgz
- SHA-1 (tarball): ff571ba7b2eae48277f968d0152b1d7a65c073c5
- SHA-256 (tarball): 8cdb0ead6f4f5f96afabc500f2f8cafd80dec93aab4bca736e0a30e85913b118
- Mirror: https://github.com/FerroHEALTH/FerroBRIDGE/releases/download/vendor-mirror/8cdb0ead6f4f5f96afabc500f2f8cafd80dec93aab4bca736e0a30e85913b118-myhealth.eu.fhir.imaging-9.1.1.tgz, the
  same bytes, read when the tarball URL serves others; CC0-1.0 allows the copy
- Upstream license: CC0-1.0 (the `license` field of `package/package.json`)
- Author: MyHealth@Eu (the `author` field of `package/package.json`)
- Layout: the tarball's `package/` directory, extracted unchanged
- Files: 86
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `c446bed70c6ecd4d3b59a70b0debcfc9214ffd73f5ba4184c6d6cf2c53d2196c`
- Built: 20261204140558 (the `date` field of `package/package.json`), a CI build
- Declared dependencies (`package/package.json`): `hl7.fhir.r4.core` 4.0.1, `hl7.terminology.r4` 7.5.0, `hl7.fhir.uv.extensions.r4` 5.4.1, `hl7.fhir.uv.ips` 2.0.1, `hl7.fhir.uv.xver-r5.r4` 0.1.0, `hl7.fhir.eu.imaging` 1.0.0-ballot, `hl7.fhir.eu.base` 2.0.1, `hl7.fhir.eu.extensions.r4` 1.3.1, `myhealth.eu.fhir.mvc-package` 9.1.0, `xtehr.eu.ehds.models` 1.0.0, `myhealth.eu.fhir.core` 1.0.1
- FHIR versions (`fhirVersions` of `package/package.json`): 4.0.1
- Stamped: 2026-12-05

Each declared dependency is fetched beside this tree at the version named,
except `hl7.fhir.r4.core` 4.0.1, which is read from the committed
`tools/fhir-codegen/vendor/hl7.fhir.r4.core/`, and except the
dependencies of a package of another FHIR release, which the R4 set holds
and never reads. The two lines above let `--check` assert the closure from
the committed files alone.

## Why build time

The package set holds several versions of large packages,
`hl7.terminology.r4` and `hl7.fhir.uv.xver-r5.r4` among them, for input only
the validator and its tests read; docs/VERSIONS.md lists every pin. The
licences would permit vendoring; the size decides. CI restores the trees from
a cache keyed on `scripts/vendor/profile-packages.sh --cache-key`, and the
script verifies the count and digest of a restored tree as it does of a
download.

## Why a CI build

The FHIR package registry lists no 9.1.1 of myhealth.eu.fhir.imaging: the version is a
continuous-integration build of the guide, served at an unversioned URL its
publisher overwrites with every build. The pin is the sha256 in
docs/VERSIONS.md, so a moved build is refused here and reported by
`scripts/checks/pin-freshness.sh`, and a re-pin records the new build.

## The rebuild of 2026-12-04

The publisher rebuilt 9.1.1 in place on 2026-12-04, so the build of
2026-05-05 (86 files, tree digest
`779cc9cf30044af6f131e056c21d4fd045f223cdd718fe2a88410d2fcd34f71a`) no
longer answers at the URL. Compared file by file with that build:

- Dependencies: `hl7.fhir.eu.imaging` moves from 1.0.0-alpha to
  1.0.0-ballot, `hl7.fhir.eu.base` from 2.0.0 to 2.0.1,
  `hl7.fhir.eu.extensions.r4` from 1.3.0 to 1.3.1,
  `hl7.fhir.uv.extensions.r4` from 5.2.0 to 5.4.1, `hl7.fhir.uv.ips` from
  2.0.0 to 2.0.1, `hl7.fhir.uv.xver-r5.r4` from 0.0.1-snapshot-2 to 0.1.0,
  `hl7.terminology.r4` from 7.1.0 to 7.5.0, `myhealth.eu.fhir.core` from
  1.0.0 to 1.0.1 and `xtehr.eu.ehds.models` from 0.3.0 to 1.0.0. Every new
  version was already in the set, and the 1.0.0-alpha preview and the
  `hl7.fhir.eu.base` 2.0.0-gamma it depended on leave it.
- Changed in their constraints: 12 profiles, in bindings, conditions,
  slicing, types, cardinalities and invariants of their snapshots;
  `bundle-img-myhealtheu` gains 96 snapshot elements and
  `keyImageImagingSelection-img-myhealtheu` also changes its differential.
  `diagnosticreport-myhealtheu-img` still slices `DiagnosticReport.extension`
  twice on `extension-DiagnosticReport.composition` (#2566).
- The examples move from `package/example/` to `package/examples/`, with the
  same 26 files. The guide resource, `package.json`, the package index and
  three Schematron files follow those changes.
