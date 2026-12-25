// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An update that keeps what its sender never saw.
//!
//! A mapping shows a reader a part of an openEHR object. The reader changes that
//! part and sends it back, and cannot know what else the object holds. So the
//! new version is a merge of three: the `standing` version, the `base` a reader
//! was shown (the standing one mapped out and back in), and the one `built` of
//! what was sent.
//!
//! - What stands and the base lacks was never shown, so it stays.
//! - What the base has and the built one lacks was taken out, so it goes.
//! - What is the same in both was not touched, so the standing node stays whole,
//!   with a term mapping or a null flavour no mapping shows.
//! - What differs was changed. A structure is merged node by node, and a data
//!   value is taken as built: a term mapping of the old code says nothing of the
//!   new one.
//!
//! The nodes of a list carry no key a mapping keeps, so they are told apart by
//! what they hold, and [`Unclear`] says when that does not tell. No
//! specification governs the merge: our own design.
#![expect(
    clippy::disallowed_types,
    reason = "the merge reads and writes openEHR canonical JSON, the value seam of this crate"
)]

use serde_json::Map;
use serde_json::Value;

/// The members a run writes by itself, which no reader changed: the standing
/// ones stay, and a caller that needs others sets them.
const OWN: [&str; 4] = ["uid", "archetype_details", "links", "feeder_audit"];

/// The classes whose nodes are parts of the node that holds them: the lines of
/// an address go with the address, and another address of its contact stays.
const PARTS: [&str; 6] = [
    "ELEMENT",
    "CLUSTER",
    "ITEM_TREE",
    "ITEM_LIST",
    "ITEM_SINGLE",
    "ITEM_TABLE",
];

/// A change that cannot be told apart from another one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Unclear {
    /// Several nodes of one kind changed, and one of them holds more than its
    /// reader was shown.
    #[error(
        "several nodes at {path} changed at once, and one of them holds more than was shown, so it is not known which one that belongs to"
    )]
    Several {
        /// The path of the nodes, by attribute and node id.
        path: String,
    },
    /// The place a value was written to holds one its writer was not shown.
    #[error("{path} holds a value that was not shown, and another one was written there")]
    Occupied {
        /// The path of the value.
        path: String,
    },
    /// A node a reader was shown is not found in the standing version.
    #[error("the standing version holds no node at {path} that reads as it was shown")]
    Unfound {
        /// The path of the node.
        path: String,
    },
}

/// Returns `standing` with the changes that lead from `base` to `built`.
///
/// `base` and `built` come from runs of one instant, so a time a run filled in
/// is no change.
///
/// # Errors
///
/// Returns [`Unclear`] when a change cannot be told to belong to one node: a
/// guess could move what no reader was shown to another one.
pub fn merged(standing: &Value, base: &Value, built: &Value) -> Result<Value, Unclear> {
    value((standing, base, built), "")
}

/// Merges one value at `path`.
fn value((standing, base, built): (&Value, &Value, &Value), path: &str) -> Result<Value, Unclear> {
    if same(base, built) {
        return Ok(standing.clone());
    }
    match (standing, base, built) {
        (Value::Object(stands), Value::Object(shown), Value::Object(sent))
            if class(base) == class(built) && !is_data_value(built) =>
        {
            members((stands, shown, sent), path).map(Value::Object)
        }
        (Value::Array(stands), Value::Array(shown), Value::Array(sent))
            if [stands, shown, sent].iter().all(|items| nodes(items)) =>
        {
            list((stands, shown, sent), path).map(Value::Array)
        }
        _ => Ok(built.clone()),
    }
}

