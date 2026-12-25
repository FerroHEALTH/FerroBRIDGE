// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory report that came in over HL7 v2, read back as FHIR through the
//! shipped set (#3079): what a reader needs of each result comes back.
//!
//! Every number and result is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::hl7v2_laboratory::{PROJECT, TEMPLATES, bundle, quantity, result, stored};
use super::laboratory::to_fhir_in;

/// The Observations of the report `results` make, stored and read back.
fn read_back(results: &[Value]) -> Result<Vec<Value>, Box<dyn Error>> {
    observations(&stored(&bundle(results, json!({}), &[]))?)
}

/// The Observations `composition` goes out as.
fn observations(composition: &Value) -> Result<Vec<Value>, Box<dyn Error>> {
    let answer = to_fhir_in(
        (PROJECT, TEMPLATES, "ferrobridge_laboratory_report.opt"),
        "ferrobridge_hl7v2_laboratory.context",
        composition,
    )?
    .map_err(|error| ferrohealth_server::run::chain(&error))?;
    let answer =
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?;
    Ok(answer["entry"]
        .as_array()
        .ok_or("the answer has entries")?
        .iter()
        .map(|entry| entry["resource"].clone())
        .filter(|resource| resource["resourceType"] == "Observation")
        .collect())
}

#[test]
fn a_result_comes_back_with_its_value_range_flag_and_time() -> Result<(), Box<dyn Error>> {
    let observations = read_back(&[result(
        "2339-0",
        "Glucose",
        json!({"valueQuantity": quantity(5.4, "mmol/L"),
            "referenceRange": [{"text": "3.5-5.6",
                "low": quantity(3.5, "mmol/L"), "high": quantity(5.6, "mmol/L")}],
            "interpretation": [{"coding": [{"code": "N",
                "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
                "display": "Normal"}]}]}),
    )])?;
    let [one] = observations.as_slice() else {
        return Err(format!("{} results, not one", observations.len()).into());
    };
    for (path, wanted) in [
        ("/code/coding/0/code", json!("2339-0")),
        ("/code/coding/0/system", json!("http://loinc.org")),
        ("/status", json!("final")),
        ("/valueQuantity/value", json!(5.4)),
        ("/valueQuantity/unit", json!("mmol/L")),
        ("/referenceRange/0/low/value", json!(3.5)),
        ("/referenceRange/0/high/value", json!(5.6)),
        ("/referenceRange/0/high/unit", json!("mmol/L")),
        ("/interpretation/0/coding/0/code", json!("N")),
    ] {
        assert_eq!(Some(&wanted), one.pointer(path), "{path}: {one}");
    }
    Ok(())
}

#[test]
fn a_missing_result_comes_back_with_its_reason() -> Result<(), Box<dyn Error>> {
    let reason = "http://terminology.hl7.org/CodeSystem/data-absent-reason";
    let observations = read_back(&[result(
        "2339-0",
        "Glucose",
        json!({"dataAbsentReason": {"coding": [{"system": reason, "code": "error"}]}}),
    )])?;
    let [one] = observations.as_slice() else {
        return Err(format!("{} results, not one", observations.len()).into());
    };
    assert_eq!(
        json!([{"system": reason, "code": "error"}]),
        one["dataAbsentReason"]["coding"],
        "{one}"
    );
    assert!(
        one.get("referenceRange").is_none(),
        "no range is made up: {one}"
    );
    Ok(())
}

/// One kind of value a result can have: its name, what the result holds, and
/// what a reader finds at each pointer.
type Kind = (&'static str, Value, Vec<(&'static str, Value)>);

/// Every kind of value a result of the set can have.
fn kinds() -> Vec<Kind> {
    let mut bounded = quantity(5.0, "mg/L");
    bounded["comparator"] = json!("<");
    let ratio = |numerator: Value| json!({"valueRatio": {"numerator": numerator, "denominator": {"value": 128}}});
    let positive = json!({"coding": [{"system": "http://snomed.info/sct", "code": "10828004",
        "display": "Positive"}]});
    vec![
        (
            "a number",
            json!({"valueQuantity": quantity(5.4, "mmol/L")}),
            vec![
                ("/valueQuantity/value", json!(5.4)),
                ("/valueQuantity/unit", json!("mmol/L")),
            ],
        ),
        (
            "a bound",
            json!({"valueQuantity": bounded}),
            vec![
                ("/valueQuantity/value", json!(5.0)),
                ("/valueQuantity/comparator", json!("<")),
            ],
        ),
        (
            "a text",
            json!({"valueString": "No growth"}),
            vec![("/valueString", json!("No growth"))],
        ),
        (
            "a code",
            json!({"valueCodeableConcept": positive}),
            vec![
                ("/valueCodeableConcept/coding/0/code", json!("10828004")),
                (
                    "/valueCodeableConcept/coding/0/system",
                    json!("http://snomed.info/sct"),
                ),
            ],
        ),
        (
            "a titre",
            ratio(json!({"value": 1})),
            vec![
                ("/valueRatio/numerator/value", json!(1.0)),
                ("/valueRatio/denominator/value", json!(128.0)),
            ],
        ),
        (
            "a titre below a bound",
            ratio(json!({"value": 1, "comparator": "<"})),
            vec![
                ("/valueRatio/numerator/value", json!(1.0)),
                ("/valueRatio/numerator/comparator", json!("<")),
                ("/valueRatio/denominator/value", json!(128.0)),
            ],
        ),
        (
            "a range",
            json!({"valueRange": {"low": quantity(2.0, "mmol/L"), "high": quantity(4.0, "mmol/L")}}),
            vec![
                ("/valueRange/low/value", json!(2.0)),
                ("/valueRange/high/value", json!(4.0)),
            ],
        ),
        (
            "a moment",
            json!({"valueDateTime": "2026-09-29T07:00:00+02:00"}),
            vec![("/valueDateTime", json!("2026-09-29T07:00:00+02:00"))],
        ),
        (
            "a time of the day",
            json!({"valueTime": "07:30:00"}),
            vec![("/valueTime", json!("07:30:00"))],
        ),
        (
            "an absent value",
            json!({"dataAbsentReason": {"coding": [{"code": "error",
                "system": "http://terminology.hl7.org/CodeSystem/data-absent-reason"}]}}),
            vec![("/dataAbsentReason/coding/0/code", json!("error"))],
        ),
    ]
}

