// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The content of a document an MDM message carries: files as they were sent,
//! texts line by line, and what cannot be kept named as lost (#3087, #3072).
//!
//! Every message, person, number and document here is invented.

use ferrobridge_hl7v2::map::encapsulated::MediaTypes;
use ferrobridge_hl7v2::map::{Mapped, Outcome, map};
use fhir_types::codec::Value;

use crate::fixtures;
use crate::map::{resources, tables};
use crate::support;

/// `%PDF-1.7`, a line feed and `%%EOF`, in base64.
const PDF: &str = "JVBERi0xLjcKJSVFT0Y=";

/// Maps an MDM^T02 whose TXA is `header` and whose OBX segments are `content`.
async fn run(header: &str, content: &[&str]) -> Mapped {
    run_in("2.5.1", header, content).await
}

/// Maps the message [`run`] does in the HL7 version `version`.
async fn run_in(version: &str, header: &str, content: &[&str]) -> Mapped {
    let msh = format!(
        "MSH|^~\\&|DOCS|NORTHHOSP|EHR|SOUTHCLINIC|20260925100000+0200||MDM^T02^MDM_T02|MSG00087|P|{version}"
    );
    let mut segments = vec![
        msh.as_str(),
        "EVN||20260925095900+0200",
        "PID|1||PAT-0087^^^NORTHHOSP^MR||Doe^Sam^^^^^L||19751111|U",
        "PV1|1|O",
        header,
    ];
    segments.extend_from_slice(content);
    let bytes: Vec<&[u8]> = segments.iter().map(|segment| segment.as_bytes()).collect();
    let (_server, client) = tables().serve().await;
    map(
        &support::parsed(&fixtures::message(&bytes)),
        support::shipped(),
        Some(&client),
        &MediaTypes::default(),
    )
    .await
    .expect("the message maps")
}

/// A document header that names no availability.
const TXA: &str = "TXA|1|DS|TX|20260925095000+0200||||||||DOC-0087|||||LA";

