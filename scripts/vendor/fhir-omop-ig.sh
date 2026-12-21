#!/usr/bin/env bash
# SPDX-FileCopyrightText: Cadasto B.V.
# SPDX-License-Identifier: BUSL-1.1
# scripts/vendor/fhir-omop-ig.sh
#
# Vendors the HL7 FHIR to OMOP Implementation Guide 2.0.0
# (hl7.fhir.uv.omop, STU 1) into docs/specs/fhir-omop-ig/: the twelve FHIR R4
# maps in the FHIR Mapping Language, the logical models of the OMOP CDM v5.4
# tables the maps write, the ConceptMaps the maps translate through, and the
# guide's ImplementationGuide resource with its licence.
#
# The maps are the `.fml` sources of the guide's repository at the commit
# its 2.0.0 tag names; the published guide serves them only as rendered
# StructureMaps. The rest is each resource's JSON as the published guide
# serves it. Each artefact is pinned by its URL and the sha256 of its bytes
# (scripts/vendor/lib/pinned.sh); the docs/VERSIONS.md row carries the
# pin-set digest.
#
# Usage:
#   scripts/vendor/fhir-omop-ig.sh
#
# Requires: curl, shasum, awk.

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

read_by="FerroHEALTH/FerroBRIDGE#2908 (the FHIR to OMOP route, docs/architecture.md section 5.6)"

version="hl7.fhir.uv.omop 2.0.0"
site=https://hl7.org/fhir/uv/omop/2.0.0
tag_commit=ce85f35cac2f5434cb978f9d7e1b6492eb566184
repo="https://raw.githubusercontent.com/HL7/fhir-omop-ig/$tag_commit"
cc0="CC0-1.0, the \`license\` of the guide's ImplementationGuide resource and of the \`sushi-config.yaml\` that builds it"

# pin_map FILE SHA256: a map's source from the repository at the tag.
pin_map() {
  pin commit "$1" "$version" "$repo/input/maps/$1" "$2" "$cc0"
}

# pin_site FILE SHA256: a resource as the published guide serves it.
pin_site() {
  pin commit "$1" "$version" "$site/$1" "$2" "$cc0"
}

pin commit sushi-config.yaml "$version" "$repo/sushi-config.yaml" 48f35d3243ae0b1aa8bb0751d992ad98442908169612bbfeab8cb9228c734f8b "$cc0"
pin_site ImplementationGuide-hl7.fhir.uv.omop.json b7824397b4fc44cea11b1d2285e7d8769a3c0eca3f22dc0bfdec882f3ad9e294

pin_map AllergyV4.fml 6ab3a6ce5daad52d35f078ec4259b6cbd6f553b6ec4a6d56f270c19e1ba2a96c
pin_map BloodPressureVitalSignsMapV4.fml e67249ee49158587ba4743827bb0f3402a28fbdb7d6dbd840badf7c3264c7ac0
pin_map ConditionMapV4.fml 4fc46a6fcd5e3810396699fcede6766952596c2c49c330dfecbc07b6e438dee8
pin_map EncounterVisitV4.fml 9c29606ebb735c68e00fe5d7d3e870bca7a3c01c85b9cfdd48ef36b405f95ee4
pin_map ImmunizationMapV4.fml ca92350eb37a31c6b35fa739a86bf7ae1c58b559544247020f52afbd2f2b7c51
pin_map MeasurementV4.fml 71f785d3e4e3a062ca8aa5ab96ebbc08c6df176b51249480bb81c0d601c01a1f
pin_map ObservationV4.fml e67f7a981af6e57c4ea7212af67556576677f461438a0422f699466bc288bff8
pin_map PersonMapV4.fml 2a44c8cc91bc821eeeee607f908d53cce51a5a93c7edbe8d502d182851ff9c83
pin_map ProcedureV4.fml e1255973a5169b4ed7c24032004201fcceaace40bbadd5af4c5db600f7b4d591
pin_map RecordSetMapV4.fml 91c685daa4c8bd68fc6c4e3b4eefed34df3f384786e3e2d1053295d30f4969f8
pin_map SimpleVitalSignsMapV4.fml 2e01effc7dcb04103e5891648a0ba4e66095ad80e76a3c947611f53b72fc3d23
pin_map medicationV4.fml 98f30a74e6bfc43b078f6d91da82f5e9752e913fd4eae60914d6b3a67dd31132

