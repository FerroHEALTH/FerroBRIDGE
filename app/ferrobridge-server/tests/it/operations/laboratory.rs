// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped `laboratory` and `annex-x` projects of the `eehrxf` crate over
//! the example documents of HL7 Europe Laboratory Report 2.1.0 (vendored under
//! `docs/specs/eu-hl7-laboratory/`, CC0-1.0), through the FHIRconnect
//! operations the facade runs: a document's report maps into a composition of
//! `ferrobridge_laborbericht.v1.0.0`, and the composition maps back.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::io::Read;
use std::path::Path;

use ferrobridge_server::config::MappingSettings;
use ferrobridge_server::mappings;
use fhir_types::codec::Json as _;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::reference::Reference;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::run;
use serde_json::Value;

/// The vendored HL7 Europe Laboratory Report package.
const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/specs/eu-hl7-laboratory/hl7.fhir.eu.laboratory-2.1.0.tgz"
);

/// The shipped laboratory project, its mappings and its template together.
pub(crate) const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/laboratory"
);

/// Returns the example Bundle `name` of the vendored package.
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

/// The time every run is stamped with.
const NOW: &str = "2026-10-01T09:00:00Z";

/// A report mapped into a composition, and the losses the run declared.
#[derive(Debug)]
pub(crate) struct Mapped {
    pub(crate) composition: Value,
    warnings: Vec<Warning>,
}

/// Maps the first resource of the type `focus` in `bundle` through the project in
/// `directory` against the templates in `templates`.
pub(super) fn map_in(
    directory: &str,
    templates: &str,
    (bundle, focus): (&Value, &str),
) -> Result<Result<Mapped, OperationError>, Box<dyn Error>> {
    let programs = mappings::load(&MappingSettings {
        directory: Path::new(directory).to_path_buf(),
        templates: Path::new(templates).to_path_buf(),
    })?;
    let report = bundle["entry"]
        .as_array()
        .ok_or("the document has entries")?
        .iter()
        .position(|entry| entry["resource"]["resourceType"] == focus)
        .ok_or("the document carries the resource to map")?;
    let fhir_types::codec::Value::Object(document) =
        fhir_types::codec::Value::from_serde_json(bundle.clone())
    else {
        return Err("the document is a JSON object".into());
    };
    let document = Bundle::from_json(&document, &mut fhir_types::codec::Path::root("Bundle"))?;
    let settings = run::Settings::new("Device/ferrobridge-test", NOW).with_defaults(
        Defaults::at(NOW)
            .with_composer("FHIRconnect")
            .with_language("en")
            .with_territory("NL"),
    );
    let transformed = match run::to_openehr_with_warnings(
        &programs,
        &fhir_types::r4::schema::SCHEMAS,
        &Seams::default().with_functions(&Library),
        &settings,
        &ToOpenehrRequest::new(document).with_focus(report),
    ) {
        Ok(transformed) => transformed,
        Err(error) => return Ok(Err(error)),
    };
    let warnings = transformed.warnings().to_vec();
    let composition: Value = serde_json::from_str(transformed.into_response().composition())?;
    Ok(Ok(Mapped {
        composition,
        warnings,
    }))
}

/// Maps the report of the document `bundle` through the shipped laboratory
/// project.
pub(crate) fn map_report(bundle: &Value) -> Result<Result<Mapped, OperationError>, Box<dyn Error>> {
    let mapped = map_in(PROJECT, PROJECT, (bundle, "DiagnosticReport"))?;
    if let Ok(ref mapped) = mapped {
        assert_eq!(
            Some("ferrobridge_laborbericht.v1.0.0"),
            mapped
                .composition
                .pointer("/archetype_details/template_id/value")
                .and_then(Value::as_str),
            "the report maps over the shipped template"
        );
    }
    Ok(mapped)
}

/// Maps the report of the document `bundle` through the shipped `annex-x`
/// project against the templates the crate ships.
fn annex_x_report(bundle: &Value) -> Result<Result<Mapped, OperationError>, Box<dyn Error>> {
    map_in(ANNEX_X, EEHRXF_TEMPLATES, (bundle, "DiagnosticReport"))
}

