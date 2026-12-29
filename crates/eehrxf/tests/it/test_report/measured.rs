// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The global values and the findings of an electrocardiogram: each a result
//! of its own, with its unit, its code and the time of its event, out of
//! openEHR and received back.

use std::error::Error;

use serde_json::Value;

use super::super::support::emit;
use super::judged::{committed, electrocardiogram_of, quantity, received_as};
use super::{ECG_CONTEXT, document_of, only, text};

/// Each global value: its node, its name, a magnitude, its unit and its LOINC
/// code (<https://loinc.org/8634-8> and its like), whose method is `EKG`.
const VALUES: &[(&str, &str, &str, &str, &str)] = &[
    ("at0094", "Atrial heart rate", "71", "/min", "8894-8"),
    ("at0013", "Ventricular heart rate", "72", "/min", "8897-1"),
    ("at0012", "PR interval global", "160", "ms", "8625-6"),
    ("at0014", "QRS duration global", "90", "ms", "8633-0"),
    ("at0007", "QT interval global", "430", "ms", "8634-8"),
    ("at0008", "QTc interval global", "520", "ms", "8636-3"),
    ("at0020", "P axis", "45", "deg", "8626-4"),
    ("at0021", "QRS axis", "60", "deg", "8632-2"),
    ("at0022", "T axis", "30", "deg", "8638-9"),
    ("at0105", "RR interval global", "833", "ms", "8637-1"),
];

/// An element of each of [`VALUES`].
fn values() -> Vec<String> {
    VALUES
        .iter()
        .map(|(node, name, magnitude, units, _)| quantity(node, name, magnitude, units))
        .collect()
}

/// The one result in `bundle` whose code reads `name`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn result<'a>(bundle: &'a Value, name: &str) -> Result<&'a Value, Box<dyn Error>> {
    let found: Vec<&Value> = bundle["entry"]
        .as_array()
        .ok_or("the entries")?
        .iter()
        .map(|entry| &entry["resource"])
        .filter(|resource| {
            resource["resourceType"] == "Observation" && resource["code"]["text"] == name
        })
        .collect();
    match found.as_slice() {
        [one] => Ok(one),
        other => Err(format!("{} results are {name}, not one", other.len()).into()),
    }
}

/// Asserts that `bundle` holds each of [`VALUES`] with its code, its unit and
/// the time of its event.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn holds_the_values(bundle: &Value) -> Result<(), Box<dyn Error>> {
    for (_, name, magnitude, units, code) in VALUES {
        let measured = result(bundle, name)?;
        let coding = &measured["code"]["coding"][0];
        assert_eq!(coding["system"], "http://loinc.org", "{measured}");
        assert_eq!(coding["code"], *code, "{measured}");
        let value = &measured["valueQuantity"];
        assert_eq!(
            value["value"].as_f64(),
            magnitude.parse::<f64>().ok(),
            "{measured}"
        );
        assert!(
            value["code"] == *units || value["unit"] == *units,
            "{measured}"
        );
        assert_eq!(
            measured["effectiveDateTime"], "2026-11-20T08:30:00Z",
            "{measured}"
        );
    }
    Ok(())
}

#[test]
fn every_global_value_of_a_judged_ecg_is_a_final_result() -> Result<(), Box<dyn Error>> {
    let mut items = values();
    items.push(text("at0089", "Conclusion", "Synthetic long QT."));
    let bundle = document_of(
        ECG_CONTEXT,
        &electrocardiogram_of(&items),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f013",
    )?;
    holds_the_values(&bundle)?;
    let report = only(&bundle, "DiagnosticReport")?;
    assert_eq!(
        report["result"].as_array().map(Vec::len),
        Some(VALUES.len()),
        "{report}"
    );
    assert_eq!(result(&bundle, "QTc interval global")?["status"], "final");
    assert!(
        report.get("text").is_none(),
        "nothing is left out: {report}"
    );
    emit("eehrxf-test-report-ecg-measured", &bundle.to_string())?;
    Ok(())
}

