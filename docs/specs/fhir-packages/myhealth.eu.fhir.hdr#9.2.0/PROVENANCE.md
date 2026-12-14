<!-- This file describes third-party material fetched at build time; the bytes
     it describes keep their upstream terms and are never committed. -->

# Provenance: myhealth.eu.fhir.hdr 9.2.0

Fetched verbatim at build time by `scripts/vendor/profile-packages.sh` into
`package/` beside this file, which `.gitignore` refuses, as a run-time input
of the R4 profile validator (.claude/rules/vendored-inputs.md). Never commit a
file from there and never edit one: change the pin in docs/VERSIONS.md, run the
script with `--stamp`, and record the count and digest it prints.

- Package: myhealth.eu.fhir.hdr
- Version: 9.2.0
- Source: the guide's canonical site, http://fhir.ehdsi.eu/hdr
- Tarball: https://build-fhir.ehdsi.eu/hdr/package.tgz
- SHA-1 (tarball): a5ccbd23f71ea9e7ba816627cbcb1ab8225a3e5b
- SHA-256 (tarball): 3e1c7802d2a390ee2fe8d164221f7913a0faea0aac6550749a7082ab1b4049df
- Mirror: https://github.com/FerroHEALTH/FerroBRIDGE/releases/download/vendor-mirror-3e1c7802d2a390ee2fe8d164221f7913a0faea0aac6550749a7082ab1b4049df/myhealth.eu.fhir.hdr-9.2.0.tgz, the
  same bytes, read when the tarball URL serves others; CC0-1.0 allows the copy
- Upstream license: CC0-1.0 (the `license` field of `package/package.json`)
- Author: MyHealth@EU (the `author` field of `package/package.json`)
- Layout: the tarball's `package/` directory, extracted unchanged
- Files: 82
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `909bdd7c2bdef923024bf611a6779295e2250bf7464e92c929174135ca141699`
- Built: 20261210110147 (the `date` field of `package/package.json`), a CI build
- Declared dependencies (`package/package.json`): `hl7.fhir.r4.core` 4.0.1, `hl7.terminology.r4` 7.5.0, `hl7.fhir.uv.extensions.r4` 5.4.1, `hl7.fhir.uv.ips` 2.0.1, `hl7.fhir.uv.xver-r5.r4` 0.1.0, `hl7.fhir.eu.laboratory` 2.1.0, `myhealth.eu.fhir.laboratory` 9.2.0, `hl7.fhir.eu.hdr` 1.0.0, `hl7.fhir.eu.base` 2.0.1, `hl7.fhir.eu.extensions.r4` 1.3.1, `ihe.pharm.mpd.r4` 1.0.0-comment-2, `myhealth.eu.fhir.mvc-package` 9.1.0, `myhealth.eu.fhir.core` 1.0.1, `xtehr.eu.ehds.models` 1.0.0
- FHIR versions (`fhirVersions` of `package/package.json`): 4.0.1
- Stamped: 2026-12-14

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

The FHIR package registry lists no 9.2.0 of myhealth.eu.fhir.hdr: the version is a
continuous-integration build of the guide, served at an unversioned URL its
publisher overwrites with every build. The pin is the sha256 in
docs/VERSIONS.md, so a moved build is refused here and reported by
`scripts/checks/pin-freshness.sh`, and a re-pin records the new build.

## The rebuild of 2026-12-03

The publisher rebuilt 9.2.0 in place on 2026-12-03, so the build of
2026-12-02 (67 files, tree digest
`953f9be2764d5c1b40be933b690b907a18366e12c7fd3607fc5bc314cf88566d`) no
longer answers at the URL. Compared file by file with that build:

- Added: 2 files, the profile `medicationStatement-hdr-myhealtheu` and its
  Schematron.
- Changed in their constraints: 5 profiles. `composition-hdr-myhealtheu`
  slices `Composition.attester` (8 differential elements added).
  `observation-imgFinding-hdr-myhealtheu` changes its `baseDefinition` and
  drops 6 differential elements. `MyHealthEuHdrEncounter` drops
  `basedOn[x]`, and `bundle-hdr-myhealtheu` and `encounter-hdr-myhealtheu`
  change element types.
- Changed in text only: 12 profiles, whose definition, short or comment text
  moved; `medicationDispense-hdr-myhealtheu` among them drops `identifier`
  from its differential with its snapshot constraints unchanged. The other 7
  profiles change only their publisher and contact metadata.
- The package index, the guide resource, the validation reports and
  `package.json` (the `author` field and the titles) follow those changes.
  The declared dependencies are unchanged.

## The rebuild of 2026-12-04

The publisher rebuilt 9.2.0 in place again on 2026-12-04, so the build of
2026-12-03 (69 files, tree digest
`86de9cc20270a582422ae4e5465aa465f173c4cc3c92f8fe8d016cb7bf20c096`) no
longer answers at the URL. Compared file by file with that build, the same
69 paths are present, and 29 files differ in their build stamps alone:

- The guide resource, the 26 profiles and `package.json` differ only in
  their `date` field. `package.json` also differs in the build time its
  `description` names. No differential or snapshot element, binding,
  constraint or dependency changed.
- `other/spec.internals` differs only in its build date and time, and
  `other/validation-oo.json` only in its timestamp.

No resource changed in content, so the validator corpus and the
MyHealth@EU HDR results read the same profiles as before.
