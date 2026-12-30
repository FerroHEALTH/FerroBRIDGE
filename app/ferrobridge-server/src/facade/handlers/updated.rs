// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an update took out of the record or left standing in it, in a `note` of its answer.
//!
//! R4 names two answers of a write that has a body: the resource, and with
//! `Prefer: return=OperationOutcome` "hints and warnings about the operation"
//! (<https://hl7.org/fhir/R4/http.html#return>). A client that asks for nothing gets the resource,
//! so what a clinician has to know stands in that one: the number of an order that went, or a value
//! that no read shows and that still stands. No read has the note, and it is no comment when it comes
//! back ([`is_own`]): it says who wrote it and of which moment it is, since a client can keep it. A
//! resource without a `note` says it in the `OperationOutcome` alone. No
//! specification governs the note: our own design.

use std::collections::BTreeSet;

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;

use super::subset::has_note;
use super::subset::in_words;
use super::subset::mark;
use super::subset::object;
use crate::facade::ingest::ingested::is_day_of_update;

/// What stands before and after the names of what went.
const GONE: (&str, &str) = (
    "FerroBRIDGE: this update took out of the record: ",
    ". The version before it still holds what went.",
);

/// What stands before and after the names of what stays.
const HELD: (&str, &str) = (
    "FerroBRIDGE: the record still holds beside this update: ",
    ". A read does not show it, or shows it in words alone, so check in the openEHR record that it is still true.",
);

/// What stands before and after the names of what was sent back with something else.
const OLD: (&str, &str) = (
    "FerroBRIDGE: this update names something else than before, and brings back what belonged to the one before: ",
    ". Check that it belongs to what is named now.",
);

/// Returns the name `about` of what a loss is of, and that of an element in words.
fn named(about: &str) -> String {
    let is_element = about.starts_with(|first: char| first.is_ascii_lowercase());
    if is_element && !about.contains(' ') {
        in_words(about)
    } else {
        about.to_owned()
    }
}

/// Tells in a `note` of `body`, the answer to an update of the moment `stored` that took `losses`, what went out of the
/// record, what stays in it unseen and what is stored again for another thing, by name and never by
/// value. What the template of the record has no place for is named in the tag of `body`, which
/// every resource can have.
pub(super) fn tell(body: &mut Object, resource_type: &str, losses: &[Warning], stored: &str) {
    let left_out = |warning: &&Warning| matches!(warning.loss(), Loss::EarlierTemplate { .. });
    let left_out: Vec<Warning> = losses.iter().filter(left_out).cloned().collect();
    mark(body, &left_out);
    if !has_note(resource_type) {
        return;
    }
    let losses = losses.iter().filter(|warning| !is_day_of_update(warning));
    let (mut gone, mut held, mut old) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for loss in losses.map(Warning::loss) {
        match loss {
            Loss::StillHeld { about } => held.extend([named(about)]),
            Loss::OfAnother { about } => old.extend([named(about)]),
            _ => gone.extend(loss.no_longer_held().map(named)),
        }
    }
    let notes = body.get("note").and_then(Value::as_array);
    let mut notes = notes.unwrap_or_default().to_vec();
    for (names, (before, after)) in [(gone, GONE), (held, HELD), (old, OLD)] {
        if names.is_empty() {
            continue;
        }
        let names = Vec::from_iter(names).join(", ");
        let text = Value::String(format!("{before}{names}{after}"));
        let time = Value::String(stored.to_owned());
        notes.push(Value::Object(object([("time", time), ("text", text)])));
    }
    if !notes.is_empty() {
        body.insert(String::from("note"), Value::Array(notes));
    }
}

/// Whether `line` is one that [`tell`] writes.
pub(super) fn is_own(line: &str) -> bool {
    [GONE, HELD, OLD]
        .iter()
        .any(|(before, after)| line.starts_with(before) && line.ends_with(after))
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Object;
    use fhir_types::codec::Value;
    use fhirconnect::engine::outcome::{Location, Loss, Warning};

    use super::super::subset::without_belonging;
    use super::tell;

    /// The moment the update of these cases was stored.
    const STORED: &str = "2026-12-29T08:00:00Z";

    /// Returns the texts of the notes of `body`.
    fn notes(body: &Object) -> Vec<String> {
        let notes = body.get("note").and_then(Value::as_array);
        let texts = notes
            .into_iter()
            .flatten()
            .filter_map(|note| note.get("text"));
        texts.filter_map(Value::as_str).map(str::to_owned).collect()
    }

    /// Returns the losses of an update: one a read showed, one it did not, the day of the last
    /// update and one that stays.
    fn losses() -> Vec<Warning> {
        let entry = "/content[openEHR-EHR-EVALUATION.adverse_reaction_risk.v2]";
        let day = format!("{entry}/protocol[at0042]/items[at0062]");
        let at = Location::default;
        vec![
            Warning::new(
                Loss::LeftOut {
                    about: String::from("number of the order"),
                },
                at(),
            ),
            Warning::new(
                Loss::Unseen {
                    about: String::from("dosage justification"),
                },
                at(),
            ),
            Warning::new(
                Loss::Unseen {
                    about: String::from("last updated"),
                },
                at().with_openehr(day),
            ),
            Warning::new(
                Loss::LeftOut {
                    about: String::from("clinicalStatus"),
                },
                at(),
            ),
            Warning::new(
                Loss::OfAnother {
                    about: String::from("number of the order"),
                },
                at(),
            ),
            Warning::new(
                Loss::StillHeld {
                    about: String::from("clinician guidance"),
                },
                at(),
            ),
            Warning::new(Loss::NotStored, at()),
        ]
    }

    #[test]
    fn what_went_and_what_stays_is_told_by_name() {
        let mut body = Object::new();
        tell(&mut body, "MedicationStatement", &losses(), STORED);
        assert_eq!(
            vec![
                "FerroBRIDGE: this update took out of the record: clinical status, dosage justification, number of the order. The version before it still holds what went.",
                "FerroBRIDGE: the record still holds beside this update: clinician guidance. A read does not show it, or shows it in words alone, so check in the openEHR record that it is still true.",
                "FerroBRIDGE: this update names something else than before, and brings back what belonged to the one before: number of the order. Check that it belongs to what is named now.",
            ],
            notes(&body)
        );
        let mut report = Object::new();
        tell(&mut report, "DiagnosticReport", &losses(), STORED);
        assert!(notes(&report).is_empty(), "a report has no note");
    }

    #[test]
    fn the_note_says_when_the_update_was_stored() {
        let mut body = Object::new();
        tell(&mut body, "MedicationStatement", &losses(), STORED);
        let notes = body.get("note").and_then(Value::as_array);
        let notes = notes.unwrap_or_default();
        assert_eq!(3, notes.len());
        assert!(
            (notes.iter()).all(|note| note.get("time").and_then(Value::as_str) == Some(STORED))
        );
        let back = without_belonging(&Value::Object(body)).expect("the notes are taken out");
        assert!(back.get("note").is_none(), "{back:?}");
    }

    #[test]
    fn the_note_is_no_comment_when_it_comes_back() {
        let mut body = Object::new();
        tell(&mut body, "MedicationStatement", &losses(), STORED);
        let back = without_belonging(&Value::Object(body)).expect("the notes are taken out");
        assert!(back.get("note").is_none(), "{back:?}");
    }
}
