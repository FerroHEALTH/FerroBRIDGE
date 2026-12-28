// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Every line of a laboratory's remark is in the record, below the result or the order it
//! is about (HL7 v2.5.1 §7.3.1 and §2.15.10, #3642). Every person, number and remark here
//! is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::reports::{answered, nodes, order};
use super::segments;
use crate::operations::hl7v2_laboratory_out::answered as read_back;

/// The FHIR extension of the note of a report.
const REPORT_NOTE: &str =
    "http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.note";

/// A final potassium.
const POTASSIUM: &str = "OBX|1|NM|2823-3^Potassium^LN||6.1|mmol/L|||||F";

/// A final sodium.
const SODIUM: &str = "OBX|2|NM|2951-2^Sodium^LN||141|mmol/L|||||F";

/// The text of each element `id` of `node` that is named "Comment".
pub(super) fn comments(node: &Value, id: &str) -> Vec<Value> {
    let mut found = Vec::new();
    nodes(node, id, &mut found);
    let named = found.iter().filter(|one| one["name"]["value"] == "Comment");
    named.map(|one| one["value"]["value"].clone()).collect()
}

/// The text of the note of each report of `resources`.
pub(super) fn report_notes(resources: &[Value]) -> Vec<Value> {
    let reports = resources
        .iter()
        .filter(|one| one["resourceType"] == "DiagnosticReport");
    reports
        .flat_map(|report| report["extension"].as_array().into_iter().flatten())
        .filter(|one| one["url"] == REPORT_NOTE)
        .map(|one| one["valueAnnotation"]["text"].clone())
        .collect()
}

#[tokio::test]
async fn no_line_of_a_remark_is_lost_and_each_stands_below_what_it_is_about()
-> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&[
        order("FILLED-1"),
        String::from("NTE|1|L|Sample came late."),
        String::from("NTE|2|L|Patient was fasting."),
        String::from(POTASSIUM),
        String::from("NTE|1|L|Haemolysed."),
        String::from("NTE|2|L|"),
        String::from("NTE|3|L|Please\\.br\\repeat~soon."),
        String::from("NTE|4|L|"),
        String::from(SODIUM),
    ])
    .await?;
    let [report] = reports.as_slice() else {
        return Err(format!("{} reports, not one", reports.len()).into());
    };
    let of_the_result = json!("Haemolysed.\n\nPlease\nrepeat\nsoon.");
    let of_the_order = json!("Sample came late.\nPatient was fasting.");
    assert_eq!(vec![of_the_result.clone()], comments(report, "at0003"));
    assert_eq!(vec![of_the_order.clone()], comments(report, "at0101"));
    let told = segments(&ack, "ERR");
    assert!(told.iter().all(|one| !one.contains("NTE")), "{ack}");

    let read = read_back(report)?;
    let notes: Vec<&Value> = read
        .iter()
        .filter(|one| one["resourceType"] == "Observation")
        .map(|one| &one["note"])
        .collect();
    assert_eq!(
        vec![&json!([{ "text": of_the_result }]), &Value::Null],
        notes
    );
    assert_eq!(vec![of_the_order], report_notes(&read));
    Ok(())
}

#[tokio::test]
async fn a_remark_that_is_not_the_laboratory_s_is_stored_and_says_so_to_the_sender()
-> Result<(), Box<dyn Error>> {
    for (note, field) in [
        ("NTE|1|X|Fasting", "NTE^1^2"),
        (
            "NTE|1|L|Come fasting|PI^Patient Instructions^HL70364",
            "NTE^1^4",
        ),
    ] {
        let (ack, reports) =
            answered(&[order("FILLED-1"), String::from(POTASSIUM), note.to_owned()]).await?;
        let text = note.split('|').nth(3).ok_or("a comment")?;
        let report = reports.first().ok_or("a report")?;
        assert_eq!(vec![json!(text)], comments(report, "at0003"), "{note}");
        let told = segments(&ack, "ERR");
        assert!(told.iter().any(|one| one.contains(field)), "{field}: {ack}");
    }
    let (ack, _) = answered(&[
        order("FILLED-1"),
        String::from(POTASSIUM),
        String::from("NTE|1|L|Fasting|RE^Remark^HL70364"),
    ])
    .await?;
    let told = segments(&ack, "ERR");
    assert!(told.iter().all(|one| !one.contains("NTE")), "{ack}");
    Ok(())
}

#[tokio::test]
async fn the_remark_on_an_order_without_a_time_is_no_word_of_the_bridge()
-> Result<(), Box<dyn Error>> {
    let of_the_bridge = "The sender did not state when the specimen was taken. The time in this record is the latest it can be.";
    // The second one begins as the sentence of the bridge does, and is a remark all the same.
    for remark in [
        "Sample came late.",
        "The sender did not state when the specimen was taken. The ward says at noon.",
    ] {
        let untimed = order("FILLED-1").replace("20260925120000+0200", "");
        let (_, reports) = answered(&[
            untimed,
            format!("NTE|1|L|{remark}"),
            String::from(POTASSIUM),
        ])
        .await?;
        let report = reports.first().ok_or("a report")?;
        assert_eq!(
            vec![json!(of_the_bridge), json!(remark)],
            comments(report, "at0101"),
            "each has a comment of its own"
        );
        assert_eq!(
            vec![json!(remark)],
            report_notes(&read_back(report)?),
            "a client reads the words of the laboratory alone"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_remark_of_another_says_in_the_record_whose_it_is() -> Result<(), Box<dyn Error>> {
    let (ack, reports) = answered(&[
        order("FILLED-1"),
        String::from("NTE|1|O|Taken at home."),
        String::from(POTASSIUM),
        String::from("NTE|1|P|Patient takes potassium"),
        String::from("NTE|2|L|Haemolysed"),
    ])
    .await?;
    let report = reports.first().ok_or("a report")?;
    let of_the_result =
        "From the orderer:\nPatient takes potassium\nFrom the laboratory:\nHaemolysed";
    assert_eq!(vec![json!(of_the_result)], comments(report, "at0003"));
    assert_eq!(
        vec![json!("From another system:\nTaken at home.")],
        comments(report, "at0101")
    );
    let told = segments(&ack, "ERR");
    assert!(told.iter().all(|one| !one.contains("NTE")), "{ack}");
    Ok(())
}
