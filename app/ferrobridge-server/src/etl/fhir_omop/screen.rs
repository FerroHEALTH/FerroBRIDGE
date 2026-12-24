// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which resources reach the guide's maps: the status and modifier rules of
//! the HL7 FHIR to OMOP guide 2.0.0 (§f2o-060 to §f2o-063), which its R4 maps
//! do not apply (`docs/architecture.md` §5.6).
//!
//! The guide's "Status and Intent Elements in FHIR Resources" lists the
//! values that describe a realized event, and any other value is not
//! realized. The rules are fixed, so every load applies the same ones
//! (§f2o-061).

#![expect(
    clippy::disallowed_types,
    reason = "the resources are read as the JSON the input holds"
)]

use serde_json::Value;

/// The code system of `Condition.verificationStatus` (R4 condition.html).
const CONDITION_VERIFICATION: &str = "http://terminology.hl7.org/CodeSystem/condition-ver-status";

/// The code system of `AllergyIntolerance.verificationStatus` (R4
/// allergyintolerance.html).
const ALLERGY_VERIFICATION: &str =
    "http://terminology.hl7.org/CodeSystem/allergyintolerance-verification";

/// The extension that codes the focus of an observation
/// (<https://hl7.org/fhir/R4/extension-observation-focuscode.html>).
const FOCUS_CODE: &str = "http://hl7.org/fhir/StructureDefinition/observation-focusCode";

/// What the rules decide for one resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The resource describes a realized event, so its maps run.
    Admitted,
    /// The resource writes no row, for the reason the run report counts.
    Excluded(&'static str),
    /// The resource carries a modifier that changes what its row would say,
    /// or one the bridge does not know.
    Refused(&'static str),
}

/// Returns what the rules decide for `resource`, of type `kind`.
#[must_use]
pub fn screen(resource: &Value, kind: &str) -> Verdict {
    // NOTE: FHIR R4 Resource.implicitRules is a modifier element: the rules it names may change what
    // the resource means, and the bridge knows none.
    if resource.get("implicitRules").is_some() {
        return Verdict::Refused("the resource names implicit rules the bridge does not know");
    }
    if modified(resource) {
        return Verdict::Refused(
            "the resource carries a modifier extension the bridge does not know",
        );
    }
    if read_elements(kind)
        .iter()
        .filter_map(|name| resource.get(name))
        .any(|element| match element {
            Value::Array(items) => items.iter().any(modified),
            single => modified(single),
        })
    {
        return Verdict::Refused("an element the map reads carries an unknown modifier extension");
    }
    // NOTE: FHIR R4 Immunization.isSubpotent is a modifier element; "an immunization event with a
    // subpotent vaccine doesn't protect the patient the same way as a potent dose".
    if kind == "Immunization" && resource.get("isSubpotent") == Some(&Value::Bool(true)) {
        return Verdict::Refused("the vaccine dose is marked as subpotent");
    }
    // NOTE: FHIR R4 `Immunization.doseQuantity` is a SimpleQuantity, whose rule sqty-1 admits no
    // comparator; `drug_exposure.quantity` could not say that a dose is bounded.
    if resource.pointer("/doseQuantity/comparator").is_some() {
        return Verdict::Refused("the vaccine dose is no exact quantity");
    }
    if kind == "Patient" && replaced(resource) {
        return Verdict::Refused("another patient record replaces this one");
    }
    if kind != "Patient"
        && let Some(reason) = another(resource)
    {
        return Verdict::Excluded(reason);
    }
    let excluded = match kind {
        "Procedure" | "Immunization" => status(resource, &["completed"]),
        "MedicationStatement" => status(resource, &["active", "completed"]),
        "Encounter" => status(resource, &["finished", "in-progress", "arrived", "triaged"]),
        "Observation" => status(resource, &["final", "amended", "corrected"]).or_else(|| {
            resource
                .get("dataAbsentReason")
                .map(|_reason| "its value is absent")
        }),
        "Condition" => verification(resource, CONDITION_VERIFICATION, &["confirmed"]),
        "AllergyIntolerance" => verification(
            resource,
            ALLERGY_VERIFICATION,
            &["confirmed", "unconfirmed"],
        ),
        _ => None,
    };
    excluded.map_or(Verdict::Admitted, Verdict::Excluded)
}

/// Returns the reason `resource` writes no row when it is about someone or
/// something other than the patient of the record.
fn another(resource: &Value) -> Option<&'static str> {
    let subject = ["/subject/reference", "/patient/reference"]
        .into_iter()
        .find_map(|pointer| resource.pointer(pointer))
        .and_then(Value::as_str);
    // NOTE: FHIR R4 Observation.subject may be a Group, a Device or a Location; an absolute URL
    // ends in the type and the id too (references.html, "Literal References").
    let kind = subject.and_then(|reference| reference.rsplit('/').nth(1));
    if matches!(kind, Some("Group" | "Device" | "Location")) {
        return Some("its subject is no patient");
    }
    // NOTE: FHIR R4 Observation.focus: "The actual focus of an observation when it is not the
    // patient of record"; the extension observation-focusCode says it with a code.
    let focused = resource
        .get("focus")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|focus| focus.get("reference").and_then(Value::as_str) != subject);
    let coded = resource
        .get("extension")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|extension| extension.get("url").and_then(Value::as_str) == Some(FOCUS_CODE));
    (focused || coded).then_some("it is about someone or something other than the patient")
}

