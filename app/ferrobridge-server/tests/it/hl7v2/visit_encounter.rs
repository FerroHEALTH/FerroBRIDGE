// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `Encounter` that is stored of a visit: what a message names from the
//! message, and every other part as it stands in the record.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use ferrobridge_hl7v2::decode::{self, Charset};
use ferrobridge_hl7v2::parse::Message;
use ferrobridge_server::hl7v2::visit::encounter::merged;
use ferrobridge_server::hl7v2::visit::read::Edit;
use ferrobridge_server::identity::visit::{TimeSource, VisitField};
use fhir_types::codec::Value;
use serde_json::json;
use std::collections::BTreeMap;
use std::error::Error;

/// Returns a transfer whose PV1 holds `fields` from PV1-2 on.
fn message(fields: &str) -> Result<Message, Box<dyn Error>> {
    let text = [
        "MSH|^~\\&|ADMIT|NORTHHOSP|EHR|SOUTH|20260301100000+0000||ADT^A02|MSG-2|P|2.4",
        "EVN|A02|20260301100000+0000",
        "PID|1||PAT-0002^^^NORTHHOSP^MR||Doe^Anna",
        &format!("PV1|1|{fields}"),
    ]
    .join("\r");
    let decoded = decode::decode(text.as_bytes(), Charset::Ascii)?;
    Ok(ferrobridge_hl7v2::parse::lex::lex(&decoded.text, decoded.charset)?.message)
}

/// Returns what the maps wrote of the message.
fn told() -> Value {
    Value::from_serde_json(json!({
        "resourceType": "Encounter",
        "status": "in-progress",
        "class": {"code": "EMER"},
        "subject": {"reference": "urn:uuid:patient"},
        "identifier": [{"value": "VISIT-0001"}],
        "location": [{"location": {"reference": "urn:uuid:bed"}, "status": "active"}]
    }))
}

/// Returns the visit as the record holds it.
fn standing() -> Value {
    Value::from_serde_json(json!({
        "resourceType": "Encounter",
        "id": "encounter-1",
        "status": "in-progress",
        "class": {"code": "IMP"},
        "period": {"start": "2026-03-01T09:00:00+00:00"},
        "location": [{"location": {"display": "W1, 101, A"}, "status": "active"}],
        "participant": [
            {"type": [{"coding": [{"code": "ATND"}]}], "individual": {"display": "Attender One"}},
            {"type": [{"coding": [{"code": "REF"}]}], "individual": {"display": "Referrer One"}}
        ]
    }))
}

/// Returns `value` as JSON.
fn shown(value: &Value) -> Result<serde_json::Value, Box<dyn Error>> {
    Ok(serde_json::from_slice(&serde_json::to_vec(value)?)?)
}

#[test]
fn a_transfer_changes_the_place_and_leaves_the_rest() -> Result<(), Box<dyn Error>> {
    let edits = BTreeMap::from([(VisitField::Place, Edit::Take)]);
    let merged = merged(
        &message("I|W2^202^B^NORTHHOSP")?,
        (&told(), Some(&standing())),
        &edits,
    );
    let merged = shown(&merged)?;
    assert_eq!(
        json!([{"location": {"display": "W2, 202, B"}, "status": "active"}]),
        merged["location"]
    );
    let stands = shown(&standing())?;
    for part in ["class", "period", "participant", "status"] {
        assert_eq!(stands[part], merged[part], "{part}");
    }
    assert_eq!(json!([{"value": "VISIT-0001"}]), merged["identifier"]);
    Ok(())
}

#[test]
fn an_end_is_set_and_taken_away() -> Result<(), Box<dyn Error>> {
    let ended = Edit::Time {
        text: String::from("2026-03-01T12:00:00+00:00"),
        source: TimeSource::Occurred,
    };
    let discharged = merged(
        &message("I|W1")?,
        (&told(), Some(&standing())),
        &BTreeMap::from([(VisitField::End, ended)]),
    );
    let read = shown(&discharged)?;
    assert_eq!(
        json!({"start": "2026-03-01T09:00:00+00:00", "end": "2026-03-01T12:00:00+00:00"}),
        read["period"]
    );
    assert_eq!(json!("finished"), read["status"]);
    let open = merged(
        &message("I|W1")?,
        (&told(), Some(&discharged)),
        &BTreeMap::from([(VisitField::End, Edit::Clear)]),
    );
    let read = shown(&open)?;
    assert_eq!(
        json!({"start": "2026-03-01T09:00:00+00:00"}),
        read["period"]
    );
    assert_eq!(json!("in-progress"), read["status"]);
    Ok(())
}