/// Merges the members of one structure at `path`.
fn members(
    (standing, base, built): (
        &Map<String, Value>,
        &Map<String, Value>,
        &Map<String, Value>,
    ),
    path: &str,
) -> Result<Map<String, Value>, Unclear> {
    let mut merged = Map::new();
    for (key, stands) in standing {
        let at = format!("{path}/{key}");
        let kept = match (base.get(key), built.get(key)) {
            _ if OWN.contains(&key.as_str()) => Some(stands.clone()),
            (None, None) => Some(stands.clone()),
            (Some(shown), None) => without(stands, shown),
            (Some(shown), Some(sent)) => Some(value((stands, shown, sent), &at)?),
            (None, Some(sent)) => Some(added(stands, sent, at)?),
        };
        if let Some(kept) = kept {
            merged.insert(key.clone(), kept);
        }
    }
    for (key, sent) in built {
        if !standing.contains_key(key) && !OWN.contains(&key.as_str()) {
            merged.insert(key.clone(), sent.clone());
        }
    }
    // NOTE: RM Data Structures IM, ELEMENT: a null flavour stands only where there is no value.
    if built.contains_key("value") {
        merged.remove("null_flavour");
        merged.remove("null_reason");
    }
    Ok(merged)
}

/// Returns `sent` written at `path`, where `standing` stands and was not shown.
fn added(standing: &Value, sent: &Value, path: String) -> Result<Value, Unclear> {
    match (standing, sent) {
        (Value::Array(stands), Value::Array(new)) if nodes(stands) && nodes(new) => {
            Ok(Value::Array(stands.iter().chain(new).cloned().collect()))
        }
        _ if same(standing, sent) => Ok(standing.clone()),
        _ => Err(Unclear::Occupied { path }),
    }
}

/// Merges the nodes of one list at `path`, in the order they stand, the new
/// ones after them.
fn list(
    (standing, base, built): (&[Value], &[Value], &[Value]),
    path: &str,
) -> Result<Vec<Value>, Unclear> {
    let mut stands_as: Vec<Option<usize>> = vec![None; standing.len()];
    for (at, shown) in base.iter().enumerate() {
        let place = found(standing, &stands_as, shown).ok_or_else(|| Unclear::Unfound {
            path: at_node(path, shown),
        })?;
        if let Some(place) = stands_as.get_mut(place) {
            *place = Some(at);
        }
    }
    let pairs = paired((standing, base, built), &stands_as, path)?;
    let mut merged = Vec::with_capacity(standing.len());
    for (stands, shown) in standing.iter().zip(&stands_as) {
        let Some(shown_at) = *shown else {
            merged.push(stands.clone());
            continue;
        };
        let Some(shown) = base.get(shown_at) else {
            continue;
        };
        let sent = pairs
            .iter()
            .position(|pair| *pair == Some(shown_at))
            .and_then(|sent| built.get(sent));
        match sent {
            Some(sent) => merged.push(value((stands, shown, sent), &at_node(path, shown))?),
            None => merged.extend(left_behind(stands, shown)),
        }
    }
    merged.extend(
        built
            .iter()
            .zip(&pairs)
            .filter(|(_, pair)| pair.is_none())
            .map(|(sent, _)| sent.clone()),
    );
    Ok(merged)
}

/// Returns for each node of `built` the node of `base` it is, `None` for a new
/// one: an equal one first, in any order, then the one left over on both sides.
///
/// An update is what a reader made of what it read, so one node that differs on
/// both sides is that node, corrected.
fn paired(
    (standing, base, built): (&[Value], &[Value], &[Value]),
    stands_as: &[Option<usize>],
    path: &str,
) -> Result<Vec<Option<usize>>, Unclear> {
    let mut pairs: Vec<Option<usize>> = vec![None; built.len()];
    for (sent, pair) in built.iter().zip(0..) {
        let equal = base
            .iter()
            .enumerate()
            .find(|(at, shown)| same(shown, sent) && !pairs.contains(&Some(*at)))
            .map(|(at, _)| at);
        if let Some(pair) = pairs.get_mut::<usize>(pair) {
            *pair = equal;
        }
    }
    let alone = |pairs: &[Option<usize>], node: &Value| -> (Vec<usize>, Vec<usize>) {
        let shown = base.iter().enumerate();
        let shown =
            shown.filter(|(at, other)| kind(other) == kind(node) && !pairs.contains(&Some(*at)));
        let sent = built.iter().enumerate();
        let sent = sent.filter(|(at, other)| {
            kind(other) == kind(node) && pairs.get(*at).is_some_and(Option::is_none)
        });
        (
            shown.map(|(at, _)| at).collect(),
            sent.map(|(at, _)| at).collect(),
        )
    };
    for sent in built {
        let (shown, new) = alone(&pairs, sent);
        match (shown.as_slice(), new.as_slice()) {
            ([], _) | (_, []) => {}
            ([shown], [new]) => {
                if let Some(pair) = pairs.get_mut(*new) {
                    *pair = Some(*shown);
                }
            }
            (several, _) => {
                let hides = several.iter().any(|at| {
                    let stands = stands_as.iter().position(|shown| *shown == Some(*at));
                    let stands = stands.and_then(|place| standing.get(place));
                    stands
                        .zip(base.get(*at))
                        .is_none_or(|(stands, shown)| !holds(shown, stands, true))
                });
                if hides {
                    return Err(Unclear::Several {
                        path: at_node(path, sent),
                    });
                }
            }
        }
    }
    Ok(pairs)
}

