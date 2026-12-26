// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reference range of a result from the message to the record (#3241): the
//! words of the sender under a name of their own, the limits of a number, and
//! never a mix with the laboratory's comment.
//!
//! Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::reports::{nodes, order, stored};

/// The laboratory's comment beside every result.
const REMARK: &str = "Sample slightly haemolytic";

/// What the record says of the range of one analyte: the lower limit and
/// whether it is in the range, the upper one likewise, the range in words and
/// the comment.
fn range_of(analyte: &Value) -> Value {
    let (mut values, mut texts) = (Vec::new(), Vec::new());
    nodes(analyte, "at0001", &mut values);
    nodes(analyte, "at0003", &mut texts);
    let limit = |side: &str| {
        let range = values.first().map(|value| &value["value"]["normal_range"]);
        range.map_or((Value::Null, Value::Null), |range| {
            (
                range[side]["magnitude"].clone(),
                range[format!("{side}_included")].clone(),
            )
        })
    };
    let named = |name: &str| -> Vec<Value> {
        texts
            .iter()
            .filter(|text| text["name"]["value"] == name)
            .map(|text| text["value"]["value"].clone())
            .collect()
    };
    let (low, low_included) = limit("lower");
    let (high, high_included) = limit("upper");
    json!([
        low,
        low_included,
        high,
        high_included,
        named("Reference range"),
        named("Comment")
    ])
}

#[tokio::test]
async fn a_range_keeps_its_words_and_a_number_its_limits_as_the_sender_meant_them()
-> Result<(), Box<dyn Error>> {
    // HL7 v2.5.1 §7.4.2.7: "lower limit-upper limit", "> lower limit", "< upper limit".
    let nothing = Value::Null;
    let cases = [
        ("NM", "5.4", "<5.0", json!([nothing, false, 5.0, false])),
        ("NM", "5.4", "<=5.0", json!([nothing, false, 5.0, true])),
        ("NM", "71", ">60", json!([60.0, false, nothing, false])),
        ("NM", "71", ">=60", json!([60.0, true, nothing, false])),
        ("NM", "4.85", "3.5-5.0", json!([3.5, true, 5.0, true])),
        (
            "NM",
            "4.85",
            "see report",
            json!([nothing, nothing, nothing, nothing]),
        ),
        (
            "ST",
            "4.85",
            "3.5-5.0",
            json!([nothing, nothing, nothing, nothing]),
        ),
    ];
    let mut message = vec![order("FILLED-1")];
    for (index, (kind, value, range, _)) in cases.iter().enumerate() {
        let number = index + 1;
        message.push(format!(
            "OBX|{number}|{kind}|{number}{number}{number}{number}-1^Synthetic {number}^LN||{value}|mmol/L|{range}||||F|||20260925130000+0200"
        ));
        message.push(format!("NTE|1||{REMARK}"));
    }
    let reports = stored(&message).await?;
    let mut analytes = Vec::new();
    for report in &reports {
        nodes(
            report,
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
            &mut analytes,
        );
    }
    let read: Vec<Value> = analytes.into_iter().map(range_of).collect();
    let wanted: Vec<Value> = cases
        .iter()
        .map(|(_, _, range, limits)| {
            let mut wanted = limits.as_array().cloned().unwrap_or_default();
            wanted.extend([json!([range]), json!([REMARK])]);
            Value::Array(wanted)
        })
        .collect();
    assert_eq!(wanted, read, "{reports:?}");
    Ok(())
}
