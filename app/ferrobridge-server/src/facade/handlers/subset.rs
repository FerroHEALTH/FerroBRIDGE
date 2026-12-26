// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The word on a resource that the record holds more than it does.
//!
//! R4 has a mark for "a resource that only contains a subset of the data":
//! the tag `SUBSETTED` (<https://hl7.org/fhir/R4/http.html#summary>), which a
//! client keeps with the resource. R4 asks for it under `_summary` and
//! `_elements`. A resource carries it here when the run left an element of its
//! entry unread, or dropped an occurrence, and when a draft stands over the
//! version it was read from. Extensions of our own on the tag say what, by
//! openEHR path and never by value. No specification governs this use of the
//! tag: our own design.
//!
//! A value of an element that takes a code of FHIR alone stands in the
//! extension [`RECORDED`] when no code says the same. An application may ignore
//! an extension it does not know, so a resource with a `note` quotes it there.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhir_types::schema::Kind;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;

/// The code system of the tag.
const SYSTEM: &str = "http://terminology.hl7.org/CodeSystem/v3-ObservationValue";

/// The code of the tag.
const SUBSETTED: &str = "SUBSETTED";

/// The extension that names one element the resource does not carry.
const NOT_CARRIED: &str = "https://ferrobridge.eu/fhir/StructureDefinition/not-carried";

/// The extension that says that a draft stands over the version.
const LATER_DRAFT: &str = "https://ferrobridge.eu/fhir/StructureDefinition/later-draft";

/// The extension that holds what the record says when no code of FHIR does.
pub(super) const RECORDED: &str = "https://ferrobridge.eu/fhir/StructureDefinition/recorded-value";

/// Tags `body` when `losses` say that the record holds more of its entry than
/// it carries.
pub(super) fn mark(body: &mut Object, losses: &[Warning]) {
    let missing: Vec<Value> = losses
        .iter()
        .filter(|warning| {
            matches!(
                *warning.loss(),
                Loss::Unread { .. } | Loss::LastOfMany { .. }
            )
        })
        .filter_map(|warning| {
            let location = warning.location();
            location.openehr().or_else(|| location.fhir())
        })
        .map(|path| extension(NOT_CARRIED, "valueString", Value::String(path.to_owned())))
        .collect();
    if !missing.is_empty() {
        tag(body, missing);
    }
}

/// Tags `body`, read from a finished version, with the word that its author or
/// another one is writing a later version.
pub(super) fn mark_later_draft(body: &mut Object) {
    tag(
        body,
        vec![extension(LATER_DRAFT, "valueBoolean", Value::Bool(true))],
    );
}

