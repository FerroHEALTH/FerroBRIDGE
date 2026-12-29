// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a doctor and a sender are told of things in a received letter that are not stored: in
//! words, with the state the sender gave each, and whatever its type.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use serde_json::Value;
use serde_json::json;

use super::{composition, diagnosis, full_report, mapping, sent, settings};

/// The address of a made-up entry.
fn url(place: usize) -> String {
    format!("urn:uuid:5b0c3f7e-0000-4000-8000-00000000f00{place}")
}

/// The reference to the patient of `document`.
fn patient(document: &Value) -> Value {
    let entries = document["entry"].as_array().into_iter().flatten();
    let mut patients = entries.filter(|entry| entry["resource"]["resourceType"] == "Patient");
    json!({"reference": patients.next().map(|entry| entry["fullUrl"].clone())})
}

/// The lines of the comment, and each path of the answer with the words of its issue.
type Said = (Vec<String>, Vec<(String, String)>);

/// The lines of the comment, and each path of the answer with the words of its issue, of a letter
/// that `change` changed, with `resources` behind its entries.
fn told(change: impl FnOnce(&mut Value), resources: Vec<Value>) -> Result<Said, Box<dyn Error>> {
    let mapping = mapping()?;
    let text = sent(
        &mapping,
        &composition(&[diagnosis()]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d1f0",
    )?;
    let mut document: Value = serde_json::from_str(&text)?;
    change(&mut document);
    let subject = patient(&document);
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    for (place, mut resource) in resources.into_iter().enumerate() {
        for name in ["patient", "subject"] {
            if resource.get(name).is_some() {
                resource[name] = subject.clone();
            }
        }
        entries.push(json!({"fullUrl": url(place), "resource": resource}));
    }
    let received =
        mapping.to_openehr(&ReceivedDocument::read(&document.to_string())?, &settings())?;
    let canonical: Value = serde_json::from_str(received.composition())?;
    let comment = canonical["context"]["other_context"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["archetype_node_id"] == "at0.1")
        .and_then(|item| item["value"]["value"].as_str())
        .ok_or("the comment")?;
    let issues = &received.outcome().ok_or("the outcome")?.issue;
    let issues = (issues.iter())
        .filter_map(|issue| {
            let words = issue.details.as_ref()?.text.as_ref()?.value.clone()?;
            Some((issue.expression.first()?.value.clone()?, words))
        })
        .collect();
    Ok((comment.lines().map(str::to_owned).collect(), issues))
}

/// The one line of `lines` that holds `words`.
fn line<'l>(lines: &'l [String], words: &str) -> Result<&'l str, Box<dyn Error>> {
    let found: Vec<&String> = lines.iter().filter(|line| line.contains(words)).collect();
    match found.as_slice() {
        [one] => Ok(one),
        _ => Err(format!("{} lines hold {words}: {lines:#?}", found.len()).into()),
    }
}

/// The resource of the type `kind` about the patient of the letter, with `members`.
fn about(kind: &str, subject: &str, mut members: Value) -> Value {
    members["resourceType"] = json!(kind);
    // `told` writes the reference of the letter.
    members[subject] = json!({});
    members
}

#[test]
fn a_vaccination_that_was_not_given_is_never_named_without_that() -> Result<(), Box<dyn Error>> {
    let vaccination = about(
        "Immunization",
        "patient",
        json!({
            "id": "synthetic-not-given",
            "status": "not-done",
            "statusReason": {"text": "Synthetic refusal"},
            "vaccineCode": {"text": "Synthetic MMR"},
            "occurrenceDateTime": "2026-10-01"
        }),
    );
    let (lines, _) = told(|_| {}, vec![vaccination])?;
    let line = line(&lines, "Synthetic MMR")?;
    if line
        .starts_with("a vaccination: Synthetic MMR, status not-done, reason: Synthetic refusal [")
    {
        return Ok(());
    }
    Err(line.into())
}

#[test]
fn a_refuted_allergy_is_named_as_refuted_and_a_bare_code_as_one() -> Result<(), Box<dyn Error>> {
    let allergy = about(
        "AllergyIntolerance",
        "patient",
        json!({
            "id": "synthetic-refuted",
            "verificationStatus": {"coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/allergyintolerance-verification",
                "code": "refuted"
            }]},
            "code": {"coding": [{"system": "http://snomed.info/sct", "code": "102261002"}]}
        }),
    );
    let (lines, _) = told(|_| {}, vec![allergy])?;
    let line = line(&lines, "102261002")?;
    if line.starts_with(
        "an allergy or intolerance: the code SNOMED CT 102261002, no name given, verification \
         status refuted [",
    ) {
        return Ok(());
    }
    Err(line.into())
}

#[test]
fn an_allergy_stands_before_the_rest_and_a_doctor_behind_it() -> Result<(), Box<dyn Error>> {
    let allergy = about(
        "AllergyIntolerance",
        "patient",
        json!({"id": "synthetic-allergy", "code": {"text": "Synthetic penicillin"}}),
    );
    let result = about(
        "Observation",
        "subject",
        json!({"id": "synthetic-result", "status": "final", "code": {"text": "Synthetic result"}}),
    );
    let doctor = json!({
        "resourceType": "Practitioner",
        "id": "synthetic-doctor",
        "name": [{"text": "Dr Synthetic"}]
    });
    let (lines, issues) = told(|_| {}, vec![doctor, result, allergy])?;
    let at = |words: &str| {
        lines
            .iter()
            .position(|line| line.contains(words))
            .ok_or_else(|| format!("{words}: {lines:#?}"))
    };
    let order = [
        at("NOT in this record")?,
        at("Synthetic penicillin")?,
        at("Synthetic result")?,
        at("[Composition.title]")?,
        at("Dr Synthetic")?,
    ];
    if !order.is_sorted() {
        return Err(format!("{order:?}: {lines:#?}").into());
    }
    let first = issues.first().ok_or("an issue")?;
    if !first.1.starts_with("an allergy or intolerance") {
        return Err(format!("the answer begins with {first:?}").into());
    }
    Ok(())
}