#[test]
fn the_qtc_of_an_unjudged_ecg_is_preliminary_and_names_its_algorithm() -> Result<(), Box<dyn Error>>
{
    let mut composition: Value = serde_json::from_str(&electrocardiogram_of(&values()))?;
    composition["content"][0]["protocol"] = serde_json::json!({
        "_type": "ITEM_TREE",
        "name": {"_type": "DV_TEXT", "value": "Tree"},
        "archetype_node_id": "at0003",
        "items": [serde_json::from_str::<Value>(&text("at0025", "QTc algorithm", "Bazett"))?]
    });
    let bundle = document_of(
        ECG_CONTEXT,
        &composition.to_string(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f014",
    )?;
    assert_eq!(only(&bundle, "DiagnosticReport")?["status"], "unknown");
    let corrected = result(&bundle, "QTc interval global")?;
    assert_eq!(corrected["status"], "preliminary", "{corrected}");
    assert_eq!(corrected["method"]["text"], "Bazett", "{corrected}");
    let measured = result(&bundle, "QT interval global")?;
    assert!(measured.get("method").is_none(), "{measured}");
    Ok(())
}

// NOTE: openEHR-EHR-OBSERVATION.ecg_result.v1 at0102: "a significant technical quality issue that impacts the
// ECG result", such as "Limb electrodes interchanged", which makes an axis a wrong one.
#[test]
fn a_doubt_about_the_recording_travels_with_each_value() -> Result<(), Box<dyn Error>> {
    let mut items = values();
    items.push(text("at0090", "Comment", "Synthetic repeat."));
    let mut composition: Value = serde_json::from_str(&electrocardiogram_of(&items))?;
    composition["content"][0]["protocol"] = serde_json::json!({
        "_type": "ITEM_TREE",
        "name": {"_type": "DV_TEXT", "value": "Tree"},
        "archetype_node_id": "at0003",
        "items": [
            serde_json::from_str::<Value>(&text("at0102", "Technical quality", "Synthetic leads reversed"))?,
            serde_json::from_str::<Value>(&text("at0102", "Technical quality", "Synthetic tremor"))?
        ]
    });
    let bundle = document_of(
        ECG_CONTEXT,
        &composition.to_string(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f024",
    )?;
    for (_, name, ..) in VALUES {
        let measured = result(&bundle, name)?;
        assert_eq!(
            measured["note"],
            serde_json::json!([
                { "text": "Synthetic leads reversed" },
                { "text": "Synthetic tremor" },
                { "text": "Synthetic repeat." }
            ]),
            "{measured}"
        );
    }
    Ok(())
}

#[test]
fn a_finding_is_a_result_with_the_standing_of_the_report() -> Result<(), Box<dyn Error>> {
    let finding = text("at0101", "Finding", "Synthetic ST elevation");
    for (items, status) in [
        (vec![finding.clone()], "preliminary"),
        (
            vec![
                finding.clone(),
                text("at0089", "Conclusion", "Synthetic conclusion."),
            ],
            "final",
        ),
    ] {
        let bundle = document_of(
            ECG_CONTEXT,
            &electrocardiogram_of(&items),
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f015",
        )?;
        let found = result(&bundle, "Finding")?;
        assert_eq!(found["status"], status, "{found}");
        assert_eq!(
            found["valueCodeableConcept"]["text"], "Synthetic ST elevation",
            "{found}"
        );
    }
    Ok(())
}

#[test]
fn an_axis_in_words_is_told_and_never_a_number() -> Result<(), Box<dyn Error>> {
    let bundle = document_of(
        ECG_CONTEXT,
        &electrocardiogram_of(&[text("at0021", "QRS axis", "Synthetic left axis")]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f016",
    )?;
    let report = only(&bundle, "DiagnosticReport")?;
    assert!(report.get("result").is_none(), "{report}");
    assert_eq!(report["text"]["status"], "additional", "{report}");
    Ok(())
}

#[test]
fn every_value_and_finding_comes_back_as_sent() -> Result<(), Box<dyn Error>> {
    let mut items = values();
    items.push(text("at0089", "Conclusion", "Synthetic long QT."));
    items.push(text("at0101", "Finding", "Synthetic first finding"));
    let kept = received_as(
        ECG_CONTEXT,
        &electrocardiogram_of(&items),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e209",
        |_report| (),
    )?;
    assert_eq!(
        super::left(&kept)?,
        [
            "DiagnosticReport.code",
            "Observation.category[0]",
            "Observation.code",
            "Observation.status"
        ]
    );
    let again = document_of(
        ECG_CONTEXT,
        &committed(kept.composition())?,
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000f017",
    )?;
    holds_the_values(&again)?;
    assert_eq!(
        result(&again, "Finding")?["valueCodeableConcept"]["text"],
        "Synthetic first finding"
    );
    Ok(())
}
