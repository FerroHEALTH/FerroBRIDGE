// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `etl fhir` over the example documents of HL7 Europe Laboratory Report
//! 2.1.0 (vendored under `docs/specs/eu-hl7-laboratory/`, CC0-1.0) with the
//! shipped `laboratory` project of the `eehrxf` crate: the document's report
//! maps into a composition of `ferrobridge_laborbericht.v1.0.0` in the
//! language the document's Composition states, and in the configured
//! language when it states none.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::io::Read;
use std::path::Path;

use ferrobridge_server::config::MappingSettings;
use ferrobridge_server::etl::fhir::{self, FhirSide, InputResource, Outcome};
use ferrobridge_server::mappings;
use serde_json::Value;

/// The vendored HL7 Europe Laboratory Report package.
const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/specs/eu-hl7-laboratory/hl7.fhir.eu.laboratory-2.1.0.tgz"
);

/// The shipped laboratory project, its mappings and its template together.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/laboratory"
);

/// Returns the example Bundle `name` of the vendored package.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn example(name: &str) -> Result<Value, Box<dyn Error>> {
    let wanted = format!("package/examples/{name}");
    let mut archive =
        tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(PACKAGE)?));
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.path()?.to_string_lossy() == wanted {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            return Ok(serde_json::from_str(&text)?);
        }
    }
    Err(format!("the package carries no {wanted}").into())
}

/// Returns the `DiagnosticReport` of the document `bundle`, as the input
/// reader hands it to the run.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn report_of(bundle: &Value) -> Result<InputResource, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("bundle.json");
    std::fs::write(&path, bundle.to_string())?;
    fhir::read_input(&path)?
        .into_iter()
        .find(|input| {
            input.resource.get("resourceType").and_then(Value::as_str) == Some("DiagnosticReport")
        })
        .ok_or_else(|| "the document carries a DiagnosticReport".into())
}

/// Maps `input` through the shipped laboratory project with `language`
/// configured, and returns the composition's language or the refusal.
fn mapped_language(
    input: &InputResource,
    language: Option<&str>,
) -> Result<Result<String, String>, Box<dyn Error>> {
    mapped_language_in(input, language, Some("NL"))
}

/// Maps `input` through the shipped laboratory project with `language` and
/// `territory` configured, and returns the composition's language or the
/// refusal.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn mapped_language_in(
    input: &InputResource,
    language: Option<&str>,
    territory: Option<&str>,
) -> Result<Result<String, String>, Box<dyn Error>> {
    let programs = mappings::load(&MappingSettings {
        directory: Path::new(PROJECT).to_path_buf(),
        templates: Path::new(PROJECT).to_path_buf(),
    })?;
    let side = FhirSide {
        programs: &programs,
        device: "Device/ferrobridge-test",
        composer: "FHIRconnect",
        language,
        territory,
        now: "2026-10-01T09:00:00Z",
    };
    Ok(match fhir::composition_of(&side, input) {
        Outcome::Mapped {
            composition,
            template,
            ..
        } => {
            assert_eq!(
                "ferrobridge_laborbericht.v1.0.0",
                template.as_str(),
                "the report maps over the shipped template"
            );
            Ok(composition
                .pointer("/language/code_string")
                .and_then(Value::as_str)
                .ok_or("the composition carries a language")?
                .to_owned())
        }
        Outcome::Refused(reason) | Outcome::Unmapped(reason) => Err(reason),
    })
}

