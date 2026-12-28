// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The volumes, flows and ratios of a spirometry: each a result of its own
//! with its predicted value and the kind of test beside it, out of openEHR
//! and received back.

use std::error::Error;

use serde_json::Value;

use super::super::support::emit;
use super::judged::{committed, quantity, received_as};
use super::measured::result;
use super::{SPIROMETRY_CONTEXT, composition, document_of, observation, only, text};

/// The cluster `node` whose name is the local code `code`, `name`, holding
/// `items`.
fn cluster(node: &str, code: &str, name: &str, items: &[String]) -> String {
    format!(
        r#"{{ "_type": "CLUSTER", "name": {{ "_type": "DV_CODED_TEXT", "value": "{name}", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "local" }}, "code_string": "{code}" }} }}, "archetype_node_id": "{node}", "items": [{}] }}"#,
        items.join(",")
    )
}

/// The percentage element `node` named `name`.
fn percentage(node: &str, name: &str, numerator: &str) -> String {
    format!(
        r#"{{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "{name}" }}, "archetype_node_id": "{node}", "value": {{ "_type": "DV_PROPORTION", "numerator": {numerator}, "denominator": 100, "type": 2 }} }}"#
    )
}

/// An FEV1 of 2.1 L where 3.4 L was predicted.
pub(super) fn fev1() -> String {
    cluster(
        "at0052",
        "at0067",
        "FEV1",
        &[
            quantity("at0053", "Result", "2.1", "L"),
            quantity("at0054", "Predicted result", "3.4", "L"),
            percentage("at0044", "Measured/predicted ratio", "62"),
        ],
    )
}

/// An FVC of 4.2 L.
pub(super) fn fvc() -> String {
    cluster(
        "at0052",
        "at0065",
        "FVC",
        &[quantity("at0053", "Result", "4.2", "L")],
    )
}

/// A spirometry of `items`, done as the kind of test `kind` names by its
/// code and its term.
pub(super) fn spirometry_of(
    items: &[String],
    kind: Option<(&str, &str)>,
) -> Result<String, Box<dyn Error>> {
    let mut held: Value = serde_json::from_str(&composition(&observation(
        "openEHR-EHR-OBSERVATION.spirometry_result.v2",
        "Spirometry result",
        "at0003",
        &items.join(","),
    )))?;
    if let Some((code, term)) = kind {
        held["content"][0]["protocol"] = serde_json::json!({
            "_type": "ITEM_TREE",
            "name": {"_type": "DV_TEXT", "value": "Tree"},
            "archetype_node_id": "at0029",
            "items": [{
                "_type": "ELEMENT",
                "name": {"_type": "DV_TEXT", "value": "Challenge/reversibility"},
                "archetype_node_id": "at0192",
                "value": {
                    "_type": "DV_CODED_TEXT",
                    "value": term,
                    "defining_code": {
                        "_type": "CODE_PHRASE",
                        "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "local"},
                        "code_string": code
                    }
                }
            }]
        });
    }
    Ok(held.to_string())
}

/// The component of `measured` whose code reads `name`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn component<'a>(measured: &'a Value, name: &str) -> Option<&'a Value> {
    measured["component"]
        .as_array()?
        .iter()
        .find(|component| component["code"]["text"] == name)
}

/// Asserts that `bundle` holds the FEV1 and the FVC, each with its own
/// numbers and code.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn holds_both_volumes(bundle: &Value) -> Result<(), Box<dyn Error>> {
    let first = result(bundle, "FEV1")?;
    assert_eq!(first["code"]["coding"][0]["system"], "http://loinc.org");
    assert_eq!(first["code"]["coding"][0]["code"], "20150-9", "{first}");
    assert_eq!(first["valueQuantity"]["value"], 2.1, "{first}");
    let predicted = component(first, "Predicted result").ok_or("the predicted value")?;
    assert_eq!(predicted["valueQuantity"]["value"], 3.4, "{first}");
    let ratio = component(first, "Measured/predicted ratio").ok_or("the ratio")?;
    assert_eq!(
        ratio["valueQuantity"]["value"].as_f64(),
        Some(62.0),
        "{first}"
    );
    assert_eq!(ratio["valueQuantity"]["code"], "%", "{first}");
    assert!(first.get("referenceRange").is_none(), "{first}");
    let second = result(bundle, "FVC")?;
    assert_eq!(second["code"]["coding"][0]["code"], "19868-9", "{second}");
    assert_eq!(second["valueQuantity"]["value"], 4.2, "{second}");
    assert!(component(second, "Predicted result").is_none(), "{second}");
    Ok(())
}