/// What `found` holds otherwise than `wanted`, a number compared as a number.
fn differs(found: &Value, wanted: &[(&'static str, Value)]) -> Vec<String> {
    wanted
        .iter()
        .filter(|(path, value)| {
            let held = found.pointer(path);
            let same = match value.as_f64() {
                Some(number) => held.and_then(Value::as_f64) == Some(number),
                None => held == Some(value),
            };
            !same
        })
        .map(|(path, value)| format!("{path} is not {value}: {found}"))
        .collect()
}

#[test]
fn every_kind_of_value_comes_back_with_its_time_and_category() {
    // R4 Observation: a client that reads one result on its own sees when it was measured and that
    // it is a laboratory result.
    let own = [
        ("/effectiveDateTime", json!("2026-09-30T08:15:00+02:00")),
        ("/category/0/coding/0/code", json!("laboratory")),
        (
            "/category/0/coding/0/system",
            json!("http://terminology.hl7.org/CodeSystem/observation-category"),
        ),
        ("/code/coding/0/code", json!("2339-0")),
        ("/status", json!("final")),
    ];
    let mut wrong = Vec::new();
    for (kind, sent, wanted) in kinds() {
        match read_back(&[result("2339-0", "Synthetic", sent)]).as_deref() {
            Ok([one]) => wrong.extend(
                differs(one, &wanted)
                    .into_iter()
                    .chain(differs(one, &own))
                    .map(|what| format!("{kind}: {what}")),
            ),
            Ok(several) => wrong.push(format!("{kind}: {} results, not one", several.len())),
            Err(refused) => wrong.push(format!("{kind}: {refused}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_titre_stands_in_its_report_beside_the_other_results() -> Result<(), Box<dyn Error>> {
    let results: Vec<Value> = kinds()
        .into_iter()
        .map(|(kind, sent, _)| result("", kind, sent))
        .collect();
    let read = read_back(&results)?;
    let names: Vec<&str> = read
        .iter()
        .filter_map(|one| one["code"]["text"].as_str())
        .collect();
    let sent: Vec<&str> = kinds().iter().map(|(kind, _, _)| *kind).collect();
    assert_eq!(sent, names, "every result of the report comes back");
    Ok(())
}

// NOTE: openEHR RM data_types §DV_QUANTIFIED: magnitude_status is one of "=", "<", ">", "<=", ">=" and
// "~", and R4 quantity-comparator has the middle four alone.
#[test]
fn a_ratio_of_another_application_keeps_what_its_status_says() -> Result<(), Box<dyn Error>> {
    let titre = json!({"valueRatio": {"numerator": {"value": 1}, "denominator": {"value": 128}}});
    let composition = stored(&bundle(&[result("", "Titre", titre)], json!({}), &[]))?;
    let held = |status: &str| -> Result<Value, Box<dyn Error>> {
        let text = composition.to_string();
        let marked = text.replace(
            "\"_type\":\"DV_PROPORTION\"",
            &format!("\"_type\":\"DV_PROPORTION\",\"magnitude_status\":\"{status}\""),
        );
        assert_ne!(text, marked, "the composition holds the ratio");
        let read = observations(&serde_json::from_str(&marked)?)?;
        read.first()
            .cloned()
            .ok_or_else(|| "the result comes back".into())
    };
    let exact = held("=")?;
    assert_eq!(
        Vec::<String>::new(),
        differs(
            &exact,
            &[
                ("/valueRatio/numerator/value", json!(1.0)),
                ("/valueRatio/denominator/value", json!(128.0)),
            ]
        )
    );
    assert!(
        exact.pointer("/valueRatio/numerator/comparator").is_none(),
        "R4 has no comparator for a plain value: {exact}"
    );
    let approximate = held("~")?;
    assert!(
        approximate.get("valueRatio").is_none(),
        "an approximate titre is never an exact one: {approximate}"
    );
    assert_eq!(
        Vec::<String>::new(),
        differs(
            &approximate,
            &[("/dataAbsentReason/coding/0/code", json!("unsupported"))]
        )
    );
    Ok(())
}
