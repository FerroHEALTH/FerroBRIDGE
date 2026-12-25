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
        if key == "contacts"
            && let Some(kept) = of_contacts((stands, base.get(key), built.get(key)), &at)?
        {
            if !kept.is_empty() {
                merged.insert(key.clone(), Value::Array(kept));
            }
            continue;
        }
        let kept = match (base.get(key), built.get(key)) {
            _ if OWN.contains(&key.as_str()) => Some(stands.clone()),
            (None, None) => Some(stands.clone()),
            (Some(shown), None) => without(stands, shown, &at)?,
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
    let (stay, new) = lined_up((standing, base, built), path)?;
    let new = new.into_iter().filter_map(|at| built.get(at)).cloned();
    Ok(stay.into_iter().flatten().chain(new).collect())
}

/// Returns what becomes of each node of `standing`, `None` for one that was
/// taken out, and the places in `built` of the new ones.
fn lined_up(
    (standing, base, built): (&[Value], &[Value], &[Value]),
    path: &str,
) -> Result<(Vec<Option<Value>>, Vec<usize>), Unclear> {
    let stands_as = placed(standing, base).map_err(|shown| Unclear::Unfound {
        path: at_node(path, shown),
    })?;
    let pairs = paired((standing, base, built), &stands_as, path)?;
    let mut stay = Vec::with_capacity(standing.len());
    for (stands, shown_at) in standing.iter().zip(&stands_as) {
        let Some((at, shown)) = shown_at.and_then(|at| base.get(at).map(|shown| (at, shown)))
        else {
            stay.push(Some(stands.clone()));
            continue;
        };
        let sent = pairs.iter().position(|pair| *pair == Some(at));
        stay.push(match sent.and_then(|sent| built.get(sent)) {
            Some(sent) => Some(value((stands, shown, sent), &at_node(path, shown))?),
            None => None,
        });
    }
    let new = pairs
        .iter()
        .enumerate()
        .filter(|(_, pair)| pair.is_none())
        .map(|(at, _)| at)
        .collect();
    Ok((stay, new))
}

/// Returns for each node of `standing` the node of `base` a reader was shown of
/// it, `None` for one it was not shown.
///
/// # Errors
///
/// Returns the node of `base` that no standing one holds.
fn placed<'b>(standing: &[Value], base: &'b [Value]) -> Result<Vec<Option<usize>>, &'b Value> {
    let mut stands_as: Vec<Option<usize>> = vec![None; standing.len()];
    for (at, shown) in base.iter().enumerate() {
        let place = |named: bool| {
            standing.iter().zip(&stands_as).position(|(stands, taken)| {
                taken.is_none()
                    && class(stands) == class(shown)
                    && node_id(stands) == node_id(shown)
                    && holds(stands, shown, named)
            })
        };
        let place = place(true).or_else(|| place(false)).ok_or(shown)?;
        if let Some(place) = stands_as.get_mut(place) {
            *place = Some(at);
        }
    }
    Ok(stands_as)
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
    let mut pairs: Vec<Option<usize>> = Vec::with_capacity(built.len());
    for sent in built {
        let equal = base
            .iter()
            .enumerate()
            .position(|(at, shown)| !pairs.contains(&Some(at)) && same(shown, sent));
        pairs.push(equal);
    }
    let hides = |at: usize| {
        let stands = stands_as.iter().position(|shown| *shown == Some(at));
        let stands = stands.and_then(|place| standing.get(place));
        stands
            .zip(base.get(at))
            .is_none_or(|(stands, shown)| !holds(shown, stands, true))
    };
    for sent in built {
        let shown: Vec<usize> = base
            .iter()
            .enumerate()
            .filter(|(at, shown)| !pairs.contains(&Some(*at)) && kind(shown) == kind(sent))
            .map(|(at, _)| at)
            .collect();
        let new: Vec<usize> = built
            .iter()
            .enumerate()
            .zip(&pairs)
            .filter(|((_, new), pair)| pair.is_none() && kind(new) == kind(sent))
            .map(|((at, _), _)| at)
            .collect();
        match (shown.as_slice(), new.as_slice()) {
            ([], _) | (_, []) => {}
            ([shown], [new]) => {
                if let Some(pair) = pairs.get_mut(*new) {
                    *pair = Some(*shown);
                }
            }
            (several, _) if several.iter().any(|at| hides(*at)) => {
                return Err(Unclear::Several {
                    path: at_node(path, sent),
                });
            }
            _ => {}
        }
    }
    Ok(pairs)
}

/// Merges the member `contacts` at `path`, a version that has none holding no
/// contact; `None` as [`contacts`] says it, and where a list holds no nodes.
fn of_contacts(
    (standing, base, built): (&Value, Option<&Value>, Option<&Value>),
    path: &str,
) -> Result<Option<Vec<Value>>, Unclear> {
    let items = |member: Option<&Value>| match member {
        None => Some(Vec::new()),
        Some(Value::Array(items)) if nodes(items) => Some(items.clone()),
        Some(_) => None,
    };
    match (items(Some(standing)), items(base), items(built)) {
        (Some(stands), Some(shown), Some(sent)) => contacts((&stands, &shown, &sent), path),
        _ => Ok(None),
    }
}

