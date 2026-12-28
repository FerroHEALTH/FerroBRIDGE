// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The results of a received electrocardiogram or spirometry that are taken for
//! measurements of its one event, and those that are left out and named.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::ReceivedComposition;
use serde_json::Value;

use super::blown::{fev1, fvc, spirometry_of};
use super::judged::{electrocardiogram_of, quantity};
use super::{BASE, ECG_CONTEXT, SPIROMETRY_CONTEXT, document_of, mapping, receive_settings, text};

/// An electrocardiogram with a QT interval and a `QTc`, and with what a person concluded
/// when `concluded` says so.
fn intervals(concluded: bool) -> String {
    let mut items = vec![
        quantity("at0007", "QT interval global", "430", "ms"),
        quantity("at0008", "QTc interval global", "520", "ms"),
    ];
    if concluded {
        items.push(text("at0089", "Conclusion", "Synthetic long QT."));
    }
    electrocardiogram_of(&items)
}

/// The one resource of `bundle` that `is` picks.
fn picked(bundle: &mut Value, is: impl Fn(&Value) -> bool) -> Result<&mut Value, Box<dyn Error>> {
    Ok(bundle["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .iter_mut()
        .map(|entry| &mut entry["resource"])
        .find(|resource| is(resource))
        .ok_or("the resource")?)
}

/// The result of `bundle` whose code reads `name`.
pub(super) fn named<'a>(
    bundle: &'a mut Value,
    name: &str,
) -> Result<&'a mut Value, Box<dyn Error>> {
    picked(bundle, |resource| resource["code"]["text"] == name)
}

/// The document `bundle` received through `context`.
pub(super) fn taken(context: &str, bundle: &Value) -> Result<ReceivedComposition, Box<dyn Error>> {
    let document = ReceivedDocument::read(&bundle.to_string())?;
    Ok(mapping(context)?.to_openehr(&document, &receive_settings())?)
}

/// What the event of the one entry of `kept` holds, as text.
pub(super) fn event_of(kept: &ReceivedComposition) -> Result<String, Box<dyn Error>> {
    let canonical: Value = serde_json::from_str(kept.composition())?;
    Ok(canonical["content"][0]["data"].to_string())
}

/// Asserts that `kept` holds the QT interval and no `QTc`, and names the entry it left
/// out.
fn holds_the_qt_alone(kept: &ReceivedComposition, why: &str) -> Result<(), Box<dyn Error>> {
    let held = event_of(kept)?;
    assert!(held.contains("at0007"), "{why}: {held}");
    assert!(!held.contains("at0008"), "{why}: {held}");
    assert!(
        kept.not_carried()
            .iter()
            .any(|path| path.starts_with("Bundle.entry[")),
        "{why}: {:?}",
        kept.not_carried()
    );
    Ok(())
}

// NOTE: R4 observation-status: `entered-in-error` is "withdrawn following previous final release", and
// `registered`, `cancelled` and `unknown` say of no value that it stands.
#[test]
fn a_measurement_that_does_not_stand_is_left_out_and_named() -> Result<(), Box<dyn Error>> {
    for status in ["entered-in-error", "cancelled", "registered", "unknown"] {
        let mut bundle = document_of(
            ECG_CONTEXT,
            &intervals(true),
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e220",
        )?;
        named(&mut bundle, "QTc interval global")?["status"] = Value::from(status);
        holds_the_qt_alone(&taken(ECG_CONTEXT, &bundle)?, status)?;
    }
    Ok(())
}

// NOTE: R4 bundle.html#references: a `urn:uuid` reference has no other place to be read from, so the report
// lists a result that was left out no more.
#[test]
fn a_withdrawn_measurement_named_by_a_urn_keeps_nothing_else_out() -> Result<(), Box<dyn Error>> {
    let mut bundle = document_of(
        ECG_CONTEXT,
        &intervals(true),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e221",
    )?;
    let withdrawn = named(&mut bundle, "QTc interval global")?;
    withdrawn["status"] = Value::from("entered-in-error");
    let id = withdrawn["id"].as_str().ok_or("an id")?.to_owned();
    let urn = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e222";
    let addressed = bundle
        .to_string()
        .replace(&format!("{BASE}/Observation/{id}"), urn)
        .replace(&format!("\"Observation/{id}\""), &format!("\"{urn}\""))
        // A relative reference has no base in an entry that a urn names.
        .replace(
            "\"Patient/synthetic-patient\"",
            &format!("\"{BASE}/Patient/synthetic-patient\""),
        );
    assert!(addressed.contains(urn), "{addressed}");
    holds_the_qt_alone(
        &taken(ECG_CONTEXT, &serde_json::from_str(&addressed)?)?,
        "a urn",
    )
}