// NOTE: LOINC 20150-9 is "FEV1", a volume, and 19868-9 the forced vital capacity "by Spirometry", both in L.
#[test]
fn two_volumes_are_two_results_each_with_its_own_numbers() -> Result<(), Box<dyn Error>> {
    let bundle = document_of(
        SPIROMETRY_CONTEXT,
        &spirometry_of(&[fev1(), fvc()], None)?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f018",
    )?;
    holds_both_volumes(&bundle)?;
    assert_eq!(result(&bundle, "FEV1")?["status"], "preliminary");
    assert_eq!(
        result(&bundle, "FEV1")?["effectiveDateTime"],
        "2026-11-20T08:30:00Z"
    );
    emit(
        "eehrxf-test-report-spirometry-measured",
        &bundle.to_string(),
    )?;
    Ok(())
}

#[test]
fn two_volumes_come_back_as_sent() -> Result<(), Box<dyn Error>> {
    let kept = received_as(
        SPIROMETRY_CONTEXT,
        &spirometry_of(
            &[
                fev1(),
                fvc(),
                text(
                    "at0130",
                    "Clinical interpretation",
                    "Synthetic obstruction.",
                ),
            ],
            Some(("at0195", "Reversibility test")),
        )?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e210",
        |_report| (),
    )?;
    let again = document_of(
        SPIROMETRY_CONTEXT,
        &committed(kept.composition())?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f019",
    )?;
    holds_both_volumes(&again)?;
    assert_eq!(result(&again, "FEV1")?["status"], "final");
    assert!(
        component(result(&again, "FEV1")?, "Challenge/reversibility").is_some(),
        "{again}"
    );
    Ok(())
}

#[test]
fn a_predicted_value_alone_is_never_the_measured_one() -> Result<(), Box<dyn Error>> {
    let predicted = cluster(
        "at0052",
        "at0067",
        "FEV1",
        &[quantity("at0054", "Predicted result", "3.4", "L")],
    );
    let bundle = document_of(
        SPIROMETRY_CONTEXT,
        &spirometry_of(&[predicted], None)?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f020",
    )?;
    let measured = result(&bundle, "FEV1")?;
    assert!(measured.get("valueQuantity").is_none(), "{measured}");
    assert_eq!(
        measured["dataAbsentReason"]["coding"][0]["code"], "unknown",
        "{measured}"
    );
    assert!(component(measured, "Predicted result").is_some());
    Ok(())
}

// NOTE: openEHR-EHR-OBSERVATION.spirometry_result.v2 at0192: the test was a bronchial challenge test, a
// reversibility test or neither, which is what makes a value a baseline.
#[test]
fn every_value_says_which_kind_of_test_it_is_of() -> Result<(), Box<dyn Error>> {
    for (code, term, said) in [
        ("at0193", "None", None),
        (
            "at0194",
            "Bronchial challenge test",
            Some("a bronchial challenge test"),
        ),
        ("at0195", "Reversibility test", Some("a reversibility test")),
    ] {
        let bundle = document_of(
            SPIROMETRY_CONTEXT,
            &spirometry_of(&[fev1(), fvc()], Some((code, term)))?,
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f021",
        )?;
        for name in ["FEV1", "FVC"] {
            let measured = result(&bundle, name)?;
            let kind = component(measured, "Challenge/reversibility")
                .ok_or_else(|| format!("{name} says no kind of test: {measured}"))?;
            assert_eq!(kind["valueCodeableConcept"]["text"], term, "{measured}");
        }
        let report = only(&bundle, "DiagnosticReport")?;
        match said {
            Some(said) => assert!(
                report["text"]["div"]
                    .as_str()
                    .is_some_and(|text| text.contains(said)),
                "{report}"
            ),
            None => assert!(report.get("text").is_none(), "{report}"),
        }
    }
    Ok(())
}