#[test]
fn a_new_doctor_replaces_the_one_in_the_same_part_alone() -> Result<(), Box<dyn Error>> {
    let merged = merged(
        &message("I|W1||||D-9^Two^Attender^^^^^^HOSPDOC")?,
        (&told(), Some(&standing())),
        &BTreeMap::from([(VisitField::Attending, Edit::Take)]),
    );
    let merged = shown(&merged)?;
    let names: Vec<Option<&str>> = merged["participant"]
        .as_array()
        .ok_or("the visit has clinicians")?
        .iter()
        .map(|part| part["individual"]["display"].as_str())
        .collect();
    assert_eq!(vec![Some("Attender Two"), Some("Referrer One")], names);
    assert_eq!(
        json!({"system": "HOSPDOC", "value": "D-9"}),
        merged["participant"][0]["individual"]["identifier"]
    );
    Ok(())
}

#[test]
fn a_part_that_is_cleared_is_not_stored() -> Result<(), Box<dyn Error>> {
    let merged = merged(
        &message("I|\"\"")?,
        (&told(), Some(&standing())),
        &BTreeMap::from([
            (VisitField::Place, Edit::Clear),
            (VisitField::Attending, Edit::Clear),
            (VisitField::Referring, Edit::Clear),
        ]),
    );
    let merged = shown(&merged)?;
    assert_eq!(None, merged.get("location"));
    assert_eq!(None, merged.get("participant"));
    Ok(())
}

