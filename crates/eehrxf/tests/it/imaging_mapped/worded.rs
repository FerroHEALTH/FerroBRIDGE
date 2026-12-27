// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The radiologist's words in the sections `CompositionEuImaging` has for them
//! (#3261): in the words of the record, unless the caller writes the section.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::document::Document;
use eehrxf::document::imaging::{IMAGING_BUNDLE, IMAGING_SLOTS};
use eehrxf::document::section::{EmptyReason, Section};
use eehrxf::receive::ReceivedDocument;
use fhirconnect::engine::context::CallContext;
use serde_json::Value;

use super::narrated::{element, with_only};
use super::{
    COMPOSITION_EU_IMAGING, annex_iii, imaging, imaging_document, mapping, only, reference,
    settings, with_sections,
};

/// The canonical URL of a section's note.
const NOTE: &str = "http://hl7.org/fhir/StructureDefinition/note";

/// The document of the report `canonical` holds, before its sections.
fn mapped(canonical: &Value) -> Result<(Document, String), Box<dyn Error>> {
    let (mut document, subject, device) =
        imaging_document("urn:uuid:5b0c3f7e-0000-4000-8000-000000003261")?;
    let run = mapping()?.to_fhir_with(
        &canonical.to_string(),
        &settings(),
        CallContext::new()
            .with_patient(reference(&subject))
            .with_who(reference(&device)),
    )?;
    document.with_mapped_report(run.bundle())?;
    let study = document.studies().next().ok_or("the study")?.to_owned();
    Ok((document, study))
}

/// The document `Bundle` as JSON, held to its profiles.
fn conforming(mut document: Document) -> Result<Value, Box<dyn Error>> {
    document.with_metadata(annex_iii("18748-4"));
    let text = serde_json::to_string(&document.into_bundle()?)?;
    ReceivedDocument::read(&text)?
        .check(&imaging(IMAGING_BUNDLE)?, &imaging(COMPOSITION_EU_IMAGING)?)?;
    Ok(serde_json::from_str(&text)?)
}

/// The section of `bundle` coded `code`.
fn section(bundle: &Value, code: &str) -> Result<Option<Value>, Box<dyn Error>> {
    Ok(only(bundle, "Composition")?["section"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|section| section["code"]["coding"][0]["code"] == code)
        .cloned())
}

/// The words `section` holds as notes.
fn notes(section: &Value) -> Vec<&str> {
    section["extension"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|extension| extension["url"] == NOTE)
        .filter_map(|extension| extension["valueAnnotation"]["text"].as_str())
        .collect()
}

#[test]
fn the_words_of_a_report_stand_in_their_sections_and_none_is_made_up() -> Result<(), Box<dyn Error>>
{
    let canonical = with_only(&[
        element("at0008", "Imaging findings", "Synthetic nodule of 7 mm."),
        element("at0056", "Comparison findings", "Synthetic growth of 2 mm."),
        element("at0059", "Recommendation", "Synthetic CT in three months."),
        element("at0059", "Recommendation", "Synthetic referral."),
    ])?;
    let (mut document, study) = mapped(&canonical)?;
    with_sections(&mut document, &study)?;
    let bundle = conforming(document)?;
    for (code, words) in [
        ("59776-5", vec!["Synthetic nodule of 7 mm."]),
        ("18834-2", vec!["Synthetic growth of 2 mm."]),
        (
            "18783-1",
            vec!["Synthetic CT in three months.", "Synthetic referral."],
        ),
    ] {
        let held = section(&bundle, code)?.ok_or(code)?;
        assert_eq!(words, notes(&held), "{held}");
        assert!(held.get("emptyReason").is_none(), "{held}");
        assert_eq!("additional", held["text"]["status"], "{held}");
        for said in words {
            assert!(
                held["text"]["div"]
                    .as_str()
                    .is_some_and(|div| div.contains(&format!("<p>{said}</p>"))),
                "every reader shows it: {held}"
            );
        }
    }
    assert_eq!(
        None,
        section(&bundle, "19005-8")?,
        "the record holds no impression"
    );
    Ok(())
}

