<!-- This file describes vendored third-party material; the bytes beside it
     keep their upstream licence, not the licence of this repository. -->

# Provenance: the HL7 FHIR to OMOP Implementation Guide 2.0.0

Vendored by `scripts/vendor/fhir-omop-ig.sh`, each artefact pinned by its
URL and the sha256 of its bytes. Never edit a file here: change the pins in
the script and the pin-set digest in docs/VERSIONS.md, and re-run the script.

- Pin-set digest (sha256 over the sorted `mode  file  url  sha256` lines of
  the pins): `8d9304384629f4542b3298cb52543cdcfa77feedf49f11b6e2e8302a87b426c0`
- Fetched: 2026-12-21, with the User-Agent `ferrobridge-vendor (scripts/vendor)`
- Artefacts: 55 committed, 0 cache only, 0 needing
  manual retrieval
- Files in this directory: 55 besides this one, each verbatim as the
  publisher serves it
- Tree digest (sha256 over the sorted per-file `sha256  path` listing,
  `PROVENANCE.md` excluded): `80ce697fd3854ff798af52867162f597c62fa9321ce7cf765d61728ee85f0a99`
- Read by: FerroHEALTH/FerroBRIDGE#2908 (the FHIR to OMOP route, docs/architecture.md section 5.6)

The FHIR R4 maps of the HL7 FHIR to OMOP Implementation Guide 2.0.0
(`hl7.fhir.uv.omop`, STU 1), each the `.fml` source of the guide's
repository at the commit its `2.0.0` tag names (`ce85f35cac2f5434cb978f9d7e1b6492eb566184`); the
logical models of the OMOP CDM v5.4 tables and the ConceptMaps the maps
translate through, as `https://hl7.org/fhir/uv/omop/2.0.0` serves them; and the guide's
ImplementationGuide resource and `sushi-config.yaml`, which both state
CC0-1.0. Every file is committed under CC0-1.0.

## Artefacts

### `sushi-config.yaml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/sushi-config.yaml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `48f35d3243ae0b1aa8bb0751d992ad98442908169612bbfeab8cb9228c734f8b`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ImplementationGuide-hl7.fhir.uv.omop.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ImplementationGuide-hl7.fhir.uv.omop.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `b7824397b4fc44cea11b1d2285e7d8769a3c0eca3f22dc0bfdec882f3ad9e294`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `AllergyV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/AllergyV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `6ab3a6ce5daad52d35f078ec4259b6cbd6f553b6ec4a6d56f270c19e1ba2a96c`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `BloodPressureVitalSignsMapV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/BloodPressureVitalSignsMapV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `e67249ee49158587ba4743827bb0f3402a28fbdb7d6dbd840badf7c3264c7ac0`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConditionMapV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/ConditionMapV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `4fc46a6fcd5e3810396699fcede6766952596c2c49c330dfecbc07b6e438dee8`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `EncounterVisitV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/EncounterVisitV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `9c29606ebb735c68e00fe5d7d3e870bca7a3c01c85b9cfdd48ef36b405f95ee4`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ImmunizationMapV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/ImmunizationMapV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `ca92350eb37a31c6b35fa739a86bf7ae1c58b559544247020f52afbd2f2b7c51`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `MeasurementV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/MeasurementV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `71f785d3e4e3a062ca8aa5ab96ebbc08c6df176b51249480bb81c0d601c01a1f`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ObservationV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/ObservationV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `e67f7a981af6e57c4ea7212af67556576677f461438a0422f699466bc288bff8`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `PersonMapV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/PersonMapV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `2a44c8cc91bc821eeeee607f908d53cce51a5a93c7edbe8d502d182851ff9c83`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ProcedureV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/ProcedureV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `e1255973a5169b4ed7c24032004201fcceaace40bbadd5af4c5db600f7b4d591`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `RecordSetMapV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/RecordSetMapV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `91c685daa4c8bd68fc6c4e3b4eefed34df3f384786e3e2d1053295d30f4969f8`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `SimpleVitalSignsMapV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/SimpleVitalSignsMapV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `2e01effc7dcb04103e5891648a0ba4e66095ad80e76a3c947611f53b72fc3d23`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `medicationV4.fml` (committed)

