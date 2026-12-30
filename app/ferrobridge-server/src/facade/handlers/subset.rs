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
//! openEHR path or its name and never by value. No specification governs this use of the
//! tag: our own design.
//!
//! A value of an element that takes a code of FHIR alone stands in the
//! extension [`RECORDED`] when no code says the same. An application may ignore
//! an extension it does not know, so a resource with a `note` quotes it there.
//!
//! Few applications show a tag either, and a resource that is sent to another server has none. So
//! an element whose value FHIR has no form for is told in a `note` too, by the name of the
//! element ([`tell_left`]).

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhir_types::schema::Kind;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::engine::traverse::groups::HAS_MEMBER;
use openehr_mapping_core::composition::unstated::SETTING;

use super::laboratory_group::Place;
use super::laboratory_group::read_in;
use super::updated;
use crate::hl7v2::correction::sentence::is_said;

/// The code system of the tag.
const SYSTEM: &str = "http://terminology.hl7.org/CodeSystem/v3-ObservationValue";

/// The code of the tag.
const SUBSETTED: &str = "SUBSETTED";

/// The extension that names one element the resource does not carry.
const NOT_CARRIED: &str = "https://ferrobridge.eu/fhir/StructureDefinition/not-carried";

/// The extension that says where what [`NOT_CARRIED`] names is read.
const CARRIED_IN: &str = "https://ferrobridge.eu/fhir/StructureDefinition/carried-in";

/// The extension that says that a draft stands over the version.
const LATER_DRAFT: &str = "https://ferrobridge.eu/fhir/StructureDefinition/later-draft";

/// The extension that holds what the record says when no code of FHIR does.
pub(crate) const RECORDED: &str = "https://ferrobridge.eu/fhir/StructureDefinition/recorded-value";

/// What stands between the name of an element and its value in a quote of the
/// record ([`fhirconnect::engine::library::quoted`]).
pub(crate) const QUOTED: &str = " in the record: ";

/// How the note begins that a laboratory result given alone has of the results that
/// belong to it. A resource that comes back is known to hold it by these words.
const BELONGING: &str = "Susceptibility or other results belong to this one.";

/// What stands before and after the name of an element in the note of [`tell_left`]. A resource that
/// comes back is known to hold the note by these words.
const LEFT: (&str, &str) = (
    "The record holds a value for ",
    " that FHIR R4 has no form for here. Read it in the openEHR record.",
);

/// The note of a resource that leaves out the setting of care which its record states
/// ([`tell_left`]). A resource that comes back is known to hold the note by these words.
const SETTING_LEFT: &str = "The record states the setting of care at /context/setting, which this resource does not carry. Read it in the openEHR record.";

/// Tells in a `note` of `body` each element of it that `losses` say the record holds a value for and
/// FHIR has no form for.
///
/// The value of a result has a `dataAbsentReason` in its place, which says the same.
pub(super) fn tell_left(body: &mut Object, resource_type: &str, losses: &[Warning]) {
    let elements: BTreeSet<&str> = losses
        .iter()
        .filter(|warning| matches!(*warning.loss(), Loss::Unread { .. }))
        .filter_map(|warning| {
            let element = warning.location().fhir()?.strip_prefix(resource_type)?;
            element.strip_prefix('.')
        })
        .filter(|element| !element.contains('.'))
        .filter(|element| !(resource_type == "Observation" && *element == "value"))
        .collect();
    let is_setting = |warning: &Warning| warning.location().openehr() == Some(SETTING);
    if losses.iter().any(is_setting) && has_note(resource_type) {
        add_note(body, SETTING_LEFT.to_owned());
    }
    let (before, after) = LEFT;
    for element in elements {
        add_note(body, format!("{before}{}{after}", in_words(element)));
    }
}

/// Returns the name of an element as words: `body site` for `bodySite`.
pub(super) fn in_words(element: &str) -> String {
    let mut words = String::new();
    for letter in element.chars() {
        if letter.is_ascii_uppercase() {
            words.push(' ');
        }
        words.push(letter.to_ascii_lowercase());
    }
    words
}

/// Whether `line` is one that [`tell_left`] writes.
fn tells_left(line: &str) -> bool {
    let (before, after) = LEFT;
    line == SETTING_LEFT || (line.starts_with(before) && line.ends_with(after))
}

/// Adds a note of `text` to `body`.
fn add_note(body: &mut Object, text: String) {
    let notes = body.get("note").and_then(Value::as_array);
    let mut notes = notes.unwrap_or_default().to_vec();
    notes.push(Value::Object(object([("text", Value::String(text))])));
    body.insert(String::from("note"), Value::Array(notes));
}