/// The title, the media type and the data of each attachment, in order.
fn attachments(mapped: &Mapped) -> Vec<(&str, &str, &str)> {
    resources(mapped.bundle(), "DocumentReference")
        .into_iter()
        .filter_map(|document| document.get("content").and_then(Value::as_array))
        .flatten()
        .filter_map(|content| content.get("attachment"))
        .map(|attachment| {
            let text = |name: &str| {
                attachment
                    .get(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            };
            (text("title"), text("contentType"), text("data"))
        })
        .collect()
}

/// Where each value is that the run lost.
fn lost(mapped: &Mapped) -> Vec<String> {
    mapped
        .outcomes()
        .iter()
        .filter_map(|outcome| match outcome {
            Outcome::ValueLost { at } => Some(at.to_string()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_file_keeps_its_bytes_in_either_encoding() {
    // HL7 v2.5.1 §2.A.24, table 0299.
    let base64 = format!("OBX|1|ED|1^Letter^L||^application^pdf^Base64^{PDF}||||||F");
    let hex = "OBX|1|ED|1^Letter^L||^application^pdf^Hex^255044462D312E370A2525454F46||||||F";
    for content in [base64.as_str(), hex] {
        let mapped = run(TXA, &[content]).await;
        assert_eq!(
            attachments(&mapped),
            [("Letter", "application/pdf", PDF)],
            "{content}"
        );
        assert_eq!(lost(&mapped), Vec::<String>::new());
    }
}

#[tokio::test]
async fn a_file_that_cannot_be_kept_is_named_as_lost() {
    for content in [
        // No media type: `PDF` alone, or beside a type of HL7 table 0191.
        format!("OBX|1|ED|1^Letter^L||^AP^PDF^Base64^{PDF}||||||F"),
        // No encoding of table 0299, and data that do not decode.
        format!("OBX|1|ED|1^Letter^L||^application^pdf^Zip^{PDF}||||||F"),
        String::from("OBX|1|ED|1^Letter^L||^application^pdf^Base64^not base64!||||||F"),
        // A pointer the bridge does not fetch.
        String::from("OBX|1|RP|1^Letter^L||letter-0087^DOCS||||||F"),
    ] {
        let mapped = run(TXA, &[&content]).await;
        assert_eq!(attachments(&mapped), [], "{content}");
        assert_eq!(lost(&mapped), ["OBX[1]-5(1)"], "{content}");
    }
}

#[tokio::test]
async fn the_lines_of_one_block_are_one_text_and_another_block_another() {
    let mapped = run(
        TXA,
        &[
            "OBX|1|TX|1^Findings^L||Seen today.||||||F",
            "OBX|2|TX|1^Findings^L||||||||F",
            "OBX|3|TX|1^Findings^L||No fever.~No cough.||||||F",
            "OBX|4|FT|2^Plan^L||Rest.\\.br\\Come back.||||||F",
            "OBX|5|CWE|2^Plan^L||R1^Return in a week^L||||||F",
        ],
    )
    .await;
    // The base64 of the two texts, a line each.
    assert_eq!(
        attachments(&mapped),
        [
            (
                "Findings",
                "text/plain",
                "U2VlbiB0b2RheS4KCk5vIGZldmVyLgpObyBjb3VnaC4="
            ),
            (
                "Plan",
                "text/plain",
                "UmVzdC4KQ29tZSBiYWNrLgpSZXR1cm4gaW4gYSB3ZWVr"
            ),
        ]
    );
    assert_eq!(lost(&mapped), Vec::<String>::new());
}

#[tokio::test]
async fn a_number_in_a_document_keeps_its_unit() {
    let mapped = run(
        TXA,
        &[
            "OBX|1|NM|1^Glucose^L||5.4|mmol/L^millimole per litre^UCUM|||||F",
            "OBX|2|ST|2^Weight^L||about 70|kg^^UCUM|||||F",
            "OBX|3|ST|3^Height^L||1.80 m|m^^UCUM|||||F",
        ],
    )
    .await;
    // The base64 of "5.4 millimole per litre", "about 70 kg" and "1.80 m".
    assert_eq!(
        attachments(&mapped),
        [
            ("Glucose", "text/plain", "NS40IG1pbGxpbW9sZSBwZXIgbGl0cmU="),
            ("Weight", "text/plain", "YWJvdXQgNzAga2c="),
            ("Height", "text/plain", "MS44MCBt"),
        ]
    );
}

#[tokio::test]
async fn a_document_without_an_availability_is_the_current_one() {
    let mapped = run(TXA, &["OBX|1|TX|1^Note^L||Seen today.||||||F"]).await;
    let status: Vec<Option<&str>> = resources(mapped.bundle(), "DocumentReference")
        .into_iter()
        .map(|document| document.get("status").and_then(Value::as_str))
        .collect();
    assert_eq!(status, [Some("current")]);
}

// NOTE: the definition of MDM_T02 of 2.8 to 2.8.2 lacks the group of OBX and NTE, so the parts after
// a note have no place in it (#3140).
#[tokio::test]
async fn a_note_between_two_parts_costs_no_part_of_the_document() {
    let content = [
        "OBX|1|TX|1^Findings^L||Seen today.||||||F",
        "NTE|1||Dictated by phone.",
        "OBX|2|TX|2^Plan^L||Rest.||||||F",
        "NTE|2||To be signed.",
        "OBX|3|TX|3^Advice^L||Come back.||||||F",
    ];
    // The base64 of each text of the message, in its order.
    let whole = [
        ("Findings", "text/plain", "U2VlbiB0b2RheS4="),
        ("Findings", "text/plain", "RGljdGF0ZWQgYnkgcGhvbmUu"),
        ("Plan", "text/plain", "UmVzdC4="),
        ("Plan", "text/plain", "VG8gYmUgc2lnbmVkLg=="),
        ("Advice", "text/plain", "Q29tZSBiYWNrLg=="),
    ];
    for version in ["2.4", "2.5.1", "2.8", "2.8.1", "2.8.2", "2.9"] {
        let mapped = run_in(version, TXA, &content).await;
        assert_eq!(attachments(&mapped), whole, "{version}");
        assert_eq!(lost(&mapped), Vec::<String>::new(), "{version}");
    }
}

#[tokio::test]
async fn a_status_keeps_the_code_of_the_message_beside_the_one_of_fhir() {
    let header = "TXA|1|DS|TX|20260925095000+0200||20260925100000+0200||||||DOC-0087|||||LA||AV";
    let mapped = run(header, &["OBX|1|TX|1^Note^L||Seen today.||||||F"]).await;
    let documents = resources(mapped.bundle(), "DocumentReference");
    let [document] = documents.as_slice() else {
        panic!("{} documents, not one", documents.len());
    };
    let sent = |element: &str| {
        let coding = document
            .get(element)?
            .get("extension")?
            .as_array()?
            .first()?
            .get("valueCodeableConcept")?
            .get("coding")?
            .as_array()?
            .first()?;
        Some((
            coding.get("system")?.as_str()?.to_owned(),
            coding.get("code")?.as_str()?.to_owned(),
        ))
    };
    let system = |table: &str| format!("http://terminology.hl7.org/CodeSystem/v2-{table}");
    assert_eq!(sent("_docStatus"), Some((system("0271"), "LA".to_owned())));
    assert_eq!(sent("_status"), Some((system("0273"), "AV".to_owned())));
    assert_eq!(
        document.get("status").and_then(Value::as_str),
        Some("current")
    );
    assert_eq!(document.get("docStatus"), None);
    assert_eq!(
        document
            .get("context")
            .and_then(|context| context.get("period")?.get("start")?.as_str()),
        Some("2026-09-25T09:50:00+02:00")
    );
}

#[tokio::test]
async fn a_type_without_a_system_is_a_code_of_hl7_s_own_table() {
    for (written, code, display) in [
        ("DS", "DS", None),
        ("HP^history & physical", "HP", Some("history & physical")),
    ] {
        let header = format!("TXA|1|{written}|TX|20260925095000+0200||||||||DOC-0087|||||LA");
        let mapped = run(&header, &["OBX|1|TX|1^Note^L||Seen today.||||||F"]).await;
        let coding = resources(mapped.bundle(), "DocumentReference")
            .into_iter()
            .find_map(|document| {
                document
                    .get("type")?
                    .get("coding")?
                    .as_array()?
                    .first()
                    .cloned()
            })
            .expect("the document has its type");
        let text = |name: &str| coding.get(name).and_then(Value::as_str);
        assert_eq!(
            (text("system"), text("code"), text("display")),
            (
                Some("http://terminology.hl7.org/CodeSystem/v2-0270"),
                Some(code),
                display
            ),
            "{written}"
        );
    }
}

#[tokio::test]
async fn a_time_of_the_header_without_an_offset_is_in_the_zone_of_the_message() {
    let mapped = run(
        "TXA|1|DS|TX|20260925095000||20260925095500||||||DOC-0087|||||LA",
        &["OBX|1|TX|1^Text^L||One line.||||||F"],
    )
    .await;
    let documents = resources(mapped.bundle(), "DocumentReference");
    let [document] = documents.as_slice() else {
        panic!("{} documents", documents.len());
    };
    let start = document
        .get("context")
        .and_then(|context| context.get("period")?.get("start")?.as_str());
    assert_eq!(Some("2026-09-25T09:50:00+02:00"), start);
    assert_eq!(
        Some("2026-09-25T09:55:00+02:00"),
        document.get("date").and_then(Value::as_str)
    );
}

/// It would stand in the record as a letter that says nothing.
#[tokio::test]
async fn a_document_without_a_text_is_named_as_lost_and_makes_no_document() {
    for (content, named) in [
        (&["OBX|1|TX|1^Findings^L||||||||F"][..], vec!["OBX[1]-5"]),
        (&["OBX|1|TX|1^Findings^L||\"\"||||||F"], vec!["OBX[1]-5"]),
        (&["OBX|1|FT|1^Findings^L||  ||||||F"], vec!["OBX[1]-5(1)"]),
        (
            &[
                "OBX|1|TX|1^Findings^L||||||||F",
                "OBX|2|TX|2^Plan^L||||||||F",
            ],
            vec!["OBX[1]-5"],
        ),
    ] {
        let mapped = run(TXA, content).await;
        assert_eq!(attachments(&mapped), [], "{content:?}");
        assert_eq!(lost(&mapped), named, "{content:?}");
        let documents = resources(mapped.bundle(), "DocumentReference").len();
        assert_eq!(documents, 0, "{content:?}");
    }
}

#[tokio::test]
async fn an_empty_block_beside_one_with_a_text_costs_no_document() {
    let mapped = run(
        TXA,
        &[
            "OBX|1|TX|1^Findings^L||||||||F",
            "OBX|2|TX|2^Plan^L||Rest.||||||F",
        ],
    )
    .await;
    assert_eq!(
        attachments(&mapped),
        [("Plan", "text/plain", "UmVzdC4=")],
        "the text of the second"
    );
    assert_eq!(lost(&mapped), Vec::<String>::new());
}
