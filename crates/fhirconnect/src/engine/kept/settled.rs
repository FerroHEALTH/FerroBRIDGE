// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which elements that reached no value of a composition read back all the
//! same.
//!
//! A mapping may write one value for every record, as `final` where the
//! archetype has no status, or take a value from another place. What a reader
//! gets decides, so the composition is mapped back out and held against what
//! was sent. No specification governs it: our own design.

use std::collections::VecDeque;

use fhir_types::codec::Value;
use openehr_base::v1_3::foundation_types::time::iso8601_date_time::Iso8601DateTime;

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
/// contained resource is held against the one the same reference names there, which another
/// resource can make, one `document` contains or one of `beside`: those sent with it, by the
/// literal reference to each.
#[must_use]
pub fn settled(
    missing: Vec<Missing>,
    (document, beside): (&Value, &[(String, Value)]),
    (back, created): (&Value, &[Value]),
) -> Vec<Missing> {
    missing
        .into_iter()
        .filter(|missing| {
            let steps: Vec<(&str, Option<usize>)> =
                missing.path.split('.').skip(1).map(step).collect();
            let returned = match steps.split_first() {
                Some((&("contained", Some(index)), rest)) => contained(document)
                    .get(index)
                    .and_then(|sent| {
                        let other = partner(&local(sent)?, (document, beside), (back, created))?;
                        Some((sent, other))
                    })
                    .is_some_and(|(sent, other)| comes_back(sent, other, rest)),
                _ => comes_back(document, back, &steps),
            };
            !returned
        })
        .collect()
}

/// Returns those of `missing` of `resource` that do not come back, as [`settled`]
/// does, where `document`, or one of `beside` that it leads to, names the resource by the
/// `literal` reference.
#[must_use]
pub fn settled_through(
    missing: Vec<Missing>,
    (literal, resource): (&str, &Value),
    (document, beside): (&Value, &[(String, Value)]),
    (back, created): (&Value, &[Value]),
) -> Vec<Missing> {
    match partner(literal, (document, beside), (back, created)) {
        Some(other) => settled(missing, (resource, beside), (other, created)),
        None => missing,
    }
}

/// Whether the element `name` states the same in the resources `one` and
/// `other`, or stands in neither: each value of the one stands in the other.
#[must_use]
pub fn agree(one: &Value, other: &Value, name: &str) -> bool {
    match (member(one, name), member(other, name)) {
        (None, None) => true,
        (Some((kind, one)), Some((other_kind, other))) => kind == other_kind && alike(one, other),
        _ => false,
    }
}

/// Whether two values of a resource say the same, labels apart: each value of the one
/// stands in the other.
#[must_use]
pub fn alike(one: &Value, other: &Value) -> bool {
    within(one, other) && within(other, one)
}

/// Returns the member `name` of `resource` with its key.
///
/// A path names a choice without the type its key ends in.
#[must_use]
pub fn member<'a>(resource: &'a Value, name: &str) -> Option<(&'a str, &'a Value)> {
    let Value::Object(members) = resource else {
        return None;
    };
    let choice = |key: &str| {
        key.strip_prefix(name)
            .is_some_and(|kind| kind.starts_with(|first: char| first.is_ascii_uppercase()))
    };
    members
        .iter()
        .find(|(key, _)| *key == name)
        .or_else(|| members.iter().find(|(key, _)| choice(key)))
        .map(|(key, value)| (key.as_str(), value))
}

/// Returns the resource of `created` that stands in `back` where `document`
/// holds the reference `literal`, or where a resource does that `document` leads to over any
/// number of references: one it contains, or one of `beside`.
///
/// The resources are walked nearest first, each once, so a circle of references ends.
fn partner<'a>(
    literal: &str,
    (document, beside): (&Value, &[(String, Value)]),
    (back, created): (&'a Value, &'a [Value]),
) -> Option<&'a Value> {
    let sent = |reference: &str| {
        let mut own = contained(document).iter();
        let own = own.find(|one| local(one).as_deref() == Some(reference));
        let mut others = beside.iter();
        own.or_else(|| {
            let (_, resource) = others.find(|(held, _)| held == reference)?;
            Some(resource)
        })
    };
    let mut walked: Vec<&str> = Vec::new();
    let mut holders = VecDeque::from([(document, back)]);
    while let Some((holder, returned)) = holders.pop_front() {
        let mut pairs = Vec::new();
        references(holder, returned, &mut pairs);
        for (reference, returned) in pairs {
            let there = named(returned, created);
            if reference == literal && there.is_some() {
                return there;
            }
            if let (Some(next), Some(there), false) =
                (sent(reference), there, walked.contains(&reference))
            {
                walked.push(reference);
                holders.push_back((next, there));
            }
        }
    }
    None
}

/// Returns the one of `created` that `reference` names.
fn named<'a>(reference: &str, created: &'a [Value]) -> Option<&'a Value> {
    created.iter().find(|resource| {
        let part = |name: &str| resource.get(name).and_then(Value::as_str);
        part("resourceType")
            .zip(part("id"))
            .is_some_and(|(kind, id)| {
                reference.strip_prefix(kind) == Some(format!("/{id}").as_str())
            })
    })
}

