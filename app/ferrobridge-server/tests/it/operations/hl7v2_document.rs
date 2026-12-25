// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped `hl7v2-document` project and its template over Bundles of the
//! shape the HL7 v2 face builds of an MDM message, through the operation the
//! face runs (#3087).
//!
//! Every message, person, number and document here is invented.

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
    "/../../crates/eehrxf/mappings/hl7v2-document"
);

/// The shipped template.
const TEMPLATES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-document"
);

/// The extension that keeps the code a message wrote beside FHIR's own.
const SENT: &str = "http://hl7.org/fhir/StructureDefinition/alternate-codes";

/// `%PDF-1.7`, a line feed and `%%EOF`, in base64.
const PDF: &str = "JVBERi0xLjcKJSVFT0Y=";

/// `Seen today.`, a line feed and `No fever.`, in base64.
const TEXT: &str = "U2VlbiB0b2RheS4KTm8gZmV2ZXIu";

/// The extension that holds `code` of the HL7 table `table`.
fn sent(table: &str, code: &str) -> Value {
    json!({"extension": [{"url": SENT, "valueCodeableConcept": {"coding": [{
        "system": format!("http://terminology.hl7.org/CodeSystem/v2-{table}"),
        "code": code}]}}]})
}

/// The Bundle of one document that holds `content`, with `more` beside it.
fn bundle(content: &Value, more: Value) -> Value {
    let mut document = json!({
        "resourceType": "DocumentReference",
        "meta": {"profile": ["https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-document"]},
        "masterIdentifier": {"value": "DOC-0001"},
        "identifier": [{"value": "letter-0001.pdf"}],
        "status": "current", "_status": sent("0273", "AV"),
        "docStatus": "final", "_docStatus": sent("0271", "LA"),
        "type": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0270",
            "code": "DS", "display": "Discharge summary"}]},
        "subject": {"reference": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001"},
        "date": "2026-09-30T10:00:00+02:00",
        "context": {"period": {"start": "2026-09-30T08:15:00+02:00"}},
        "content": content});
    if let (Some(document), Value::Object(more)) = (document.as_object_mut(), more) {
        document.extend(more);
    }
    json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000000", "resource": document},
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001",
         "resource": {"resourceType": "Patient"}}]})
}

/// The composition the shipped project makes of `bundle`.
fn stored(bundle: &Value) -> Result<Value, Box<dyn Error>> {
    super::laboratory::map_in(PROJECT, TEMPLATES, (bundle, "DocumentReference"))?
        .map(|mapped| mapped.composition)
        .map_err(|error| ferrohealth_server::run::chain(&error).into())
}

/// The media files of `composition`, in their order.
fn files(composition: &Value) -> Vec<&Value> {
    let mut found = Vec::new();
    nodes(composition, "openEHR-EHR-CLUSTER.media_file.v1", &mut found);
    found
}

/// The one PDF of a letter.
fn letter() -> Value {
    json!([{"attachment": {"contentType": "application/pdf", "data": PDF,
        "title": "Discharge letter"}}])
}

#[test]
fn a_pdf_is_stored_with_the_bytes_that_were_sent() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(&letter(), json!({})))?;
    assert_eq!(
        Some("openEHR-EHR-COMPOSITION.report.v1"),
        composition["archetype_node_id"].as_str()
    );
    let files = files(&composition);
    let [file] = files.as_slice() else {
        return Err(format!("{} media files, not one", files.len()).into());
    };
    assert_eq!(PDF, text(file, "at0001", "/value/data")?);
    assert_eq!(
        "application/pdf",
        text(file, "at0001", "/value/media_type/code_string")?
    );
    assert_eq!(
        Some(14),
        element(file, "at0001")?
            .pointer("/value/size")
            .and_then(Value::as_u64)
    );
    assert_eq!("Discharge letter", text(file, "at0005", "/value/value")?);
    assert_eq!("Discharge summary", text(file, "at0002", "/value/value")?);
    assert_eq!(
        "DS",
        text(file, "at0002", "/value/defining_code/code_string")?
    );
    assert_eq!("letter-0001.pdf", text(file, "at0010", "/value/id")?);
    Ok(())
}

#[test]
fn a_text_and_a_pdf_of_one_message_are_one_document() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(
        &json!([
            {"attachment": {"contentType": "text/plain", "data": TEXT, "title": "Findings"}},
            {"attachment": {"contentType": "application/pdf", "data": PDF, "title": "Scan"}}]),
        json!({}),
    ))?;
    let read: Vec<(&str, &str, &str)> = files(&composition)
        .into_iter()
        .map(|file| {
            Ok((
                text(file, "at0005", "/value/value")?,
                text(file, "at0001", "/value/data")?,
                text(file, "at0002", "/value/value")?,
            ))
        })
        .collect::<Result<_, Box<dyn Error>>>()?;
    let kind = "Discharge summary";
    assert_eq!(vec![("Findings", TEXT, kind), ("Scan", PDF, kind)], read);
    Ok(())
}