/// Returns the time of the laboratory result's event in `composition`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn event_time(composition: &Value) -> Option<&str> {
    composition
        .get("content")?
        .as_array()?
        .iter()
        .find(|entry| {
            entry.get("archetype_node_id").and_then(Value::as_str)
                == Some("openEHR-EHR-OBSERVATION.laboratory_test_result.v1")
        })?
        .pointer("/data/events/0/time/value")
        .and_then(Value::as_str)
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_report_stating_no_effective_time_takes_its_results() -> Result<(), Box<dyn Error>> {
    let mut bundle = example("Bundle-IT-CDA2FHIR-17e2cad1-c3e3-4901-adb1-c35a0b82b883.json")?;
    let report = report_of(&bundle)?;
    let programs = mappings::load(&MappingSettings {
        directory: Path::new(PROJECT).to_path_buf(),
        templates: Path::new(PROJECT).to_path_buf(),
    })?;
    let side = FhirSide {
        programs: &programs,
        device: "Device/ferrobridge-test",
        composer: "FHIRconnect",
        language: None,
        territory: Some("IT"),
        now: "2026-10-01T09:00:00Z",
    };
    let composition = match fhir::composition_of(&side, &report) {
        Outcome::Mapped { composition, .. } => composition,
        other => return Err(format!("the report maps: {other:?}").into()),
    };
    assert_eq!(
        Some("2022-03-30T11:24:26+01:00"),
        event_time(&composition),
        "the one result's effective time"
    );
    bundle["entry"]
        .as_array_mut()
        .and_then(|entries| {
            entries
                .iter_mut()
                .find(|entry| entry["resource"]["resourceType"] == "DiagnosticReport")
        })
        .ok_or("the document carries its report")?["resource"]["effectiveDateTime"] =
        Value::from("2022-03-29T08:00:00+01:00");
    let composition = match fhir::composition_of(&side, &report_of(&bundle)?) {
        Outcome::Mapped { composition, .. } => composition,
        other => return Err(format!("the report maps: {other:?}").into()),
    };
    assert_eq!(
        Some("2022-03-29T08:00:00+01:00"),
        event_time(&composition),
        "the report's own time wins"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_laboratory_report_takes_the_language_its_document_states() -> Result<(), Box<dyn Error>> {
    let mut bundle = example("Bundle-BundleLabResultReportPOC.json")?;
    let composition = bundle
        .pointer_mut("/entry/0/resource")
        .and_then(Value::as_object_mut)
        .ok_or("the document opens with its Composition")?;
    composition.insert(String::from("language"), Value::from("cs-CZ"));
    let report = report_of(&bundle)?;
    assert_eq!(Some("cs-CZ"), report.document_language().as_deref());
    assert_eq!(Ok(String::from("cs")), mapped_language(&report, None)?);
    assert_eq!(
        Ok(String::from("cs")),
        mapped_language(&report, Some("en"))?,
        "the document's language wins over the configured one"
    );
    Ok(())
}

#[test]
fn a_laboratory_report_whose_document_states_no_language_takes_the_configured_one()
-> Result<(), Box<dyn Error>> {
    let report = report_of(&example("Bundle-BundleLabResultReportPOC.json")?)?;
    assert_eq!(None, report.document_language());
    assert_eq!(
        Ok(String::from("en")),
        mapped_language(&report, Some("en"))?
    );
    let refused = mapped_language(&report, None)?.expect_err("no language is stated or configured");
    assert!(
        refused.contains("COMPOSITION.language is mandatory")
            && refused.contains("set [operations] composition_language"),
        "{refused}"
    );
    Ok(())
}

#[test]
fn a_laboratory_report_carries_the_results_and_specimens_its_document_holds()
-> Result<(), Box<dyn Error>> {
    let bundle = example("Bundle-SimpleChemistryResultReport.json")?;
    let entries = bundle["entry"]
        .as_array()
        .ok_or("the document has entries")?;
    let count = |kind: &str| {
        entries
            .iter()
            .filter(|entry| entry["resource"]["resourceType"] == kind)
            .count()
    };
    let (results, specimens) = (count("Observation"), count("Specimen"));
    assert!(results > 0 && specimens > 0, "the example holds both");
    let programs = mappings::load(&MappingSettings {
        directory: Path::new(PROJECT).to_path_buf(),
        templates: Path::new(PROJECT).to_path_buf(),
    })?;
    let side = FhirSide {
        programs: &programs,
        device: "Device/ferrobridge-test",
        composer: "FHIRconnect",
        language: Some("en"),
        territory: Some("NL"),
        now: "2026-10-01T09:00:00Z",
    };
    let (composition, warnings) = match fhir::composition_of(&side, &report_of(&bundle)?) {
        Outcome::Mapped {
            composition,
            warnings,
            ..
        } => (composition, warnings),
        other => return Err(format!("the report maps: {other:?}").into()),
    };
    let unresolved: Vec<String> = warnings
        .iter()
        .filter(|warning| {
            matches!(
                warning.loss(),
                fhirconnect::engine::outcome::Loss::Skipped {
                    reason: fhirconnect::engine::outcome::SkipReason::UnresolvedReference { .. },
                    ..
                }
            )
        })
        .map(ToString::to_string)
        .collect();
    assert!(
        unresolved.is_empty(),
        "every reference resolves: {unresolved:?}"
    );
    let text = composition.to_string();
    let held = |archetype: &str| {
        text.matches(&format!("\"archetype_node_id\":\"{archetype}\""))
            .count()
    };
    assert_eq!(
        results,
        held("openEHR-EHR-CLUSTER.laboratory_test_analyte.v1"),
        "one analyte per result"
    );
    assert!(
        held("openEHR-EHR-CLUSTER.specimen.v1") > 0,
        "the specimens are carried"
    );
    // HL7 Europe Laboratory Report 2.1.0: the report states no effective[x]
    // (0..1), so the event takes its results' (1..1).
    assert_eq!(
        Some("2023-03-27T11:24:26+01:00"),
        event_time(&composition),
        "{text}"
    );
    Ok(())
}

/// Maps the report of the vendored example document `name` through the
/// shipped laboratory project and returns the composition.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn report_composition(name: &str) -> Result<Value, Box<dyn Error>> {
    match map_report(&example(name)?)? {
        Outcome::Mapped { composition, .. } => Ok(composition),
        other => Err(format!("{name}: the report maps: {other:?}").into()),
    }
}

/// Maps the report of the document `bundle` through the shipped laboratory
/// project.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn map_report(bundle: &Value) -> Result<Outcome, Box<dyn Error>> {
    let programs = mappings::load(&MappingSettings {
        directory: Path::new(PROJECT).to_path_buf(),
        templates: Path::new(PROJECT).to_path_buf(),
    })?;
    let side = FhirSide {
        programs: &programs,
        device: "Device/ferrobridge-test",
        composer: "FHIRconnect",
        language: Some("en"),
        territory: Some("NL"),
        now: "2026-10-01T09:00:00Z",
    };
    Ok(fhir::composition_of(&side, &report_of(bundle)?))
}

