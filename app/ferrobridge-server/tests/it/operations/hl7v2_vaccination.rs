// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped `hl7v2-vaccination` project and its template over Bundles of
//! the shape the HL7 v2 face builds of a VXU message, through the operation
//! the face runs (#3088).
//!
//! Every message, person, number and lot here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::hl7v2_laboratory::{element, nodes, text};

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-vaccination"
);

/// The shipped template.
const TEMPLATES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-vaccination"
);

/// The Bundle of one influenza vaccination, with `more` beside what every one
/// here says.
fn bundle(more: Value) -> Value {
    let mut vaccination = json!({
        "resourceType": "Immunization",
        "meta": {"profile": ["https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-vaccination"]},
        "status": "completed",
        "vaccineCode": {"coding": [{"system": "http://hl7.org/fhir/sid/cvx", "code": "141",
            "display": "Influenza, seasonal, injectable"}]},
        "patient": {"reference": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001"},
        "occurrenceDateTime": "2026-12-04T09:00:00+01:00"});
    if let (Some(vaccination), Value::Object(more)) = (vaccination.as_object_mut(), more) {
        vaccination.extend(more);
    }
    json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000000", "resource": vaccination},
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001",
         "resource": {"resourceType": "Patient"}}]})
}

/// The composition the shipped project makes of `bundle`.
fn stored(bundle: &Value) -> Result<Value, Box<dyn Error>> {
    super::laboratory::map_in(PROJECT, TEMPLATES, (bundle, "Immunization"))?
        .map(|mapped| mapped.composition)
        .map_err(|error| ferrohealth_server::run::chain(&error).into())
}

/// The one action of `composition`.
fn action(composition: &Value) -> Result<&Value, Box<dyn Error>> {
    let mut found = Vec::new();
    nodes(composition, "openEHR-EHR-ACTION.medication.v1", &mut found);
    match found.as_slice() {
        [one] => Ok(one),
        several => Err(format!("{} actions, not one", several.len()).into()),
    }
}

/// The careflow step of `composition`'s action: its code and its name.
fn step(composition: &Value) -> Result<(&str, &str), Box<dyn Error>> {
    let step = &action(composition)?["ism_transition"]["careflow_step"];
    step["defining_code"]["code_string"]
        .as_str()
        .zip(step["value"].as_str())
        .ok_or_else(|| "a careflow step".into())
}

#[test]
fn a_vaccination_has_its_vaccine_dose_lot_maker_site_and_who_gave_it() -> Result<(), Box<dyn Error>>
{
    let composition = stored(&bundle(json!({
        "doseQuantity": {"value": 0.5, "unit": "mL", "system": "http://unitsofmeasure.org",
            "code": "mL"},
        "lotNumber": "LOT-1",
        "expirationDate": "2027-06-30",
        "manufacturer": {"display": "Synthetic Vaccines"},
        "route": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0162",
            "code": "IM", "display": "Intramuscular"}]},
        "site": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0163",
            "code": "LA", "display": "Left Arm"}]},
        "performer": [
            {"function": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0443",
                "code": "OP"}]}, "actor": {"display": "Synthetic Orderer"}},
            {"function": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0443",
                "code": "AP"}]}, "actor": {"display": "Synthetic Nurse",
                "identifier": {"system": "urn:oid:2.999.8", "value": "N-1"}}}]})))?;
    assert_eq!(
        Some("ferrobridge_vaccination.v1.0.0"),
        composition["archetype_details"]["template_id"]["value"].as_str()
    );
    let action = action(&composition)?;
    assert_eq!(
        Some("2026-12-04T09:00:00+01:00"),
        action["time"]["value"].as_str()
    );
    assert_eq!(
        "141",
        text(action, "at0020", "/value/defining_code/code_string")?
    );
    assert_eq!(
        Some(0.5),
        element(action, "at0144")?["value"]["magnitude"].as_f64()
    );
    assert_eq!("mL", text(action, "at0144", "/value/units")?);
    for (id, value) in [
        ("at0150", "LOT-1"),
        ("at0151", "Synthetic Vaccines"),
        ("at0003", "2027-06-30"),
        ("at0147", "Intramuscular"),
        ("at0141", "Left Arm"),
    ] {
        assert_eq!(value, text(action, id, "/value/value")?, "{id}");
    }
    let parts = action["other_participations"]
        .as_array()
        .ok_or("the action has participations")?;
    assert_eq!(1, parts.len(), "who ordered it did not give it: {parts:?}");
    assert_eq!(
        (Some("performer"), Some("Synthetic Nurse")),
        (
            parts[0]["function"]["value"].as_str(),
            parts[0]["performer"]["name"].as_str()
        )
    );
    Ok(())
}