#[test]
fn every_status_is_stored_with_the_code_of_the_message() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(
        &letter(),
        json!({"securityLabel": [{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v2-0272", "code": "R"}]}]}),
    ))?;
    let context = &composition["context"]["other_context"];
    let items = context["items"].as_array().ok_or("the context has items")?;
    let statuses: Vec<(Option<&str>, Option<&str>)> = items
        .iter()
        .filter(|item| item["archetype_node_id"] == "at0005")
        .map(|item| {
            let code = &item["value"]["defining_code"];
            (
                code["terminology_id"]["value"].as_str(),
                code["code_string"].as_str(),
            )
        })
        .collect();
    let table = |table: &'static str, code: &'static str| (Some(table), Some(code));
    assert_eq!(
        vec![
            table("http://terminology.hl7.org/CodeSystem/v2-0271", "LA"),
            table("http://terminology.hl7.org/CodeSystem/v2-0273", "AV"),
            table("http://terminology.hl7.org/CodeSystem/v2-0272", "R"),
        ],
        statuses
    );
    Ok(())
}

#[test]
fn a_document_has_its_number_and_its_times() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(&letter(), json!({})))?;
    let number = composition["context"]["other_context"]["items"]
        .as_array()
        .ok_or("the context has items")?
        .iter()
        .find(|item| item["archetype_node_id"] == "at0002")
        .ok_or("the report has its number")?;
    assert_eq!(Some("DOC-0001"), number["value"]["value"].as_str());
    assert_eq!(
        Some("2026-09-30T08:15:00+02:00"),
        composition["context"]["start_time"]["value"].as_str()
    );
    let files = files(&composition);
    let file = files.first().ok_or("the document has its content")?;
    assert_eq!(
        "2026-09-30T10:00:00+02:00",
        text(file, "at0004", "/value/value")?
    );
    Ok(())
}

/// The documents that come back as FHIR of the one `content` and `more` make.
fn read_back(content: &Value, more: Value) -> Result<Vec<Value>, Box<dyn Error>> {
    read_out(&stored(&bundle(content, more))?)
}

/// A comment of the report that holds `text`.
fn comment(text: &str) -> Value {
    json!({"_type": "ELEMENT", "archetype_node_id": "at0007",
        "name": {"_type": "DV_TEXT", "value": "Comment"},
        "value": {"_type": "DV_TEXT", "value": text}})
}

/// The composition with `item` before every other item of its context.
fn led_by(mut composition: Value, item: Value) -> Result<Value, Box<dyn Error>> {
    composition
        .pointer_mut("/context/other_context/items")
        .and_then(Value::as_array_mut)
        .ok_or("the context has items")?
        .insert(0, item);
    Ok(composition)
}

