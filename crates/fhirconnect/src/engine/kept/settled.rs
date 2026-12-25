// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which elements that reached no value of a composition read back all the
//! same.
//!
//! A mapping may write one value for every record, as `final` where the
//! archetype has no status, or take a value from another place. What a reader
//! gets decides, so the composition is mapped back out and held against what
//! was sent. No specification governs it: our own design.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhir_types::codec::Value;

use super::Missing;
use super::contained;
use super::covers;
use super::local;
use crate::resolve::program::Program;
use crate::resolve::program::manual::Manual;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::mapping::Method;
use crate::resolve::program::target::FhirTarget;
use crate::resolve::program::target::Target;
use crate::tree::Occurrence;
use crate::tree::locate::locate;

/// Whether `program` writes any element `missing` names of `document` on its
/// way out.
///
/// Mapping a composition back out costs a run of its own, and one that writes
/// none of them tells nothing.
#[must_use]
pub fn may_come_back(program: &Program, document: &Value, missing: &[Missing]) -> bool {
    let mut written = Vec::new();
    targets(program.mappings(), &mut written);
    missing.iter().any(|missing| {
        let path = typed(document, missing.path());
        written
            .iter()
            .any(|target| covers(target, &path) || covers(&path, target))
    })
}

/// Collects the path of each element `mappings` write, with no index.
///
/// A mapping on a whole resource writes what the mappings below it write, but
/// for one a function fills.
fn targets(mappings: &[Mapping], found: &mut Vec<String>) {
    for mapping in mappings {
        targets(mapping.followed_by(), found);
        let mut whole = false;
        match mapping.method() {
            Method::Slot { mappings, .. }
            | Method::SlotContext { mappings, .. }
            | Method::Reference { mappings, .. } => targets(mappings, found),
            Method::Programmed { .. } | Method::Participation { .. } => whole = true,
            Method::Value | Method::Link { .. } => {}
        }
        let mut push = |target: &FhirTarget, whole: bool| {
            if whole || !target.resolved().moves().is_empty() {
                found.push(locate(
                    &Value::Null,
                    target.resolved(),
                    &Occurrence::default(),
                ));
            }
        };
        if let Some(target) = mapping.fhir() {
            push(target, whole);
        }
        for written in mapping.manual().iter().flat_map(Manual::fhir) {
            if let Target::Fhir(target) = written.target() {
                push(target, true);
            }
        }
    }
}

/// Returns `path` with no index, a path into a contained resource from the
/// type of that resource on.
fn typed(document: &Value, path: &str) -> String {
    let mut steps = path.split('.');
    let own = steps.next().unwrap_or_default();
    let mut names: Vec<&str> = vec![own];
    for (at, (name, index)) in steps.map(step).enumerate() {
        let inner = index
            .filter(|_| at == 0 && name == "contained")
            .and_then(|index| {
                contained(document)
                    .get(index)?
                    .get("resourceType")?
                    .as_str()
            });
        match inner {
            Some(inner) => names = vec![inner],
            None => names.push(name),
        }
    }
    names.join(".")
}

/// Returns those of `missing` that do not come back: `back` is what the
/// composition reads as, and `created` the resources that run made beside it.
///
/// An element comes back when each of its values stands at its place again. A
/// contained resource is held against the one that came back of it, and one
/// that nothing came back of has lost each element.
#[must_use]
pub fn settled(
    missing: Vec<Missing>,
    document: &Value,
    back: &Value,
    created: &[Value],
) -> Vec<Missing> {
    let partners = partners(document, back, created);
    missing
        .into_iter()
        .filter(|missing| {
            let steps: Vec<(&str, Option<usize>)> =
                missing.path.split('.').skip(1).map(step).collect();
            let returned = match steps.split_first() {
                Some((&("contained", Some(index)), rest)) => contained(document)
                    .get(index)
                    .zip(partners.get(&index))
                    .is_some_and(|(sent, other)| comes_back(sent, other, rest)),
                _ => comes_back(document, back, &steps),
            };
            !returned
        })
        .collect()
}

