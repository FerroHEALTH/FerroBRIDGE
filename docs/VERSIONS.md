<!-- SPDX-FileCopyrightText: Cadasto B.V. -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Pinned version matrix

This file is the single source of truth for every version pin in FerroBRIDGE.
When it and a file that repeats a pin disagree, that is drift. Fix the
disagreement; never let either side silently win.
`scripts/checks/versions.sh` enforces the cross-file agreement it can reach and
skips loudly for the files that do not exist yet, so the guard is useful on a
tree with no Cargo workspace and grows teeth as files appear.

No specification governs this file; it is FerroBRIDGE's own design.

## Specifications

The ground for each pin is the pin table in `docs/architecture.md` §2, which
records why the value is what it is. The guard compares the first token of each
`Pin` cell below with the first token of the same row there.

| Item | Pin | Repeated in |
|---|---|---|
| FHIRconnect | v1.0.0 | `docs/architecture.md`, later the `fhirconnect-*` crates |
| FHIR | R4 (4.0.1) | `docs/architecture.md`, later the facade and terminology crates |
| OMOCL | v1.0.0 | `docs/architecture.md`, later the `omocl-*` crates |
| OMOP CDM | v5.4 | `docs/architecture.md`, `tools/omop-cdm-codegen` and the `omop-cdm` crate constant, and its embedded DDL |
| openEHR ITS-REST | 1.1.0 | `docs/architecture.md`, the `ferrobridge-server` CDR module constant |
| openEHR RM | 1.1.0 (compiled as `openehr_rm::v1_2`) | `docs/architecture.md`, every hand-written `openehr_rm::v1_N` path under `app/`, `crates/` and `tools/`, which names the generation this row records |
| Standard Webhooks | 1.4.2 (the `v1`, `v1a` and `v2a` signature schemes; `v2a`, released in 1.4.0, deprecates `v1a`) | `docs/architecture.md` §2, `app/ferrobridge-server/src/inbound/verify.rs` |

## Corpora and machine-readable inputs

A corpus is pinned by commit or immutable tag, never by a moving tag or a
`latest` URL, and vendored by a committed `scripts/vendor/*.sh` with a
`PROVENANCE.md` (`.claude/rules/vendored-inputs.md`). A corpus with no commit
to pin, a FHIR package from the package registry or a page of a published
specification, is pinned file by file by URL and sha256
(`scripts/vendor/lib/pinned.sh`), and its row carries the pin-set digest over
those pins. Each script below reads its pin from this table, and
`scripts/checks/versions.sh` reads each vendored `PROVENANCE.md` back and
fails when it names a different commit, tag or pin-set digest.