/// Merges the contacts of a party at `path`, address by address.
///
/// How the addresses are spread over contacts is no part of what a mapping
/// shows: one contact may hold them all, or each its own. So an address stays in
/// the contact it stands in, a contact goes with its last address, and a new
/// address joins a contact that says no more than its own does.
///
/// `None` when the contacts say something themselves that changed, which makes
/// them nodes as any other.
fn contacts(
    (standing, base, built): (&[Value], &[Value], &[Value]),
    path: &str,
) -> Result<Option<Vec<Value>>, Unclear> {
    let mut shells = base.iter().chain(built).map(shell);
    if let Some(first) = shells.next()
        && !shells.all(|other| same(&first, &other))
    {
        return Ok(None);
    }
    let spread = |contacts: &[Value]| -> Vec<(usize, Value)> {
        contacts
            .iter()
            .enumerate()
            .flat_map(|(at, contact)| addresses(contact).iter().map(move |one| (at, one.clone())))
            .collect()
    };
    let apart = |spread: &[(usize, Value)]| -> Vec<Value> {
        spread.iter().map(|(_, address)| address.clone()).collect()
    };
    let (stands, sent) = (spread(standing), spread(built));
    let sent_nodes = apart(&sent);
    let (stay, new) = lined_up(
        (&apart(&stands), &apart(&spread(base)), &sent_nodes),
        &format!("{path}/addresses"),
    )?;
    let mut merged: Vec<(Value, Vec<Value>)> = standing
        .iter()
        .map(|contact| (contact.clone(), Vec::new()))
        .collect();
    for ((contact, _), address) in stands.iter().zip(stay) {
        if let Some((_, addresses)) = merged.get_mut(*contact) {
            addresses.extend(address);
        }
    }
    merged.retain(|(contact, left)| !left.is_empty() || addresses(contact).is_empty());
    for at in new {
        let Some((contact, address)) = sent.get(at) else {
            continue;
        };
        let Some(contact) = built.get(*contact) else {
            continue;
        };
        let joined = merged
            .iter_mut()
            .find(|(stands, _)| same(&shell(stands), &shell(contact)));
        match joined {
            Some((_, addresses)) => addresses.push(address.clone()),
            None => merged.push((contact.clone(), vec![address.clone()])),
        }
    }
    let merged = merged.into_iter().map(|(mut contact, addresses)| {
        if let Value::Object(members) = &mut contact
            && !addresses.is_empty()
        {
            members.insert(String::from("addresses"), Value::Array(addresses));
        }
        contact
    });
    Ok(Some(merged.collect()))
}

/// The addresses `contact` holds.
fn addresses(contact: &Value) -> &[Value] {
    contact
        .get("addresses")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// What `contact` says beside its addresses.
fn shell(contact: &Value) -> Value {
    let mut shell = contact.clone();
    if let Value::Object(members) = &mut shell {
        members.remove("addresses");
    }
    shell
}

/// Returns what stays of the member `standing` when a reader took out all it was
/// shown of it, `None` when nothing does. A node that is taken out goes with all
/// it holds.
///
/// # Errors
///
/// Returns [`Unclear::Unfound`] when `standing` lacks a node `base` shows.
fn without(standing: &Value, base: &Value, path: &str) -> Result<Option<Value>, Unclear> {
    match (standing, base) {
        (Value::Array(stands), Value::Array(shown)) if nodes(stands) && nodes(shown) => {
            let rest = list((stands, shown, &[]), path)?;
            Ok((!rest.is_empty()).then_some(Value::Array(rest)))
        }
        (Value::Object(stands), Value::Object(shown)) if !is_data_value(standing) => {
            let mut rest = stands.clone();
            let mut left = false;
            for (key, stands) in stands {
                if !stands.is_array() && node_id(stands).is_none() || OWN.contains(&key.as_str()) {
                    continue;
                }
                let kept = match shown.get(key) {
                    Some(shown) => without(stands, shown, &format!("{path}/{key}"))?,
                    None => Some(stands.clone()),
                };
                if let Some(kept) = kept {
                    left = true;
                    rest.insert(key.clone(), kept);
                } else {
                    rest.remove(key);
                }
            }
            Ok(left.then_some(Value::Object(rest)))
        }
        _ => Ok(None),
    }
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
    fn addresses_merge_whatever_contact_they_stand_in() {
        let mut standing = person(&[], &[address("A 1", Some("home"))]);
        let other = person(&[], &[address("B 2", Some("work"))]);
        let contacts = standing["contacts"].as_array_mut().expect("contacts");
        contacts.push(other["contacts"][0].clone());
        standing["contacts"][1]["time_validity"] = json!({"_type": "DV_INTERVAL"});
        let base = person(&[], &[address("A 1", None), address("B 2", None)]);
        assert_eq!(Ok(standing.clone()), merged(&standing, &base, &base));
        let built = person(&[], &[address("A 1", None), address("C 3", None)]);
        let mut expected = standing.clone();
        expected["contacts"][1]["addresses"] = json!([address("C 3", Some("work"))]);
        assert_eq!(Ok(expected), merged(&standing, &base, &built));
        let built = person(&[], &[address("B 2", None)]);
        let mut expected = standing.clone();
        expected["contacts"]
            .as_array_mut()
            .expect("contacts")
            .remove(0);
        assert_eq!(
            Ok(expected),
            merged(&standing, &base, &built),
            "a contact goes with its last address"
        );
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