/// Whether `body` says that the record holds more than it does.
pub(super) fn is_marked(body: &Object) -> bool {
    body.get("meta")
        .and_then(|meta| meta.get("tag"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(is_subsetted)
}

/// Quotes in the `note` of `body` each value of the record that stands in the
/// extension [`RECORDED`] of one of its elements, once.
pub(super) fn quote(body: &mut Object, resource_type: &str) {
    let has_note = SCHEMAS
        .type_named(resource_type)
        .and_then(|schema| schema.member("note"))
        .is_some_and(|member| matches!(member.kind, Kind::Complex("Annotation")));
    if !has_note {
        return;
    }
    let lines: Vec<String> = body
        .iter()
        .filter_map(|(name, member)| Some((name.strip_prefix('_')?, recorded(member)?)))
        .map(|(element, words)| format!("{element} in the record: {words}"))
        .collect();
    let mut notes = body
        .get("note")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .to_vec();
    for line in lines {
        let said = notes
            .iter()
            .filter_map(|note| note.get("text").and_then(Value::as_str))
            .any(|text| text.lines().any(|held| held == line));
        if !said {
            notes.push(Value::Object(object([("text", Value::String(line))])));
        }
    }
    if !notes.is_empty() {
        body.insert(String::from("note"), Value::Array(notes));
    }
}

/// Returns the words the extension [`RECORDED`] of `member` holds.
fn recorded(member: &Value) -> Option<&str> {
    let concept = member
        .get("extension")?
        .as_array()?
        .iter()
        .find(|extension| extension.get("url").and_then(Value::as_str) == Some(RECORDED))?
        .get("valueCodeableConcept")?;
    let coded = |name: &str| {
        concept
            .get("coding")?
            .as_array()?
            .iter()
            .find_map(|coding| coding.get(name)?.as_str())
    };
    concept
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| coded("display"))
        .or_else(|| coded("code"))
}

/// Whether `held` is the tag of this module.
fn is_subsetted(held: &Value) -> bool {
    held.get("code").and_then(Value::as_str) == Some(SUBSETTED)
        && held.get("system").and_then(Value::as_str) == Some(SYSTEM)
}

/// Adds `extensions` to the tag of `body`, which gets one when it has none.
fn tag(body: &mut Object, extensions: Vec<Value>) {
    let mut meta = body
        .get("meta")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut tags = meta
        .get("tag")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .to_vec();
    let mut told: Vec<Value> = tags
        .iter()
        .find(|held| is_subsetted(held))
        .and_then(|held| held.get("extension")?.as_array())
        .unwrap_or_default()
        .to_vec();
    told.extend(extensions);
    tags.retain(|held| !is_subsetted(held));
    tags.push(Value::Object(object([
        ("extension", Value::Array(told)),
        ("system", Value::String(String::from(SYSTEM))),
        ("code", Value::String(String::from(SUBSETTED))),
        ("display", Value::String(String::from("subsetted"))),
    ])));
    meta.insert(String::from("tag"), Value::Array(tags));
    body.insert(String::from("meta"), Value::Object(meta));
}

/// Returns the extension `url` whose `member` is `value`.
fn extension(url: &str, member: &str, value: Value) -> Value {
    Value::Object(object([
        ("url", Value::String(url.to_owned())),
        (member, value),
    ]))
}

/// Returns the object of `members`.
fn object<const N: usize>(members: [(&str, Value); N]) -> Object {
    members
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{RECORDED, extension, is_marked, mark, mark_later_draft, object, quote};
    use fhir_types::codec::{Object, Value};
    use fhirconnect::engine::outcome::{Location, Loss, Warning};

    fn unread(path: &str) -> Warning {
        Warning::new(
            Loss::Unread {
                node: String::from("at0120"),
            },
            Location::default().with_openehr(path),
        )
    }

    fn at<'a>(body: &'a Object, path: &[&str]) -> Option<&'a Value> {
        let (first, rest) = path.split_first()?;
        rest.iter()
            .try_fold(body.get(*first)?, |value, step| match value {
                Value::Array(items) => items.get(step.parse::<usize>().ok()?),
                other => other.get(step),
            })
    }

    #[test]
    fn a_resource_that_leaves_an_element_out_says_so_and_names_it() {
        let mut body = Object::default();
        mark(&mut body, &[unread("/data[at0001]/items[at0120]")]);
        mark_later_draft(&mut body);
        assert!(is_marked(&body));
        assert_eq!(
            Some("/data[at0001]/items[at0120]"),
            at(
                &body,
                &["meta", "tag", "0", "extension", "0", "valueString"]
            )
            .and_then(Value::as_str)
        );
        assert_eq!(
            Some(&Value::Bool(true)),
            at(
                &body,
                &["meta", "tag", "0", "extension", "1", "valueBoolean"]
            )
        );
        assert_eq!(None, at(&body, &["meta", "tag", "1"]), "one tag");
    }

    #[test]
    fn a_resource_that_carries_its_whole_entry_has_no_tag() {
        let mut body = Object::default();
        mark(
            &mut body,
            &[Warning::new(
                Loss::Absent {
                    reason: String::from("unknown"),
                },
                Location::default().with_fhir("Procedure.performed"),
            )],
        );
        assert!(!is_marked(&body));
    }

    #[test]
    fn a_value_no_code_says_is_quoted_once_in_a_note() {
        let said = extension(
            RECORDED,
            "valueCodeableConcept",
            Value::Object(object([("text", Value::String(String::from("Severe")))])),
        );
        let mut body = object([(
            "_criticality",
            Value::Object(object([("extension", Value::Array(vec![said]))])),
        )]);
        for _ in 0..2 {
            quote(&mut body, "AllergyIntolerance");
        }
        assert_eq!(
            Some("criticality in the record: Severe"),
            at(&body, &["note", "0", "text"]).and_then(Value::as_str)
        );
        assert_eq!(None, at(&body, &["note", "1"]));
    }
}
