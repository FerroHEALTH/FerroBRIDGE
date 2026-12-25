// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The careflow steps of a dose in the patient summary: one given, one begun
//! and stopped, and one never given.

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::receive::conform::check_resource;
use fhir_types::codec::{Json, Value};

use super::eps_mapped::{
    IMMUNISATIONS, IMMUNIZATION_EU_CORE, IMMUNIZATIONS, MEDICATION_SUMMARY, MEDICATIONS, MEDICINE,
    VACCINE, administered, call, composition, details, run, section, section_entries, summary,
};
use super::support::vendored;

#[test]
fn a_dose_given_in_part_and_one_never_given_are_told_apart() -> Result<(), Box<dyn Error>> {
    for (step, name, status, partial) in [
        ("at0006", "Dose administered", "completed", false),
        ("at0158", "Dose administration aborted", "completed", true),
        ("at0018", "Dose administration omitted", "not-done", false),
    ] {
        let action = administered(VACCINE)
            .replace("at0006", step)
            .replace("Dose administered", name);
        let resources = run(
            &summary()?,
            &composition(&[section(IMMUNISATIONS, &[action])]),
            call("Patient/synthetic-subject", "Device/gateway"),
        )?;
        let immunizations = section_entries(&resources, IMMUNIZATIONS)?;
        let [immunization] = immunizations.as_slice() else {
            return Err(format!("{name}: {} immunisations", immunizations.len()).into());
        };
        let object = Json::to_json(*immunization)?;
        assert_eq!(
            Some(&Value::String(status.into())),
            object.get("status"),
            "{name}"
        );
        assert_eq!(
            partial.then_some(&Value::Bool(true)),
            object.get("isSubpotent"),
            "{name}"
        );
        assert_eq!(
            partial,
            format!("{:?}", object.get("subpotentReason")).contains("\"partial\""),
            "{name}: {object:?}"
        );
        check_resource(&vendored(IMMUNIZATION_EU_CORE)?, "Immunization", &object)?;
    }
    Ok(())
}

#[test]
fn a_medicine_withheld_is_a_statement_not_taken() -> Result<(), Box<dyn Error>> {
    let withheld = administered(MEDICINE)
        .replace("at0006", "at0018")
        .replace("Dose administered", "Dose administration omitted");
    let resources = run(
        &summary()?,
        &composition(&[section(MEDICATION_SUMMARY, &[withheld])]),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let statements = section_entries(&resources, MEDICATIONS)?;
    let object = Json::to_json(*statements.first().ok_or("the statement")?)?;
    assert_eq!(
        Some(&Value::String("not-taken".into())),
        object.get("status"),
        "a dose withheld keeps the active state, and the patient did not take it"
    );
    Ok(())
}

#[test]
fn a_refused_vaccination_says_why_and_a_dose_its_number_and_batch() -> Result<(), Box<dyn Error>> {
    let product = format!(
        r#"{{ "_type": "CLUSTER", "name": {{ "_type": "DV_TEXT", "value": "Vaccine details" }}, {}, "items": [
        {{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "Batch ID" }}, "archetype_node_id": "at0150", "value": {{ "_type": "DV_TEXT", "value": "SYN-LOT-1" }} }}] }}"#,
        details("openEHR-EHR-CLUSTER.medication.v2")
    );
    let facts = format!(
        r#""archetype_node_id": "at0017",
    "items": [
      {{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "Reason" }}, "archetype_node_id": "at0021", "value": {{ "_type": "DV_TEXT", "value": "A synthetic objection" }} }},
      {{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "Sequence number" }}, "archetype_node_id": "at0025", "value": {{ "_type": "DV_COUNT", "magnitude": 2 }} }},
      {product},"#
    );
    let given = administered(VACCINE).replace(
        "\"archetype_node_id\": \"at0017\",\n    \"items\": [",
        &facts,
    );
    let refused = given
        .replace("at0006", "at0018")
        .replace("Dose administered", "Dose administration omitted");
    for (action, reason) in [(given, None), (refused, Some("A synthetic objection"))] {
        let resources = run(
            &summary()?,
            &composition(&[section(IMMUNISATIONS, &[action])]),
            call("Patient/synthetic-subject", "Device/gateway"),
        )?;
        let immunizations = section_entries(&resources, IMMUNIZATIONS)?;
        let [immunization] = immunizations.as_slice() else {
            return Err(format!("{} immunisations", immunizations.len()).into());
        };
        let object = Json::to_json(*immunization)?;
        assert_eq!(
            Some(&Value::String("SYN-LOT-1".into())),
            object.get("lotNumber")
        );
        assert!(
            format!("{:?}", object.get("protocolApplied")).contains("doseNumberPositiveInt"),
            "{object:?}"
        );
        assert_eq!(
            reason.is_some(),
            object.get("statusReason").is_some(),
            "a reason beside a dose that was given is no reason for a refusal: {object:?}"
        );
        if let Some(reason) = reason {
            assert!(
                format!("{:?}", object.get("statusReason")).contains(reason),
                "{object:?}"
            );
        }
        check_resource(&vendored(IMMUNIZATION_EU_CORE)?, "Immunization", &object)?;
    }
    Ok(())
}