/// Tags `body` when `losses` say that the record holds more of its entry than
/// it carries.
pub(super) fn mark(body: &mut Object, losses: &[Warning]) {
    let missing: Vec<Value> = losses
        .iter()
        .filter(|warning| {
            matches!(
                *warning.loss(),
                Loss::Unread { .. } | Loss::LastOfMany { .. } | Loss::EarlierTemplate { .. }
            )
        })
        .filter_map(|warning| {
            let location = warning.location();
            let path = location.openehr().or_else(|| location.fhir())?;
            // An element of the resource that has no value is told, wherever that value stands.
            let is_of_an_element =
                location.fhir().is_some() && matches!(*warning.loss(), Loss::Unread { .. });
            (is_of_an_element || !tells_of_the_method(path)).then_some(path)
        })
        .map(|path| extension(NOT_CARRIED, "valueString", Value::String(path.to_owned())))
        .collect();
    if !missing.is_empty() {
        tag(body, missing);
    }
}

/// Tags `body` with `uncarried`, what the record holds of the laboratory results it
/// belongs with ([`fhirconnect::engine::traverse::groups::Standing::uncarried`]), and
/// with the `place` that gives them together, where that is known: a reference to the
/// report, or how to read them where no read gives one.
///
/// Few applications show a tag, so a result that others belong to, such as an
/// organism, says it in a `note` too ([`without_belonging`]).
pub(super) fn mark_beside(body: &mut Object, uncarried: &str, place: Option<&Place>) {
    let mut told = vec![extension(
        NOT_CARRIED,
        "valueString",
        Value::String(uncarried.to_owned()),
    )];
    told.extend(place.map(|place| match place {
        Place::Report(report) => {
            let reference = object([("reference", Value::String(report.clone()))]);
            extension(CARRIED_IN, "valueReference", Value::Object(reference))
        }
        Place::Unread { .. } | Place::Record(_) => {
            let words = read_in(&BTreeSet::from([place.clone()]));
            extension(CARRIED_IN, "valueString", Value::String(words))
        }
    }));
    tag(body, told);
    if uncarried == HAS_MEMBER {
        let text = place.map_or_else(
            || BELONGING.to_owned(),
            |place| format!("{BELONGING} Read them in {}.", place.readable()),
        );
        add_note(body, text);
    }
}

/// Returns `document` without the notes of [`tell_left`], of [`mark_beside`], of an update
/// ([`updated::tell`]) and of a value in dispute in it, in a resource it contains or in one of its
/// entries, `None` when it has none: they are nobody's comment, and what they speak of may be gone
/// when they come back.
pub(crate) fn without_belonging(document: &Value) -> Option<Value> {
    let body = document.as_object()?;
    let is_result = body.get("resourceType").and_then(Value::as_str) == Some("Observation");
    let lists = [
        ("contained", each(body.get("contained"), without_belonging)),
        ("entry", each(body.get("entry"), entry_without_belonging)),
        (
            "note",
            body.get("note")
                .and_then(|notes| own_notes(notes, is_result)),
        ),
    ];
    if lists.iter().all(|(_, list)| list.is_none()) {
        return None;
    }
    let mut body = body.clone();
    for (name, list) in lists {
        match list {
            Some(list) if list.is_empty() => {
                body.remove(name);
            }
            Some(list) => {
                body.insert(String::from(name), Value::Array(list));
            }
            None => {}
        }
    }
    Some(Value::Object(body))
}

/// Returns the entry `entry` of a Bundle with its resource [`without_belonging`].
fn entry_without_belonging(entry: &Value) -> Option<Value> {
    let resource = without_belonging(entry.get("resource")?)?;
    let mut members = entry.as_object()?.clone();
    members.insert(String::from("resource"), resource);
    Some(Value::Object(members))
}

/// Returns the items of `list` with those that `change` returns another one for,
/// `None` when it does so for none.
fn each(list: Option<&Value>, change: fn(&Value) -> Option<Value>) -> Option<Vec<Value>> {
    let items = list?.as_array()?;
    let changed: Vec<Option<Value>> = items.iter().map(change).collect();
    changed.iter().any(Option::is_some).then(|| {
        changed
            .into_iter()
            .zip(items)
            .map(|(changed, item)| changed.unwrap_or_else(|| item.clone()))
            .collect()
    })
}

