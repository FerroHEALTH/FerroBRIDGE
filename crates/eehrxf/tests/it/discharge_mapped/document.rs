// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The discharge report document a mapping run is taken into, held to its profiles, and the runs it refuses.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use crate::support::emit;
use crate::support::hdr;
use crate::support::profile_set;
use crate::support::vendored_base;
use eehrxf::category::Category;
use eehrxf::crosswalk::discharge::HDR_COMPOSITION;
use eehrxf::document::Document;
use eehrxf::document::DocumentError;
use eehrxf::document::discharge::HDR_BUNDLE;
use eehrxf::document::discharge::HDR_ENCOUNTER;
use eehrxf::document::discharge::MYHEALTHEU_DISCHARGE_REPORT_FORM;
use eehrxf::document::discharge::MYHEALTHEU_HDR_MEDICATION_REQUEST;
use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::conform::check_resource;
use ferrobridge_term::client::Client;
use fhir_types::codec::Json;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::patient::Patient;
use serde_json::Value;
use std::error::Error;

use super::{
    ADMITTED, DIAGNOSIS, DISCHARGED, NOW, composition, diagnosis, discharge_document, full_report,
    mapping, sent, sent_myhealtheu,
};
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_mapped_report_is_a_discharge_document_its_profiles_constrain() -> Result<(), Box<dyn Error>>
{
    let text = sent(
        &mapping()?,
        &composition(&[diagnosis()]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d102",
    )?;
    let document = ReceivedDocument::read(&text)?;
    assert_eq!(document.category()?, Category::Discharge);
    document.check(&hdr(HDR_BUNDLE)?, &hdr(HDR_COMPOSITION)?)?;
    let root: Value = serde_json::from_str(&text)?;
    let composition = &root["entry"][0]["resource"];
    let encounter = composition["encounter"]["reference"]
        .as_str()
        .ok_or("the composition names its encounter")?;
    let section = composition["section"]
        .as_array()
        .and_then(|sections| {
            sections
                .iter()
                .find(|section| section["code"]["coding"][0]["code"] == "11535-2")
        })
        .ok_or("the diagnostic summary section")?;
    let entry = section["entry"][0]["reference"]
        .as_str()
        .ok_or("the section's entry")?;
    let entries = root["entry"].as_array().ok_or("the entries")?;
    let resolve = |reference: &str| {
        entries.iter().find(|held| {
            held["fullUrl"]
                .as_str()
                .is_some_and(|url| url.ends_with(&format!("/{reference}")) || url == reference)
        })
    };
    let condition = resolve(entry).ok_or("the entry resolves")?;
    assert_eq!(
        condition["resource"]["code"]["coding"][0]["code"],
        DIAGNOSIS
    );
    let stay = resolve(encounter).ok_or("the encounter resolves")?;
    assert_eq!(stay["resource"]["meta"]["profile"][0], HDR_ENCOUNTER);
    assert_eq!(stay["resource"]["period"]["start"], ADMITTED);
    emit("eehrxf-discharge-mapped", &text)?;
    Ok(())
}

#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn bundle_of(resources: &[Value]) -> Result<Bundle, Box<dyn Error>> {
    let entries: Vec<Value> = resources
        .iter()
        .map(|resource| serde_json::json!({ "resource": resource }))
        .collect();
    Ok(serde_json::from_value(serde_json::json!({
        "resourceType": "Bundle",
        "type": "collection",
        "entry": entries
    }))?)
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_run_without_a_composition_is_refused() -> Result<(), Box<dyn Error>> {
    let (mut document, _, _) = discharge_document("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d108")?;
    let run = bundle_of(&[serde_json::json!({
        "resourceType": "Condition",
        "id": "synthetic-condition",
        "code": { "text": "Synthetic diagnosis" },
        "subject": { "reference": "Patient/synthetic-patient" }
    })])?;
    assert!(matches!(
        document.with_mapped_composition(&run),
        Err(DocumentError::Uncomposed { found: 0 })
    ));
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_section_whose_code_names_no_hdr_slot_is_refused() -> Result<(), Box<dyn Error>> {
    let (mut document, _, _) = discharge_document("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d109")?;
    let run = bundle_of(&[serde_json::json!({
        "resourceType": "Composition",
        "status": "final",
        "type": { "coding": [{ "system": "http://loinc.org", "code": "34105-7" }] },
        "date": NOW,
        "author": [{ "display": "Synthetic author" }],
        "title": "Discharge report",
        "section": [{
            "title": "Medication summary",
            "code": { "coding": [{ "system": "http://loinc.org", "code": "10160-0" }] }
        }]
    })])?;
    match document.with_mapped_composition(&run) {
        Err(DocumentError::Unslotted { codes }) => {
            assert_eq!(codes, ["10160-0"]);
            Ok(())
        }
        other => Err(format!("the foreign section was placed: {other:?}").into()),
    }
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_entry_the_run_does_not_hold_is_refused() -> Result<(), Box<dyn Error>> {
    let (mut document, _, _) = discharge_document("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d110")?;
    let run = bundle_of(&[serde_json::json!({
        "resourceType": "Composition",
        "status": "final",
        "type": { "coding": [{ "system": "http://loinc.org", "code": "34105-7" }] },
        "date": NOW,
        "author": [{ "display": "Synthetic author" }],
        "title": "Discharge report",
        "section": [{
            "title": "Diagnostic summary",
            "code": { "coding": [{ "system": "http://loinc.org", "code": "11535-2" }] },
            "entry": [{ "reference": "Condition/absent" }]
        }]
    })])?;
    assert!(matches!(
        document.with_mapped_composition(&run),
        Err(DocumentError::Dangling {
            slice: "sectionDiagnosticSummary"
        })
    ));
    Ok(())
}

#[test]
fn every_entry_of_the_mapped_report_meets_the_profile_it_claims() -> Result<(), Box<dyn Error>> {
    let text = sent(
        &mapping()?,
        &full_report(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d114",
    )?;
    let document = ReceivedDocument::read(&text)?;
    let mut checked = Vec::new();
    for resource in document
        .bundle()
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
    {
        let object = Json::to_json(resource)?;
        let (
            Some(fhir_types::codec::Value::String(kind)),
            Some(fhir_types::codec::Value::Object(meta)),
        ) = (object.get("resourceType"), object.get("meta"))
        else {
            continue;
        };
        let Some(fhir_types::codec::Value::Array(profiles)) = meta.get("profile") else {
            continue;
        };
        for profile in profiles {
            let fhir_types::codec::Value::String(url) = profile else {
                continue;
            };
            let read = if url.starts_with("http://hl7.eu/fhir/hdr/") {
                hdr(url)?
            } else {
                vendored_base(url)?
            };
            let expected: &'static str = match kind.as_str() {
                "Composition" => "Composition",
                "Encounter" => "Encounter",
                "Condition" => "Condition",
                "Procedure" => "Procedure",
                "MedicationRequest" => "MedicationRequest",
                "Patient" => "Patient",
                other => return Err(format!("an unexpected {other} claims {url}").into()),
            };
            check_resource(&read, expected, &object)
                .map_err(|error| format!("{kind} against {url}: {error:?}"))?;
            checked.push(kind.clone());
        }
    }
    checked.sort();
    assert_eq!(
        checked,
        [
            "Composition",
            "Condition",
            "Encounter",
            "MedicationRequest",
            "Patient",
            "Procedure"
        ],
        "every claimed profile of every entry is checked"
    );
    Ok(())
}

#[test]
fn the_mapped_report_validates_against_bundle_eu_hdr() -> Result<(), Box<dyn Error>> {
    let Some(set) = profile_set()? else {
        return Ok(());
    };
    let text = sent(
        &mapping()?,
        &full_report(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d115",
    )?;
    let document = ReceivedDocument::read(&text)?;
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    runtime
        .block_on(document.validate(set, HDR_BUNDLE, None::<&Client>))
        .map_err(|error| format!("{error:?}"))?;
    Ok(())
}

// NOTE: MyHealth@EU HDR 9.2.0 bundle-hdr-myhealtheu: the report a national contact point sends,
// which the validator lane holds to the MyHealth@EU guide.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_mapped_report_is_written_in_the_myhealtheu_form() -> Result<(), Box<dyn Error>> {
    let text = sent_myhealtheu(
        &mapping()?,
        &composition(&[diagnosis()]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d103",
    )
    .await?;
    let root: Value = serde_json::from_str(&text)?;
    let composition = &root["entry"][0]["resource"];
    assert_eq!(composition["language"], "en-GB");
    let author = composition["author"][0]["reference"]
        .as_str()
        .ok_or("the composition names its author")?;
    assert!(author.contains("/Practitioner/"), "{author}");
    emit("eehrxf-discharge-myhealtheu", &text)?;
    Ok(())
}

// NOTE: MyHealth@EU HDR 9.2.0 medicationRequest-hdr-myhealtheu: authoredOn and requester 1..1, written
// from the record's context end time and composer.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn each_order_of_the_myhealtheu_report_names_its_authoring_time_and_requester()
-> Result<(), Box<dyn Error>> {
    let text = sent_myhealtheu(
        &mapping()?,
        &full_report(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d104",
    )
    .await?;
    let root: Value = serde_json::from_str(&text)?;
    let orders: Vec<&Value> = root["entry"]
        .as_array()
        .ok_or("the entries")?
        .iter()
        .map(|entry| &entry["resource"])
        .filter(|resource| resource["resourceType"] == "MedicationRequest")
        .collect();
    assert_eq!(orders.len(), 1, "the report holds its one order");
    for order in orders {
        assert_eq!(order["authoredOn"], DISCHARGED);
        assert_eq!(order["requester"]["display"], "Synthetic composer");
    }
    emit("eehrxf-discharge-myhealtheu-medication", &text)?;
    Ok(())
}

/// The refusal the MyHealth@EU form gives a document that takes a run whose
/// one discharge medication is `order`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn refused_myhealtheu(identifier: &str, order: Value) -> Result<DocumentError, Box<dyn Error>> {
    let mut document = Document::of(
        &MYHEALTHEU_DISCHARGE_REPORT_FORM,
        "https://gateway.example.org/fhir",
        identifier.to_owned(),
        String::from(NOW),
        String::from("Discharge report"),
    );
    document.with_patient(Patient {
        id: Some(String::from("synthetic-patient")),
        ..Patient::default()
    })?;
    let run = bundle_of(&[
        serde_json::json!({
            "resourceType": "Composition",
            "status": "final",
            "type": { "coding": [{ "system": "http://loinc.org", "code": "34105-7" }] },
            "date": NOW,
            "author": [{ "display": "Synthetic author" }],
            "title": "Discharge report",
            "section": [{
                "title": "Discharge medications",
                "code": { "coding": [{ "system": "http://loinc.org", "code": "75311-1" }] },
                "entry": [{ "reference": "MedicationRequest/synthetic-order" }]
            }]
        }),
        order,
    ])?;
    for section in document.with_mapped_composition(&run)? {
        document.with_section(section.into_section(vec![String::from("Orders.")]))?;
    }
    match document.into_bundle() {
        Ok(_) => Err("the report was written".into()),
        Err(refusal) => Ok(refusal),
    }
}

/// A synthetic discharge medication, with `extra` added to it.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn order_with(extra: &Value) -> Value {
    let mut order = serde_json::json!({
        "resourceType": "MedicationRequest",
        "id": "synthetic-order",
        "status": "unknown",
        "intent": "order",
        "medicationCodeableConcept": { "text": "Synthetic medicine" },
        "subject": { "reference": "Patient/synthetic-patient" }
    });
    if let (Some(order), Some(extra)) = (order.as_object_mut(), extra.as_object()) {
        order.extend(extra.clone());
    }
    order
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_myhealtheu_order_with_no_authoring_time_is_refused() -> Result<(), Box<dyn Error>> {
    let refusal = refused_myhealtheu(
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d105",
        order_with(&serde_json::json!({ "requester": { "display": "Synthetic composer" } })),
    )?;
    assert!(
        matches!(
            refusal,
            DocumentError::EntryElement {
                resource: "MedicationRequest",
                element: "authoredOn",
                profile: MYHEALTHEU_HDR_MEDICATION_REQUEST,
            }
        ),
        "{refusal:?}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_myhealtheu_order_with_no_requester_is_refused() -> Result<(), Box<dyn Error>> {
    let refusal = refused_myhealtheu(
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d106",
        order_with(&serde_json::json!({ "authoredOn": DISCHARGED })),
    )?;
    assert!(
        matches!(
            refusal,
            DocumentError::EntryElement {
                resource: "MedicationRequest",
                element: "requester",
                profile: MYHEALTHEU_HDR_MEDICATION_REQUEST,
            }
        ),
        "{refusal:?}"
    );
    Ok(())
}