/// Returns the time of the laboratory result's event in `composition`.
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
fn a_report_stating_no_effective_time_takes_its_results() -> Result<(), Box<dyn Error>> {
    let mut bundle = example("Bundle-IT-CDA2FHIR-17e2cad1-c3e3-4901-adb1-c35a0b82b883.json")?;
    let composition = map_report(&bundle)??.composition;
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
    let composition = map_report(&bundle)??.composition;
    assert_eq!(
        Some("2022-03-29T08:00:00+01:00"),
        event_time(&composition),
        "the report's own time wins"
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
    let Mapped {
        composition,
        warnings,
        ..
    } = map_report(&bundle)??;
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
fn report_composition(name: &str) -> Result<Value, Box<dyn Error>> {
    Ok(map_report(&example(name)?)??.composition)
}

/// The synthetic code system the tests code a text-only result name in.
const SYNTHETIC_CODES: &str = "http://example.org/fhir/CodeSystem/ferrobridge-synthetic";

/// Gives every Observation of `bundle` whose code is text alone a synthetic
/// coding of that text.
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
fn entry_is_text_only(code: &Value) -> bool {
    code["text"].is_string()
        && code["coding"]
            .as_array()
            .is_none_or(|codings| codings.iter().all(|coding| !coding["code"].is_string()))
}

/// Returns, per event of the laboratory result in `composition`, its test
/// name's code and its analytes' count.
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

/// Runs `$tofhir` over `composition` through the shipped laboratory project.
fn to_fhir(
    composition: &Value,
) -> Result<Result<fhirconnect::operations::contract::ToFhirResponse, OperationError>, Box<dyn Error>>
{
    to_fhir_in(
        (PROJECT, PROJECT, "ferrobridge_laborbericht.opt"),
        "ferrobridge_eu_laboratory.context",
        composition,
    )
}

/// Runs `$tofhir` over `composition`, stamped with the version id a commit
/// gives it, through the context `context` of the project in the first of the
/// directories, over the template in the second.
///
/// The call names the patient, whom a composition does not hold and an
/// `Immunization` has to name (R4 `Immunization.patient`, 1..1).
pub(super) fn to_fhir_in(
    (project, templates, opt): (&str, &str, &str),
    context: &str,
    composition: &Value,
) -> Result<Result<fhirconnect::operations::contract::ToFhirResponse, OperationError>, Box<dyn Error>>
{
    let loaded = mappings::load(&MappingSettings {
        directory: Path::new(project).to_path_buf(),
        templates: Path::new(templates).to_path_buf(),
    })?;
    // The report's context alone, since the document's Composition context
    // answers the same template.
    let mut programs = fhirconnect::operations::programs::ProgramSet::new();
    let opt = std::fs::read_to_string(Path::new(templates).join(opt))?;
    programs.insert_template(openehr_mapping_core::index::WebTemplateIndex::build(
        &openehr_mapping_core::template::TemplateSource::opt14(&opt)?,
    )?);
    programs.insert_program(std::sync::Arc::clone(
        loaded
            .programs()
            .iter()
            .find(|program| program.context().as_str() == context)
            .ok_or("the report's context is loaded")?,
    ))?;
    run_to_fhir(&programs, composition)
}

/// Runs `$tofhir` over `composition` with every context of `programs` loaded.
pub(super) fn run_to_fhir(
    programs: &fhirconnect::operations::programs::ProgramSet,
    composition: &Value,
) -> Result<Result<fhirconnect::operations::contract::ToFhirResponse, OperationError>, Box<dyn Error>>
{
    let mut stamped = composition.clone();
    stamped["uid"] = serde_json::json!({
        "_type": "OBJECT_VERSION_ID",
        "value": "6f1c2a10-0000-4000-8000-000000000001::ferrobridge.test::1"
    });
    let request = fhirconnect::operations::contract::ToFhirRequest::new(
        fhirconnect::operations::contract::CompositionPayload::parse(&stamped.to_string())?,
    )
    .with_context(CallContext::new().with_patient(Reference {
        reference: Some("Patient/synthetic-subject".into()),
        ..Reference::default()
    }));
    let settings = run::Settings::new("Device/ferrobridge-test", "2026-10-01T09:00:00Z");
    Ok(run::to_fhir(
        programs,
        &fhir_types::r4::schema::SCHEMAS,
        &Seams::default().with_functions(&Library),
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
    let OperationError::Mapping { ref source, .. } = error else {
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
fn a_culture_whose_members_have_members_is_refused_by_name() -> Result<(), Box<dyn Error>> {
    // The culture and susceptibility report: two panels, whose isolates carry
    // a value and members of their own, one of them a susceptibility panel. The
    // template has no place for a member's member, and an organism stored without
    // its antibiotics would look whole. Its panel and member names are text alone,
    // which the template cannot carry either, so the test codes them first.
    let mut bundle = example("Bundle-BundleLabResultMicroCultureSusc.json")?;
    assert!(
        code_every_text_only_name(&mut bundle)? > 0,
        "the example names some by text"
    );
    let document = listing_its_report(bundle.clone())?;
    for refused in [
        map_report(&bundle)?,
        annex_x_report(&bundle)?,
        map_in(PROJECT, PROJECT, (&document, "Composition"))?,
    ] {
        let error = refused.err().ok_or("the culture is refused")?;
        let told = ferrohealth_server::run::chain(&error);
        assert!(
            told.contains("Observation.hasMember[0] of Observation/"),
            "the element is named: {told}"
        );
    }
    Ok(())
}

/// The organism `value` with the one antibiotic result `interpretation`, as two
/// entries of a Bundle under `id` and `<id>-s`.
fn organism(id: &str, value: &str, interpretation: &str) -> [Value; 2] {
    let observation = |id: String, code: &str| {
        serde_json::json!({
            "fullUrl": format!("https://example.org/fhir/Observation/{id}"),
            "resource": {
                "resourceType": "Observation",
                "id": id,
                "status": "final",
                "code": { "coding": [{
                    "system": "http://example.org/fhir/CodeSystem/synthetic-tests",
                    "code": code,
                    "display": code
                }] },
                "effectiveDateTime": "2026-03-01T08:00:00+01:00"
            }
        })
    };
    let coded = |code: &str| {
        serde_json::json!({ "coding": [{
            "system": "http://example.org/fhir/CodeSystem/synthetic-values",
            "code": code,
            "display": code
        }] })
    };
    let member = format!("{id}-s");
    let mut culture = observation(id.to_owned(), "organism");
    culture["resource"]["valueCodeableConcept"] = coded(value);
    culture["resource"]["hasMember"] = serde_json::json!([{ "reference": format!("https://example.org/fhir/Observation/{member}") }]);
    let mut antibiotic = observation(member, "levofloxacin");
    antibiotic["resource"]["valueCodeableConcept"] = coded(interpretation);
    [culture, antibiotic]
}

/// The codes of the values each event of `composition` holds, sorted per event.
fn values_of_events(composition: &Value) -> Vec<Vec<String>> {
    fn collect(value: &Value, found: &mut Vec<String>) {
        match value {
            Value::Object(members) => {
                if let Some(code) = members
                    .get("defining_code")
                    .filter(|code| {
                        code["terminology_id"]["value"]
                            .as_str()
                            .is_some_and(|system| system.ends_with("synthetic-values"))
                    })
                    .and_then(|code| code["code_string"].as_str())
                {
                    found.push(code.to_owned());
                }
                members.values().for_each(|member| collect(member, found));
            }
            Value::Array(items) => items.iter().for_each(|item| collect(item, found)),
            _ => {}
        }
    }
    composition
        .pointer("/content/0/data/events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|event| {
            let mut found = Vec::new();
            collect(event, &mut found);
            found.sort();
            found
        })
        .collect()
}

#[test]
fn two_organisms_each_keep_their_own_antibiotic_result_in_one_event() -> Result<(), Box<dyn Error>>
{
    // Both organisms are told under one test code, so an antibiotic result in an
    // event without its organism could be either's.
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let entries = bundle["entry"].as_array_mut().ok_or("the entries")?;
    entries.extend(organism("culture-a", "organism-a", "resistant"));
    entries.extend(organism("culture-b", "organism-b", "susceptible"));
    entries
        .iter_mut()
        .find(|entry| entry["resource"]["resourceType"] == "DiagnosticReport")
        .ok_or("the document carries its report")?["resource"]["result"] = serde_json::json!([
        { "reference": "https://example.org/fhir/Observation/culture-a" },
        { "reference": "https://example.org/fhir/Observation/culture-b" }
    ]);
    let document = listing_its_report(bundle.clone())?;
    for mapped in [
        map_report(&bundle)??,
        annex_x_report(&bundle)??,
        map_in(PROJECT, PROJECT, (&document, "Composition"))??,
    ] {
        let held: Vec<Vec<String>> = values_of_events(&mapped.composition)
            .into_iter()
            .filter(|values| !values.is_empty())
            .collect();
        assert_eq!(
            vec![
                vec![String::from("organism-a"), String::from("resistant")],
                vec![String::from("organism-b"), String::from("susceptible")],
            ],
            held,
            "each event holds an organism with its own result"
        );
    }
    Ok(())
}

#[test]
fn what_a_panel_without_a_value_says_of_itself_is_told() -> Result<(), Box<dyn Error>> {
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let panel = bundle["entry"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|entry| entry["resource"]["hasMember"].is_array())
        .ok_or("the example holds a panel")?;
    panel["resource"]["note"] = serde_json::json!([{ "text": "Synthetic note" }]);
    panel["resource"]["interpretation"] = serde_json::json!([{ "text": "Synthetic judgement" }]);
    let told: Vec<String> = map_report(&bundle)??
        .warnings
        .iter()
        .filter(|warning| {
            matches!(
                warning.loss(),
                fhirconnect::engine::outcome::Loss::NotStored
            )
        })
        .filter_map(|warning| warning.location().fhir().map(str::to_owned))
        .collect();
    for path in [
        "Observation.status",
        "Observation.interpretation[0]",
        "Observation.note[0]",
    ] {
        assert!(told.iter().any(|one| one == path), "{path}: {told:?}");
    }
    Ok(())
}

#[test]
fn a_panel_named_by_text_alone_is_refused() -> Result<(), Box<dyn Error>> {
    // RM DV_CODED_TEXT.defining_code is mandatory, and the template's test
    // name items[at0005] admits DV_CODED_TEXT alone.
    let refusal = map_report(&example("Bundle-BundleLabResultMicroCultureSusc.json")?)?
        .err()
        .ok_or("the report is refused")?;
    let reason = ferrohealth_server::run::chain(&refusal);
    assert!(reason.contains("defining_code"), "{reason}");
    Ok(())
}

/// Returns the `DV_QUANTITY` of `composition` whose magnitude is `magnitude`.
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
    let composition = map_report(&bundle)??.composition;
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
    let composition = annex_x_report(&bundle)??.composition;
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

#[test]
fn the_annex_x_report_takes_its_results_time_and_groups_a_panel() -> Result<(), Box<dyn Error>> {
    // The same Laboratory Report 2.1.0 rules as the laboratory project: a
    // report with no effective[x] takes its results' time, and a panel result
    // is an event of its own.
    let simple = annex_x_report(&example("Bundle-SimpleChemistryResultReport.json")?)??.composition;
    assert_eq!(Some("2023-03-27T11:24:26+01:00"), event_time(&simple));
    let paneled = annex_x_report(&example("Bundle-BundleHepatitisPanel.json")?)??.composition;
    let analytes: Vec<usize> = events_of(&paneled).iter().map(|event| event.1).collect();
    assert_eq!(vec![0, 5], analytes, "the report's event, then the panel's");
    Ok(())
}

#[test]
fn several_panels_of_one_report_each_keep_their_members() -> Result<(), Box<dyn Error>> {
    // The panels are entries of one list, `DiagnosticReport.result`, and each is
    // an event of its own: a member of one beside a member of the other is no
    // mixture.
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let entries = bundle["entry"].as_array_mut().ok_or("the entries")?;
    let mut panel = entries
        .iter()
        .find(|entry| entry["resource"]["hasMember"].is_array())
        .cloned()
        .ok_or("the example holds a panel")?;
    let second = "urn:uuid:5b0c3f7e-0000-4000-8000-0000000033b2";
    panel["fullUrl"] = Value::from(second);
    panel["resource"]["id"] = Value::from("5b0c3f7e-0000-4000-8000-0000000033b2");
    entries.push(panel);
    entries
        .iter_mut()
        .find(|entry| entry["resource"]["resourceType"] == "DiagnosticReport")
        .and_then(|report| report["resource"]["result"].as_array_mut())
        .ok_or("the report names its results")?
        .push(serde_json::json!({ "reference": second }));
    for mapped in [map_report(&bundle)??, annex_x_report(&bundle)??] {
        let analytes: Vec<usize> = events_of(&mapped.composition)
            .iter()
            .map(|event| event.1)
            .collect();
        assert_eq!(
            vec![0, 5, 5],
            analytes,
            "the report's event, then each panel's"
        );
    }
    Ok(())
}

/// The document `bundle` with one section that lists its report, as the set
/// `laboratory` writes a document.
fn listing_its_report(mut bundle: Value) -> Result<Value, Box<dyn Error>> {
    let entries = bundle["entry"].as_array_mut().ok_or("the entries")?;
    let report = entries
        .iter()
        .find(|entry| entry["resource"]["resourceType"] == "DiagnosticReport")
        .ok_or("the document carries its report")?["fullUrl"]
        .clone();
    let composition = &mut entries
        .iter_mut()
        .find(|entry| entry["resource"]["resourceType"] == "Composition")
        .ok_or("the document carries its composition")?["resource"];
    composition["identifier"] = serde_json::json!({ "value": "synthetic-report-3402" });
    composition["author"] = serde_json::json!([{ "display": "Synthetic Laboratory" }]);
    // A day of its own, so no time of a result can come from it.
    composition["date"] = serde_json::json!("2026-03-02T09:30:00+01:00");
    composition["section"] = serde_json::json!([{ "entry": [{ "reference": report }] }]);
    Ok(bundle)
}

// The document's context and the report's hold the same rows for the time, the results and the
// panels (#3402), so a document stores what its report alone does.
#[test]
fn a_document_stores_the_panels_and_the_time_its_report_alone_does() -> Result<(), Box<dyn Error>> {
    for (name, analytes) in [
        ("Bundle-BundleHepatitisPanel.json", vec![0, 5]),
        // The report states no time of its own, and its one result does.
        (
            "Bundle-IT-CDA2FHIR-17e2cad1-c3e3-4901-adb1-c35a0b82b883.json",
            vec![1],
        ),
    ] {
        let bundle = listing_its_report(example(name)?)?;
        let alone = map_report(&bundle)??.composition;
        let document = map_in(PROJECT, PROJECT, (&bundle, "Composition"))??.composition;
        let events = events_of(&document);
        assert_eq!(
            analytes,
            events.iter().map(|event| event.1).collect::<Vec<_>>(),
            "{name}: {events:?}"
        );
        assert_eq!(events_of(&alone), events, "{name}");
        assert!(event_time(&document).is_some(), "{name}");
        assert_eq!(event_time(&alone), event_time(&document), "{name}");
    }
    Ok(())
}

#[test]
fn a_document_refused_for_a_report_it_does_not_hold_names_the_reference()
-> Result<(), Box<dyn Error>> {
    let mut bundle = listing_its_report(example("Bundle-SimpleChemistryResultReport.json")?)?;
    // The Bundle still carries the report, under another name than the section gives it.
    bundle["entry"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|entry| entry["resource"]["resourceType"] == "Composition")
        .ok_or("the composition")?["resource"]["section"][0]["entry"][0]["reference"] =
        Value::from("DiagnosticReport/r1");
    let refused = map_in(PROJECT, PROJECT, (&bundle, "Composition"))?
        .err()
        .ok_or("a report without its results is not stored as one")?;
    let outcome = refused.outcome();
    let told: Vec<(Option<&str>, Option<&str>, &str)> = outcome
        .issue
        .iter()
        .map(|issue| {
            (
                issue.severity.value.as_deref(),
                issue
                    .expression
                    .first()
                    .and_then(|path| path.value.as_deref()),
                issue
                    .details
                    .as_ref()
                    .and_then(|details| details.text.as_ref()?.value.as_deref())
                    .unwrap_or_default(),
            )
        })
        .collect();
    assert!(
        told.first()
            .is_some_and(|(severity, _, _)| *severity == Some("error")),
        "the refusal comes first: {told:?}"
    );
    assert!(
        told.iter().any(|(severity, path, text)| {
            *severity == Some("warning")
                && *path == Some("Composition.section[0].entry[0]")
                && text.contains("DiagnosticReport/r1 resolves to no resource")
        }),
        "the reference that was not found is named: {told:?}"
    );
    assert_eq!(
        refused.warnings().len() + 1,
        told.len(),
        "every loss noted before the refusal is told: {told:?}"
    );
    Ok(())
}