#[test]
fn given_given_in_part_and_not_given_are_three_steps() -> Result<(), Box<dyn Error>> {
    let partial = json!({"isSubpotent": true, "subpotentReason": [{"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/immunization-subpotent-reason",
        "code": "partial"}]}]});
    for (more, expected) in [
        (json!({}), ("at0006", "Dose administered")),
        (partial, ("at0158", "Dose administration aborted")),
        (
            json!({"status": "not-done"}),
            ("at0018", "Dose administration omitted"),
        ),
    ] {
        let composition = stored(&bundle(more))?;
        assert_eq!(expected, step(&composition)?);
    }
    Ok(())
}

#[test]
fn a_refused_vaccination_says_why() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(json!({"status": "not-done",
        "statusReason": {"coding": [{"system": "urn:oid:2.999.9", "code": "00",
            "display": "Parental decision"}]}})))?;
    assert_eq!("at0018", step(&composition)?.0);
    assert_eq!(
        "Parental decision",
        text(action(&composition)?, "at0021", "/value/value")?
    );
    Ok(())
}

#[test]
fn a_vaccination_told_from_history_carries_its_source_with_its_code() -> Result<(), Box<dyn Error>>
{
    let told = stored(&bundle(
        json!({"primarySource": false, "reportOrigin": {"coding": [{
        "system": "urn:oid:2.999.10", "code": "01", "display": "Historical information"}]}}),
    ))?;
    let action_told = action(&told)?;
    assert_eq!(
        "01",
        text(action_told, "at0024", "/value/defining_code/code_string")?
    );
    assert_eq!(
        "Historical information",
        text(action_told, "at0024", "/value/value")?
    );
    let given = stored(&bundle(json!({"primarySource": true})))?;
    let mut comments = Vec::new();
    nodes(action(&given)?, "at0024", &mut comments);
    assert!(comments.is_empty(), "a new record names no other source");
    Ok(())
}

#[test]
fn a_vaccination_entered_in_error_makes_no_composition() -> Result<(), Box<dyn Error>> {
    let mapped = super::laboratory::map_in(
        PROJECT,
        TEMPLATES,
        (
            &bundle(json!({"status": "entered-in-error"})),
            "Immunization",
        ),
    )?;
    assert!(mapped.is_err(), "nothing says that a vaccine was given");
    Ok(())
}

#[test]
fn a_vaccine_without_a_code_is_a_text() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(
        json!({"vaccineCode": {"text": "Synthetic vaccine"}, "note": [{"text": "Left arm sore"}]}),
    ))?;
    let action = action(&composition)?;
    for (id, value) in [("at0020", "Synthetic vaccine"), ("at0024", "Left arm sore")] {
        assert_eq!("DV_TEXT", text(action, id, "/value/_type")?, "{id}");
        assert_eq!(value, text(action, id, "/value/value")?, "{id}");
    }
    Ok(())
}

/// The vaccination with `more`, stored and read back as FHIR.
fn read_back(more: Value) -> Result<Value, Box<dyn Error>> {
    read_back_of(&bundle(more))
}

