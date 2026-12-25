// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The narrative of an advance directive.
//!
//! What a directive says has no element of its own in R4 `Consent`: its
//! description, the condition it applies in and where the paper is stand in
//! extensions, and an application may ignore an extension it does not know
//! (<https://hl7.org/fhir/R4/extensibility.html>). Every reader shows the narrative, "a human-readable
//! narrative that contains a summary of the resource"
//! (<https://hl7.org/fhir/R4/domainresource.html>), so each of them stands
//! there under its label. No specification governs the labels: our own design.

use eehrxf::document::narrative;
use fhir_types::codec::Json as _;
use fhir_types::codec::Object;
use fhir_types::codec::Value;

/// The scope code of an advance directive (R4 `consentscope`, `adr`).
const ADVANCE_DIRECTIVE: &str = "adr";

/// The LOINC code every advance directive carries, "Advance healthcare
/// directives", which says nothing of its kind.
const ANY_DIRECTIVE: &str = "42348-3";

/// The extensions a directive's texts stand in, each with its label.
const TEXTS: [(&str, &str); 5] = [
    (
        "https://ferrobridge.eu/fhir/StructureDefinition/advance-directive-status",
        "Status in the record",
    ),
    (
        "https://ferrobridge.eu/fhir/StructureDefinition/advance-directive-description",
        "Description",
    ),
    (
        "http://hl7.eu/fhir/StructureDefinition/consent-relatedCondition",
        "Applies when",
    ),
    ("http://hl7.org/fhir/StructureDefinition/note", "Comment"),
    (
        "https://ferrobridge.eu/fhir/StructureDefinition/advance-directive-location",
        "Location",
    ),
];

/// Writes the narrative of `body`, an advance directive that has none; any
/// other resource is left as it is.
///
/// A period states its two ends and never whether it has passed, so the
/// narrative stays true after the read.
pub(crate) fn fill(body: &mut Object) {
    if body.get("text").is_some() || !is_directive(body) {
        return;
    }
    let mut lines: Vec<String> = items(body.get("category"))
        .filter(|category| !holds_code(category, ANY_DIRECTIVE))
        .filter_map(concept)
        .map(|kind| format!("Type: {kind}"))
        .collect();
    for (url, label) in TEXTS {
        lines.extend(
            items(body.get("extension"))
                .filter(|extension| text(extension.get("url")) == Some(url))
                .filter_map(stated)
                .map(|stated| format!("{label}: {stated}")),
        );
    }
    let period = body
        .get("provision")
        .and_then(|provision| provision.get("period"));
    for (end, label) in [("start", "Valid from"), ("end", "Valid until")] {
        if let Some(at) = text(period.and_then(|period| period.get(end))) {
            lines.push(format!("{label}: {at}"));
        }
    }
    if body.get("sourceAttachment").is_some() {
        lines.push(String::from("The document is attached."));
    }
    // NOTE: a narrative of two strings always has a JSON form; one that had none would leave the
    // resource without its summary, and every value of it still stands in its element.
    if let Ok(narrative) = narrative("Advance directive", &lines).to_json() {
        body.insert(String::from("text"), Value::Object(narrative));
    }
}

/// Whether `body` is a `Consent` of the scope of an advance directive.
fn is_directive(body: &Object) -> bool {
    text(body.get("resourceType")) == Some("Consent")
        && body
            .get("scope")
            .is_some_and(|scope| holds_code(scope, ADVANCE_DIRECTIVE))
}

/// Returns the items of the list `value`, none when it is no list.
fn items(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

/// Returns the text `value` holds.
fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str)
}

/// Whether a coding of `concept` has the code `code`.
fn holds_code(concept: &Value, code: &str) -> bool {
    items(concept.get("coding")).any(|coding| text(coding.get("code")) == Some(code))
}

/// Returns the words of `concept`, or its first code when it has none.
fn concept(concept: &Value) -> Option<&str> {
    let coded = |name: &'static str| {
        items(concept.get("coding")).find_map(move |coding| text(coding.get(name)))
    };
    text(concept.get("text"))
        .or_else(|| coded("display"))
        .or_else(|| coded("code"))
}

/// Returns the text the value of `extension` states: a string, an address, a
/// note or the words of a reference.
fn stated(extension: &Value) -> Option<&str> {
    text(extension.get("valueString"))
        .or_else(|| text(extension.get("valueUri")))
        .or_else(|| text(extension.get("valueAnnotation")?.get("text")))
        .or_else(|| text(extension.get("valueReference")?.get("display")))
}
