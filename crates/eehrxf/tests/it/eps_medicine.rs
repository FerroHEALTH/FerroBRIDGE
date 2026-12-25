// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a patient summary says of a medicine: whether the patient takes it,
//! why, and why it stands as it does. Each case holds the text of the CKM
//! archetype against the FHIR R4 definition of the code it goes out as.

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
use fhir_types::codec::{Json, Path, Value};
use serde_json::json;

use super::eps_mapped::{
    MEDICATION_STATEMENT, MEDICATION_SUMMARY, MEDICATIONS, MEDICINE, administered, call,
    composition, details, order, run, section, section_entries, summary,
};
use super::support::vendored;

/// Every careflow step of `ACTION.medication.v1` with the state the archetype
/// gives it, its name, and the status of the statement it goes out as.
const STEPS: [(&str, &str, &str, &str); 27] = [
    ("at0109", "526", "Medication recommended", "intended"),
    ("at0013", "527", "Medication course postponed", "intended"),
    ("at0012", "528", "Medication course cancelled", "not-taken"),
    ("at0150", "528", "Prescription cancelled", "not-taken"),
    (
        "at0016",
        "529",
        "Medication start date/condition set",
        "intended",
    ),
    ("at0153", "529", "Medication authorised", "intended"),
    ("at0002", "245", "Prescription issued", "active"),
    ("at0003", "245", "Prescription dispensed", "active"),
    ("at0106", "245", "Prescription re-authorised", "active"),
    ("at0010", "245", "Prescription re-issued", "active"),
    ("at0148", "245", "Medication prepared", "active"),
    ("at0157", "245", "Medication double checked", "active"),
    ("at0004", "245", "Medication course commenced", "active"),
    ("at0041", "245", "Minor change to order", "active"),
    ("at0005", "245", "Medication course reviewed", "active"),
    ("at0006", "245", "Dose administered", "active"),
    ("at0018", "245", "Dose administration omitted", "not-taken"),
    ("at0044", "245", "Dose administration deferred", "active"),
    ("at0158", "245", "Dose administration aborted", "active"),
    ("at0008", "530", "Prescription supply delayed", "on-hold"),
    ("at0009", "530", "Administrations suspended", "on-hold"),
    (
        "at0011",
        "530",
        "Prescription re-issue suspended",
        "unknown",
    ),
    ("at0015", "531", "Medication course stopped", "stopped"),
    ("at0039", "531", "Major change to order", "stopped"),
    (
        "at0151",
        "531",
        "Prescription invalid or expired",
        "stopped",
    ),
    ("at0007", "532", "Medication course completed", "completed"),
    ("at0152", "532", "Prescription fulfilled", "active"),
];

/// Returns the one statement `entry` goes out as in the medication summary of
/// a patient summary, held to the profile of the entry.
fn statement(entry: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let resources = run(
        &summary()?,
        &composition(&[section(MEDICATION_SUMMARY, &[entry.to_owned()])]),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let statements = section_entries(&resources, MEDICATIONS)?;
    let [statement] = statements.as_slice() else {
        return Err(format!("{} statements", statements.len()).into());
    };
    let object = Json::to_json(*statement)?;
    check_resource(
        &vendored(MEDICATION_STATEMENT)?,
        "MedicationStatement",
        &object,
    )?;
    Ok(Value::Object(object).to_serde_json(&mut Path::root("MedicationStatement"))?)
}

/// Returns the action of the medicine at the careflow step `step`, named
/// `name`, in the instruction state `state`.
fn action(step: &str, state: &str, name: &str) -> String {
    administered(MEDICINE)
        .replace("at0006", step)
        .replace("\"245\"", &format!("\"{state}\""))
        .replace("Dose administered", name)
}

/// Returns the item `node` of an entry, holding the text `value`.
fn item(node: &str, name: &str, value: &str) -> String {
    json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": node,
        "value": { "_type": "DV_TEXT", "value": value }
    })
    .to_string()
}

#[test]
fn each_step_says_what_the_archetype_says_of_it() -> Result<(), Box<dyn Error>> {
    for (step, state, name, status) in STEPS {
        let statement = statement(&action(step, state, name))?;
        assert_eq!(status, statement["status"], "{step} {name}");
        let worded = !matches!(status, "active" | "intended" | "completed");
        assert_eq!(
            worded.then_some(name),
            statement["statusReason"][0]["text"].as_str(),
            "{step}: a code that says less than the step has its words"
        );
    }
    Ok(())
}