// NOTE: R4 Composition.relatesTo.code `replaces`: "This composition replaces or supersedes the
// target composition."
#[test]
fn a_letter_that_replaces_another_one_says_so_first() -> Result<(), Box<dyn Error>> {
    let (lines, issues) = told(
        |document| {
            document["entry"][0]["resource"]["relatesTo"] = json!([{
                "code": "replaces",
                "targetIdentifier": {"system": "http://example.org/letters", "value": "L-1"}
            }]);
        },
        Vec::new(),
    )?;
    let first = lines.first().ok_or("a line")?;
    if !first.contains("replaces an earlier one") || !first.contains("(L-1)") {
        return Err(format!("{lines:#?}").into());
    }
    let (_, words) = (issues.iter())
        .find(|(path, _)| path == "Composition.relatesTo[0]")
        .ok_or("the answer names it")?;
    if words.contains("take it back") && !words.contains("L-1") {
        return Ok(());
    }
    Err(words.as_str().into())
}

#[test]
fn an_order_whose_medicine_is_a_resource_of_its_own_says_that_it_is_missing()
-> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    let text = sent(
        &mapping,
        &full_report(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d1f1",
    )?;
    let mut document: Value = serde_json::from_str(&text)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let order = (entries.iter_mut())
        .map(|entry| &mut entry["resource"])
        .find(|resource| resource["resourceType"] == "MedicationRequest")
        .ok_or("the order")?;
    let name = order["medicationCodeableConcept"].clone();
    if name.is_null() {
        return Err(format!("the order names its medicine in words: {order}").into());
    }
    order["contained"] = json!([{
        "resourceType": "Medication",
        "id": "inside",
        "code": name,
        "batch": {"lotNumber": "B-1"}
    }]);
    let members = order.as_object_mut().ok_or("the order")?;
    members.remove("medicationCodeableConcept");
    members.insert(
        String::from("medicationReference"),
        json!({"reference": "#inside"}),
    );
    let received =
        mapping.to_openehr(&ReceivedDocument::read(&document.to_string())?, &settings())?;
    let named = |path: &str| received.not_carried().iter().any(|one| one == path);
    // The mapping takes a medicine as a concept alone, so the order in the record names none.
    let is_told = ["contained[0]", "medication"]
        .iter()
        .all(|inner| named(&format!("MedicationRequest.{inner}")));
    if is_told && received.composition().contains("NOT in this record") {
        return Ok(());
    }
    Err(format!("{:#?}", received.not_carried()).into())
}

#[test]
fn a_letter_whose_medicines_are_stored_never_says_that_they_are_not() -> Result<(), Box<dyn Error>>
{
    let mapping = mapping()?;
    let text = sent(
        &mapping,
        &full_report(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d1f2",
    )?;
    let received = mapping.to_openehr(&ReceivedDocument::read(&text)?, &settings())?;
    let has_an_order = received
        .composition()
        .contains("INSTRUCTION.medication_order");
    let is_told = |path: &str| received.not_carried().iter().any(|one| one == path);
    if !has_an_order || !is_told("MedicationRequest.intent") {
        return Err("the order is stored, but for an element".into());
    }
    let comment = received.composition();
    if comment.contains("NOT in this record") || !comment.contains("that ARE in this record") {
        return Err(comment.into());
    }
    Ok(())
}

// NOTE: R4 Composition.attester.party and ImagingStudy.series.performer.actor admit a Device,
// which made the document or the images and is in no patient.
#[test]
fn a_device_that_signs_or_scans_is_never_called_an_implant() -> Result<(), Box<dyn Error>> {
    let tool = |id: &str| json!({"resourceType": "Device", "id": id});
    let study = about(
        "ImagingStudy",
        "subject",
        json!({"id": "synthetic-study", "status": "available", "series": [{
            "uid": "1.2.3", "modality": {"code": "CT"},
            "performer": [{"actor": {"reference": url(1)}}]
        }]}),
    );
    let (lines, _) = told(
        |document| {
            document["entry"][0]["resource"]["attester"] =
                json!([{"mode": "professional", "party": {"reference": url(0)}}]);
        },
        vec![tool("signer"), tool("scanner"), study],
    )?;
    match lines
        .iter()
        .find(|line| line.contains("NOT in this record"))
    {
        None => Ok(()),
        Some(_) => Err(format!("{lines:#?}").into()),
    }
}

#[test]
fn a_diagnosis_without_an_id_is_not_told_as_missing() -> Result<(), Box<dyn Error>> {
    let (_, issues) = told(
        |document| {
            let subject = patient(document);
            let mut addresses = Vec::new();
            for entry in document["entry"].as_array_mut().into_iter().flatten() {
                if entry["resource"]["resourceType"] == "Condition"
                    && let Some(resource) = entry["resource"].as_object_mut()
                {
                    resource.remove("id");
                    resource.insert(String::from("subject"), subject.clone());
                    addresses.extend(entry["fullUrl"].as_str().map(str::to_owned));
                }
            }
            // An address that ends in a type and an id names a resource with that id.
            for address in addresses {
                *document = document
                    .to_string()
                    .replace(&address, &url(8))
                    .parse()
                    .unwrap_or_default();
            }
        },
        Vec::new(),
    )?;
    match issues
        .iter()
        .find(|(_, words)| words.starts_with("a diagnosis"))
    {
        None => Ok(()),
        Some(told) => Err(format!("{told:?}").into()),
    }
}