| Item | Pin | Repeated in |
|---|---|---|
| FHIRconnect specification source | `SevKohler/FHIRconnect-spec` commit `5046a6dd9ee34f5a1de152301778f302c55e3b7b` (carries the REST API chapter, pull request #93, the sub-contexts, pull request #100, and `openehr` moved inside `properties` in the source `split` definition, pull request #106) | `docs/architecture.md` §2 and §4.7, `scripts/vendor/fhirconnect.sh`, `docs/specs/fhirconnect/PROVENANCE.md`, `crates/fhirconnect/tests/fixtures/rest-api/PROVENANCE.md` |
| FHIRconnect mapping library (corpus, never an oracle) | `SevKohler/FHIRconnect-mapping-lib` commit `2ba7cf5dc9c37d135e06571ae0a8e58b702b3471` | `docs/architecture.md` §2, `scripts/vendor/fhirconnect-mapping-lib.sh`, `docs/specs/fhirconnect-mapping-lib/PROVENANCE.md` |
| OMOCL corpus | `SevKohler/OMOCL` commit `cfb26bad3ad035f975736299b53a494696b2e604` (grammar `OMOCL/v1.0.0`; the git tag `v1.0.0` carries pre-grammar files) | `docs/architecture.md` §2, `scripts/vendor/omocl.sh`, `docs/specs/omocl/PROVENANCE.md` |
| OMOP CDM definitions and PostgreSQL DDL | `OHDSI/CommonDataModel` tag `v5.5.0` (the v5.4 definitions and DDL only: the tag carries the v5.4 CSV corrections made after `v5.4.3`, and the CDM stays on v5.4 while OMOCL declares 5.4) | `docs/architecture.md` §2, `scripts/vendor/omop-cdm.sh`, `docs/specs/omop-cdm/PROVENANCE.md`, `tools/omop-cdm-codegen` and the banner of every file it emits |
| OHDSI Data Quality Dashboard | `OHDSI/DataQualityDashboard` tag `v2.9.0` | `docs/architecture.md` §2 and §11, `scripts/vendor/dqd.sh`, `docs/specs/dqd/PROVENANCE.md`, `tools/omop-cdm-codegen` and the banner of the `dqd` module it emits, the `DQD_TAG` constant of `omop-cdm` |
| OHDSI Athena vocabulary download | `OHDSI/Athena` commit `2aab8cac738d407211d9f5582827262899dc7603` (the application that writes the download; read from code, never a specification) | `docs/architecture.md` §5.3, `scripts/vendor/athena.sh`, `docs/specs/athena/PROVENANCE.md` |
| openEHR ITS-REST OpenAPI | `openEHR/specifications-ITS-REST` tag `Release-1.1.0`, modules Overview, System, EHR, Query, Definition (`STABLE`) and Demographic (`DEVELOPMENT`), and the Simplified Formats and Simplified Data Template sources | `docs/architecture.md` §2, `scripts/vendor/its-rest.sh`, `docs/specs/its-rest/PROVENANCE.md` |
| openEHR Reference Model class definitions (Release 1.1.0) | `openEHR/specifications-RM` tag `Release-1.1.0` commit `355eb63e201c6b805c44c8809c70d63f79d54f92`, the released RM 1.1.0 (FerroEHR `spec_profile = "stable"`), the `EVENT_CONTEXT`, `FEEDER_AUDIT`, `FEEDER_AUDIT_DETAILS` and `PARTY_IDENTIFIED` class definitions (CC-BY-SA-3.0) | `scripts/vendor/openehr-rm.sh`, `docs/specs/openehr-rm/release-1.1.0/PROVENANCE.md` |
| openEHR Reference Model class definitions (development) | `openEHR/specifications-RM` commit `96efa9292f5c72222f1233872ae56a327757bb65` on `master`, the development RM 1.2.0 (FerroEHR's default `spec_profile = "development"`, the commit its RM row pins), the same four class definitions under their package-qualified file names (CC-BY-SA-3.0) | `scripts/vendor/openehr-rm.sh`, `docs/specs/openehr-rm/development/PROVENANCE.md` |
| IETF OAuth RFCs | RFC 6749, RFC 7523, RFC 8693, RFC 8707 and RFC 9964 from `www.rfc-editor.org`, each by its sha256, pin-set digest `de6788138f349f385c8a6a09f23c710381ccedb072b58dc998157b877409aba7` | `scripts/vendor/ietf-oauth.sh`, `docs/specs/ietf-oauth/PROVENANCE.md` |
| Subscriptions R5 Backport | the R4 notification Bundle examples, the `$events` OperationDefinition and the ImplementationGuide resource of STU 1.1.0 from `hl7.org/fhir/uv/subscriptions-backport/STU1.1`, each by its sha256, pin-set digest `f4fb164abe1e3c4fd4f8aab5d6f4c67acf1f564a4b50a62328a0fea854d18e09` | `scripts/vendor/subscriptions-backport.sh`, `docs/specs/subscriptions-backport/PROVENANCE.md` |
| Nedap Ons API | the Ons API OpenAPI document and webhooks specification from `ons-api.nl/assets`, each by its sha256, cached and never committed (no licence stated), pin-set digest `622728ab6c9d7a3da19874bcbbbf5fa130c1a3009e3a2e257bd0004d861fc856` | `scripts/vendor/nedap-ons.sh`, `docs/specs/nedap-ons/PROVENANCE.md` |
| FHIR R5 Mapping Language | the R5 (5.0.0) mapping language page, `mapping.g4`, the mapping tutorial, the StructureMap page and the licence page from `hl7.org/fhir/R5`, each by its sha256, pin-set digest `c3cba94f5ab362cf9719ba63e13908649aec38633878117474ebceecc2f8482a` | `scripts/vendor/fhir-mapping-language.sh`, `docs/specs/fhir-mapping-language/PROVENANCE.md` |
| HL7 FHIR to OMOP Implementation Guide | `hl7.fhir.uv.omop` 2.0.0 (STU 1): the twelve R4 `.fml` maps of `HL7/fhir-omop-ig` at the `2.0.0` tag's commit `ce85f35cac2f5434cb978f9d7e1b6492eb566184`, and the OMOP CDM v5.4 logical models, the ConceptMaps and the ImplementationGuide resource from `hl7.org/fhir/uv/omop/2.0.0`, each by its sha256, pin-set digest `8d9304384629f4542b3298cb52543cdcfa77feedf49f11b6e2e8302a87b426c0` | `scripts/vendor/fhir-omop-ig.sh`, `docs/specs/fhir-omop-ig/PROVENANCE.md` |
| HL7 FHIR to OMOP reference test suite | `croeder-fhir-to-omop/matchbox_scripts` commit `0753ad40fc0e476ab6086449745c8904ec2deedd` (the R4 test file, the R4 sample fixtures, the licence and the notices, Apache-2.0) | `docs/architecture.md` §5.6, `scripts/vendor/fhir-to-omop-suite.sh`, `docs/specs/fhir-to-omop-suite/PROVENANCE.md`, the `fhir-omop-suite` label in `scripts/checks/conformance.sh` |
| FHIR R4 Consent | the R4 (4.0.1) `Consent` pages, StructureDefinition, value set pages and JSON examples from `hl7.org/fhir/R4`, each by its sha256, pin-set digest `f53aa42c2df73097ba81d07b9e8620df9d3b59928c2bfb3fbec54eacbaa8ff8e` | `scripts/vendor/consent.sh`, `docs/specs/fhir-consent-r4/PROVENANCE.md` |
| FHIR R5 Consent | the R5 (5.0.0) `Consent` pages, StructureDefinition, value set pages and JSON examples from `hl7.org/fhir/R5`, each by its sha256, pin-set digest `28daf80d9421eeda820fe074c9fd5b12899510c4260c149e3f1a067f8f589d7c` | `scripts/vendor/consent.sh`, `docs/specs/fhir-consent-r5/PROVENANCE.md` |
| IHE BPPC and APPC | ITI TF-1 chapter 19 and ITI TF-3 section 5.1 (Revision 20.0) from `profiles.ihe.net`, the APPC supplement Rev. 1.4 from `www.ihe.net`, and General Introduction chapter 9, each by its sha256, pin-set digest `2ff22a756ac982860f6a0a35765492455e942bef3c183d66d7fe21eac1e2fd1d` | `scripts/vendor/consent.sh`, `docs/specs/ihe-consents/PROVENANCE.md` |
| OASIS XACML 2.0 | the core specification OASIS Standard of 1 Feb 2005 from `docs.oasis-open.org`, by its sha256, pin-set digest `a8e09633523eac951a73ee2dfe7885ee96b4c829a9469bf0d97e0ab9097a98db` | `scripts/vendor/consent.sh`, `docs/specs/xacml/PROVENANCE.md` |
| Microsoft Entra documentation | `MicrosoftDocs/entra-docs` commit `219d8d57b01779e72e6d5449dc9341334c1fb906` (the commit FerroHEALTH/FerroSMART vendors), the on-behalf-of flow and the access token claims reference (CC-BY-4.0 per the README, MIT per the LICENSE file) | `scripts/vendor/entra-docs.sh`, `docs/specs/entra-docs/PROVENANCE.md` |
| Keycloak documentation | `keycloak/keycloak` tag `26.8.2` commit `e514445f9dcdabc5bdcf67cab56c1e49655de067`, the token exchange chapter, the release FerroHEALTH/FerroSMART vendors (Apache-2.0) | `scripts/vendor/keycloak-docs.sh`, `docs/specs/keycloak-docs/PROVENANCE.md` |
| KDS Diagnose operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/diagnose/KDS_Diagnose.opt` sha256 `752483d90c4ba0f0d1e67baacceb67c1f6f698607823f2eebaa876f4f32bd870` | `scripts/vendor/kds-diagnose-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds/PROVENANCE.md` |
| KDS Person operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/person/KDS_Person.opt` sha256 `ef559dde455a36b6282a6f4b2e3ecd4f2e6130acd8be638ce73088739e0bf6c8` | `scripts/vendor/kds-person-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds-person/PROVENANCE.md` |
| KDS Laborauftrag operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/laborauftrag/KDS_Laborauftrag.opt` sha256 `0339360dc87e7aa525773dfdf48280377558451047134626ad2101efaf763c3d` | `scripts/vendor/kds-laborauftrag-opt.sh`, `crates/eehrxf/templates/kds-laborauftrag/PROVENANCE.md` |
| KDS Fall einfach operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/fall/KDS_Fall_einfach.opt` sha256 `db9c34415b699e5e7fae8e57f41c4ef063d0f0b9bdba636538e5397012a115c5` | `scripts/vendor/kds-fall-einfach-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds-fall-einfach/PROVENANCE.md` |
| KDS Laborbericht operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/laborbericht/KDS_Laborbericht.opt` sha256 `6c00892f282d192c79010e9e6f0ee7bf07cc2c2923ca78a93f3ef05fd301ca97` | `scripts/vendor/kds-laborbericht-opt.sh`, `crates/eehrxf/templates/kds-laborbericht/PROVENANCE.md` |
| KDS Medikationseintrag operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/medikationseintrag/KDS_Medikationseintrag.opt` sha256 `fa042b4176db62e010ac4ab5d5cc741b3d797e64b6239f398e782ab6926d3876` | `scripts/vendor/kds-medikationseintrag-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds-medikationseintrag/PROVENANCE.md` |
| KDS Medikamentenverabreichungen operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/medikationsverabreichung/KDS_Medikamentenverabreichungen.opt` sha256 `40f814f3d074f92933ffdf9efa1b36e6cdd5588ea18b5f7920a0e474c7b708ce` | `scripts/vendor/kds-medikamentenverabreichungen-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds-medikamentenverabreichungen/PROVENANCE.md` |
| KDS Person Pseudonymisiert operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/person/KDS_Person_Pseudonymisiert.opt` sha256 `e08f61d94ca2d49ac36230a789517dbeb83ea36b5e41627a5b6ead7f11c282a0` | `scripts/vendor/kds-person-pseudonymisiert-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds-person-pseudonymisiert/PROVENANCE.md` |
| KDS Prozedur operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/procedure/KDS_Prozedur.opt` sha256 `e6ef9c419fde8a262585e5edcd3e6c3dae8157d50785bc5c4a7a806eec32035b` | `scripts/vendor/kds-prozedur-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds-prozedur/PROVENANCE.md` |
| KDS Studienteilnahme operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/studienteilnahme/Studienteilnahme.opt` sha256 `4e1e919e18f0f527661201819d3ed4b3ae2cab5cff88724edd70b7462d484004` | `scripts/vendor/kds-studienteilnahme-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds-studienteilnahme/PROVENANCE.md` |
| KDS Todesursache operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/todesursache/KDS_Todesursache.opt` sha256 `8140e5f7c8a18e460399977fc81110fcaeb1bc87c8c04a739fadfff81774e756` | `scripts/vendor/kds-todesursache-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds-todesursache/PROVENANCE.md` |
| FerroEHR professional PERSON definition (fixture) | `FerroHEALTH/FerroEHR` commit `855b4f8372f52e9c67954dafc7da9f7244a2e35f` path `deploy/definitions/professional/openEHR-DEMOGRAPHIC-PERSON.healthcare_professional.v1.0.0.adls` sha256 `e38d5ba5cbad202b6eca42fbb1bba391e6bc149dafc37bf917a2b3e72add0250` | `scripts/vendor/ferroehr-professional.sh`, `crates/eehrxf/templates/ferroehr-professional/PROVENANCE.md` |
| FerroEHR professional ROLE definition (fixture) | `FerroHEALTH/FerroEHR` commit `855b4f8372f52e9c67954dafc7da9f7244a2e35f` path `deploy/definitions/professional/openEHR-DEMOGRAPHIC-ROLE.healthcare_professional.v1.0.0.adls` sha256 `5b17c6f01e62a9deeef178c9bf932c56e4b55f9b5d0b77873d046e8e39673c0d` | `scripts/vendor/ferroehr-professional.sh`, `crates/eehrxf/templates/ferroehr-professional/PROVENANCE.md` |
| FerroEHR first patient PERSON definition | `FerroHEALTH/FerroEHR` commit `9ecc070f1801effc73a92d21b8096df3ed154b04` path `deploy/definitions/patient/openEHR-DEMOGRAPHIC-PERSON.patient.v1.0.0.adls` sha256 `803899d103437837a955089b7fd5b7333522d35e80a0055cd3c1db9a7a35ae92` | `scripts/vendor/ferroehr-patient.sh`, `crates/eehrxf/templates/ferroehr-patient/PROVENANCE.md` |
| FerroEHR patient PERSON definition | `FerroHEALTH/FerroEHR` commit `02c986e0514b3fc03df064de151a521345a4fbc8` path `deploy/definitions/patient/openEHR-DEMOGRAPHIC-PERSON.patient.v3.0.0.adls` sha256 `6dae7c3e3b24b5d93bca992d899b50d9e74ba1f051810437fc4d9e286cd2967c` | `scripts/vendor/ferroehr-patient.sh`, `crates/eehrxf/templates/ferroehr-patient/PROVENANCE.md` |
| KDS Vitalstatus operational template (fixture) | `openFHIR/openfhir` commit `5e4d68007518fcddae1907b333a86f495791aa53` path `core/src/test/resources/kds/vitalstatus/KDS_Vitalstatus.opt` sha256 `48c66f243813890b00228a34df0f5f118da3a6f252fdc86020498b389b880332` | `scripts/vendor/kds-vitalstatus-opt.sh`, `tools/ferrobridge-testkit/fixtures/opt/kds-vitalstatus/PROVENANCE.md` |
| CKM medication archetypes (fixture) | `openEHR/CKM-mirror` commit `c3fdc43dcf0eb7ef0cfe60f548fcdebc24c70094` sha256 `a8f6c55b67008f89dfb8f5309c3f37994951174e11b83b4053205beb60593e9a` (`COMPOSITION.encounter.v1`, `COMPOSITION.health_summary.v1`, `SECTION.adhoc.v1`, `SECTION.immunisation_list.v0`, `INSTRUCTION.medication_order.v3`, `ACTION.medication.v1`, `CLUSTER.medication.v2`, `CLUSTER.therapeutic_direction.v1`, `CLUSTER.dosage.v2`, `CLUSTER.timing_daily.v1`, `CLUSTER.medication_authorisation.v0`, `CLUSTER.medication_order_summary.v0`, `CLUSTER.medication_supply_amount.v0`) | `scripts/vendor/ckm-medication.sh`, `crates/eehrxf/templates/ckm/medication/PROVENANCE.md` |
| CKM discharge archetypes (fixture) | `openEHR/CKM-mirror` commit `c3fdc43dcf0eb7ef0cfe60f548fcdebc24c70094` sha256 `d46b60528c41db623f5aada90b6a2b2d51aa494d21451626ddb56b12e2ad9930` (`COMPOSITION.transfer_summary.v1`, `EVALUATION.problem_diagnosis.v1`, `ACTION.procedure.v1`) | `scripts/vendor/ckm-discharge.sh`, `crates/eehrxf/templates/ckm/discharge/PROVENANCE.md` |
| CKM library archetypes (fixture) | `openEHR/CKM-mirror` commit `c3fdc43dcf0eb7ef0cfe60f548fcdebc24c70094` sha256 `2a6f31341c9ae2addbf46a8bded54e3f1288a50fb7de2504f6e76525c0ea373d` (`COMPOSITION.report.v1`, `COMPOSITION.report-result.v1`, `COMPOSITION.medication_list.v1`, `EVALUATION.absence.v2`, `EVALUATION.exclusion_global.v1`, `EVALUATION.gender.v1`, `EVALUATION.adverse_reaction_risk.v2`, `EVALUATION.device_summary.v0`, `CLUSTER.device.v1`, `CLUSTER.case_identification.v0`, `CLUSTER.adverse_reaction_event.v1`, `CLUSTER.clinical_evidence.v1`, `CLUSTER.organisation.v1`, `OBSERVATION.medication_statement.v0`, `CLUSTER.timing_nondaily.v1`, `CLUSTER.person.v1`, `CLUSTER.address.v1`, `CLUSTER.structured_name.v1`, `CLUSTER.anatomical_location.v1`, `CLUSTER.problem_qualifier.v2`, `CLUSTER.laboratory_test_analyte.v1`, `CLUSTER.specimen.v1`, `INSTRUCTION.service_request.v1`, `OBSERVATION.laboratory_test_result.v1`, `ACTION.informed_consent.v0`) | `scripts/vendor/ckm-library.sh`, `crates/eehrxf/templates/ckm/library/PROVENANCE.md` |
| CKM archetypes of the HL7 v2 templates (XML) | CKM revisions `COMPOSITION.report-result.v1` 1.1.0, `OBSERVATION.laboratory_test_result.v1` 1.2.8, `CLUSTER.laboratory_test_analyte.v1` 1.2.3, `CLUSTER.specimen.v1` 1.1.3, `CLUSTER.device.v1` 1.1.6, `CLUSTER.media_file.v1` 1.0.6, `COMPOSITION.report.v1` 1.3.1, `ACTION.medication.v1` 1.6.0, `CLUSTER.medication.v2` 2.0.6, `CLUSTER.dosage.v2` 2.0.3, `COMPOSITION.encounter.v1` 1.0.12, `EVALUATION.reason_for_encounter.v1` 1.0.3, `EVALUATION.death_summary.v1` 1.0.0, `CLUSTER.organisation.v1` 1.0.4, `CLUSTER.address.v1` 1.1.3, pin-set digest `5c9ad681e6ddcab6c24a1bebddcf8cb789ce2834f969300746db69568601f572` | `scripts/vendor/ckm-hl7v2-xml.sh`, `crates/eehrxf/templates/ckm/hl7v2-xml/PROVENANCE.md` |
| CKM imaging archetypes (fixture) | `openEHR/CKM-mirror` commit `c3fdc43dcf0eb7ef0cfe60f548fcdebc24c70094` sha256 `e53e09672873105cd90a2503f96049159a520b797ad5458076a2630fb49ba6ca` (`OBSERVATION.imaging_exam_result.v1`) | `scripts/vendor/ckm-imaging.sh`, `crates/eehrxf/templates/ckm/imaging/PROVENANCE.md` |
| CKM medical test report archetypes (fixture) | `openEHR/CKM-mirror` commit `c3fdc43dcf0eb7ef0cfe60f548fcdebc24c70094` sha256 `3951cd552fad71638246a88648aa82c78a31e1e83071dd6116a19ceb1b95bd0b` (`OBSERVATION.spirometry_result.v2`, `OBSERVATION.ecg_result.v1`) | `scripts/vendor/ckm-test-report.sh`, `crates/eehrxf/templates/ckm/test-report/PROVENANCE.md` |
| CKM EHDS archetypes (fixture) | `openEHR/CKM-mirror` commit `a5e27fa133e77a6d176e676d95276a58b81b15c2` sha256 `734eff9aabe5e68be21eceb6c32d133d1bd2d2f814d61265593a9b0a64ea46f8` (`OBSERVATION.body_weight.v2`, `EVALUATION.precaution.v1`, `EVALUATION.advance_care_directive.v2`, `CLUSTER.media_file.v1`, `INSTRUCTION.care_plan_request.v0`, `OBSERVATION.pregnancy_assertion.v0`, `EVALUATION.obstetric_summary.v1`, `ADMIN_ENTRY.travel_event.v0`, `EVALUATION.reason_for_encounter.v1`) | `scripts/vendor/ckm-ehds.sh`, `crates/eehrxf/templates/ckm/ehds/PROVENANCE.md` |
| CKM HiGHmed archetypes (fixture) | `openEHR-de/CKM-mirror` commit `adc22deddb96d5e557186fe595f52ef287510633` sha256 `68cdc0829dcf9dc6bfc30a8f2b03fa67625c955b663f1bfded953a58ef644d0a` (`COMPOSITION.fall.v1`, `COMPOSITION.person.v0`, `CLUSTER.entry_category.v0`, `CLUSTER.identifier_fhir.v0`, `CLUSTER.medication_status_fhir.v0`, `CLUSTER.observation_status_fhir.v1`, `CLUSTER.organization.v0`, `ADMIN_ENTRY.person_data.v0`, `ADMIN_ENTRY.versicherungsinformationen.v0`, `ADMIN_ENTRY.episode_institution_local.v0`, `CLUSTER.death_details.v1`, `CLUSTER.person_birth_data_iso.v0`, `CLUSTER.location.v1`, `CLUSTER.multiple_coding_icd10gm.v1`, `EVALUATION.vital_status.v1`) | `scripts/vendor/ckm-highmed.sh`, `tools/ferrobridge-testkit/fixtures/ckm/highmed/PROVENANCE.md` |
| HL7 v2 definitions (v2ig source of truth, never committed) | `HL7/v2ig` commit `9c307dadb0bb3f99de399d30cd80c24b47bb08da` path `input/sourceOfTruth` files `1694` digest `9a1fb2b974b69f575bcd9b30fa66d2ff7f13ef7869c1350eca7462067e974f93` | `scripts/vendor/v2ig.sh`, `tools/fhir-codegen/vendor/hl7-v2ig/PROVENANCE.md`, the `codegen-drift` job of `.github/workflows/ci.yml` (its cache key) |
| HL7 v2 legacy tables (NIST IGAMT export, never committed) | `usnistgov/igamt-hl7Tools-service` commit `83322dffdac18cb129a1bd80149f5439cf5686fd` path `src/main/resources/hl7db` files `169` digest `967715c682b43383ba28894e171fd1e5c2a5980b16b5676a1c60f3fd0a5c2c92` | `scripts/vendor/v2-legacy.sh`, `tools/fhir-codegen/vendor/hl7-v2-legacy/PROVENANCE.md`, the `codegen-drift` and `test` jobs of `.github/workflows/ci.yml` and the coverage job of `.github/workflows/sonar.yml` (their cache key) |
| HL7 v2 samples: Microsoft FHIR-Converter | `microsoft/FHIR-Converter` commit `5af2dcf72317fe2d9bbf35602b29c631854c044a` files `272` digest `8ba5602d3efc0f1161c1329887e3a9178983e1d2ed76f4353968aacd90c1420c` | `scripts/vendor/hl7v2-samples.sh`, `crates/ferrobridge-hl7v2/vendor/fhir-converter/PROVENANCE.md` |
| HL7 v2 samples: CDC ReportStream data tests | `CDCgov/prime-reportstream` commit `5f58b4c574fa64a70b362f7881f035ec6110a933` files `732` digest `857645f53e03efed22325254f1757773c3812f58f3b9b13f8cda796ba5415f3c`, held: the repository answers 404 since 2026-12-07, so the committed tree is the last reachable state (#2704) | `scripts/vendor/hl7v2-samples.sh`, `crates/ferrobridge-hl7v2/vendor/reportstream/PROVENANCE.md` |
| HL7 v2 samples: HL7 v2-to-FHIR benchmark messages | `HL7/v2-to-fhir` commit `873b331b3890c8bc5d62ef9b4dabb41801aac70d` files `15` digest `dd2831ec1bdef559421849bbe171213e8aa0761eb0105b362c969f4ebc23d8e6` | `scripts/vendor/hl7v2-samples.sh`, `crates/ferrobridge-hl7v2/vendor/v2-to-fhir/PROVENANCE.md` |
| HL7 v2 samples: NIST LRI (build time, never committed) | `usnistgov/hit-mu-tools-resource-bundles` commit `060f7af14daa359937f326c361bb9610b7a8ba48` (branch `lri-r2`) files `117` digest `666bafb90db5eeec7f727617fcbbe51b778065f93bc726f2746f524d70de7ec4` | `scripts/vendor/hl7v2-samples.sh --build-time`, `crates/ferrobridge-hl7v2/vendor/nist/PROVENANCE.md`, the `test` and `conformance` jobs of `.github/workflows/ci.yml` (their cache key) |
| HL7 v2 samples: NIST LOI (build time, never committed) | `usnistgov/hit-mu-tools-resource-bundles` commit `2c5e502787cd5e0fe0f347a7c00d5507a9f8035a` (branch `loi-r1`) files `65` digest `712d023d5a7ceb21ba520f513490fe1a29603436ed4756f48646d5922702f549` | `scripts/vendor/hl7v2-samples.sh --build-time`, `crates/ferrobridge-hl7v2/vendor/nist/PROVENANCE.md`, the same cache key |
| HL7 v2 samples: NIST syndromic surveillance (build time, never committed) | `usnistgov/hit-mu-tools-resource-bundles` commit `0d7a2c7b714188878b030068a94b94d1db6cb30a` (branch `ss-r2`) files `24` digest `aca07c08f2718139456f712ce8e45fc42cadba9c9fed665fd7ef5465c30af4c6` | `scripts/vendor/hl7v2-samples.sh --build-time`, `crates/ferrobridge-hl7v2/vendor/nist/PROVENANCE.md`, the same cache key |
| HL7 v2 samples: AIRA MQE (build time, never committed) | `immregistries/mqe` commit `8b8a4274e1830cdb78ff5c8627763e1625caeac7` path `examples` files `9` digest `1fbda5ede288bdaf9ea53b16ded2149f11627cf4b0b39d2837299ab5803972b7` | `scripts/vendor/hl7v2-samples.sh --build-time`, `crates/ferrobridge-hl7v2/vendor/aira-mqe/PROVENANCE.md`, the same cache key |
| FHIRPath test suite (R4) | `FHIR/fhir-test-cases` commit `7872e11b347d9662703c3c2944ea2d53d9b387e4` path `r4/fhirpath/tests-fhir-r4.xml` and the inputs it names files `20` digest `9e381a21082dc7cdcca365fedfa490986aeeed0ba60c99f16b5c72b54368a035` | `scripts/vendor/fhirpath-tests.sh`, `docs/specs/fhirpath-tests/PROVENANCE.md`, `conformance/fhirpath-r4/PROVENANCE.md` |
| HL7 v2+ licence page | `HL7/v2plus` commit `1a8fbb7e198047d71b9b13ceb582aaded4fa19f3` path `license.html` sha256 `48e2d1108ab38faafb9993342a9626b52d673ce2e683ef123716950564d76efd` | `scripts/vendor/v2ig.sh` and `scripts/vendor/v2-legacy.sh` (quoted verbatim in `tools/fhir-codegen/vendor/hl7-v2ig/PROVENANCE.md` and `tools/fhir-codegen/vendor/hl7-v2-legacy/PROVENANCE.md`) |
| Xt-EHR EHDS Logical Information Models | package `xtehr.eu.ehds.models` 1.0.0, pin-set digest `796cc0974133058ba0b34d9b678baf272eb89b1ceeddc6930e6d66936a38c953`, tarball sha256 `a4853e58a869468464847e2eafa50fb07349e6da1e99456a0d93aae27848e1f8` | `scripts/vendor/eehrxf.sh`, `docs/specs/eu-xtehr-models/PROVENANCE.md` |
| HL7 Europe Base and Core | package `hl7.fhir.eu.base` 2.0.1, pin-set digest `b84f7ba0799903e6bf4d2bf0ecaeeaefd0f71510238c7e30d63244ff6c603c67`, tarball sha256 `3fb23b64d70656ea809e1ad66d84d5d008400e18424266debf176cb46fba0b4a` | `scripts/vendor/eehrxf.sh`, `docs/specs/eu-hl7-base/PROVENANCE.md` |
| HL7 Europe Patient Summary | package `hl7.fhir.eu.eps` 1.0.0-ballot, pin-set digest `ba59282865c06a3819a25d92b4110f5d6c84b2df2b0f4e0ae34092a66659f038`, tarball sha256 `e0fff1fb20d3daf75609259faa6b860131ebf4fc8890bb68f0da882307afc33c` | `scripts/vendor/eehrxf.sh`, `docs/specs/eu-hl7-eps/PROVENANCE.md` |
| HL7 Europe Medication Prescription and Dispense | package `hl7.fhir.eu.mpd` 1.0.0, pin-set digest `4c4ea5572812dbacfc87573af4165742284a0825b0a200fa606df07393ea9758`, tarball sha256 `f1bc1084efc93e16ae4b45c1bb71340385d314a72031949c4a7e0d97aea5fd6b` | `scripts/vendor/eehrxf.sh`, `docs/specs/eu-hl7-mpd/PROVENANCE.md` |
| HL7 Europe Laboratory Report | package `hl7.fhir.eu.laboratory` 2.1.0, pin-set digest `d33d96d7d27d9ea869d3a1ce045e87482c8f383b04a81156f8ca694bcb904d27`, tarball sha256 `87019c396f4cff934ec5230ce1f97d76b79b40591be08161e694ad661129379c` | `scripts/vendor/eehrxf.sh`, `docs/specs/eu-hl7-laboratory/PROVENANCE.md` |
| HL7 Europe Imaging Report | package `hl7.fhir.eu.imaging` 1.0.0-ballot, pin-set digest `aad98731a1f2597d6a7defa2c7f6ab7297781b677398383346c5592f913c9f4b`, tarball sha256 `bb6012bd7a019ac82f5e939dd6e892e6db6b15fd2931dcf7cc445c1ad92c3d70` | `scripts/vendor/eehrxf.sh`, `docs/specs/eu-hl7-imaging/PROVENANCE.md` |
| HL7 Europe Hospital Discharge Report | package `hl7.fhir.eu.hdr` 1.0.0, pin-set digest `8193d59700b891ed87e1e0da87bc62517dba751a449c9c65e7b7c8eb1982fba8`, tarball sha256 `eedf9af9f66b68cd66f7d6c678a36dfba86b0920df4ef15e8d2da900c4134879` | `scripts/vendor/eehrxf.sh`, `docs/specs/eu-hl7-hdr/PROVENANCE.md` |
| HL7 Europe EU Health Data API | package `hl7.fhir.eu.health-data-api` 1.0.0-ballot, pin-set digest `253ebbce321fc294ae582c3c3abb67274ad53de6578c3eb3360e1566697691ac`, tarball sha256 `5204af60bf7f74f301a627e641a34683d392014f53d5df8ba3651c964e92977b` | `scripts/vendor/eehrxf.sh`, `docs/specs/eu-hl7-health-data-api/PROVENANCE.md` |
| MyHealth@EU Master Value Sets Catalogue | package `myhealth.eu.fhir.mvc-package` 9.1.0, pin-set digest `06f68a58f7382db396f029b1c0a420fcac6cbf53d8a948df47594937b0886749`, tarball sha256 `3f99350f36a2a1ea17b7fde37c39ff766bd5c3bc9a29c6183af1acfd07b78ce1` | `scripts/vendor/eehrxf.sh`, `docs/specs/ehdsi-mvc/PROVENANCE.md` |
| MyHealth@EU Vaccination | package `myhealth.eu.fhir.euvac` 10.0.0-preview, a preview and not a release, pin-set digest `c4ad39ad2bdbcd4f4061ca49be293dee7a5064403758d031d7d075d5f2d605e5`, tarball sha256 `96bf16bc13cf01b1c9a7642aef20704cb210c4900d83ae4ec6511081535fe3f6` | `scripts/vendor/eehrxf.sh`, `docs/specs/ehdsi-euvac/PROVENANCE.md` |
| MyHealth@EU Imaging | package `myhealth.eu.fhir.imaging` 9.1.1, a CI build of 2026-12-08 from build-fhir.ehdsi.eu, not a release, in the profile package set with its dependency `hl7.fhir.eu.imaging` 1.0.0-ballot, pin-set digest `fb0dff74413f826a4612e136bbcf43b98fda96009f078d0a0ce4088abd345ff8`, tarball sha256 `657143da63a1ba72838fc6262addc9020dad3fdce6f96253ee6828846f4c2643` | `scripts/vendor/eehrxf.sh`, `docs/specs/ehdsi-imaging/PROVENANCE.md` |
| MyHealth@EU CI builds | the CI builds of `myhealth.eu.fhir.core` 1.0.1, `myhealth.eu.fhir.laboratory` 9.2.0, `myhealth.eu.fhir.hdr` 9.2.0, `myhealth.eu.fhir.mvc-package` 10.1.0 and `myhealth.eu.fhir.imaging` 9.1.1 from build-fhir.ehdsi.eu, fetched 2026-12-21, not releases, pin-set digest `582c0c8f390bd7c5bfee3b74c811e19f67db75649b9c3530092fb328b93c5acd`, tree digest `2aaa35a36edef875c3bab0293cd944af5fd5c150ce1497accf92505fa05fad08`, tarball sha256 `00c0386933fdca788767b16c80bbe108410e1b53cd97d278645d4977151488bb`, `72e036373d88cd884a89bdd7cb9d8edba112b1f8cab6f5ae82a9f344f017a252`, `6415152de35f682044a9927a63aecf6d42ff3318f493f119bee232c80aa1ab64`, `cc0e0dd5a02e83b645efc80b86e540e2d6cc69393a8a11e4a7d671efb83955d3` and `359d43ef1d85ce71eebaef388cb1b4704bf18b6f4f439faf044c00d55b81c353` | `scripts/vendor/ehdsi-ci-builds.sh`, `docs/specs/ehdsi-ci-builds/PROVENANCE.md` |
| HL7 France FR Core | package `hl7.fhir.fr.core` 2.2.0, pin-set digest `a2806a8c83c2b0b85a4b8c2cfd12effc5d37c3c2c0c2670406b840532698510a`, tarball sha256 `085e61bf579829a6d5520c6f388d763d27ba400f9f6ca548bc88da5545ba13f9` | `scripts/vendor/eehrxf.sh`, `docs/specs/fr-ans/PROVENANCE.md` |
| FHIR R4 core specification pages | `hl7.org/fhir/R4/` 4.0.1, pin-set digest `f83b3f5adeb29f74a8c465292689bbdbbf7c6b609b9d5a643ab6954b483244a7`, the Extensibility (2.5.0), Defining Extensions (2.5.1), StructureDefinition and License and Legal Terms (2.20) pages | `scripts/vendor/eehrxf.sh`, `docs/specs/fhir-r4/PROVENANCE.md` |
| EHDS draft EEHRxF implementing act | `090166e5374c0181` (act) and `090166e5374c0182` (Annexes I to X), Have your say initiative 17512, Ares(2026)10884928, published 2026-11-23, a draft for feedback until 2026-12-21 and not adopted, pin-set digest `1703a4ae9eab9f4d5759ba14c6e2c2b9335c127f99214b979dc12ba42125470f`, act sha256 `58bcf64645fda2cf0e0914d3035afbbc27af4e98dee0ebe73f42c436eb85954a`, annexes sha256 `7e3db6da13c7760b122691f466423dd57c5eb519457e3ca0dcae60f3565c00fb` | `scripts/vendor/ehds-drafts.sh`, `docs/specs/ehds-eehrxf-draft/PROVENANCE.md`, `scripts/checks/pin-freshness.sh` |
| EHDS draft testing environment implementing act | `090166e537270100` (act) and `090166e537270101` (annex), Have your say initiative 17513, Ares(2026)10805685, published 2026-11-19, a draft for feedback until 2026-12-17 and not adopted, pin-set digest `5864d994c9e1a8b73318c0df95c3e4eb366b6468205c429a28c8546c8f7cf85d`, act sha256 `d970e4eb3705991b9bee18d44d5bea2375bf7977fb0753f56da0edfb18d0c9ca`, annex sha256 `c28a667e0d6a666f908f00ad50e50345795a7cfc1d6d88b71bb4028a3749c8c7` | `scripts/vendor/ehds-drafts.sh`, `docs/specs/ehds-testing-draft/PROVENANCE.md`, `scripts/checks/pin-freshness.sh` |
| Xt-EHR deliverables D5.2 and D8.2 | D5.2 Ares(2026)3690435 of 2026-04-09 and D8.2 Ares(2026)5060558 of 2026-05-19 from `www.xt-ehr.eu`, pin-set digest `53eea9a3ab2fd9a458eb211706d146fb999fcf335ed6f580c7ab7450ef76544d`, D5.2 sha256 `5d2bb693af07646a506f831854166fcd4d6a3ebf4f092b6937d2a9976410333a`, D8.2 sha256 `a8cd93d994bceb1c7de952b006384d2c638a038907bba48325985ed7d851fbf4`; no licence stated, so read from the git-ignored cache | `scripts/vendor/ehds-drafts.sh`, `docs/specs/xtehr-deliverables/PROVENANCE.md` |
| FHIR NPM Packages page | `hl7.org/fhir/` R5 5.0.0 and 6.0.0-ballot4, pin-set digest `cb1fd95460134009903b35dfaefe08f9ab09f28ae754a5faeea4c325f5733499`, the FHIR NPM Packages (2.1.10) and License and Legal Terms pages of each | `scripts/vendor/fhir-package-spec.sh`, `docs/specs/fhir-package-spec/PROVENANCE.md` |
| UCUM essence | `ucum-org/ucum` tag `v2.3` commit `c6c598249f654635911746274b81696fff7fea1f` path `ucum-essence.xml` sha256 `950c302aa4c2f5cc9409da6f94130874093b934f67af8bcd2a05f1e8c76d0784` | `scripts/vendor/ucum.sh`, `crates/ferrobridge-fhirpath/vendor/ucum/PROVENANCE.md` (embedded whole in the `ferrobridge-fhirpath` crate) |
| FerroPULSE report envelope v2 | `FerroHEALTH/FerroPULSE` commit `f83df34cc968f5e0f916834508336c8eeb4c9e41` path `schemas/report-envelope.v2.json` sha256 `e609f17a5bfa78c6c08bdd3a28025889e20e0fde5c72fa881e7ed47b6abc8bc7`, with the examples under `schemas/examples/report-envelope.v2/` | `scripts/vendor/ferropulse-schemas.sh`, `app/ferrobridge-server/tests/fixtures/ferropulse/PROVENANCE.md` (the usage report contract is `docs/report-v2.md` at the same commit) |

## openEHR model crates (crates.io)

The openEHR RM, the OPT 1.4 and Web Template codecs, the canonical JSON and
FLAT codecs, the ITS-REST data types and the AQL parser come from four
published crates, consumed by version like any other dependency
(`docs/architecture.md` §3). The minor line is pinned here; the manifest
carries the exact patch.

| Item | Pin | Repeated in |
|---|---|---|
| `openehr-base` | 0.19.0 | `docs/architecture.md`, later the root `Cargo.toml` `[workspace.dependencies]` |
| `openehr-rm` | 0.19.0 | `docs/architecture.md`, the root `Cargo.toml` `[workspace.dependencies]` |
| `openehr-its` | 0.19.0 | `docs/architecture.md`, the root `Cargo.toml` `[workspace.dependencies]` |
| `openehr-sdt` | 0.19.0 | `docs/architecture.md`, the root `Cargo.toml` `[workspace.dependencies]` (the Simplified Data Template engines, split out of `openehr-its` at 0.0.68) |
| `openehr-query` | 0.19.0 | `docs/architecture.md`, the root `Cargo.toml` `[workspace.dependencies]` |
| `openehr-am` | 0.19.0 | `docs/architecture.md`, the root `Cargo.toml` `[workspace.dependencies]` (the AOM2 OPT2 types an ADL 2 template decodes into) |
| `openehr-adl` | 0.19.0 | the root `Cargo.toml` `[workspace.dependencies]`, test-only: the ADL 2 test fixtures of `openehr-mapping-core` are compiled from their `.adls` sources |
| `openehr-term` | 0.19.0 | `docs/architecture.md`, the root `Cargo.toml` `[workspace.dependencies]` (the `audit_change_type` and `version_lifecycle_state` concepts a commit codes) |

## Third-party crates

A crate reaches this table only when `docs/architecture.md` §2 grounds the
choice by name, so the ground and the pin never drift apart. Everything else
stays in the root `Cargo.toml` `[workspace.dependencies]` alone, per §Rust
dependency pins below.

| Item | Pin | Repeated in |
|---|---|---|
| `serde-saphyr` | 3.0.0 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` |
| `jsonschema` | 0.66.1 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` (the FHIRconnect mapping schemas) |
| `reqwest` | 0.13.5 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` |
| `backon` | 1.6.0 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` |
| `url` | 2.5.8 | the root `Cargo.toml` `[workspace.dependencies]` |
| `http` | 1.5.0 | the root `Cargo.toml` `[workspace.dependencies]` |
| `secrecy` | 0.10.3 | the root `Cargo.toml` `[workspace.dependencies]` |
| `tracing` | 0.1.44 | the root `Cargo.toml` `[workspace.dependencies]` |
| `tracing-subscriber` | 0.3.23 | the root `Cargo.toml` `[workspace.dependencies]` (the server console) |
| `axum` | 0.8.9 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` |
| `tower` | 0.5.3 | the root `Cargo.toml` `[workspace.dependencies]` |
| `toml` | 1.1.6 | the root `Cargo.toml` `[workspace.dependencies]` (the server configuration file) |
| `uuid` | 1.26.1 | the root `Cargo.toml` `[workspace.dependencies]` (the minted request id) |
| `jiff` | 1.0.3 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` (the bridge's own timestamps) |
| `futures-core`, `futures-util` | 0.3.34 | the root `Cargo.toml` `[workspace.dependencies]` |
| `tokio` | 1.53.1 | the root `Cargo.toml` `[workspace.dependencies]` |
| `wiremock` | 0.6.5 | the root `Cargo.toml` `[workspace.dependencies]` (tests only) |
| `testcontainers` | 0.29.2 | the root `Cargo.toml` `[workspace.dependencies]` (tests only) |
| `tokio-postgres` | 0.7.18 | the root `Cargo.toml` `[workspace.dependencies]` (the CDM writer's client, and the tests that read the CDM back) |
| `tokio-postgres-rustls` | 0.14.0 | the root `Cargo.toml` `[workspace.dependencies]` (the CDM writer's TLS connector, on the aws-lc-rs provider) |
| `rustls` | 0.23.45 | the root `Cargo.toml` `[workspace.dependencies]` (the CDM writer's certificate checks after `sslmode`) |
| `webpki-roots` | 1.0.9 | the root `Cargo.toml` `[workspace.dependencies]` (the root set both CDM clients trust when no CA is configured) |
| `sqlx` | 0.9.0 | the root `Cargo.toml` `[workspace.dependencies]` (the concept resolver; the `sqlx-cli` row carries the same version) |
| `rust_decimal` | 1.43.0 | the root `Cargo.toml` `[workspace.dependencies]` (the exact decimal of the OMOCL engine; MIT) |
| `tokio-util` | 0.7.19 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` (the MLLP frame codec of the HL7 v2 face) |
| `bytes` | 1.12.1 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` (the MLLP codec's buffer) |
| `encoding_rs` | 0.8.42 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` (the MSH-18 character sets) |
| `logos` | 0.16.1 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` (the v2-to-FHIR condition and target lexers) |
| `chumsky` | 0.13.0 | `docs/architecture.md` §7, the root `Cargo.toml` `[workspace.dependencies]` (the v2-to-FHIR condition and target parsers) |

## Container images (the end-to-end lane)

The end-to-end lane starts real servers in containers behind the
`FERROBRIDGE_E2E` gate (`docs/ci-cd.md`). Every image is pinned by tag AND by
the digest of its image index, because a tag can be re-pointed and a digest
cannot; the digest is what Docker resolves. The one place each pin is written
in code is the matching constant in
`tools/ferrobridge-testkit/src/containers.rs`, and
`scripts/checks/versions.sh` compares the two.

| Item | Pin | Repeated in |
|---|---|---|
| PostgreSQL image | `postgres:19.0@sha256:bb6e70add742cd868fb62cb3b2f67d1dd2bdd2b65a521e778420748753687c60` | the `POSTGRES` constant in `tools/ferrobridge-testkit/src/containers.rs`, the `sqlx-offline` service in `.github/workflows/ci.yml` |
| RabbitMQ image | `rabbitmq:4.3.7@sha256:bd88985187aa73cd598fa0d8b31d49b2f814a6d9e58f6d5a89bae588669d946a` | the `RABBITMQ` constant in `tools/ferrobridge-testkit/src/containers.rs`, and `scripts/perf/gate.sh` |
| FerroEHR CDR image | `ghcr.io/ferrohealth/ferroehr:sha-09c6f03@sha256:353866ba2880857419a98ba963dee84baea5ddf7d673a7ad13ab689f7d0e887f` | the `CDR` constant in `tools/ferrobridge-testkit/src/containers.rs`, `scripts/perf/gate.sh`, `compose.quickstart.yaml` and `e2e/family/compose.yaml` |
| FerroEHR CDR database image | `ghcr.io/ferrohealth/ferroehr-postgres:6.0.0-rc23@sha256:bc8e15251d06c01a1c909a950b4987587f3d43d7a43872354c95f4406836b88a` | the `CDR_POSTGRES` constant in `tools/ferrobridge-testkit/src/containers.rs`, `scripts/perf/gate.sh`, `compose.quickstart.yaml` and `e2e/family/compose.yaml` |
| FerroTERM terminology server image | `ghcr.io/ferrohealth/ferroterm:0.8.6@sha256:4bf813e57e35b3a5ccca2db2a1be1f8252e754750ec3528203b240b77d9aeed5` | the `TERMINOLOGY` constant in `tools/ferrobridge-testkit/src/containers.rs`, and `scripts/perf/gate.sh` |
| FerroSMART authorization server image | `ghcr.io/ferrohealth/ferrosmart:0.28.2@sha256:83771595b251af96d4515bff323daa80244633dc22c02ae3a7b1e4a3a971eb59` | the `FERROSMART` constant in `tools/ferrobridge-testkit/src/containers.rs` |
| FerroPIX identity source image | `ghcr.io/ferrohealth/ferropix:0.0.80@sha256:a3eb3bbd44b70f6ad59d1129d7b61c4f270dc71d649785865b482f465f710a13` | `scripts/perf/gate.sh`, the head arm's ITI-83 identity source; the `FERROPIX` constant in `tools/ferrobridge-testkit/src/containers.rs`, `compose.quickstart.yaml` and `e2e/family/compose.yaml` |
| Stub OpenID Provider image | `ghcr.io/navikt/mock-oauth2-server:6.1.5@sha256:d88e445d55c4ff6eed59b02d86adfece47d985233b1616fb712669b98328c8a2` | `scripts/perf/gate.sh`, the issuer of the identity source's tokens |

The CDR runs against its own published database image rather than the plain
PostgreSQL above: that image is built from `postgres:18.6` and carries the
login role, the schemas and the extensions the CDR's migrations expect to find,
which a bare PostgreSQL does not have.

### The shipped image and the quickstart

`docker/Dockerfile` and `docker/console/Dockerfile` build on one more image,
pinned by the digest of its image index, which is what Docker resolves for a
multi-platform build. `scripts/checks/versions.sh` reads both `FROM` lines
back against this row, and Dependabot (`docker`, over `/docker` and
`/docker/console`) proposes the bumps.

| Item | Pin | Repeated in |
|---|---|---|
| Container base image | `gcr.io/distroless/static-debian13:nonroot@sha256:d62067879de890a1def9da0e7766b7d20810a5e5555cef8506b752437d7a3e88` | the `FROM` of `docker/Dockerfile` and of `docker/console/Dockerfile`, and each one's `org.opencontainers.image.base.name` label without the digest |
| Caddy | 2.11.9 | the Caddy image below, read against the newest release by `scripts/checks/pin-freshness.sh` |
| curl image | `curlimages/curl:8.24.0@sha256:7e4453d5b75226300a567e6b7b865d8c0da503d1550bbf5cd57849d69c8d9d4c` | `compose.yaml`, the one-shot service of the `summary` profile that fetches the published FHIR packages (curl licence) |
| Caddy image | `caddy:2.11.9-alpine@sha256:003a97808e781aa9f7e75cc2f43d34d461099031faf5e20faefb9f61126836f0` | `compose.caddy.yaml`, the proxy that ends TLS in the quickstart's Caddy overlay (Apache License 2.0) |

The quickstart `compose.yaml` pulls `ghcr.io/ferrohealth/ferrobridge` and,
under its `console` profile, `ghcr.io/ferrohealth/ferrobridge-console` at the
release it shipped with, so both tags are the product version below rather
than pins of their own, and the guard compares them. Its CDM service runs the same
`postgres:19.0` image the row above pins for the end-to-end lane, so a
PostgreSQL bump moves one row and both readers follow it.

The terminology server needs no database. It reads the synthetic `CodeSystem`,
`ValueSet` and `ConceptMap` under
`tools/ferrobridge-testkit/fixtures/terminology` from a read-only bind mount
named in `FERROTERM__TERMINOLOGY__CODE_SYSTEMS`, and serves each FHIR release
under its own path prefix (`/r4`, `/r4b`). For the HL7 v2 face it reads
HL7's version 2 tables and their maps, which its own image carries at
`/usr/share/ferroterm/hl7v2`. The maps the bridge writes HL7 v2 through
(`terminology/hl7v2-values/`) and those of the FHIR to OMOP route
(`terminology/omop-values/`) are packed by `scripts/terminology/pack-values.sh`,
unpacked and mounted (`containers::terminology_with_values`).

## FHIR packages (the `fhir-types` generator input)

The FHIR model is generated by `tools/fhir-codegen` from the HL7 FHIR packages
below, vendored verbatim from the FHIR package registry by
`scripts/vendor/fhir-packages.sh`, which reads its pins from this table. Owner
decision 2026-09-05: the crate and its generator move here from the sibling
terminology server, which then consumes the crate from crates.io. The first
increment of #72 landed both trees, so the `PROVENANCE.md` paths below exist
and the `codegen-drift` CI job reads the packages on every run.
`hl7.fhir.uv.v2mappings` is no input of `fhir-types`: it carries the
v2-to-FHIR ConceptMaps for the HL7 v2 face (#251), and the script takes the
`LICENSE` of its source repository beside it because that licence differs
from the package's own. `scripts/checks/versions.sh` reads the `Version` line
of every `PROVENANCE.md` below back against its row.
`scripts/checks/pin-freshness.sh` reads each version against the registry's
`latest`.

| Item | Pin | Repeated in |
|---|---|---|
| `hl7.fhir.r3.core` | 3.0.2 | `tools/fhir-codegen/vendor/hl7.fhir.r3.core/PROVENANCE.md` |
| `hl7.fhir.r4.core` | 4.0.1 | `tools/fhir-codegen/vendor/hl7.fhir.r4.core/PROVENANCE.md` |
| `hl7.fhir.r4b.core` | 4.3.0 | `tools/fhir-codegen/vendor/hl7.fhir.r4b.core/PROVENANCE.md` |
| `hl7.fhir.r5.core` | 5.0.0 | `tools/fhir-codegen/vendor/hl7.fhir.r5.core/PROVENANCE.md` |
| `hl7.fhir.r6.core` | 6.0.0-snapshot1 | `tools/fhir-codegen/vendor/hl7.fhir.r6.core/PROVENANCE.md` |
| `hl7.terminology` (THO) | 7.5.0 | `tools/fhir-codegen/vendor/hl7.terminology/PROVENANCE.md` |
| `hl7.fhir.uv.v2mappings` (the v2-to-FHIR IG) | 1.0.0 | `tools/fhir-codegen/vendor/hl7.fhir.uv.v2mappings/PROVENANCE.md` (FHIR 4.0.1; the package declares CC0-1.0, its source repository `HL7/v2-to-fhir` Apache-2.0) |

## FHIR examples packages (the conformance corpora, build time, never committed)

HL7's examples package per FHIR version is the corpus of the five `fhir-types`
conformance tests and of the R4 facade test (#373, #454). Each is the version
of the core package the table above pins, from the same registry: STU3, R4,
R4B and R5 from packages.fhir.org, R6 from packages2.fhir.org. At
about 680 MB
unpacked they are fetched at build time by
`scripts/vendor/fhir-packages.sh --build-time` into the ignored
`tools/ferrobridge-testkit/vendor/<package>/package/`, and only each
`PROVENANCE.md` is committed. The Pin cell is the version, the file count and
the tree digest the script checks a fetch or a restored cache against;
`scripts/checks/versions.sh` reads the version and the digest back from each
`PROVENANCE.md`, and `scripts/checks/pin-freshness.sh` reads each version
against the registry's `latest`.

| Item | Pin | Repeated in |
|---|---|---|
| `hl7.fhir.r3.examples` | 3.0.2 files `8289` digest `e35e340680f49f88f6f91808f2691bce0bc20cd3faf2794edd2b98ceddb5803a` | `tools/ferrobridge-testkit/vendor/hl7.fhir.r3.examples/PROVENANCE.md`, the same cache key |
| `hl7.fhir.r4.examples` | 4.0.1 files `5311` digest `51f5c093f9f197fcab683ac1bc3380e44b1c7e37c6c74baeefff7fa3eb8b7c1e` | `tools/ferrobridge-testkit/vendor/hl7.fhir.r4.examples/PROVENANCE.md`, the `test` and `conformance` jobs of `.github/workflows/ci.yml` and the coverage job of `.github/workflows/sonar.yml` (their cache key) |
| `hl7.fhir.r4b.examples` | 4.3.0 files `2842` digest `7c42275e73bff53eef52c9f48e3bd82d3eaef66275ac00975a259828086be6b9` | `tools/ferrobridge-testkit/vendor/hl7.fhir.r4b.examples/PROVENANCE.md`, the same cache key |
| `hl7.fhir.r5.examples` | 5.0.0 files `2824` digest `afddb711d22bbf8c45158cb4be0a8936ecd458df1a2a99cf5debd5274a7bee47` | `tools/ferrobridge-testkit/vendor/hl7.fhir.r5.examples/PROVENANCE.md`, the same cache key |
| `hl7.fhir.r6.examples` | 6.0.0-snapshot1 files `2323` digest `cde674bd7b53b7030c8d4d7f012ed66f7f934e82a7e41f6aea8d8a705a19636a` | `tools/ferrobridge-testkit/vendor/hl7.fhir.r6.examples/PROVENANCE.md`, the same cache key |

## Profile packages (the profile validator's package set, build time, never committed)

The R4 profile validator runs offline against the packages below, fetched
verbatim at build time, from the FHIR package registry or, for a row that
names its `tarball` and `sha256`, from the guide's canonical site, by
`scripts/vendor/profile-packages.sh` into the ignored
`docs/specs/fhir-packages/<package>#<version>/package/`, which reads its pins
from this table (#435). At about 970 MB unpacked they are never committed;
only each `PROVENANCE.md` is, and CI restores the trees from a cache keyed on
`scripts/vendor/profile-packages.sh --cache-key`. The fifteen roots are `hl7.fhir.eu.eps` 1.0.0-ballot (its
one published version), `hl7.fhir.eu.base` 2.0.1, `hl7.fhir.uv.ips` 2.0.1,
the two guides the EU profile contexts target, `hl7.fhir.eu.laboratory`
2.1.0 (#2384) and `hl7.fhir.eu.mpd` 1.0.0 (#116), whose dependencies the set
already held, `hl7.fhir.eu.imaging` 1.0.0-ballot, the guide a received imaging
report is validated against (#1601), `hl7.fhir.eu.imaging-manifest`
1.0.0-ballot, the guide an imaging study manifest is validated against
(#2086), `hl7.fhir.eu.hdr` 1.0.0, the
discharge report a received document is validated against (#1600), and
`hl7.eu.fhir.xshare-yb` 0.3.0, the xShare Yellow Button guide whose
Patient Summary content the served summaries are held to (#2029), fetched
from its canonical site's versioned path because the registry lists 0.2.0
alone, and the five MyHealth@EU guides the validator tracks on their CI
line (Core 1.0.1, Laboratory 9.2.0, Hospital Discharge Report 9.2.0, Imaging
9.1.1, #2371, and the Master Value Sets Catalogue 10.1.0, #2083), each a CI
build, not a release,
served by `build-fhir.ehdsi.eu`, which overwrites a build in place. The
sha256 is the pin, `scripts/vendor/ehdsi-ci-builds.sh` commits each pinned
build under `docs/specs/ehdsi-ci-builds/` and the fetch reads that copy, and
`scripts/checks/pin-freshness.sh` reports a newer build (#2931). When a canonical-site tarball's URL serves other bytes, the
fetch fails and names both sha256 values, and the pin needs a re-pin; and
`myhealth.eu.fhir.euvac` 10.0.0-preview, the MyHealth@EU
Vaccination guide a written vaccination history is validated against
(#2168), a preview on the registry and not a release;
every other row is in the set because a vendored package's `package.json`
`dependencies` names it at that version. A package two dependents name at
different versions has a row per version: EPS 1.0.0-ballot depends on EU Base
2.0.0 and IPS 2.0.0, so both 2.0.0 and 2.0.1 of each are here, and the ten
`hl7.terminology.r4` rows are the ten versions the set names. A dependency
named by a patch range (`4.2.x`), which FHIR R5 2.1.10.2
(<https://hl7.org/fhir/R5/packages.html>) allows in the patch place
alone, is resolved when `--stamp` runs to the highest version the registry
publishes in the range, leaving out a pre-release unless the range names
its label (our own design: the page is silent on pre-releases), and the
resolved version has a row like any other. `--stamp` records the
resolution in the dependent's `PROVENANCE.md` (`Resolved ranges`), which
`--check` reads, so nothing resolves at build time; any other wildcard is
refused. HDR depends on `xtehr.eu.ehds.models` 1.0.0, a package of FHIR
5.0.0: it has a row, and its own R5 dependencies do not, because the set
holds a package whose `fhirVersions` name another release and never reads
it (FHIR 6.0.0-ballot4 packages.html 2.1.10.3 makes the core dependency fix
one FHIR version for the whole tree and is silent on such a dependency; our
own design, #1604). Every R4 package depends on
`hl7.fhir.r4.core` 4.0.1, which has no row here: the set reads the tree the
FHIR packages table above already vendors at
`tools/fhir-codegen/vendor/hl7.fhir.r4.core/`. Each pin is the version, then
the file count and tree digest of the unpacked tree, which the script checks
a download or a cache-restored tree against. A tree it has verified is
stamped under the ignored `target/profile-packages-verified/` with a
fingerprint of its files' sizes and times, so a later run hashes it again only
when a file changed. `--check` works offline: it reads
every `PROVENANCE.md` against its row, verifies every tree on disk, refuses a
tree with no row, and asserts the closure is complete: every `dependencies`
entry of every R4 package is itself pinned. It reads the dependencies and the
FHIR versions from a fetched `package.json`, or from the `Declared
dependencies` and `FHIR versions` lines `--stamp` wrote into the
`PROVENANCE.md` when the tree is not on disk.
`scripts/checks/versions.sh` reads the `Version`, `Files` and digest lines of
every `PROVENANCE.md` back against its row.

`docs/architecture.md` §4.8 names the EU targets and their order. FerroBRIDGE's
contexts target `condition-eu-core` and `patient-eu-core` 2.0.0 of
`hl7.fhir.eu.base` and the `DiagnosticReport-eu-lab`,
`Observation-resultslab-eu-lab` and `Specimen-eu-lab` profiles of
`hl7.fhir.eu.laboratory` 2.1.0;
the mapping library's own contexts target the MII Kerndatensatz modules at
2025.0.0.

| Item | Pin | Repeated in |
|---|---|---|
| `hl7.fhir.eu.eps` | 1.0.0-ballot files `76` digest `d8fe50b7359f698ce513821235502dd5bf43ad2e4e70c25a4dbe12d0b8b39f2e` | `docs/specs/fhir-packages/hl7.fhir.eu.eps#1.0.0-ballot/PROVENANCE.md` (a root) |
| `hl7.fhir.eu.base` | 2.0.1 files `75` digest `05d7ea672cac41eaa5efb7806c6ce9e4638b1604a811a0aea78f84685efff91d` | `docs/specs/fhir-packages/hl7.fhir.eu.base#2.0.1/PROVENANCE.md` (a root) |
| `hl7.fhir.eu.base` | 2.0.0 files `77` digest `0b2e85a498e4f0df5ed8f122d97737c824250cb247792db9e392f4186245ea01` | `docs/specs/fhir-packages/hl7.fhir.eu.base#2.0.0/PROVENANCE.md` |
| `hl7.fhir.uv.ips` | 2.0.1 files `155` digest `7a4670ea917702532f6c82f6c7df1089ebb26c99fb3149fe4972c3e552108250` | `docs/specs/fhir-packages/hl7.fhir.uv.ips#2.0.1/PROVENANCE.md` (a root) |
| `hl7.fhir.uv.ips` | 2.0.0 files `154` digest `86dbd916617c60642e0296c33bea0d1aa6497c4ca46a2db285a0e5c975f28316` | `docs/specs/fhir-packages/hl7.fhir.uv.ips#2.0.0/PROVENANCE.md` |
| `hl7.fhir.eu.laboratory` | 2.0.0 files `94` digest `f142bbdac038895d90841bb92b7865fdf0eb16b9b0b84a8db702998b36636263` | `docs/specs/fhir-packages/hl7.fhir.eu.laboratory#2.0.0/PROVENANCE.md` (a dependency of `hl7.eu.fhir.xshare-yb` 0.3.0) |
| `hl7.fhir.eu.mpd` | 1.0.0 files `51` digest `e44ea93f6506fc118287051120ae9bfa737cff3a2791cde5ea1f222bf43e88fa` | `docs/specs/fhir-packages/hl7.fhir.eu.mpd#1.0.0/PROVENANCE.md` (a root) |
| `hl7.fhir.eu.hdr` | 1.0.0 files `120` digest `184630f1c3f11ac5b27b3d024347fc68cfc4aa55abcb545255a3fa5b4c9f3834` | `docs/specs/fhir-packages/hl7.fhir.eu.hdr#1.0.0/PROVENANCE.md` (a root) |
| `hl7.eu.fhir.xshare-yb` | 0.3.0 files `13` digest `a411d731a3fa7a1f28f29083b4db10cc6f581c92f7b7b2bece8fee642ae4ae65` tarball `https://hl7.eu/fhir/ig/xshare-yb/0.3.0/package.tgz` sha256 `ba0ced94b5d4bdb463e46375404f805c433640d07604f518a434a58af3c18682` | `docs/specs/fhir-packages/hl7.eu.fhir.xshare-yb#0.3.0/PROVENANCE.md` (a root, from the guide's canonical site: the registry lists 0.2.0 alone) |
| `hl7.fhir.uv.smart-health-cards-and-links` | 1.0.0 files `20` digest `bf73d0270cce9955a313b755df96a362b21d4faeac6c7a184fc174ff6cf2c480` | `docs/specs/fhir-packages/hl7.fhir.uv.smart-health-cards-and-links#1.0.0/PROVENANCE.md` |
| `xtehr.eu.ehds.models` | 1.0.0 files `131` digest `e973efecdf61b2ae646407cafbf27177f81c82630938e1f8f2b6b0d20185b184` | `docs/specs/fhir-packages/xtehr.eu.ehds.models#1.0.0/PROVENANCE.md` (FHIR 5.0.0, held and never read) |
| `hl7.fhir.uv.ipa` | 1.1.0 files `53` digest `70a5f0881a37859ef7fefd5502c0db05c6ce6c2d6dfa1e71828785f523ba7021` | `docs/specs/fhir-packages/hl7.fhir.uv.ipa#1.1.0/PROVENANCE.md` |
| `hl7.fhir.uv.smart-app-launch` | 2.0.0 files `8` digest `68fd66519d2ff373d8f9e58bfa62455f3e0aeb95a780f2218e5ffee5c4b49c3e` | `docs/specs/fhir-packages/hl7.fhir.uv.smart-app-launch#2.0.0/PROVENANCE.md` (CC-BY-4.0) |
| `hl7.fhir.eu.extensions.r4` | 1.3.1 files `33` digest `740cad8a7c5a182a4f37fd7877ffbb38f1f9769468a4a5d292fe12a78c26bb18` | `docs/specs/fhir-packages/hl7.fhir.eu.extensions.r4#1.3.1/PROVENANCE.md` |
| `hl7.fhir.eu.extensions.r4` | 1.3.0 files `30` digest `32d6a88e8444b67150d5945926dabd004820dccd5e8140774be79e67c20346e8` | `docs/specs/fhir-packages/hl7.fhir.eu.extensions.r4#1.3.0/PROVENANCE.md` |
| `ihe.pharm.mpd.r4` | 1.0.0-comment-2 files `111` digest `bb5122aaafc17b33a4691308cebb4e91283d45a560e8b9eeac984dd0966a5c32` | `docs/specs/fhir-packages/ihe.pharm.mpd.r4#1.0.0-comment-2/PROVENANCE.md` (CC-BY-SA-4.0) |
| `hl7.fhir.uv.extensions.r4` | 5.3.0 files `1592` digest `39605ce9849da6e22d081c0c07ec3ba190805736e3b5b830ea493fe431b3cb9f` | `docs/specs/fhir-packages/hl7.fhir.uv.extensions.r4#5.3.0/PROVENANCE.md` |
| `hl7.fhir.uv.extensions.r4` | 5.2.0 files `1401` digest `727a50ef9b1c4472653d772ae0b470405b305c2c983c02f1f621ebcc5e05a5b3` | `docs/specs/fhir-packages/hl7.fhir.uv.extensions.r4#5.2.0/PROVENANCE.md` |
| `hl7.fhir.uv.xver-r5.r4` | 0.1.0 files `6139` digest `cb81d3f43fd473471a8a4e5ea0a8066aeeb06bbcf24acb31a24dd85db0ebb0e2` | `docs/specs/fhir-packages/hl7.fhir.uv.xver-r5.r4#0.1.0/PROVENANCE.md` |
| `hl7.terminology.r4` | 7.3.0 files `4191` digest `0c47d902204317908d1103108f554ad5a0abd238466a9f7410b85d269fcb3098` | `docs/specs/fhir-packages/hl7.terminology.r4#7.3.0/PROVENANCE.md` |
| `hl7.terminology.r4` | 7.2.0 files `4180` digest `831e44ca28abb1efcbc0b2ad7fdc9c452eeab1dd80f632ea7c617a3ab70a0406` | `docs/specs/fhir-packages/hl7.terminology.r4#7.2.0/PROVENANCE.md` |
| `hl7.terminology.r4` | 7.1.0 files `4118` digest `0f91757bc29290a3c1c090cf3fe57c884f5af91472182157bac7cf4d0ead73c3` | `docs/specs/fhir-packages/hl7.terminology.r4#7.1.0/PROVENANCE.md` |
| `hl7.terminology.r4` | 6.5.0 files `4407` digest `acae644b9b4dba9d388b96b35f452c2a35f8bf199c1d2b570e85634c6972ee09` | `docs/specs/fhir-packages/hl7.terminology.r4#6.5.0/PROVENANCE.md` |
| `hl7.terminology.r4` | 6.3.0 files `4389` digest `67c5e37eee889968f623290df576cf8a24a6de8936c0ad4b14e742b6faf9833f` | `docs/specs/fhir-packages/hl7.terminology.r4#6.3.0/PROVENANCE.md` |
| `hl7.terminology.r4` | 6.2.0 files `4342` digest `6d074864dff5ce089248b6113b6049b0420b8db1ffbb2837bf4e39847d3e28fe` | `docs/specs/fhir-packages/hl7.terminology.r4#6.2.0/PROVENANCE.md` |
| `hl7.fhir.eu.imaging` | 1.0.0-ballot files `186` digest `3f2563a2cc493f3f2e13a70e3bc7ff7119c23b4580261f173095c35824c4cc53` | `docs/specs/fhir-packages/hl7.fhir.eu.imaging#1.0.0-ballot/PROVENANCE.md` (a root) |
| `hl7.fhir.eu.health-data-api` | 1.0.0-ballot files `44` digest `3256c01a6532d870b697caa1a1e6d5b82f042e5780148ff8cb5816accf7bb0ee` | `docs/specs/fhir-packages/hl7.fhir.eu.health-data-api#1.0.0-ballot/PROVENANCE.md` |
| `hl7.fhir.eu.base` | 2.0.0-ballot files `79` digest `dc96fe512acc144583cbce9779d32881ffc87d0150d730c00aa5fecad42a38c0` | `docs/specs/fhir-packages/hl7.fhir.eu.base#2.0.0-ballot/PROVENANCE.md` |
| `hl7.fhir.eu.extensions.r4` | 1.2.0 files `27` digest `e52e95f08e65f87b87e0f37a4117636dc8a23e3c162ac64cd8daeb0420046194` | `docs/specs/fhir-packages/hl7.fhir.eu.extensions.r4#1.2.0/PROVENANCE.md` |
| `hl7.fhir.uv.xver-r5.r4` | 0.0.1-snapshot-2 files `5763` digest `d1069e465564ec2e0f2f75f9760980014d282cae32e3b7cb9f170b344ba85614` | `docs/specs/fhir-packages/hl7.fhir.uv.xver-r5.r4#0.0.1-snapshot-2/PROVENANCE.md` |
| `hl7.terminology.r4` | 7.4.0 files `4226` digest `1c1031303b355e2ea90579354cbd4d7665afa1a2ec39c831cc7ce773d4f51826` | `docs/specs/fhir-packages/hl7.terminology.r4#7.4.0/PROVENANCE.md` |
| `hl7.terminology.r4` | 7.0.1 files `4111` digest `d603014a453916eadf2323990ab6c7c20b0f6d05deae055b2c1abb149b153441` | `docs/specs/fhir-packages/hl7.terminology.r4#7.0.1/PROVENANCE.md` |
| `ihe.iti.mhd` | 4.2.5 files `205` digest `a512c6829d09b579d030ab5a77ad601bc2ebff5ed9041ce4a572b163fce9b2c5` | `docs/specs/fhir-packages/ihe.iti.mhd#4.2.5/PROVENANCE.md` (CC-BY-4.0) |
| `ihe.iti.mhd` | 4.2.3 files `184` digest `e04d62f748649a821d60e439f08817a4bb05505532042c0eb72fdf2da8d5004a` | `docs/specs/fhir-packages/ihe.iti.mhd#4.2.3/PROVENANCE.md` (CC-BY-4.0) |
| `ihe.iti.pdqm` | 3.2.0 files `53` digest `cc2ca55cef4d1181108ab9867470252293f2e2f49538ce2123d5bef62d0f83b9` | `docs/specs/fhir-packages/ihe.iti.pdqm#3.2.0/PROVENANCE.md` (CC-BY-4.0) |
| `ihe.iti.balp` | 1.1.4 files `126` digest `3a150751bc5fad01361b05518a8e757639fe7cc44b1b9faf7d0844dcce352ea2` | `docs/specs/fhir-packages/ihe.iti.balp#1.1.4/PROVENANCE.md` (CC-BY-4.0) |
| `ihe.formatcode.fhir` | 1.6.0 files `11` digest `75224d1142b43eeede33ab06aa3ffa69fec1a3c46a97335b1e9c476d6221a06b` | `docs/specs/fhir-packages/ihe.formatcode.fhir#1.6.0/PROVENANCE.md` (CC-BY-4.0) |
| `ihe.formatcode.fhir` | 1.4.0 files `11` digest `57640df5a7d0136621359309c1c4c4f37b06e67f77769230ed34366509e962ff` | `docs/specs/fhir-packages/ihe.formatcode.fhir#1.4.0/PROVENANCE.md` (CC-BY-4.0) |
| `hl7.fhir.eu.imaging-manifest` | 1.0.0-ballot files `47` digest `b51c4f440b48fdd7a942001507f010f8698e2ab944e4241b6a8a688ebaf8ceac` | `docs/specs/fhir-packages/hl7.fhir.eu.imaging-manifest#1.0.0-ballot/PROVENANCE.md` (a root) |
| `ihe.rad.mado` | 1.0.0 files `85` digest `422c937a1b01f98206b1f7cfb110c77494faad814ee05a0fdd45ae8c22017530` | `docs/specs/fhir-packages/ihe.rad.mado#1.0.0/PROVENANCE.md` (CC-BY-4.0) |
| `ihe.formatcode.fhir` | 1.5.0 files `11` digest `8727847040984389fd846759d214801d2878e7711a6079b4396f56a12aa8f3a7` | `docs/specs/fhir-packages/ihe.formatcode.fhir#1.5.0/PROVENANCE.md` (CC-BY-4.0) |
| `fhir.dicom` | 2025.3.20250714 files `1415` digest `47f417064ebb643814b66ee9e557a8a2f92e8ae1a7c0eb6d6817608871493ba1` | `docs/specs/fhir-packages/fhir.dicom#2025.3.20250714/PROVENANCE.md` (license `free` in its manifest) |
| `myhealth.eu.fhir.core` | 1.0.1 files `135` digest `e3386fc90a3b30ac45d22b5b325bd1c95473dc2e392ac70463d6632fc741e183` tarball `https://build-fhir.ehdsi.eu/core/package.tgz` sha256 `00c0386933fdca788767b16c80bbe108410e1b53cd97d278645d4977151488bb` | `docs/specs/fhir-packages/myhealth.eu.fhir.core#1.0.1/PROVENANCE.md` (a root, a CI build of 2026-12-17 from build-fhir.ehdsi.eu, not a release; the publisher rebuilds 1.0.1 in place) |
| `myhealth.eu.fhir.laboratory` | 9.2.0 files `54` digest `e19a44b5713276a29b885d051d009fa0628f15328679115c5e46e802989b074b` tarball `https://build-fhir.ehdsi.eu/laboratory/package.tgz` sha256 `72e036373d88cd884a89bdd7cb9d8edba112b1f8cab6f5ae82a9f344f017a252` | `docs/specs/fhir-packages/myhealth.eu.fhir.laboratory#9.2.0/PROVENANCE.md` (a root, a CI build of 2026-12-02 from build-fhir.ehdsi.eu, not a release; the publisher rebuilds 9.2.0 in place) |
| `myhealth.eu.fhir.hdr` | 9.2.0 files `82` digest `082bf33be83edd0097d2912815944b58f9b345a7dd5d722e333a11a3af9cb660` tarball `https://build-fhir.ehdsi.eu/hdr/package.tgz` sha256 `6415152de35f682044a9927a63aecf6d42ff3318f493f119bee232c80aa1ab64` | `docs/specs/fhir-packages/myhealth.eu.fhir.hdr#9.2.0/PROVENANCE.md` (a root, a CI build of 2026-12-17 from build-fhir.ehdsi.eu, not a release; the publisher rebuilds 9.2.0 in place) |
| `myhealth.eu.fhir.mvc-package` | 10.1.0 files `103` digest `cea497609e32d6631725c3e0614524e8b2a04333e501006fb885739b6dd15d08` tarball `https://build-fhir.ehdsi.eu/mvc-package/package.tgz` sha256 `cc0e0dd5a02e83b645efc80b86e540e2d6cc69393a8a11e4a7d671efb83955d3` | `docs/specs/fhir-packages/myhealth.eu.fhir.mvc-package#10.1.0/PROVENANCE.md` (a root, a CI build of 2026-12-18 from build-fhir.ehdsi.eu, not a release) |
| `myhealth.eu.fhir.mvc-package` | 9.1.0 files `101` digest `c507c7eab66d570ea763a954feb8c55e0ccd255d4895454b42a3f65f9ae0aad3` | `docs/specs/fhir-packages/myhealth.eu.fhir.mvc-package#9.1.0/PROVENANCE.md` |
| `myhealth.eu.fhir.euvac` | 10.0.0-preview files `28` digest `e49726139bce7a8120eee801905ba45c8394839e44758097b5da26994a9c521e` | `docs/specs/fhir-packages/myhealth.eu.fhir.euvac#10.0.0-preview/PROVENANCE.md` (a root, a preview and not a release, CC-BY-4.0) |
| `myhealth.eu.fhir.core` | 1.0.0 files `128` digest `e39cf821244120cf6b54133c7e86ce3f5076c0a2d0568b3d12c569bd2a3b7512` | `docs/specs/fhir-packages/myhealth.eu.fhir.core#1.0.0/PROVENANCE.md` |
| `xtehr.eu.ehds.models` | 0.3.0 files `49` digest `c9ca078a854e0777f4a4d02afe826556b8cfeb3591ec83819c6a1d99a556597c` | `docs/specs/fhir-packages/xtehr.eu.ehds.models#0.3.0/PROVENANCE.md` (FHIR 5.0.0, held and never read) |
| `hl7.fhir.eu.laboratory` | 2.1.0 files `110` digest `bffb6f7bb6972965d22e53f4b80be1f626f739dc42b116eb24c204b31230a9f9` | `docs/specs/fhir-packages/hl7.fhir.eu.laboratory#2.1.0/PROVENANCE.md` (a root) |
| `hl7.fhir.uv.ips` | 1.1.0 files `191` digest `20aaad2ef11eb0323cdb932d23c90ec3a563c65a705a5e434f9ef33bf76140a1` | `docs/specs/fhir-packages/hl7.fhir.uv.ips#1.1.0/PROVENANCE.md` |
| `hl7.terminology.r4` | 7.5.0 files `4235` digest `d6e3916c8eee0ff581a50cc19ca1183a847d1891dbc2f96ad172fc884d4bf298` | `docs/specs/fhir-packages/hl7.terminology.r4#7.5.0/PROVENANCE.md` |
| `hl7.fhir.uv.extensions.r4` | 5.4.1 files `1647` digest `dad45d003db9d2b49c4eb284f3d4691a3049b05a8777c8ba69d3d3555043062d` | `docs/specs/fhir-packages/hl7.fhir.uv.extensions.r4#5.4.1/PROVENANCE.md` |
| `hl7.fhir.uv.extensions.r4` | 5.4.0 files `1647` digest `6fd1c64e6da1c0b8cfb070c82702f1e8d1c1a5753cfffed14340b0a699e6ad7c` | `docs/specs/fhir-packages/hl7.fhir.uv.extensions.r4#5.4.0/PROVENANCE.md` |
| `hl7.terminology.r4` | 5.0.0 files `4227` digest `b5f02678c054b53a52f9ab2b208714e7b800646bb12d87050237e6bac181e5d7` | `docs/specs/fhir-packages/hl7.terminology.r4#5.0.0/PROVENANCE.md` |
| `fhir.dicom` | 2022.4.20221006 files `1320` digest `f595412784ad384927f8adcdda697c17354a7aade80775f374e04fa9bfe20e84` | `docs/specs/fhir-packages/fhir.dicom#2022.4.20221006/PROVENANCE.md` (license `free` in its manifest) |
| `myhealth.eu.fhir.imaging` | 9.1.1 files `82` digest `a8c7a2038c99f3e84034a7370b5c503e02af19fcd60aca30301702bedc6f8572` tarball `https://build-fhir.ehdsi.eu/imaging/package.tgz` sha256 `359d43ef1d85ce71eebaef388cb1b4704bf18b6f4f439faf044c00d55b81c353` | `docs/specs/fhir-packages/myhealth.eu.fhir.imaging#9.1.1/PROVENANCE.md` (a root, a CI build of 2026-12-08 from build-fhir.ehdsi.eu, not a release) |

## HL7 FHIR Validator (the agreement corpus's reference and the exchange-format lane, never committed)

The profile validator's agreement corpus (#442) compares it with the HL7 FHIR
Validator, prior art and never the oracle. The reference outcomes under
`crates/ferrobridge-validator/tests/agreement/reference/` are committed;
`scripts/vendor/hl7-validator-agreement.sh` regenerates them, reading the pins
below, fetching each into the ignored `target/hl7-validator/` and checking its
sha256 before it runs. The jar comes from the `hapifhir/org.hl7.fhir.core`
GitHub release of that version; each package is a tarball of the FHIR package
registry that the validator loads for FHIR 4.0.1 beyond R4 core and the
profile packages above. The CI `fhir-validator` job runs the same jar over
the same cache on the documents the `eehrxf` suites write
(`scripts/checks/fhir-validator.sh`, #1318); the last three rows are the
dependency closure of the MyHealth@EU Master Value Sets Catalogue it loads.
No build reads anything here.

| Item | Pin | Repeated in |
|---|---|---|
| `validator_cli.jar` | 7.0.8 sha256 `c7c901a978bf9edc8511ffc957cdfa64bda72c500c6461cfe97a254d97759407` | read by `scripts/vendor/hl7-validator-agreement.sh` |
| `hl7.fhir.xver-extensions` | 0.1.0 sha256 `f3bb9fa2083402e88a02b41f433655274e8a1cca563211c8f7ba6fd0badf537a` | read by `scripts/vendor/hl7-validator-agreement.sh` |
| `hl7.terminology` | 7.5.0 sha256 `c54ebe534cd3f2474459eaed68e54c34f09b003766605b19e5552db376f2cc42` | read by `scripts/vendor/hl7-validator-agreement.sh` |
| `hl7.fhir.uv.extensions` | 5.3.0 sha256 `6e3a3f9929e05d2b813a3f98fa1ad2f5122fb6b2819fa73e6c5520002fb2c5b0` | read by `scripts/vendor/hl7-validator-agreement.sh` |
| `hl7.terminology.r5` | 7.1.0 sha256 `473303108b5607aad7b910581739e8bbf3e61a625ed9e739c66e0ca597d4aefe` | read by `scripts/vendor/hl7-validator-agreement.sh` |
| `hl7.terminology.r5` | 7.0.1 sha256 `f2de7264bd4a9c6771f211ee96b9952d32ab866e8b5d657884f8c375a34ffb87` | read by `scripts/vendor/hl7-validator-agreement.sh` (a dependency of `xtehr.eu.ehds.models` 0.3.0, which the MyHealth@EU Vaccination closure holds) |
| `hl7.fhir.uv.extensions.r5` | 5.2.0 sha256 `e02fc6eff0f37c1611a35aa93ef9aaa3b55ab7371a5c96f4d2a5834106a13170` | read by `scripts/vendor/hl7-validator-agreement.sh` |
| `hl7.fhir.uv.ips` | 1.1.0 sha256 `403c4141101810e924f2928287985084819d8a5cc3a62e2b3840a557129840ef` | read by `scripts/vendor/hl7-validator-agreement.sh` |
| `hl7.terminology.r4` | 5.0.0 sha256 `c863bef14eddb01d2884d8f14826b9b152f9fcef6b99e107025136af69ce2c18` | read by `scripts/vendor/hl7-validator-agreement.sh` |
| `fhir.dicom` | 2022.4.20221006 sha256 `117a6137c7f08220a92aadaec23f10e603730fc13b583d46011a777a1f23e7ed` | read by `scripts/vendor/hl7-validator-agreement.sh` |

## Crate line

The library crates are published to crates.io on one crate version line,
distinct from the product version (owner decision 2026-09-05). The line is
`fhir-types`' own: the sibling published 0.1.97 on 2026-09-12, the first
release from here was 0.1.98, and every change to a crate's packaged content
moves its version by Cargo SemVer: the patch for a compatible change, the
minor for a breaking one while 0.x, judged by `cargo-semver-checks`
(`.claude/rules/crates-publishing.md`, #1745, superseding the patch-only rule
of #510). A consumer requires a crate of the line by a caret range.
`openehr-mapping-core` and `fhirconnect` joined the line at 0.1.108 with their
first publish (#397), and `ferrobridge-term`, `ferrobridge-fhirpath` and
`ferrobridge-validator` joined it at 0.1.126 (#432), `hl7v2-types` and
`ferrobridge-hl7v2` at 0.1.127 (#1131), and `eehrxf` at 0.1.128 when it moved
here from FerroFED, where it reached 0.0.40 unpublished (#1314), and `fhir-search` at 0.1.128 when it was created (#1718). Every other library crate holds its name with a 0.0.0
placeholder (#107), outside the line until its first publish, when it joins
at the line's current value.

| Item | Pin | Repeated in |
|---|---|---|
| `fhir-types` | 0.10.0 | `docs/architecture.md`, `crates/fhir-types/Cargo.toml`, the root `Cargo.toml` `[workspace.dependencies]`, later the `version` of every published `crates/*` manifest |

## Language and runtime

`rust-toolchain.toml` carries the toolchain, and the root `Cargo.toml` carries
the edition, the resolver and the MSRV (#20). The release lane builds every
published binary on this toolchain, with no cache.

| Item | Pin | Repeated in |
|---|---|---|
| Rust toolchain | 1.100.1 | `rust-toolchain.toml` `channel` (stable) |
| Edition | 2024 | root `Cargo.toml` `[workspace.package]` `edition` |
| Cargo resolver | 3 | root `Cargo.toml` `[workspace]` `resolver` |
| MSRV | 1.99 | root `Cargo.toml` `[workspace.package]` `rust-version` |

The toolchain is the newest stable Rust release and the MSRV is the
toolchain minus one minor release, the rule every FerroHEALTH repository
follows. Both move in one pull request when a new stable release ships, and
an MSRV is only ever raised.

## Product and citation version

The product version is the workspace `version` in the root `Cargo.toml`, which
every member inherits. The milestone line is 0.0.x, and the table below
holds the current version, which each release moves.

| Item | Pin | Repeated in |
|---|---|---|
| Product version | 0.0.52 | root `Cargo.toml` `[workspace.package]` `version` (#20), `CITATION.cff` `version` (#18), the `ghcr.io/ferrohealth/ferrobridge` image tag default in `compose.yaml` (#22) |

`CITATION.cff` tracks this row exactly, and the guard compares the two whenever
`CITATION.cff` exists. Once the root `Cargo.toml` lands, the guard also compares
its `[workspace.package]` `version` with both.

## Documentation toolchain

The site is an mdBook rendered by `.github/workflows/docs.yml`. Every tool it
installs is pinned here and repeated in the composite action that installs
them, so the book renders the same way in CI as it does on a laptop.

| Item | Pin | Repeated in |
|---|---|---|
| mdBook | 0.5.4 | `.github/actions/docs-toolchain/action.yml` `mdbook-version` |
| mdbook-toc | 0.15.4 | `.github/actions/docs-toolchain/action.yml` `mdbook-toc-version` |
| mdbook-mermaid | 0.17.1 | `.github/actions/docs-toolchain/action.yml` `mdbook-mermaid-version` |

The mermaid browser assets the book loads are vendored from the same
`mdbook-mermaid` release, pinned by commit in
`scripts/vendor/mdbook-mermaid-assets.sh` and recorded in
`website/book/vendor/mermaid/PROVENANCE.md`.

## Licence

| Item | Pin | Repeated in |
|---|---|---|
| Project licence | BUSL-1.1 | `LICENSE`, `NOTICE`, the SPDX header of every first-party file, later the `license` field of every own `Cargo.toml`, the container `image.licenses` label, the README badge |

`LICENSE` names Apache License 2.0 as a licence of its own, as the Change
License four years after each version. The open library crates, `eehrxf`, `fhirconnect`, `openehr-mapping-core`, `fhir-search`,
`ferrobridge-fhirpath`, `ferrobridge-validator`, `ferrobridge-hl7v2`,
`ferrobridge-term`, `fhir-types` and `hl7v2-types`, are
MIT OR Apache-2.0 from the owner decision of 2026-12-12: each declares it in
its `Cargo.toml`, ships `LICENSE-MIT` and `LICENSE-APACHE`, and carries it in
every SPDX header. `scripts/checks/versions.sh` holds that list
(`OPEN_CRATES`) and fails on an MIT or Apache-2.0 claim anywhere else and on a
BUSL-1.1 claim inside one of them.

Third-party and vendored material keeps its upstream terms, recorded beside the
vendored tree (`.claude/rules/vendored-inputs.md`).

## Rust dependency pins

The root `Cargo.toml` `[workspace.dependencies]` table is the authoritative,
fully pinned third-party crate set. Beyond the openEHR model crates and the
§Third-party crates table above, this file does not duplicate crate versions;
on any discrepancy the manifest wins. A crate joins a member with
`dep.workspace = true`.

## CI tool pins

The tier-1 lanes of `.github/workflows/ci.yml` run four analyzers, each pinned
to an exact version so a CI result matches the local one. `zizmor` and
`shellcheck` are fetched by `taiki-e/install-action`, which verifies the
upstream release checksum; `actionlint` and `hadolint` run from their official
container images, pinned by tag and by digest. The `sqlx-offline` job installs
`sqlx-cli` through the same action, which falls back to `cargo-binstall` because
`sqlx-cli` is not in its own tool list. `sqlx-cli` carries the
`sqlx` crate's version, because the CLI writes the query metadata the crate's
macros read.
The performance gate installs `ferrohealth-perf` from crates.io at its exact
version (`cargo install --locked`), as every FerroHEALTH product does. 0.9.0
judges an A/B pair steady on the head's drift over the base's. It measures up
to two more pairs in place of one that cannot be judged. Under a plan that
names no `max_lag_ms`, as `perf/plan.toml` does not, it bounds the
generator's lag at half the interval between two arrivals, 25 ms at the
plan's 20 a second. A runner whose speed moves under both arms then no longer
ends an attempt with exit 2 (FerroHEALTH/FerroSYS#357, #358; #1885).
0.29.0 starts the arm that follows in a pair partway through the plan's
cycle, so the order of the arms no longer biases a pair's latencies, and
counts a latency quantile breached in a pair only when the two arms' 95 %
intervals do not overlap (FerroHEALTH/FerroSYS#611 and FerroHEALTH/FerroSYS#522; #2721).

| Item | Pin | Repeated in |
|---|---|---|
| `zizmor` | 1.33.1 | `.github/workflows/ci.yml` |
| `actionlint` | 1.7.12 | `.github/workflows/ci.yml` |
| `shellcheck` | 0.12.0 | `.github/workflows/ci.yml` |
| `hadolint` | 2.16.1 | `.github/workflows/ci.yml` |
| `cargo-deny` | 0.22.3 | `.github/workflows/ci.yml` (the `cargo-deny` job; the newest version the manifest of its pinned `taiki-e/install-action` lists, installed with `fallback: none`) |
| `sqlx-cli` | 0.9.0 | `.github/workflows/ci.yml` (the `sqlx-offline` job) |
| `cargo-semver-checks` | 0.52.0 | read by `scripts/checks/semver.sh --pin` for the `crate-version-guard` job of `.github/workflows/ci.yml` and the `plan` job of `.github/workflows/release.yml` |
| `ferrohealth-perf` | 0.29.0 | `.github/workflows/perf.yml` (`FERROHEALTH_PERF_VERSION`, the performance gate) |

The clone detector of `scripts/checks/duplication.sh` (#1359) also runs on a
developer machine, so its pins live here and the guard reads them from this
table: the release, the official image of that release by digest, and the
sha256 of each release archive `scripts/checks/duplication.sh --install`
fetches into `target/tools/` for a machine with neither the binary on `PATH`
nor docker or podman. The guard refuses a binary that answers another
version. Bumping jscpd moves every row together, plus a fresh `--update` of
the count when the new release counts differently.

| Tool | Pin | Read by |
|---|---|---|
| `jscpd` | `5.4.2` (release v5.4.2 of github.com/kucherenko/jscpd, 2026-10-20) | `scripts/checks/duplication.sh` |
| `jscpd image` | `ghcr.io/kucherenko/jscpd:5.4.2@sha256:112bc771493f25ec412ebf61bef738dc1fbe80d3793090e6a5eeac827ef0ee79` | `scripts/checks/duplication.sh` (docker, podman) |
| `jscpd darwin-arm64` | `b51d22d7c7610d27d8fd022577021ff3266a10f13295a2e545a8b8e126133a88` (`jscpd-darwin-arm64.tar.gz`) | `scripts/checks/duplication.sh --install` |
| `jscpd darwin-x64` | `ae8d24aba2719df7682b1bb2c5021ab096116b8240c45fdae88654fc1ff36b17` (`jscpd-darwin-x64.tar.gz`) | `scripts/checks/duplication.sh --install` |
| `jscpd linux-x64` | `5f18a6b70b4210782fc3c401c780ba994a2777249cd44d97d6fa460f6fff4570` (`jscpd-linux-x64-musl.tar.gz`) | `scripts/checks/duplication.sh --install` |
| `jscpd linux-arm64` | `3635d652ae08ae10bfbc6821bfa8ac14080101f317fb5f45f4b590d5d32b9339` (`jscpd-linux-arm64-musl.tar.gz`) | `scripts/checks/duplication.sh --install` |

Keep the locally installed versions on these numbers, so a finding costs a
local run rather than a CI round trip (`.claude/rules/ci-cd.md`).

## Release tool pins

The release lane builds and describes every published artifact with three more
tools, each fetched by the same digest-pinned `taiki-e/install-action`, which
verifies the upstream release checksum. They decide what a consumer can prove
about a binary, so a floating version here would change the contents of a
release without a reviewed change (`docs/release.md`).

| Item | Pin | Repeated in |
|---|---|---|
| `cargo-auditable` | 0.7.5 | `.github/workflows/release-build.yml`, `.github/workflows/release-console.yml` |
| `cargo-cyclonedx` | 0.5.9 | `.github/workflows/release-build.yml` |
| `cargo-fuzz` | 0.13.2 | `.github/workflows/fuzz.yml` (the fuzz lane, the one nightly-toolchain job, through `cargo install --locked` from crates.io, since install-action has no cargo-fuzz manifest; #155) |
| `syft` | 1.51.1 | `.github/workflows/release-build.yml`, `.github/workflows/release-image.yml`, `.github/workflows/release-console.yml` |
| `trivy` | 0.77.0 | `.github/workflows/release.yml` (the vulnerability record), `.github/workflows/scan-and-tag.yml`, `.github/workflows/image-scan.yml` |

`scripts/checks/versions.sh` reads every `tool:` line of the two release
workflows back against these rows, so a bump moves one row and the workflows
follow it. `trivy` is installed by `scripts/release/install-trivy.sh` at
the version each workflow's `TRIVY_VERSION` names, from the GitHub release
tarball `trivy_<version>_Linux-64bit.tar.gz` checked against the sha256 the
script pins for that version (#1478); `versions.sh` reads each
`TRIVY_VERSION` back against its row and fails when the script pins no
sha256 for it. A bump adds the version's row to the script, read from the
release's `trivy_<version>_checksums.txt`.

## The console's stack

The operator console (`app/ferrobridge-console`) is a Laravel for Rust app
with Inertia and React, drawn with FerroUI's `@ferrohealth/ui`, pinned
exactly and moved in lockstep with every FerroHEALTH console on each release
(`.claude/rules/console-ui.md`). `npm ci` installs what `package-lock.json`
locks; the rows below are the pins a person moves by hand. Playwright's
browser is the Chromium build its locked release names, installed in the
`console` job of `ci.yml`.

| Item | Pin | Repeated in |
|---|---|---|
| Laravel for Rust (`laravel-rust`) | `=0.6.0` | the root `Cargo.toml` `[workspace.dependencies]` |
| FerroUI (`@ferrohealth/ui`) | `0.36.3` | `app/ferrobridge-console/package.json` |
| Node.js | `26.15.0` | `app/ferrobridge-console/.node-version` |
| Playwright | `1.66.1` | `app/ferrobridge-console/package.json` |

`scripts/checks/versions.sh` reads each pin back from the files its row
names.

## GitHub Actions pins

Every `uses:` in `.github/workflows/**` is pinned to a full commit SHA with a
trailing `# vX.Y.Z` comment (`.claude/rules/ci-cd.md`). Dependabot bumps them,
and zizmor checks the form (#16).

## Family scripts

Scripts another FerroHEALTH repository owns, vendored here verbatim
(FerroHEALTH/FerroSYS#584). A row pins a copy to its master: the repository
that holds the master at the same path, the master commit, and the sha256 of
the file there; a path ending in `/` pins every file of that directory
through one digest. CI runs `scripts/checks/family-scripts.sh --check`,
which fails when a copy's sha256 differs from its pin, and
`scripts/checks/pin-freshness.sh` reports a pin behind its master's newest
commit as stale. Never fix a copy in place: fix the master, then run
`scripts/checks/family-scripts.sh` to re-vendor every pinned copy and move
its pin.

| Script | Master | Pin |
|---|---|---|
| `scripts/checks/badge-logos/` | `FerroHEALTH/FerroSMART` | commit `0203d3fa8ac33fca5d1e3874550cfd2d22480ae1`, sha256 `2043758345e2057796c3b91ee351fa6aa57d6712fbe6b0c1927e0802a85cf919` |
| `scripts/checks/family-scripts.sh` | `FerroHEALTH/FerroSYS` | commit `99904d7ee58189b9ebe5125e692ceb75fc64eb26`, sha256 `8afedc093f3d50f1c1a63b3f9bf00d90b9da3d2b6034014ce39200ebc160cae2` |
