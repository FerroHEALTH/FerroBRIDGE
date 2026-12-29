// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whom an entry of a record is about.
//!
//! `ENTRY.subject` is the "Id of human subject of this `ENTRY`", for example
//! the patient, an organ donor or a foetus (openEHR RM 1.1.0 EHR IM, the
//! `ENTRY` class). A record of one person therefore holds statements about
//! others, and a reader that asks whose statement it is asks here, so every
//! language and every face draws the line at one place.

#![expect(
    clippy::disallowed_types,
    reason = "a composition of any template is read as canonical JSON, which no one model types"
)]

use openehr_rm::v1_2::model;
use serde_json::Value;

/// The identifier of the openEHR terminology.
pub const OPENEHR: &str = "openehr";

/// The code of the relationship "self" in the openEHR terminology group
/// "subject relationship".
pub const SELF_RELATIONSHIP: &str = "0";

/// The class every entry class inherits from, the one with a `subject`.
pub const ENTRY: &str = "ENTRY";

/// Whom one entry is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// The person the record is of.
    Patient,
    /// Somebody else, such as a mother, an unborn child or a donor.
    Another,
}

/// An entry that does not say whom it is about.
///
/// `ENTRY.subject` is mandatory (openEHR RM 1.1.0 EHR IM, the `ENTRY` class),
/// so such an entry is no valid one, and nobody may take it for the patient's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the entry names no subject, which every openEHR ENTRY has")]
pub struct NoSubject;

/// Returns whom `entry`, the canonical JSON of an `ENTRY`, is about.
///
/// A `PARTY_SELF` is the patient, and so is a `PARTY_RELATED` whose
/// relationship is 0, "self". Any other party is somebody else, whatever its
/// `external_ref` names.
///
/// # Errors
///
/// Returns [`NoSubject`] when the entry has no `subject` of a class.
pub fn of_entry(entry: &Value) -> Result<Subject, NoSubject> {
    let subject = entry.get("subject").ok_or(NoSubject)?;
    let class = subject
        .get("_type")
        .and_then(Value::as_str)
        .ok_or(NoSubject)?;
    let own = match class {
        "PARTY_SELF" => true,
        "PARTY_RELATED" => is_self(subject),
        _ => false,
    };
    Ok(if own {
        Subject::Patient
    } else {
        Subject::Another
    })
}

/// Returns whether the relationship of the `PARTY_RELATED` `subject` is
/// "self".
fn is_self(subject: &Value) -> bool {
    let text = |pointer: &str| subject.pointer(pointer).and_then(Value::as_str);
    text("/relationship/defining_code/code_string") == Some(SELF_RELATIONSHIP)
        && text("/relationship/defining_code/terminology_id/value") == Some(OPENEHR)
}

/// Returns every entry of `composition` in document order: its `content` and
/// the items of each `SECTION`, at any depth.
#[must_use]
pub fn entries(composition: &Value) -> Vec<&Value> {
    (located_entries(composition).into_iter())
        .map(|(_, entry)| entry)
        .collect()
}

/// Returns every entry of `composition` as [`entries`] does, each behind its JSON pointer
/// (RFC 6901).
#[must_use]
pub fn located_entries(composition: &Value) -> Vec<(String, &Value)> {
    fn walk<'a>(items: Option<&'a Value>, at: &str, found: &mut Vec<(String, &'a Value)>) {
        let items = items.and_then(Value::as_array).into_iter().flatten();
        for (place, item) in items.enumerate() {
            let pointer = format!("{at}/{place}");
            let class = item.get("_type").and_then(Value::as_str);
            if class.is_some_and(|class| model::is_a(class, ENTRY)) {
                found.push((pointer, item));
            } else {
                walk(item.get("items"), &format!("{pointer}/items"), found);
            }
        }
    }
    let mut found = Vec::new();
    walk(composition.get("content"), "/content", &mut found);
    found
}

#[cfg(test)]
mod tests {
    use super::{NoSubject, Subject, entries, of_entry};
    use serde_json::{Value, json};

    /// An entry about `subject`.
    fn about(subject: &Value) -> Value {
        json!({"_type": "EVALUATION", "subject": subject})
    }

    /// A `PARTY_RELATED` of the relationship `code` of `terminology`.
    fn related(code: &str, terminology: &str) -> Value {
        json!({"_type": "PARTY_RELATED", "relationship": {
            "_type": "DV_CODED_TEXT", "value": "a relationship",
            "defining_code": {"terminology_id": {"value": terminology}, "code_string": code}}})
    }

    #[test]
    fn the_patient_is_a_party_self_or_one_related_as_self() {
        for own in [
            json!({"_type": "PARTY_SELF"}),
            json!({"_type": "PARTY_SELF", "external_ref": {"type": "PERSON"}}),
            related("0", "openehr"),
        ] {
            assert_eq!(Ok(Subject::Patient), of_entry(&about(&own)), "{own}");
        }
    }

    #[test]
    fn a_relative_a_child_and_a_donor_are_somebody_else() {
        for other in [
            related("10", "openehr"),
            related("0", "local"),
            json!({"_type": "PARTY_RELATED", "relationship": {"_type": "DV_TEXT", "value": "self"}}),
            json!({"_type": "PARTY_IDENTIFIED", "name": "A donor"}),
        ] {
            assert_eq!(Ok(Subject::Another), of_entry(&about(&other)), "{other}");
        }
    }

    #[test]
    fn an_entry_without_a_subject_is_nobodys() {
        assert_eq!(Err(NoSubject), of_entry(&json!({"_type": "EVALUATION"})));
        assert_eq!(Err(NoSubject), of_entry(&about(&json!({}))));
    }

    #[test]
    fn the_entries_of_a_composition_come_from_every_section() {
        let entry = |name: &str| json!({"_type": "EVALUATION", "name": {"value": name}});
        let composition = json!({"_type": "COMPOSITION", "content": [
            entry("first"),
            {"_type": "SECTION", "items": [
                {"_type": "SECTION", "items": [entry("second")]}, entry("third")]}]});
        let names: Vec<&str> = entries(&composition)
            .into_iter()
            .filter_map(|entry| entry.pointer("/name/value").and_then(Value::as_str))
            .collect();
        assert_eq!(vec!["first", "second", "third"], names);
    }
}