/// Returns what stays of the member `standing` when a reader took out all it was
/// shown of it, `None` when nothing does.
fn without(standing: &Value, base: &Value) -> Option<Value> {
    match (standing, base) {
        (Value::Array(stands), Value::Array(shown)) if nodes(stands) && nodes(shown) => {
            let rest = unshown(stands, shown);
            (!rest.is_empty()).then_some(Value::Array(rest))
        }
        (Value::Object(stands), Value::Object(shown)) if !is_data_value(standing) => {
            let mut rest = stands.clone();
            let mut holds = false;
            for (key, stands) in stands {
                if !stands.is_array() && !is_structure(stands) {
                    continue;
                }
                let kept = match shown.get(key) {
                    Some(shown) => without(stands, shown),
                    None => Some(stands.clone()),
                };
                match kept {
                    Some(kept) => {
                        holds = true;
                        rest.insert(key.clone(), kept);
                    }
                    None => {
                        rest.remove(key);
                    }
                }
            }
            holds.then_some(Value::Object(rest))
        }
        _ => None,
    }
}

/// Returns the nodes of `standing` that `base` does not show, and what stands for
/// itself inside those it does.
fn unshown(standing: &[Value], base: &[Value]) -> Vec<Value> {
    let mut stands_as: Vec<Option<usize>> = vec![None; standing.len()];
    for (at, shown) in base.iter().enumerate() {
        if let Some(place) = found(standing, &stands_as, shown)
            && let Some(place) = stands_as.get_mut(place)
        {
            *place = Some(at);
        }
    }
    let mut rest = Vec::new();
    for (stands, shown) in standing.iter().zip(&stands_as) {
        match shown.and_then(|at| base.get(at)) {
            Some(shown) => rest.extend(left_behind(stands, shown)),
            None => rest.push(stands.clone()),
        }
    }
    rest
}

/// Returns what the node `standing`, taken out by a reader who was shown `base`
/// of it, leaves behind: the nodes in it that stand for themselves and were not
/// shown, in the node that holds them.
fn left_behind(standing: &Value, base: &Value) -> Option<Value> {
    let (Value::Object(stands), Value::Object(shown)) = (standing, base) else {
        return None;
    };
    if PARTS.contains(&class(standing)) {
        return None;
    }
    let mut rest = stands.clone();
    let mut leaves = false;
    for (key, stands) in stands {
        let Value::Array(items) = stands else {
            continue;
        };
        if !nodes(items) || items.iter().any(|item| PARTS.contains(&class(item))) {
            continue;
        }
        let shown = shown.get(key).and_then(Value::as_array);
        let kept = unshown(items, shown.map_or(&[], Vec::as_slice));
        if kept.is_empty() {
            rest.remove(key);
        } else {
            leaves = true;
            rest.insert(key.clone(), Value::Array(kept));
        }
    }
    leaves.then_some(Value::Object(rest))
}

/// Returns the place of the first node of `standing` that is not yet taken and
/// holds all `shown` does, by its name too when one does.
fn found(standing: &[Value], taken: &[Option<usize>], shown: &Value) -> Option<usize> {
    let place = |named: bool| {
        standing.iter().zip(taken).position(|(stands, taken)| {
            taken.is_none()
                && class(stands) == class(shown)
                && node_id(stands) == node_id(shown)
                && holds(stands, shown, named)
        })
    };
    place(true).or_else(|| place(false))
}

