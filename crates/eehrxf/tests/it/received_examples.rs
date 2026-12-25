// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The published example documents of the four categories, each received into
//! the composition of its shipped project: which of their entries are left out
//! because the composition would say something else than they do. An ordinary
//! entry on that list is a gap in a mapping.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;
use std::io::Read;
use std::path::PathBuf;

use eehrxf::mapping::Mapping;
use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::{COMMENT_LEAD, ReceivedComposition};
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::operations::run::Settings;
use flate2::read::GzDecoder;
use serde_json::{Value, json};

use super::support::{eps_package, hdr_package, imaging_package, lab_package};
use super::{discharge_mapped, eps_mapped, imaging_mapped, lab_mapped};

/// The instant each run pins.
const NOW: &str = "2026-10-06T10:00:00Z";

/// The summary example that holds an entry in most sections.
const SUMMARY: &str = "Bundle-Instance-Bundle-1a24e60d-9b12-4109-a50a-07249a4f21c3.json";

/// The document examples of the guides, each with the entries left out of it,
/// by place and element, or with why it is refused.
///
/// No node of the summary's template holds a `Composition.status`, so a
/// preliminary summary is refused. The two diagnoses are resolved and the
/// procedure states a period, and the discharge template has no row for either.
const EXPECTED: [(&str, &[&str]); 14] = [
    (
        "Bundle-EPSExampleBundle01NoProblemsMedicationAllergies.json",
        &["refused: `preliminary` of `Composition.status`"],
    ),
    (SUMMARY, &[]),
    ("Bundle-DischargeBundle-Novak-Petr-Subsections.json", &[]),
    ("Bundle-HDR-Luigi-De-Luca-Example.json", &[]),
    ("Bundle-HDR-Paolo-Marcheschi-Example.json", &[]),
    ("Bundle-HDR-Reijer-Wolff-Example.json", &[]),
    (
        "Bundle-bundle-swart.json",
        &[
            "Bundle.entry[1] Condition.clinicalStatus",
            "Bundle.entry[2] Condition.clinicalStatus",
            "Bundle.entry[15] Procedure.performed",
        ],
    ),
    ("Bundle-BundleHepatitisPanel.json", &[]),
    ("Bundle-BundleLabResultMicroCultureSusc.json", &[]),
    ("Bundle-BundleLabResultReportPOC.json", &[]),
    (
        "Bundle-IT-CDA2FHIR-17e2cad1-c3e3-4901-adb1-c35a0b82b883.json",
        &[],
    ),
    ("Bundle-SimpleChemistryResultReport.json", &[]),
    ("Bundle-bundle-report-semi-structured.json", &[]),
    ("Bundle-bundle-report-structured.json", &[]),
];

/// Returns the document examples of the guide package at `path`, by file name.
fn documents(path: PathBuf) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let mut archive = tar::Archive::new(GzDecoder::new(std::fs::File::open(path)?));
    let mut found = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let member = entry.path()?.to_string_lossy().into_owned();
        let Some(file) = member
            .strip_prefix("package/examples/")
            .or_else(|| member.strip_prefix("package/example/"))
            .filter(|file| file.starts_with("Bundle-"))
        else {
            continue;
        };
        let mut text = String::new();
        entry.read_to_string(&mut text)?;
        let bundle: Value = serde_json::from_str(&text)?;
        if bundle["type"] == "document" && !file.contains("minimal-metadata") {
            found.push((file.to_owned(), text));
        }
    }
    found.sort();
    Ok(found)
}

/// Returns the settings of a run over a summary.
fn settings() -> Settings {
    Settings::new("Device/ferrobridge-eehrxf-test", NOW).with_defaults(
        Defaults::at(NOW)
            .with_language("en")
            .with_territory("NL")
            .with_composer("Synthetic composer"),
    )
}

/// Returns each entry `received` declares left out, by its place and the
/// element it was left out for.
fn left_out(received: &ReceivedComposition) -> Result<Vec<String>, Box<dyn Error>> {
    let outcome = serde_json::to_value(received.outcome())?;
    let issues = outcome["issue"].as_array().cloned().unwrap_or_default();
    Ok(issues
        .iter()
        .filter_map(|issue| {
            let place = issue["expression"][0].as_str()?;
            let text = issue["details"]["text"].as_str()?;
            let (_, rest) = text
                .split_once("no place for its ")
                .or_else(|| text.split_once("requires a value for its "))?;
            let (element, _) = rest.split_once([' ', ','])?;
            Some(format!("{place} {element}"))
        })
        .collect())
}

