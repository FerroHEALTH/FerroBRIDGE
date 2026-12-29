// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What is said about a measurement of an electrocardiogram or a spirometry: that two
//! leads were reversed, or that a drug was given before. It is stored with the value
//! it came with, and goes out again with it.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::Value;

use super::blown::{fev1, fvc, spirometry_of};
use super::judged::{committed, electrocardiogram_of, quantity};
use super::measured::result;
use super::taken::{event_of, named, taken, two_volumes};
use super::{BASE, ECG_CONTEXT, SPIROMETRY_CONTEXT, document_of, text};

/// An electrocardiogram of two values whose leads were reversed, with a remark.
fn reversed() -> Result<String, Box<dyn Error>> {
    let mut composition: Value = serde_json::from_str(&electrocardiogram_of(&[
        quantity("at0008", "QTc interval global", "520", "ms"),
        quantity("at0021", "QRS axis", "120", "deg"),
        text("at0101", "Finding", "Synthetic right axis"),
        text("at0090", "Comment", "Synthetic repeat."),
        text("at0089", "Conclusion", "Synthetic long QT."),
    ]))?;
    composition["content"][0]["protocol"] = serde_json::json!({
        "_type": "ITEM_TREE",
        "name": {"_type": "DV_TEXT", "value": "Tree"},
        "archetype_node_id": "at0003",
        "items": [serde_json::from_str::<Value>(
            &text("at0102", "Technical quality", "Synthetic limb leads reversed")
        )?]
    });
    Ok(composition.to_string())
}

/// A spirometry of two volumes, measured after a drug.
fn after_a_drug() -> Result<String, Box<dyn Error>> {
    let mut composition: Value = serde_json::from_str(&spirometry_of(&[fev1(), fvc()], None)?)?;
    composition["content"][0]["data"]["events"][0]["name"]["value"] =
        Value::from("Post bronchodilator");
    Ok(composition.to_string())
}

// NOTE: R4 Observation.note: "Comments about the observation or the results". The archetypes have one
// comment for the whole event (at0090 and at0101), so it stands there and goes out with each value.
// Nobody concluded the spirometry, so its report is `unknown`, a status the record has no place for.
#[test]
fn a_doubt_comes_back_with_each_value_and_stays_the_same() -> Result<(), Box<dyn Error>> {
    for (context, sent, values, said, told) in [
        (
            ECG_CONTEXT,
            reversed()?,
            &["QTc interval global", "QRS axis", "Finding"][..],
            &["Synthetic limb leads reversed", "Synthetic repeat."][..],
            &[
                "DiagnosticReport.code",
                "DiagnosticReport.text",
                "Observation.category[0]",
                "Observation.code",
                "Observation.status",
            ][..],
        ),
        (
            SPIROMETRY_CONTEXT,
            after_a_drug()?,
            &["FEV1", "FVC"],
            &["Post bronchodilator"],
            &[
                "DiagnosticReport.code",
                "DiagnosticReport.status",
                "Observation.category[0]",
                "Observation.status",
            ],
        ),
    ] {
        let notes: Vec<Value> = said
            .iter()
            .map(|said| serde_json::json!({ "text": said }))
            .collect();
        let first = document_of(
            context,
            &sent,
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e230",
        )?;
        let kept = taken(context, &first)?;
        assert_eq!(super::left(&kept)?, told, "{context}");
        let second = document_of(
            context,
            &committed(kept.composition())?,
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e231",
        )?;
        for value in values {
            for bundle in [&first, &second] {
                let measured = result(bundle, value)?;
                assert_eq!(measured["note"], Value::from(notes.clone()), "{measured}");
            }
        }
        assert_eq!(
            event_of(&taken(context, &second)?)?,
            event_of(&kept)?,
            "{context}: the record is the same the second time"
        );
    }
    Ok(())
}

#[test]
fn what_two_results_say_stands_once_and_with_both() -> Result<(), Box<dyn Error>> {
    let mut bundle = document_of(
        SPIROMETRY_CONTEXT,
        &spirometry_of(&[fev1(), fvc()], None)?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e232",
    )?;
    named(&mut bundle, "FEV1")?["note"] =
        serde_json::json!([{"text": "Synthetic cough"}, {"text": "Synthetic poor effort"}]);
    named(&mut bundle, "FVC")?["note"] =
        serde_json::json!([{"text": "Synthetic poor effort"}, {"text": "Synthetic leak"}]);
    let kept = taken(SPIROMETRY_CONTEXT, &bundle)?;
    let again = document_of(
        SPIROMETRY_CONTEXT,
        &committed(kept.composition())?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e233",
    )?;
    for (name, value) in [("FEV1", 2.1), ("FVC", 4.2)] {
        let measured = result(&again, name)?;
        assert_eq!(measured["valueQuantity"]["value"], value, "{measured}");
        let mut said: Vec<&str> = measured["note"]
            .as_array()
            .ok_or("the notes")?
            .iter()
            .filter_map(|note| note["text"].as_str())
            .collect();
        said.sort_unstable();
        assert_eq!(
            said,
            ["Synthetic cough", "Synthetic leak", "Synthetic poor effort"],
            "{measured}"
        );
    }
    Ok(())
}