/// The vaccination of `bundle`, stored and read back as FHIR.
fn read_back_of(bundle: &Value) -> Result<Value, Box<dyn Error>> {
    let composition = stored(bundle)?;
    let answer = super::laboratory::to_fhir_in(
        (PROJECT, TEMPLATES, "ferrobridge_vaccination.opt"),
        "ferrobridge_hl7v2_vaccination.context",
        &composition,
    )?
    .map_err(|error| ferrohealth_server::run::chain(&error))?;
    let answer =
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?;
    let vaccinations: Vec<Value> = answer["entry"]
        .as_array()
        .ok_or("the answer has entries")?
        .iter()
        .map(|entry| entry["resource"].clone())
        .filter(|resource| resource["resourceType"] == "Immunization")
        .collect();
    match vaccinations.as_slice() {
        [one] => Ok(one.clone()),
        several => Err(format!("{} vaccinations, not one", several.len()).into()),
    }
}

#[test]
fn each_step_comes_back_as_the_status_that_was_sent() -> Result<(), Box<dyn Error>> {
    let partial = json!({"isSubpotent": true, "subpotentReason": [{"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/immunization-subpotent-reason",
        "code": "partial"}]}]});
    for (more, status, in_part) in [
        (json!({}), "completed", None),
        (partial, "completed", Some("partial")),
        (json!({"status": "not-done"}), "not-done", None),
    ] {
        let read = read_back(more)?;
        assert_eq!(status, read["status"], "{read}");
        assert_eq!(
            in_part,
            read.pointer("/subpotentReason/0/coding/0/code")
                .and_then(Value::as_str),
            "{read}"
        );
        assert_eq!(
            in_part.map(|_| true),
            read["isSubpotent"].as_bool(),
            "{read}"
        );
    }
    Ok(())
}

#[test]
fn what_a_vaccination_says_comes_back() -> Result<(), Box<dyn Error>> {
    let read = read_back(json!({
        "lotNumber": "LOT-1",
        "route": {"coding": [{"system": "urn:oid:2.999.11", "code": "IM",
            "display": "Intramuscular"}]},
        "site": {"coding": [{"system": "urn:oid:2.999.12", "code": "LA",
            "display": "Left arm"}]},
        "doseQuantity": {"value": 0.5, "unit": "mL",
            "system": "http://unitsofmeasure.org", "code": "mL"}}))?;
    for (path, wanted) in [
        ("/vaccineCode/coding/0/code", json!("141")),
        (
            "/vaccineCode/coding/0/system",
            json!("http://hl7.org/fhir/sid/cvx"),
        ),
        ("/lotNumber", json!("LOT-1")),
        ("/route/coding/0/code", json!("IM")),
        ("/site/coding/0/code", json!("LA")),
        ("/doseQuantity/value", json!(0.5)),
        ("/doseQuantity/code", json!("mL")),
    ] {
        assert_eq!(Some(&wanted), read.pointer(path), "{path}: {read}");
    }
    assert!(
        read["occurrenceDateTime"]
            .as_str()
            .is_some_and(|time| time.starts_with("2026-12-04T09:00:00")),
        "{read}"
    );
    let refused = read_back(json!({"status": "not-done",
        "statusReason": {"coding": [{"system": "urn:oid:2.999.9", "code": "00",
            "display": "Parental decision"}]}}))?;
    assert_eq!(
        Some("00"),
        refused
            .pointer("/statusReason/coding/0/code")
            .and_then(Value::as_str),
        "{refused}"
    );
    Ok(())
}

#[test]
fn a_note_and_a_source_come_back_as_what_they_were() -> Result<(), Box<dyn Error>> {
    let noted = read_back(json!({"primarySource": true, "note": [{"text": "Left arm sore"}]}))?;
    assert_eq!(
        Some("Left arm sore"),
        noted.pointer("/note/0/text").and_then(Value::as_str),
        "{noted}"
    );
    assert!(noted.get("reportOrigin").is_none(), "{noted}");
    assert!(noted.get("primarySource").is_none(), "{noted}");
    let told = read_back(json!({"primarySource": false, "reportOrigin": {"coding": [{
        "system": "urn:oid:2.999.10", "code": "01", "display": "Historical information"}]}}))?;
    assert_eq!(Some(false), told["primarySource"].as_bool(), "{told}");
    assert_eq!(
        Some("01"),
        told.pointer("/reportOrigin/coding/0/code")
            .and_then(Value::as_str),
        "{told}"
    );
    assert!(told.get("note").is_none(), "{told}");
    Ok(())
}