/// Returns what is left out of the document `text`, or why it is refused.
fn answer(
    mapping: &Mapping,
    settings: &Settings,
    text: &str,
) -> Result<Vec<String>, Box<dyn Error>> {
    let refused = match mapping.to_openehr(&ReceivedDocument::read(text)?, settings) {
        Ok(received) => return left_out(&received),
        Err(refused) => refused,
    };
    let mut cause: &dyn Error = &refused;
    while let Some(inner) = cause.source() {
        cause = inner;
    }
    let said = cause.to_string();
    let named = said
        .strip_prefix("the composition has no place for ")
        .and_then(|rest| rest.split_once(", and without it"))
        .map_or(said.as_str(), |(named, _)| named);
    Ok(vec![format!("refused: {named}")])
}

#[test]
fn no_ordinary_entry_of_a_published_document_is_left_out() -> Result<(), Box<dyn Error>> {
    let mut found = Vec::new();
    for (mapping, settings, package) in [
        (eps_mapped::summary()?, settings(), eps_package()),
        (
            discharge_mapped::mapping()?,
            discharge_mapped::settings(),
            hdr_package(),
        ),
        (
            lab_mapped::mapping()?,
            lab_mapped::settings(),
            lab_package(),
        ),
        (
            imaging_mapped::mapping()?,
            imaging_mapped::settings(),
            imaging_package(),
        ),
    ] {
        for (file, text) in documents(package)? {
            found.push((file, answer(&mapping, &settings, &text)?));
        }
    }
    let expected: Vec<(String, Vec<String>)> = EXPECTED
        .iter()
        .map(|(file, entries)| {
            let entries = entries.iter().map(|entry| String::from(*entry)).collect();
            (String::from(*file), entries)
        })
        .collect();
    assert_eq!(found, expected);
    Ok(())
}

/// Returns the published summary with the resource at each place of `changes`
/// holding the value given for the element.
fn summary_with(changes: &[(usize, &str, Value)]) -> Result<String, Box<dyn Error>> {
    let (_, text) = documents(eps_package())?
        .into_iter()
        .find(|(file, _)| file == SUMMARY)
        .ok_or("the summary example")?;
    let mut document: Value = serde_json::from_str(&text)?;
    for (place, element, value) in changes {
        document["entry"][*place]["resource"][*element] = value.clone();
    }
    Ok(document.to_string())
}

/// Returns the content of `received`, its canonical JSON on one line.
fn content(received: &ReceivedComposition) -> Result<(Value, String), Box<dyn Error>> {
    let composition: Value = serde_json::from_str(received.composition())?;
    let content = composition["content"].to_string();
    Ok((composition, content))
}

