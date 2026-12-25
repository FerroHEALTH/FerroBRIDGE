// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR to OMOP conformance cases: synthetic FHIR R4 inputs for each R4
//! map of the HL7 FHIR to OMOP guide 2.0.0 (`docs/specs/fhir-omop-ig/`,
//! `docs/architecture.md` §5.6).
//!
//! The guide's package holds no example instance (#2917), so every case under
//! `cases/<map name>/` is invented for these tests, and `cases/unmapped/`
//! holds resources no map reads. A case claims the input profile its map's
//! `uses ... as source` line names, an International Patient Access 1.1.0
//! profile or the R4 resource itself, and validates against it with the
//! bridge's validator over the IPA package closure that
//! `scripts/vendor/profile-packages.sh` fetches.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::error::Error;
use std::path::Path;
use std::path::PathBuf;

use ferrobridge_server::etl::fhir_omop::guide::{Guide, GuideError};
use ferrobridge_server::structuremap::engine::vocabulary::Systems;
use ferrobridge_validator::set::PackageSet;
use ferrobridge_validator::validate::Validator;
use fhir_types::codec::Value;

mod bounded;
mod database;
mod input;
mod load;
mod priority;
mod quality;
mod refused;
mod route;
mod screen;
mod suite;
mod systems;
mod values;

/// The IPA package and its declared dependencies, by directory under
/// `docs/specs/fhir-packages/` (`hl7.fhir.uv.ipa` 1.1.0 `package.json`).
const IPA_CLOSURE: [&str; 4] = [
    "hl7.fhir.uv.ipa#1.1.0",
    "hl7.terminology.r4#6.2.0",
    "hl7.fhir.uv.extensions.r4#5.2.0",
    "hl7.fhir.uv.smart-app-launch#2.0.0",
];

/// The directory a case reaching no map of the guide sits in.
const UNMAPPED: &str = "unmapped";

/// The canonical base of the R4 resource definitions.
const R4_BASE: &str = "http://hl7.org/fhir/StructureDefinition/";

/// Loads the guide at `directory`, reading the code systems of the cases as
/// a site states them in `[etl.code_systems]`.
fn reading(directory: &Path) -> Result<Guide, GuideError> {
    let stated = [
        ("http://snomed.info/sct", "SNOMED"),
        ("http://loinc.org", "LOINC"),
        ("http://www.nlm.nih.gov/research/umls/rxnorm", "RxNorm"),
        ("http://hl7.org/fhir/sid/cvx", "CVX"),
        ("http://unitsofmeasure.org", "UCUM"),
        ("http://hl7.org/fhir/sid/icd-10", "ICD10"),
        ("http://hl7.org/fhir/sid/icd-10-cm", "ICD10CM"),
        ("http://hl7.org/fhir/sid/icd-9-cm", "ICD9CM"),
        ("http://hl7.org/fhir/sid/icd-9-cm", "ICD9Proc"),
    ]
    .into_iter()
    .fold(Systems::default(), |systems, (system, vocabulary)| {
        systems.with(system, vocabulary)
    })
    .without("http://hl7.org/fhir/sid/icd-10-nl");
    Ok(Guide::load(directory)?.reading(stated))
}

/// The workspace root.
fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The directory of the cases.
fn cases() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/it/fhir_omop/cases")
}

/// The IPA package closure with R4 core, `None` when the packages are not
/// fetched outside CI.
#[expect(
    clippy::disallowed_methods,
    reason = "a test-run switch is an environment variable of the test runner, which is no configuration"
)]
fn ipa_set() -> Result<Option<PackageSet>, Box<dyn Error>> {
    let root = workspace().join("docs/specs/fhir-packages");
    let mut paths = vec![workspace().join("tools/fhir-codegen/vendor/hl7.fhir.r4.core")];
    for name in IPA_CLOSURE {
        let path = root.join(name);
        if !path.join("package/package.json").is_file() {
            if std::env::var("CI").is_ok_and(|value| value == "true") {
                return Err(format!(
                    "{name} is not fetched under CI; run scripts/vendor/profile-packages.sh"
                )
                .into());
            }
            return Ok(None);
        }
        paths.push(path);
    }
    Ok(Some(PackageSet::load(paths)?))
}

/// One R4 map of the guide: its `name` and the canonical of its source.
struct GuideMap {
    name: String,
    source: String,
}

