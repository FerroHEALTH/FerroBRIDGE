// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message brought, held against what its compositions hold.
//!
//! An `AA` tells a sender that its message is in the record, so before a
//! message is committed each of its results, vaccinations and documents
//! ([`KINDS`]) has to have left something in a composition, and so has each of
//! its values when the mapping that read it stores that value. The check asks what arrived ([`Arrival`]) and never why something
//! did not, so it holds for a cause nobody thought of. A result that is not final
//! has to say so there as well, since it would read as final. No specification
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

/// A resource type a message brings for the record.
#[derive(Debug)]
struct Kind {
    /// The type.
    resource: &'static str,
    /// What a sender calls it.
    word: &'static str,
    /// The path of each value it cannot be without, with no index. Those of one
    /// group belong together: a mapping that stores one of them stores all.
    values: &'static [&'static [&'static str]],
}

/// The types that are held against the record.
const KINDS: [Kind; 3] = [
    Kind {
        resource: "Observation",
        word: "result",
        values: &[&["value", "component.value"]],
    },
    Kind {
        resource: "Immunization",
        word: "vaccination",
        values: &[
            &["vaccineCode"],
            &["occurrence"],
            &["doseQuantity"],
            &["lotNumber"],
        ],
    },
    Kind {
        resource: "DocumentReference",
        word: "document",
        values: &[&["content.attachment.data", "content.attachment.url"]],
    },
];

/// Returns the kind `resource` is, `None` for a type that is not held against
/// the record.
fn kind_of(resource: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.resource == resource)
}

/// The parts of a value that are none without the rest: the unit of a
/// quantity without its number.
const NO_VALUE: [&str; 4] = [".unit", ".comparator", ".system", ".display"];

/// What reached the compositions of one resource.
#[derive(Debug, Default)]
struct Held<'m> {
    /// The FHIR path of each element that did.
    paths: Vec<&'m str>,
    /// The values that a mapping that read the resource stores.
    values: BTreeSet<&'static str>,
}

/// Checks that every result, vaccination and document of the message `entries` is
/// in the compositions of `mapped`; a Bundle that is no message has no sender to acknowledge.
///
/// The entries at the places `settled` names are left out: the record holds them
/// already.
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
    let lost = lost(entries, settled, mapped);
    if lost.is_empty() {
        return Ok(());
    }
    Err(Refused::of(StatusCode::UNPROCESSABLE_ENTITY, lost))
}

/// Returns an issue for each result, vaccination and document of `entries`, but
/// those `settled`, that is in none of the compositions of `mapped`, or of which a
/// value is not.
fn lost(entries: &[Value], settled: &BTreeSet<usize>, mapped: &[Mapped]) -> Vec<Issue> {
    let held = held(mapped);
    let mut numbers: BTreeMap<&str, usize> = BTreeMap::new();
    let mut lost = Vec::new();
    for (position, entry) in entries.iter().enumerate() {
        let Some((full_url, resource)) = entry
            .get("fullUrl")
            .and_then(Value::as_str)
            .zip(entry.get("resource"))
        else {
            continue;
        };
        let Some(kind) = resource
            .get("resourceType")
            .and_then(Value::as_str)
            .and_then(kind_of)
        else {
            continue;
        };
        let number = numbers.entry(kind.resource).or_default();
        *number = number.saturating_add(1);
        let held = held
            .get(full_url)
            .filter(|held| whole(kind, resource, held));
        let why = match held {
            _ if settled.contains(&position) => continue,
            Some(held) if says_that_it_is_open(resource, held) => continue,
            Some(_) => {
                "is not final (OBX-11) and the mapping stores no status, so it would read as final and nothing of the message is stored: map `Observation.status`"
            }
            None => {
                "does not reach the record through the mapping, so nothing of the message is stored"
            }
        };
        lost.push(
            Issue::error(IssueType::Processing)
                .diagnosing(format!("{} {number} of the message {why}", kind.word))
                .at(full_url),
        );
    }
    lost
}

/// Returns what of each resource the compositions of `mapped` hold, by the
/// resource's `fullUrl`.
fn held(mapped: &[Mapped]) -> BTreeMap<&str, Held<'_>> {
    let mut held: BTreeMap<&str, Held<'_>> = BTreeMap::new();
    for entry in mapped {
        let values = stored_values(&entry.program);
        for arrival in &entry.arrived {
            let resource = held
                .entry(arrival.reference().unwrap_or(&entry.full_url))
                .or_default();
            resource.values.extend(&values);
            resource.paths.extend(path_of(arrival));
        }
    }
    held
}

/// Returns the FHIR path of `arrival`.
fn path_of(arrival: &Arrival) -> Option<&str> {
    arrival.location().fhir()
}

/// Whether every value of `resource`, a `kind`, that the mapping stores is
/// among `held`.
fn whole(kind: &Kind, resource: &Value, held: &Held<'_>) -> bool {
    kind.values
        .iter()
        .filter(|group| group.iter().any(|value| held.values.contains(value)))
        .copied()
        .flatten()
        .flat_map(|value| places(resource, kind.resource, value))
        .all(|place| held.paths.iter().any(|path| holds(path, &place)))
}