/// Returns the resource of `created` that came back of each resource
/// `document` contains, by the index of that one.
///
/// A resource of `created` came back of one resource only, so two alike are
/// never both held against the same one. The pair that shares the most goes
/// first, and of pairs that share as much the one whose reference stands at
/// the same place: a section with nothing to say is not written, so what
/// follows it moves up and the place alone does not tell.
fn partners<'a>(
    document: &Value,
    back: &Value,
    created: &'a [Value],
) -> BTreeMap<usize, &'a Value> {
    let part = |resource: &'a Value, name: &str| resource.get(name).and_then(Value::as_str);
    let mut pairs: Vec<(usize, bool, usize, usize)> = Vec::new();
    for (index, sent) in contained(document).iter().enumerate() {
        let Some(kind) = sent.get("resourceType").and_then(Value::as_str) else {
            continue;
        };
        let named = local(sent).and_then(|literal| reference_beside(document, back, &literal));
        let id = named.and_then(|named| named.strip_prefix(kind)?.strip_prefix('/'));
        for (at, resource) in created.iter().enumerate() {
            if part(resource, "resourceType") == Some(kind) {
                let placed = id.is_some() && part(resource, "id") == id;
                pairs.push((shared(sent, resource), placed, index, at));
            }
        }
    }
    pairs.sort_by_key(|&(shares, placed, index, at)| (Reverse((shares, placed)), index, at));
    let mut taken = BTreeSet::new();
    let mut found = BTreeMap::new();
    for (_, _, index, at) in pairs {
        if found.contains_key(&index) || taken.contains(&at) {
            continue;
        }
        if let Some(resource) = created.get(at) {
            taken.insert(at);
            found.insert(index, resource);
        }
    }
    found
}

/// Returns the reference that stands in `back` where `sent` holds `literal`.
fn reference_beside<'a>(sent: &Value, back: &'a Value, literal: &str) -> Option<&'a str> {
    match (sent, back) {
        (Value::Object(members), Value::Object(others)) => {
            if members.get("reference").and_then(Value::as_str) == Some(literal) {
                return others.get("reference")?.as_str();
            }
            members
                .iter()
                .filter(|(name, _)| *name != "contained")
                .find_map(|(name, member)| reference_beside(member, others.get(name)?, literal))
        }
        (Value::Array(items), Value::Array(others)) => items
            .iter()
            .zip(others)
            .find_map(|(item, other)| reference_beside(item, other, literal)),
        _ => None,
    }
}

/// Splits `name[index]` into its name and its index.
fn step(segment: &str) -> (&str, Option<usize>) {
    segment
        .strip_suffix(']')
        .and_then(|open| open.split_once('['))
        .map_or((segment, None), |(name, index)| (name, index.parse().ok()))
}

/// Whether what stands in `sent` at `steps` stands in `back` as well.
///
/// An item of a list may come back at another place, so it is held against
/// the one that shares the most of its other values: the one looked for says
/// nothing about which item it is.
fn comes_back(sent: &Value, back: &Value, steps: &[(&str, Option<usize>)]) -> bool {
    let Some((&(name, index), rest)) = steps.split_first() else {
        return within(sent, back);
    };
    let Value::Object(members) = sent else {
        return false;
    };
    // The path names a choice without the type its key ends in.
    let Some((key, value)) = members.iter().find(|(key, _)| *key == name).or_else(|| {
        members.iter().find(|(key, _)| {
            key.strip_prefix(name)
                .is_some_and(|kind| kind.starts_with(|first: char| first.is_ascii_uppercase()))
        })
    }) else {
        return false;
    };
    let Some(other) = back.get(key) else {
        return false;
    };
    let Some(index) = index else {
        return comes_back(value, other, rest);
    };
    let (Some(item), Some(others)) = (
        value.as_array().and_then(|items| items.get(index)),
        other.as_array(),
    ) else {
        return false;
    };
    let sought = rest.first().map(|(name, _)| *name);
    let near = |candidate: &Value| beside(item, candidate, sought);
    let nearest = others.iter().map(near).max();
    others
        .iter()
        .filter(|candidate| Some(near(candidate)) == nearest)
        .any(|candidate| comes_back(item, candidate, rest))
}