/// What limits the findings stands with them, each under its own name, and in no other
/// section (#3504).
#[test]
fn what_qualifies_the_findings_stands_in_their_section() -> Result<(), Box<dyn Error>> {
    let mut canonical = with_only(&[
        element("at0008", "Imaging findings", "Synthetic nodule of 7 mm."),
        element("at0023", "Comment", "Synthetic remark."),
        element("at0063", "Imaging quality", "Synthetic poor."),
        element(
            "at0057",
            "Imaging quality description",
            "Synthetic motion blur.",
        ),
    ])?;
    let event = canonical
        .pointer_mut("/content/0/data/events/0")
        .ok_or("the event of the result")?;
    event["state"] = serde_json::json!({
        "_type": "ITEM_TREE",
        "name": {"_type": "DV_TEXT", "value": "Tree"},
        "archetype_node_id": "at0047",
        "items": [element("at0048", "Confounding factors", "Synthetic patient moved.")]
    });
    let (mut document, study) = mapped(&canonical)?;
    with_sections(&mut document, &study)?;
    let bundle = conforming(document)?;
    let qualifying = [
        "Comment: Synthetic remark.",
        "Confounding factors: Synthetic patient moved.",
        "Imaging quality: Synthetic poor.",
        "Imaging quality description: Synthetic motion blur.",
    ];
    let findings = section(&bundle, "59776-5")?.ok_or("the findings")?;
    let held = notes(&findings);
    assert_eq!(
        [&["Synthetic nodule of 7 mm."][..], &qualifying[..]].concat(),
        held,
        "{findings}"
    );
    for other in only(&bundle, "Composition")?["section"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|section| section["code"]["coding"][0]["code"] != "59776-5")
    {
        for words in qualifying {
            assert!(!other.to_string().contains(words), "{words}: {other}");
        }
    }
    Ok(())
}

/// What qualifies the findings does not stand in for them (#3504).
#[test]
fn a_qualifier_without_findings_stands_beside_the_word_that_there_are_none()
-> Result<(), Box<dyn Error>> {
    let canonical = with_only(&[element("at0063", "Imaging quality", "Synthetic poor.")])?;
    let (mut document, study) = mapped(&canonical)?;
    with_sections(&mut document, &study)?;
    let bundle = conforming(document)?;
    let findings = section(&bundle, "59776-5")?.ok_or("the findings")?;
    assert_eq!(vec!["Imaging quality: Synthetic poor."], notes(&findings));
    let shown = findings["text"]["div"].as_str().ok_or("a narrative")?;
    for said in [
        "The report has no text marked for this section.",
        "Imaging quality: Synthetic poor.",
    ] {
        assert!(shown.contains(&format!("<p>{said}</p>")), "{said}: {shown}");
    }
    Ok(())
}

#[test]
fn a_required_section_without_words_says_that_the_record_has_none() -> Result<(), Box<dyn Error>> {
    let canonical = with_only(&[element(
        "at0014",
        "Clinical summary",
        "Synthetic cough for six weeks.",
    )])?;
    let (mut document, study) = mapped(&canonical)?;
    for slot in IMAGING_SLOTS.iter().take(2) {
        let section = Section::new(slot, vec![format!("{}.", slot.title)]);
        document.with_section(if slot.slice == "imagingstudy" {
            section.with_entry(study.clone())
        } else {
            section.empty_because(EmptyReason::Unavailable)
        })?;
    }
    let bundle = conforming(document)?;
    let history = section(&bundle, "11329-0")?.ok_or("the history")?;
    assert_eq!(vec!["Synthetic cough for six weeks."], notes(&history));
    let procedure = section(&bundle, "55111-9")?.ok_or("the procedure")?;
    assert_eq!(
        "unavailable", procedure["emptyReason"]["coding"][0]["code"],
        "{procedure}"
    );
    assert_eq!("generated", procedure["text"]["status"], "{procedure}");
    Ok(())
}

#[test]
fn a_section_the_caller_writes_stays_the_callers() -> Result<(), Box<dyn Error>> {
    let canonical = with_only(&[element("at0008", "Imaging findings", "Synthetic nodule.")])?;
    let (mut document, study) = mapped(&canonical)?;
    with_sections(&mut document, &study)?;
    let slot = IMAGING_SLOTS
        .iter()
        .find(|slot| slot.slice == "findings")
        .ok_or("the findings slot")?;
    document.with_section(
        Section::new(slot, vec![String::from("The caller's own findings.")])
            .empty_because(EmptyReason::Unavailable),
    )?;
    let bundle = conforming(document)?;
    let findings = section(&bundle, "59776-5")?.ok_or("the findings")?;
    assert!(notes(&findings).is_empty(), "{findings}");
    assert!(
        findings["text"]["div"]
            .as_str()
            .is_some_and(|div| div.contains("The caller&#39;s own findings.")),
        "{findings}"
    );
    Ok(())
}
