// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `$tofhir` over the shipped sets `test-report` and `annex-x`, in which several contexts map
//! one template (#3774): each entry gives its own resource, and an entry that no context maps
//! is counted. No specification says more of several contexts: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_testkit::fixtures::FERROBRIDGE_PATIENT_SUMMARY_COMPOSITION;
use ferrobridge_testkit::report_fixtures::FERROBRIDGE_TEST_REPORT_TEMPLATE_ID;
use http::StatusCode;
use serde_json::Value;
use serde_json::json;

use super::laboratory::map_in;
use super::shared_template::{TEMPLATES, of_type, read_back_over};

/// The shipped set for spirometry and electrocardiogram reports.
const TEST_REPORT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/test-report"
);

/// The shipped set for the data groups of the draft Annex X.
const ANNEX_X: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/annex-x"
);

/// The archetype of a vaccination and of a medicine recorded as an action.
const MEDICATION_ACTION: &str = "openEHR-EHR-ACTION.medication.v1";

/// A coded text of the openEHR terminology.
fn openehr_code(code: &str, words: &str) -> Value {
    json!({"_type": "DV_CODED_TEXT", "value": words, "defining_code": {
        "_type": "CODE_PHRASE", "code_string": code,
        "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"}}})
}

/// A code of the standard `terminology`.
fn code_of(terminology: &str, code: &str) -> Value {
    json!({"_type": "CODE_PHRASE", "code_string": code,
        "terminology_id": {"_type": "TERMINOLOGY_ID", "value": terminology}})
}

/// A plain text.
fn text(words: &str) -> Value {
    json!({"_type": "DV_TEXT", "value": words})
}

/// One observation of `archetype` whose event holds the words `said` at `node` of `tree`.
fn observation(archetype: &str, tree: &str, (node, said): (&str, &str)) -> Value {
    let time = json!({"_type": "DV_DATE_TIME", "value": "2026-11-20T08:30:00Z"});
    json!({
        "_type": "OBSERVATION",
        "name": text("Synthetic result"),
        "archetype_node_id": archetype,
        "archetype_details": {"_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": {"_type": "ARCHETYPE_ID", "value": archetype}},
        "language": code_of("ISO_639-1", "en"),
        "encoding": code_of("IANA_character-sets", "UTF-8"),
        "subject": {"_type": "PARTY_SELF"},
        "data": {
            "_type": "HISTORY", "name": text("Event Series"), "archetype_node_id": "at0001",
            "origin": time,
            "events": [{
                "_type": "POINT_EVENT", "name": text("Any event"), "archetype_node_id": "at0002",
                "time": time,
                "data": {
                    "_type": "ITEM_TREE", "name": text("Tree"), "archetype_node_id": tree,
                    "items": [{"_type": "ELEMENT", "name": text("Conclusion"),
                        "archetype_node_id": node, "value": text(said)}]
                }
            }]
        }
    })
}

/// A spirometry result.
fn spirometry() -> Value {
    observation(
        "openEHR-EHR-OBSERVATION.spirometry_result.v2",
        "at0003",
        ("at0130", "Synthetic normal spirometry."),
    )
}

/// An electrocardiogram result.
fn electrocardiogram() -> Value {
    observation(
        "openEHR-EHR-OBSERVATION.ecg_result.v1",
        "at0005",
        ("at0089", "Synthetic normal ECG."),
    )
}

/// A stored test report that holds `content`.
fn report(content: &[Value]) -> Value {
    json!({
        "_type": "COMPOSITION",
        "name": text("Medical test report"),
        "archetype_node_id": "openEHR-EHR-COMPOSITION.report-result.v1",
        "archetype_details": {"_type": "ARCHETYPED", "rm_version": "1.1.0",
            "archetype_id": {"_type": "ARCHETYPE_ID",
                "value": "openEHR-EHR-COMPOSITION.report-result.v1"},
            "template_id": {"_type": "TEMPLATE_ID", "value": FERROBRIDGE_TEST_REPORT_TEMPLATE_ID}},
        "uid": {"_type": "OBJECT_VERSION_ID",
            "value": "5b0c3f7e-0000-4000-8000-00000000f103::ferrobridge.example::1"},
        "language": code_of("ISO_639-1", "en"),
        "territory": code_of("ISO_3166-1", "NL"),
        "category": openehr_code("433", "event"),
        "composer": {"_type": "PARTY_IDENTIFIED", "name": "Synthetic composer"},
        "context": {"_type": "EVENT_CONTEXT",
            "start_time": {"_type": "DV_DATE_TIME", "value": "2026-11-20T08:00:00Z"},
            "setting": openehr_code("238", "other care")},
        "content": content
    })
}

/// The profile of the resource `one`.
fn profile(one: &Value) -> &str {
    let profile = one["meta"]["profile"][0].as_str().unwrap_or_default();
    profile.rsplit('/').next().unwrap_or_default()
}

/// The text of every issue in `answer`.
fn issues(answer: &Value) -> Vec<&Value> {
    (of_type(answer, "OperationOutcome").into_iter())
        .filter_map(|outcome| outcome["issue"].as_array())
        .flatten()
        .collect()
}

