// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped `hl7v2-laboratory` project and its template over Bundles of the
//! shape the HL7 v2 face builds, through the operation the face runs (#3079).
//!
//! Every message, person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

/// The shipped mappings.
pub(crate) const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-laboratory"
);

/// The shipped template.
pub(super) const TEMPLATES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-laboratory"
);

/// The profile the face claims for a laboratory report.
const PROFILE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-report";

/// A UCUM quantity.
pub(crate) fn quantity(value: f64, unit: &str) -> Value {
    json!({"value": value, "unit": unit, "system": "http://unitsofmeasure.org", "code": unit})
}

/// A result named by the LOINC `code` and `name`, by the name alone when `code`
/// is empty, with `more` beside it.
pub(crate) fn result(code: &str, name: &str, more: Value) -> Value {
    let mut result = json!({
        "resourceType": "Observation", "status": "final",
        "code": {"coding": [{"system": "http://loinc.org", "code": code, "display": name}]},
        "subject": {"reference": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001"}});
    if code.is_empty() {
        result["code"] = json!({"text": name});
    }
    if let (Some(result), Value::Object(more)) = (result.as_object_mut(), more) {
        result.extend(more);
    }
    result
}

/// The Bundle of one report that lists `results`, with `more` on the report
/// and `others` as entries of their own.
pub(crate) fn bundle(results: &[Value], more: Value, others: &[(&str, Value)]) -> Value {
    let url = |index: usize| format!("urn:uuid:5b0c3f7e-0000-4000-8000-0000000001{index:02}");
    let mut report = json!({
        "resourceType": "DiagnosticReport", "status": "final",
        "meta": {"profile": [PROFILE]},
        "code": {"text": "Synthetic panel"},
        "subject": {"reference": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001"},
        "effectiveDateTime": "2026-09-30T08:15:00+02:00",
        "result": (0..results.len()).map(|index| json!({"reference": url(index)}))
            .collect::<Vec<_>>()});
    if let (Some(report), Value::Object(more)) = (report.as_object_mut(), more) {
        report.extend(more);
    }
    let mut entries = vec![
        json!({"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000000", "resource": report}),
        json!({"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001",
               "resource": {"resourceType": "Patient"}}),
    ];
    entries.extend(
        results
            .iter()
            .enumerate()
            .map(|(index, result)| json!({"fullUrl": url(index), "resource": result})),
    );
    entries.extend(
        others
            .iter()
            .map(|(url, resource)| json!({"fullUrl": url, "resource": resource})),
    );
    json!({"resourceType": "Bundle", "type": "collection", "entry": entries})
}

/// The composition the shipped project makes of `bundle`.
pub(crate) fn stored(bundle: &Value) -> Result<Value, Box<dyn Error>> {
    super::laboratory::map_in(PROJECT, TEMPLATES, (bundle, "DiagnosticReport"))?
        .map(|mapped| mapped.composition)
        .map_err(|error| ferrohealth_server::run::chain(&error).into())
}

/// Every object below `node` whose archetype node id is `id`.
///
/// The audits are left out: what a value was filled with stands there under node ids of its own.
pub(crate) fn nodes<'a>(node: &'a Value, id: &str, found: &mut Vec<&'a Value>) {
    match node {
        Value::Object(object) => {
            if object.get("archetype_node_id").and_then(Value::as_str) == Some(id) {
                found.push(node);
            }
            object
                .iter()
                .filter(|(name, _)| *name != "feeder_audit")
                .for_each(|(_, child)| nodes(child, id, found));
        }
        Value::Array(items) => items.iter().for_each(|child| nodes(child, id, found)),
        _ => {}
    }
}

/// The analytes of `composition`, in their order.
fn analytes(composition: &Value) -> Vec<&Value> {
    let mut found = Vec::new();
    nodes(
        composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        &mut found,
    );
    found
}

/// The one element `id` below `node`.
pub(crate) fn element<'a>(node: &'a Value, id: &str) -> Result<&'a Value, Box<dyn Error>> {
    let mut found = Vec::new();
    nodes(node, id, &mut found);
    match found.as_slice() {
        [one] => Ok(one),
        several => Err(format!("{} elements {id}, not one: {node}", several.len()).into()),
    }
}

/// The string at `pointer` of the one element `id` below `node`.
pub(crate) fn text<'a>(
    node: &'a Value,
    id: &str,
    pointer: &str,
) -> Result<&'a str, Box<dyn Error>> {
    element(node, id)?
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{id} has no {pointer}").into())
}

