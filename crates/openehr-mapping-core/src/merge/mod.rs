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

mod alike;

use core::str::FromStr as _;

use openehr_rm::v1_2::paths::RmPath;
use serde_json::Map;
use serde_json::Value;

use self::alike::at_node;
use self::alike::class;
use self::alike::ends;
use self::alike::holds;
use self::alike::is_structure;
use self::alike::node_id;
use self::alike::nodes;
use self::alike::paired;
use self::alike::placed;
use self::alike::same;
use crate::index::WebTemplateIndex;

/// The members a run writes by itself, which no reader changed: the standing
/// ones stay, and a caller that needs others sets them.
const OWN: [&str; 4] = ["uid", "archetype_details", "links", "feeder_audit"];

/// The members of one JSON object.
type Members = Map<String, Value>;

/// Whether the definition allows one node at a path, by attribute and node id, where the
/// node above it stands.
type AllowsOne<'a> = &'a dyn Fn(&str) -> bool;

/// A change that cannot be told apart from another one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Unclear {
    /// A node that was sent may be one that stands, corrected, or another one,
    /// and the one that stands holds more than its reader was shown.
    #[error(
        "what was sent for {path} may be a node that stands there or a new one, and one that stands there holds more than was shown; take that one out in one update and add the new one in the next"
    )]
    Several {
        /// The path of the nodes, by attribute and node id.
        path: String,
    },
    /// An address or a number that was sent may be one that stands with an end to
    /// its period, corrected: a new one has not the end of the old one.
    #[error(
        "what was sent for {path} may be an address or a number that stands there with an end to its period, and such a one cannot be changed over FHIR; leave it out, or correct it in the CDR; a new one goes in the next update"
    )]
    Ended {
        /// The path of the addresses, by attribute and node id.
        path: String,
    },
    /// Some of several addresses or numbers that were shown alike were left out, and
    /// what stands around them differs, such as the end of a period.
    #[error(
        "the record holds what was sent for {path} more than once, and not each says the same beside it, such as whether it has ended. What was sent does not tell which one to take out: leave all of them out in one update, and send the one that holds in the next"
    )]
    Twice {
        /// The path of the addresses, by attribute and node id.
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

/// Returns `standing` with the changes that lead from `base` to `built`, parties or
/// compositions of the template `index`.
///
/// `base` and `built` come from runs of one instant, so a time a run filled in
/// is no change. An element that `index` allows once is that element whatever name its
/// instance has (openEHR RM 1.1.0, Common IM, `LOCATABLE.name`).
///
/// # Errors
///
/// Returns [`Unclear`] when a change cannot be told to belong to one node: a
/// guess could move what no reader was shown to another one.
pub fn merged(
    index: &WebTemplateIndex,
    (standing, base, built): (&Value, &Value, &Value),
) -> Result<Value, Unclear> {
    let one = |path: &str| RmPath::from_str(path).is_ok_and(|path| index.allows_one(&path));
    value((standing, base, built), "", &one)
}

/// Merges one value at `path`.
fn value(
    (standing, base, built): (&Value, &Value, &Value),
    path: &str,
    one: AllowsOne<'_>,
) -> Result<Value, Unclear> {
    if same(base, built) {
        return Ok(standing.clone());
    }
    match (standing, base, built) {
        (Value::Object(stands), Value::Object(shown), Value::Object(sent))
            if is_structure(standing) && is_structure(base) && is_structure(built) =>
        {
            if class(base) == class(built) && class(standing) == class(built) {
                return members((stands, shown, sent), path, one).map(Value::Object);
            }
            if holds(base, standing, true) {
                return Ok(built.clone());
            }
            Err(Unclear::Occupied {
                path: path.to_owned(),
            })
        }
        (Value::Array(stands), Value::Array(shown), Value::Array(sent))
            if [stands, shown, sent].iter().all(|items| nodes(items)) =>
        {
            list((stands, shown, sent), path, one).map(Value::Array)
        }
        (Value::Array(stands), Value::Array(shown), Value::Array(sent)) => {
            values((stands, shown, sent), path).map(Value::Array)
        }
        _ => Ok(built.clone()),
    }
}

/// Merges the members of one structure at `path`.
fn members(
    (standing, base, built): (&Members, &Members, &Members),
    path: &str,
    one: AllowsOne<'_>,
) -> Result<Members, Unclear> {
    let mut merged = Members::new();
    for (key, stands) in standing {
        let at = format!("{path}/{key}");
        if key == "contacts"
            && let Some(kept) = of_contacts((stands, base.get(key), built.get(key)), &at, one)?
        {
            if !kept.is_empty() {
                merged.insert(key.clone(), Value::Array(kept));
            }
            continue;
        }
        let kept = match (base.get(key), built.get(key)) {
            _ if OWN.contains(&key.as_str()) => Some(stands.clone()),
            (None, None) => Some(stands.clone()),
            (Some(shown), None) => without(stands, shown, &at, one)?,
            (Some(shown), Some(sent)) => Some(value((stands, shown, sent), &at, one)?),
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
        (Value::Array(stands), Value::Array(sent)) => {
            values((stands, &[], sent), &path).map(Value::Array)
        }
        _ if same(standing, sent) => Ok(standing.clone()),
        _ => Err(Unclear::Occupied { path }),
    }
}

/// Merges a list at `path` whose items are values and no nodes, such as the
/// participations of an event context: an item that was taken out goes, a new one
/// is added, and every other stands where it stood.
fn values(
    (standing, base, built): (&[Value], &[Value], &[Value]),
    path: &str,
) -> Result<Vec<Value>, Unclear> {
    let stands_as = placed(standing, base).map_err(|_shown| Unclear::Unfound {
        path: path.to_owned(),
    })?;
    let mut new: Vec<&Value> = built.iter().collect();
    let mut merged = Vec::with_capacity(standing.len());
    for (stands, shown) in standing.iter().zip(stands_as) {
        let Some(shown) = shown.and_then(|at| base.get(at)) else {
            merged.push(stands.clone());
            continue;
        };
        if let Some(at) = new.iter().position(|sent| same(shown, sent)) {
            new.remove(at);
            merged.push(stands.clone());
        }
    }
    merged.extend(new.into_iter().cloned());
    Ok(merged)
}

/// Merges the nodes of one list at `path`, in the order they stand, the new
/// ones after them.
fn list(
    (standing, base, built): (&[Value], &[Value], &[Value]),
    path: &str,
    one: AllowsOne<'_>,
) -> Result<Vec<Value>, Unclear> {
    let (stay, new) = lined_up((standing, base, built), path, one)?;
    let new = new.into_iter().filter_map(|at| built.get(at)).cloned();
    Ok(stay.into_iter().flatten().chain(new).collect())
}

/// Returns what becomes of each node of `standing`, `None` for one that was
/// taken out, and the places in `built` of the new ones.
///
/// An element that stands without a value, such as one with a null flavour alone,
/// gives way to a new one of its kind: it says that the value is not known, and
/// now it is.
fn lined_up(
    (standing, base, built): (&[Value], &[Value], &[Value]),
    path: &str,
    one: AllowsOne<'_>,
) -> Result<(Vec<Option<Value>>, Vec<usize>), Unclear> {
    let stands_as = placed(standing, base).map_err(|shown| Unclear::Unfound {
        path: at_node(path, shown),
    })?;
    let pairs = paired((standing, base, built), &stands_as, path, one)?;
    let mut stay = Vec::with_capacity(standing.len());
    for (stands, shown_at) in standing.iter().zip(&stands_as) {
        let Some((at, shown)) = shown_at.and_then(|at| base.get(at).map(|shown| (at, shown)))
        else {
            stay.push(Some(stands.clone()));
            continue;
        };
        let sent = pairs.iter().position(|pair| *pair == Some(at));
        stay.push(match sent.and_then(|sent| built.get(sent)) {
            Some(sent) => Some(value((stands, shown, sent), &at_node(path, shown), one)?),
            None => None,
        });
    }
    let mut new = Vec::new();
    for (at, sent) in built.iter().enumerate() {
        if pairs.get(at).is_some_and(Option::is_some) {
            continue;
        }
        let empty = stay.iter().position(|stands| {
            stands
                .as_ref()
                .is_some_and(|stands| is_empty_element(stands, sent))
        });
        match empty.and_then(|empty| stay.get_mut(empty)) {
            Some(stands) => *stands = Some(sent.clone()),
            None => new.push(at),
        }
    }
    Ok((stay, new))
}

/// Whether `standing` is an element of the kind of `sent` that holds no value.
fn is_empty_element(standing: &Value, sent: &Value) -> bool {
    class(standing) == "ELEMENT"
        && class(sent) == "ELEMENT"
        && node_id(standing) == node_id(sent)
        && standing.get("value").is_none_or(Value::is_null)
}

/// Merges the member `contacts` at `path`, a version that has none holding no
/// contact; `None` as [`contacts`] says it, and where a list holds no nodes.
fn of_contacts(
    (standing, base, built): (&Value, Option<&Value>, Option<&Value>),
    path: &str,
    one: AllowsOne<'_>,
) -> Result<Option<Vec<Value>>, Unclear> {
    let items = |member: Option<&Value>| match member {
        None => Some(Vec::new()),
        Some(Value::Array(items)) if nodes(items) => Some(items.clone()),
        Some(_) => None,
    };
    match (items(Some(standing)), items(base), items(built)) {
        (Some(stands), Some(shown), Some(sent)) => contacts((&stands, &shown, &sent), path, one),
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
/// What a contact says beside its addresses, such as the period it is valid, was
/// said of the address that stood in it. So a changed address in a contact that
/// says more than was shown is refused: a new address has not the start or the end
/// of the old one.
///
/// `None` when the contacts say something themselves that changed, which makes
/// them nodes as any other.
fn contacts(
    (standing, base, built): (&[Value], &[Value], &[Value]),
    path: &str,
    one: AllowsOne<'_>,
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
    let (stands_nodes, base_nodes) = (apart(&stands), apart(&spread(base)));
    let shells: Vec<Value> = stands
        .iter()
        .filter_map(|(contact, _)| standing.get(*contact).map(shell))
        .collect();
    if let Some(twice) = left_out_of_several((&stands_nodes, &shells), &base_nodes, &sent_nodes) {
        return Err(Unclear::Twice {
            path: at_node(&format!("{path}/addresses"), twice),
        });
    }
    let (stay, new) = lined_up(
        (&stands_nodes, &base_nodes, &sent_nodes),
        &format!("{path}/addresses"),
        one,
    )
    .map_err(|unclear| {
        let shown = placed(&stands_nodes, &base_nodes).unwrap_or_default();
        let ended = stands.iter().zip(shown).any(|((contact, _), shown)| {
            let shown = shown.and_then(|at| base_nodes.get(at));
            standing.get(*contact).is_some_and(ends)
                && shown.is_some_and(|shown| !sent_nodes.iter().any(|sent| same(shown, sent)))
        });
        match unclear {
            Unclear::Several { path } if ended => Unclear::Ended { path },
            unclear => unclear,
        }
    })?;
    let mut merged: Vec<(Value, Vec<Value>)> = standing
        .iter()
        .map(|contact| (contact.clone(), Vec::new()))
        .collect();
    let shown = base.first().map(shell);
    for ((contact, stood), address) in stands.iter().zip(stay) {
        let changed = address.as_ref().is_some_and(|address| address != stood);
        let hides = standing.get(*contact).is_some_and(|contact| {
            shown
                .as_ref()
                .is_some_and(|shown| !holds(shown, &shell(contact), false))
        });
        if changed && hides {
            let path = at_node(&format!("{path}/addresses"), stood);
            return Err(if standing.get(*contact).is_some_and(ends) {
                Unclear::Ended { path }
            } else {
                Unclear::Several { path }
            });
        }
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

/// Returns the first address of `base` that stands in contacts, `shells` for each of
/// `standing`, which differ, and of which `sent` holds some and fewer.
///
/// Which of them went is not told, since a mapping shows what a contact says and never
/// writes it. When all of them went, there is nothing to tell apart.
fn left_out_of_several<'b>(
    (standing, shells): (&[Value], &[Value]),
    base: &'b [Value],
    sent: &[Value],
) -> Option<&'b Value> {
    let stands_as = placed(standing, base).ok()?;
    base.iter().find(|address| {
        let of = |list: &[Value]| list.iter().filter(|one| same(one, address)).count();
        let mut around = shells.iter().zip(&stands_as).filter_map(|(shell, shown)| {
            let shown = shown.and_then(|at| base.get(at))?;
            same(shown, address).then_some(shell)
        });
        let first = around.next();
        let differ = around.any(|other| first.is_some_and(|first| !same(first, other)));
        differ && (1..of(base)).contains(&of(sent))
    })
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
fn without(
    standing: &Value,
    base: &Value,
    path: &str,
    one: AllowsOne<'_>,
) -> Result<Option<Value>, Unclear> {
    match (standing, base) {
        (Value::Array(stands), Value::Array(shown)) if nodes(stands) && nodes(shown) => {
            let rest = list((stands, shown, &[]), path, one)?;
            Ok((!rest.is_empty()).then_some(Value::Array(rest)))
        }
        (Value::Array(stands), Value::Array(shown)) => {
            let rest = values((stands, shown, &[]), path)?;
            Ok((!rest.is_empty()).then_some(Value::Array(rest)))
        }
        (Value::Object(stands), Value::Object(shown)) if is_structure(standing) => {
            let mut rest = stands.clone();
            let mut left = false;
            for (key, stands) in stands {
                if !stands.is_array() && !is_structure(stands) || OWN.contains(&key.as_str()) {
                    continue;
                }
                let kept = match shown.get(key) {
                    Some(shown) => without(stands, shown, &format!("{path}/{key}"), one)?,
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Unclear, Value};

    /// Merges three versions of a definition that allows any node several times.
    fn merged(standing: &Value, base: &Value, built: &Value) -> Result<Value, Unclear> {
        super::value((standing, base, built), "", &|_path| false)
    }

    /// An element `id` holding `text`, with `more` beside its value.
    fn element(id: &str, text: &str) -> Value {
        json!({"_type": "ELEMENT", "archetype_node_id": id,
               "name": {"_type": "DV_TEXT", "value": id},
               "value": {"_type": "DV_TEXT", "value": text}})
    }

    /// An address of `line`, with the usage `usage` when one stands.
    fn address(line: &str, usage: Option<&str>) -> Value {
        let mut items = vec![element("id14", line), element("id16", "Wisselstede")];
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
    fn a_renamed_element_is_changed_only_where_the_definition_allows_one() {
        let named = |id: &str, text: &str| {
            let mut element = element(id, text);
            element["name"]["value"] = json!("A name of its own");
            element
        };
        let one = |path: &str| path == "/details/items[id4]";
        for (id, once) in [("id4", true), ("id3", false)] {
            let standing = person(&[named(id, "before")], &[]);
            let base = person(&[element(id, "before")], &[]);
            let built = person(&[element(id, "after")], &[]);
            let merged = super::value((&standing, &base, &built), "", &one);
            if once {
                assert_eq!(Ok(person(&[named(id, "after")], &[])), merged);
            } else {
                assert!(matches!(merged, Err(Unclear::Several { .. })), "{merged:?}");
            }
        }
    }

    #[test]
    fn a_value_gives_an_element_that_stood_without_one() {
        let mut unknown = element("id5", "");
        let members = unknown.as_object_mut().expect("an element");
        members.remove("value");
        members.insert(
            String::from("null_flavour"),
            json!({"_type": "DV_CODED_TEXT"}),
        );
        let number = element("id3", "SYN-1");
        let standing = person(&[unknown, number.clone()], &[]);
        let base = person(std::slice::from_ref(&number), &[]);
        let built = person(&[number.clone(), element("id5", "female")], &[]);
        let expected = person(&[element("id5", "female"), number], &[]);
        assert_eq!(Ok(expected), merged(&standing, &base, &built));
        assert_eq!(Ok(standing.clone()), merged(&standing, &base, &base));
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
            Err(Unclear::Several { path }) if path == "/contacts/addresses[id12]"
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
        let built = person(&[], &[address("C 3", None), address("B 2", None)]);
        let mut expected = standing.clone();
        expected["contacts"][0]["addresses"] = json!([address("C 3", Some("home"))]);
        assert_eq!(Ok(expected), merged(&standing, &base, &built));
        let built = person(&[], &[address("A 1", None), address("C 3", None)]);
        assert!(
            matches!(
                merged(&standing, &base, &built),
                Err(Unclear::Several { path }) if path == "/contacts/addresses[id12]"
            ),
            "a new address has not the period of the old one"
        );
        let mut ended = standing.clone();
        ended["contacts"][1]["time_validity"]["upper"] =
            json!({"_type": "DV_DATE", "value": "2019"});
        assert!(matches!(
            merged(&ended, &base, &built),
            Err(Unclear::Ended { path }) if path == "/contacts/addresses[id12]"
        ));
        let built_first = person(&[], &[address("C 3", None), address("B 2", None)]);
        assert!(
            merged(&ended, &base, &built_first).is_ok(),
            "the one that ended was sent as it was shown"
        );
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

    /// A patient lives at an old address again: one contact has ended and one holds.
    #[test]
    fn one_of_two_equal_addresses_goes_only_when_it_is_told_which() {
        let of = |ended: &[bool]| {
            let mut person = person(&[], &[address("A 1", None)]);
            let contact = person["contacts"][0].clone();
            let contacts = ended.iter().map(|ended| {
                let mut contact = contact.clone();
                if *ended {
                    contact["time_validity"] = json!({"_type": "DV_INTERVAL",
                        "upper": {"_type": "DV_DATE", "value": "2019"}});
                }
                contact
            });
            person["contacts"] = contacts.collect();
            person
        };
        let base = of(&[false, false]);
        for order in [[true, false], [false, true]] {
            let standing = of(&order);
            assert_eq!(Ok(standing.clone()), merged(&standing, &base, &base));
            assert!(
                matches!(
                    merged(&standing, &base, &of(&[false])),
                    Err(Unclear::Twice { path }) if path == "/contacts/addresses[id12]"
                ),
                "{order:?}"
            );
            let none = person(&[], &[]);
            assert_eq!(
                Ok(none.clone()),
                merged(&standing, &base, &none),
                "both went"
            );
        }
        let alike = of(&[true, true]);
        assert_eq!(
            Ok(of(&[true])),
            merged(&alike, &base, &of(&[false])),
            "either is the same"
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

    /// A reaction to `substance`, with the severity a reader is not shown.
    fn reaction(substance: &str, severity: Option<&str>) -> Value {
        let mut items = vec![element("id31", substance)];
        items.extend(severity.map(|severity| element("id32", severity)));
        json!({"_type": "CLUSTER", "archetype_node_id": "id30",
               "name": {"_type": "DV_TEXT", "value": "Reaction"}, "items": items})
    }

    #[test]
    fn another_thing_never_takes_what_the_first_one_held() {
        let standing = person(&[reaction("latex", Some("severe"))], &[]);
        let base = person(&[reaction("latex", None)], &[]);
        let built = person(&[reaction("pollen", None)], &[]);
        assert!(matches!(
            merged(&standing, &base, &built),
            Err(Unclear::Several { .. })
        ));
        assert_eq!(Ok(built.clone()), merged(&base, &base, &built));
    }

    #[test]
    fn a_new_thing_is_compared_with_the_one_it_may_be_and_no_other() {
        let with = |substance: &str, sign: &str, severity: Option<&str>| {
            let mut reaction = reaction(substance, severity);
            let items = reaction["items"].as_array_mut().expect("the items");
            items.push(element("id33", sign));
            reaction
        };
        let (latex, shown) = (with("latex", "rash", None), with("pollen", "rash", None));
        let standing = person(
            &[latex.clone(), with("pollen", "rash", Some("severe"))],
            &[],
        );
        let base = person(&[latex.clone(), shown], &[]);
        let built = person(&[latex, with("dust", "cough", None)], &[]);
        assert!(matches!(
            merged(&standing, &base, &built),
            Err(Unclear::Several { .. })
        ));
    }

    #[test]
    fn one_of_two_that_look_alike_is_not_guessed() {
        let (severe, mild) = (
            reaction("latex", Some("severe")),
            reaction("latex", Some("mild")),
        );
        let shown = reaction("latex", None);
        let standing = person(&[severe, mild], &[]);
        let base = person(&[shown.clone(), shown.clone()], &[]);
        assert!(matches!(
            merged(&standing, &base, &person(&[shown], &[])),
            Err(Unclear::Several { .. })
        ));
        assert_eq!(Ok(standing.clone()), merged(&standing, &base, &base));
    }

    #[test]
    fn a_list_of_values_keeps_those_that_were_not_shown() {
        let with = |names: &[&str]| {
            let items: Vec<Value> = names
                .iter()
                .map(|name| json!({"_type": "PARTICIPATION", "performer": {"name": name}}))
                .collect();
            json!({"_type": "EVENT_CONTEXT", "participations": items})
        };
        assert_eq!(
            Ok(with(&["hidden", "kept", "new"])),
            merged(
                &with(&["gone", "hidden", "kept"]),
                &with(&["gone", "kept"]),
                &with(&["kept", "new"])
            )
        );
    }

    #[test]
    fn a_time_a_run_filled_in_is_no_change() {
        let event = |time: &str, text: &str| {
            json!({"_type": "POINT_EVENT", "archetype_node_id": "id5",
                   "name": {"_type": "DV_TEXT", "value": "Event"},
                   "time": {"_type": "DV_DATE_TIME", "value": time},
                   "data": {"_type": "ITEM_TREE", "archetype_node_id": "id6",
                            "name": {"_type": "DV_TEXT", "value": "Data"},
                            "items": [element("id7", text)]}})
        };
        let of = |event: Value| json!({"_type": "HISTORY", "archetype_node_id": "id4", "events": [event]});
        assert_eq!(
            Ok(of(event("2026-01-02T08:00:00Z", "new"))),
            merged(
                &of(event("2026-01-02T08:00:00Z", "old")),
                &of(event("2026-12-25T12:00:00Z", "old")),
                &of(event("2026-12-25T12:00:00Z", "new"))
            )
        );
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