/// Whether what is `held` of `resource` says that it is no final result, when it is
/// an `Observation` that is not.
// NOTE: FHIR R4 ObservationStatus: of a `preliminary` one "data may be incomplete or unverified",
// and `registered` has "no result yet available".
fn says_that_it_is_open(resource: &Value, held: &Held<'_>) -> bool {
    let text = |name: &str| resource.get(name).and_then(Value::as_str);
    let is_open = text("resourceType") == Some("Observation")
        && matches!(text("status"), Some("preliminary" | "registered"));
    !is_open || held.paths.contains(&"Observation.status")
}

/// Whether what came from `path` holds the value at `place`: the value
/// itself, a part of it that is one, or the element it stands in.
fn holds(path: &str, place: &str) -> bool {
    if let Some(below) = path.strip_prefix(place) {
        return below.is_empty() || (below.starts_with('.') && !NO_VALUE.contains(&below));
    }
    // An attachment is stored as one value, so its element is what arrives.
    path.ends_with(".attachment")
        && place
            .strip_prefix(path)
            .is_some_and(|below| below.starts_with('.'))
}

/// Returns the path of each value `value` names in `element`, which stands at
/// `at`: one for each occurrence that has it.
///
/// A name FHIR gives a type to, such as `valueQuantity`, is found by its
/// untyped name.
fn places(element: &Value, at: &str, value: &str) -> Vec<String> {
    let (name, rest) = value.split_once('.').unwrap_or((value, ""));
    let Some(child) = child(element, name) else {
        return Vec::new();
    };
    let below = |child: &Value, at: String| {
        if rest.is_empty() {
            vec![at]
        } else {
            places(child, &at, rest)
        }
    };
    match child.as_array() {
        Some(occurrences) => occurrences
            .iter()
            .enumerate()
            .flat_map(|(index, child)| below(child, format!("{at}.{name}[{index}]")))
            .collect(),
        None => below(child, format!("{at}.{name}")),
    }
}

/// Returns the member `name` of `element`, or its typed form.
fn child<'v>(element: &'v Value, name: &str) -> Option<&'v Value> {
    let Value::Object(members) = element else {
        return None;
    };
    members.get(name).or_else(|| {
        members
            .iter()
            .find(|(member, _)| {
                member
                    .strip_prefix(name)
                    .is_some_and(|kind| kind.starts_with(|first: char| first.is_ascii_uppercase()))
            })
            .map(|(_, child)| child)
    })
}

/// Returns the values that `program` stores of the resources it reads.
///
/// A value no mapping names is left out by its author's choice, which the
/// page of the HL7 v2 face says.
fn stored_values(program: &Loaded) -> BTreeSet<&'static str> {
    let mut stored = BTreeSet::new();
    named(
        program.program().mappings(),
        kind_of(program.program().resource().as_str()),
        &mut stored,
    );
    stored
}

/// Adds to `stored` the values that `mappings`, or a mapping under one, name
/// of the `kind` they read.
fn named(mappings: &[Mapping], kind: Option<&'static Kind>, stored: &mut BTreeSet<&'static str>) {
    for mapping in mappings {
        if let Some((kind, target)) = kind.zip(mapping.fhir()) {
            let path = locate(&Value::Null, target.resolved(), &Occurrence::default());
            let path = path.strip_prefix(kind.resource).unwrap_or(&path);
            let path = without_indexes(path.trim_start_matches('.'));
            stored.extend(
                kind.values
                    .iter()
                    .copied()
                    .flatten()
                    .copied()
                    .filter(|value| {
                        path.strip_prefix(value)
                            .is_some_and(|below| below.is_empty() || below.starts_with('.'))
                            || (path.ends_with("attachment")
                                && value
                                    .strip_prefix(path.as_str())
                                    .is_some_and(|below| below.starts_with('.')))
                    }),
            );
        }
        match *mapping.method() {
            Method::Reference {
                ref resource,
                ref mappings,
            } => named(mappings, kind_of(resource.as_str()), stored),
            Method::Slot { ref mappings, .. } | Method::SlotContext { ref mappings, .. } => {
                named(mappings, kind, stored);
            }
            Method::Value
            | Method::Link { .. }
            | Method::Programmed { .. }
            | Method::Participation { .. } => {}
        }
        named(mapping.followed_by(), kind, stored);
    }
}

