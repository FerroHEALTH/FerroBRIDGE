// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A document that comes in as MDM^T02 is stored by the shipped set alone: the
//! `hl7v2-document` mappings, their template and no file of a test (#3087).
//!
//! Every message, person, number and document here is invented.

use std::error::Error;
use std::path::Path;

use wiremock::ResponseTemplate;

use super::{Running, face_settings, route, segments};
use crate::facade::{EHR_ID, ehr_body};

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-document"
);

/// The shipped template.
const TEMPLATE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-document/ferrobridge_document.opt"
);

/// The profile a source claims for its documents.
const PROFILE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-document";

/// `%PDF-1.7`, a line feed and `%%EOF`, in base64.
const PDF: &str = "JVBERi0xLjcKJSVFT0Y=";

/// An MDM^T02 whose TXA names `people` in TXA-5 to TXA-9 and whose OBX segments
/// are `content`.
fn mdm(people: &str, content: &[&str]) -> Vec<u8> {
    let header =
        format!("TXA|1|11488-4^Consult note^LN|TX|20260925095000+0200|{people}|||DOC-0087|||||AU");
    let mut message = Vec::new();
    for segment in [
        "MSH|^~\\&|DOC|NORTHLAB|EHR|SOUTHCLINIC|20260925100000+0200||MDM^T02^MDM_T02|MSG-DOC-0001|P|2.5.1",
        "EVN||20260925100000+0200",
        "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        "PV1|1|O",
        header.as_str(),
    ]
    .into_iter()
    .chain(content.iter().copied())
    {
        message.extend_from_slice(segment.as_bytes());
        message.push(b'\r');
    }
    message
}

/// Starts the face over the shipped document set, for a sender whose files are of
/// `types`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn start(types: &[(&str, &str)]) -> Result<Running, Box<dyn Error>> {
    let mut lane = face_settings(false);
    let source = lane.source();
    source["routes"] =
        serde_json::json!([route("DOC", "NORTHLAB", Some(super::NORTHLAB_SUBJECT), &[])]);
    source["profiles"] = serde_json::json!({ "DocumentReference": PROFILE });
    source["media_types"] = types.iter().copied().collect();
    let routes = lane.routes()?;
    let opt = std::fs::read_to_string(TEMPLATE)?;
    Box::pin(Running::start_set(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (Path::new(PROJECT), "ferrobridge_document.v1.0.0", &opt),
    ))
    .await
}

/// The text of the compositions the CDR received.
async fn committed(running: &Running) -> Result<String, Box<dyn Error>> {
    let bodies = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let [body] = bodies.as_slice() else {
        return Err(format!("{} contributions, not one", bodies.len()).into());
    };
    Ok(String::from_utf8(body.clone())?)
}

#[tokio::test]
async fn a_letter_is_stored_with_the_author_its_header_names() -> Result<(), Box<dyn Error>> {
    // TXA-5 alone, and TXA-9 beside it, which wins.
    for (people, author) in [
        ("DR-1^Dokter^Dana^^^^^^NORTHLAB||||", "Dana Dokter"),
        (
            "DR-1^Dokter^Dana^^^^^^NORTHLAB||||DR-2^Writer^Wim^^^^^^NORTHLAB",
            "Wim Writer",
        ),
    ] {
        let running = start(&[]).await?;
        let letter = format!("OBX|1|ED|1^Letter^L||^application^pdf^Base64^{PDF}||||||F");
        let ack = running.send(&mdm(people, &[&letter])).await?;
        assert_eq!(
            vec![String::from("MSA|AA|MSG-DOC-0001")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        let stored = committed(&running).await?;
        for wanted in [
            PDF,
            "application/pdf",
            "Letter",
            "11488-4",
            "DOC-0087",
            author,
        ] {
            assert!(stored.contains(wanted), "{wanted}: {stored}");
        }
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_document_with_a_part_that_cannot_be_kept_is_refused_whole() -> Result<(), Box<dyn Error>>
{
    let running = start(&[]).await?;
    let content = [
        "OBX|1|TX|1^Findings^L||Seen today.||||||F",
        "OBX|2|RP|2^Letter^L||letter-0087^DOCS||||||F",
    ];
    let ack = running.send(&mdm("DR-1^Dokter^Dana||||", &content)).await?;
    assert_eq!(
        vec![String::from("MSA|AE|MSG-DOC-0001")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(
        segments(&ack, "ERR")
            .iter()
            .any(|error| error.contains("OBX^2^5")),
        "the part is named: {ack}"
    );
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn a_file_its_sender_names_by_a_code_needs_the_site_to_name_its_type()
-> Result<(), Box<dyn Error>> {
    let letter = format!("OBX|1|ED|1^Letter^L||^AP^PDF^Base64^{PDF}||||||F");
    let message = mdm("DR-1^Dokter^Dana||||", &[&letter]);
    for (types, code) in [
        (&[][..], "AE"),
        (&[("AP^PDF", "application/pdf")][..], "AA"),
    ] {
        let running = start(types).await?;
        let ack = running.send(&message).await?;
        assert_eq!(
            vec![format!("MSA|{code}|MSG-DOC-0001")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        if code == "AA" {
            let stored = committed(&running).await?;
            assert!(stored.contains(PDF), "{stored}");
            assert!(stored.contains("application/pdf"), "{stored}");
        }
        running.stop().await?;
    }
    Ok(())
}

/// T04, T06, T08 and T10 have the structure of T02 (HL7 v2.5.1 §9.5), so only the event tells a
/// replacement from a new document.
#[tokio::test]
async fn a_document_message_that_brings_no_new_document_is_refused_by_its_event()
-> Result<(), Box<dyn Error>> {
    let content = "OBX|1|TX|1^Findings^L||Seen today.||||||F";
    let whole = String::from_utf8(mdm("DR-1^Dokter^Dana||||", &[content]))?;
    let bare = String::from_utf8(mdm("DR-1^Dokter^Dana||||", &[]))?;
    let running = start(&[]).await?;
    for (event, structure, message) in [
        ("T01", "MDM_T01", &bare),
        ("T03", "MDM_T01", &bare),
        ("T04", "MDM_T02", &whole),
        ("T05", "MDM_T01", &bare),
        ("T06", "MDM_T02", &whole),
        ("T07", "MDM_T01", &bare),
        ("T08", "MDM_T02", &whole),
        ("T09", "MDM_T01", &bare),
        ("T10", "MDM_T02", &whole),
        ("T11", "MDM_T01", &bare),
    ] {
        let message = message.replace("MDM^T02^MDM_T02", &format!("MDM^{event}^{structure}"));
        let ack = running.send(message.as_bytes()).await?;
        assert_eq!(
            vec![String::from("MSA|AR|MSG-DOC-0001")],
            segments(&ack, "MSA"),
            "{event}: {ack}"
        );
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("MSH^1^9") && error.contains("|201")),
            "{event}: {ack}"
        );
    }
    assert_eq!(0, running.contributions().await, "nothing is stored");
    running.stop().await
}