- Source: <https://raw.githubusercontent.com/HL7/fhir-omop-ig/ce85f35cac2f5434cb978f9d7e1b6492eb566184/input/maps/medicationV4.fml>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `98f30a74e6bfc43b078f6d91da82f5e9752e913fd4eae60914d6b3a67dd31132`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-CareSite.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-CareSite.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `50948f9935116d672e2f9bbe430f0b81bb9d7db79212e9f86f8f7abb6d824c33`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-ConditionEra.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-ConditionEra.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `19dbee267d8d7a23d4c9c08ebe0635af5b52f592d8a84e9ad3f12e8220777fa9`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-ConditionOccurrence.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-ConditionOccurrence.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `fbfa82cff8a04db526dd46160fd7228a4d4af3bc65670e805ee96527b64b5b11`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Cost.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Cost.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `97e6d7e78f436fce19de7817cd715f74c6eaafd9164ad8a532897d9701ed3ce2`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Death.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Death.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `bb345f3f011b8b287555ad15a03a41c10575a6b0e0a8e86067603fcba70fa637`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-DeviceExposure.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-DeviceExposure.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `d841ab50e27fd0c52d9562b35db833e66b06006ce4ff146427d2307f29fefeb3`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-DoseEra.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-DoseEra.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `2a3307f46ac3a2c9ce88262d6c4678c28490816b56b7940389f8d5713ee98486`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-DrugEra.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-DrugEra.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `e96b41393961a96bc9e660de7c1a5d385a6d3111170c8fc3bc639f2fd97fe0ea`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-DrugExposure.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-DrugExposure.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `7495c3315c60c6f56d834858a65fba1571d440de93e4b5e8b3095b193d96c793`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Episode.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Episode.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `0ac3a4ecf9fe47fcfd78dd3b2d81e697489733260746d2e7a18abbdfff2ac1f1`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-EpisodeEvent.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-EpisodeEvent.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `874375e3c445c15067dcba56339f5c252740aadc8a3e7dc654147e716fa1391b`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-FactRelationship.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-FactRelationship.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `5e406365a9478a10cab14f00cbea692fbe9adc1d4c30564f49422cee4fa37f55`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Location.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Location.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `33408f22ca3b5f735dfd91835a10f624657201c86ad0ae816d5914a504feb80e`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Measurement.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Measurement.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `0f21a9174cb3da4d93f0cf860452415701af41a66f8114fc9f208258d31e4bc8`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Note.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Note.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `487d0725fb5d03188e45532f59fd4e20591fc65dd542b8b4dd24fa0e2d1018f6`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-NoteNLP.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-NoteNLP.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `2743872d0989a10b1326b98f100d9c8bd53519f3eafbb64a44dea116fa547c01`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Observation.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Observation.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `4c9cb488c4e259a9715fe8e7ef793805d9d9b2ee84d1f60465127801476d4495`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-ObservationPeriod.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-ObservationPeriod.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `fa665c51484eb9743cb3530ff8bd24397c494de4aa0411f411bfaa8df6f80992`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-PayerPlanPeriod.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-PayerPlanPeriod.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `1a280ff8f2fbc2ff77d6c77caed565201fa5160d7558866ee8323655133b54d8`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Person.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Person.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `dd456620b7b1a8ba7d454b97d558b68f4598ec67397ef513ecc82e3d121ffe82`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-ProcedureOccurrence.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-ProcedureOccurrence.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `d345fdd2fc64628800685953e7995af5418e2009c1c805728454a054a209899d`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Provider.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Provider.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `1e938cd37f8075079610cf0b68b173b0f7f7d2b046f1fdb25667061920e47acc`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-RecordSet.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-RecordSet.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `f14ce79d6a4b61608505feb56a937e445a4c478d86a929add670aa1611a9c986`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-Specimen.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-Specimen.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `519379757aae8b05df28648ab08c4290b3c293be7dde71ca3270e07dcc50e741`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-VisitDetail.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-VisitDetail.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `84b7c1fb6ce586d367cc2b401a3a3aea0994da4e83afee5cfd763132022be811`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `StructureDefinition-VisitOccurrence.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/StructureDefinition-VisitOccurrence.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `3a7a1f8a5d12004402e0a9de789c96384f9337f73b587ab0f94332f05c2d4759`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-AllergySubstanceType.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-AllergySubstanceType.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `92e5c026892852f54fd77408a2ec19b43810481ec8133e94688f70266c9ebbb6`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-AllergyType.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-AllergyType.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `5f9982cd73bf09b179055eb0e33726390d9e6062eddc94bff6cef2a3732a1b7f`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-BloodPressureCodes.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-BloodPressureCodes.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `c2d10b4719a38642c370588ad43ee9d1048df5a37877ca24d86db1996c6a60ac`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-ConditionConcepts.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-ConditionConcepts.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `fa578d76e75626077a6188195e06c57863f6ee3ea7290d3e395aef7c1aa6d3a9`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-ConditionStatusConcepts.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-ConditionStatusConcepts.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `af0f7ea269b7c7a4f93e4ce6f00056a487c292fe2524f7ffb3f5f9d4da6bf2ae`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-EncounterAdmitSource.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-EncounterAdmitSource.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `5e647493d425408d6517d60fb4a695f78efd0495f133a87d68d75dc273e50e5b`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-EncounterClass.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-EncounterClass.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `18c01c8f81c83fccd8e49ca68876c5209b589ef8da074fa76b3b92b7ebf2458b`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-EncounterDischargeDisposition.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-EncounterDischargeDisposition.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `e4ae6ab26d608735484529d67216e45bff06c47adbd8c8744510088297355eaa`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-GenderClass.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-GenderClass.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `8dc4f2dac50729383b026e3e7d6c33fddaeaf8545e3d894ff45b81c4958ad92e`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-ImmunizationRoute.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-ImmunizationRoute.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `04ea22edfa7656e0fa8cb0a860f3925c694dc04d98f295fc725ea6708b83d4ee`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-ImmunizationSource.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-ImmunizationSource.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `73792842be6c7043ba773aa81911f64fb11b668ac9181db99d13ad90f5f97029`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-ImmunizationVaccine.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-ImmunizationVaccine.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `0a27cd252741c7ad66621da46118477fb082f778c945f18b0692fb5f1be30a9c`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-IntoleranceType.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-IntoleranceType.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `f67e6781373bfec3dd864a18ea544b0b40a505f36f322362958d1b0b635cd2cd`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-ProcedureType.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-ProcedureType.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `ad8e89e39fa4e2d427369e9e8de67f0b9f74721c59e263a52e551df249708757`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it

### `ConceptMap-VitalSignsCodes.json` (committed)

- Source: <https://hl7.org/fhir/uv/omop/2.0.0/ConceptMap-VitalSignsCodes.json>
- Version: hl7.fhir.uv.omop 2.0.0
- sha256: `99477bf5095e9266f63aadcbab2c0033e321d4e2110e66faf134fa40e7525551`
- Licence: CC0-1.0, the `license` of the guide's ImplementationGuide resource and of the `sushi-config.yaml` that builds it