/// Returns `notes` without the lines of [`tell_left`] and of an update ([`updated::is_own`]) and,
/// where they are those of a result, the lines that begin with [`BELONGING`] or say that a value is
/// in dispute ([`is_said`]), `None` when it has none.
fn own_notes(notes: &Value, is_result: bool) -> Option<Vec<Value>> {
    let notes = notes.as_array()?;
    let text_of = |note: &Value| note.get("text").and_then(Value::as_str).map(str::to_owned);
    let own = |text: &str| -> Vec<String> {
        let is_ours = |line: &&str| {
            tells_left(line)
                || updated::is_own(line)
                || (is_result && (line.starts_with(BELONGING) || is_said(line)))
        };
        let lines = text.lines().filter(|line| !is_ours(line));
        lines.map(str::to_owned).collect()
    };
    let mut kept = Vec::new();
    let mut is_changed = false;
    for note in notes {
        let text = text_of(note).unwrap_or_default();
        let lines = own(&text);
        if lines.len() == text.lines().count() {
            kept.push(note.clone());
            continue;
        }
        is_changed = true;
        if lines.iter().any(|line| !line.trim().is_empty())
            && let Some(members) = note.as_object()
        {
            let mut members = members.clone();
            members.insert(String::from("text"), Value::String(lines.join("\n")));
            kept.push(Value::Object(members));
        }
    }
    is_changed.then_some(kept)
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

/// Whether a resource of the type `resource_type` has a `note`.
pub(super) fn has_note(resource_type: &str) -> bool {
    SCHEMAS
        .type_named(resource_type)
        .and_then(|schema| schema.member("note"))
        .is_some_and(|member| matches!(member.kind, Kind::Complex("Annotation")))
}

/// Quotes in the `note` of `body` each value of the record that stands in the
/// extension [`RECORDED`] of one of its elements, once.
pub(crate) fn quote(body: &mut Object, resource_type: &str) {
    if !has_note(resource_type) {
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
            .any(|text| holds(text, &line));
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
        .any(|earlier| holds(earlier, quote))
}

/// Whether `text` holds the lines of `quote`, one after another.
fn holds(text: &str, quote: &str) -> bool {
    let (lines, quote): (Vec<&str>, Vec<&str>) = (text.lines().collect(), quote.lines().collect());
    !quote.is_empty()
        && lines
            .windows(quote.len())
            .any(|held| held == quote.as_slice())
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
pub(super) fn object<const N: usize>(members: [(&str, Value); N]) -> Object {
    members
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        HAS_MEMBER, RECORDED, extension, is_marked, mark, mark_beside, mark_later_draft, object,
        quote, tell_left, without_belonging,
    };
    use crate::facade::handlers::laboratory_group::Place;
    use fhir_types::codec::{Object, Value};
    use fhirconnect::engine::outcome::{Location, Loss, Warning};

    /// An `Observation` with a note for each of `texts`.
    fn result(texts: &[&str]) -> Object {
        let note =
            |text: &&str| Value::Object(object([("text", Value::String(String::from(*text)))]));
        let mut body = object([("resourceType", Value::String(String::from("Observation")))]);
        if !texts.is_empty() {
            body.insert(
                String::from("note"),
                Value::Array(texts.iter().map(note).collect()),
            );
        }
        body
    }

    #[test]
    fn a_result_that_others_belong_to_says_so_in_words_that_do_not_come_back_as_a_comment() {
        let place = Place::Report(String::from("DiagnosticReport/r"));
        for texts in [&[][..], &["A synthetic remark"][..]] {
            let mut body = result(texts);
            mark_beside(&mut body, HAS_MEMBER, Some(&place));
            let last = texts.len().to_string();
            assert_eq!(
                Some(
                    "Susceptibility or other results belong to this one. Read them in DiagnosticReport/r."
                ),
                at(&body, &["note", &last, "text"]).and_then(Value::as_str)
            );
            assert_eq!(
                Some("DiagnosticReport/r"),
                at(
                    &body,
                    &[
                        "meta",
                        "tag",
                        "0",
                        "extension",
                        "1",
                        "valueReference",
                        "reference"
                    ]
                )
                .and_then(Value::as_str)
            );
            let own = result(texts).get("note").cloned();
            let sent = Value::Object(body);
            let back = without_belonging(&sent).expect("the note is taken out");
            assert_eq!(own.as_ref(), back.get("note"));
            let report = Value::Object(object([("contained", Value::Array(vec![sent]))]));
            let entry = Value::Object(object([("resource", report)]));
            let bundle = Value::Object(object([("entry", Value::Array(vec![entry]))]));
            let back = without_belonging(&bundle).expect("the note is taken out");
            assert_eq!(
                own.as_ref(),
                back.as_object().and_then(|back| at(
                    back,
                    &["entry", "0", "resource", "contained", "0", "note"]
                ))
            );
        }
    }

    #[test]
    fn a_sentence_on_a_dispute_does_not_come_back_as_a_comment() {
        let sentence = "FerroBRIDGE: the laboratory sent something else about INR, and it was not stored. What this report says of it may not hold. Ask the laboratory.";
        let sent = Value::Object(result(&["A synthetic remark", sentence]));
        let back = without_belonging(&sent).expect("the sentence is taken out");
        let own = result(&["A synthetic remark"]);
        assert_eq!(own.get("note"), back.get("note"));
    }

    #[test]
    fn a_note_a_person_wrote_stays_beside_the_words_of_the_bridge() {
        let words = "Susceptibility or other results belong to this one. Read them in X.";
        let mixed = format!("A synthetic remark\n{words}");
        let sent = Value::Object(result(&[&mixed, words, "Another remark"]));
        let back = without_belonging(&sent).expect("the words are taken out");
        let own = result(&["A synthetic remark", "Another remark"]);
        assert_eq!(own.get("note"), back.get("note"));
        assert_eq!(None, without_belonging(&Value::Object(own)));
    }

    /// A value for `element` that FHIR has no form for, held at `path`.
    fn left(path: &str, element: &str) -> Warning {
        let (loss, location) = unread(path).into_parts();
        Warning::new(loss, location.with_fhir(element))
    }

    #[test]
    fn an_element_that_is_left_out_is_told_in_a_note_that_does_not_come_back() {
        let losses = [
            left("/data[at0001]/items[at0012]", "Condition.bodySite"),
            // One of another resource, a part of one, and one that no row reads.
            left("/data[at0001]/items[at0013]", "Observation.value"),
            left("/data[at0001]/items[at0014]", "Condition.stage.type"),
            unread("/data[at0001]/items[at0120]"),
        ];
        let words = "The record holds a value for body site that FHIR R4 has no form for here. Read it in the openEHR record.";
        let mut body = result(&["A synthetic remark"]);
        body.insert(
            String::from("resourceType"),
            Value::String(String::from("Condition")),
        );
        let own = body.get("note").cloned();
        tell_left(&mut body, "Condition", &losses);
        assert_eq!(
            Some(words),
            at(&body, &["note", "1", "text"]).and_then(Value::as_str)
        );
        assert_eq!(None, at(&body, &["note", "2"]));
        assert!(!is_marked(&body), "a strict endpoint takes it");
        let back = without_belonging(&Value::Object(body)).expect("the note is taken out");
        assert_eq!(own.as_ref(), back.get("note"));
    }

    #[test]
    fn a_result_with_a_reason_in_the_place_of_its_value_has_no_note_beside_it() {
        let mut body = result(&[]);
        let losses = [left("/data[at0001]/items[at0001]", "Observation.value")];
        tell_left(&mut body, "Observation", &losses);
        assert_eq!(None, body.get("note"));
    }

    #[test]
    fn a_note_of_a_diagnosis_that_reads_like_one_of_a_result_stays() {
        let mut body = result(&["Susceptibility or other results belong to this one."]);
        body.insert(
            String::from("resourceType"),
            Value::String(String::from("Condition")),
        );
        assert_eq!(None, without_belonging(&Value::Object(body)));
    }

    #[test]
    fn only_a_result_that_others_belong_to_has_the_note() {
        let mut body = result(&[]);
        mark_beside(&mut body, "synthetic words", None);
        assert!(is_marked(&body));
        assert_eq!(None, body.get("note"));
    }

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
    fn a_value_left_out_of_an_element_is_named_though_it_tells_of_the_method() {
        let path = "/content[openEHR-EHR-EVALUATION.synthetic.v1]/protocol[at0002]/items[at0003]";
        let mut body = Object::default();
        mark(&mut body, &[unread(path)]);
        assert!(!is_marked(&body));
        let last = Loss::LastOfMany {
            path: String::from("Condition.recordedDate"),
            dropped: 1,
        };
        let location = Location::default().with_openehr(path);
        let last = Warning::new(last, location.with_fhir("Condition.recordedDate"));
        mark(&mut body, &[last]);
        assert!(!is_marked(&body), "one value of the method was given");
        mark(&mut body, &[left(path, "Condition.recordedDate")]);
        assert!(is_marked(&body));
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
