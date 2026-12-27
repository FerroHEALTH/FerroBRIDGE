// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The narratives of an imaging examination result in the report itself: each
//! a note that says what it is, out of openEHR and received back, and what no
//! note holds told to the report's reader.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use serde_json::Value;

use super::{
    add_findings, composition_of, mapping, only, received_text_of, reference, report, settings,
};

/// The canonical URL of a report's note in R4.
const NOTE: &str = "http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.note";

/// The text element `at` named `name`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn element(at: &str, name: &str, text: &str) -> Value {
    serde_json::json!({
        "_type": "ELEMENT",
        "name": {"_type": "DV_TEXT", "value": name},
        "archetype_node_id": at,
        "value": {"_type": "DV_TEXT", "value": text}
    })
}

/// A composition of the received report with neither conclusion nor
/// diagnosis, and `items` in its result data.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn with_only(items: &[Value]) -> Result<Value, Box<dyn Error>> {
    let mut bare = report();
    let members = bare.as_object_mut().ok_or("the report")?;
    members.remove("conclusion");
    members.remove("conclusionCode");
    let mut canonical: Value = serde_json::from_str(&composition_of(&bare)?)?;
    assert!(
        add_findings(&mut canonical, items),
        "the composition holds the result data"
    );
    Ok(canonical)
}

/// The report served of `canonical`, with the node ids the run left unread.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn served(canonical: &Value) -> Result<(Value, Vec<String>), Box<dyn Error>> {
    let (run, warnings) = mapping()?.to_fhir_with_warnings(
        &canonical.to_string(),
        &settings(),
        CallContext::new().with_patient(reference("Patient/synthetic-patient")),
    )?;
    let mut unread: Vec<String> = warnings
        .iter()
        .filter_map(|warning| match *warning.loss() {
            Loss::Unread { ref node } => Some(node.clone()),
            _ => None,
        })
        .collect();
    unread.sort();
    let bundle = serde_json::to_value(run.bundle())?;
    Ok((only(&bundle, "DiagnosticReport")?.clone(), unread))
}

/// Each note of `report`: what it is, a LOINC code or a text, and its words.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn notes(report: &Value) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = report["extension"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|extension| extension["url"] == NOTE)
        .map(|extension| {
            let note = &extension["valueAnnotation"];
            let kind = &note["extension"][0]["valueCodeableConcept"];
            let kind = kind["coding"][0]["code"].as_str().or(kind["text"].as_str());
            (
                kind.unwrap_or_default().to_owned(),
                note["text"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    found.sort();
    found
}

/// The narratives a report has a note for, each with what the note is called.
const NARRATIVES: &[(&str, &str, &str)] = &[
    ("at0014", "Clinical summary", "11329-0"),
    ("at0008", "Imaging findings", "59776-5"),
    ("at0056", "Comparison findings", "18834-2"),
    ("at0059", "Recommendation", "18783-1"),
    ("at0061", "Clinical indication", "Clinical indication"),
    (
        "at0058",
        "Imaging differential diagnosis",
        "Imaging differential diagnosis",
    ),
    ("at0023", "Comment", "Comment"),
    ("at0063", "Imaging quality", "Imaging quality"),
    (
        "at0057",
        "Imaging quality description",
        "Imaging quality description",
    ),
];

/// One element of each of [`NARRATIVES`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn narrated() -> Vec<Value> {
    NARRATIVES
        .iter()
        .map(|(at, name, _)| element(at, name, &format!("Synthetic {name}.")))
        .collect()
}

/// The notes [`narrated`] is served as.
fn expected() -> Vec<(String, String)> {
    let mut expected: Vec<(String, String)> = NARRATIVES
        .iter()
        .map(|(_, name, kind)| ((*kind).to_owned(), format!("Synthetic {name}.")))
        .collect();
    expected.sort();
    expected
}

// NOTE: HL7 Europe Imaging Report 1.0.0-ballot, valueset-diagnosticreport-notes: 59776-5 Findings,
// 18783-1 Recommendation.
#[test]
fn a_report_of_findings_and_a_recommendation_alone_says_both() -> Result<(), Box<dyn Error>> {
    let canonical = with_only(&[
        element("at0008", "Imaging findings", "Synthetic nodule of 7 mm."),
        element("at0059", "Recommendation", "Synthetic CT in three months."),
        element("at0059", "Recommendation", "Synthetic referral."),
    ])?;
    let (report, _) = served(&canonical)?;
    assert!(report.get("conclusion").is_none(), "{report}");
    assert_eq!(report["text"]["status"], "additional", "{report}");
    assert!(
        report["text"]["div"]
            .as_str()
            .is_some_and(|text| text.contains("stand in the notes of this report")),
        "a reader that does not know the extension is told: {report}"
    );
    assert_eq!(
        notes(&report),
        [
            (
                String::from("18783-1"),
                String::from("Synthetic CT in three months.")
            ),
            (String::from("18783-1"), String::from("Synthetic referral.")),
            (
                String::from("59776-5"),
                String::from("Synthetic nodule of 7 mm.")
            ),
        ],
        "{report}"
    );
    Ok(())
}

#[test]
fn every_narrative_of_the_result_is_a_note_that_says_what_it_is() -> Result<(), Box<dyn Error>> {
    let (report, unread) = served(&with_only(&narrated())?)?;
    assert_eq!(notes(&report), expected(), "{report}");
    assert_eq!(
        unread,
        ["at0007"],
        "the composition's comment on what the received report lost alone is left out"
    );
    assert!(
        report.get("conclusionCode").is_none(),
        "a differential diagnosis is no conclusion: {report}"
    );
    Ok(())
}

/// The narratives whose element repeats, so each received note has a place.
const REPEATING: &[&str] = &["at0059", "at0058", "at0023"];

/// The report received with the notes of `sent`, stored and served again,
/// with the paths of the extensions declared not carried.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn received_with(extension: &Value) -> Result<(Value, Vec<String>), Box<dyn Error>> {
    let mut received = report();
    received["extension"] = extension.clone();
    let kept: Value = serde_json::from_str(&composition_of(&received)?)?;
    let lost = super::expressions_by(&mapping()?, &received_text_of(&received)?, |issue| {
        issue["details"]["text"]
            .as_str()
            .is_some_and(|text| text.contains("no structured element"))
    })?;
    let lost = lost
        .into_iter()
        .filter(|path| path.starts_with("DiagnosticReport.extension"))
        .collect();
    Ok((served(&kept)?.0, lost))
}

// NOTE: no specification governs this: our own design; a kind of note whose element occurs once has
// no place for several, so none is stored and each is declared.
#[test]
fn a_received_note_comes_back_or_is_declared() -> Result<(), Box<dyn Error>> {
    let (sent, _) = served(&with_only(&narrated())?)?;
    let (again, lost) = received_with(&sent["extension"])?;
    let mut kept: Vec<(String, String)> = NARRATIVES
        .iter()
        .filter(|(at, _, _)| REPEATING.contains(at))
        .map(|(_, name, kind)| ((*kind).to_owned(), format!("Synthetic {name}.")))
        .collect();
    kept.sort();
    assert_eq!(notes(&again), kept, "{again}");
    assert_eq!(
        lost.len(),
        NARRATIVES.len() - REPEATING.len() + 1,
        "each other note, and the report's link to its composition: {lost:?}"
    );
    Ok(())
}

/// Adds `items` to the observation's protocol, answering whether it found
/// one.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn add_protocol(canonical: &mut Value, items: &[Value]) -> bool {
    let protocol = &mut canonical["content"][0]["protocol"]["items"];
    let Some(held) = protocol.as_array_mut() else {
        return false;
    };
    held.extend(items.iter().cloned());
    true
}

