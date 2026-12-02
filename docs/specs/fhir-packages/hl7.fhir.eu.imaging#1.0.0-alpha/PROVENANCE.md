<!-- This file describes third-party material fetched at build time; the bytes
     it describes keep their upstream terms and are never committed. -->

# Provenance: hl7.fhir.eu.imaging 1.0.0-alpha

Fetched verbatim at build time by `scripts/vendor/profile-packages.sh` into
`package/` beside this file, which `.gitignore` refuses, as a run-time input
of the R4 profile validator (.claude/rules/vendored-inputs.md). Never commit a
file from there and never edit one: change the pin in docs/VERSIONS.md, run the
script with `--stamp`, and record the count and digest it prints.

- Package: hl7.fhir.eu.imaging
- Version: 1.0.0-alpha
- Source: the guide's canonical site, http://hl7.eu/fhir/imaging
- Tarball: https://hl7.eu/fhir/imaging/xtehr/package.tgz
- SHA-1 (tarball): 8d57716e06b4e7cb64764574ef2f1bcec97876ce
- SHA-256 (tarball): bbc369b9aadabd96b223f4944643a9adff0c40479c61970153661a50bba73e89
- Upstream license: CC0-1.0 (the `license` field of `package/package.json`)
- Author: HL7 Europe (the `author` field of `package/package.json`)
- Layout: the tarball's `package/` directory, extracted unchanged
- Files: 169
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `bb704e490aacc495dcdf6acd22b389430dd9b23fdc08770eb73ec84033861f07`
- Built: 20260227074026 (the `date` field of `package/package.json`), a CI build
- Declared dependencies (`package/package.json`): `hl7.fhir.r4.core` 4.0.1, `hl7.terminology.r4` 7.0.1, `hl7.fhir.uv.ips` 2.0.0, `hl7.fhir.eu.base` 2.0.0-gamma, `hl7.fhir.uv.extensions.r4` 5.2.0, `hl7.fhir.eu.extensions.r4` 1.2.0, `hl7.fhir.uv.xver-r5.r4` 0.0.1-snapshot-2, `ihe.iti.mhd` 4.2.3, `fhir.dicom` 2025.3.20250714
- FHIR versions (`fhirVersions` of `package/package.json`): 4.0.1
- Stamped: 2026-12-01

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

The FHIR package registry lists no 1.0.0-alpha of hl7.fhir.eu.imaging: the version is a
continuous-integration build of the guide, served at an unversioned URL its
publisher overwrites with every build. The pin is the sha256 in
docs/VERSIONS.md, so a moved build is refused here and reported by
`scripts/checks/pin-freshness.sh`, and a re-pin records the new build.