/// An element `node` of the report whose value is not known.
fn unknown(node: &str) -> Value {
    json!({"_type": "ELEMENT", "archetype_node_id": node,
        "name": {"_type": "DV_TEXT", "value": "Synthetic"},
        "null_flavour": {"_type": "DV_CODED_TEXT", "value": "unknown", "defining_code": {
            "_type": "CODE_PHRASE", "code_string": "253",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"}}}})
}

/// The documents that come back as FHIR of the stored `composition`.
pub(crate) fn read_out(composition: &Value) -> Result<Vec<Value>, Box<dyn Error>> {
    let answer = super::laboratory::to_fhir_in(
        (PROJECT, TEMPLATES, "ferrobridge_document.opt"),
        "ferrobridge_hl7v2_document.context",
        composition,
    )?
    .map_err(|error| ferrohealth_server::run::chain(&error))?;
    let answer =
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?;
    Ok(answer["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["resource"].clone())
        .filter(|resource| resource["resourceType"] == "DocumentReference")
        .collect())
}

#[test]
fn a_letter_comes_back_with_its_type_its_dates_and_its_statuses() -> Result<(), Box<dyn Error>> {
    let read = read_back(
        &letter(),
        json!({"securityLabel": [{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v2-0272", "code": "R"}]}]}),
    )?;
    let [one] = read.as_slice() else {
        return Err(format!("{} documents, not one", read.len()).into());
    };
    let sent = "extension/0/valueCodeableConcept/coding";
    for (path, wanted) in [
        ("/masterIdentifier/value", json!("DOC-0001")),
        ("/status", json!("current")),
        ("/docStatus", json!("final")),
        (&format!("/_docStatus/{sent}/0/code"), json!("LA")),
        (&format!("/_status/{sent}/0/code"), json!("AV")),
        ("/securityLabel/0/coding/0/code", json!("R")),
        ("/type/coding/0/code", json!("DS")),
        ("/content/0/attachment/data", json!(PDF)),
        (
            "/content/0/attachment/contentType",
            json!("application/pdf"),
        ),
        ("/content/0/attachment/title", json!("Discharge letter")),
        (
            "/content/0/attachment/creation",
            json!("2026-09-30T10:00:00+02:00"),
        ),
        ("/context/period/start", json!("2026-09-30T08:15:00+02:00")),
    ] {
        assert_eq!(Some(&wanted), one.pointer(path), "{path}: {one}");
    }
    for path in [
        format!("/_docStatus/{sent}/1"),
        format!("/_status/{sent}/1"),
        String::from("/_docStatus/extension/1"),
        String::from("/_status/extension/1"),
        String::from("/securityLabel/1"),
        String::from("/securityLabel/0/coding/1"),
    ] {
        assert_eq!(None, one.pointer(&path), "{path}: {one}");
    }
    Ok(())
}

#[test]
fn a_letter_that_is_not_signed_never_comes_back_as_final() -> Result<(), Box<dyn Error>> {
    for (code, status) in [
        ("DI", "preliminary"),
        ("DO", "preliminary"),
        ("IN", "preliminary"),
        ("IP", "preliminary"),
        ("PA", "preliminary"),
        ("AU", "final"),
        ("LA", "final"),
    ] {
        let read = read_back(&letter(), json!({"_docStatus": sent("0271", code)}))?;
        let [one] = read.as_slice() else {
            return Err(format!("{code}: {} documents, not one", read.len()).into());
        };
        assert_eq!(status, one["docStatus"], "{code}: {one}");
    }
    Ok(())
}

#[test]
fn a_document_that_is_withdrawn_from_care_stays_in_the_record() -> Result<(), Box<dyn Error>> {
    for code in ["UN", "CA", "OB"] {
        let composition = stored(&bundle(&letter(), json!({"_status": sent("0273", code)})))?;
        // A status may stand before it that has no value.
        for composition in [composition.clone(), led_by(composition, unknown("at0005"))?] {
            let refused = match read_out(&composition) {
                Ok(read) => return Err(format!("{code} goes out: {read:?}").into()),
                Err(refused) => refused.to_string(),
            };
            assert!(refused.contains("does not apply"), "{code}: {refused}");
        }
    }
    Ok(())
}

#[test]
fn a_document_of_two_parts_comes_back_as_one_with_one_type() -> Result<(), Box<dyn Error>> {
    let read = read_back(
        &json!([
            {"attachment": {"contentType": "text/plain", "data": TEXT, "title": "Findings"}},
            {"attachment": {"contentType": "application/pdf", "data": PDF, "title": "Letter"}}]),
        json!({}),
    )?;
    let [one] = read.as_slice() else {
        return Err(format!("{} documents, not one", read.len()).into());
    };
    let titles: Vec<Option<&str>> = one["content"]
        .as_array()
        .ok_or("the parts")?
        .iter()
        .map(|part| part["attachment"]["title"].as_str())
        .collect();
    assert_eq!(vec![Some("Findings"), Some("Letter")], titles, "{one}");
    assert_eq!(
        Some(1),
        one["type"]["coding"].as_array().map(Vec::len),
        "{one}"
    );
    assert!(
        one.get("identifier").is_none(),
        "a file name is no identifier: {one}"
    );
    Ok(())
}

#[test]
fn a_document_without_a_time_never_gives_out_the_time_of_receipt() -> Result<(), Box<dyn Error>> {
    let mut sent = bundle(&letter(), json!({}));
    let document = sent
        .pointer_mut("/entry/0/resource")
        .and_then(Value::as_object_mut)
        .ok_or("the document")?;
    for name in ["date", "context"] {
        document.remove(name);
    }
    let composition = stored(&sent)?;
    let context = &composition["context"]["other_context"];
    assert!(
        text(context, "at0007", "/value/value")?.contains("names no time"),
        "the record says so: {context}"
    );
    let read = read_out(&composition)?;
    let [one] = read.as_slice() else {
        return Err(format!("{} documents, not one", read.len()).into());
    };
    assert_eq!(None, one.pointer("/context/period"), "{one}");
    // A comment of another application may stand before the one that says so, and one that has no
    // value.
    for first in [comment("Seen by the secretary."), unknown("at0007")] {
        let read = read_out(&led_by(composition.clone(), first)?)?;
        let [one] = read.as_slice() else {
            return Err(format!("{} documents, not one", read.len()).into());
        };
        assert_eq!(None, one.pointer("/context/period"), "{one}");
    }
    Ok(())
}

#[test]
fn a_comment_of_another_application_leaves_the_time_of_a_document_alone()
-> Result<(), Box<dyn Error>> {
    let mut composition = stored(&bundle(&letter(), json!({})))?;
    composition
        .pointer_mut("/context/other_context/items")
        .and_then(Value::as_array_mut)
        .ok_or("the context has items")?
        .push(comment("Seen by the secretary."));
    let read = read_out(&composition)?;
    let [one] = read.as_slice() else {
        return Err(format!("{} documents, not one", read.len()).into());
    };
    assert_eq!(
        Some("2026-09-30T08:15:00+02:00"),
        one.pointer("/context/period/start").and_then(Value::as_str),
        "{one}"
    );
    Ok(())
}