pin_site StructureDefinition-CareSite.json 50948f9935116d672e2f9bbe430f0b81bb9d7db79212e9f86f8f7abb6d824c33
pin_site StructureDefinition-ConditionEra.json 19dbee267d8d7a23d4c9c08ebe0635af5b52f592d8a84e9ad3f12e8220777fa9
pin_site StructureDefinition-ConditionOccurrence.json fbfa82cff8a04db526dd46160fd7228a4d4af3bc65670e805ee96527b64b5b11
pin_site StructureDefinition-Cost.json 97e6d7e78f436fce19de7817cd715f74c6eaafd9164ad8a532897d9701ed3ce2
pin_site StructureDefinition-Death.json bb345f3f011b8b287555ad15a03a41c10575a6b0e0a8e86067603fcba70fa637
pin_site StructureDefinition-DeviceExposure.json d841ab50e27fd0c52d9562b35db833e66b06006ce4ff146427d2307f29fefeb3
pin_site StructureDefinition-DoseEra.json 2a3307f46ac3a2c9ce88262d6c4678c28490816b56b7940389f8d5713ee98486
pin_site StructureDefinition-DrugEra.json e96b41393961a96bc9e660de7c1a5d385a6d3111170c8fc3bc639f2fd97fe0ea
pin_site StructureDefinition-DrugExposure.json 7495c3315c60c6f56d834858a65fba1571d440de93e4b5e8b3095b193d96c793
pin_site StructureDefinition-Episode.json 0ac3a4ecf9fe47fcfd78dd3b2d81e697489733260746d2e7a18abbdfff2ac1f1
pin_site StructureDefinition-EpisodeEvent.json 874375e3c445c15067dcba56339f5c252740aadc8a3e7dc654147e716fa1391b
pin_site StructureDefinition-FactRelationship.json 5e406365a9478a10cab14f00cbea692fbe9adc1d4c30564f49422cee4fa37f55
pin_site StructureDefinition-Location.json 33408f22ca3b5f735dfd91835a10f624657201c86ad0ae816d5914a504feb80e
pin_site StructureDefinition-Measurement.json 0f21a9174cb3da4d93f0cf860452415701af41a66f8114fc9f208258d31e4bc8
pin_site StructureDefinition-Note.json 487d0725fb5d03188e45532f59fd4e20591fc65dd542b8b4dd24fa0e2d1018f6
pin_site StructureDefinition-NoteNLP.json 2743872d0989a10b1326b98f100d9c8bd53519f3eafbb64a44dea116fa547c01
pin_site StructureDefinition-Observation.json 4c9cb488c4e259a9715fe8e7ef793805d9d9b2ee84d1f60465127801476d4495
pin_site StructureDefinition-ObservationPeriod.json fa665c51484eb9743cb3530ff8bd24397c494de4aa0411f411bfaa8df6f80992
pin_site StructureDefinition-PayerPlanPeriod.json 1a280ff8f2fbc2ff77d6c77caed565201fa5160d7558866ee8323655133b54d8
pin_site StructureDefinition-Person.json dd456620b7b1a8ba7d454b97d558b68f4598ec67397ef513ecc82e3d121ffe82
pin_site StructureDefinition-ProcedureOccurrence.json d345fdd2fc64628800685953e7995af5418e2009c1c805728454a054a209899d
pin_site StructureDefinition-Provider.json 1e938cd37f8075079610cf0b68b173b0f7f7d2b046f1fdb25667061920e47acc
pin_site StructureDefinition-RecordSet.json f14ce79d6a4b61608505feb56a937e445a4c478d86a929add670aa1611a9c986
pin_site StructureDefinition-Specimen.json 519379757aae8b05df28648ab08c4290b3c293be7dde71ca3270e07dcc50e741
pin_site StructureDefinition-VisitDetail.json 84b7c1fb6ce586d367cc2b401a3a3aea0994da4e83afee5cfd763132022be811
pin_site StructureDefinition-VisitOccurrence.json 3a7a1f8a5d12004402e0a9de789c96384f9337f73b587ab0f94332f05c2d4759