/// Whether `outer` holds all `inner` does, `named` telling whether the names of
/// their nodes count: a run names a node by its template, and an application may
/// name it by what it is used for.
fn holds(outer: &Value, inner: &Value, named: bool) -> bool {
    match (outer, inner) {
        (Value::Object(outer), Value::Object(inner)) => inner.iter().all(|(key, inner)| {
            OWN.contains(&key.as_str())
                || (!named && key == "name")
                || outer
                    .get(key)
                    .is_some_and(|outer| holds(outer, inner, named))
        }),
        (Value::Array(outer), Value::Array(inner)) => {
            let mut rest = outer.iter();
            inner
                .iter()
                .all(|inner| rest.any(|outer| holds(outer, inner, named)))
        }
        _ => outer == inner,
    }
}

/// Whether `one` and `other` say the same, but for what a run writes by itself.
fn same(one: &Value, other: &Value) -> bool {
    match (one, other) {
        (Value::Object(one), Value::Object(other)) => {
            let within = |a: &Map<String, Value>, b: &Map<String, Value>| {
                a.iter().all(|(key, a)| {
                    OWN.contains(&key.as_str()) || b.get(key).is_some_and(|b| same(a, b))
                })
            };
            within(one, other) && within(other, one)
        }
        (Value::Array(one), Value::Array(other)) => {
            one.len() == other.len() && one.iter().zip(other).all(|(a, b)| same(a, b))
        }
        _ => one == other,
    }
}

/// What makes two nodes of one kind: the class, the node id and the name.
fn kind(node: &Value) -> (&str, Option<&str>, Option<&Value>) {
    (class(node), node_id(node), node.get("name"))
}

