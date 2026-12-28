// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number without a unit (OBX-6 empty) from the message to the record and back (#3055): an
//! INR and a pH have none, and a potassium and an albumin/creatinine ratio lost theirs on the
//! way.
//!
//! HL7 v2.5.1 §7.4.2.6 asks a unit of a value "measured on a continuous scale" alone, and the
//! message does not say which of the two it is. Every person, number and result here is
//! invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::sources::Sources;
use ferrobridge_server::sources::document::Document;
use ferrobridge_server::sources::store::Commit;
use serde_json::Value;

use super::reports::{
    answered, compositions, message, nodes, order, reporting, started, started_as,
};
use super::{Serving, Wiring, face_settings, segments};
use crate::operations::hl7v2_laboratory_out::observations_of;

/// What the sender is told of a number without a unit.
const NO_UNIT: &str = "this number has no unit";

/// The results of one report as a laboratory sends them. The first five have no unit.
fn results() -> Vec<String> {
    let when = "|||F|||20260925130000+0200";
    vec![
        order("FILLED-1"),
        format!("OBX|1|NM|34714-6^INR^LN||2.4||0.8-1.2|H{when}"),
        format!("OBX|2|NM|2744-1^pH^LN||7.41||7.35-7.45|N{when}"),
        format!("OBX|3|NM|9318-7^Albumin/creatinine ratio^LN||1.8||<3.5|N{when}"),
        format!("OBX|4|NM|2823-3^Potassium^LN||5.40|||{when}"),
        format!("OBX|5|SN|1988-5^CRP^LN||<^0.8|||{when}"),
        format!("OBX|6|NM|2951-2^Sodium^LN||140|mmol/L|135-145|N{when}"),
        format!("OBX|7|SN|22461-8^Synthetic titre^LN||^1^:^80|||{when}"),
        format!("OBX|8|NM|6301-6^INR^LN||1.10|^^UCUM|0.8-1.2|N{when}"),
    ]
}

/// Returns the place of each result that `ack` says has no unit.
fn told(ack: &str) -> Vec<String> {
    let errors = segments(ack, "ERR");
    let errors = errors.iter().filter(|error| error.contains(NO_UNIT));
    errors
        .flat_map(|error| error.split('|').nth(2).unwrap_or_default().split('~'))
        .map(String::from)
        .collect()
}

#[tokio::test]
async fn a_number_without_a_unit_is_stored_as_a_text_that_says_so() -> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&results()).await?;
    let [report] = reports.as_slice() else {
        return Err(format!("{} reports, not one", reports.len()).into());
    };
    let mut analytes = Vec::new();
    nodes(
        report,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        &mut analytes,
    );
    let first = |analyte: &Value, id: &str| {
        let mut found = Vec::new();
        nodes(analyte, id, &mut found);
        found
            .first()
            .map_or(Value::Null, |node| node["value"].clone())
    };
    let values: Vec<Value> = analytes.iter().map(|one| first(one, "at0001")).collect();
    let [inr, ph, ratio, potassium, crp, sodium, titre, named] = values.as_slice() else {
        return Err(format!("{} values, not eight: {report}", values.len()).into());
    };
    for (value, text) in [
        (inr, "2.4 (no unit given)"),
        (ph, "7.41 (no unit given)"),
        (ratio, "1.8 (no unit given)"),
        (potassium, "5.40 (no unit given)"),
        (crp, "<0.8 (no unit given)"),
        // A coding system without a unit names none.
        (named, "1.10 (no unit given)"),
    ] {
        assert_eq!(Some(text), value["value"].as_str(), "{value}");
        assert!(value.get("units").is_none(), "no unit is made up: {value}");
        assert!(value.get("magnitude").is_none(), "{value}");
    }
    assert_eq!(
        (Some(140.0), Some("mmol/L")),
        (sodium["magnitude"].as_f64(), sodium["units"].as_str()),
        "{sodium}"
    );
    assert_eq!(
        (Some(1.0), Some(80.0)),
        (titre["numerator"].as_f64(), titre["denominator"].as_f64()),
        "a titre needs no unit: {titre}"
    );
    // The range in the words of the sender and its flag stay with the number.
    let inr = analytes.first().ok_or("the INR")?;
    assert_eq!(Some("0.8-1.2"), first(inr, "at0003")["value"].as_str());
    assert_ne!(Value::Null, first(inr, "at0004"), "its flag: {inr}");

    let places = [1, 2, 3, 4, 5, 8].map(|place| format!("OBX^{place}^6"));
    assert_eq!(places.to_vec(), told(&ack), "{ack}");
    let errors = segments(&ack, "ERR");
    assert!(
        errors
            .iter()
            .all(|error| error.split('|').nth(4) == Some("W")),
        "warnings and no error: {ack}"
    );
    Ok(())
}

#[tokio::test]
async fn a_fhir_reader_sees_that_no_unit_was_given() -> Result<(), Box<dyn Error>> {
    let (_, reports) = answered(&results()).await?;
    let report = reports.first().ok_or("a report")?;
    let observations = observations_of(report)?;
    let inr = observations.first().ok_or("the INR")?;
    assert_eq!(Some("2.4 (no unit given)"), inr["valueString"].as_str());
    assert!(inr.get("valueQuantity").is_none(), "{inr}");
    assert_eq!(
        Some("0.8-1.2"),
        inr["referenceRange"][0]["text"].as_str(),
        "{inr}"
    );
    assert!(inr["referenceRange"][0].get("low").is_none(), "{inr}");
    Ok(())
}

