// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a patient summary says of a procedure (#3232): what became of it, why
//! it was done, why it stands as it does, and when. Each case holds the text
//! of the CKM archetype against the FHIR R4 definition it goes out as.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::receive::conform::check_resource;
use fhir_types::codec::Json;
use serde_json::{Value, json};

use super::eps_mapped::{call, composition, run, section, section_entries, summary};
use super::eps_sections::{APPENDECTOMY, PROCEDURES, PROCEDURES_CODE, procedure};
use super::problem_status::{SIDES, unvalued, wrist};
use super::procedure_steps::{STEPS, at_step, item, without_step};
use super::support::vendored;

/// The EPS profile of a history of procedures entry.
const PROCEDURE: &str = "http://hl7.eu/fhir/eps/StructureDefinition/procedure-eu-eps";

/// The procedures the history of procedures lists for `entries`, each held to
/// its profile.
fn listed(entries: &[Value]) -> Result<Vec<Value>, Box<dyn Error>> {
    let entries: Vec<String> = entries.iter().map(Value::to_string).collect();
    let resources = run(
        &summary()?,
        &composition(&[section(PROCEDURES, &entries)]),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    section_entries(&resources, PROCEDURES_CODE)?
        .into_iter()
        .map(|entry| {
            check_resource(&vendored(PROCEDURE)?, "Procedure", &Json::to_json(entry)?)?;
            Ok(serde_json::to_value(entry)?)
        })
        .collect()
}

#[test]
fn each_step_says_what_the_archetype_says_of_it() -> Result<(), Box<dyn Error>> {
    for (step, state, name, status) in STEPS {
        let entry = at_step(&procedure(APPENDECTOMY), (step, state, name), &[])?;
        // The completed one behind it says that a step left out keeps the rest.
        let after = serde_json::from_str(&procedure(APPENDECTOMY))?;
        let listed = listed(&[entry, after])?;
        let told: Vec<&str> = listed
            .iter()
            .filter_map(|procedure| procedure["status"].as_str())
            .collect();
        let expected: Vec<&str> = status.into_iter().chain(["completed"]).collect();
        assert_eq!(expected, told, "{step} {name}");
    }
    Ok(())
}

#[test]
fn a_procedure_without_a_step_is_unknown() -> Result<(), Box<dyn Error>> {
    let listed = listed(&[without_step(&procedure(APPENDECTOMY))?])?;
    let [procedure] = listed.as_slice() else {
        return Err(format!("{} procedures", listed.len()).into());
    };
    assert_eq!("unknown", procedure["status"], "{procedure}");
    Ok(())
}

#[test]
fn an_operation_stopped_for_a_bleeding_was_not_done_for_one() -> Result<(), Box<dyn Error>> {
    let aborted = at_step(
        &procedure(APPENDECTOMY),
        ("at0041", "531", "Procedure aborted"),
        &[
            item("at0070", "Indication", "DV_TEXT", "Appendicitis"),
            item("at0014", "Reason", "DV_TEXT", "Bleeding"),
        ],
    )?;
    let listed = listed(&[aborted])?;
    let [procedure] = listed.as_slice() else {
        return Err(format!("{} procedures", listed.len()).into());
    };
    assert_eq!("stopped", procedure["status"]);
    assert_eq!(json!([{ "text": "Appendicitis" }]), procedure["reasonCode"]);
    assert_eq!(json!({ "text": "Bleeding" }), procedure["statusReason"]);
    Ok(())
}

#[test]
fn the_start_and_the_end_of_an_operation_take_the_place_of_its_step() -> Result<(), Box<dyn Error>>
{
    let start = item(
        "at0073",
        "Start datetime",
        "DV_DATE_TIME",
        "2019-06-12T08:15:00Z",
    );
    let end = item(
        "at0060",
        "End datetime",
        "DV_DATE_TIME",
        "2019-06-12T09:40:00Z",
    );
    let step = ("at0047", "245", "Procedure performed");
    for (items, period) in [
        (vec![], None),
        (
            vec![start.clone()],
            Some(json!({ "start": "2019-06-12T08:15:00Z" })),
        ),
        (
            vec![start, end],
            Some(json!({ "start": "2019-06-12T08:15:00Z", "end": "2019-06-12T09:40:00Z" })),
        ),
    ] {
        let listed = listed(&[at_step(&procedure(APPENDECTOMY), step, &items)?])?;
        let [procedure] = listed.as_slice() else {
            return Err(format!("{} procedures", listed.len()).into());
        };
        match period {
            Some(period) => {
                assert_eq!(period, procedure["performedPeriod"], "{procedure}");
                assert!(procedure["performedDateTime"].is_null(), "{procedure}");
            }
            None => assert_eq!("2019-06-12T10:00:00Z", procedure["performedDateTime"]),
        }
    }
    Ok(())
}

#[test]
fn an_operation_keeps_the_side_of_its_body_site() -> Result<(), Box<dyn Error>> {
    let step = ("at0043", "532", "Procedure completed");
    for side in SIDES {
        let simple = item("at0063", "Body site", "DV_TEXT", "Arm");
        let entry = at_step(&procedure(APPENDECTOMY), step, &[simple, wrist(side)])?;
        let listed = listed(&[entry])?;
        let [procedure] = listed.as_slice() else {
            return Err(format!("{} procedures", listed.len()).into());
        };
        assert_eq!(
            json!([{ "text": format!("Wrist, {}", side.1) }, { "text": "Arm" }]),
            procedure["bodySite"],
            "{procedure}"
        );
    }
    Ok(())
}

#[test]
fn a_site_that_is_not_known_leaves_no_gap_before_the_one_that_is() -> Result<(), Box<dyn Error>> {
    let mut unknown = wrist(SIDES[0]);
    for part in unknown["items"].as_array_mut().ok_or("the parts")? {
        unvalued(part)?;
    }
    let entry = at_step(
        &procedure(APPENDECTOMY),
        ("at0043", "532", "Procedure completed"),
        &[item("at0063", "Body site", "DV_TEXT", "Arm"), unknown],
    )?;
    let listed = listed(&[entry])?;
    let [procedure] = listed.as_slice() else {
        return Err(format!("{} procedures", listed.len()).into());
    };
    assert_eq!(
        json!([{ "text": "Arm" }]),
        procedure["bodySite"],
        "{procedure}"
    );
    Ok(())
}

#[test]
fn an_operation_on_both_sides_apart_names_each() -> Result<(), Box<dyn Error>> {
    let entry = at_step(
        &procedure(APPENDECTOMY),
        ("at0043", "532", "Procedure completed"),
        &[wrist(SIDES[0]), wrist(SIDES[1])],
    )?;
    let listed = listed(&[entry])?;
    let [procedure] = listed.as_slice() else {
        return Err(format!("{} procedures", listed.len()).into());
    };
    assert_eq!(
        json!([{ "text": "Wrist, Left" }, { "text": "Wrist, Right" }]),
        procedure["bodySite"],
        "{procedure}"
    );
    Ok(())
}
