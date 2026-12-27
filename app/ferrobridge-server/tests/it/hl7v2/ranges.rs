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

use super::reports::{message, nodes, order, started, stored};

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

/// One OBX-7 stands beside every value of its OBX-5 (HL7 v2.5.1 §7.4.2.5 and §7.4.2.7): each number
/// has the limits and the words stand once. An interval is no number to hold against them.
#[tokio::test]
async fn every_number_of_one_result_has_the_limits_and_an_interval_has_none()
-> Result<(), Box<dyn Error>> {
    let reports = stored(&[
        order("FILLED-1"),
        String::from(
            "OBX|1|NM|1111-1^Synthetic 1^LN||5.1~5.9|mmol/L|3.5-5.6||||F|||20260925130000+0200",
        ),
        String::from(
            "OBX|2|SN|2222-2^Synthetic 2^LN||^5~^10^-^20|mg/L|3-25||||F|||20260925130000+0200",
        ),
    ])
    .await?;
    let mut analytes = Vec::new();
    for report in &reports {
        nodes(
            report,
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
            &mut analytes,
        );
    }
    let of_test = |code: &str| {
        analytes.iter().copied().find(|analyte| {
            let mut names = Vec::new();
            nodes(analyte, "at0024", &mut names);
            names
                .iter()
                .any(|name| name["value"]["defining_code"]["code_string"] == code)
        })
    };
    let numbers = of_test("1111-1").ok_or("the numbers are stored")?;
    let (mut values, mut texts) = (Vec::new(), Vec::new());
    nodes(numbers, "at0001", &mut values);
    nodes(numbers, "at0003", &mut texts);
    let read: Vec<Value> = values
        .iter()
        .map(|value| {
            let (value, range) = (&value["value"], &value["value"]["normal_range"]);
            json!([
                value["magnitude"],
                range["lower"]["magnitude"],
                range["lower"]["units"],
                range["upper"]["magnitude"],
                range["upper"]["units"],
            ])
        })
        .collect();
    assert_eq!(
        vec![
            json!([5.1, 3.5, "mmol/L", 5.6, "mmol/L"]),
            json!([5.9, 3.5, "mmol/L", 5.6, "mmol/L"]),
        ],
        read,
        "{numbers}"
    );
    let words: Vec<&Value> = texts
        .iter()
        .filter(|text| text["name"]["value"] == "Reference range")
        .map(|text| &text["value"]["value"])
        .collect();
    assert_eq!(vec!["3.5-5.6"], words, "{numbers}");

    let mixed = of_test("2222-2").ok_or("the number and the interval are stored")?;
    let mut values = Vec::new();
    nodes(mixed, "at0001", &mut values);
    let intervals: Vec<&Value> = values
        .iter()
        .map(|value| &value["value"])
        .filter(|value| value.get("lower").is_some())
        .collect();
    let [interval] = intervals.as_slice() else {
        return Err(format!("{} intervals, not one: {mixed}", intervals.len()).into());
    };
    assert_eq!(
        (Some(10.0), Some(20.0)),
        (
            interval["lower"]["magnitude"].as_f64(),
            interval["upper"]["magnitude"].as_f64()
        )
    );
    assert!(interval.get("normal_range").is_none(), "{interval}");

    let numbers: Vec<Value> = values
        .iter()
        .map(|value| &value["value"])
        .filter(|value| value.get("magnitude").is_some())
        .map(|value| {
            let range = &value["normal_range"];
            json!([
                value["magnitude"],
                range["lower"]["magnitude"],
                range["upper"]["magnitude"]
            ])
        })
        .collect();
    assert_eq!(vec![json!([5.0, 3.0, 25.0])], numbers, "{mixed}");
    let mut texts = Vec::new();
    nodes(mixed, "at0003", &mut texts);
    let words: Vec<&Value> = texts
        .iter()
        .filter(|text| text["name"]["value"] == "Reference range")
        .map(|text| &text["value"]["value"])
        .collect();
    assert_eq!(vec!["3-25"], words, "the words stand once: {mixed}");
    Ok(())
}

/// HL7 v2.5.1 §7.4.2.5 has one type for every value of an OBX, so a text beside a number is a number the
/// sender qualifies (`2+`). The guide has no value for one, so nothing of it is stored in part.
#[tokio::test]
async fn a_number_beside_a_text_in_one_result_is_refused_and_not_stored_in_part()
-> Result<(), Box<dyn Error>> {
    let (running, _) = started().await?;
    let sent = message(
        "2.5.1",
        &[
            order("FILLED-1"),
            String::from("OBX|1|SN|2222-2^Synthetic 2^LN||^5~^2^+|mg/L|3-25||||F"),
        ],
    );
    let ack = running.send(&sent).await?;
    assert!(ack.contains("MSA|AE|"), "{ack}");
    assert!(ack.contains("OBX^1^5"), "the value is named: {ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}
