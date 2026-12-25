// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! How a prescribed medicine is to be taken, into FerroBRIDGE's medication
//! template and back: how often, how much at most, when needed, for how long
//! and at which rate, and in words what the archetypes have no place for.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use core::error::Error;

use fhir_types::codec::Path;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_openehr;
use serde_json::json;

use crate::eu_mpd::REQUEST;
use crate::eu_mpd::program;
use crate::eu_mpd::request;
use crate::eu_mpd::round_trip;
use crate::laws;

/// UCUM.
const UCUM: &str = "http://unitsofmeasure.org";

/// `value` of the UCUM unit `code`.
fn quantity(value: u32, code: &str) -> serde_json::Value {
    json!({ "value": value, "unit": code, "system": UCUM, "code": code })
}

/// Sends the synthetic prescription with the one dosage `dosage` in and
/// returns the dosage that comes back.
fn back(dosage: &serde_json::Value) -> Result<serde_json::Value, Box<dyn Error>> {
    let (program, index) = program(REQUEST)?;
    let mut input = request();
    input
        .as_object_mut()
        .ok_or("the request is no object")?
        .insert("dosageInstruction".to_owned(), json!([dosage]));
    let out = round_trip(&program, &index, input, "MedicationRequest")
        .map_err(|error| format!("{dosage}: {error}"))?;
    match out
        .resource
        .get("dosageInstruction")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
    {
        Some([one]) => Ok(one.clone()),
        other => Err(format!("one dosage went in and {other:?} came back").into()),
    }
}

#[test]
fn a_dose_when_needed_keeps_how_often_and_how_much_at_most() -> Result<(), Box<dyn Error>> {
    let dosage = json!({
        "text": "500 mg when needed, at most four times a day",
        "timing": { "repeat": {
            "frequency": 1, "frequencyMax": 4, "period": 1, "periodUnit": "d"
        }},
        "asNeededBoolean": true,
        "doseAndRate": [{ "doseQuantity": quantity(500, "mg") }],
        "maxDosePerPeriod": {
            "numerator": quantity(2, "g"), "denominator": quantity(1, "d")
        }
    });
    let held = back(&dosage)?;
    for member in [
        "text",
        "timing",
        "asNeededBoolean",
        "doseAndRate",
        "maxDosePerPeriod",
    ] {
        assert_eq!(dosage[member], held[member], "{member}: {held}");
    }
    Ok(())
}

#[test]
fn each_rhythm_with_a_place_comes_back_as_sent() -> Result<(), Box<dyn Error>> {
    for repeat in [
        json!({ "frequency": 3, "period": 1, "periodUnit": "d" }),
        json!({ "frequency": 1, "period": 6, "periodUnit": "h" }),
        json!({ "frequency": 1, "period": 1, "periodUnit": "wk" }),
        json!({ "frequency": 1, "period": 3, "periodUnit": "mo" }),
        json!({ "frequency": 1, "period": 2, "periodUnit": "d" }),
        json!({ "timeOfDay": ["08:00:00", "20:00:00"] }),
        json!({ "frequency": 1, "period": 2, "periodUnit": "d", "timeOfDay": ["08:00:00"] }),
        json!({ "duration": 30, "durationUnit": "min", "frequency": 2, "period": 1, "periodUnit": "d" }),
        json!({ "duration": 2, "durationUnit": "h" }),
    ] {
        let held = back(&json!({
            "timing": { "repeat": repeat },
            "doseAndRate": [{ "doseQuantity": quantity(1, "mg") }]
        }))?;
        assert_eq!(repeat, held["timing"]["repeat"], "{held}");
        assert!(
            held["timing"]["code"].is_null(),
            "no words are needed: {held}"
        );
    }
    Ok(())
}

