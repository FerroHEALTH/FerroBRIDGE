<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the CKM archetypes of the HL7 v2 templates in XML

15 published archetypes of the international openEHR Clinical Knowledge
Manager, each in the CKM's own XML form, vendored verbatim by
`scripts/vendor/ckm-hl7v2-xml.sh` (.claude/rules/vendored-inputs.md).
Never edit a file here: change the revisions in the script and the pin in
docs/VERSIONS.md, and re-run the script.

- Source: <https://ckm.openehr.org/ckm/rest/v1/archetypes>, the CKM's REST interface
- Pin: the revision of each archetype below; the CKM serves only the current one
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `5c9ad681e6ddcab6c24a1bebddcf8cb789ce2834f969300746db69568601f572`
- Fetched: 2026-12-25
- Upstream licence: Creative Commons Attribution-ShareAlike, 4.0 International or
  3.0 as each archetype states in its own description and the list below repeats;
  the texts are `LICENSE` (4.0, from <https://creativecommons.org/licenses/by-sa/4.0/legalcode.txt>) and
  `LICENSE-CC-BY-SA-3.0` (from <https://creativecommons.org/licenses/by-sa/3.0/legalcode.txt>)
  beside this file
- Copyright: openEHR Foundation, as each archetype states
- Use: `tools/hl7v2-templates` writes the operational templates of
  laboratory reports (#3079), visits (#3086, #3138), documents (#3087) and vaccinations
  (#3088) from them. Each is adapted from them and is under the 4.0 licence,
  which section 4(b) of the 3.0 licence admits

Files:

- `openEHR-EHR-COMPOSITION.report-result.v1.xml` revision 1.1.0, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.1324/xml>, sha256 `6ffdcca3f8f70d3322629e680553488aca860c55bc050b082a4e223ac3f86018`
- `openEHR-EHR-OBSERVATION.laboratory_test_result.v1.xml` revision 1.2.8, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.2191/xml>, sha256 `ebe7b1ec11f3deadf0208ba0e2cba52ca0917b53c8f24cb9cbdd065018d03658`
- `openEHR-EHR-CLUSTER.laboratory_test_analyte.v1.xml` revision 1.2.3, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.2881/xml>, sha256 `1e576903a67d52e24ee3748cbfdf6c2d6cc6d33fe83d1956cedd15c818052b0f`
- `openEHR-EHR-CLUSTER.specimen.v1.xml` revision 1.1.3, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.331/xml>, sha256 `ab010cc21b439708805fe68507e0e48e025f9990cfe85c24668c460e67485bd0`
- `openEHR-EHR-CLUSTER.device.v1.xml` revision 1.1.6, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.17/xml>, sha256 `62cac32a32eafe6508065315229130856608de572641c71bf0c6dc5584171670`
- `openEHR-EHR-CLUSTER.media_file.v1.xml` revision 1.0.6, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.1800/xml>, sha256 `129e6e06e1216df6b2c26cbe75f4fd48015dba143509329faedd224913920e30`
- `openEHR-EHR-COMPOSITION.report.v1.xml` revision 1.3.1, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.677/xml>, sha256 `0ffd9ea44410502e97209ca617df360cd7a860236655f3b37d2cabe8c50faa4c`
- `openEHR-EHR-ACTION.medication.v1.xml` revision 1.6.0, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.123/xml>, sha256 `17bc0a9e8cd79c3a492d40036b4c7e2025e4433bf8a00d95528d4b6d4b5c60a5`
- `openEHR-EHR-CLUSTER.medication.v2.xml` revision 2.0.6, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.5947/xml>, sha256 `0ac57c54626824a6a646009d998efd54f03c1cefd98450cb9575ac3dc7299609`
- `openEHR-EHR-CLUSTER.dosage.v2.xml` revision 2.0.3, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.5948/xml>, sha256 `ecb61a525eed6053a1ae6be11a258cf3b8f07e46c3f5500f3931141ef16d7920`
- `openEHR-EHR-COMPOSITION.encounter.v1.xml` revision 1.0.12, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.120/xml>, sha256 `f6491971ae9c094b19b997744950bf88afefb0b591f964689867b08283bf0790`
- `openEHR-EHR-EVALUATION.reason_for_encounter.v1.xml` revision 1.0.3, CC BY-SA 3.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.290/xml>, sha256 `f9f555e52d557834758eb4b700b995f3f7aa14b8538c8a2bd0bb6205ab0d8b43`
- `openEHR-EHR-EVALUATION.death_summary.v1.xml` revision 1.0.0, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.5605/xml>, sha256 `2b0cd9f99bbc6f30afe806aa6beed40a2943b966826878de00c5f8ba4b788a56`
- `openEHR-EHR-CLUSTER.organisation.v1.xml` revision 1.0.4, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.371/xml>, sha256 `c265df91456e1087a19396f0e99aae7180bfb2abdccf117e774f1026a366cdd8`
- `openEHR-EHR-CLUSTER.address.v1.xml` revision 1.1.3, CC BY-SA 4.0, from <https://ckm.openehr.org/ckm/rest/v1/archetypes/1013.1.273/xml>, sha256 `d974166282114c3a3054fc33773faadeed9895e9bb1c667a1e2264a412632a23`