/// The synthetic code system the tests code a text-only result name in.
const SYNTHETIC_CODES: &str = "http://example.org/fhir/CodeSystem/ferrobridge-synthetic";

/// Gives every Observation of `bundle` whose code is text alone a synthetic
/// coding of that text.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn code_every_text_only_name(bundle: &mut Value) -> Result<usize, Box<dyn Error>> {
    let mut coded = 0;
    for entry in bundle["entry"]
        .as_array_mut()
        .ok_or("the document has entries")?
    {
        let Some(code) = entry.pointer_mut("/resource/code") else {
            continue;
        };
        if entry_is_text_only(code) {
            let text = code["text"].clone();
            code["coding"] =
                serde_json::json!([{"system": SYNTHETIC_CODES, "code": text, "display": text}]);
            coded += 1;
        }
    }
    Ok(coded)
}

/// Whether the `CodeableConcept` `code` carries text and no coded concept.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn entry_is_text_only(code: &Value) -> bool {
    code["text"].is_string()
        && code["coding"]
            .as_array()
            .is_none_or(|codings| codings.iter().all(|coding| !coding["code"].is_string()))
}

/// Returns, per event of the laboratory result in `composition`, its test
/// name's code and its analytes' count.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn events_of(composition: &Value) -> Vec<(String, usize)> {
    let events = composition
        .get("content")
        .and_then(Value::as_array)
        .and_then(|content| content.first())
        .and_then(|observation| observation.pointer("/data/events"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    events
        .iter()
        .map(|event| {
            let items = event
                .pointer("/data/items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let name = items
                .iter()
                .find(|item| item["archetype_node_id"] == "at0005")
                .and_then(|item| item.pointer("/value/defining_code/code_string"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let analytes = items
                .iter()
                .filter(|item| {
                    item["archetype_node_id"] == "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1"
                })
                .count();
            (name, analytes)
        })
        .collect()
}

#[test]
fn a_panel_result_is_an_event_of_its_own_with_its_members_as_analytes() -> Result<(), Box<dyn Error>>
{
    // Laboratory Report 2.1.0 eu-lab-1: the report's one result is a panel
    // (hasMember, no value[x]) of five valued members.
    let composition = report_composition("Bundle-BundleHepatitisPanel.json")?;
    let events = events_of(&composition);
    assert_eq!(
        2,
        events.len(),
        "the report's event and the panel's: {events:?}"
    );
    assert_eq!(Some(0), events.first().map(|event| event.1), "{events:?}");
    assert_eq!(Some(5), events.get(1).map(|event| event.1), "{events:?}");
    let names: Vec<&str> = events.iter().map(|event| event.0.as_str()).collect();
    assert!(
        names.iter().all(|name| !name.is_empty()) && names.first() != names.get(1),
        "each event names its own test: {names:?}"
    );
    Ok(())
}

/// Runs `$tofhir` over `composition`, stamped with the version id a commit
/// gives it, through the shipped laboratory project.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn to_fhir(
    composition: &Value,
) -> Result<
    Result<
        fhirconnect::operations::contract::ToFhirResponse,
        fhirconnect::operations::error::OperationError,
    >,
    Box<dyn Error>,
> {
    let loaded = mappings::load(&MappingSettings {
        directory: Path::new(PROJECT).to_path_buf(),
        templates: Path::new(PROJECT).to_path_buf(),
    })?;
    // The report's context alone, since the document's Composition context
    // answers the same template.
    let mut programs = fhirconnect::operations::programs::ProgramSet::new();
    let opt = std::fs::read_to_string(Path::new(PROJECT).join("ferrobridge_laborbericht.opt"))?;
    programs.insert_template(openehr_mapping_core::index::WebTemplateIndex::build(
        &openehr_mapping_core::template::TemplateSource::opt14(&opt)?,
    )?);
    programs.insert_program(std::sync::Arc::clone(
        loaded
            .programs()
            .iter()
            .find(|program| program.context().as_str() == "ferrobridge_eu_laboratory.context")
            .ok_or("the report's context is loaded")?,
    ))?;
    let mut stamped = composition.clone();
    stamped["uid"] = serde_json::json!({
        "_type": "OBJECT_VERSION_ID",
        "value": "6f1c2a10-0000-4000-8000-000000000001::ferrobridge.test::1"
    });
    let request = fhirconnect::operations::contract::ToFhirRequest::new(
        fhirconnect::operations::contract::CompositionPayload::parse(&stamped.to_string())?,
    );
    let settings = fhirconnect::operations::run::Settings::new(
        "Device/ferrobridge-test",
        "2026-10-01T09:00:00Z",
    );
    Ok(fhirconnect::operations::run::to_fhir(
        &programs,
        &fhir_types::r4::schema::SCHEMAS,
        &fhirconnect::engine::seam::Seams::default(),
        &settings,
        &request,
    ))
}

#[test]
fn a_report_of_one_event_maps_back_and_one_with_panel_events_is_refused()
-> Result<(), Box<dyn Error>> {
    let single = report_composition("Bundle-SimpleChemistryResultReport.json")?;
    assert_eq!(1, events_of(&single).len());
    to_fhir(&single)?.map_err(|error| ferrohealth_server::run::chain(&error))?;
    // FHIRconnect selects an occurrence by content alone (basics/Conditions.adoc,
    // basics/path_operators.adoc), and the report's event and a panel's share
    // the template's shape, so no mapping says which one the report is.
    let paneled = report_composition("Bundle-BundleHepatitisPanel.json")?;
    let error = to_fhir(&paneled)?
        .err()
        .ok_or("the paneled report is refused")?;
    let fhirconnect::operations::error::OperationError::Mapping { ref source } = error else {
        return Err(format!("a mapping refusal: {error:?}").into());
    };
    assert!(
        matches!(
            **source,
            fhirconnect::engine::traverse::error::EngineError::SeveralForResource { count: 2, .. }
        ),
        "{source:?}"
    );
    Ok(())
}

#[test]
fn each_panel_is_an_event_and_its_members_own_members_stay_unread() -> Result<(), Box<dyn Error>> {
    // The culture and susceptibility report: two panels, whose isolates carry
    // a value and members of their own, one of them a susceptibility panel.
    // Its panel and member names are text alone, which the template's coded
    // test and analyte names cannot carry, so the test codes them first.
    let mut bundle = example("Bundle-BundleLabResultMicroCultureSusc.json")?;
    assert!(
        code_every_text_only_name(&mut bundle)? > 0,
        "the example names some by text"
    );
    let (composition, reads) = match map_report(&bundle)? {
        Outcome::Mapped {
            composition, reads, ..
        } => (composition, reads),
        other => return Err(format!("the report maps: {other:?}").into()),
    };
    let analytes: Vec<usize> = events_of(&composition)
        .iter()
        .map(|event| event.1)
        .collect();
    assert_eq!(
        vec![1, 3, 2],
        analytes,
        "the report's valued result, then each panel's valued members"
    );
    // A member's own members bind to its panel's event, which the template
    // gives no place for, so the run reads none of them and the ledger names
    // each one's elements unmapped.
    let nested: Vec<String> = members_of_members(&bundle);
    assert!(!nested.is_empty(), "the example nests panels");
    for member in &nested {
        assert!(
            reads
                .iter()
                .all(|read| read.resource() != Some(member.as_str())),
            "{member} is not read"
        );
    }
    Ok(())
}

/// Returns `Observation/<id>` of every member of a member of a panel in
/// `bundle`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn members_of_members(bundle: &Value) -> Vec<String> {
    let entries = bundle["entry"].as_array().cloned().unwrap_or_default();
    let find = |reference: &str| {
        entries
            .iter()
            .find(|entry| entry["fullUrl"] == reference)
            .map(|entry| entry["resource"].clone())
    };
    let members = |observation: &Value| -> Vec<Value> {
        observation["hasMember"]
            .as_array()
            .map(|listed| {
                listed
                    .iter()
                    .filter_map(|member| member["reference"].as_str().and_then(find))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut nested = Vec::new();
    for entry in &entries {
        for member in members(&entry["resource"]) {
            for inner in members(&member) {
                if let Some(id) = inner["id"].as_str() {
                    nested.push(format!("Observation/{id}"));
                }
            }
        }
    }
    nested.sort();
    nested.dedup();
    nested
}

#[test]
fn a_panel_named_by_text_alone_is_refused() -> Result<(), Box<dyn Error>> {
    // RM DV_CODED_TEXT.defining_code is mandatory, and the template's test
    // name items[at0005] admits DV_CODED_TEXT alone.
    let outcome = map_report(&example("Bundle-BundleLabResultMicroCultureSusc.json")?)?;
    let Outcome::Refused(reason) = outcome else {
        return Err(format!("the report is refused: {outcome:?}").into());
    };
    assert!(reason.contains("defining_code"), "{reason}");
    Ok(())
}

/// Returns the `DV_QUANTITY` of `composition` whose magnitude is `magnitude`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn quantity_of(composition: &Value, magnitude: f64) -> Option<Value> {
    match composition {
        Value::Object(members) => {
            if members.get("_type").and_then(Value::as_str) == Some("DV_QUANTITY")
                && members.get("magnitude").and_then(Value::as_f64) == Some(magnitude)
            {
                return Some(composition.clone());
            }
            members
                .values()
                .find_map(|member| quantity_of(member, magnitude))
        }
        Value::Array(items) => items.iter().find_map(|item| quantity_of(item, magnitude)),
        _ => None,
    }
}

/// Returns the reference ranges of the Observation whose quantity is
/// `magnitude` in the `$tofhir` answer of `composition`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn ranges_back(composition: &Value, magnitude: f64) -> Result<Vec<Value>, Box<dyn Error>> {
    let answer = to_fhir(composition)?.map_err(|error| ferrohealth_server::run::chain(&error))?;
    let bundle =
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?;
    let observation = bundle["entry"]
        .as_array()
        .ok_or("the answer has entries")?
        .iter()
        .map(|entry| &entry["resource"])
        .find(|resource| resource["valueQuantity"]["value"].as_f64() == Some(magnitude))
        .ok_or("the answer carries the result")?;
    Ok(observation["referenceRange"]
        .as_array()
        .cloned()
        .unwrap_or_default())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_range_typed_normal_maps_back_with_its_type_and_no_gap() -> Result<(), Box<dyn Error>> {
    // A stated type travels as the meaning of one of the quantity's other
    // reference ranges (FHIRconnect DV_QUANTITY.adoc §Range), and the way back
    // answers it at the first index, as no normal range is held.
    let composition = report_composition("Bundle-SimpleChemistryResultReport.json")?;
    let creatinine = quantity_of(&composition, 156.0).ok_or("the creatinine result")?;
    assert!(
        creatinine.get("normal_range").is_none_or(Value::is_null),
        "{creatinine}"
    );
    let ranges = ranges_back(&composition, 156.0)?;
    assert_eq!(1, ranges.len(), "{ranges:?}");
    let range = ranges.first().ok_or("the range")?;
    assert_eq!(
        Some(136.0),
        range.pointer("/low/value").and_then(Value::as_f64),
        "{range}"
    );
    assert_eq!(
        Some(144.0),
        range.pointer("/high/value").and_then(Value::as_f64),
        "{range}"
    );
    assert!(
        range.to_string().contains("\"normal\""),
        "the type travels: {range}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_quantity_with_only_other_ranges_maps_back_without_a_gap() -> Result<(), Box<dyn Error>> {
    let mut bundle = example("Bundle-SimpleChemistryResultReport.json")?;
    for entry in bundle["entry"]
        .as_array_mut()
        .ok_or("the document has entries")?
    {
        if let Some(ranges) = entry
            .pointer_mut("/resource/referenceRange")
            .and_then(Value::as_array_mut)
        {
            for range in ranges {
                range["type"] = serde_json::json!({"text": "Synthetic therapeutic range"});
            }
        }
    }
    let composition = match map_report(&bundle)? {
        Outcome::Mapped { composition, .. } => composition,
        other => return Err(format!("the report maps: {other:?}").into()),
    };
    let creatinine = quantity_of(&composition, 156.0).ok_or("the creatinine result")?;
    assert!(
        creatinine.get("normal_range").is_none_or(Value::is_null),
        "{creatinine}"
    );
    let ranges = ranges_back(&composition, 156.0)?;
    assert_eq!(1, ranges.len(), "{ranges:?}");
    assert_eq!(
        Some("Synthetic therapeutic range"),
        ranges
            .first()
            .and_then(|range| range.pointer("/type/text"))
            .and_then(Value::as_str)
    );
    Ok(())
}

/// The shipped `annex-x` project and the templates the crate ships for it.
const ANNEX_X: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/annex-x"
);

/// The templates the `eehrxf` crate ships.
const EEHRXF_TEMPLATES: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/eehrxf/templates");

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_annex_x_project_carries_the_same_reference_ranges() -> Result<(), Box<dyn Error>> {
    let mut bundle = example("Bundle-SimpleChemistryResultReport.json")?;
    // A coded result with a range of its own: RM DV_CODED_TEXT is no
    // DV_ORDERED, so the range stays unread and the result still maps.
    let coded = bundle["entry"]
        .as_array_mut()
        .ok_or("the document has entries")?
        .iter_mut()
        .find(|entry| entry["resource"]["valueQuantity"]["value"] == 310)
        .ok_or("the first result")?;
    let resource = coded["resource"].as_object_mut().ok_or("a resource")?;
    resource.remove("valueQuantity");
    resource.insert(
        String::from("valueCodeableConcept"),
        serde_json::json!({"coding": [{"system": "http://snomed.info/sct", "code": "260385009", "display": "Negative"}]}),
    );
    let composition = match annex_x_report(&bundle)? {
        Outcome::Mapped { composition, .. } => composition,
        other => return Err(format!("the report maps: {other:?}").into()),
    };
    let creatinine = quantity_of(&composition, 156.0).ok_or("the creatinine result")?;
    assert_eq!(
        Some(136.0),
        creatinine
            .pointer("/other_reference_ranges/0/range/lower/magnitude")
            .and_then(Value::as_f64),
        "the typed range is carried: {creatinine}"
    );
    Ok(())
}

/// Maps the report of the document `bundle` through the shipped `annex-x`
/// project against the templates the crate ships.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn annex_x_report(bundle: &Value) -> Result<Outcome, Box<dyn Error>> {
    let programs = mappings::load(&MappingSettings {
        directory: Path::new(ANNEX_X).to_path_buf(),
        templates: Path::new(EEHRXF_TEMPLATES).to_path_buf(),
    })?;
    let side = FhirSide {
        programs: &programs,
        device: "Device/ferrobridge-test",
        composer: "FHIRconnect",
        language: Some("en"),
        territory: Some("NL"),
        now: "2026-10-01T09:00:00Z",
    };
    Ok(fhir::composition_of(&side, &report_of(bundle)?))
}

#[test]
fn the_annex_x_report_takes_its_results_time_and_groups_a_panel() -> Result<(), Box<dyn Error>> {
    // The same Laboratory Report 2.1.0 rules as the laboratory project: a
    // report with no effective[x] takes its results' time, and a panel result
    // is an event of its own.
    let simple = match annex_x_report(&example("Bundle-SimpleChemistryResultReport.json")?)? {
        Outcome::Mapped { composition, .. } => composition,
        other => return Err(format!("the report maps: {other:?}").into()),
    };
    assert_eq!(Some("2023-03-27T11:24:26+01:00"), event_time(&simple));
    let paneled = match annex_x_report(&example("Bundle-BundleHepatitisPanel.json")?)? {
        Outcome::Mapped { composition, .. } => composition,
        other => return Err(format!("the report maps: {other:?}").into()),
    };
    let analytes: Vec<usize> = events_of(&paneled).iter().map(|event| event.1).collect();
    assert_eq!(vec![0, 5], analytes, "the report's event, then the panel's");
    Ok(())
}
