// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Who has judged an electrocardiogram or a spirometry: a person, the device
//! alone or nobody, as the report's status says it out of openEHR and as a
//! received report is stored.

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::ReceivedComposition;
use fhirconnect::engine::context::CallContext;
use serde_json::Value;

use super::super::support::emit;
use super::{
    ECG_CONTEXT, SPIROMETRY_CONTEXT, composition, document_of, electrocardiogram, left_out_of,
    mapping, observation, only, receive_settings, reference, spirometry, text,
};

/// An electrocardiogram result holding `items`.
pub(super) fn electrocardiogram_of(items: &[String]) -> String {
    composition(&observation(
        "openEHR-EHR-OBSERVATION.ecg_result.v1",
        "ECG result",
        "at0005",
        &items.join(","),
    ))
}

/// A quantity element `node` named `name`.
pub(super) fn quantity(node: &str, name: &str, magnitude: &str, units: &str) -> String {
    format!(
        r#"{{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "{name}" }}, "archetype_node_id": "{node}", "value": {{ "_type": "DV_QUANTITY", "magnitude": {magnitude}, "units": "{units}" }} }}"#
    )
}

/// A spirometry result with a measured FEV1 and its predicted value, which
/// nobody has interpreted.
fn uninterpreted_spirometry() -> String {
    let volume = format!(
        r#"{{ "_type": "CLUSTER", "name": {{ "_type": "DV_CODED_TEXT", "value": "FEV1", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "local" }}, "code_string": "at0067" }} }}, "archetype_node_id": "at0052", "items": [{}, {}] }}"#,
        quantity("at0053", "Result", "2.1", "L"),
        quantity("at0054", "Predicted result", "3.4", "L"),
    );
    composition(&observation(
        "openEHR-EHR-OBSERVATION.spirometry_result.v2",
        "Spirometry result",
        "at0003",
        &[volume, text("at0101", "Comment", "Synthetic poor effort.")].join(","),
    ))
}