/// Returns how many primitives of `sent` stand in `back` at the same place, but
/// for those in its member `sought`.
fn beside(sent: &Value, back: &Value, sought: Option<&str>) -> usize {
    match (sent, back) {
        (Value::Object(members), Value::Object(others)) => members
            .iter()
            .filter(|(name, _)| Some(name.as_str()) != sought)
            .filter_map(|(name, member)| Some(shared(member, others.get(name)?)))
            .sum(),
        _ => shared(sent, back),
    }
}

/// Returns how many primitives of `sent` stand in `back` at the same place.
fn shared(sent: &Value, back: &Value) -> usize {
    match (sent, back) {
        (Value::Object(members), Value::Object(others)) => members
            .iter()
            .filter_map(|(name, member)| Some(shared(member, others.get(name)?)))
            .sum(),
        (Value::Array(items), Value::Array(others)) => items
            .iter()
            .filter_map(|item| others.iter().map(|other| shared(item, other)).max())
            .sum(),
        _ => usize::from(same(sent, back)),
    }
}

/// Whether each value of `sent` stands in `back`, its labels apart: a
/// `display`, and the `text` beside a coding.
fn within(sent: &Value, back: &Value) -> bool {
    match (sent, back) {
        (Value::Object(members), Value::Object(others)) => {
            let coded = members.get("coding").is_some();
            members
                .iter()
                .filter(|(name, _)| *name != "display" && !(coded && *name == "text"))
                .all(|(name, member)| others.get(name).is_some_and(|other| within(member, other)))
        }
        (Value::Array(items), Value::Array(others)) => items
            .iter()
            .all(|item| others.iter().any(|other| within(item, other))),
        _ => same(sent, back),
    }
}