/// Returns `path` without the index of any occurrence.
pub(super) fn without_indexes(path: &str) -> String {
    let mut plain = String::with_capacity(path.len());
    let mut inside = false;
    for character in path.chars() {
        match character {
            '[' => inside = true,
            ']' => inside = false,
            _ if inside => {}
            _ => plain.push(character),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "the tests write their resources as JSON"
    )]

    use std::collections::BTreeSet;

    use fhir_types::codec::Value;
    use serde_json::json;

    use super::{Held, kind_of, says_that_it_is_open, whole};

    #[test]
    fn a_result_that_is_not_final_has_to_say_so_in_the_record() {
        let says = |status: &str, paths: &[&str]| {
            let resource = json!({"resourceType": "Observation", "status": status});
            let resource: Value =
                serde_json::from_str(&resource.to_string()).expect("the resource is JSON");
            let held = Held {
                paths: paths.to_vec(),
                ..Held::default()
            };
            says_that_it_is_open(&resource, &held)
        };
        for open in ["preliminary", "registered"] {
            assert!(!says(open, &["Observation.valueQuantity"]), "{open}");
            assert!(says(open, &["Observation.status"]), "{open}");
        }
        for last in ["final", "amended", "corrected", "cancelled"] {
            assert!(says(last, &[]), "{last}");
        }
    }

    /// Whether `resource` is whole when `paths` arrived of it, through a
    /// mapping that stores every value of its kind.
    fn arrived(resource: serde_json::Value, paths: &[&str]) -> bool {
        let kind = resource["resourceType"]
            .as_str()
            .and_then(kind_of)
            .expect("a type that is held against the record");
        let held = Held {
            paths: paths.to_vec(),
            values: kind.values.iter().copied().flatten().copied().collect(),
        };
        whole(kind, &Value::from_serde_json(resource), &held)
    }

    #[test]
    fn a_vaccination_is_whole_with_its_vaccine_its_time_its_dose_and_its_lot() {
        let vaccination = json!({"resourceType": "Immunization",
            "vaccineCode": {"coding": [{"code": "141"}]},
            "occurrenceDateTime": "2026-12-04",
            "doseQuantity": {"value": 0.5, "unit": "mL"},
            "lotNumber": "LOT-1"});
        let all = [
            "Immunization.vaccineCode",
            "Immunization.occurrence",
            "Immunization.doseQuantity.value",
            "Immunization.lotNumber",
        ];
        assert!(arrived(vaccination.clone(), &all));
        for missing in all {
            let rest: Vec<&str> = all.into_iter().filter(|path| *path != missing).collect();
            assert!(!arrived(vaccination.clone(), &rest), "{missing}");
        }
        let unit = all.map(|path| {
            if path == "Immunization.doseQuantity.value" {
                "Immunization.doseQuantity.unit"
            } else {
                path
            }
        });
        assert!(!arrived(vaccination, &unit), "a unit is no dose");
    }

    #[test]
    fn a_vaccination_needs_no_value_its_sender_left_out() {
        let vaccination = json!({"resourceType": "Immunization",
            "vaccineCode": {"text": "Influenza"}, "occurrenceString": "last winter"});
        assert!(arrived(
            vaccination,
            &["Immunization.vaccineCode", "Immunization.occurrence"]
        ));
    }

    #[test]
    fn a_document_is_whole_with_the_content_of_every_part() {
        let document = json!({"resourceType": "DocumentReference", "content": [
            {"attachment": {"contentType": "text/plain", "data": "YQ=="}},
            {"attachment": {"contentType": "application/pdf", "data": "Yg=="}}]});
        let first = "DocumentReference.content[0].attachment";
        assert!(arrived(
            document.clone(),
            &[first, "DocumentReference.content[1].attachment.data"]
        ));
        assert!(
            !arrived(
                document,
                &[first, "DocumentReference.content[1].attachment.title"]
            ),
            "a title is no content"
        );
    }

    #[test]
    fn a_mapping_that_stores_a_result_stores_its_components_too() {
        let result = Value::from_serde_json(json!({"resourceType": "Observation",
            "valueQuantity": {"value": 5.4},
            "component": [{"valueQuantity": {"value": 1.5}}]}));
        let kind = kind_of("Observation").expect("a kind");
        let held = |paths: Vec<&'static str>| Held {
            paths,
            values: BTreeSet::from(["value"]),
        };
        assert!(!whole(kind, &result, &held(vec!["Observation.value"])));
        assert!(whole(
            kind,
            &result,
            &held(vec!["Observation.value", "Observation.component[0].value"])
        ));
    }

    #[test]
    fn a_value_no_mapping_stores_is_not_asked_for() {
        let vaccination = Value::from_serde_json(json!({"resourceType": "Immunization",
            "vaccineCode": {"text": "Influenza"}, "lotNumber": "LOT-1"}));
        let kind = kind_of("Immunization").expect("a kind");
        let held = Held {
            paths: vec!["Immunization.vaccineCode"],
            values: BTreeSet::from(["vaccineCode"]),
        };
        assert!(whole(kind, &vaccination, &held));
    }

    /// Whether a result with a value and two components that have one is whole
    /// when `paths` reached the record.
    fn kept(paths: &[&str], values: bool) -> bool {
        let result = r#"{"resourceType":"Observation","valueString":"a",
            "component":[{"valueString":"b"},{"code":{}},{"valueString":"c"}]}"#;
        let kind = kind_of("Observation").expect("a kind");
        let held = Held {
            paths: paths.to_vec(),
            values: if values {
                BTreeSet::from(["value", "component.value"])
            } else {
                BTreeSet::new()
            },
        };
        let result = serde_json::from_str::<Value>(result).expect("JSON");
        whole(kind, &result, &held)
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
