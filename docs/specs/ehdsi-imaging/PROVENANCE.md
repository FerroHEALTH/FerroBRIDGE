<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the MyHealth@EU Imaging FHIR IG myhealth.eu.fhir.imaging

Vendored by `scripts/vendor/eehrxf.sh`, each artefact pinned by its
URL and the sha256 of its bytes. Never edit a file here: change the pins in
the script and the pin-set digest in docs/VERSIONS.md, and re-run the script.

- Pin-set digest (sha256 over the sorted `mode  file  url  sha256` lines of
  the pins): `eafdaede60c6796d664c23fc2b462ec262123099b102cf06d50691a31674e2bf`
- Fetched: 2026-12-05, with the User-Agent `ferrobridge-vendor (scripts/vendor)`
- Artefacts: 1 committed, 0 cache only, 0 needing
  manual retrieval
- Files in this directory: 1 besides this one, each verbatim as the
  publisher serves it
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `e4509ec1c23245550edf16879e0bd734233c8a2e0aa6535c9a467d2b3e7e1f74`
- Read by: #2403 (the MyHealth@EU binding test,
  crates/eehrxf/tests/it/terminology/myhealth_bindings.rs)

The MyHealth@EU imaging report and study on FHIR in its 9.1.1 CI build,
canonical `http://fhir.ehdsi.eu/imaging`, committed under CC0-1.0, whose
required bindings the translation binding sets are held to.

## Artefacts

### `myhealth.eu.fhir.imaging-9.1.1.tgz` (committed)

- Source: <https://build-fhir.ehdsi.eu/imaging/package.tgz>
- Version: 9.1.1, a CI build (FHIR 4.0.1, built 2026-12-04)
- sha256: `8cdb0ead6f4f5f96afabc500f2f8cafd80dec93aab4bca736e0a30e85913b118`
- Licence: CC0-1.0: the license of the package manifest and of the ImplementationGuide resource
- Note: The registry tarball as served, package manifest included; the archive is committed whole so its sha256 stays the pin. A CI build that build-fhir.ehdsi.eu overwrites in place, so the sha256 is the pin. The build of 2026-12-04 depends on hl7.fhir.eu.imaging 1.0.0-ballot, which the package registries list, where the build of 2026-05-05 depended on the 1.0.0-alpha preview no registry listed (#2371).