pin_site ConceptMap-AllergySubstanceType.json 92e5c026892852f54fd77408a2ec19b43810481ec8133e94688f70266c9ebbb6
pin_site ConceptMap-AllergyType.json 5f9982cd73bf09b179055eb0e33726390d9e6062eddc94bff6cef2a3732a1b7f
pin_site ConceptMap-BloodPressureCodes.json c2d10b4719a38642c370588ad43ee9d1048df5a37877ca24d86db1996c6a60ac
pin_site ConceptMap-ConditionConcepts.json fa578d76e75626077a6188195e06c57863f6ee3ea7290d3e395aef7c1aa6d3a9
pin_site ConceptMap-ConditionStatusConcepts.json af0f7ea269b7c7a4f93e4ce6f00056a487c292fe2524f7ffb3f5f9d4da6bf2ae
pin_site ConceptMap-EncounterAdmitSource.json 5e647493d425408d6517d60fb4a695f78efd0495f133a87d68d75dc273e50e5b
pin_site ConceptMap-EncounterClass.json 18c01c8f81c83fccd8e49ca68876c5209b589ef8da074fa76b3b92b7ebf2458b
pin_site ConceptMap-EncounterDischargeDisposition.json e4ae6ab26d608735484529d67216e45bff06c47adbd8c8744510088297355eaa
pin_site ConceptMap-GenderClass.json 8dc4f2dac50729383b026e3e7d6c33fddaeaf8545e3d894ff45b81c4958ad92e
pin_site ConceptMap-ImmunizationRoute.json 04ea22edfa7656e0fa8cb0a860f3925c694dc04d98f295fc725ea6708b83d4ee
pin_site ConceptMap-ImmunizationSource.json 73792842be6c7043ba773aa81911f64fb11b668ac9181db99d13ad90f5f97029
pin_site ConceptMap-ImmunizationVaccine.json 0a27cd252741c7ad66621da46118477fb082f778c945f18b0692fb5f1be30a9c
pin_site ConceptMap-IntoleranceType.json f67e6781373bfec3dd864a18ea544b0b40a505f36f322362958d1b0b635cd2cd
pin_site ConceptMap-ProcedureType.json ad8e89e39fa4e2d427369e9e8de67f0b9f74721c59e263a52e551df249708757
pin_site ConceptMap-VitalSignsCodes.json 99477bf5095e9266f63aadcbab2c0033e321d4e2110e66faf134fa40e7525551

pinned_corpus fhir-omop-ig "HL7 FHIR to OMOP Implementation Guide" \
  "the HL7 FHIR to OMOP Implementation Guide 2.0.0" \
  "The FHIR R4 maps of the HL7 FHIR to OMOP Implementation Guide 2.0.0
(\`hl7.fhir.uv.omop\`, STU 1), each the \`.fml\` source of the guide's
repository at the commit its \`2.0.0\` tag names (\`$tag_commit\`); the
logical models of the OMOP CDM v5.4 tables and the ConceptMaps the maps
translate through, as \`$site\` serves them; and the guide's
ImplementationGuide resource and \`sushi-config.yaml\`, which both state
CC0-1.0. Every file is committed under CC0-1.0." "" "$read_by"

say "done"
