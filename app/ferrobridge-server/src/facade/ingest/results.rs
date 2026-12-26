// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The results a message brought, held against what its compositions hold.
//!
//! An `AA` tells a sender that its results are in the record, so before a
//! message is committed each of its `Observation`s has to have left something
//! in a composition, and each value too when the mapping that read it stores
//! values. The check asks what arrived ([`Arrival`]) and never why something
//! did not, so it holds for a cause nobody thought of. No specification
//! governs it: our own design.

use std::collections::{BTreeMap, BTreeSet};

use fhir_types::codec::Value;
use fhirconnect::engine::arrival::Arrival;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::tree::Occurrence;
use fhirconnect::tree::locate::locate;
use http::StatusCode;

use crate::facade::ingest::Provenance;
use crate::facade::ingest::Refused;
use crate::facade::ingest::plan::Mapped;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;

/// The resource type a result travels as.
const RESULT: &str = "Observation";

/// The parts of a quantity that are no value without its number.
const NO_VALUE: [&str; 2] = [".unit", ".comparator"];

/// What reached the compositions of one resource.
struct Held<'m> {
    /// The FHIR path of each element that did.
    paths: Vec<&'m str>,
    /// Whether a mapping that read the resource stores values.
    values: bool,
}

/// Checks that every result of the message `entries` is in the compositions of
/// `mapped`; a Bundle that is no message has no sender to acknowledge.
///
/// The entries at the places `settled` names are left out: the record holds
/// them already.
///
/// # Errors
///
/// Returns a `422` with an issue for each result that is not.
pub(super) fn kept(
    provenance: &Provenance,
    (entries, settled): (&[Value], &BTreeSet<usize>),
    mapped: &[Mapped],
) -> Result<(), Refused> {
    if !matches!(*provenance, Provenance::Message { .. }) {
        return Ok(());
    }
    let lost = lost((entries, settled), mapped);
    if lost.is_empty() {
        return Ok(());
    }
    Err(Refused::of(StatusCode::UNPROCESSABLE_ENTITY, lost))
}

/// Returns an issue for each result of `entries` that is in none of the
/// compositions of `mapped`, or whose value is not.
fn lost((entries, settled): (&[Value], &BTreeSet<usize>), mapped: &[Mapped]) -> Vec<Issue> {
    let held = held(mapped);
    entries
        .iter()
        .enumerate()
        .filter_map(|(place, entry)| {
            let resource = entry.get("resource")?;
            Some((place, entry.get("fullUrl")?.as_str()?, resource))
        })
        .filter(|(_, _, resource)| {
            resource.get("resourceType").and_then(Value::as_str) == Some(RESULT)
        })
        .zip(1_usize..)
        .filter(|((place, full_url, resource), _)| {
            !settled.contains(place)
                && !held
                    .get(full_url)
                    .is_some_and(|held| whole(resource, held))
        })
        .map(|((_, full_url, _), number)| {
            Issue::error(IssueType::Processing)
                .diagnosing(format!(
                    "result {number} of the message does not reach the record through the mapping, so nothing of the message is stored"
                ))
                .at(full_url)
        })
        .collect()
}

/// Returns what of each resource the compositions of `mapped` hold, by the
/// resource's `fullUrl`.
fn held(mapped: &[Mapped]) -> BTreeMap<&str, Held<'_>> {
    let mut held: BTreeMap<&str, Held<'_>> = BTreeMap::new();
    for entry in mapped {
        let values = stores_values(&entry.program);
        for arrival in &entry.arrived {
            let resource = held
                .entry(arrival.reference().unwrap_or(&entry.full_url))
                .or_insert_with(|| Held {
                    paths: Vec::new(),
                    values: false,
                });
            resource.values |= values;
            resource.paths.extend(path_of(arrival));
        }
    }
    held
}

/// Returns the FHIR path of `arrival`.
fn path_of(arrival: &Arrival) -> Option<&str> {
    arrival.location().fhir()
}

