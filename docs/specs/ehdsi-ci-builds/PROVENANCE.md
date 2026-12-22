<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the MyHealth@EU CI builds of the profile package set

Vendored by `scripts/vendor/ehdsi-ci-builds.sh`, each artefact pinned by its
URL and the sha256 of its bytes. Never edit a file here: change the pins in
the script and the pin-set digest in docs/VERSIONS.md, and re-run the script.

- Pin-set digest (sha256 over the sorted `mode  file  url  sha256` lines of
  the pins): `582c0c8f390bd7c5bfee3b74c811e19f67db75649b9c3530092fb328b93c5acd`
- Fetched: 2026-12-21, with the User-Agent `ferrobridge-vendor (scripts/vendor)`
- Artefacts: 5 committed, 0 cache only, 0 needing
  manual retrieval
- Files in this directory: 5 besides this one, each verbatim as the
  publisher serves it
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `2aaa35a36edef875c3bab0293cd944af5fd5c150ce1497accf92505fa05fad08`
- Read by: #2931 (scripts/vendor/profile-packages.sh, which unpacks these
  tarballs for the R4 profile validator)

The MyHealth@EU Core, Laboratory, Hospital Discharge Report, Master Value
Sets Catalogue and Imaging guides as build-fhir.ehdsi.eu served them on the
fetch date, each a CI build and not a release, committed under CC0-1.0. The
publisher rebuilds a version in place, so these copies are the only lasting
source of the bytes the profile validator is pinned to.

## Artefacts

### `myhealth.eu.fhir.core-1.0.1.tgz` (committed)

- Source: <https://build-fhir.ehdsi.eu/core/package.tgz>
- Version: 1.0.1, a CI build (FHIR 4.0.1, built 2026-12-21, fetched 2026-12-21)
- sha256: `00c0386933fdca788767b16c80bbe108410e1b53cd97d278645d4977151488bb`
- Licence: CC0-1.0: the license of the package manifest
- Note: A CI build that build-fhir.ehdsi.eu overwrites in place under the same version, committed whole so its sha256 stays the pin.

### `myhealth.eu.fhir.laboratory-9.2.0.tgz` (committed)

- Source: <https://build-fhir.ehdsi.eu/laboratory/package.tgz>
- Version: 9.2.0, a CI build (FHIR 4.0.1, built 2026-12-21, fetched 2026-12-21)
- sha256: `72e036373d88cd884a89bdd7cb9d8edba112b1f8cab6f5ae82a9f344f017a252`
- Licence: CC0-1.0: the license of the package manifest
- Note: A CI build that build-fhir.ehdsi.eu overwrites in place under the same version, committed whole so its sha256 stays the pin.

### `myhealth.eu.fhir.hdr-9.2.0.tgz` (committed)

- Source: <https://build-fhir.ehdsi.eu/hdr/package.tgz>
- Version: 9.2.0, a CI build (FHIR 4.0.1, built 2026-12-17, fetched 2026-12-21)
- sha256: `6415152de35f682044a9927a63aecf6d42ff3318f493f119bee232c80aa1ab64`
- Licence: CC0-1.0: the license of the package manifest
- Note: A CI build that build-fhir.ehdsi.eu overwrites in place under the same version, committed whole so its sha256 stays the pin.

### `myhealth.eu.fhir.mvc-package-10.1.0.tgz` (committed)

- Source: <https://build-fhir.ehdsi.eu/mvc-package/package.tgz>
- Version: 10.1.0, a CI build (FHIR 4.0.1, built 2026-12-18, fetched 2026-12-21)
- sha256: `cc0e0dd5a02e83b645efc80b86e540e2d6cc69393a8a11e4a7d671efb83955d3`
- Licence: CC0-1.0: the license of the package manifest
- Note: A CI build that build-fhir.ehdsi.eu overwrites in place under the same version, committed whole so its sha256 stays the pin.

### `myhealth.eu.fhir.imaging-9.1.1.tgz` (committed)

- Source: <https://build-fhir.ehdsi.eu/imaging/package.tgz>
- Version: 9.1.1, a CI build (FHIR 4.0.1, built 2026-12-16, fetched 2026-12-21)
- sha256: `359d43ef1d85ce71eebaef388cb1b4704bf18b6f4f439faf044c00d55b81c353`
- Licence: CC0-1.0: the license of the package manifest
- Note: A CI build that build-fhir.ehdsi.eu overwrites in place under the same version, committed whole so its sha256 stays the pin.