#[test]
fn a_panel_is_one_report_with_every_result_in_its_order() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(
        &[
            result(
                "2093-3",
                "Cholesterol",
                json!({"valueQuantity": quantity(5.4, "mmol/L")}),
            ),
            result(
                "2085-9",
                "HDL",
                json!({"valueQuantity": quantity(1.3, "mmol/L")}),
            ),
            result(
                "2571-8",
                "Triglyceride",
                json!({"valueQuantity": quantity(1.1, "mmol/L")}),
            ),
        ],
        json!({"identifier": [
            {"type": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0203",
                "code": "PLAC"}]}, "value": "PLACED-1"},
            {"type": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0203",
                "code": "FILL"}]}, "value": "FILLED-1"}]}),
        &[],
    ))?;
    let events = composition["content"][0]["data"]["events"]
        .as_array()
        .ok_or("the report has its events")?;
    let [event] = events.as_slice() else {
        return Err(format!("{} events, not one", events.len()).into());
    };
    let test = event["data"]["items"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find(|item| item["archetype_node_id"] == "at0005")
        })
        .ok_or("the event names its test")?;
    assert_eq!(json!("Synthetic panel"), test["value"]["value"], "{test}");
    assert_eq!("PLACED-1", text(&composition, "at0062", "/value/id")?);
    assert_eq!("FILLED-1", text(&composition, "at0063", "/value/id")?);
    let read: Vec<(&str, Option<f64>, &str)> = analytes(&composition)
        .into_iter()
        .map(|analyte| {
            Ok((
                text(analyte, "at0024", "/value/defining_code/code_string")?,
                element(analyte, "at0001")?
                    .pointer("/value/magnitude")
                    .and_then(Value::as_f64),
                text(analyte, "at0001", "/value/units")?,
            ))
        })
        .collect::<Result<_, Box<dyn Error>>>()?;
    assert_eq!(
        vec![
            ("2093-3", Some(5.4), "mmol/L"),
            ("2085-9", Some(1.3), "mmol/L"),
            ("2571-8", Some(1.1), "mmol/L"),
        ],
        read
    );
    Ok(())
}

#[test]
fn a_bound_a_range_and_a_flag_stay_with_their_result() -> Result<(), Box<dyn Error>> {
    let mut bounded = quantity(5.0, "mg/L");
    bounded["comparator"] = json!("<");
    let composition = stored(&bundle(
        &[result(
            "1988-5",
            "CRP",
            json!({"valueQuantity": bounded,
                "referenceRange": [{"low": quantity(0.0, "mg/L"), "high": quantity(10.0, "mg/L")}],
                "interpretation": [{"coding": [{"code": "N",
                    "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
                    "display": "Normal"}]}]}),
        )],
        json!({}),
        &[],
    ))?;
    let analyte = element(
        &composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
    )?;
    let value = &element(analyte, "at0001")?["value"];
    assert_eq!(json!("<"), value["magnitude_status"], "{value}");
    assert_eq!(
        json!(0.0),
        value["normal_range"]["lower"]["magnitude"],
        "{value}"
    );
    assert_eq!(
        json!(10.0),
        value["normal_range"]["upper"]["magnitude"],
        "{value}"
    );
    assert_eq!(
        "N",
        text(analyte, "at0004", "/value/defining_code/code_string")?
    );
    assert_eq!(json!("N"), value["normal_status"]["code_string"], "{value}");
    assert_eq!(
        json!("openehr_normal_statuses"),
        value["normal_status"]["terminology_id"]["value"],
        "{value}"
    );
    Ok(())
}

