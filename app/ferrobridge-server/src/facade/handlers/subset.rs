// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The word on a resource that the record holds more than it does.
//!
//! R4 has a mark for "a resource that only contains a subset of the data":
//! the tag `SUBSETTED` (<https://hl7.org/fhir/R4/http.html#summary>), which a
//! client keeps with the resource. R4 asks for it under `_summary` and
//! `_elements`. A resource carries it here when the run left an element of its
//! entry unread, or dropped an occurrence, that tells of the patient, and when a draft stands over the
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

/// What stands between the name of an element and its value in a quote of the
/// record ([`fhirconnect::engine::library::quoted`]).
const QUOTED: &str = " in the record: ";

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
        .filter(|path| !tells_of_the_method(path))
        .map(|path| extension(NOT_CARRIED, "valueString", Value::String(path.to_owned())))
        .collect();
    if !missing.is_empty() {
        tag(body, missing);
    }
}

/// Whether the element at the openEHR `path` tells how an entry came about, and
/// nothing of the patient.
///
/// openEHR RM 1.1.0 EHR IM, `CARE_ENTRY.protocol`: how the information of an
/// entry was arrived at, such as the day it was last looked at, which almost
/// every entry holds. That of an `INSTRUCTION` is how to carry the order out, and
/// that of an `OBSERVATION` how the result was measured, such as at the bedside
/// (CKM `laboratory_test_result.v1` `at0111`, `at0121`), so both count.
fn tells_of_the_method(path: &str) -> bool {
    path.contains("/protocol[")
        && !["[openEHR-EHR-INSTRUCTION.", "[openEHR-EHR-OBSERVATION."]
            .iter()
            .any(|entry| path.contains(entry))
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
        .map(|(element, words)| format!("{element}{QUOTED}{words}"))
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
    let texts: Vec<String> = notes
        .iter()
        .map(|note| String::from(note.get("text").and_then(Value::as_str).unwrap_or_default()))
        .collect();
    let mut position = 0_usize;
    notes.retain(|_| {
        let at = position;
        position = position.saturating_add(1);
        !is_said_again(&texts, at)
    });
    if !notes.is_empty() {
        body.insert(String::from("note"), Value::Array(notes));
    }
}

/// What the mappings quote under a name that is no element of the resource
/// ([`fhirconnect::engine::library::quoted`]).
const QUOTED_NAMES: [&str; 2] = ["diagnostic certainty", "diagnostic status"];

/// Takes the quotes of the record out of the `note` of `body`, which a client
/// read here and sends back: the record holds what they say in a place of its
/// own, and a stored quote would stand when that changes.
///
/// A line is a quote when it opens with the name of an element of the resource,
/// or with one of [`QUOTED_NAMES`], as [`quote`] writes it. Every other line of a
/// note stays.
pub(crate) fn unquote(body: &mut Object, resource_type: &str) {
    let Some(schema) = SCHEMAS.type_named(resource_type) else {
        return;
    };
    let is_quote = |line: &str| {
        line.split_once(QUOTED)
            .is_some_and(|(name, _)| QUOTED_NAMES.contains(&name) || schema.member(name).is_some())
    };
    let Some(notes) = body.get("note").and_then(Value::as_array) else {
        return;
    };
    let text_of = |note: &Value| note.get("text").and_then(Value::as_str).map(str::to_owned);
    let quotes = |note: &Value| text_of(note).is_some_and(|text| text.lines().any(is_quote));
    if !notes.iter().any(quotes) {
        return;
    }
    let mut kept = Vec::new();
    for note in notes {
        let (Value::Object(members), Some(text)) = (note, text_of(note)) else {
            kept.push(note.clone());
            continue;
        };
        if !text.lines().any(is_quote) {
            kept.push(note.clone());
            continue;
        }
        let own: Vec<&str> = text.lines().filter(|line| !is_quote(line)).collect();
        if own.iter().any(|line| !line.trim().is_empty()) {
            let mut members = members.clone();
            members.insert(String::from("text"), Value::String(own.join("\n")));
            kept.push(Value::Object(members));
        }
    }
    if kept.is_empty() {
        body.remove("note");
    } else {
        body.insert(String::from("note"), Value::Array(kept));
    }
}