/// Adds to `found` each reference `sent` holds, with the one that stands at its place in `back`.
fn references<'s, 'b>(sent: &'s Value, back: &'b Value, found: &mut Vec<(&'s str, &'b str)>) {
    match (sent, back) {
        (Value::Object(members), Value::Object(others)) => {
            let own = |of: &'s Value| of.get("reference").and_then(Value::as_str);
            if let Some(reference) = own(sent) {
                let there = others.get("reference").and_then(Value::as_str);
                found.extend(there.map(|there| (reference, there)));
                return;
            }
            for (name, member) in members.iter().filter(|(name, _)| *name != "contained") {
                if let Some(other) = others.get(name) {
                    references(member, other, found);
                }
            }
        }
        (Value::Array(items), Value::Array(others)) => {
            for (item, other) in items.iter().zip(others) {
                references(item, other, found);
            }
        }
        _ => {}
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
    let Some((key, value)) = member(sent, name) else {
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

/// The members that name what a `display` beside them is only the label of (R4
/// references.html, `Reference.display`; datatypes.html, `Coding.display`).
const NAMED_BY: [&str; 3] = ["reference", "identifier", "code"];

/// Whether each value of `sent` stands in `back`, its labels apart: a
/// `display` beside what it names, and the `text` beside a coding.
///
/// A reference known by its `display` alone says nothing else, so there the
/// `display` is the value.
#[must_use]
pub fn within(sent: &Value, back: &Value) -> bool {
    match (sent, back) {
        (Value::Object(members), Value::Object(others)) => {
            let coded = members.get("coding").is_some();
            let labelled = NAMED_BY.iter().any(|name| members.get(*name).is_some());
            members
                .iter()
                .filter(|(name, _)| !(labelled && *name == "display" || coded && *name == "text"))
                .all(|(name, member)| others.get(name).is_some_and(|other| within(member, other)))
        }
        (Value::Array(items), Value::Array(others)) => items
            .iter()
            .all(|item| others.iter().any(|other| within(item, other))),
        _ => same(sent, back),
    }
}

/// Whether two primitives state one value; a number and an instant may be
/// written otherwise.
fn same(sent: &Value, back: &Value) -> bool {
    match (sent, back) {
        (Value::Number(sent), Value::Number(back)) => {
            let read = |text: String| text.parse::<f64>().ok();
            sent.to_string() == back.to_string()
                || read(sent.to_string())
                    .zip(read(back.to_string()))
                    .is_some_and(|(sent, back)| sent.total_cmp(&back).is_eq())
        }
        (Value::String(sent), Value::String(back)) => sent == back || one_instant(sent, back),
        (Value::Object(_) | Value::Array(_), _) => false,
        _ => sent == back,
    }
}

/// Whether two date-times name one instant: in another zone, or with a fraction
/// of zeros written out.
///
/// One that says less than the other, such as a date beside a time of that day,
/// names no instant of its own, so the two differ.
#[must_use]
pub fn one_instant(one: &str, other: &str) -> bool {
    let read = |text: &str| Iso8601DateTime {
        value: text.to_owned(),
    };
    let (one, other) = (read(one), read(other));
    let fraction = |moment: &Iso8601DateTime| {
        let digits = moment.fraction_digits().unwrap_or_default();
        digits.trim_end_matches('0').to_owned()
    };
    fraction(&one) == fraction(&other)
        && one
            .diff(&other)
            .and_then(|apart| apart.to_seconds())
            .is_some_and(|apart| apart.abs().total_cmp(&0.0).is_eq())
}
#[cfg(test)]
mod tests {
    use crate::engine::kept::Missing;
    use crate::engine::kept::Weight;
    use crate::engine::kept::settled::agree;
    use crate::engine::kept::settled::one_instant;
    use crate::engine::kept::settled::settled;
    use crate::engine::kept::settled::settled_through;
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
            let left = settled(missing, (&read(&weight(sent)), &[]), (&back, &[]));
            assert_eq!(kept, left.is_empty(), "{sent}: {left:?}");
        }
    }

    #[test]
    fn a_list_agrees_in_any_order_and_not_with_one_entry_more_or_less() {
        let report = |values: &[&str]| {
            let values: Vec<String> = values
                .iter()
                .map(|value| format!(r#"{{"value":"{value}"}}"#))
                .collect();
            read(&format!(
                r#"{{"resourceType":"DiagnosticReport","identifier":[{}]}}"#,
                values.join(",")
            ))
        };
        let sent = report(&["a", "b"]);
        for (other, same) in [
            (vec!["b", "a"], true),
            (vec!["a", "c"], false),
            (vec!["a"], false),
            (vec!["a", "b", "c"], false),
        ] {
            assert_eq!(
                same,
                agree(&sent, &report(&other), "identifier"),
                "{other:?}"
            );
        }
        let none = read(r#"{"resourceType":"DiagnosticReport"}"#);
        assert!(!agree(&none, &sent, "identifier"), "one that is gone");
        assert!(agree(&none, &none, "identifier"), "in neither");
    }

    #[test]
    fn a_display_is_the_value_of_a_reference_that_says_nothing_else() {
        let order = |requester: &str| {
            read(&format!(
                r#"{{"resourceType":"MedicationRequest","requester":{{{requester}}}}}"#
            ))
        };
        for (one, other, same) in [
            (r#""display":"Dr A""#, r#""display":"Dr B""#, false),
            (r#""display":"Dr A""#, r#""display":"Dr A""#, true),
            (
                r#""reference":"Practitioner/1","display":"Dr A""#,
                r#""reference":"Practitioner/1","display":"A.""#,
                true,
            ),
        ] {
            assert_eq!(
                same,
                agree(&order(one), &order(other), "requester"),
                "{one} and {other}"
            );
        }
    }

    #[test]
    fn one_instant_may_be_written_in_another_zone_and_not_with_less() {
        let stood = "2026-02-16T08:00:00+01:00";
        for (sent, same) in [
            ("2026-02-16T07:00:00Z", true),
            ("2026-02-16T08:00:00.000+01:00", true),
            ("2026-02-16T08:00:00.5+01:00", false),
            ("2026-02-16T08:00:00Z", false),
            ("2026-02-16T08:00:00", false),
            ("2026-02-16", false),
        ] {
            assert_eq!(same, one_instant(sent, stood), "{sent}");
        }
        assert!(!one_instant("Dr A", "Dr A"), "a name is no instant");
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
            settled(missing.clone(), (&read(sent), &[]), (&turned, &[]))
        );
        let swapped = read(
            r#"{"resourceType":"Patient","name":[
            {"use":"official","family":"Two"},{"use":"maiden","family":"One"}]}"#,
        );
        assert_eq!(
            2,
            settled(missing, (&read(sent), &[]), (&swapped, &[])).len(),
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
                excluded: false,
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
                settled(missing(), (&sent, &[]), (&back, &created(id, time))).len(),
                "{id} at {time}"
            );
        }
    }

    #[test]
    fn a_result_a_contained_one_lists_is_held_against_the_one_listed_in_its_place() {
        let sent = read(
            r##"{"resourceType":"DiagnosticReport","result":[{"reference":"#group"}],"contained":[
                {"resourceType":"Observation","id":"group","hasMember":[{"reference":"#member"}]},
                {"resourceType":"Observation","id":"member","effectiveDateTime":"2026-03-01"}]}"##,
        );
        let back =
            read(r#"{"resourceType":"DiagnosticReport","result":[{"reference":"Observation/x"}]}"#);
        for (time, left) in [("2026-03-01", 0), ("2026-03-02", 1)] {
            let created = [
                read(
                    r#"{"resourceType":"Observation","id":"x","hasMember":[{"reference":"Observation/y"}]}"#,
                ),
                read(&format!(
                    r#"{{"resourceType":"Observation","id":"y","effectiveDateTime":"{time}"}}"#
                )),
            ];
            let missing = vec![Missing {
                weight: Weight::Meaning,
                path: String::from("DiagnosticReport.contained[1].effective"),
                code: None,
                excluded: false,
            }];
            assert_eq!(
                left,
                settled(missing, (&sent, &[]), (&back, &created)).len(),
                "{time}"
            );
        }
    }

    #[test]
    fn a_device_a_statement_of_a_document_names_is_held_against_the_one_named_in_its_place() {
        const STATEMENT: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-0000000037a1";
        const DEVICE: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-0000000037a2";
        let naming = |own: &str, device: &str| {
            read(&format!(
                r#"{{"resourceType":"DeviceUseStatement",{own}"device":{{"reference":"{device}"}}}}"#
            ))
        };
        let device = |id: &str, status: &str| {
            read(&format!(
                r#"{{"resourceType":"Device",{id}"status":"{status}","definition":{{"reference":"{DEVICE}"}}}}"#
            ))
        };
        let listing = |entry: &str| {
            read(&format!(
                r#"{{"resourceType":"Composition","section":[{{"entry":[{{"reference":"{entry}"}}]}}]}}"#
            ))
        };
        let document = listing(STATEMENT);
        let beside = [
            (String::from(STATEMENT), naming("", DEVICE)),
            (String::from(DEVICE), device("", "active")),
        ];
        let back = listing("DeviceUseStatement/s");
        for (status, left) in [("active", 0), ("inactive", 1)] {
            let created = [
                naming(r#""id":"s","#, "Device/d"),
                device(r#""id":"d","#, status),
            ];
            let missing = vec![Missing {
                weight: Weight::Meaning,
                path: String::from("Device.status"),
                code: None,
                excluded: false,
            }];
            let through = (DEVICE, &beside[1].1);
            let sent = (&document, beside.as_slice());
            assert_eq!(
                left,
                settled_through(missing, through, sent, (&back, &created)).len(),
                "{status}"
            );
        }
    }
}