// CKM CLUSTER.medication_order_summary.v0 at0024 "Completed" and CLUSTER.problem_qualifier.v2 at0084
// "Resolved" hold the two statuses, so neither entry is left out for one.
#[test]
fn a_finished_medicine_and_a_resolved_diagnosis_are_stored_as_that() -> Result<(), Box<dyn Error>> {
    let text = summary_with(&[
        (17, "status", json!("completed")),
        (
            11,
            "clinicalStatus",
            json!({"coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/condition-clinical",
                "code": "resolved"
            }]}),
        ),
    ])?;
    let received =
        eps_mapped::summary()?.to_openehr(&ReceivedDocument::read(&text)?, &settings())?;
    assert_eq!(left_out(&received)?, Vec::<String>::new());
    let (_, content) = content(&received)?;
    for code in ["at0024", "at0084"] {
        assert_eq!(
            content
                .matches(&format!(r#""code_string":"{code}""#))
                .count(),
            1,
            "{code}: {content}"
        );
    }
    assert_eq!(
        content.matches(r#""_type":"INSTRUCTION""#).count(),
        11,
        "each medicine is one order"
    );
    assert_eq!(
        content.matches(r#""_type":"ACTION""#).count(),
        3,
        "and the vaccinations are the only actions"
    );
    Ok(())
}

// No row takes `not-taken`: the archetype's nearest status, at0023 "Cancelled", says another thing.
#[test]
fn the_comment_of_a_summary_tells_which_medicine_was_left_out_and_why() -> Result<(), Box<dyn Error>>
{
    let text = summary_with(&[(19, "status", json!("not-taken"))])?;
    let received =
        eps_mapped::summary()?.to_openehr(&ReceivedDocument::read(&text)?, &settings())?;
    assert_eq!(
        left_out(&received)?,
        ["Bundle.entry[19] MedicationStatement.status"]
    );
    let (composition, content) = content(&received)?;
    assert_eq!(content.matches(r#""_type":"INSTRUCTION""#).count(), 10);
    let comment = &composition["context"]["other_context"]["items"][0];
    assert_eq!(comment["archetype_node_id"], "at0.1");
    assert_eq!(
        comment["value"]["value"],
        format!("{COMMENT_LEAD}MedicationStatement left out for its status (Bundle.entry[19])")
    );
    Ok(())
}

// FHIR R4 leaves Medication.code optional. CKM INSTRUCTION.medication_order.v3 requires a name of the
// medicine, at0070, so one that states its ingredient alone gives no order.
#[test]
fn a_medicine_without_a_name_is_left_out_and_its_form_is_named() -> Result<(), Box<dyn Error>> {
    let whole = summary_with(&[])?;
    let received =
        eps_mapped::summary()?.to_openehr(&ReceivedDocument::read(&whole)?, &settings())?;
    for element in ["Medication.form", "Medication.ingredient"] {
        assert!(
            received
                .not_carried()
                .iter()
                .any(|path| path.starts_with(element)),
            "{element}: {:?}",
            received.not_carried()
        );
    }
    let mut document: Value = serde_json::from_str(&whole)?;
    document["entry"][16]["resource"]
        .as_object_mut()
        .ok_or("the medicine")?
        .remove("code");
    let received = eps_mapped::summary()?
        .to_openehr(&ReceivedDocument::read(&document.to_string())?, &settings())?;
    assert_eq!(
        left_out(&received)?,
        ["Bundle.entry[17] MedicationStatement.medication"]
    );
    let (composition, content) = content(&received)?;
    assert_eq!(content.matches(r#""_type":"INSTRUCTION""#).count(), 10);
    assert_eq!(
        composition["context"]["other_context"]["items"][0]["value"]["value"],
        format!("{COMMENT_LEAD}MedicationStatement left out for its medication (Bundle.entry[17])")
    );
    Ok(())
}

// FHIR R4 Observation.status `amended` and `corrected` are results that count; Procedure.status
// `unknown` does not say the procedure was carried out, which an ACTION at its last step would.
#[test]
fn a_corrected_result_is_stored_and_a_procedure_of_unknown_status_is_not()
-> Result<(), Box<dyn Error>> {
    let changed = |package: PathBuf,
                   wanted: &str,
                   place: usize,
                   status: &str|
     -> Result<String, Box<dyn Error>> {
        let (_, text) = documents(package)?
            .into_iter()
            .find(|(file, _)| file == wanted)
            .ok_or("the example")?;
        let mut document: Value = serde_json::from_str(&text)?;
        document["entry"][place]["resource"]["status"] = json!(status);
        Ok(document.to_string())
    };
    for status in ["amended", "corrected"] {
        let text = changed(lab_package(), "Bundle-BundleHepatitisPanel.json", 4, status)?;
        let left = answer(&lab_mapped::mapping()?, &lab_mapped::settings(), &text)?;
        assert_eq!(left, Vec::<String>::new(), "{status}");
    }
    let text = changed(
        hdr_package(),
        "Bundle-HDR-Luigi-De-Luca-Example.json",
        8,
        "unknown",
    )?;
    let left = answer(
        &discharge_mapped::mapping()?,
        &discharge_mapped::settings(),
        &text,
    )?;
    assert_eq!(left, ["Bundle.entry[8] Procedure.status"]);
    Ok(())
}