#[test]
fn a_dose_withheld_says_when_and_that_it_is_the_dose() -> Result<(), Box<dyn Error>> {
    // The archetype on at0018: "the next dose (if any) should be administered
    // according to the original order", so the statement is about one dose.
    let statement = statement(&action("at0018", "245", "Dose administration omitted"))?;
    assert_eq!("not-taken", statement["status"]);
    assert_eq!("2026-09-15T09:30:00Z", statement["effectiveDateTime"]);
    assert_eq!(
        "Dose administration omitted",
        statement["statusReason"][0]["text"]
    );
    Ok(())
}

#[test]
fn an_action_with_no_step_goes_by_its_state() -> Result<(), Box<dyn Error>> {
    // at0145 has the state planned or active, and says which by it.
    for (state, status) in [
        ("245", "active"),
        ("526", "intended"),
        ("527", "intended"),
        ("529", "intended"),
        ("528", "not-taken"),
        ("530", "on-hold"),
        ("531", "stopped"),
        ("532", "unknown"),
    ] {
        let waiting = action("at0145", state, "Prescription awaiting authorisation");
        assert_eq!(status, statement(&waiting)?["status"], "at0145 in {state}");
        let mut bare: serde_json::Value = serde_json::from_str(&waiting)?;
        bare["ism_transition"]
            .as_object_mut()
            .ok_or("the transition")?
            .remove("careflow_step");
        assert_eq!(
            status,
            statement(&bare.to_string())?["status"],
            "no step in {state}"
        );
    }
    Ok(())
}

#[test]
fn an_action_in_a_state_the_archetype_has_not_is_refused() -> Result<(), Box<dyn Error>> {
    // `ACTION.medication.v1` constrains `current_state` to 245 and 526 to 532.
    for state in ["524", "533"] {
        let waiting = action("at0145", state, "Prescription awaiting authorisation");
        let refusal = statement(&waiting)
            .err()
            .ok_or("a state outside the archetype is refused")?;
        assert!(
            format!("{refusal:?}").contains("ism_transition/current_state"),
            "{state}: {refusal:?}"
        );
    }
    Ok(())
}

#[test]
fn a_medicine_stopped_for_a_rash_is_not_taken_for_one() -> Result<(), Box<dyn Error>> {
    // The archetype on at0021: "This is not the reason for the medication instruction".
    let stopped = action("at0015", "531", "Medication course stopped").replacen(
        "\"items\": [",
        &format!(
            "\"items\": [{},{},",
            item("at0021", "Reason", "Rash"),
            item("at0156", "Clinical indication", "Hypertension"),
        ),
        1,
    );
    let statement = statement(&stopped)?;
    assert_eq!("stopped", statement["status"]);
    let texts = |element: &str| -> Vec<String> {
        statement[element]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|reason| reason["text"].as_str().map(str::to_owned))
            .collect()
    };
    assert_eq!(vec!["Hypertension"], texts("reasonCode"), "{statement}");
    let why = texts("statusReason");
    assert!(why.contains(&String::from("Rash")), "{statement}");
    assert!(
        why.contains(&String::from("Medication course stopped")),
        "{statement}"
    );
    Ok(())
}

#[test]
fn each_status_of_an_order_says_what_the_archetype_says_of_it() -> Result<(), Box<dyn Error>> {
    for (code, name, status) in [
        ("at0021", "Active", "active"),
        ("at0022", "Stopped", "stopped"),
        ("at0023", "Never active", "not-taken"),
        ("at0024", "Completed", "completed"),
        ("at0025", "Obsolete", "stopped"),
        ("at0026", "Suspended", "on-hold"),
        ("at0027", "Draft", "intended"),
    ] {
        let held = format!(
            r#"{{ "_type": "CLUSTER", "name": {{ "_type": "DV_TEXT", "value": "Medication order summary" }}, {}, "items": [
                {{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "Order status" }}, "archetype_node_id": "at0001", "value": {{ "_type": "DV_CODED_TEXT", "value": "{name}", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "local" }}, "code_string": "{code}" }} }} }}
            ] }}"#,
            details("openEHR-EHR-CLUSTER.medication_order_summary.v0"),
        );
        let ordered = order(MEDICINE).replacen(
            r#""archetype_node_id": "at0113", "items": ["#,
            &format!(r#""archetype_node_id": "at0113", "items": [{held},"#),
            1,
        );
        let statement = statement(&ordered)?;
        assert_eq!(status, statement["status"], "{code} {name}");
        assert_eq!(
            (code == "at0025").then_some(name),
            statement["statusReason"][0]["text"].as_str(),
            "{code} {name}"
        );
    }
    Ok(())
}
