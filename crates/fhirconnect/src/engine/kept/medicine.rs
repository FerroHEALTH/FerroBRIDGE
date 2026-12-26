// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The medicines of a Bundle that the composition would hold under the
//! opposite meaning.
//!
//! "Do not give this", a cancelled prescription and a medicine the patient
//! does not take each name a medicine, and a mapping with no place for the
//! element that says so stores a medicine to give or to take. R4 lets no
//! receiver ignore such an element (`conformance-rules.html` §2.1.0.4,
//! `isModifier`). [`turned`] names each one, whether the run mapped the
//! resource itself or reached it through a reference. No specification says
//! which codes a reader takes a medicine to have when the record states none:
//! our own design.

use std::collections::BTreeSet;

use fhir_types::codec::Value;

use super::Walk;
use super::Weight;
use super::contained;
use super::local;
use super::paths_of;
use crate::engine::arrival::Arrival;

/// The codes a reader takes a medicine to have when the record states none.
///
/// `unknown` is one only where openEHR stores an order or a statement: an
/// administration and a dispense are stored as a step that was carried out.
const ASSUMED: [(&str, &[&str]); 5] = [
    ("MedicationAdministration.status", &["completed"]),
    ("MedicationDispense.status", &["completed"]),
    ("MedicationRequest.intent", &["order", "original-order"]),
    ("MedicationRequest.status", &["active", "unknown"]),
    ("MedicationStatement.status", &["active", "unknown"]),
];

/// The element of a request that says "do not give this".
const NOT_TO_BE_GIVEN: &str = "doNotPerform";

/// One element that says a medicine is not what the composition would make of
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turned {
    entry: Option<usize>,
    path: String,
}

impl Turned {
    /// Returns the place in the Bundle of the resource the element is of,
    /// `None` for the resource the run mapped and for one that it or an entry
    /// contains.
    #[must_use]
    pub const fn entry(&self) -> Option<usize> {
        self.entry
    }

    /// Returns the element, its path starting at the type of its resource.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }
}

/// Returns each element of a medicine the composition would hold under the
/// opposite meaning.
///
/// It asks of `document`, the resource the run mapped, of what that contains,
/// and of each entry of the Bundle the run reached: `entry` answers it, with
/// its place, for a literal reference.
#[must_use]
pub fn turned<'a>(
    document: &Value,
    entry: &dyn Fn(&str) -> Option<(usize, &'a Value)>,
    (arrived, displaced): (&[Arrival], &[Arrival]),
) -> Vec<Turned> {
    let mut found = Vec::new();
    let mut hold = |resource: &Value, reference: Option<&str>, place: Option<usize>| {
        found.extend(
            of_resource(resource, reference, (arrived, displaced))
                .into_iter()
                .map(|path| Turned { entry: place, path }),
        );
    };
    hold(document, None, None);
    let reached: BTreeSet<&str> = arrived.iter().filter_map(Arrival::reference).collect();
    for resource in contained(document) {
        let reference = local(resource);
        if let Some(literal) = reference.as_deref().filter(|one| reached.contains(one)) {
            hold(resource, Some(literal), None);
        }
    }
    for literal in reached.iter().filter(|literal| !literal.starts_with('#')) {
        if let Some((place, resource)) = entry(literal) {
            hold(resource, Some(literal), Some(place));
        }
    }
    found
}

