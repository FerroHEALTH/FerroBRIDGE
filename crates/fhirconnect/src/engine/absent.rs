// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An element a mapping writes absent: a `manual` entry that writes, out of
//! openEHR, the FHIR R4 data-absent-reason extension on an element the
//! content holds no value for.
//!
//! A mapping writes one for an element a profile requires and the template
//! cannot carry, so the resource conforms and says the value is missing
//! (<https://hl7.org/fhir/R4/extension-data-absent-reason.html>). The run
//! declares each as [`Loss::Absent`](crate::engine::outcome::Loss::Absent),
//! so the gap stays visible; the record held nothing there, so it reaches a
//! reader as information and not as a warning. A data-absent reason read
//! from a `NULL_FLAVOUR` carries recorded content and is no loss. No
//! specification governs declaring it: our own design.

use fhir_types::codec::Object;
use fhir_types::codec::Value;

/// The canonical URL of the FHIR R4 data-absent-reason extension.
pub const DATA_ABSENT_REASON: &str = "http://hl7.org/fhir/StructureDefinition/data-absent-reason";

/// The extension of a laboratory report of the HL7 v2 face whose time nobody
/// states, which holds the latest time the report can be of.
///
/// No specification governs it: our own design.
pub const TIME_NOT_STATED: &str =
    "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-time-not-stated";

/// The element that says why a result, or a component of one, has no value.
pub(crate) const REASON: &str = "dataAbsentReason";

/// How the text of a [`REASON`] ends that a run writes where the record holds a value and the
/// element has no form for it. No specification governs the words: our own design.
pub(crate) const NO_FORM: &str = "which FHIR R4 has no form for here";

/// Whether `result` says that the record holds a value it does not give.
pub(crate) fn is_for_no_form(result: &Object) -> bool {
    result
        .get(REASON)
        .and_then(|reason| reason.get("text")?.as_str())
        .is_some_and(|text| text.ends_with(NO_FORM))
}

/// Returns the FHIRPath of each reason in `document` that stands in the place of a value of the
/// record, in the resource, its components and the resources it contains.
///
/// A client that sends such a resource back never saw the value, so to store the reason in its
/// place would take the value out of the record.
#[must_use]
pub fn in_place_of_a_value(document: &Value) -> Vec<String> {
    let mut found = Vec::new();
    let kind = document.get("resourceType").and_then(Value::as_str);
    reasons(document, kind.unwrap_or("Resource"), &mut found);
    found
}

/// Collects the reasons of `value`, the resource or component at `path`.
fn reasons(value: &Value, path: &str, found: &mut Vec<String>) {
    let Some(members) = value.as_object() else {
        return;
    };
    if is_for_no_form(members) {
        found.push(format!("{path}.{REASON}"));
    }
    for name in ["component", "contained"] {
        let items = members.get(name).and_then(Value::as_array);
        for (index, item) in items.into_iter().flatten().enumerate() {
            reasons(item, &format!("{path}.{name}[{index}]"), found);
        }
    }
}

/// Returns the FHIRPath of the element whose extension the located `url`
/// path `path` belongs to: `Observation.performer[0]` for
/// `Observation.performer[0].extension[0].url`.
pub(crate) fn absent_element(path: &str) -> &str {
    path.strip_suffix(".url")
        .and_then(|extension| {
            extension
                .rfind(".extension")
                .map(|end| extension.get(..end))
        })
        .flatten()
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::absent_element;
    use super::in_place_of_a_value;

    #[test]
    fn a_reason_in_place_of_a_value_is_told_from_any_other() {
        let of = |text: &str| {
            let reason = format!(
                r#"{{"dataAbsentReason":{{"coding":[{{"code":"unsupported"}}],"text":"{text}"}}}}"#
            );
            let document =
                format!(r#"{{"resourceType":"Observation","component":[{{}},{reason}]}}"#);
            serde_json::from_str::<Value>(&document).expect("the resource reads")
        };
        let ours = of("The record holds 4 minutes, which FHIR R4 has no form for here");
        assert_eq!(
            vec!["Observation.component[1].dataAbsentReason"],
            in_place_of_a_value(&ours)
        );
        assert_eq!(
            Vec::<String>::new(),
            in_place_of_a_value(&of("The device failed"))
        );
    }

    #[test]
    fn the_absent_element_is_the_one_that_holds_the_extension() {
        assert_eq!(
            absent_element("Observation.performer[0].extension[0].url"),
            "Observation.performer[0]"
        );
        assert_eq!(
            absent_element("Observation.performer.extension.url"),
            "Observation.performer"
        );
    }

    #[test]
    fn a_path_that_names_no_extension_url_is_kept() {
        assert_eq!(absent_element("Observation.status"), "Observation.status");
    }
}
