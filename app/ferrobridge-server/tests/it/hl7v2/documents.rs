// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A document that comes in as MDM^T02 is stored by the shipped set alone: the
//! `hl7v2-document` mappings, their template and no file of a test (#3087).
//!
//! Every message, person, number and document here is invented.

use std::error::Error;
use std::path::Path;

use openehr_mapping_core::composition::filled::Stated;
use wiremock::ResponseTemplate;

use super::{Running, face_settings, route, segments};
use crate::facade::{EHR_ID, ehr_body};
use crate::operations::hl7v2_document::read_out;
use crate::operations::hl7v2_laboratory::{nodes, text};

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

#[tokio::test]
async fn a_letter_that_names_nobody_is_answered_ae() -> Result<(), Box<dyn Error>> {
    let running = start(&[]).await?;
    let letter = "OBX|1|TX|11488-4^Consult note^LN||The invented letter.||||||F";
    let ack = running.send(&mdm("||||", &[letter])).await?;
    assert_eq!(
        vec![String::from("MSA|AE|MSG-DOC-0001")],
        segments(&ack, "MSA"),
        "a system writes no letter: {ack}"
    );
    assert!(ack.contains("names no clinician"), "{ack}");
    assert_eq!(0, running.contributions().await, "nothing is committed");
    running.stop().await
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
        assert_eq!(
            code == "AE",
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("media_types")),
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

// NOTE: HL7 v2.5.1 §2.7.1: a separator inside a value is escaped.
#[tokio::test]
async fn a_letter_that_a_bare_separator_parts_is_refused_and_never_cut()
-> Result<(), Box<dyn Error>> {
    for (words, code) in [
        ("<p>Potassium&nbsp;5.4</p>", "AE"),
        ("10^9 cells", "AE"),
        (r"<p>Potassium\T\nbsp;5.4</p>", "AA"),
    ] {
        let letter = format!("OBX|1|ED|1^Letter^L||^text^html^A^{words}||||||F");
        let running = start(&[]).await?;
        let ack = running
            .send(&mdm("DR-1^Dokter^Dana||||", &[&letter]))
            .await?;
        assert_eq!(
            vec![format!("MSA|{code}|MSG-DOC-0001")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        if code == "AE" {
            let errors = segments(&ack, "ERR");
            let named = errors
                .iter()
                .any(|error| error.contains("OBX^1^5") && error.contains("not escaped"));
            assert!(named, "{ack}");
            assert_eq!(0, running.contributions().await);
        } else {
            // `<p>Potassium&nbsp;5.4</p>`, in base64.
            let whole = "PHA+UG90YXNzaXVtJm5ic3A7NS40PC9wPg==";
            let stored = committed(&running).await?;
            assert!(stored.contains(whole), "{stored}");
        }
        running.stop().await?;
    }
    Ok(())
}

/// HL7 v2.5.1 §9.5.2 has the order a document is about before its header. The parts after it are no
/// results of that order, so a part under two sub-ids and one with a corrected status are kept.
#[tokio::test]
async fn a_letter_about_an_order_is_stored_with_all_its_parts() -> Result<(), Box<dyn Error>> {
    let letter = mdm(
        "DR-1^Dokter^Dana^^^^^^NORTHLAB||||",
        &[
            "OBX|1|TX|1^Findings^L|1|Seen today.||||||F",
            "OBX|2|TX|2^Plan^L|1|Rest.||||||F",
            "OBX|3|TX|1^Findings^L|2|No fever.||||||C",
        ],
    );
    let letter = String::from_utf8(letter)?.replace(
        "TXA|1|",
        "ORC|RE|PLC-1|FIL-1\rOBR|1|PLC-1|FIL-1|24627-2^Chest^LN\rTXA|1|",
    );
    let running = start(&[]).await?;
    let ack = running.send(letter.as_bytes()).await?;
    assert_eq!(
        vec![String::from("MSA|AA|MSG-DOC-0001")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let stored = committed(&running).await?;
    // "Seen today.", "Rest." and "No fever.", in base64.
    for part in ["U2VlbiB0b2RheS4=", "UmVzdC4=", "Tm8gZmV2ZXIu"] {
        assert!(stored.contains(part), "{part}: {stored}");
    }
    running.stop().await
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

/// What the CDR holds of a letter with every part a sender can give it: read from the composition
/// that was committed, since an acknowledgment of less would lose it for the sender.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_letter_in_the_record_has_its_whole_text_its_file_its_author_and_its_times()
-> Result<(), Box<dyn Error>> {
    // "Seen today.\nNo fever." and "Call back on Monday.", in base64.
    const FINDINGS: &str = "U2VlbiB0b2RheS4KTm8gZmV2ZXIu";
    const NOTE: &str = "Q2FsbCBiYWNrIG9uIE1vbmRheS4=";
    let file = format!("OBX|3|ED|2^Letter^L||^application^pdf^Base64^{PDF}||||||F");
    let message = String::from_utf8(mdm(
        "|20260925095500+0200|||DR-2^Writer^Wim^^^^^^NORTHLAB",
        &[
            "OBX|1|TX|1^Findings^L||Seen today.||||||F",
            "OBX|2|TX|1^Findings^L||No fever.||||||F",
            "NTE|1||Call back on Monday.",
            &file,
        ],
    ))?
    .replace("|DOC-0087|||||AU", "|DOC-0087||||letter-0087.pdf|AU|R|AV");
    let running = start(&[]).await?;
    let ack = running.send(message.as_bytes()).await?;
    assert_eq!(
        vec![String::from("MSA|AA|MSG-DOC-0001")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let taken: serde_json::Value = serde_json::from_str(&committed(&running).await?)?;
    let [version] = taken["versions"].as_array().ok_or("versions")?.as_slice() else {
        return Err("one version".into());
    };
    let composition = &version["data"];
    assert_eq!(
        Some("Wim Writer"),
        composition["composer"]["name"].as_str(),
        "{composition}"
    );
    assert_eq!(
        Some("2026-09-25T09:50:00+02:00"),
        composition["context"]["start_time"]["value"].as_str()
    );
    let report = composition["context"]["other_context"]["items"]
        .as_array()
        .ok_or("the context has items")?;
    let of_report = |id: &str| -> Vec<&serde_json::Value> {
        report
            .iter()
            .filter(|item| item["archetype_node_id"] == id)
            .collect()
    };
    assert_eq!(
        vec![Some("DOC-0087")],
        of_report("at0002")
            .into_iter()
            .map(|number| number["value"]["value"].as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        vec![Some("AU"), Some("AV"), Some("R")],
        of_report("at0005")
            .into_iter()
            .map(|status| status["value"]["defining_code"]["code_string"].as_str())
            .collect::<Vec<_>>()
    );
    let mut parts = Vec::new();
    nodes(composition, "openEHR-EHR-CLUSTER.media_file.v1", &mut parts);
    let mut held = Vec::new();
    for part in parts {
        assert_eq!(
            "11488-4",
            text(part, "at0002", "/value/defining_code/code_string")?
        );
        assert_eq!(
            "2026-09-25T09:55:00+02:00",
            text(part, "at0004", "/value/value")?
        );
        assert_eq!("letter-0087.pdf", text(part, "at0010", "/value/id")?);
        held.push((
            text(part, "at0001", "/value/media_type/code_string")?,
            text(part, "at0001", "/value/data")?,
            text(part, "at0005", "/value/value")?,
        ));
    }
    assert_eq!(
        vec![
            ("text/plain", FINDINGS, "Findings"),
            ("text/plain", NOTE, "Findings"),
            ("application/pdf", PDF, "Letter"),
        ],
        held
    );
    running.stop().await
}

#[tokio::test]
async fn a_letter_whose_times_name_no_zone_is_refused_and_not_stored_without_them()
-> Result<(), Box<dyn Error>> {
    let running = start(&[]).await?;
    let message = String::from_utf8(mdm("||||", &["OBX|1|TX|1^Findings^L||Seen today.||||||F"]))?
        .replace("+0200", "");
    let ack = running.send(message.as_bytes()).await?;
    assert!(ack.contains("time_zone"), "the setting is named: {ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

/// The sentence that says so stands in the row that writes it and in the condition of the row that
/// reads the time, so this goes from the message to the FHIR read.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_message_without_a_time_is_never_read_with_the_time_it_was_received()
-> Result<(), Box<dyn Error>> {
    let file = format!("OBX|1|ED|2^Letter^L||^application^pdf^Base64^{PDF}||||||F");
    let message = String::from_utf8(mdm("||||DR-2^Writer^Wim^^^^^^NORTHLAB", &[&file]))?
        .replace("|20260925095000+0200|", "||");
    let running = start(&[]).await?;
    let ack = running.send(message.as_bytes()).await?;
    assert_eq!(
        vec![String::from("MSA|AA|MSG-DOC-0001")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let taken: serde_json::Value = serde_json::from_str(&committed(&running).await?)?;
    let composition = &taken["versions"][0]["data"];
    assert!(
        text(&composition["context"], "at0007", "/value/value")?.contains("names no time"),
        "{composition}"
    );
    let read = read_out(composition)?;
    let [one] = read.as_slice() else {
        return Err(format!("{} documents, not one", read.len()).into());
    };
    assert_eq!(None, one.pointer("/context/period"), "{one}");
    Ok(())
}

/// Who wrote it (TXA-9) is its author. Who performed what it describes (TXA-5), who ordered that
/// (ORC-12) and who keyed it in (EVN-5) did not write it, HL7 v2.5.1 §9.6.1.5 and §9.6.1.9.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn who_wrote_a_letter_is_its_author_and_who_stands_in_is_not() -> Result<(), Box<dyn Error>> {
    const WRITER: &str = "||||DR-2^Writer^Wim^^^^^^NORTHLAB";
    const PERFORMER: &str = "DR-1^Dokter^Dana^^^^^^NORTHLAB||||";
    const OBSERVED: &str = "||||||F|||||DR-9^Observer^Otto^^^^^^NORTHLAB";
    const ORDER: &str = "ORC|RE||F-1|||||||||DR-7^Orderer^Olga^^^^^^NORTHLAB";
    let request = |number| format!("OBR|{number}||F-{number}|A^Consult^L");
    let one = format!("{ORDER}\r{}\r", request(1));
    let another = ORDER.replace("F-1", "F-2");
    let several = format!("{one}{another}\r{}\r", request(2));
    for (people, orders, observed, name, stated) in [
        (WRITER, one.as_str(), "||||||F", "Wim Writer", true),
        (WRITER, several.as_str(), OBSERVED, "Wim Writer", true),
        (PERFORMER, one.as_str(), OBSERVED, "Dana Dokter", false),
        ("||||", one.as_str(), OBSERVED, "Otto Observer", false),
        ("||||", one.as_str(), "||||||F", "Olga Orderer", false),
        ("||||", several.as_str(), "||||||F", "Olive Operator", false),
    ] {
        let part = format!("OBX|1|TX|1^Findings^L||Seen today.{observed}");
        let message = String::from_utf8(mdm(people, &[&part]))?
            .replace(
                "EVN||20260925100000+0200",
                "EVN||20260925100000+0200|||OP-1^Operator^Olive^^^^^^NORTHLAB",
            )
            .replace("TXA|1|", &format!("{orders}TXA|1|"));
        let running = start(&[]).await?;
        let ack = running.send(message.as_bytes()).await?;
        assert_eq!(
            vec![String::from("MSA|AA|MSG-DOC-0001")],
            segments(&ack, "MSA"),
            "{message}: {ack}"
        );
        let taken: serde_json::Value = serde_json::from_str(&committed(&running).await?)?;
        let composition = &taken["versions"][0]["data"];
        assert_eq!(
            Some(name),
            composition["composer"]["name"].as_str(),
            "{message}"
        );
        assert_eq!(
            stated,
            Stated::of(composition).value().get("composer").is_some(),
            "{message}: {composition}"
        );
        running.stop().await?;
    }
    Ok(())
}

/// A composition has one composer, so the sender is told of each further writer by place alone.
#[tokio::test]
async fn a_second_writer_of_a_letter_is_told_without_the_name() -> Result<(), Box<dyn Error>> {
    const WIM: &str = "DR-2^Writer^Wim^^^^^^NORTHLAB";
    const EVA: &str = "DR-4^Second^Eva^^^^^^NORTHLAB";
    for (writers, places) in [
        (format!("{WIM}~{EVA}"), vec!["TXA^1^9^2"]),
        (format!("{WIM}~{WIM}"), vec![]),
        (format!("{WIM}~{EVA}~{EVA}"), vec!["TXA^1^9^2", "TXA^1^9^3"]),
    ] {
        let running = start(&[]).await?;
        let content = ["OBX|1|TX|1^Findings^L||Seen today.||||||F"];
        let ack = running
            .send(&mdm(&format!("||||{writers}"), &content))
            .await?;
        assert_eq!(
            vec![String::from("MSA|AA|MSG-DOC-0001")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        let told = segments(&ack, "ERR");
        assert_eq!(places.len(), told.len(), "{writers}: {ack}");
        for (warning, place) in told.iter().zip(places) {
            assert!(
                warning.contains(&format!("|{place}|")) && warning.contains("|W|"),
                "{warning}"
            );
            assert!(!warning.contains("Eva"), "no name is told: {warning}");
        }
        assert!(committed(&running).await?.contains("Wim Writer"));
        running.stop().await?;
    }
    Ok(())
}

/// The openEHR Reference Model requires a start, so the moment of receipt stands there and the
/// record says that nobody stated it, as the sender is told.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_letter_without_a_time_names_its_start_as_filled_in() -> Result<(), Box<dyn Error>> {
    let content = ["OBX|1|TX|1^Findings^L||Seen today.||||||F"];
    let dated = String::from_utf8(mdm("||||DR-2^Writer^Wim^^^^^^NORTHLAB", &content))?;
    let undated = dated.replace("|20260925095000+0200|", "||");
    for (message, stated) in [(dated, true), (undated, false)] {
        let running = start(&[]).await?;
        let ack = running.send(message.as_bytes()).await?;
        let warned = segments(&ack, "ERR")
            .iter()
            .any(|warning| warning.contains("TXA^1^4") && warning.contains("|W|"));
        assert_eq!(!stated, warned, "{ack}");
        let taken: serde_json::Value = serde_json::from_str(&committed(&running).await?)?;
        let composition = &taken["versions"][0]["data"];
        assert!(composition["context"]["start_time"]["value"].is_string());
        assert_eq!(
            stated,
            Stated::start_in(composition).is_some(),
            "{composition}"
        );
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_letter_whose_time_is_none_is_refused_at_its_field() -> Result<(), Box<dyn Error>> {
    let content = ["OBX|1|TX|1^Findings^L||Seen today.||||||F"];
    let message = String::from_utf8(mdm("||||DR-2^Writer^Wim^^^^^^NORTHLAB", &content))?
        .replace("|20260925095000+0200|", "|20261325095000+0200|");
    let running = start(&[]).await?;
    let ack = running.send(message.as_bytes()).await?;
    assert_eq!(
        vec![String::from("MSA|AE|MSG-DOC-0001")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(
        segments(&ack, "ERR")
            .iter()
            .any(|error| error.contains("TXA^1^4") && error.contains("|102")),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await, "nothing is stored");
    running.stop().await
}

/// The activity a letter tells of was before the letter was sent (TXA-4 and MSH-7).
#[tokio::test]
async fn a_letter_of_after_its_own_message_is_refused_at_its_field() -> Result<(), Box<dyn Error>> {
    let running = start(&[]).await?;
    let people = "DR-1^Dokter^Dana^^^^^^NORTHLAB||||";
    let letter = String::from_utf8(mdm(people, &["OBX|1|TX|1^Findings^L||Seen today.||||||F"]))?;
    let written = "20260925095000+0200";
    assert!(letter.contains(written), "the TXA-4 of the letter");
    for time in [
        "2027",
        "202610",
        "20260927",
        "202609251016+0200",
        "29991231",
    ] {
        let ack = running
            .send(letter.replace(written, time).as_bytes())
            .await?;
        assert_eq!(
            vec![String::from("MSA|AE|MSG-DOC-0001")],
            segments(&ack, "MSA"),
            "{time}: {ack}"
        );
        let errors = segments(&ack, "ERR");
        assert!(
            matches!(errors.as_slice(), [one] if one.starts_with("ERR||TXA^1^4|207")),
            "{time}: {ack}"
        );
    }
    assert_eq!(0, running.contributions().await, "nothing is stored");
    running.stop().await?;
    for time in ["202609251000+0200", "202609251015+0200", "20260926"] {
        let running = start(&[]).await?;
        let ack = running
            .send(letter.replace(written, time).as_bytes())
            .await?;
        assert_eq!(
            vec![String::from("MSA|AA|MSG-DOC-0001")],
            segments(&ack, "MSA"),
            "{time} is as good as the time of the message: {ack}"
        );
        running.stop().await?;
    }
    Ok(())
}

/// When a letter was written (TXA-6): a time to the minute is stored, one to the hour as the
/// full hour, which is told, and a date alone as that day.
#[tokio::test]
async fn the_time_a_letter_was_written_is_stored_or_told() -> Result<(), Box<dyn Error>> {
    let letter = format!("OBX|1|ED|1^Letter^L||^application^pdf^Base64^{PDF}||||||F");
    let minute = Some("2026-09-25T09:45:00+02:00");
    let hour = Some("2026-09-25T09:00:00+02:00");
    let day = Some(r#""2026-09-25""#);
    for (sent, stored, told) in [
        ("20260925094500+0200^M", minute, None),
        ("202609250945+0200", minute, None),
        ("20260925094500+0200^H", hour, Some("the full hour")),
        ("20260925094500+0200^D", day, None),
        ("20260925", day, None),
    ] {
        let running = start(&[]).await?;
        let people = format!("DR-1^Dokter^Dana^^^^^^NORTHLAB|{sent}|||");
        let ack = running.send(&mdm(&people, &[&letter])).await?;
        assert_eq!(
            vec![String::from("MSA|AA|MSG-DOC-0001")],
            segments(&ack, "MSA"),
            "{sent}: {ack}"
        );
        let composition = committed(&running).await?;
        assert!(
            stored.is_none_or(|time| composition.contains(time)),
            "{sent}: {composition}"
        );
        let at_the_field: Vec<&str> = segments(&ack, "ERR")
            .into_iter()
            .filter(|error| error.contains("TXA^1^6"))
            .collect();
        match (told, at_the_field.as_slice()) {
            (None, []) => {}
            (Some(why), [one]) => {
                assert!(one.contains("|W|") && one.contains(why), "{sent}: {ack}");
            }
            _ => return Err(format!("{sent}: {ack}").into()),
        }
        running.stop().await?;
    }
    Ok(())
}