/// Whether every value of the `Observation` `resource` is among `held`.
fn whole(resource: &Value, held: &Held<'_>) -> bool {
    !held.values
        || values_of(resource).iter().all(|value| {
            held.paths.iter().any(|path| {
                path.strip_prefix(value.as_str()).is_some_and(|below| {
                    below.is_empty() || (below.starts_with('.') && !NO_VALUE.contains(&below))
                })
            })
        })
}

/// Returns the path of each value of the `Observation` `resource`: its own and
/// one for each component that has one.
fn values_of(resource: &Value) -> Vec<String> {
    let components = resource
        .get("component")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter(|(_, component)| has_value(component))
        .map(|(index, _)| format!("{RESULT}.component[{index}].value"));
    has_value(resource)
        .then(|| format!("{RESULT}.value"))
        .into_iter()
        .chain(components)
        .collect()
}

/// Whether `element` has a `value[x]`.
fn has_value(element: &Value) -> bool {
    let Value::Object(members) = element else {
        return false;
    };
    members.keys().any(|name| {
        name.strip_prefix("value")
            .is_some_and(|kind| kind.starts_with(|first: char| first.is_ascii_uppercase()))
    })
}

/// Whether `program` stores the value of an `Observation` it reads.
///
/// One that names none leaves every value out by its author's choice, which
/// the page of the HL7 v2 face says.
fn stores_values(program: &Loaded) -> bool {
    names_a_value(
        program.program().mappings(),
        program.program().resource().as_str() == RESULT,
    )
}

/// Whether one of `mappings`, or a mapping under one, names the value of an
/// `Observation`; `result` says whether they read one.
fn names_a_value(mappings: &[Mapping], result: bool) -> bool {
    mappings.iter().any(|mapping| {
        let names = result
            && mapping.fhir().is_some_and(|target| {
                let path = locate(&Value::Null, target.resolved(), &Occurrence::default());
                path.starts_with("Observation.value")
                    || (path.starts_with("Observation.component") && path.contains(".value"))
            });
        let inner = match *mapping.method() {
            Method::Reference {
                ref resource,
                ref mappings,
            } => names_a_value(mappings, resource.as_str() == RESULT),
            Method::Slot { ref mappings, .. } | Method::SlotContext { ref mappings, .. } => {
                names_a_value(mappings, result)
            }
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => false,
        };
        names || inner || names_a_value(mapping.followed_by(), result)
    })
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::Held;
    use super::whole;

    /// Whether a result with a value and two components that have one is whole
    /// when `paths` reached the record.
    fn kept(paths: &[&str], values: bool) -> bool {
        let result = r#"{"resourceType":"Observation","valueString":"a",
            "component":[{"valueString":"b"},{"code":{}},{"valueString":"c"}]}"#;
        let held = Held {
            paths: paths.to_vec(),
            values,
        };
        whole(&serde_json::from_str::<Value>(result).expect("JSON"), &held)
    }

    #[test]
    fn a_result_is_whole_when_its_value_and_each_component_s_reached_the_record() {
        let all = [
            "Observation.value",
            "Observation.component[0].value",
            "Observation.component[2].value.coding[0].code",
        ];
        assert!(kept(&all, true), "every value is held");
        for missing in 0..all.len() {
            let mut paths = all.to_vec();
            let left_out = paths.remove(missing);
            assert!(!kept(&paths, true), "{left_out} is missing");
        }
    }

    #[test]
    fn a_unit_with_no_number_is_no_value() {
        let paths = [
            "Observation.value.unit",
            "Observation.component[0].value",
            "Observation.component[2].value",
        ];
        assert!(!kept(&paths, true), "the number is missing");
    }

    #[test]
    fn a_mapping_that_names_no_value_leaves_them_out_by_choice() {
        assert!(kept(&["Observation.code.text"], false), "nothing is asked");
    }
}
