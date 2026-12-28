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

use serde_json::Value;

use super::reports::{answered, message, nodes, order, started};
use super::segments;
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
