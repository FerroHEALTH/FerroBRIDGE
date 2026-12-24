// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A vaccine given, one begun and stopped and one never given, as the patient
//! summary lists them (#3134).

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]
#![expect(clippy::disallowed_types, reason = "the wire assertions are JSON")]

use std::error::Error;

use eehrxf::receive::conform::check_resource;
use fhir_types::codec::Json;

use super::eps_mapped::{
    IMMUNISATIONS, IMMUNIZATION_EU_CORE, IMMUNIZATIONS, VACCINE, administered, call, composition,
    run, section, section_entries, summary,
};
use super::support::vendored;

/// The immunisation the summary lists of a vaccine whose action stands at the
/// careflow step `code`, named `name`.
fn immunisation_at(code: &str, name: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let action = administered(VACCINE)
        .replace("\"at0006\"", &format!("\"{code}\""))
        .replace("\"Dose administered\"", &format!("\"{name}\""));
    let resources = run(
        &summary()?,
        &composition(&[section(IMMUNISATIONS, &[action])]),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let immunizations = section_entries(&resources, IMMUNIZATIONS)?;
    let immunization = immunizations.first().ok_or("the immunisation")?;
    check_resource(
        &vendored(IMMUNIZATION_EU_CORE)?,
        "Immunization",
        &Json::to_json(*immunization)?,
    )?;
    Ok(serde_json::to_value(immunization)?)
}

// NOTE: FHIR R4 event-status: not-done is "terminated prior to any activity beyond preparation",
// so a dose that was begun and stopped is a partial one and never one not done.
#[test]
fn a_dose_begun_and_stopped_is_told_from_one_never_given() -> Result<(), Box<dyn Error>> {
    let given = immunisation_at("at0006", "Dose administered")?;
    assert_eq!(given["status"], "completed");
    assert_eq!(given.get("isSubpotent"), None);
    let partial = immunisation_at("at0158", "Dose administration aborted")?;
    assert_eq!(partial["status"], "completed");
    assert_eq!(partial["isSubpotent"], true);
    assert_eq!(
        partial["subpotentReason"][0]["coding"][0]["code"],
        "partial"
    );
    let omitted = immunisation_at("at0018", "Dose administration omitted")?;
    assert_eq!(omitted["status"], "not-done");
    assert_eq!(omitted.get("isSubpotent"), None);
    Ok(())
}