// NOTE: R4 diagnostic-report-status, `final`: "complete and verified by an authorized person".
#[test]
fn an_ecg_that_only_a_device_has_read_is_no_final_report() -> Result<(), Box<dyn Error>> {
    let bundle = document_of(
        ECG_CONTEXT,
        &electrocardiogram_of(&[
            text(
                "at0009",
                "Device interpretation",
                "Synthetic possible infarction.",
            ),
            text("at0090", "Comment", "Synthetic leads reversed, repeat."),
        ]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f004",
    )?;
    let report = only(&bundle, "DiagnosticReport")?;
    assert_eq!(report["status"], "partial", "{report}");
    assert!(report.get("conclusion").is_none(), "{report}");
    assert!(report.get("conclusionCode").is_none(), "{report}");
    assert_eq!(
        report["result"].as_array().map(Vec::len),
        Some(1),
        "{report}"
    );
    let said = only(&bundle, "Observation")?;
    assert_eq!(said["status"], "preliminary", "{said}");
    assert_eq!(said["code"]["text"], "Device interpretation", "{said}");
    let coding = |system: &str, code: &str, display: &str| {
        serde_json::json!([{
            "system": format!("http://terminology.hl7.org/CodeSystem/{system}"),
            "code": code,
            "display": display
        }])
    };
    assert_eq!(
        said["category"][0]["coding"],
        coding("observation-category", "procedure", "Procedure"),
        "{said}"
    );
    assert_eq!(
        said["code"]["coding"],
        coding("v3-NullFlavor", "OTH", "other"),
        "no code of the value set says what it is: {said}"
    );
    assert_eq!(
        said["valueCodeableConcept"]["text"], "Synthetic possible infarction.",
        "{said}"
    );
    assert_eq!(said["effectiveDateTime"], "2026-11-20T08:30:00Z", "{said}");
    assert_eq!(report["text"]["status"], "additional", "{report}");
    assert!(
        report["text"]["div"]
            .as_str()
            .is_some_and(|text| text.contains("that this report does not show")),
        "the reader is told of the comment: {report}"
    );
    emit("eehrxf-test-report-ecg-device", &bundle.to_string())?;
    Ok(())
}

#[test]
fn a_conclusion_beside_a_device_interpretation_is_final_and_the_person_s()
-> Result<(), Box<dyn Error>> {
    let bundle = document_of(
        ECG_CONTEXT,
        &electrocardiogram_of(&[
            text(
                "at0009",
                "Device interpretation",
                "Synthetic possible infarction.",
            ),
            text("at0089", "Conclusion", "Synthetic normal ECG."),
        ]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f005",
    )?;
    let report = only(&bundle, "DiagnosticReport")?;
    assert_eq!(report["status"], "final", "{report}");
    assert_eq!(report["conclusion"], "Synthetic normal ECG.");
    let said = only(&bundle, "Observation")?;
    assert_eq!(said["status"], "preliminary", "{said}");
    assert_eq!(said["code"]["text"], "Device interpretation", "{said}");
    assert!(
        report.get("text").is_none(),
        "nothing is left out: {report}"
    );
    Ok(())
}

#[test]
fn an_ecg_or_a_spirometry_nobody_has_judged_has_an_unknown_status() -> Result<(), Box<dyn Error>> {
    for (context, composition, identifier) in [
        (
            ECG_CONTEXT,
            electrocardiogram_of(&[text("at0090", "Comment", "Synthetic comment.")]),
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f006",
        ),
        (
            SPIROMETRY_CONTEXT,
            uninterpreted_spirometry(),
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f007",
        ),
    ] {
        let bundle = document_of(context, &composition, identifier)?;
        let report = only(&bundle, "DiagnosticReport")?;
        assert_eq!(report["status"], "unknown", "{report}");
        assert!(report.get("conclusion").is_none(), "{report}");
        assert_eq!(report["text"]["status"], "additional", "{report}");
    }
    Ok(())
}

// NOTE: RM data_structures §ELEMENT: an element with no value holds a `null_flavour`, so nothing was
// concluded.
#[test]
fn a_conclusion_that_holds_no_value_makes_no_final_report() -> Result<(), Box<dyn Error>> {
    let empty = |node: &str, name: &str| {
        format!(
            r#"{{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "{name}" }}, "archetype_node_id": "{node}", "null_flavour": {{ "_type": "DV_CODED_TEXT", "value": "unknown", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "openehr" }}, "code_string": "253" }} }} }}"#
        )
    };
    for (context, composition, identifier) in [
        (
            ECG_CONTEXT,
            electrocardiogram_of(&[empty("at0089", "Conclusion")]),
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f008",
        ),
        (
            SPIROMETRY_CONTEXT,
            composition(&observation(
                "openEHR-EHR-OBSERVATION.spirometry_result.v2",
                "Spirometry result",
                "at0003",
                &empty("at0130", "Clinical interpretation"),
            )),
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f009",
        ),
    ] {
        let bundle = document_of(context, &composition, identifier)?;
        let report = only(&bundle, "DiagnosticReport")?;
        assert_eq!(report["status"], "unknown", "{report}");
    }
    Ok(())
}

#[test]
fn a_remark_no_element_carries_is_told_to_the_reader() -> Result<(), Box<dyn Error>> {
    let bundle = document_of(
        ECG_CONTEXT,
        &electrocardiogram_of(&[
            text("at0089", "Conclusion", "Synthetic normal ECG."),
            text("at0090", "Comment", "Synthetic leads reversed, repeat."),
        ]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f010",
    )?;
    let report = only(&bundle, "DiagnosticReport")?;
    assert_eq!(report["status"], "final", "{report}");
    assert_eq!(report["text"]["status"], "additional", "{report}");
    Ok(())
}

// NOTE: no specification governs this: our own design, one report describes one event, so a record
// of two is refused and no event's status stands for the other.
#[test]
fn a_record_of_two_events_is_refused() -> Result<(), Box<dyn Error>> {
    let mut composition: Value = serde_json::from_str(&electrocardiogram())?;
    let events = composition["content"][0]["data"]["events"]
        .as_array_mut()
        .ok_or("the events")?;
    let mut second = events.first().ok_or("the event")?.clone();
    second["data"]["items"] = serde_json::json!([]);
    events.push(second);
    let run = mapping(ECG_CONTEXT)?.to_fhir_with(
        &serde_json::to_string(&composition)?,
        &receive_settings(),
        CallContext::new().with_patient(reference("Patient/synthetic-patient")),
    );
    assert!(run.is_err(), "one report for two events: {run:?}");
    Ok(())
}

/// The report `context` writes with `edit` made to its `DiagnosticReport`, received.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn received_as(
    context: &str,
    composition: &str,
    identifier: &str,
    edit: impl Fn(&mut Value),
) -> Result<ReceivedComposition, Box<dyn Error>> {
    let mut bundle = document_of(context, composition, identifier)?;
    for entry in bundle["entry"].as_array_mut().ok_or("entries")? {
        if entry["resource"]["resourceType"] == "DiagnosticReport" {
            edit(&mut entry["resource"]);
        }
    }
    let document = ReceivedDocument::read(&serde_json::to_string(&bundle)?)?;
    Ok(mapping(context)?.to_openehr(&document, &receive_settings())?)
}

/// The composition `canonical` as a CDR answers it once committed: the commit
/// gives it its `uid` (openEHR RM common, `VERSIONED_OBJECT`), which a report
/// is identified by.
pub(super) fn committed(canonical: &str) -> Result<String, Box<dyn Error>> {
    let mut composition: Value = serde_json::from_str(canonical)?;
    composition["uid"] = serde_json::json!({
        "_type": "OBJECT_VERSION_ID",
        "value": "5b0c3f7e-0000-4000-8000-00000000f102::ferrobridge.example::1"
    });
    Ok(composition.to_string())
}

#[test]
fn a_received_unverified_report_is_never_sent_on_as_final() -> Result<(), Box<dyn Error>> {
    let ecg: &[&str] = &["status", "conclusion", "conclusionCode"];
    for (context, sent, elements) in [
        (ECG_CONTEXT, electrocardiogram(), ecg),
        (SPIROMETRY_CONTEXT, spirometry(), &["status", "conclusion"]),
    ] {
        for status in ["registered", "partial", "preliminary", "unknown"] {
            let kept = received_as(
                context,
                &sent,
                "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e206",
                |report| report["status"] = Value::from(status),
            )?;
            for lost in elements {
                assert!(
                    kept.not_carried()
                        .iter()
                        .any(|path| path.contains(&format!("DiagnosticReport.{lost}"))),
                    "{context}, {status}: {lost} is not named in {:?}",
                    kept.not_carried()
                );
            }
            let again = document_of(
                context,
                &committed(kept.composition())?,
                "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f011",
            )?;
            let report = only(&again, "DiagnosticReport")?;
            assert_ne!(report["status"], "final", "{context}, {status}: {report}");
            assert!(
                report.get("conclusion").is_none(),
                "{context}, {status}: {report}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_final_report_and_a_device_interpretation_come_back_as_sent() -> Result<(), Box<dyn Error>> {
    let sent = electrocardiogram_of(&[
        text(
            "at0009",
            "Device interpretation",
            "Synthetic possible infarction.",
        ),
        text("at0089", "Conclusion", "Synthetic normal ECG."),
    ]);
    let kept = received_as(
        ECG_CONTEXT,
        &sent,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e207",
        |_report| (),
    )?;
    assert_eq!(
        super::left(&kept)?,
        [
            "DiagnosticReport.code",
            "Observation.category[0]",
            "Observation.code"
        ]
    );
    let again = document_of(
        ECG_CONTEXT,
        &committed(kept.composition())?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f012",
    )?;
    let report = only(&again, "DiagnosticReport")?;
    assert_eq!(report["status"], "final", "{report}");
    assert_eq!(report["conclusion"], "Synthetic normal ECG.");
    let said = only(&again, "Observation")?;
    assert_eq!(said["code"]["text"], "Device interpretation", "{said}");
    assert_eq!(
        said["valueCodeableConcept"]["text"], "Synthetic possible infarction.",
        "{said}"
    );
    Ok(())
}

#[test]
fn another_result_of_a_received_report_is_no_device_interpretation() -> Result<(), Box<dyn Error>> {
    let mut bundle = document_of(
        ECG_CONTEXT,
        &electrocardiogram_of(&[text(
            "at0009",
            "Device interpretation",
            "Synthetic possible infarction.",
        )]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e208",
    )?;
    for entry in bundle["entry"].as_array_mut().ok_or("entries")? {
        if entry["resource"]["resourceType"] == "Observation" {
            entry["resource"]["code"]["text"] = Value::from("Synthetic other result");
        }
    }
    let document = ReceivedDocument::read(&serde_json::to_string(&bundle)?)?;
    let kept = mapping(ECG_CONTEXT)?.to_openehr(&document, &receive_settings())?;
    let canonical: Value = serde_json::from_str(kept.composition())?;
    let held = canonical["content"][0].to_string();
    assert!(!held.contains("at0009"), "{held}");
    assert!(
        kept.not_carried()
            .iter()
            .any(|path| path.contains("DiagnosticReport.result")),
        "{:?}",
        kept.not_carried()
    );
    Ok(())
}

#[test]
fn a_device_interpretation_that_was_taken_back_is_not_stored() -> Result<(), Box<dyn Error>> {
    for status in ["entered-in-error", "cancelled", "registered", "unknown"] {
        let mut bundle = document_of(
            ECG_CONTEXT,
            &electrocardiogram_of(&[
                text(
                    "at0009",
                    "Device interpretation",
                    "Synthetic possible infarction.",
                ),
                text("at0089", "Conclusion", "Synthetic normal ECG."),
            ]),
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e209",
        )?;
        for entry in bundle["entry"].as_array_mut().ok_or("entries")? {
            if entry["resource"]["resourceType"] == "Observation" {
                entry["resource"]["status"] = Value::from(status);
            }
        }
        let document = ReceivedDocument::read(&serde_json::to_string(&bundle)?)?;
        let kept = mapping(ECG_CONTEXT)?.to_openehr(&document, &receive_settings())?;
        let canonical: Value = serde_json::from_str(kept.composition())?;
        let held = canonical["content"][0].to_string();
        assert!(!held.contains("at0009"), "{status}: {held}");
        assert!(held.contains("Synthetic normal ECG."), "{status}: {held}");
        assert!(
            (kept.not_carried().iter()).any(|path| path.starts_with("Bundle.entry[")),
            "{status}: {:?}",
            kept.not_carried()
        );
    }
    Ok(())
}

#[test]
fn what_a_report_only_tells_of_is_still_named_as_left_out() -> Result<(), Box<dyn Error>> {
    let named = left_out_of(
        ECG_CONTEXT,
        &electrocardiogram_of(&[text("at0090", "Comment", "Synthetic comment.")]),
    )?;
    assert!(
        named.iter().any(|path| path.contains("at0090")),
        "{named:#?}"
    );
    Ok(())
}

#[test]
fn a_device_interpretation_keeps_its_id_when_the_one_before_it_is_removed()
-> Result<(), Box<dyn Error>> {
    let ids = |said: &[&str]| -> Result<Vec<String>, Box<dyn Error>> {
        let items: Vec<String> = said
            .iter()
            .map(|said| text("at0009", "Device interpretation", said))
            .collect();
        let bundle = document_of(
            ECG_CONTEXT,
            &electrocardiogram_of(&items),
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f014",
        )?;
        bundle["entry"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|entry| &entry["resource"])
            .filter(|resource| resource["resourceType"] == "Observation")
            .map(|said| Ok(said["id"].as_str().ok_or("an id")?.to_owned()))
            .collect()
    };
    let before = ids(&["Synthetic one.", "Synthetic two.", "Synthetic three."])?;
    let after = ids(&["Synthetic two.", "Synthetic three."])?;
    assert_eq!(3, before.len(), "{before:?}");
    assert_eq!(before.get(1..), Some(after.as_slice()));
    let removed = before.first().ok_or("the first")?;
    assert!(
        !after.contains(removed),
        "{removed} names another: {after:?}"
    );
    Ok(())
}

// NOTE: R4 conformance-rules.html §2.1.0.4: no receiver ignores a modifier element, and the archetype
// has no place for the status of a report that was taken back (#3599).
#[test]
fn a_received_report_that_was_taken_back_is_refused_and_named() -> Result<(), Box<dyn Error>> {
    for (context, sent) in [
        (ECG_CONTEXT, electrocardiogram()),
        (SPIROMETRY_CONTEXT, spirometry()),
    ] {
        for status in ["cancelled", "entered-in-error"] {
            let refused = received_as(
                context,
                &sent,
                "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e210",
                |report| report["status"] = Value::from(status),
            )
            .err()
            .ok_or_else(|| format!("{context}, {status}: refused"))?;
            let mut said = refused.to_string();
            let mut cause = refused.source();
            while let Some(error) = cause {
                said = format!("{said}: {error}");
                cause = error.source();
            }
            assert!(
                said.contains("DiagnosticReport.status"),
                "{context}, {status}: {said}"
            );
        }
    }
    Ok(())
}
