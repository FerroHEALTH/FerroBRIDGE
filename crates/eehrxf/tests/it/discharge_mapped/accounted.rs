// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The sections and entry elements of a received discharge report the HDR
//! project carries into no structured element, each declared in the run's
//! outcome at its FHIRPath.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use serde_json::Value;

use super::{BASE, composition, diagnosis, full_report, mapping, sent, settings};

/// The issues of the run over the received `text`, each as its FHIRPath and
/// its text.
fn issues(text: &str) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let received = mapping()?.to_openehr(&ReceivedDocument::read(text)?, &settings())?;
    let outcome = serde_json::to_value(received.outcome().ok_or("the run declares its losses")?)?;
    Ok(outcome["issue"]
        .as_array()
        .ok_or("the issues")?
        .iter()
        .map(|issue| {
            (
                issue["expression"][0]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                issue["details"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect())
}

/// The element paths the issues of `issues` declare not carried.
fn not_carried(issues: &[(String, String)]) -> Vec<&str> {
    issues
        .iter()
        .filter(|(_, text)| text.contains("no structured element"))
        .map(|(path, _)| path.as_str())
        .collect()
}

/// The index of the section of the sent document coded `code`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn section(document: &Value, code: &str) -> Result<usize, Box<dyn Error>> {
    document["entry"][0]["resource"]["section"]
        .as_array()
        .ok_or("the sections")?
        .iter()
        .position(|section| section["code"]["coding"][0]["code"] == code)
        .ok_or_else(|| format!("the section {code}").into())
}

// NOTE: composition-eu-hdr cmp-hdr-2 has nearly every report carry the hospital course (LOINC
// 8648-8), which the template holds no section for, nor a medication order's status or intent.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_hospital_course_and_a_severity_are_declared_not_carried() -> Result<(), Box<dyn Error>> {
    let text = sent(
        &mapping()?,
        &full_report(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d120",
    )?;
    let mut document: Value = serde_json::from_str(&text)?;
    let condition = document["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .iter_mut()
        .map(|entry| &mut entry["resource"])
        .find(|resource| resource["resourceType"] == "Condition")
        .ok_or("the Condition")?;
    condition["severity"] = serde_json::json!({"coding": [{
        "system": "http://snomed.info/sct",
        "code": "6736007",
        "display": "Moderate"
    }]});
    condition["verificationStatus"] = serde_json::json!({"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
        "code": "confirmed"
    }]});
    let course = section(&document, "8648-8")?;
    let issues = issues(&serde_json::to_string(&document)?)?;
    assert_eq!(
        not_carried(&issues),
        [
            format!("Composition.section[{course}]").as_str(),
            "Condition.verificationStatus",
            "Condition.severity",
            "Condition.recordedDate",
            "MedicationRequest.status",
            "MedicationRequest.intent",
            "MedicationRequest.authoredOn",
            "MedicationRequest.requester",
        ],
        "the hospital course once, each entry element the project does not read, and nothing \
         the project carries: {issues:?}"
    );
    for element in ["Condition.severity", "Condition.verificationStatus.coding"] {
        assert!(
            issues
                .iter()
                .any(|(path, text)| path == element && text.contains("did not run")),
            "the rule with no FHIR-to-openEHR direction stays declared apart: {issues:?}"
        );
    }
    for code in ["11535-2", "10185-7", "75311-1"] {
        let mapped = format!("Composition.section[{}]", section(&document, code)?);
        assert!(
            !not_carried(&issues).contains(&mapped.as_str()),
            "{code}: a section whose entries are carried is not declared"
        );
    }
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_section_whose_entries_are_carried_is_not_declared() -> Result<(), Box<dyn Error>> {
    let text = sent(
        &mapping()?,
        &composition(&[diagnosis(), diagnosis()]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d121",
    )?;
    let document: Value = serde_json::from_str(&text)?;
    let course = section(&document, "8648-8")?;
    let issues = issues(&text)?;
    assert_eq!(
        not_carried(&issues),
        [
            format!("Composition.section[{course}]").as_str(),
            "Condition.recordedDate",
            "Condition.recordedDate"
        ],
        "{issues:?}"
    );
    Ok(())
}

#[test]
fn a_cancelled_medicine_and_a_mistaken_diagnosis_are_left_out_and_named()
-> Result<(), Box<dyn Error>> {
    let text = sent(
        &mapping()?,
        &full_report(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d121",
    )?;
    for (kind, element, value, archetype) in [
        (
            "MedicationRequest",
            "status",
            serde_json::json!("cancelled"),
            "openEHR-EHR-INSTRUCTION.medication_order.v3",
        ),
        (
            "Condition",
            "verificationStatus",
            serde_json::json!({"coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
                "code": "entered-in-error"
            }]}),
            "openEHR-EHR-EVALUATION.problem_diagnosis.v1",
        ),
    ] {
        let mut document: Value = serde_json::from_str(&text)?;
        let entries = document["entry"].as_array_mut().ok_or("the entries")?;
        let place = entries
            .iter()
            .position(|entry| entry["resource"]["resourceType"] == kind)
            .ok_or("the entry")?;
        let stored = |document: &Value| -> Result<(String, Vec<String>), Box<dyn Error>> {
            let received = ReceivedDocument::read(&document.to_string())?;
            let composition = mapping()?.to_openehr(&received, &settings())?;
            let mut canonical: Value = serde_json::from_str(composition.composition())?;
            canonical["feeder_audit"]["original_content"] = Value::Null;
            Ok((
                canonical["content"].to_string(),
                composition.not_carried().to_vec(),
            ))
        };
        entries[place]["resource"][element] = value;
        let (content, named) = stored(&document)?;
        assert!(
            !content.contains(archetype),
            "{kind}: nothing of it is stored: {content}"
        );
        assert!(
            named.contains(&format!("Bundle.entry[{place}]")),
            "{kind}: the entry is named: {named:?}"
        );
        let entries = document["entry"].as_array_mut().ok_or("the entries")?;
        entries[place]["resource"]
            .as_object_mut()
            .ok_or("a resource")?
            .remove(element);
        if kind == "MedicationRequest" {
            entries[place]["resource"][element] = serde_json::json!("active");
        }
        let (content, named) = stored(&document)?;
        assert!(
            content.contains(archetype),
            "{kind}: without the status it is stored: {content}"
        );
        assert!(
            !named.iter().any(|path| path.starts_with("Bundle.entry")),
            "{named:?}"
        );
    }
    Ok(())
}

// FHIR R4 leaves Medication.code optional. An order whose medicine states its form alone holds
// nothing a reader can use, and the rest of the report is stored without it.
#[test]
fn an_order_of_a_medicine_without_a_name_is_left_out_of_the_report() -> Result<(), Box<dyn Error>> {
    let text = sent(
        &mapping()?,
        &full_report(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d122",
    )?;
    let url = format!("{BASE}/Medication/synthetic-medicine");
    let mut document: Value = serde_json::from_str(&text)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let place = entries
        .iter()
        .position(|entry| entry["resource"]["resourceType"] == "MedicationRequest")
        .ok_or("the order")?;
    let order = entries[place]["resource"]
        .as_object_mut()
        .ok_or("a resource")?;
    order.remove("medicationCodeableConcept");
    order.remove("dosageInstruction");
    order.insert(
        String::from("medicationReference"),
        serde_json::json!({"reference": url}),
    );
    for (name, stored) in [(None, false), (Some("Synthetic medicine"), true)] {
        let mut medicine = serde_json::json!({
            "resourceType": "Medication",
            "id": "synthetic-medicine",
            "form": {"text": "Tablet"}
        });
        if let Some(name) = name {
            medicine["code"] = serde_json::json!({"text": name});
        }
        let mut document = document.clone();
        document["entry"]
            .as_array_mut()
            .ok_or("the entries")?
            .push(serde_json::json!({
                "fullUrl": url,
                "resource": medicine
            }));
        let received =
            mapping()?.to_openehr(&ReceivedDocument::read(&document.to_string())?, &settings())?;
        let composition: Value = serde_json::from_str(received.composition())?;
        let content = composition["content"].to_string();
        assert_eq!(
            content.contains("INSTRUCTION.medication_order.v3"),
            stored,
            "{content}"
        );
        assert!(content.contains("EVALUATION.problem_diagnosis.v1"));
        let named = received.not_carried();
        assert_eq!(
            named.contains(&format!("Bundle.entry[{place}]")),
            !stored,
            "{named:?}"
        );
        assert!(
            named.iter().any(|path| path == "Medication.form"),
            "{named:?}"
        );
        if let Some(name) = name {
            assert!(content.contains(name), "{content}");
        }
    }
    Ok(())
}
