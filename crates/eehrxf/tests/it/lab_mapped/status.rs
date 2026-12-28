// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The status of one analyte, both ways: every state of the archetype goes
//! out as a code of R4 `observation-status`
//! (<https://hl7.org/fhir/R4/valueset-observation-status.html>), and a result
//! that is not verified comes in as Partial.

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use fhirconnect::engine::context::CallContext;
use fhirconnect::operations::run::Settings;
use serde_json::Value;

use super::{NOW, committed, mapping, only, received_text_of, report, result, settings};

/// The archetype's "Result status" of the analyte in `node`, the first one.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn analyte_status(node: &mut Value) -> Option<&mut Value> {
    let analyte = node["archetype_node_id"] == "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";
    if analyte {
        return node["items"]
            .as_array_mut()?
            .iter_mut()
            .find(|item| item["archetype_node_id"] == "at0005")
            .map(|status| &mut status["value"]);
    }
    match node {
        Value::Object(members) => members.values_mut().find_map(analyte_status),
        Value::Array(items) => items.iter_mut().find_map(analyte_status),
        _ => None,
    }
}

/// The composition the synthetic report maps into when its result has
/// `status`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn stored(status: &str) -> Result<Value, Box<dyn Error>> {
    let mut one = result();
    one["status"] = Value::from(status);
    let document = ReceivedDocument::read(&received_text_of(&one, &report())?)?;
    let composition = mapping()?.to_openehr(&document, &settings())?;
    Ok(serde_json::from_str(composition.composition())?)
}

#[test]
fn every_state_of_an_analyte_goes_out_as_an_observation_status() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    for (code, name, status) in [
        ("at0015", "Registered", "registered"),
        ("at0016", "Partial", "preliminary"),
        ("at0017", "Preliminary", "preliminary"),
        ("at0018", "Final", "final"),
        ("at0019", "Corrected", "corrected"),
        ("at0020", "Amended", "amended"),
        ("at0021", "Appended", "amended"),
        ("at0022", "Entered in error", "entered-in-error"),
        ("at0023", "Cancelled", "cancelled"),
    ] {
        let mut composition = stored("final")?;
        let held = analyte_status(&mut composition).ok_or("the analyte's status")?;
        held["value"] = Value::from(name);
        held["defining_code"]["code_string"] = Value::from(code);
        let (run, _warnings) = mapping.to_fhir_with_warnings(
            &committed(&composition.to_string())?,
            &Settings::new("Device/ferrobridge-eehrxf-test", NOW),
            CallContext::new(),
        )?;
        let bundle = serde_json::to_value(run.bundle())?;
        assert_eq!(only(&bundle, "Observation")?["status"], status, "{name}");
    }
    Ok(())
}

#[test]
fn a_result_that_is_not_verified_is_stored_as_partial() -> Result<(), Box<dyn Error>> {
    for (status, code) in [("preliminary", "at0016"), ("amended", "at0020")] {
        let mut composition = stored(status)?;
        let held = analyte_status(&mut composition).ok_or("the analyte's status")?;
        assert_eq!(held["defining_code"]["code_string"], code, "{status}");
    }
    Ok(())
}

// NOTE: R4 observation-status: `unknown` says that no status is known, and the archetype has no code for
// it. The analyte stands for itself, so it is stored and the status is told.
#[test]
fn a_result_whose_status_is_unknown_is_stored_and_its_status_told() -> Result<(), Box<dyn Error>> {
    let mut one = result();
    one["status"] = Value::from("unknown");
    let document = ReceivedDocument::read(&received_text_of(&one, &report())?)?;
    let kept = mapping()?.to_openehr(&document, &settings())?;
    assert!(
        kept.composition().contains(r#""magnitude":182"#),
        "{}",
        kept.composition()
    );
    assert_eq!(kept.not_carried(), ["Observation.status"]);
    Ok(())
}