#[test]
fn a_flag_openehr_has_no_code_for_stands_as_the_sender_wrote_it() -> Result<(), Box<dyn Error>> {
    for (system, code) in [
        (
            "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
            "A",
        ),
        ("http://example.org/fhir/CodeSystem/own-flags", "H"),
    ] {
        let composition = stored(&bundle(
            &[result(
                "1988-5",
                "CRP",
                json!({"valueQuantity": quantity(12.0, "mg/L"),
                    "interpretation": [{"coding": [{"system": system, "code": code, "display": "Own"}]}]}),
            )],
            json!({}),
            &[],
        ))?;
        let analyte = element(
            &composition,
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        )?;
        let value = &element(analyte, "at0001")?["value"];
        assert!(value.get("normal_status").is_none(), "{system}: {value}");
        assert_eq!(
            code,
            text(analyte, "at0004", "/value/defining_code/code_string")?,
            "{system}"
        );
    }
    Ok(())
}

#[test]
fn several_flags_are_all_kept_and_the_critical_one_is_the_status() -> Result<(), Box<dyn Error>> {
    // HL7 v2.5.1 §7.4.2.8: OBX-8 may repeat, as `HH~U`.
    let flag = |code: &str, text: &str| {
        json!({"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
            "code": code}], "text": text})
    };
    let critical = flag("HH", "Critically high");
    let rising = flag("U", "Rising");
    for (sent, words) in [
        (json!([critical, rising]), "Critically high\nRising"),
        (json!([rising, critical]), "Rising\nCritically high"),
    ] {
        let composition = stored(&bundle(
            &[result(
                "1988-5",
                "CRP",
                json!({"valueQuantity": quantity(12.0, "mg/L"), "interpretation": sent}),
            )],
            json!({}),
            &[],
        ))?;
        let analyte = element(
            &composition,
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        )?;
        assert_eq!(words, text(analyte, "at0004", "/value/value")?);
        assert_eq!("DV_TEXT", text(analyte, "at0004", "/value/_type")?);
        assert_eq!(
            "HH",
            text(analyte, "at0001", "/value/normal_status/code_string")?
        );
    }
    Ok(())
}

#[test]
fn a_missing_result_keeps_its_name_and_says_why() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(
        &[result(
            "2339-0",
            "Glucose",
            json!({"dataAbsentReason": {"coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/data-absent-reason",
                "code": "error"}]}}),
        )],
        json!({}),
        &[],
    ))?;
    let analyte = element(
        &composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
    )?;
    assert_eq!(
        "2339-0",
        text(analyte, "at0024", "/value/defining_code/code_string")?
    );
    let value = element(analyte, "at0001")?;
    assert!(value.get("value").is_none(), "{value}");
    assert!(value.get("null_flavour").is_some(), "{value}");
    Ok(())
}

#[test]
fn a_name_without_a_code_is_text_and_a_ratio_keeps_both_numbers() -> Result<(), Box<dyn Error>> {
    let titre = result(
        "",
        "Own titre",
        json!({"valueRatio": {"numerator": {"value": 1}, "denominator": {"value": 128}}}),
    );
    let composition = stored(&bundle(&[titre], json!({}), &[]))?;
    let analyte = element(
        &composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
    )?;
    let name = &element(analyte, "at0024")?["value"];
    assert_eq!(json!("DV_TEXT"), name["_type"], "{name}");
    assert_eq!(json!("Own titre"), name["value"]);
    let value = &element(analyte, "at0001")?["value"];
    assert_eq!(
        (json!(1.0), json!(128.0), json!(0)),
        (
            value["numerator"].clone(),
            value["denominator"].clone(),
            value["type"].clone()
        ),
        "{value}"
    );
    Ok(())
}

#[test]
fn an_unverified_result_is_partial_and_never_verified_early() -> Result<(), Box<dyn Error>> {
    for (status, code) in [
        ("preliminary", "at0016"),
        ("final", "at0018"),
        ("corrected", "at0019"),
        ("cancelled", "at0023"),
    ] {
        let mut one = result(
            "2339-0",
            "Glucose",
            json!({"valueQuantity": quantity(5.4, "mmol/L")}),
        );
        one["status"] = json!(status);
        let composition = stored(&bundle(&[one], json!({}), &[]))?;
        let analyte = element(
            &composition,
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        )?;
        assert_eq!(
            code,
            text(analyte, "at0005", "/value/defining_code/code_string")?,
            "{status}"
        );
    }
    Ok(())
}

