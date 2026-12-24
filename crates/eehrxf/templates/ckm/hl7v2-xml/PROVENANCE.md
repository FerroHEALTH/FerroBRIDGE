<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the CKM archetypes of the HL7 v2 templates in XML

7 published archetypes of the international openEHR Clinical Knowledge
Manager, each in the CKM's own XML form, vendored verbatim by
`scripts/vendor/ckm-hl7v2-xml.sh` (.claude/rules/vendored-inputs.md).
Never edit a file here: change the revisions in the script and the pin in
docs/VERSIONS.md, and re-run the script.

- Source: <https://ckm.openehr.org/ckm/rest/v1/archetypes>, the CKM's REST interface
- Pin: the revision of each archetype below; the CKM serves only the current one
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `b3483705d71ed012fa0a481fb0e800a4727cf7baa5bf64938a945ca45947a976`
- Fetched: 2026-12-24
- Upstream licence: Creative Commons Attribution-ShareAlike 4.0 International,
  which each archetype states in its own description; its text is
  `LICENSE` beside this file, from <https://creativecommons.org/licenses/by-sa/4.0/legalcode.txt>
- Copyright: openEHR Foundation, as each archetype states
- Use: `tools/hl7v2-templates` writes the operational templates
  `ferrobridge_laboratory_report` (#3079) and `ferrobridge_document` (#3087)
  from them. Both are adapted from them, so they carry the same licence

Files:

- `openEHR-EHR-COMPOSITION.report-result.v1.xml` revision 1.1.0 from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.1324/xml>, sha256 `6ffdcca3f8f70d3322629e680553488aca860c55bc050b082a4e223ac3f86018`
- `openEHR-EHR-OBSERVATION.laboratory_test_result.v1.xml` revision 1.2.8 from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.2191/xml>, sha256 `ebe7b1ec11f3deadf0208ba0e2cba52ca0917b53c8f24cb9cbdd065018d03658`
- `openEHR-EHR-CLUSTER.laboratory_test_analyte.v1.xml` revision 1.2.3 from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.2881/xml>, sha256 `1e576903a67d52e24ee3748cbfdf6c2d6cc6d33fe83d1956cedd15c818052b0f`
- `openEHR-EHR-CLUSTER.specimen.v1.xml` revision 1.1.3 from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.331/xml>, sha256 `ab010cc21b439708805fe68507e0e48e025f9990cfe85c24668c460e67485bd0`
- `openEHR-EHR-CLUSTER.device.v1.xml` revision 1.1.6 from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.17/xml>, sha256 `62cac32a32eafe6508065315229130856608de572641c71bf0c6dc5584171670`
- `openEHR-EHR-CLUSTER.media_file.v1.xml` revision 1.0.6 from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.1800/xml>, sha256 `129e6e06e1216df6b2c26cbe75f4fd48015dba143509329faedd224913920e30`
- `openEHR-EHR-COMPOSITION.report.v1.xml` revision 1.3.1 from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.677/xml>, sha256 `0ffd9ea44410502e97209ca617df360cd7a860236655f3b37d2cabe8c50faa4c`
