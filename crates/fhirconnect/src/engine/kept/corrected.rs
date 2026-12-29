// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A result that was changed after it was final, in a record with no place for
//! that status.
//!
//! R4 observation-status calls `final` "complete and verified", `amended` "Subsequent
//! to being Final, the observation has been modified", and `corrected` one that was
//! modified "to correct an error in the test result". Such a result stands, so it is
//! stored and reads as a final one. What is lost is that it takes the place of an
//! earlier result, which its sender is told. No specification governs that: our own
//! design.

use fhir_types::codec::Value;
use fhir_types::schema::Member;

use super::Missing;
use super::Weight;
use super::covers;
use super::paths_of;
use super::turned::is_panel;
use super::turned::taken;
use crate::engine::arrival::Arrival;
use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;

/// The type of a result.
const RESULT: &str = "Observation";

/// The codes of a result that was final and has been changed since.
const CHANGED: [&str; 2] = ["amended", "corrected"];

impl Missing {
    /// Returns the loss its sender is told of when the record only leaves it out.
    #[must_use]
    pub fn loss(&self) -> Loss {
        let is_changed = self.code().is_some_and(|code| CHANGED.contains(&code));
        if self.weight() == Weight::Detail && is_changed {
            Loss::Corrected
        } else {
            Loss::NotStored
        }
    }
}

/// Whether `value`, the element `member` of the type `owner`, is the status of a result
/// that was changed after it was final.
pub(super) fn is_status(owner: &str, member: &Member, value: &Value) -> bool {
    owner == RESULT
        && member.field.name == "status"
        && value.as_str().is_some_and(|code| CHANGED.contains(&code))
}

/// Returns a warning for each such result a run took whose status reached no value of
/// the composition.
///
/// It asks of the resources [`super::turned::turned`] asks of. A panel is judged by the
/// results it lists.
#[must_use]
pub fn corrected<'a>(
    document: &'a Value,
    entry: &dyn Fn(&str) -> Option<(usize, &'a Value)>,
    arrived: &[Arrival],
) -> Vec<Warning> {
    let path = format!("{RESULT}.status");
    taken(document, entry, arrived)
        .into_iter()
        .filter_map(|one| {
            let Value::Object(members) = one.resource else {
                return None;
            };
            let text = |name: &str| members.get(name).and_then(Value::as_str);
            let is_changed = text("resourceType") == Some(RESULT)
                && text("status").is_some_and(|code| CHANGED.contains(&code));
            let held = paths_of(arrived, one.reference.as_deref());
            if !is_changed || is_panel(members) || held.iter().any(|held| covers(held, &path)) {
                return None;
            }
            let at = Location::default().with_fhir(path.as_str());
            let at = match text("id") {
                Some(id) => at.with_resource(format!("{RESULT}/{id}")),
                None => at,
            };
            Some(Warning::new(Loss::Corrected, at))
        })
        .collect()
}

/// Returns a warning for the status of `document`, a `Composition` that is not `final`, when it
/// reached no value of the composition, so that the document reads as a finished one.
///
/// R4 calls `Composition.status` a modifier element, and `preliminary` a document whose content
/// "may be incomplete or unverified".
#[must_use]
pub fn unfinished(document: &Value, arrived: &[Arrival]) -> Option<Warning> {
    const STATUS: &str = "Composition.status";
    let text = |name: &str| document.get(name).and_then(Value::as_str);
    let is_unfinished = text("resourceType") == Some("Composition")
        && text("status").is_some_and(|status| status != "final");
    let is_held = paths_of(arrived, None)
        .iter()
        .any(|held| covers(held, STATUS));
    (is_unfinished && !is_held)
        .then(|| Warning::new(Loss::NotStored, Location::default().with_fhir(STATUS)))
}

#[cfg(test)]
mod tests {
    use super::super::tests::found;
    use super::super::tests::paths;
    use super::super::tests::read;
    use super::Weight;
    use super::corrected;
    use super::unfinished;
    use crate::engine::arrival::Arrival;
    use crate::engine::outcome::Loss;

    /// A result of the status `status` that says `more`.
    fn result(status: &str, more: &str) -> String {
        format!(r#"{{"resourceType":"Observation","id":"seen","status":"{status}",{more}}}"#)
    }

    /// A value.
    const VALUE: &str = r#""valueString":"a""#;

    #[test]
    fn a_changed_result_is_a_detail_and_told_apart_from_another_loss() {
        for (status, weight, loss) in [
            ("amended", Weight::Detail, Loss::Corrected),
            ("corrected", Weight::Detail, Loss::Corrected),
            ("preliminary", Weight::Meaning, Loss::NotStored),
            ("entered-in-error", Weight::Meaning, Loss::NotStored),
        ] {
            let missing = found(&result(status, VALUE), &["Observation.value"]);
            assert_eq!(
                vec![(weight, "Observation.status")],
                paths(&missing),
                "{status}"
            );
            let told: Vec<Loss> = missing.iter().map(super::Missing::loss).collect();
            assert_eq!(vec![loss], told, "{status}");
        }
    }

    #[test]
    fn a_document_that_is_not_finished_is_told_unless_its_status_is_held() {
        for (status, stored, count) in [
            ("final", "Composition.title", 0),
            ("preliminary", "Composition.title", 1),
            ("amended", "Composition.title", 1),
            ("preliminary", "Composition.status", 0),
        ] {
            let sent = read(&format!(
                r#"{{"resourceType":"Composition","status":"{status}"}}"#
            ));
            let told = unfinished(&sent, &[Arrival::of_own(stored)]);
            assert_eq!(count, usize::from(told.is_some()), "{status}, {stored}");
        }
    }

    #[test]
    fn a_changed_result_whose_status_is_not_held_is_told_once() {
        let panel = r#""hasMember":[{"reference":"Observation/a"}]"#;
        for (status, more, stored, told) in [
            ("corrected", VALUE, "Observation.value", 1),
            ("amended", VALUE, "Observation.value", 1),
            ("final", VALUE, "Observation.value", 0),
            ("corrected", VALUE, "Observation.status", 0),
            ("corrected", panel, "Observation.code", 0),
        ] {
            let sent = read(&result(status, more));
            let warnings = corrected(&sent, &|_| None, &[Arrival::of_own(stored)]);
            assert_eq!(told, warnings.len(), "{status}, {stored}: {warnings:?}");
            for warning in &warnings {
                assert_eq!(Some("Observation.status"), warning.location().fhir());
                assert_eq!(Some("Observation/seen"), warning.location().resource());
            }
        }
    }
}
