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

#![expect(
    clippy::disallowed_types,
    reason = "what a composition holds is read from its canonical JSON"
)]

use eehrxf::document::narrative;
use fhir_types::codec::Json as _;
use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use openehr_mapping_core::composition::CanonicalComposition;

/// The status of a narrative that says what no element of its resource does
/// (<https://hl7.org/fhir/R4/valueset-narrative-status.html>).
pub(super) const ADDITIONAL: &str = "additional";

/// The scope code of an advance directive (R4 `consentscope`, `adr`).
const ADVANCE_DIRECTIVE: &str = "adr";

/// The LOINC code every advance directive carries, "Advance healthcare
/// directives", which says nothing of its kind.
const ANY_DIRECTIVE: &str = "42348-3";

/// The extension of a coded element that holds what the record says when no
/// code of R4 says it.
const STATUS: &str = "https://ferrobridge.eu/fhir/StructureDefinition/recorded-value";

/// The archetype of an advance directive, any minor version of it.
const ARCHETYPE: &str = "openEHR-EHR-EVALUATION.advance_care_directive.";

/// The archetype of the directive's document, which the resource carries.
const DOCUMENT: &str = "openEHR-EHR-CLUSTER.media_file.";

/// The node of a place the directive is kept, which the resource carries.
const LOCATION: &str = "at0058";

/// The extensions a directive's texts stand in, each with its label.
const TEXTS: [(&str, &str); 4] = [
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
/// A status that is no code comes first, since a hurried reader sees the type
/// next and would take the directive as valid. When `composition` holds more of
/// the directive than `body` does, an exception among it, the narrative says so.
///
/// A period states its two ends and never whether it has passed, so the
/// narrative stays true after the read.
pub(crate) fn fill(body: &mut Object, composition: &CanonicalComposition, losses: &[Warning]) {
    if body.get("text").is_some() || !is_directive(body) {
        return;
    }
    let mut lines: Vec<String> = texts(body.get("_status").and_then(|status| status.get("extension")), STATUS)
        .map(|status| {
            format!(
                "Status in the record: {status}. The record does not say in a code whether this directive holds."
            )
        })
        .collect();
    lines.extend(
        items(body.get("category"))
            .filter(|category| !holds_code(category, ANY_DIRECTIVE))
            .filter_map(concept)
            .map(|kind| format!("Type: {kind}")),
    );
    for (url, label) in TEXTS {
        lines.extend(texts(body.get("extension"), url).map(|stated| format!("{label}: {stated}")));
    }
    let period = body
        .get("provision")
        .and_then(|provision| provision.get("period"));
    for (end, label) in [("start", "Valid from"), ("end", "Valid until")] {
        if let Some(at) = text(period.and_then(|period| period.get(end))) {
            lines.push(format!("{label}: {at}"));
        }
    }
    lines.extend(
        items(
            body.get("policyRule")
                .and_then(|policy| policy.get("coding")),
        )
        .filter_map(|mandate| text(mandate.get("display")))
        .chain(items(body.get("policy")).filter_map(|policy| text(policy.get("uri"))))
        .map(|mandate| format!("Mandate: {mandate}")),
    );
    if body.get("sourceAttachment").is_some() {
        lines.push(String::from("The document is attached."));
    }
    let is_more = holds_more(composition.value())
        || losses
            .iter()
            .any(|loss| matches!(loss.loss(), Loss::Unread { .. }));
    if is_more {
        lines.push(String::from(
            "The record holds further details of this directive that are not shown here.",
        ));
    }
    let mut narrative = narrative("Advance directive", &lines);
    if is_more {
        narrative.status = ADDITIONAL.into();
    }
    // NOTE: a narrative of two strings always has a JSON form; one that had none would leave the
    // resource without its summary, and every value of it still stands in its element.
    if let Ok(narrative) = narrative.to_json() {
        body.insert(String::from("text"), Value::Object(narrative));
    }
}

/// Whether the directive in `value` has a cluster `body` has no place for: the
/// directive detail, the witness and the extension are slots any archetype
/// fills, so a template need not name what stands in them.
fn holds_more(value: &serde_json::Value) -> bool {
    let id = |node: &serde_json::Value| {
        node.get("archetype_node_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    match value {
        serde_json::Value::Object(members) if id(value).starts_with(ARCHETYPE) => {
            ["data", "protocol"].into_iter().any(|part| {
                members
                    .get(part)
                    .and_then(|tree| tree.get("items")?.as_array())
                    .into_iter()
                    .flatten()
                    .filter(|item| {
                        item.get("_type").and_then(|class| class.as_str()) == Some("CLUSTER")
                    })
                    .any(|item| !id(item).starts_with(DOCUMENT) && id(item) != LOCATION)
            })
        }
        serde_json::Value::Object(members) => members.values().any(holds_more),
        serde_json::Value::Array(items) => items.iter().any(holds_more),
        _ => false,
    }
}

/// Returns what each extension `url` of `extensions` states.
fn texts<'a>(extensions: Option<&'a Value>, url: &str) -> impl Iterator<Item = &'a str> {
    items(extensions)
        .filter(move |extension| text(extension.get("url")) == Some(url))
        .filter_map(stated)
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

/// Returns the text the value of `extension` states: a string, an address, the
/// words of a code, a note or the words of a reference.
fn stated(extension: &Value) -> Option<&str> {
    text(extension.get("valueString"))
        .or_else(|| text(extension.get("valueUri")))
        .or_else(|| concept(extension.get("valueCodeableConcept")?))
        .or_else(|| text(extension.get("valueAnnotation")?.get("text")))
        .or_else(|| text(extension.get("valueReference")?.get("display")))
}