#[tokio::test]
async fn each_test_of_a_report_reads_back_as_its_own_report() -> Result<(), Box<dyn Error>> {
    let both = [electrocardiogram(), spirometry()];
    for (content, expected) in [
        (&both[..1], &["ecg-report"][..]),
        (&both[1..], &["spirometry-report"]),
        (&both[..], &["ecg-report", "spirometry-report"]),
    ] {
        let (status, answer) = read_back_over(TEST_REPORT, &report(content)).await?;
        assert_eq!(StatusCode::OK, status, "{answer}");
        let found = of_type(&answer, "DiagnosticReport");
        let profiles: Vec<&str> = found.iter().map(|one| profile(one)).collect();
        assert_eq!(expected, profiles, "{answer}");
        for (one, words) in found.iter().zip(expected) {
            let said = if *words == "ecg-report" {
                "Synthetic normal ECG."
            } else {
                "Synthetic normal spirometry."
            };
            assert!(one.to_string().contains(said), "{words}: {one}");
        }
    }
    Ok(())
}

/// The invented patient summary, with its vaccination and a medicine recorded as an action
/// beside its orders when `actions` says so.
fn summary(actions: bool) -> Result<Value, Box<dyn Error>> {
    let mut summary: Value = serde_json::from_str(FERROBRIDGE_PATIENT_SUMMARY_COMPOSITION)?;
    let sections = summary["content"].as_array_mut().ok_or("sections")?;
    let vaccinations = (sections.iter())
        .position(|section| section["name"]["value"] == "Immunisations")
        .ok_or("the vaccinations")?;
    if actions {
        let mut taken = sections
            .get(vaccinations)
            .map(|section| section["items"][0].clone())
            .ok_or("a vaccination")?;
        taken["name"] = text("Medication action");
        let medicines = (sections.iter_mut())
            .find(|section| section["name"]["value"] == "Medication summary")
            .and_then(|section| section["items"].as_array_mut());
        medicines.ok_or("the medicines")?.push(taken);
    } else {
        sections.remove(vaccinations);
    }
    Ok(summary)
}

#[tokio::test]
async fn a_patient_summary_gives_each_entry_and_counts_what_no_context_maps()
-> Result<(), Box<dyn Error>> {
    for actions in [false, true] {
        let (status, answer) = read_back_over(ANNEX_X, &summary(actions)?).await?;
        assert_eq!(StatusCode::OK, status, "{answer}");
        for kind in [
            "AllergyIntolerance",
            "Condition",
            "DeviceUseStatement",
            "MedicationStatement",
            "Procedure",
        ] {
            assert_eq!(1, of_type(&answer, kind).len(), "{kind}: {answer}");
        }
        assert!(of_type(&answer, "Immunization").is_empty(), "{answer}");
        let told: Vec<&Value> = (issues(&answer).into_iter())
            .filter(|issue| issue.to_string().contains("which no context"))
            .collect();
        if !actions {
            assert!(told.is_empty(), "nothing was left out: {told:?}");
            continue;
        }
        let [one] = told[..] else {
            return Err(format!("one issue for the archetype, not {told:?}").into());
        };
        assert_eq!("warning", one["severity"], "{one}");
        assert_eq!("incomplete", one["code"], "{one}");
        assert!(
            one.to_string()
                .contains(&format!("2 entries of {MEDICATION_ACTION}")),
            "{one}"
        );
        assert!(!one.to_string().contains("Synthetic"), "no value: {one}");
    }
    Ok(())
}

// TODO(#3782): an encounter and its location both start at the composition of this template.
#[tokio::test]
async fn a_health_record_is_refused_and_the_contexts_are_named() -> Result<(), Box<dyn Error>> {
    let patient = "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001";
    let visit = json!({
        "resourceType": "Encounter",
        "meta": {"profile": ["http://hl7.eu/fhir/hdr/StructureDefinition/encounter-eu-hdr"]},
        "status": "finished",
        "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "IMP"},
        "period": {"start": "2026-09-01T08:00:00Z", "end": "2026-09-03T12:00:00Z"},
        "subject": {"reference": patient}
    });
    let vaccination = json!({
        "resourceType": "Immunization",
        "meta": {"profile":
            ["http://hl7.eu/fhir/base/StructureDefinition/immunization-eu-core"]},
        "status": "completed",
        "vaccineCode": {"text": "Synthetic vaccine"},
        "patient": {"reference": patient},
        "occurrenceDateTime": "2026-12-04T09:00:00+01:00"
    });
    for resource in [visit, vaccination] {
        let kind = resource["resourceType"].as_str().ok_or("a type")?;
        let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": [
            {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000000", "resource": resource},
            {"fullUrl": patient, "resource": {"resourceType": "Patient"}}]});
        let mapped = map_in(ANNEX_X, TEMPLATES, (&bundle, kind))?
            .map_err(|error| ferrohealth_server::run::chain(&error))?;
        let mut held = mapped.composition;
        held["uid"] = json!({"_type": "OBJECT_VERSION_ID",
            "value": "5b0c3f7e-0000-4000-8000-00000000f104::ferrobridge.example::1"});
        let (status, answer) = read_back_over(ANNEX_X, &held).await?;
        assert_eq!(StatusCode::BAD_REQUEST, status, "{kind}: {answer}");
        let issue = &answer["issue"][0];
        assert_eq!("multiple-matches", issue["code"], "{kind}: {answer}");
        assert!(
            issue.to_string().contains("ferrobridge_ehds_encounter"),
            "{kind}: {answer}"
        );
    }
    Ok(())
}