#[test]
fn a_rhythm_with_no_place_comes_back_in_words_and_never_as_the_dose_alone()
-> Result<(), Box<dyn Error>> {
    for (repeat, words) in [
        (
            json!({ "frequency": 3, "period": 2, "periodUnit": "d" }),
            "3 times per 2 d",
        ),
        (
            json!({ "frequency": 1, "period": 4, "periodMax": 6, "periodUnit": "h" }),
            "1 times per 4 to 6 h",
        ),
        (json!({ "when": ["HS"] }), "when HS"),
        (json!({ "dayOfWeek": ["mon", "thu"] }), "on mon, thu"),
        (json!({ "count": 10 }), "10 times in all"),
        (
            json!({ "boundsPeriod": { "start": "2026-03-02", "end": "2026-03-09" } }),
            "from 2026-03-02; until 2026-03-09",
        ),
    ] {
        let held = back(&json!({
            "timing": { "repeat": repeat },
            "doseAndRate": [{ "doseQuantity": quantity(1, "mg") }]
        }))?;
        assert_eq!(words, held["timing"]["code"]["text"], "{repeat}: {held}");
    }
    Ok(())
}

#[test]
fn a_timing_in_words_comes_back_in_its_words() -> Result<(), Box<dyn Error>> {
    let timing = json!({ "code": { "text": "Morning and evening" } });
    let held = back(&json!({
        "timing": timing,
        "doseAndRate": [{ "doseQuantity": quantity(1, "mg") }]
    }))?;
    assert_eq!(timing, held["timing"], "{held}");
    Ok(())
}

#[test]
fn a_dose_range_and_a_rate_keep_their_values() -> Result<(), Box<dyn Error>> {
    for rate in [
        json!({ "doseRange": { "low": quantity(1, "mg"), "high": quantity(2, "mg") } }),
        json!({ "rateQuantity": quantity(200, "ml/h") }),
    ] {
        let held = back(&json!({ "doseAndRate": [rate] }))?;
        assert_eq!(rate, held["doseAndRate"][0], "{held}");
    }
    Ok(())
}

#[test]
fn what_a_medicine_is_needed_for_comes_back() -> Result<(), Box<dyn Error>> {
    let pain = json!({ "text": "Synthetic pain" });
    let held = back(&json!({
        "asNeededCodeableConcept": pain,
        "doseAndRate": [{ "doseQuantity": quantity(1, "mg") }]
    }))?;
    assert_eq!(pain, held["asNeededCodeableConcept"], "{held}");
    assert!(held["asNeededBoolean"].is_null(), "one of the two: {held}");
    // A medicine taken regularly says so by leaving it out: the archetype holds True alone.
    let regular = back(&json!({
        "asNeededBoolean": false,
        "doseAndRate": [{ "doseQuantity": quantity(1, "mg") }]
    }))?;
    assert!(regular["asNeededBoolean"].is_null(), "{regular}");
    Ok(())
}

#[test]
fn the_overall_directions_reach_the_reader() -> Result<(), Box<dyn Error>> {
    const DIRECTIONS: &str = "Synthetic directions for the whole order";
    let (program, index) = program(REQUEST)?;
    let seams = Seams::default().with_functions(&Library);
    let mut input = request();
    let members = input.as_object_mut().ok_or("the request is an object")?;
    members.remove("medicationReference");
    members.remove("note");
    input["medicationCodeableConcept"] = json!({ "text": "Synthetic medication" });
    for structured in [true, false] {
        let mut sent = input.clone();
        if !structured {
            sent.as_object_mut()
                .ok_or("the request is an object")?
                .remove("dosageInstruction");
        }
        let stored = to_openehr(
            &program,
            &SCHEMAS,
            &index,
            &fhir_types::codec::Value::from_serde_json(sent),
            &seams,
            &laws::defaults(),
            &CallContext::new(),
        )?
        .into_value();
        let mut record = stored.value().clone();
        record
            .pointer_mut("/content/0/activities/0/description/items")
            .and_then(serde_json::Value::as_array_mut)
            .ok_or("the order's items")?
            .push(json!({
                "_type": "ELEMENT",
                "name": { "_type": "DV_TEXT", "value": "Overall directions description" },
                "archetype_node_id": "at0009",
                "value": { "_type": "DV_TEXT", "value": DIRECTIONS }
            }));
        let out = to_fhir(
            &program,
            &SCHEMAS,
            &index,
            &index.accept(record)?,
            &seams,
            &CallContext::new(),
        )?;
        let read = out
            .value()
            .to_serde_json(&mut Path::root("MedicationRequest"))?;
        let held = if structured {
            &read["note"][0]["text"]
        } else {
            &read["dosageInstruction"][0]["text"]
        };
        assert_eq!(DIRECTIONS, held, "structured {structured}: {read}");
    }
    Ok(())
}