#[test]
fn a_ratio_is_a_result_in_percent() -> Result<(), Box<dyn Error>> {
    let ratio = cluster(
        "at0055",
        "at0081",
        "FEV1/FVC ratio",
        &[percentage("at0056", "Result", "78")],
    );
    let bundle = document_of(
        SPIROMETRY_CONTEXT,
        &spirometry_of(&[ratio], None)?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f022",
    )?;
    let measured = result(&bundle, "FEV1/FVC ratio")?;
    assert_eq!(
        measured["valueQuantity"]["value"].as_f64(),
        Some(78.0),
        "{measured}"
    );
    assert_eq!(measured["valueQuantity"]["code"], "%", "{measured}");
    Ok(())
}

// NOTE: RM data_types PROPORTION_KIND: 1 is pk_unitary, whose denominator is 1, so 0.78 of it is no
// percentage; the archetype admits kind 2 alone.
#[test]
fn a_proportion_of_another_kind_is_never_sent_as_a_percentage() -> Result<(), Box<dyn Error>> {
    let unitary = percentage("at0056", "Result", "0.78").replace(
        r#""denominator": 100, "type": 2"#,
        r#""denominator": 1, "type": 1"#,
    );
    let ratio = cluster("at0055", "at0081", "FEV1/FVC ratio", &[unitary]);
    let sent = document_of(
        SPIROMETRY_CONTEXT,
        &spirometry_of(&[ratio], None)?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f023",
    );
    if let Ok(bundle) = sent {
        let measured = result(&bundle, "FEV1/FVC ratio")?;
        assert_ne!(measured["valueQuantity"]["code"], "%", "{measured}");
    }
    Ok(())
}

// NOTE: SNOMED CT 27913002 and 17202005 are the "Peak inspiratory pressure" and the "Peak expiratory
// pressure", which a ventilator gives; the terms the archetype binds to the flows count what is left to breathe.
#[test]
fn a_name_whose_code_would_say_something_else_goes_out_in_words() -> Result<(), Box<dyn Error>> {
    for (node, code, name, value, units) in [
        ("at0156", "at0181", "MIP", "at0165", "cm[H2O]"),
        ("at0156", "at0170", "MEP", "at0165", "cm[H2O]"),
        ("at0057", "at0177", "FEF25%", "at0058", "L/s"),
        ("at0057", "at0179", "FEF75%", "at0058", "L/s"),
        ("at0057", "at0186", "FIF25%", "at0058", "L/s"),
        ("at0057", "at0188", "FIF75%", "at0058", "L/s"),
    ] {
        let bundle = document_of(
            SPIROMETRY_CONTEXT,
            &spirometry_of(
                &[cluster(
                    node,
                    code,
                    name,
                    &[quantity(value, "Result", "5", units)],
                )],
                None,
            )?,
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f025",
        )?;
        let measured = result(&bundle, name)?;
        assert!(measured["code"].get("coding").is_none(), "{measured}");
        assert_eq!(
            measured["valueQuantity"]["value"].as_f64(),
            Some(5.0),
            "{measured}"
        );
    }
    Ok(())
}

// NOTE: openEHR-EHR-OBSERVATION.spirometry_result.v2 at0002, "may be explicitly defined [...] at run-time":
// the name of the event is where a record says that a value was measured after a drug.
#[test]
fn every_value_says_what_its_event_is_called_and_what_was_remarked() -> Result<(), Box<dyn Error>> {
    let mut held: Value = serde_json::from_str(&spirometry_of(
        &[
            fev1(),
            fvc(),
            text("at0101", "Comment", "Synthetic poor effort."),
        ],
        None,
    )?)?;
    held["content"][0]["data"]["events"][0]["name"]["value"] =
        Value::from("Synthetic post bronchodilator");
    let bundle = document_of(
        SPIROMETRY_CONTEXT,
        &held.to_string(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f026",
    )?;
    for name in ["FEV1", "FVC"] {
        let measured = result(&bundle, name)?;
        assert_eq!(
            measured["note"],
            serde_json::json!([
                { "text": "Synthetic poor effort." },
                { "text": "Synthetic post bronchodilator" }
            ]),
            "{measured}"
        );
    }
    Ok(())
}

#[test]
fn an_event_with_the_name_of_the_archetype_says_nothing_more() -> Result<(), Box<dyn Error>> {
    let bundle = document_of(
        SPIROMETRY_CONTEXT,
        &spirometry_of(&[fev1()], None)?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f027",
    )?;
    let measured = result(&bundle, "FEV1")?;
    assert!(measured.get("note").is_none(), "{measured}");
    Ok(())
}