/// The class `value` states, empty for one that states none.
fn class(value: &Value) -> &str {
    value
        .get("_type")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// The archetype node id of `node`.
fn node_id(node: &Value) -> Option<&str> {
    node.get("archetype_node_id").and_then(Value::as_str)
}

/// Whether each of `items` is an archetyped node.
fn nodes(items: &[Value]) -> bool {
    items.iter().all(|item| node_id(item).is_some())
}

/// Whether `value` is a structure that holds nodes.
fn is_structure(value: &Value) -> bool {
    node_id(value).is_some()
}

/// Whether `value` is a data value, which is changed as a whole.
fn is_data_value(value: &Value) -> bool {
    let class = class(value);
    class.starts_with("DV_") || matches!(class, "CODE_PHRASE" | "PARTY_REF" | "OBJECT_REF")
}

/// The path of `node` in the list at `path`.
fn at_node(path: &str, node: &Value) -> String {
    format!("{path}[{}]", node_id(node).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Unclear, Value, merged};

    /// An element `id` holding `text`, with `more` beside its value.
    fn element(id: &str, text: &str) -> Value {
        json!({"_type": "ELEMENT", "archetype_node_id": id,
               "name": {"_type": "DV_TEXT", "value": id},
               "value": {"_type": "DV_TEXT", "value": text}})
    }

    /// An address of `line`, with the usage `usage` when one stands.
    fn address(line: &str, usage: Option<&str>) -> Value {
        let mut items = vec![element("id14", line)];
        items.extend(usage.map(|usage| element("id21", usage)));
        json!({"_type": "ADDRESS", "archetype_node_id": "id12",
               "name": {"_type": "DV_TEXT", "value": "Address"},
               "details": {"_type": "ITEM_TREE", "archetype_node_id": "id13",
                           "name": {"_type": "DV_TEXT", "value": "Details"}, "items": items}})
    }

    /// A person with `items` in its details and `addresses`.
    fn person(items: &[Value], addresses: &[Value]) -> Value {
        let mut person = json!({"_type": "PERSON", "archetype_node_id": "patient",
               "name": {"_type": "DV_TEXT", "value": "Patient"},
               "details": {"_type": "ITEM_TREE", "archetype_node_id": "id2",
                           "name": {"_type": "DV_TEXT", "value": "Details"}, "items": items}});
        if !addresses.is_empty() {
            person["contacts"] = json!([{"_type": "CONTACT", "archetype_node_id": "id11",
                "name": {"_type": "DV_TEXT", "value": "Contact"}, "addresses": addresses}]);
        }
        person
    }

    #[test]
    fn what_was_not_shown_stays_and_what_was_taken_out_goes() {
        let subject = element("id36", "the record");
        let (number, born) = (element("id3", "SYN-1"), element("id4", "1966"));
        let standing = person(&[number.clone(), subject.clone(), born.clone()], &[]);
        let base = person(&[number, born.clone()], &[]);
        let built = person(&[element("id3", "SYN-2")], &[]);
        let expected = person(&[element("id3", "SYN-2"), subject], &[]);
        assert_eq!(Ok(expected), merged(&standing, &base, &built));
        let untouched = merged(&standing, &base, &base);
        assert_eq!(
            Ok(standing),
            untouched,
            "an unchanged resource changes nothing"
        );
    }

    #[test]
    fn a_whole_part_that_is_left_out_leaves_what_was_not_shown() {
        let subject = element("id36", "the record");
        let standing = person(&[element("id3", "SYN-1"), subject.clone()], &[]);
        let base = person(&[element("id3", "SYN-1")], &[]);
        let mut built = person(&[], &[]);
        built.as_object_mut().expect("a person").remove("details");
        assert_eq!(
            Ok(person(&[subject], &[])),
            merged(&standing, &base, &built)
        );
    }

    #[test]
    fn an_address_keeps_its_own_usage_in_any_order() {
        let standing = person(
            &[],
            &[address("A 1", Some("home")), address("B 2", Some("work"))],
        );
        let base = person(&[], &[address("A 1", None), address("B 2", None)]);
        let swapped = person(&[], &[address("B 2", None), address("A 1", None)]);
        assert_eq!(Ok(standing.clone()), merged(&standing, &base, &swapped));
        let one_changed = person(&[], &[address("B 2", None), address("C 3", None)]);
        let expected = person(
            &[],
            &[address("C 3", Some("home")), address("B 2", Some("work"))],
        );
        assert_eq!(Ok(expected), merged(&standing, &base, &one_changed));
    }

    #[test]
    fn two_changed_addresses_are_refused_only_when_one_holds_more() {
        let base = person(&[], &[address("A 1", None), address("B 2", None)]);
        let built = person(&[], &[address("C 3", None), address("D 4", None)]);
        let standing = person(&[], &[address("A 1", None), address("B 2", Some("work"))]);
        assert!(matches!(
            merged(&standing, &base, &built),
            Err(Unclear::Several { path }) if path == "/contacts[id11]/addresses[id12]"
        ));
        assert_eq!(Ok(built.clone()), merged(&base, &base, &built));
    }

    #[test]
    fn a_removed_address_goes_with_its_parts_and_another_one_stays() {
        let standing = person(
            &[],
            &[address("A 1", Some("home")), address("hidden", None)],
        );
        let base = person(&[], &[address("A 1", None)]);
        let built = person(&[], &[]);
        let expected = person(&[], &[address("hidden", None)]);
        assert_eq!(Ok(expected), merged(&standing, &base, &built));
    }

    #[test]
    fn a_term_mapping_stays_with_an_unchanged_code_and_not_with_a_new_one() {
        let coded = |code: &str, mapped: bool| {
            let mut element = element("id5", code);
            if mapped {
                element["value"]["mappings"] = json!([{"_type": "TERM_MAPPING", "match": "="}]);
            }
            element
        };
        let standing = person(&[coded("a", true)], &[]);
        let base = person(&[coded("a", false)], &[]);
        assert_eq!(Ok(standing.clone()), merged(&standing, &base, &base));
        let built = person(&[coded("b", false)], &[]);
        assert_eq!(Ok(built.clone()), merged(&standing, &base, &built));
    }

    #[test]
    fn a_value_written_where_a_hidden_one_stands_is_refused() {
        let mut standing = person(&[], &[]);
        standing["sex"] = json!({"_type": "DV_TEXT", "value": "hidden"});
        let mut built = person(&[], &[]);
        built["sex"] = json!({"_type": "DV_TEXT", "value": "written"});
        assert!(matches!(
            merged(&standing, &person(&[], &[]), &built),
            Err(Unclear::Occupied { path }) if path == "/sex"
        ));
    }
}
