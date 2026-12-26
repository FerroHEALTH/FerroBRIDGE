// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which rows that ran the other way only left something out.
//!
//! A row with a `unidirectional` marker is declared as skipped on every run
//! the other way ([`SkipReason::Unidirectional`]), whatever the resource says.
//! What a sender is told is what was lost: an element that another row stored,
//! that reads back, or that nobody sent is no loss. No specification governs
//! it: our own design.

use fhir_types::codec::Value;

use super::Missing;
use super::contained;
use crate::engine::arrival::Arrival;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::SkipReason;
use crate::engine::outcome::Warning;

/// Returns the losses among `warnings` of a run that `arrived` names what was
/// stored of: a skipped row is none when another one stored its element.
#[must_use]
pub fn beside(warnings: &[Warning], arrived: &[Arrival]) -> Vec<Warning> {
    warnings
        .iter()
        .filter(|warning| !(one_way(warning) && stored(warning.location(), arrived)))
        .cloned()
        .collect()
}

/// Returns the losses among `warnings` of a run over `document`, `missing`
/// naming every element of it that does not come back.
///
/// A skipped row is one when its element is missing. `missing` does not hold
/// the elements of a resource the run reached outside `document`, so a row of
/// such a resource is judged by `arrived` ([`beside`]).
#[must_use]
pub fn of(
    warnings: &[Warning],
    document: &Value,
    (missing, arrived): (&[Missing], &[Arrival]),
) -> Vec<Warning> {
    warnings
        .iter()
        .filter(|warning| !one_way(warning) || lost(warning.location(), document, missing, arrived))
        .cloned()
        .collect()
}

/// Whether `warning` is a row the direction skipped by its marker.
const fn one_way(warning: &Warning) -> bool {
    matches!(
        *warning.loss(),
        Loss::Skipped {
            reason: SkipReason::Unidirectional,
            ..
        }
    )
}

/// Whether the element at `skipped` is lost.
fn lost(skipped: &Location, document: &Value, missing: &[Missing], arrived: &[Arrival]) -> bool {
    // A row on a whole resource, or on none, names no element that could be lost.
    let Some((kind, below)) = skipped.fhir().and_then(|path| path.split_once('.')) else {
        return false;
    };
    let is = |resource: &Value| {
        let member = |name: &str| resource.get(name).and_then(Value::as_str);
        member("resourceType") == Some(kind)
            && skipped
                .resource()
                .is_none_or(|named| member("id").is_none_or(|id| named == format!("{kind}/{id}")))
    };
    if is(document) {
        return missing
            .iter()
            .filter_map(|missing| missing.path().split_once('.'))
            .any(|(_, path)| holds(path, below));
    }
    let Some(index) = contained(document).iter().position(is) else {
        return !stored(skipped, arrived);
    };
    let step = format!("contained[{index}]");
    missing
        .iter()
        .filter_map(|missing| missing.path().split_once('.')?.1.strip_prefix(&step))
        .any(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix('.')
                    .is_some_and(|path| holds(path, below))
        })
}

/// Whether one of `arrived` stored the element at `skipped`.
fn stored(skipped: &Location, arrived: &[Arrival]) -> bool {
    skipped
        .fhir()
        .filter(|path| path.contains('.'))
        .is_some_and(|path| {
            arrived.iter().map(Arrival::location).any(|location| {
                location.resource() == skipped.resource()
                    && location.fhir().is_some_and(|held| holds(held, path))
            })
        })
}

/// Whether `outer` is the element at `path` or one above it. A step that has no
/// index in one of the two is every entry of its list.
fn holds(outer: &str, path: &str) -> bool {
    let mut steps = path.split('.');
    outer.split('.').all(|outer| {
        steps.next().is_some_and(|step| {
            let name = |step: &str| step.split('[').next() == outer.split('[').next();
            step == outer || (name(step) && (!step.contains('[') || !outer.contains('[')))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::{found, read};
    use super::{holds, of};
    use crate::engine::outcome::{Location, Loss, SkipReason, Warning};

    /// A row that runs out of openEHR only, on the element at `path`.
    fn skipped(path: &str) -> Warning {
        Warning::new(
            Loss::Skipped {
                mapping: String::from("text"),
                reason: SkipReason::Unidirectional,
            },
            Location::default().with_fhir(path),
        )
    }

    /// The paths told of the rows on `rows` when `held` of `sent` arrived.
    fn told(sent: &str, held: &[&str], rows: &[&str]) -> Vec<String> {
        let warnings: Vec<Warning> = rows.iter().map(|path| skipped(path)).collect();
        of(&warnings, &read(sent), (&found(sent, held), &[]))
            .iter()
            .filter_map(|warning| warning.location().fhir().map(String::from))
            .collect()
    }

    /// A prescription with two dosages.
    const TWO: &str = r#"{"resourceType":"MedicationRequest",
        "dosageInstruction":[{"text":"one a day"},{"text":"two a day"}]}"#;

    #[test]
    fn a_dosage_another_row_stored_is_not_told() {
        let rows = [
            "MedicationRequest.dosageInstruction[0].text",
            "MedicationRequest.dosageInstruction[1].text",
        ];
        assert_eq!(Vec::<String>::new(), told(TWO, &rows, &rows));
    }

    #[test]
    fn the_one_dosage_that_is_lost_is_told_in_either_place() {
        let rows = [
            "MedicationRequest.dosageInstruction[0].text",
            "MedicationRequest.dosageInstruction[1].text",
        ];
        assert_eq!([rows[1]].as_slice(), told(TWO, &[rows[0]], &rows));
        assert_eq!([rows[0]].as_slice(), told(TWO, &[rows[1]], &rows));
    }

    #[test]
    fn what_nobody_sent_and_a_whole_resource_are_not_told() {
        let rows = ["MedicationRequest", "MedicationRequest.status"];
        assert_eq!(Vec::<String>::new(), told(TWO, &[], &rows));
    }

    #[test]
    fn a_step_without_an_index_is_every_entry() {
        assert!(holds("Condition.note[0].text", "Condition.note.text"));
        assert!(holds("Condition.note", "Condition.note[1].text"));
        assert!(!holds("Condition.note[0]", "Condition.note[1].text"));
        assert!(!holds("Condition.note.text", "Condition.note"));
        assert!(!holds("Condition.not", "Condition.note"));
    }
}