/// Whether two primitives state one value; a number may be written otherwise.
fn same(sent: &Value, back: &Value) -> bool {
    match (sent, back) {
        (Value::Number(sent), Value::Number(back)) => {
            let read = |text: String| text.parse::<f64>().ok();
            sent.to_string() == back.to_string()
                || read(sent.to_string())
                    .zip(read(back.to_string()))
                    .is_some_and(|(sent, back)| sent.total_cmp(&back).is_eq())
        }
        (Value::Object(_) | Value::Array(_), _) => false,
        _ => sent == back,
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::kept::Missing;
    use crate::engine::kept::Weight;
    use crate::engine::kept::settled::settled;
    use crate::engine::kept::tests::found;
    use crate::engine::kept::tests::paths;
    use crate::engine::kept::tests::read;

    #[test]
    fn a_path_into_a_contained_resource_starts_at_its_type() {
        let document = read(
            r#"{"resourceType":"DiagnosticReport",
                "contained":[{"resourceType":"Observation","id":"r"}]}"#,
        );
        assert_eq!(
            "Observation.value.code",
            super::typed(&document, "DiagnosticReport.contained[0].value.code")
        );
        assert_eq!(
            "DiagnosticReport.result",
            super::typed(&document, "DiagnosticReport.result[2]")
        );
    }

    #[test]
    fn the_status_a_record_reads_back_with_is_kept_and_another_is_not() {
        let weight = |status: &str| {
            format!(
                r#"{{"resourceType":"Observation","status":"{status}",
                    "valueQuantity":{{"value":72.5,"unit":"kg"}}}}"#
            )
        };
        let back = read(&weight("final"));
        for (sent, kept) in [("final", true), ("entered-in-error", false)] {
            let missing = found(&weight(sent), &["Observation.value"]);
            assert_eq!(
                vec![(Weight::Meaning, "Observation.status")],
                paths(&missing)
            );
            let left = settled(missing, &read(&weight(sent)), &back, &[]);
            assert_eq!(kept, left.is_empty(), "{sent}: {left:?}");
        }
    }

    #[test]
    fn an_item_that_reads_back_at_another_place_is_kept_with_its_own_values() {
        let sent = r#"{"resourceType":"Patient","name":[
            {"use":"official","family":"One"},{"use":"maiden","family":"Two"}]}"#;
        let missing = found(sent, &["Patient.name[0].family", "Patient.name[1].family"]);
        assert_eq!(
            vec![
                (Weight::Meaning, "Patient.name[1].use"),
                (Weight::Detail, "Patient.name[0].use"),
            ],
            paths(&missing)
        );
        let turned = read(
            r#"{"resourceType":"Patient","name":[
            {"use":"maiden","family":"Two"},{"use":"official","family":"One"}]}"#,
        );
        assert_eq!(
            Vec::<Missing>::new(),
            settled(missing.clone(), &read(sent), &turned, &[])
        );
        let swapped = read(
            r#"{"resourceType":"Patient","name":[
            {"use":"official","family":"Two"},{"use":"maiden","family":"One"}]}"#,
        );
        assert_eq!(
            2,
            settled(missing, &read(sent), &swapped, &[]).len(),
            "a use on the other name is no use kept"
        );
    }

    #[test]
    fn a_contained_resource_is_held_against_the_one_referenced_in_its_place() {
        let sent = read(
            r##"{"resourceType":"DiagnosticReport","result":[{"reference":"#r"}],
                "contained":[{"resourceType":"Observation","id":"r",
                    "effectiveDateTime":"2026-03-01"}]}"##,
        );
        let missing = || {
            vec![Missing {
                weight: Weight::Meaning,
                path: String::from("DiagnosticReport.contained[0].effective"),
                code: None,
            }]
        };
        let back = read(
            r#"{"resourceType":"DiagnosticReport",
                "result":[{"reference":"Observation/x"}]}"#,
        );
        let created = |id: &str, time: &str| {
            [read(&format!(
                r#"{{"resourceType":"Observation","id":"{id}","effectiveDateTime":"{time}"}}"#
            ))]
        };
        for (id, time, left) in [
            ("x", "2026-03-01", 0),
            ("x", "2026-03-02", 1),
            ("y", "2026-03-01", 1),
        ] {
            assert_eq!(
                left,
                settled(missing(), &sent, &back, &created(id, time)).len(),
                "{id} at {time}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use fhir_types::codec::Value;
    use serde_json::json;

    use super::settled;
    use crate::engine::kept::Missing;
    use crate::engine::kept::Weight;

    // Both medicines state one status. The first was not stored, so the one that came back stands
    // at its place, and only the second may be held against it.
    #[test]
    fn a_resource_that_came_back_answers_for_one_that_was_sent() -> Result<(), Box<dyn Error>> {
        let medicine = |id: &str, text: &str| {
            json!({
                "resourceType": "MedicationRequest",
                "id": id,
                "status": "active",
                "medicationCodeableConcept": { "text": text }
            })
        };
        let document = Value::from_serde_json(json!({
            "resourceType": "Composition",
            "contained": [medicine("one", "Synthetic one"), medicine("two", "Synthetic two")],
            "section": [{ "entry": [{ "reference": "#one" }, { "reference": "#two" }] }]
        }));
        let back = Value::from_serde_json(json!({
            "resourceType": "Composition",
            "section": [{ "entry": [{ "reference": "MedicationRequest/a" }] }]
        }));
        let created = [Value::from_serde_json(medicine("a", "Synthetic two"))];
        let status = |index: usize| Missing {
            weight: Weight::Meaning,
            path: format!("Composition.contained[{index}].status"),
            code: Some(String::from("active")),
        };
        let lost = settled(vec![status(0), status(1)], &document, &back, &created);
        let paths: Vec<&str> = lost.iter().map(Missing::path).collect();
        assert_eq!(paths, ["Composition.contained[0].status"]);
        Ok(())
    }
}