/// Reads the `name` metadata and the `uses ... as source` canonical of every
/// `*V4.fml` map of the vendored guide (FHIR R5 §7.8.0.3).
fn guide_maps() -> Result<Vec<GuideMap>, Box<dyn Error>> {
    let mut maps = Vec::new();
    for entry in std::fs::read_dir(workspace().join("docs/specs/fhir-omop-ig"))? {
        let path = entry?.path();
        let is_map = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with("V4.fml"));
        if !is_map {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let name = text
            .lines()
            .find_map(|line| line.strip_prefix("/// name = '"))
            .and_then(|rest| rest.strip_suffix('\''))
            .ok_or_else(|| format!("{} names no map", path.display()))?;
        let source = text
            .lines()
            .filter(|line| line.starts_with("uses \"") && line.trim_end().ends_with("as source"))
            .find_map(|line| line.split('"').nth(1))
            .ok_or_else(|| format!("{} uses no source", path.display()))?;
        maps.push(GuideMap {
            name: name.to_owned(),
            source: source.to_owned(),
        });
    }
    maps.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(maps)
}

/// Every case: the directory it sits in and the resource, by file name.
#[expect(
    clippy::disallowed_types,
    reason = "the cases are FHIR JSON read at the test seam"
)]
fn read_cases() -> Result<BTreeMap<(String, String), serde_json::Value>, Box<dyn Error>> {
    let mut found = BTreeMap::new();
    for directory in std::fs::read_dir(cases())? {
        let directory = directory?.path();
        let group = file_name(&directory)?;
        for file in std::fs::read_dir(&directory)? {
            let file = file?.path();
            let resource = serde_json::from_slice(&std::fs::read(&file)?)?;
            found.insert((group.clone(), file_name(&file)?), resource);
        }
    }
    Ok(found)
}

/// The last component of `path`.
fn file_name(path: &Path) -> Result<String, Box<dyn Error>> {
    Ok(path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("{} has no name", path.display()))?
        .to_owned())
}

/// The profile `resource` claims, or the R4 definition of its type.
#[expect(
    clippy::disallowed_types,
    reason = "the cases are FHIR JSON read at the test seam"
)]
fn claimed(resource: &serde_json::Value) -> Result<String, Box<dyn Error>> {
    if let Some(profile) = resource["meta"]["profile"][0].as_str() {
        return Ok(profile.to_owned());
    }
    let kind = resource["resourceType"]
        .as_str()
        .ok_or("a resource with a type")?;
    Ok(format!("{R4_BASE}{kind}"))
}

/// The resources of a case: a Bundle and each of its entries, or the resource
/// itself.
#[expect(
    clippy::disallowed_types,
    reason = "the cases are FHIR JSON read at the test seam"
)]
fn resources(resource: &serde_json::Value) -> Vec<&serde_json::Value> {
    match resource["entry"].as_array() {
        Some(entries) if resource["resourceType"] == "Bundle" => std::iter::once(resource)
            .chain(entries.iter().map(|entry| &entry["resource"]))
            .collect(),
        _ => vec![resource],
    }
}

#[test]
fn every_r4_map_of_the_guide_has_a_case_and_no_case_names_another_map() -> Result<(), Box<dyn Error>>
{
    let maps = guide_maps()?;
    assert_eq!(12, maps.len(), "the guide publishes 12 R4 maps");
    let directories: BTreeSet<String> = read_cases()?.into_keys().map(|key| key.0).collect();
    let mut expected: BTreeSet<String> = maps.into_iter().map(|map| map.name).collect();
    expected.insert(UNMAPPED.to_owned());
    assert_eq!(expected, directories);
    Ok(())
}

#[test]
fn every_case_claims_the_source_its_map_uses() -> Result<(), Box<dyn Error>> {
    let sources: BTreeMap<String, String> = guide_maps()?
        .into_iter()
        .map(|map| (map.name, map.source))
        .collect();
    for ((group, file), resource) in read_cases()? {
        let Some(source) = sources.get(&group) else {
            continue;
        };
        assert_eq!(*source, claimed(&resource)?, "{group}/{file}");
    }
    Ok(())
}

#[test]
fn every_case_conforms_to_the_profile_it_claims() -> Result<(), Box<dyn Error>> {
    let Some(set) = ipa_set()? else {
        return Ok(());
    };
    let validator = Validator::new(&set);
    let mut checked = 0_usize;
    for ((group, file), case) in read_cases()? {
        for resource in resources(&case) {
            let profile = claimed(resource)?;
            let instance: Value = serde_json::from_str(&serde_json::to_string(resource)?)?;
            let report = validator.validate_against(&instance, &profile)?;
            assert!(
                report.is_valid(),
                "{group}/{file} against {profile}: {:#?}",
                report.issues()
            );
            checked += 1;
        }
    }
    assert_eq!(113, checked, "every case and every entry of a Bundle case");
    Ok(())
}