#[test]
fn the_specimen_the_device_and_the_time_of_the_analysis_are_kept() -> Result<(), Box<dyn Error>> {
    let device = "urn:uuid:5b0c3f7e-0000-4000-8000-000000000201";
    let specimen = "urn:uuid:5b0c3f7e-0000-4000-8000-000000000202";
    let composition = stored(&bundle(
        &[result(
            "4548-4",
            "HbA1c",
            json!({"valueQuantity": quantity(41.0, "mmol/mol"),
                "device": {"reference": device},
                "extension": [{
                    "url": "http://hl7.org/fhir/StructureDefinition/observation-analysis-date-time",
                    "valueDateTime": "2026-09-30T08:21:00+02:00"}]}),
        )],
        json!({"specimen": [{"reference": specimen}]}),
        &[
            (
                device,
                json!({"resourceType": "Device",
                "identifier": [{"system": "urn:oid:2.999.1", "value": "SYNTH-0001"}]}),
            ),
            (
                specimen,
                json!({"resourceType": "Specimen",
                "type": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0487",
                    "code": "BLDC", "display": "Blood capillary"}]}}),
            ),
        ],
    ))?;
    let analyte = element(
        &composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
    )?;
    let held = element(analyte, "openEHR-EHR-CLUSTER.device.v1")?;
    assert_eq!("SYNTH-0001", text(held, "at0024", "/value/id")?);
    assert_eq!("SYNTH-0001", text(held, "at0001", "/value/value")?);
    assert_eq!(
        "2026-09-30T08:21:00+02:00",
        text(analyte, "at0031", "/value/value")?
    );
    let read = element(&composition, "openEHR-EHR-CLUSTER.specimen.v1")?;
    assert_eq!(
        "BLDC",
        text(read, "at0029", "/value/defining_code/code_string")?
    );
    let mut events = Vec::new();
    nodes(&composition, "at0002", &mut events);
    assert!(
        events.iter().any(|event| {
            event.pointer("/time/value") == Some(&json!("2026-09-30T08:15:00+02:00"))
        }),
        "the event has the time the specimen was taken"
    );
    Ok(())
}

#[test]
fn a_titre_below_a_bound_keeps_its_sign() -> Result<(), Box<dyn Error>> {
    let titre = json!({"valueRatio": {"numerator": {"value": 1, "comparator": "<"},
        "denominator": {"value": 80}}});
    let composition = stored(&bundle(&[result("", "Titre", titre)], json!({}), &[]))?;
    let analyte = element(
        &composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
    )?;
    let value = &element(analyte, "at0001")?["value"];
    assert_eq!(json!("<"), value["magnitude_status"], "{value}");
    assert_eq!(json!(80.0), value["denominator"], "{value}");
    Ok(())
}

#[test]
fn a_ratio_of_two_units_is_refused_and_drops_no_unit() {
    let ratio = json!({"valueRatio": {"numerator": {"value": 5, "unit": "mg"},
        "denominator": {"value": 100, "unit": "mL"}}});
    let refused = stored(&bundle(&[result("", "Own ratio", ratio)], json!({}), &[]));
    assert!(refused.is_err(), "{refused:?}");
}

#[test]
fn a_status_with_no_code_of_the_archetype_stands_as_text() -> Result<(), Box<dyn Error>> {
    let mut one = result(
        "2339-0",
        "Glucose",
        json!({"valueQuantity": quantity(5.4, "mmol/L")}),
    );
    one["status"] = json!("unknown");
    let composition = stored(&bundle(&[one], json!({}), &[]))?;
    let analyte = element(
        &composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
    )?;
    let status = &element(analyte, "at0005")?["value"];
    assert_eq!(json!("DV_TEXT"), status["_type"], "{status}");
    assert_eq!(json!("unknown"), status["value"]);
    Ok(())
}