#[tokio::test]
async fn a_trial_tells_of_a_number_without_a_unit_too() -> Result<(), Box<dyn Error>> {
    let (running, source) = started().await?;
    let sent = message("2.5.1", &results());
    let tried = super::trial::tried(&running, &source, &sent).await?;
    assert!(tried.refused.is_none(), "{tried:?}");
    let losses = tried.losses.iter();
    let losses: Vec<&str> = losses
        .filter(|loss| loss.what.contains(NO_UNIT))
        .map(|loss| loss.at.as_str())
        .collect();
    assert_eq!(
        vec!["OBX[1]-6, OBX[2]-6, OBX[3]-6, OBX[4]-6, OBX[5]-6, OBX[8]-6"],
        losses
    );
    running.stop().await
}

/// The answer to a message with `results`, from a source that names the INR and the pH as
/// tests without a unit, and its one report.
async fn named(results: &[String]) -> Result<(String, Value), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["tests_without_unit"] = serde_json::json!([
        { "code": "34714-6", "system": "LN" },
        { "code": "2744-1", "system": "LN" },
        { "code": "1988-5", "system": "LN" },
        { "code": "22461-8", "system": "LN" },
        { "code": "2951-2", "system": "LN" },
        { "code": "2823-3", "system": "L" },
    ]);
    let (running, _) = started_as(lane).await?;
    let ack = running.send(&message("2.5.1", results)).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let mut reports = compositions(&running).await?;
    assert_eq!(1, reports.len(), "{ack}");
    running.stop().await?;
    Ok((ack, reports.remove(0)))
}

/// The magnitude, the unit, the bound and the text of a value.
type Held<'r> = (
    Option<f64>,
    Option<&'r str>,
    Option<&'r str>,
    Option<&'r str>,
);

/// Returns the magnitude, the unit, the bound and the text of the value of each analyte of
/// `report`.
fn values(report: &Value) -> Vec<Held<'_>> {
    let mut found = Vec::new();
    nodes(report, "at0001", &mut found);
    let values = found.iter().filter(|node| node["_type"] == "ELEMENT");
    values
        .map(|node| {
            let value = &node["value"];
            (
                value["magnitude"].as_f64(),
                value["units"].as_str(),
                value["magnitude_status"].as_str(),
                value["value"].as_str(),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_test_the_source_does_not_name_stays_a_text() -> Result<(), Box<dyn Error>> {
    // The potassium is named under another coding system, and the ratio not at all.
    let (ack, report) = named(&results()).await?;
    let text = |words| (None, None, None, Some(words));
    let held = values(&report);
    assert!(held.contains(&text("1.8 (no unit given)")), "{held:?}");
    assert!(held.contains(&text("5.40 (no unit given)")), "{held:?}");
    let places = [3, 4, 8].map(|place| format!("OBX^{place}^6"));
    assert_eq!(places.to_vec(), told(&ack), "{ack}");
    Ok(())
}

#[tokio::test]
async fn a_test_the_source_names_is_a_quantity_without_a_dimension() -> Result<(), Box<dyn Error>> {
    let (ack, report) = named(&results()).await?;
    let held = values(&report);
    let number = |number, unit, bound| (Some(number), Some(unit), bound, None);
    for value in [
        number(2.4, "1", None),
        number(7.41, "1", None),
        number(0.8, "1", Some("<")),
        // A unit the sender gives stands, whatever the source names.
        number(140.0, "mmol/L", None),
    ] {
        assert!(held.contains(&value), "{value:?}: {held:?}");
    }
    let told = told(&ack);
    for silent in [1, 2, 5, 6, 7] {
        let place = format!("OBX^{silent}^6");
        assert!(!told.contains(&place), "no warning at {place}: {ack}");
    }
    let mut inr = Vec::new();
    nodes(
        &report,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        &mut inr,
    );
    let range = &inr.first().ok_or("the INR")?.to_string();
    assert!(range.contains("normal_range"), "its limits: {range}");

    let observations = observations_of(&report)?;
    let quantity = &observations.first().ok_or("the INR")?["valueQuantity"];
    assert_eq!(
        (Some(2.4), Some("1"), Some("http://unitsofmeasure.org")),
        (
            quantity["value"].as_f64(),
            quantity["code"].as_str(),
            quantity["system"].as_str()
        ),
        "{quantity}"
    );
    Ok(())
}

#[tokio::test]
async fn the_source_keeps_the_tests_that_came_without_a_unit() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let sources = Arc::new(Sources::open(&store, None)?);
    let mut lane = face_settings(true);
    reporting(&mut lane);
    lane.source()["tests_without_unit"] =
        serde_json::json!([{ "code": "34714-6", "system": "LN" }]);
    let write = Write {
        name: String::from("northlab"),
        kind: Kind::Mllp,
        enabled: true,
        document: lane.source().clone(),
    };
    let document = Document::read(Kind::Mllp, &write.document)?;
    let commit = Commit {
        committer: "operator",
        reason: "a test",
    };
    let source = sources.store().create(&write, &document, commit).await?;
    let kept = sources.store().unitless_tests();
    assert!(kept.of(source.id).await?.is_empty(), "none came yet");

    let (running, _) = started().await?;
    let wiring: Wiring = (lane.listeners, sources, None, None);
    let facade = Arc::clone(&running.facade);
    let tests = kept.clone();
    let serving = Serving::start_as(facade, wiring, None, |face| {
        face.with_unitless_tests(Some(tests))
    })
    .await?;
    let ack = serving.send(&message("2.5.1", &results())).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let found = kept.of(source.id).await?;
    let found: Vec<_> = found
        .iter()
        .map(|test| (test.system.as_str(), test.code.as_str(), test.messages))
        .collect();
    // The named INR is none of them, and neither is a sodium with its unit.
    let expected = ["1988-5", "2744-1", "2823-3", "6301-6", "9318-7"].map(|code| ("LN", code, 1));
    assert_eq!(expected.as_slice(), found.as_slice());
    serving.stop().await?;
    running.stop().await
}