/// Returns `resource` without the components whose value is absent for a
/// stated reason, `None` when it has none.
///
/// The guide excludes an observation with a `dataAbsentReason` ("Observation to
/// measurement or observation"); leaving out such a component is the same rule
/// on one value of several, our own design.
pub(super) fn present(resource: &Value) -> Option<Value> {
    let absent = |component: &Value| component.get("dataAbsentReason").is_some();
    let components = resource.get("component")?.as_array()?;
    if !components.iter().any(absent) {
        return None;
    }
    let mut resource = resource.clone();
    resource
        .get_mut("component")?
        .as_array_mut()?
        .retain(|component| !absent(component));
    Some(resource)
}

/// Returns `true` when `patient` links to the record that replaces it.
///
/// FHIR R4 `Patient.link.type` `replaced-by` says the record "must no longer
/// be used"; `replaces`, `refer` and `seealso` leave it in use
/// (<https://hl7.org/fhir/R4/valueset-link-type.html>).
fn replaced(patient: &Value) -> bool {
    patient
        .get("link")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|link| link.get("type").and_then(Value::as_str) == Some("replaced-by"))
}

/// Returns the backbone elements the maps of `kind` read, whose modifier
/// extensions change what a row says.
fn read_elements(kind: &str) -> &'static [&'static str] {
    match kind {
        "Observation" => &["component"],
        "Encounter" => &["hospitalization"],
        _ => &[],
    }
}

/// Returns `true` when `element` itself carries a modifier extension.
fn modified(element: &Value) -> bool {
    element.get("modifierExtension").is_some()
}

/// Returns why the `status` of `resource` excludes it, `None` when it is one
/// of `realized`.
fn status(resource: &Value, realized: &[&str]) -> Option<&'static str> {
    match resource.get("status").and_then(Value::as_str) {
        Some(code) if realized.contains(&code) => None,
        Some(code) => Some(reason(code)),
        None => Some("no status"),
    }
}

/// Returns why the `verificationStatus` of `resource` excludes it, `None`
/// when it has none or its code of `system` is one of `realized`.
fn verification(resource: &Value, system: &str, realized: &[&str]) -> Option<&'static str> {
    let verified = resource.get("verificationStatus")?;
    let code = verified
        .get("coding")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|coding| coding.get("system").and_then(Value::as_str) == Some(system))
        .and_then(|coding| coding.get("code"))
        .and_then(Value::as_str);
    match code {
        Some(code) if realized.contains(&code) => None,
        Some(code) => Some(reason(code)),
        None => Some("a verification status with no code of its value set"),
    }
}

/// Returns the reason a run report counts the status `code` under, which
/// never repeats a text that is no code of the value sets.
fn reason(code: &str) -> &'static str {
    match code {
        "cancelled" => "cancelled",
        "differential" => "differential",
        "entered-in-error" => "entered-in-error",
        "in-progress" => "in-progress",
        "intended" => "intended",
        "not-done" => "not-done",
        "not-taken" => "not-taken",
        "on-hold" => "on-hold",
        "onleave" => "onleave",
        "planned" => "planned",
        "preliminary" => "preliminary",
        "preparation" => "preparation",
        "provisional" => "provisional",
        "refuted" => "refuted",
        "registered" => "registered",
        "stopped" => "stopped",
        "unconfirmed" => "unconfirmed",
        "unknown" => "unknown",
        _ => "a status that is no code of its value set",
    }
}