// NOTE: valueset-diagnosticreport-notes: 55111-9 Procedure, the imaging procedure, which the archetype
// describes in at0049; its at0062 describes the clinical procedure around it.
#[test]
fn the_technique_is_the_imaging_procedure_and_the_clinical_one_is_named()
-> Result<(), Box<dyn Error>> {
    let mut canonical = with_only(&[])?;
    assert!(
        add_protocol(
            &mut canonical,
            &[
                element("at0049", "Technique summary", "Synthetic low dose."),
                element("at0062", "Procedure summary", "Synthetic sedation."),
                element("at0087", "Technique", "Synthetic technique"),
            ]
        ),
        "the observation holds a protocol"
    );
    let (report, unread) = served(&canonical)?;
    assert_eq!(
        notes(&report),
        [
            (String::from("55111-9"), String::from("Synthetic low dose.")),
            (
                String::from("Procedure summary"),
                String::from("Synthetic sedation.")
            ),
        ],
        "{report}"
    );
    assert!(unread.contains(&String::from("at0087")), "{unread:?}");
    assert!(
        report["text"]["div"]
            .as_str()
            .is_some_and(|text| text.contains("that this report does not show")),
        "{report}"
    );
    Ok(())
}

#[test]
fn of_two_received_findings_notes_neither_is_stored_and_both_are_declared()
-> Result<(), Box<dyn Error>> {
    let note = |text: &str| {
        serde_json::json!({
            "url": NOTE,
            "valueAnnotation": {
                "extension": [{
                    "url": "http://hl7.org/fhir/StructureDefinition/annotationType",
                    "valueCodeableConcept": {
                        "coding": [{"system": "http://loinc.org", "code": "59776-5"}]
                    }
                }],
                "text": text
            }
        })
    };
    let (again, lost) = received_with(&serde_json::json!([
        note("Synthetic left lung."),
        note("Synthetic right lung.")
    ]))?;
    assert!(notes(&again).is_empty(), "never one of the two: {again}");
    assert_eq!(
        lost.len(),
        3,
        "both, and the report's link to its composition: {lost:?}"
    );
    Ok(())
}