// NOTE: R4 Annotation.text is 1..1, so a note that says itself in an extension alone has no words to store.
#[test]
fn a_value_whose_note_has_no_place_is_left_out_and_named() -> Result<(), Box<dyn Error>> {
    let mut bundle = document_of(
        SPIROMETRY_CONTEXT,
        &spirometry_of(&[fev1(), fvc()], None)?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e234",
    )?;
    named(&mut bundle, "FEV1")?["note"] = serde_json::json!([{
        "_text": {"extension": [{
            "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode": "masked"
        }]}
    }]);
    let kept = taken(SPIROMETRY_CONTEXT, &bundle)?;
    let held = event_of(&kept)?;
    assert!(held.contains(r#""magnitude":4.2"#), "{held}");
    assert!(!held.contains(r#""magnitude":2.1"#), "{held}");
    assert!(
        kept.not_carried()
            .iter()
            .any(|path| path.starts_with("Bundle.entry[")),
        "{:?}",
        kept.not_carried()
    );
    Ok(())
}

/// The FEV1 `resource` with the words `note`, where there are any, and with its time or
/// without one as `timed` says.
fn remarked(resource: &mut Value, note: Option<&str>, timed: bool) -> Result<(), Box<dyn Error>> {
    let members = resource.as_object_mut().ok_or("the resource")?;
    if let Some(note) = note {
        members.insert(String::from("note"), serde_json::json!([{ "text": note }]));
    }
    if !timed {
        members.remove("effectiveDateTime").ok_or("its time")?;
    }
    Ok(())
}

// NOTE: openEHR-EHR-OBSERVATION.spirometry_result.v2 at0101 is one comment of the whole event, so a volume
// before a drug and one after it would both stand under the words of the one.
#[test]
fn two_volumes_whose_notes_differ_are_left_out_and_named() -> Result<(), Box<dyn Error>> {
    for (first, second, timed) in [
        (None, Some("Post bronchodilator"), true),
        (None, Some("Post bronchodilator"), false),
        (Some("Baseline"), Some("Post bronchodilator"), true),
        (Some("Post bronchodilator"), None, true),
    ] {
        let bundle = two_volumes(
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e237",
            |one, other| {
                remarked(one, first, timed)?;
                remarked(other, second, timed)
            },
        )?;
        let kept = taken(SPIROMETRY_CONTEXT, &bundle)?;
        let held = event_of(&kept)?;
        assert!(held.contains(r#""magnitude":4.2"#), "the FVC: {held}");
        for gone in [
            r#""magnitude":2.1"#,
            r#""magnitude":2.9"#,
            "Baseline",
            "Post bronchodilator",
        ] {
            assert!(!held.contains(gone), "{first:?}, {second:?}: {held}");
        }
        let issues = &kept.outcome().ok_or("the outcome")?.issue;
        let named = issues
            .iter()
            .filter_map(|issue| issue.details.as_ref()?.text.as_ref()?.value.as_deref());
        assert_eq!(
            named
                .filter(|text| text.starts_with("the resource is left out of the composition"))
                .count(),
            2,
            "{first:?}, {second:?}: {:?}",
            kept.not_carried()
        );
    }
    Ok(())
}

#[test]
fn two_volumes_that_say_the_same_are_both_stored() -> Result<(), Box<dyn Error>> {
    for note in [None, Some("Post bronchodilator")] {
        let bundle = two_volumes(
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e238",
            |one, other| {
                remarked(one, note, true)?;
                remarked(other, note, true)
            },
        )?;
        let held = event_of(&taken(SPIROMETRY_CONTEXT, &bundle)?)?;
        for volume in [r#""magnitude":2.1"#, r#""magnitude":2.9"#] {
            assert!(held.contains(volume), "{note:?}: {held}");
        }
    }
    Ok(())
}

// NOTE: R4 bundle.html#references: an entry may be known by its `fullUrl` alone, with no `id` in its resource.
#[test]
fn the_words_of_a_device_with_no_id_stand_in_a_concluded_report() -> Result<(), Box<dyn Error>> {
    let mut bundle = document_of(
        ECG_CONTEXT,
        &electrocardiogram_of(&[
            text("at0009", "Device interpretation", "Synthetic infarction."),
            text("at0089", "Conclusion", "Synthetic normal ECG."),
        ]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e235",
    )?;
    let device = named(&mut bundle, "Device interpretation")?;
    assert_eq!(device["status"], "preliminary", "{device}");
    let id = device["id"].as_str().ok_or("an id")?.to_owned();
    device
        .as_object_mut()
        .ok_or("the resource")?
        .remove("id")
        .ok_or("its id")?;
    let urn = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e236";
    let addressed = bundle
        .to_string()
        .replace(&format!("{BASE}/Observation/{id}"), urn)
        .replace(&format!("\"Observation/{id}\""), &format!("\"{urn}\""))
        // A relative reference has no base in an entry that a urn names.
        .replace(
            "\"Patient/synthetic-patient\"",
            &format!("\"{BASE}/Patient/synthetic-patient\""),
        );
    let held = event_of(&taken(ECG_CONTEXT, &serde_json::from_str(&addressed)?)?)?;
    for words in ["Synthetic infarction.", "Synthetic normal ECG."] {
        assert!(held.contains(words), "{words}: {held}");
    }
    Ok(())
}