#[test]
fn a_code_nobody_translated_is_kept_as_the_sender_wrote_it() -> Result<(), Box<dyn Error>> {
    let told = Value::from_serde_json(json!({
        "resourceType": "Encounter",
        "status": "unknown",
        "class": {"extension": [{
            "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode": "unknown"
        }]}
    }));
    let edits = BTreeMap::from([
        (VisitField::Class, Edit::Take),
        (VisitField::AdmissionType, Edit::Take),
    ]);
    let merged = merged(&message("KL^Day clinic|W2|7")?, (&told, None), &edits);
    let shown = shown(&merged)?;
    assert_eq!(
        json!({
            "system": "http://terminology.hl7.org/CodeSystem/v2-0004",
            "code": "KL",
            "display": "Day clinic"
        }),
        shown["class"]
    );
    assert_eq!(
        json!([{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v2-0007", "code": "7", "display": "7"}]}]),
        shown["type"]
    );
    Ok(())
}

#[test]
fn a_death_stands_until_a_message_takes_it_back() -> Result<(), Box<dyn Error>> {
    let transfer = message("I|W2")?;
    let death = |edit| BTreeMap::from([(VisitField::Death, edit)]);
    let died = death(Edit::Time {
        text: String::from("2026-03-01T08:00:00+00:00"),
        source: TimeSource::Stated,
    });
    let first = merged(&transfer, (&told(), Some(&standing())), &died);
    let stated = json!([{
        "url": "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-visit-death",
        "valueDateTime": "2026-03-01T08:00:00+00:00"
    }]);
    assert_eq!(stated, shown(&first)?["extension"]);

    let moved = BTreeMap::from([(VisitField::Place, Edit::Take)]);
    let second = merged(&transfer, (&told(), Some(&first)), &moved);
    assert_eq!(stated, shown(&second)?["extension"]);

    let back = merged(&transfer, (&told(), Some(&second)), &death(Edit::Clear));
    assert_eq!(None, shown(&back)?.get("extension"));

    let untimed = merged(&transfer, (&told(), None), &death(Edit::Take));
    assert_eq!(
        json!("unknown"),
        shown(&untimed)?["extension"][0]["valueCode"]
    );
    Ok(())
}

#[test]
fn a_reason_without_a_code_system_is_a_text() -> Result<(), Box<dyn Error>> {
    let coded = json!({"system": "http://example.org/reasons", "code": "R1"});
    let told = Value::from_serde_json(json!({
        "resourceType": "Encounter",
        "reasonCode": [
            {"coding": [{"code": "7", "display": "Synthetic reason"}]},
            {"coding": [coded], "text": "As said"}
        ]
    }));
    let edits = BTreeMap::from([(VisitField::Reason, Edit::Take)]);
    let shown = shown(&merged(&message("I|W2")?, (&told, None), &edits))?;
    assert_eq!(
        json!([{"text": "Synthetic reason"}, {"coding": [coded], "text": "As said"}]),
        shown["reasonCode"]
    );
    assert_eq!(
        json!("U"),
        shown["class"]["code"],
        "no message gave a class"
    );
    Ok(())
}

#[test]
fn a_code_of_a_system_of_the_senders_own_reads_back_as_a_class() -> Result<(), Box<dyn Error>> {
    let own = json!({"system": "http://example.org/classes", "code": "KL"});
    let told = Value::from_serde_json(json!({
        "resourceType": "Encounter",
        "class": own,
        "type": [{"coding": [own]}]
    }));
    let edits = BTreeMap::from([
        (VisitField::Class, Edit::Take),
        (VisitField::AdmissionType, Edit::Take),
    ]);
    let shown = shown(&merged(&message("KL|W2|7")?, (&told, None), &edits))?;
    assert_eq!(
        json!({"system": "http://terminology.hl7.org/CodeSystem/v2-0004", "code": "KL", "display": "KL"}),
        shown["class"]
    );
    assert_eq!(
        json!([{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v2-0007", "code": "7", "display": "7"}]}]),
        shown["type"]
    );
    Ok(())
}

#[test]
fn a_place_and_a_code_are_kept_whole_with_a_separator_in_them() -> Result<(), Box<dyn Error>> {
    let edits = BTreeMap::from([
        (VisitField::Class, Edit::Take),
        (VisitField::Place, Edit::Take),
    ]);
    let empty = Value::from_serde_json(json!({"resourceType": "Encounter"}));
    let place = "Eye & ear^12&2.999.4&ISO^B^^^^^^Left & back & high";
    let fields = format!("KL^Day & night|{place}");
    let shown = shown(&merged(&message(&fields)?, (&empty, None), &edits))?;
    assert_eq!(json!("Day & night"), shown["class"]["display"]);
    let own = message("KL^^^^^^^^Night clinic|W1")?;
    let own = self::shown(&merged(&own, (&empty, None), &edits))?;
    assert_eq!(json!("Night clinic"), own["class"]["display"]);
    assert_eq!(
        json!("Eye & ear, 12, B, Left & back & high"),
        shown["location"][0]["location"]["display"]
    );
    Ok(())
}

#[test]
fn a_class_in_words_alone_is_kept_and_found_again() -> Result<(), Box<dyn Error>> {
    let edits = BTreeMap::from([
        (VisitField::Class, Edit::Take),
        (VisitField::AdmissionType, Edit::Take),
    ]);
    let empty = Value::from_serde_json(json!({"resourceType": "Encounter"}));
    let opened = merged(
        &message("^Day  clinic|W1|^^^^^^^^By  appointment")?,
        (&empty, None),
        &edits,
    );
    let coding = |table: &str, code: &str, display: &str| {
        json!({
            "system": format!("http://terminology.hl7.org/CodeSystem/{table}"),
            "code": code,
            "display": display
        })
    };
    let first = shown(&opened)?;
    assert_eq!(
        coding("v2-0004", "Day clinic", "Day  clinic"),
        first["class"]
    );
    assert_eq!(
        json!([{"coding": [coding("v2-0007", "By appointment", "By  appointment")]}]),
        first["type"]
    );
    let moved = merged(
        &message("|W2")?,
        (&empty, Some(&opened)),
        &BTreeMap::from([(VisitField::Place, Edit::Take)]),
    );
    let moved = shown(&moved)?;
    assert_eq!(first["class"], moved["class"]);
    assert_eq!(first["type"], moved["type"]);
    Ok(())
}