/// Whether the note at `position` of `texts` is a quote of the record that is a
/// line of an earlier one: a client that sends a resource back sends its quotes,
/// and the record then holds them as a comment.
fn is_said_again(texts: &[String], position: usize) -> bool {
    let Some(quote) = texts.get(position).filter(|text| text.contains(QUOTED)) else {
        return false;
    };
    texts
        .iter()
        .take(position)
        .any(|earlier| earlier.lines().any(|line| line == quote))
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
    use super::{RECORDED, extension, is_marked, mark, mark_later_draft, object, quote, unquote};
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
    fn the_method_of_an_entry_says_nothing_of_the_patient_but_that_of_an_order_does() {
        // CKM adverse_reaction_risk.v2 at0062 is "Last updated".
        for (path, marked) in [
            (
                "/content[openEHR-EHR-EVALUATION.adverse_reaction_risk.v2]/protocol[at0042]/items[at0062]",
                false,
            ),
            (
                "/content[openEHR-EHR-EVALUATION.adverse_reaction_risk.v2]/data[at0001]/items[at0120]",
                true,
            ),
            (
                "/content[openEHR-EHR-INSTRUCTION.medication_order.v3]/protocol[at0005]/items[at0004]",
                true,
            ),
            // A result measured at the bedside, whose method was left out.
            (
                "/content[openEHR-EHR-OBSERVATION.laboratory_test_result.v1]/protocol[at0004]/items[at0111]",
                true,
            ),
        ] {
            let mut body = Object::default();
            mark(&mut body, &[unread(path)]);
            assert_eq!(marked, is_marked(&body), "{path}");
        }
    }

    #[test]
    fn a_quote_that_came_back_as_a_comment_stands_once() {
        const QUOTE: &str = "verificationStatus in the record: Refuted";
        let note = |text: &str| Value::Object(object([("text", Value::String(text.to_owned()))]));
        let comment = format!("A synthetic remark\n{QUOTE}");
        let mut body = object([("note", Value::Array(vec![note(&comment), note(QUOTE)]))]);
        quote(&mut body, "AllergyIntolerance");
        assert_eq!(
            Some(comment.as_str()),
            at(&body, &["note", "0", "text"]).and_then(Value::as_str)
        );
        assert_eq!(None, at(&body, &["note", "1"]));
    }

    #[test]
    fn a_quote_that_comes_back_is_taken_out_and_what_a_person_wrote_stays() {
        let note = |text: &str| Value::Object(object([("text", Value::String(text.to_owned()))]));
        let mut body = object([(
            "note",
            Value::Array(vec![
                note("verificationStatus in the record: Refuted"),
                note("A synthetic remark\nclinicalStatus in the record: Unsure"),
                note("Nothing of this is in the record: ask again"),
            ]),
        )]);
        unquote(&mut body, "AllergyIntolerance");
        let text = |place: &str| at(&body, &["note", place, "text"]).and_then(Value::as_str);
        assert_eq!(Some("A synthetic remark"), text("0"));
        assert_eq!(
            Some("Nothing of this is in the record: ask again"),
            text("1")
        );
        assert_eq!(None, text("2"));
    }

    #[test]
    fn a_quote_the_bridge_adds_leaves_no_note_when_it_comes_back() {
        let said = extension(
            RECORDED,
            "valueCodeableConcept",
            Value::Object(object([("text", Value::String(String::from("Severe")))])),
        );
        let mut body = object([(
            "_criticality",
            Value::Object(object([("extension", Value::Array(vec![said]))])),
        )]);
        quote(&mut body, "AllergyIntolerance");
        assert!(at(&body, &["note", "0"]).is_some());
        unquote(&mut body, "AllergyIntolerance");
        assert_eq!(None, at(&body, &["note"]));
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
