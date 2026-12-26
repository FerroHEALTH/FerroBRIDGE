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

/// Returns the losses among `warnings` of a run over `document` that
/// `arrived` names what was stored of: a skipped row is none when another one stored its element.
#[must_use]
pub fn beside(warnings: &[Warning], document: &Value, arrived: &[Arrival]) -> Vec<Warning> {
    warnings
        .iter()
        .filter(|warning| !(one_way(warning) && stored(warning.location(), document, arrived)))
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

/// Whether `warning` tells a loss of `document` when `missing` is told beside
/// it, element by element.
///
/// A place that holds one value, and a row that fills a value one way, say how
/// the element was stored. What was lost by it is in `missing`, so such a
/// warning is a loss only where its whole element is. `missing` holds nothing
/// of a resource the run fetched, so what a place for one value of it dropped is
/// always told.
#[must_use]
pub fn loses(
    warning: &Warning,
    document: &Value,
    (missing, arrived): (&[Missing], &[Arrival]),
) -> bool {
    let location = warning.location();
    match *warning.loss() {
        Loss::LastOfMany { .. } => {
            is_fetched(location, document) || lost(location, document, missing, arrived)
        }
        Loss::OneWayFallback { .. } => lost(location, document, missing, arrived),
        _ => true,
    }
}

/// Whether `location` names an element of a resource that is neither `document`
/// nor contained in it.
fn is_fetched(location: &Location, document: &Value) -> bool {
    let Some(named) = location.resource() else {
        return false;
    };
    !core::iter::once(document)
        .chain(contained(document))
        .any(|held| {
            let member = |name: &str| held.get(name).and_then(Value::as_str);
            named.split_once('/') == member("resourceType").zip(member("id"))
        })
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
    if label_lost(skipped, document, below, arrived) {
        return true;
    }
    if is(skipped, kind, document) {
        return missing
            .iter()
            .filter_map(|missing| missing.path().split_once('.'))
            .any(|(_, path)| holds(path, below));
    }
    let Some(index) = contained(document)
        .iter()
        .position(|held| is(skipped, kind, held))
    else {
        return !stored(skipped, document, arrived);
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

/// Whether `resource` is the one of type `kind` that `skipped` names.
fn is(skipped: &Location, kind: &str, resource: &Value) -> bool {
    let member = |name: &str| resource.get(name).and_then(Value::as_str);
    member("resourceType") == Some(kind)
        && skipped
            .resource()
            .is_none_or(|named| member("id").is_none_or(|id| named == format!("{kind}/{id}")))
}

/// Returns the resource `skipped` names, in `document` or carried by it.
fn named<'a>(skipped: &Location, kind: &str, document: &'a Value) -> Option<&'a Value> {
    let entries = document
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default();
    core::iter::once(document)
        .chain(entries.iter().filter_map(|entry| entry.get("resource")))
        .flat_map(|resource| core::iter::once(resource).chain(contained(resource)))
        .find(|resource| is(skipped, kind, resource))
}

/// Whether the row at `below` leaves a security label of its resource out.
///
/// `missing` never names an element of `meta`, which says nothing about the
/// patient, yet a label says who may read the resource (R4 security-labels).
fn label_lost(skipped: &Location, document: &Value, below: &str, arrived: &[Arrival]) -> bool {
    const LABEL: &str = "meta.security";
    let Some((kind, _)) = skipped.fhir().and_then(|path| path.split_once('.')) else {
        return false;
    };
    (holds(below, LABEL) || holds(LABEL, below))
        && named(skipped, kind, document)
            .and_then(|resource| resource.get("meta")?.get("security")?.as_array())
            .is_some_and(|labels| !labels.is_empty())
        && !stored(
            &skipped.clone().with_fhir(format!("{kind}.{LABEL}")),
            document,
            arrived,
        )
}

/// Whether `arrived` stored the element at `skipped`, every entry of it where
/// the row names a list and `document` holds it.
fn stored(skipped: &Location, document: &Value, arrived: &[Arrival]) -> bool {
    let Some((kind, below)) = skipped.fhir().and_then(|path| path.split_once('.')) else {
        return false;
    };
    let stores = |path: &str| {
        arrived.iter().map(Arrival::location).any(|location| {
            location.resource() == skipped.resource()
                && location.fhir().is_some_and(|held| holds(held, path))
        })
    };
    entries(kind, below, named(skipped, kind, document))
        .iter()
        .all(|path| stores(path))
}

/// Returns the path of each entry `resource`, of type `kind`, holds at `below`:
/// a list step without an index is every entry of the list.
fn entries(kind: &str, below: &str, resource: Option<&Value>) -> Vec<String> {
    let mut open = vec![(String::from(kind), resource)];
    for step in below.split('.') {
        let name = step.split('[').next().unwrap_or(step);
        let index = step
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('[')?.strip_suffix(']')?.parse().ok());
        open = open
            .into_iter()
            .flat_map(|(path, held)| {
                let member = held.and_then(|held| held.get(name));
                match (member.and_then(Value::as_array), index) {
                    (Some(items), None) => items
                        .iter()
                        .enumerate()
                        .map(|(place, item)| (format!("{path}.{name}[{place}]"), Some(item)))
                        .collect(),
                    (Some(items), Some(place)) => {
                        vec![(format!("{path}.{step}"), items.get::<usize>(place))]
                    }
                    (None, _) => vec![(format!("{path}.{step}"), member)],
                }
            })
            .collect();
    }
    open.into_iter().map(|(path, _)| path).collect()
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
    use super::{beside, holds, loses, of};
    use crate::engine::arrival::Arrival;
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

    /// The rows on `rows` told of a run over `sent` that stored `held`.
    fn beside_of(sent: &str, held: &[&str], rows: &[&str]) -> usize {
        let warnings: Vec<Warning> = rows.iter().map(|path| skipped(path)).collect();
        let arrived: Vec<Arrival> = held.iter().map(|path| Arrival::of_own(path)).collect();
        beside(&warnings, &read(sent), &arrived).len()
    }

    #[test]
    fn one_stored_entry_does_not_silence_the_one_beside_it() {
        let (row, first, second) = (
            ["MedicationRequest.dosageInstruction.text"],
            "MedicationRequest.dosageInstruction[0].text",
            "MedicationRequest.dosageInstruction[1].text",
        );
        assert_eq!(1, beside_of(TWO, &[first], &row));
        assert_eq!(0, beside_of(TWO, &[first, second], &row));
    }

    #[test]
    fn a_security_label_that_is_lost_is_told() {
        let labelled = r#"{"resourceType":"MedicationRequest",
            "meta":{"security":[{"code":"R"}]}}"#;
        for row in ["MedicationRequest.meta", "MedicationRequest.meta.security"] {
            assert_eq!([row].as_slice(), told(labelled, &[], &[row]));
            assert_eq!(
                Vec::<String>::new(),
                told(TWO, &[], &[row]),
                "no label was sent"
            );
        }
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
    fn a_place_for_one_value_is_a_loss_where_its_whole_element_is() {
        let place = Warning::new(
            Loss::LastOfMany {
                path: String::from("description"),
                dropped: 1,
            },
            Location::default().with_fhir("MedicationRequest.dosageInstruction"),
        );
        let texts = [
            "MedicationRequest.dosageInstruction[0].text",
            "MedicationRequest.dosageInstruction[1].text",
        ];
        let sent = read(TWO);
        assert!(!loses(&place, &sent, (&found(TWO, &texts), &[])));
        let named = found(TWO, &[texts[0]]);
        assert!(!named.is_empty(), "the lost text is named by itself");
        assert!(!loses(&place, &sent, (&named, &[])));
    }

    /// A report whose specimen has two conditions, of which its place holds one.
    #[test]
    fn what_a_place_dropped_of_a_fetched_resource_is_told() {
        let place = Warning::new(
            Loss::LastOfMany {
                path: String::from("descriptionOfSpecimen"),
                dropped: 1,
            },
            Location::default()
                .with_fhir("Specimen.condition")
                .with_resource("Specimen/serum"),
        );
        let stored = [Arrival::of_own("Specimen.condition[1]")];
        let fetched = r#"{"resourceType":"DiagnosticReport",
            "specimen":[{"reference":"https://example.org/fhir/Specimen/serum"}]}"#;
        assert!(loses(&place, &read(fetched), (&[], &stored)));
        let carried = r##"{"resourceType":"DiagnosticReport",
            "contained":[{"resourceType":"Specimen","id":"serum",
                "condition":[{"text":"clotted"},{"text":"haemolysed"}]}],
            "specimen":[{"reference":"#serum"}]}"##;
        assert!(
            !loses(&place, &read(carried), (&[], &stored)),
            "the lost condition of a contained one is named by itself"
        );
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