/// Returns the path of each such element of `resource`, which the run reached
/// through `reference`.
fn of_resource(
    resource: &Value,
    reference: Option<&str>,
    (arrived, displaced): (&[Arrival], &[Arrival]),
) -> Vec<String> {
    let Value::Object(members) = resource else {
        return Vec::new();
    };
    let kind = members
        .get("resourceType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let medicine = ASSUMED
        .iter()
        .any(|(path, _)| path.split('.').next() == Some(kind));
    if !medicine {
        return Vec::new();
    }
    let mut missing = Vec::new();
    Walk {
        held: paths_of(arrived, reference),
        displaced: paths_of(displaced, reference),
        reached: &[],
    }
    .resource(members, None, &mut missing);
    missing
        .into_iter()
        .filter(|missing| missing.weight() == Weight::Meaning)
        .filter(|missing| {
            let name = missing
                .path()
                .strip_prefix(kind)
                .and_then(|rest| rest.strip_prefix('.'))
                .unwrap_or_default();
            // NOTE: no specification governs this: our own design, a sender that says why it knows
            // no status says no more than `unknown`, so only a stated code counts.
            match missing.code() {
                Some(code) => {
                    ["status", "intent"].contains(&name)
                        && !ASSUMED
                            .iter()
                            .any(|(path, codes)| *path == missing.path() && codes.contains(&code))
                }
                None => name == NOT_TO_BE_GIVEN && members.get(name) == Some(&Value::Bool(true)),
            }
        })
        .map(|missing| missing.path().to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Object;
    use fhir_types::codec::Value;

    use super::turned;
    use crate::engine::arrival::Arrival;

    /// A resource of the type `kind` that names a medicine and holds `members`.
    fn medicine(kind: &str, members: &[(&str, Value)]) -> Value {
        let mut resource = Object::new();
        resource.insert(String::from("resourceType"), Value::String(kind.to_owned()));
        for (name, value) in members {
            resource.insert((*name).to_owned(), value.clone());
        }
        let mut concept = Object::new();
        concept.insert(
            String::from("text"),
            Value::String(String::from("invented")),
        );
        resource.insert(
            String::from("medicationCodeableConcept"),
            Value::Object(concept),
        );
        Value::Object(resource)
    }

    /// The elements of `resource` a run turns that stored `stored` of it.
    fn turns(resource: &Value, stored: &[&str]) -> Vec<String> {
        let arrived: Vec<Arrival> = stored.iter().map(|path| Arrival::of_own(path)).collect();
        turned(resource, &|_| None, (&arrived, &[]))
            .iter()
            .map(|one| one.path().to_owned())
            .collect()
    }

    /// A code.
    fn code(code: &str) -> Value {
        Value::String(code.to_owned())
    }

    #[test]
    fn a_medicine_not_to_be_given_is_named() {
        let members = [
            ("status", code("active")),
            ("intent", code("order")),
            ("doNotPerform", Value::Bool(true)),
        ];
        let resource = medicine("MedicationRequest", &members);
        assert_eq!(
            turns(&resource, &["MedicationRequest.medication"]),
            ["MedicationRequest.doNotPerform"]
        );
    }

    #[test]
    fn a_plain_order_turns_nothing() {
        let members = [
            ("status", code("active")),
            ("intent", code("order")),
            ("doNotPerform", Value::Bool(false)),
        ];
        let resource = medicine("MedicationRequest", &members);
        assert!(
            turns(&resource, &["MedicationRequest.medication"]).is_empty(),
            "an active order says what an order with no status says"
        );
    }

    #[test]
    fn an_order_that_does_not_stand_is_named() {
        for status in [
            "cancelled",
            "entered-in-error",
            "stopped",
            "on-hold",
            "draft",
        ] {
            let resource = medicine("MedicationRequest", &[("status", code(status))]);
            assert_eq!(
                turns(&resource, &["MedicationRequest.medication"]),
                ["MedicationRequest.status"],
                "{status}"
            );
        }
    }

    #[test]
    fn a_proposal_is_no_order() {
        let resource = medicine("MedicationRequest", &[("intent", code("proposal"))]);
        assert_eq!(
            turns(&resource, &["MedicationRequest.medication"]),
            ["MedicationRequest.intent"]
        );
    }

    #[test]
    fn a_medicine_not_taken_is_named() {
        for status in ["not-taken", "entered-in-error", "stopped", "intended"] {
            let resource = medicine("MedicationStatement", &[("status", code(status))]);
            assert_eq!(
                turns(&resource, &["MedicationStatement.medication"]),
                ["MedicationStatement.status"],
                "{status}"
            );
        }
    }

    #[test]
    fn a_status_the_composition_holds_is_not_named() {
        let resource = medicine("MedicationStatement", &[("status", code("stopped"))]);
        let stored = [
            "MedicationStatement.medication",
            "MedicationStatement.status",
        ];
        assert!(
            turns(&resource, &stored).is_empty(),
            "the record holds the status"
        );
    }
}
