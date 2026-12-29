// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The elements of a received discharge report the composition does not
//! carry, named in the composition's feeder system audit beside the original
//! content that keeps them, and in the composition's comment, where the
//! record's reader sees them.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::mapping::{Mapping, MappingError};
use eehrxf::mappings::HDR;
use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::{COMMENT_LEAD, DECLARATION, NOT_CARRIED, ReceivedComposition};
use ferrobridge_testkit::fixtures::FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE;
use openehr_mapping_core::composition::audit::FILLED_VALUE;
use openehr_mapping_core::index::WebTemplateIndex;
use serde_json::Value;

use super::{BASE, composition, diagnosis, mapping, sent, settings, template, template_of};

/// The composition the received report `text` maps into.
fn received(text: &str) -> Result<ReceivedComposition, Box<dyn Error>> {
    Ok(mapping()?.to_openehr(&ReceivedDocument::read(text)?, &settings())?)
}

/// A received report of one diagnosis whose `Condition` carries a
/// `severity`, an element the HDR project accounts for and does not read.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn noted() -> Result<String, Box<dyn Error>> {
    let text = sent(
        &mapping()?,
        &composition(&[diagnosis()]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d140",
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
    Ok(serde_json::to_string(&document)?)
}

// NOTE: RM Release 1.1.0, Common IM, FEEDER_AUDIT_DETAILS.other_details carries "any custom
// meta-data"; the declaration names each element by its FHIRPath and never by its value.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_element_the_composition_does_not_carry_is_named_in_its_feeder_audit()
-> Result<(), Box<dyn Error>> {
    let composition = received(&noted()?)?;
    assert!(
        composition
            .not_carried()
            .iter()
            .any(|path| path == "Condition.severity"),
        "{:?}",
        composition.not_carried()
    );
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let audit = &canonical["feeder_audit"];
    assert_eq!(
        audit["original_content"]["formalism"], "application/fhir+json",
        "the original content keeps the received document"
    );
    let declared = &audit["feeder_system_audit"]["other_details"];
    assert_eq!(declared["name"]["value"], DECLARATION, "{declared}");
    let (items, filled): (Vec<&Value>, Vec<&Value>) = declared["items"]
        .as_array()
        .ok_or("the declared elements")?
        .iter()
        .partition(|item| item["archetype_node_id"] != FILLED_VALUE);
    assert_eq!(
        ["/composer/name"],
        filled
            .iter()
            .filter_map(|item| item["name"]["value"].as_str())
            .collect::<Vec<_>>()
            .as_slice(),
        "what the run filled in stays beside the declaration: {declared}"
    );
    let named: Vec<&str> = items
        .iter()
        .filter_map(|item| item["name"]["value"].as_str())
        .collect();
    assert_eq!(named, composition.not_carried(), "{declared}");
    for item in items {
        assert_eq!(item["value"]["value"], NOT_CARRIED, "{item}");
    }
    assert!(
        !declared.to_string().contains("6736007"),
        "an element is named by its path, never by its value: {declared}"
    );
    Ok(())
}

#[test]
fn the_composition_naming_its_losses_validates_against_its_template() -> Result<(), Box<dyn Error>>
{
    let composition = received(&noted()?)?;
    let index = WebTemplateIndex::build(&template()?)?;
    index.accept(serde_json::from_str(composition.composition())?)?;
    Ok(())
}

// NOTE: RM Release 1.1.0, EHR IM, EVENT_CONTEXT.other_context holds the template's Comment, the
// composition-level element its reader sees; it names each element by its FHIRPath alone.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_element_the_composition_does_not_carry_is_named_in_its_comment() -> Result<(), Box<dyn Error>>
{
    let composition = received(&noted()?)?;
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let tree = &canonical["context"]["other_context"];
    assert_eq!(tree["archetype_node_id"], "at0001", "{tree}");
    let comments: Vec<&Value> = tree["items"]
        .as_array()
        .ok_or("the context's items")?
        .iter()
        .filter(|item| item["archetype_node_id"] == "at0.1")
        .collect();
    let [comment] = comments.as_slice() else {
        return Err(format!("one comment, not {}: {tree}", comments.len()).into());
    };
    assert_eq!(comment["name"]["value"], "Comment", "{comment}");
    let text = comment["value"]["value"].as_str().ok_or("the comment")?;
    let named: Vec<&str> = (text
        .strip_prefix(COMMENT_LEAD)
        .ok_or("the lead")?
        .split("; "))
    .map(|one| one.split_once(" (").map_or(one, |(path, _)| path))
    .collect();
    assert_eq!(named, composition.not_carried(), "{comment}");
    assert!(
        comment["value"]["value"]
            .as_str()
            .is_some_and(|text| text.contains("Condition.severity") && !text.contains("6736007")),
        "{comment}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_report_that_loses_nothing_has_no_comment() -> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(&noted()?)?;
    let composition = mapping()?
        .accounting(&[])
        .to_openehr(&document, &settings())?;
    assert!(
        composition.not_carried().is_empty(),
        "{:?}",
        composition.not_carried()
    );
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let comments = canonical["context"]["other_context"]["items"]
        .as_array()
        .map_or(0, |items| {
            items
                .iter()
                .filter(|item| item["archetype_node_id"] == "at0.1")
                .count()
        });
    assert_eq!(comments, 0, "{canonical}");
    let details = &canonical["feeder_audit"]["feeder_system_audit"]["other_details"];
    assert_ne!(details["name"]["value"], DECLARATION, "{canonical}");
    assert!(
        details["items"]
            .as_array()
            .into_iter()
            .flatten()
            .all(|item| item["archetype_node_id"] == FILLED_VALUE),
        "nothing is declared as not carried: {canonical}"
    );
    Ok(())
}

#[test]
fn a_template_without_the_comment_is_refused() -> Result<(), Box<dyn Error>> {
    let element = FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE
        .find("        /context/other_context[at0001]/items matches {")
        .ok_or("the comment's constraint")?;
    let content = FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE
        .find("        content matches {")
        .ok_or("the content constraint")?;
    let uncommented = format!(
        "{}{}",
        FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE
            .get(..element)
            .ok_or("the head")?,
        FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE
            .get(content..)
            .ok_or("the tail")?
    );
    let refused = Mapping::compile_project(&template_of(&uncommented)?, &HDR);
    assert!(
        matches!(refused, Err(MappingError::NoNote { ref path, .. })
            if path == "/context/other_context[at0001]/items[at0.1]/value"),
        "{refused:?}"
    );
    Ok(())
}

#[test]
fn a_comment_a_sent_report_leaves_out_is_named_in_the_hospital_course() {
    assert_eq!(
        HDR.slice_of("/context/other_context[at0001]/items[at0.1]/value"),
        Some("sectionHospitalCourse")
    );
    assert_eq!(
        HDR.slice_of("/context/other_context[at0001]/items[at0.10]/value"),
        None
    );
}

// NOTE: IPS 2.0.1, Empty Sections and Missing Data: a coded entry says "No known problems", which
// CKM EVALUATION.problem_diagnosis.v1 has no place for (#3219).
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_entry_that_says_there_is_none_is_left_out_and_named_and_the_rest_is_kept()
-> Result<(), Box<dyn Error>> {
    let mut document: Value = serde_json::from_str(&noted()?)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let real = entries
        .iter()
        .find(|entry| entry["resource"]["resourceType"] == "Condition")
        .cloned()
        .ok_or("the Condition")?;
    // It stands beside the diagnosis, so its reference to the patient resolves as that one does.
    let (base, _) = real["fullUrl"]
        .as_str()
        .and_then(|url| url.rsplit_once('/'))
        .ok_or("the address of the Condition")?;
    let url = format!("{base}/none-known");
    let mut none = real.clone();
    none["fullUrl"] = url.clone().into();
    none["resource"]["id"] = "none-known".into();
    if let Some(resource) = none["resource"].as_object_mut() {
        resource.remove("text");
    }
    none["resource"]["code"] = serde_json::json!({"coding": [{
        "system": "http://hl7.org/fhir/uv/ips/CodeSystem/absent-unknown-uv-ips",
        "code": "no-known-problems"
    }]});
    entries.push(none);
    let sections = entries
        .iter_mut()
        .map(|entry| &mut entry["resource"])
        .find(|resource| resource["resourceType"] == "Composition")
        .and_then(|composition| composition["section"].as_array_mut())
        .ok_or("the sections")?;
    let named = sections
        .iter_mut()
        .filter_map(|section| section.get_mut("entry")?.as_array_mut())
        .find(|named| !named.is_empty())
        .ok_or("the section with the diagnosis")?;
    // The statement stands first, so the diagnosis after it keeps its place.
    named.insert(0, serde_json::json!({ "reference": url }));
    let text = serde_json::to_string(&document)?;
    let composition = received(&text)?;
    assert!(
        composition
            .not_carried()
            .iter()
            .any(|path| path.starts_with("Composition.section") && path.ends_with(".entry[0]")),
        "{:?}",
        composition.not_carried()
    );
    let canonical: Value = serde_json::from_str(composition.composition())?;
    assert_eq!(canonical["feeder_audit"]["original_content"]["value"], text);
    let content = canonical["content"].to_string();
    assert_eq!(
        1,
        content
            .matches("\"archetype_node_id\":\"openEHR-EHR-EVALUATION.problem_diagnosis.")
            .count(),
        "the diagnosis alone is stored: {content}"
    );
    assert!(!content.contains("no-known-problems"), "{content}");
    Ok(())
}

// NOTE: R4 json.html, Choice of data types: `onsetDateTime` is the element `onset` (#3631).
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_date_of_an_entry_that_is_not_stored_is_named() -> Result<(), Box<dyn Error>> {
    let mut document: Value = serde_json::from_str(&noted()?)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let subject = entries
        .iter()
        .find(|entry| entry["resource"]["resourceType"] == "Condition")
        .and_then(|entry| entry["resource"]["subject"]["reference"].as_str())
        // A relative reference has no base in an entry that a urn names.
        .map(|named| {
            if named.starts_with("Patient/") {
                serde_json::json!({ "reference": format!("{BASE}/{named}") })
            } else {
                serde_json::json!({ "reference": named })
            }
        })
        .ok_or("the subject")?;
    // Neither is in a section, so no mapping reads it.
    entries.push(serde_json::json!({
        "fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000003631",
        "resource": {
            "resourceType": "Condition", "id": "reason", "subject": subject.clone(),
            "clinicalStatus": {"coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/condition-clinical",
                "code": "resolved"
            }]},
            "code": {"text": "Synthetic reason"},
            "onsetDateTime": "2026-02-01", "abatementString": "Synthetic end"
        }
    }));
    entries.push(serde_json::json!({
        "fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000003632",
        "resource": {
            "resourceType": "Procedure", "id": "beside", "subject": subject,
            "status": "completed", "code": {"text": "Synthetic procedure"},
            "performedPeriod": {"start": "2026-02-02"}
        }
    }));
    let composition = received(&serde_json::to_string(&document)?)?;
    for path in [
        "Condition.onset",
        "Condition.abatement",
        "Procedure.performed",
    ] {
        assert!(
            composition.not_carried().iter().any(|held| held == path),
            "{path}: {:?}",
            composition.not_carried()
        );
    }
    Ok(())
}

// NOTE: R4 Condition.code: words do not say whether they are a problem or that there is none (#3641).
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_received_problem_in_words_is_stored_and_told() -> Result<(), Box<dyn Error>> {
    let coded = noted()?;
    let mut document: Value = serde_json::from_str(&coded)?;
    let condition = document["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .iter_mut()
        .map(|entry| &mut entry["resource"])
        .find(|resource| resource["resourceType"] == "Condition")
        .ok_or("the Condition")?;
    condition["code"] = serde_json::json!({"text": "No known synthetic problem"});
    for (text, count) in [(serde_json::to_string(&document)?, 1), (coded, 0)] {
        let composition = received(&text)?;
        let canonical: Value = serde_json::from_str(composition.composition())?;
        let content = canonical["content"].to_string();
        assert_eq!(
            count == 1,
            content.contains("No known synthetic problem"),
            "it is stored: {content}"
        );
        let told = composition
            .outcome()
            .into_iter()
            .flat_map(|outcome| &outcome.issue)
            .filter_map(|issue| issue.details.as_ref()?.text.as_ref()?.value.as_deref())
            .filter(|said| said.contains("stored in words alone"))
            .count();
        assert_eq!(count, told, "{:?}", composition.outcome());
    }
    Ok(())
}