#[test]
fn the_place_of_a_vaccination_comes_back_with_its_country() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(json!({
        "contained": [{"resourceType": "Location", "id": "place",
            "name": "Synthetic clinic, Ward 3", "address": {"line": ["1 Test Street"],
                "city": "Test City", "district": "Test County", "country": "MA"},
            "description": "North wing",
            "managingOrganization": {"identifier": {"system": "urn:ietf:rfc:3986",
                "value": "urn:oid:2.999.7"}}}],
        "location": {"reference": "#place"}})))?;
    let answer = super::laboratory::to_fhir_in(
        (PROJECT, TEMPLATES, "ferrobridge_vaccination.opt"),
        "ferrobridge_hl7v2_vaccination.context",
        &composition,
    )?
    .map_err(|error| ferrohealth_server::run::chain(&error))?;
    let answer =
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?;
    let place = answer["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| &entry["resource"])
        .find(|resource| resource["resourceType"] == "Location")
        .ok_or_else(|| format!("a place: {answer}"))?;
    assert_eq!("Synthetic clinic, Ward 3", place["name"]);
    assert_eq!("1 Test Street", place["address"]["line"][0]);
    assert_eq!("Test City", place["address"]["city"]);
    assert_eq!("Test County", place["address"]["district"]);
    assert_eq!("North wing", place["description"]);
    assert_eq!(
        json!({"system": "urn:ietf:rfc:3986", "value": "urn:oid:2.999.7"}),
        place["managingOrganization"]["identifier"]
    );
    assert_eq!("MA", place["address"]["country"]);
    Ok(())
}

#[test]
fn the_vaccine_who_gave_it_and_the_dose_in_words_come_back() -> Result<(), Box<dyn Error>> {
    let read = read_back(json!({
        "manufacturer": {"display": "Synthetic Vaccines"},
        "expirationDate": "2027-06-30",
        "reasonCode": [{"coding": [{"system": "urn:oid:2.999.13", "code": "R-1",
            "display": "Synthetic indication"}]}],
        "performer": [{
            "function": {"coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/v2-0443", "code": "AP"}]},
            "actor": {"display": "Nora Nurse"}}],
        "doseQuantity": {"extension": [{
            "url": "http://hl7.org/fhir/StructureDefinition/originalText",
            "valueString": "0.5"}]}}))?;
    for (path, wanted) in [
        ("/manufacturer/display", "Synthetic Vaccines"),
        ("/reasonCode/0/coding/0/code", "R-1"),
        ("/performer/0/actor/display", "Nora Nurse"),
        ("/doseQuantity/extension/0/valueString", "0.5"),
    ] {
        assert_eq!(
            Some(wanted),
            read.pointer(path).and_then(Value::as_str),
            "{path}: {read}"
        );
    }
    assert!(
        read["expirationDate"]
            .as_str()
            .is_some_and(|date| date.starts_with("2027-06-30")),
        "{read}"
    );
    Ok(())
}

#[test]
fn a_reason_beside_a_dose_that_was_given_reads_as_no_refusal() -> Result<(), Box<dyn Error>> {
    let read = read_back(json!({"statusReason": {"text": "A synthetic reason"}}))?;
    assert_eq!("completed", read["status"], "{read}");
    assert!(read.get("statusReason").is_none(), "{read}");
    Ok(())
}

#[test]
fn a_date_in_words_comes_back_as_the_words_and_as_no_date() -> Result<(), Box<dyn Error>> {
    let mut sent = bundle(json!({"occurrenceString": "as a child"}));
    if let Some(members) = sent["entry"][0]["resource"].as_object_mut() {
        members.remove("occurrenceDateTime");
    }
    let read = read_back_of(&sent)?;
    assert_eq!("as a child", read["occurrenceString"], "{read}");
    for member in ["occurrenceDateTime", "_occurrenceDateTime"] {
        assert!(read.get(member).is_none(), "{read}");
    }
    Ok(())
}