#[test]
fn an_early_measurement_is_left_out_of_a_report_a_person_concluded() -> Result<(), Box<dyn Error>> {
    let mut bundle = document_of(
        ECG_CONTEXT,
        &intervals(true),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e223",
    )?;
    named(&mut bundle, "QTc interval global")?["status"] = Value::from("preliminary");
    holds_the_qt_alone(&taken(ECG_CONTEXT, &bundle)?, "preliminary")
}

#[test]
fn the_early_measurements_of_a_report_nobody_concluded_are_stored() -> Result<(), Box<dyn Error>> {
    let mut bundle = document_of(
        ECG_CONTEXT,
        &intervals(false),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e224",
    )?;
    assert_eq!(
        named(&mut bundle, "QTc interval global")?["status"],
        "preliminary"
    );
    let held = event_of(&taken(ECG_CONTEXT, &bundle)?)?;
    for node in ["at0007", "at0008"] {
        assert!(held.contains(node), "{node}: {held}");
    }
    Ok(())
}

#[test]
fn a_measurement_of_another_time_is_left_out_and_named() -> Result<(), Box<dyn Error>> {
    let mut bundle = document_of(
        ECG_CONTEXT,
        &intervals(true),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e225",
    )?;
    named(&mut bundle, "QTc interval global")?["effectiveDateTime"] =
        Value::from("2026-11-20T09:30:00Z");
    holds_the_qt_alone(&taken(ECG_CONTEXT, &bundle)?, "another time")
}

// NOTE: R4 diagnostic-report-status: `entered-in-error` is a report "withdrawn following a previous final
// release", and `cancelled` one that is "unavailable".
#[test]
fn no_measurement_of_a_withdrawn_report_is_stored() -> Result<(), Box<dyn Error>> {
    for status in ["entered-in-error", "cancelled"] {
        let mut bundle = document_of(
            ECG_CONTEXT,
            &intervals(true),
            "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e226",
        )?;
        picked(&mut bundle, |resource| {
            resource["resourceType"] == "DiagnosticReport"
        })?["status"] = Value::from(status);
        let kept = taken(ECG_CONTEXT, &bundle)?;
        let held = event_of(&kept)?;
        for node in ["at0007", "at0008"] {
            assert!(!held.contains(node), "{status}, {node}: {held}");
        }
        assert_eq!(
            kept.not_carried()
                .iter()
                .filter(|path| path.starts_with("Bundle.entry["))
                .count(),
            2,
            "{status}: {:?}",
            kept.not_carried()
        );
    }
    Ok(())
}

/// A spirometry with an FVC of 4.2 L and two FEV1, the one of 2.1 L and a second of
/// 2.9 L, as `change` leaves the two.
pub(super) fn two_volumes(
    identifier: &str,
    change: impl Fn(&mut Value, &mut Value) -> Result<(), Box<dyn Error>>,
) -> Result<Value, Box<dyn Error>> {
    let mut bundle = document_of(
        SPIROMETRY_CONTEXT,
        &spirometry_of(&[fev1(), fvc()], None)?,
        identifier,
    )?;
    let address = format!("{BASE}/Observation/synthetic-second");
    let first = named(&mut bundle, "FEV1")?;
    let mut second = first.clone();
    second["id"] = Value::from("synthetic-second");
    second["valueQuantity"]["value"] = serde_json::json!(2.9);
    change(first, &mut second)?;
    bundle["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .push(serde_json::json!({ "fullUrl": address, "resource": second }));
    picked(&mut bundle, |resource| {
        resource["resourceType"] == "DiagnosticReport"
    })?["result"]
        .as_array_mut()
        .ok_or("the results")?
        .push(serde_json::json!({ "reference": address }));
    Ok(bundle)
}

// NOTE: openEHR-EHR-OBSERVATION.spirometry_result.v2 at0002: one event has one time, so a value before a
// drug and one after it are never two values of it.
#[test]
fn of_two_volumes_the_one_of_another_time_is_left_out() -> Result<(), Box<dyn Error>> {
    let bundle = two_volumes(
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000e227",
        |_, second| {
            second["effectiveDateTime"] = Value::from("2026-11-20T08:50:00Z");
            Ok(())
        },
    )?;
    let kept = taken(SPIROMETRY_CONTEXT, &bundle)?;
    let held = event_of(&kept)?;
    assert!(held.contains(r#""magnitude":2.1"#), "{held}");
    assert!(!held.contains(r#""magnitude":2.9"#), "{held}");
    assert!(
        kept.not_carried()
            .iter()
            .any(|path| path.starts_with("Bundle.entry[")),
        "{:?}",
        kept.not_carried()
    );
    Ok(())
}
