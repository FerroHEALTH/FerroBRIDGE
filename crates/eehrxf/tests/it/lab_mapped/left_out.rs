// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A received laboratory report with one result that cannot be stored: its entry is
//! left out and named, and what listed it, the report or a panel, lists it no more.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::ReceivedComposition;
use fhirconnect::engine::context::CallContext;
use serde_json::Value;
use serde_json::json;

use super::{
    BASE, committed, mapping, only, received_text_of, reference, report, result, settings,
};

/// The id of the result whose status the template has no code for.
const UNKNOWN: &str = "synthetic-unknown";

/// The id of the panel.
const PANEL: &str = "synthetic-panel";

/// Appends `resource` to the entries of `bundle` under its own address.
fn append(bundle: &mut Value, resource: &Value) -> Result<(), Box<dyn Error>> {
    let id = resource["id"].as_str().ok_or("an id")?;
    let entry = json!({ "fullUrl": format!("{BASE}/Observation/{id}"), "resource": resource });
    bundle["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .push(entry);
    Ok(())
}

/// A report of the cholesterol of 182 mg/dL and a result of 97 mg/dL whose status is
/// `unknown`, both listed by the report or, when `grouped` says so, by a panel.
fn with_an_unknown(grouped: bool) -> Result<Value, Box<dyn Error>> {
    let listed = json!([
        {"reference": "Observation/synthetic-cholesterol"},
        {"reference": format!("Observation/{UNKNOWN}")}
    ]);
    let mut report = report();
    report["result"] = if grouped {
        json!([{"reference": format!("Observation/{PANEL}")}])
    } else {
        listed.clone()
    };
    let mut bundle: Value = serde_json::from_str(&received_text_of(&result(), &report)?)?;
    let mut unknown = result();
    unknown["id"] = json!(UNKNOWN);
    unknown["status"] = json!("unknown");
    unknown["valueQuantity"]["value"] = json!(97);
    append(&mut bundle, &unknown)?;
    if grouped {
        let mut panel = result();
        let members = panel.as_object_mut().ok_or("the panel")?;
        members.remove("valueQuantity");
        members.remove("referenceRange");
        members.insert(String::from("id"), json!(PANEL));
        members.insert(String::from("hasMember"), listed);
        append(&mut bundle, &panel)?;
    }
    Ok(bundle)
}

/// `bundle` with the entry of the unknown result addressed by a `urn:uuid`, and each
/// reference to it.
fn by_urn(bundle: &Value) -> Result<Value, Box<dyn Error>> {
    let urn = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000b050";
    // A relative reference has no base in an entry that a urn names.
    let absolute = format!("\"{BASE}/Patient/synthetic-patient\"");
    let addressed = bundle
        .to_string()
        .replace(&format!("{BASE}/Observation/{UNKNOWN}"), urn)
        .replace(&format!("\"Observation/{UNKNOWN}\""), &format!("\"{urn}\""))
        .replace("\"Patient/synthetic-patient\"", &absolute);
    Ok(serde_json::from_str(&addressed)?)
}

/// Asserts that `bundle` is stored without its unknown result, which is named.
fn is_stored_without_it(bundle: &Value, why: &str) -> Result<(), Box<dyn Error>> {
    let place = bundle["entry"]
        .as_array()
        .ok_or("the entries")?
        .iter()
        .position(|entry| entry["resource"]["id"] == UNKNOWN)
        .ok_or("the unknown result")?;
    let document = ReceivedDocument::read(&bundle.to_string())?;
    let kept: ReceivedComposition = mapping()?
        .to_openehr(&document, &settings())
        .map_err(|error| format!("{why}: {error:?}"))?;
    let canonical: Value = serde_json::from_str(kept.composition())?;
    let held = canonical["content"].to_string();
    assert!(held.contains(r#""magnitude":182"#), "{why}: {held}");
    assert!(!held.contains(r#""magnitude":97"#), "{why}: {held}");
    let at = format!("Bundle.entry[{place}]");
    assert!(
        kept.not_carried().iter().any(|path| path.starts_with(&at)),
        "{why}: {:?}",
        kept.not_carried()
    );
    let outcome = serde_json::to_string(&kept.outcome().ok_or("the outcome")?)?;
    assert!(
        outcome.contains("`Observation.status`"),
        "{why}: the element is named: {outcome}"
    );
    Ok(())
}

// NOTE: R4 bundle.html#references: a reference is relative, absolute or the `urn:uuid` of an entry.
#[test]
fn a_report_lists_a_result_that_was_left_out_no_more() -> Result<(), Box<dyn Error>> {
    let bundle = with_an_unknown(false)?;
    is_stored_without_it(&bundle, "relative")?;
    is_stored_without_it(&by_urn(&bundle)?, "urn:uuid")
}

#[test]
fn a_panel_lists_a_member_that_was_left_out_no_more() -> Result<(), Box<dyn Error>> {
    let bundle = with_an_unknown(true)?;
    is_stored_without_it(&bundle, "relative")?;
    is_stored_without_it(&by_urn(&bundle)?, "urn:uuid")
}

// A panel states nothing but its members, so one without any would read as a test with no result.
#[test]
fn a_panel_whose_members_are_all_left_out_is_left_out_too() -> Result<(), Box<dyn Error>> {
    let mut bundle = with_an_unknown(true)?;
    let entries = bundle["entry"].as_array_mut().ok_or("the entries")?;
    for entry in entries.iter_mut() {
        let resource = &mut entry["resource"];
        if resource["id"] == PANEL {
            resource["code"]["coding"][0]["display"] = json!("Synthetic emptied panel");
            resource["hasMember"] = json!([{"reference": format!("Observation/{UNKNOWN}")}]);
        } else if resource["resourceType"] == "DiagnosticReport" {
            resource["result"] = json!([
                {"reference": "Observation/synthetic-cholesterol"},
                {"reference": format!("Observation/{PANEL}")}
            ]);
        }
    }
    let panel = entries
        .iter()
        .position(|entry| entry["resource"]["id"] == PANEL)
        .ok_or("the panel")?;
    for (bundle, why) in [(bundle.clone(), "relative"), (by_urn(&bundle)?, "urn:uuid")] {
        is_stored_without_it(&bundle, why)?;
        let document = ReceivedDocument::read(&bundle.to_string())?;
        let kept = mapping()?.to_openehr(&document, &settings())?;
        let canonical: Value = serde_json::from_str(kept.composition())?;
        let held = canonical["content"].to_string();
        assert!(!held.contains("Synthetic emptied panel"), "{why}: {held}");
        let at = format!("Bundle.entry[{panel}]");
        assert!(
            kept.not_carried().iter().any(|path| path.starts_with(&at)),
            "{why}: {:?}",
            kept.not_carried()
        );
        let outcome = serde_json::to_string(&kept.outcome().ok_or("the outcome")?)?;
        assert!(
            outcome.contains("`Observation.hasMember`"),
            "{why}: the element is named: {outcome}"
        );
    }
    Ok(())
}

/// A condition of a specimen.
fn condition(name: &str) -> Value {
    json!({"coding": [{
        "system": "http://example.org/fhir/CodeSystem/synthetic-condition",
        "code": "synthetic",
        "display": name
    }]})
}

/// The place of the specimen in the document.
fn specimen_at(bundle: &Value) -> Result<usize, Box<dyn Error>> {
    let entries = bundle["entry"].as_array().ok_or("the entries")?;
    let place = entries
        .iter()
        .position(|entry| entry["resource"]["resourceType"] == "Specimen");
    Ok(place.ok_or("the specimen")?)
}

/// A report whose specimen has `status` and a condition, addressed by a `urn:uuid` where `by_urn`
/// says so.
fn with_a_specimen(status: &str, by_urn: bool) -> Result<Value, Box<dyn Error>> {
    let mut bundle: Value = serde_json::from_str(&received_text_of(&result(), &report())?)?;
    let place = specimen_at(&bundle)?;
    let specimen = &mut bundle["entry"][place]["resource"];
    specimen["status"] = json!(status);
    specimen["condition"] = json!([condition("Synthetic haemolysis")]);
    if !by_urn {
        return Ok(bundle);
    }
    let urn = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000b051";
    let addressed = bundle
        .to_string()
        .replace(&format!("{BASE}/Specimen/synthetic-serum"), urn)
        .replace("\"Specimen/synthetic-serum\"", &format!("\"{urn}\""))
        .replace(
            "\"Patient/synthetic-patient\"",
            &format!("\"{BASE}/Patient/synthetic-patient\""),
        );
    Ok(serde_json::from_str(&addressed)?)
}

/// The composition of `bundle`, with its content as text.
fn stored(bundle: &Value) -> Result<(ReceivedComposition, String), Box<dyn Error>> {
    let kept = mapping()?.to_openehr(&ReceivedDocument::read(&bundle.to_string())?, &settings())?;
    let canonical: Value = serde_json::from_str(kept.composition())?;
    let content = canonical["content"].to_string();
    Ok((kept, content))
}

// NOTE: KDS_Laborbericht items[at0041] is bound to the FHIR value set specimen-status (#3599).
#[test]
fn the_status_of_a_specimen_is_stored_and_comes_back() -> Result<(), Box<dyn Error>> {
    for status in ["available", "unavailable", "unsatisfactory"] {
        for by_urn in [false, true] {
            let bundle = with_a_specimen(status, by_urn)?;
            let (kept, content) =
                stored(&bundle).map_err(|error| format!("{status}, {by_urn}: {error:?}"))?;
            assert!(
                content.contains(r#""magnitude":182"#),
                "{status}: {content}"
            );
            assert!(
                content.contains("Synthetic haemolysis"),
                "{status}: {content}"
            );
            assert!(
                content.contains(&format!(r#""code_string":"{status}""#)),
                "{status}: {content}"
            );
            let at = format!("Bundle.entry[{}]", specimen_at(&bundle)?);
            assert!(
                !kept.not_carried().iter().any(|path| path.starts_with(&at)),
                "{status}: {:?}",
                kept.not_carried()
            );
            let run = mapping()?.to_fhir_with(
                &committed(kept.composition())?,
                &settings(),
                CallContext::new()
                    .with_patient(reference("Patient/synthetic-patient"))
                    .with_who(reference("Device/gateway")),
            )?;
            let read = serde_json::to_value(run.bundle())?;
            assert_eq!(json!(status), only(&read, "Specimen")?["status"], "{read}");
        }
    }
    Ok(())
}

#[test]
fn a_specimen_entered_in_error_is_left_out_and_named_and_the_result_is_kept()
-> Result<(), Box<dyn Error>> {
    for by_urn in [false, true] {
        let bundle = with_a_specimen("entered-in-error", by_urn)?;
        let (kept, content) = stored(&bundle).map_err(|error| format!("{by_urn}: {error:?}"))?;
        assert!(
            content.contains(r#""magnitude":182"#),
            "{by_urn}: {content}"
        );
        assert!(!content.contains("119364003"), "{by_urn}: {content}");
        let at = format!("Bundle.entry[{}]", specimen_at(&bundle)?);
        assert!(
            kept.not_carried().contains(&at),
            "{by_urn}: {:?}",
            kept.not_carried()
        );
    }
    Ok(())
}

#[test]
fn of_two_specimens_the_unsatisfactory_one_alone_says_so() -> Result<(), Box<dyn Error>> {
    let mut bundle = with_a_specimen("unsatisfactory", false)?;
    let mut second = bundle["entry"][specimen_at(&bundle)?].clone();
    second["fullUrl"] = json!(format!("{BASE}/Specimen/synthetic-second"));
    second["resource"]["id"] = json!("synthetic-second");
    second["resource"]["status"] = json!("available");
    second["resource"]["condition"] = json!([condition("Synthetic clear")]);
    let entries = bundle["entry"].as_array_mut().ok_or("the entries")?;
    entries.push(second);
    for entry in entries.iter_mut() {
        if entry["resource"]["resourceType"] == "DiagnosticReport" {
            entry["resource"]["specimen"] = json!([
                {"reference": "Specimen/synthetic-serum"},
                {"reference": "Specimen/synthetic-second"}
            ]);
        }
    }
    let (_, content) = stored(&bundle)?;
    for held in ["unsatisfactory", "available"] {
        let code = format!(r#""code_string":"{held}""#);
        assert_eq!(1, content.matches(&code).count(), "{held}: {content}");
    }
    for held in ["Synthetic haemolysis", "Synthetic clear"] {
        assert!(content.contains(held), "{held}: {content}");
    }
    Ok(())
}

// R4 binds `Specimen.condition` to HL7 v2 table 0493 as extensible, so words alone are allowed,
// and KDS_Laborbericht items[at0097] takes a coded text (#3732).
#[test]
fn a_condition_of_a_specimen_in_words_is_named_and_the_report_is_stored()
-> Result<(), Box<dyn Error>> {
    let words = json!({"text": "Synthetic words"});
    let coded = condition("Synthetic haemolysis");
    for (conditions, is_coded, lost) in [
        (json!([words]), false, "Specimen.condition[0]"),
        (json!([words, coded]), true, "Specimen.condition[0]"),
        (json!([coded, words]), true, "Specimen.condition[1]"),
    ] {
        let mut bundle = with_a_specimen("available", false)?;
        let place = specimen_at(&bundle)?;
        bundle["entry"][place]["resource"]["condition"] = conditions.clone();
        let (kept, content) =
            stored(&bundle).map_err(|error| format!("{conditions}: {error:?}"))?;
        assert!(content.contains(r#""magnitude":182"#), "{content}");
        assert_eq!(
            is_coded,
            content.contains("Synthetic haemolysis"),
            "a coded one is stored: {content}"
        );
        let named = kept.not_carried();
        let named = named.iter().filter(|path| path.contains("condition"));
        assert_eq!(
            vec![lost],
            named.map(String::as_str).collect::<Vec<_>>(),
            "{conditions}"
        );
    }
    Ok(())
}
