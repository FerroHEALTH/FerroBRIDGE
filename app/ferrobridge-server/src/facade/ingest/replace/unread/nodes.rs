// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The nodes of an entry as canonical JSON: what one says, what is left of it without
//! what no read shows, and the way to one below it.

use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::matching::archetype_release_version;
use openehr_mapping_core::index::matching::node_id_matches;
use openehr_rm::v1_2::paths::RmPath;
use serde_json::Value as Json;

use super::super::merge::node_id;
use super::Below;
use super::Unread;
use crate::facade::engine::entry::same;

/// The members of a node that say nothing a read shows of what the node is about.
pub(super) const APART: [&str; 5] = ["uid", "links", "feeder_audit", "archetype_details", "name"];

/// The class `node` states, empty for one that states none.
pub(super) fn class(node: &Json) -> &str {
    node.get("_type").and_then(Json::as_str).unwrap_or_default()
}

/// Returns the path of `way` down `node`, each step with the id of the node there.
pub(super) fn spelled(node: &Json, way: &[String]) -> String {
    let mut path = String::new();
    let mut held = Some(node);
    for step in way {
        held = held.and_then(|held| match held.as_array() {
            Some(items) => items.get(step.parse::<usize>().ok()?),
            None => held.get(step),
        });
        if step.parse::<usize>().is_err() {
            path.push('/');
            path.push_str(step);
        }
        if let Some(id) = held.map(step_id).filter(|id| !id.is_empty()) {
            path.push('[');
            path.push_str(id);
            path.push(']');
        }
    }
    path
}

/// Returns the way to the element `path` names in `composition`: one, or that of each
/// element there without a value, whose null flavour the path of the value does not reach.
pub(super) fn ways(
    index: &WebTemplateIndex,
    composition: &Json,
    mut path: RmPath,
) -> Vec<Vec<String>> {
    let split =
        |pointer: &str| -> Vec<String> { pointer.split('/').skip(1).map(str::to_owned).collect() };
    let is_value = |path: &RmPath| {
        path.segments
            .last()
            .is_some_and(|last| last.attribute == "value")
    };
    if let Some(one) = index.navigator().instances(composition, &path).first() {
        let mut way = split(&one.pointer());
        if is_value(&path) {
            way.pop();
        }
        return vec![way];
    }
    if !is_value(&path) {
        return Vec::new();
    }
    path.segments.pop();
    index
        .navigator()
        .instances(composition, &path)
        .iter()
        .filter(|element| element.value().get("value").is_none_or(Json::is_null))
        .map(|element| split(&element.pointer()))
        .collect()
}

/// Returns `unread` by the step of its way at `depth`, in the order of the ways.
pub(super) fn grouped<'a, 'u>(
    unread: &'a [&'u Unread],
    depth: usize,
) -> Vec<(&'a str, Vec<&'u Unread>)> {
    let mut groups: Vec<(&str, Vec<&Unread>)> = Vec::new();
    for &one in unread {
        let Some(step) = one.way.get(depth) else {
            continue;
        };
        match groups.iter_mut().find(|(name, _)| name == step) {
            Some((_, group)) => group.push(one),
            None => groups.push((step, vec![one])),
        }
    }
    groups
}

/// Returns `held` with no content but what is unread below it.
pub(super) fn alone(held: &Json, (unread, depth): Below<'_, '_>) -> Json {
    if unread.iter().any(|one| one.way.len() <= depth) {
        return held.clone();
    }
    let groups = grouped(unread, depth);
    let next = depth.saturating_add(1);
    let below = |step: &str| groups.iter().find(|(name, _)| *name == step);
    match held {
        Json::Object(members) => {
            let is_content = |member: &Json| {
                !node_id(member).is_empty()
                    || member
                        .as_array()
                        .is_some_and(|all| all.iter().any(|one| !node_id(one).is_empty()))
            };
            let kept = members.iter().filter_map(|(name, member)| {
                let member = match below(name) {
                    Some((_, unread)) => alone(member, (unread.as_slice(), next)),
                    None if is_content(member) => return None,
                    None => member.clone(),
                };
                Some((name.clone(), member))
            });
            Json::Object(kept.collect())
        }
        Json::Array(items) => {
            let kept = items.iter().enumerate().filter_map(|(place, item)| {
                let (_, unread) = below(&place.to_string())?;
                Some(alone(item, (unread.as_slice(), next)))
            });
            Json::Array(kept.collect())
        }
        other => other.clone(),
    }
}

/// Returns `node` without [`APART`], at any depth, and without what is empty.
pub(super) fn bare(node: &Json) -> Json {
    match node {
        Json::Object(members) => {
            let is_node = !node_id(node).is_empty();
            let kept = members
                .iter()
                .filter(|(name, _)| !is_node || !APART.contains(&name.as_str()))
                .map(|(name, member)| (name.clone(), bare(member)))
                .filter(|(_, member)| {
                    !member.is_null() && member.as_array().is_none_or(|all| !all.is_empty())
                });
            Json::Object(kept.collect())
        }
        Json::Array(items) => {
            let kept = items.iter().filter(|item| !item.is_null());
            Json::Array(kept.map(bare).collect())
        }
        other => other.clone(),
    }
}

/// Whether a value of an element stands in `node`.
pub(super) fn says_something(node: &Json) -> bool {
    match node {
        Json::Object(members) => {
            (class(node) == "ELEMENT" && members.contains_key("value"))
                || members.values().any(says_something)
        }
        Json::Array(items) => items.iter().any(says_something),
        _ => false,
    }
}

/// Returns the id of `node` as a template names it: an archetype without its release, which
/// data can carry.
pub(super) fn step_id(node: &Json) -> &str {
    let id = node_id(node);
    archetype_release_version(id)
        .and_then(|release| {
            let (_, minor) = release.split_once('.')?;
            id.strip_suffix(minor)?.strip_suffix('.')
        })
        .unwrap_or(id)
}

/// Returns what of `path` stands below the node `at`, both by node id, `None` for a path that
/// does not lead there. An archetype can stand with its release in one and without it in the
/// other.
pub(in crate::facade::ingest::replace) fn rest_of<'p>(path: &'p str, at: &str) -> Option<&'p str> {
    let mut rest = path;
    for wanted in at.split('/').skip(1) {
        let step = rest.strip_prefix('/')?;
        let end = step.find('/').unwrap_or(step.len());
        let (step, below) = step.split_at(end);
        let (attribute, id) = step.split_once('[').unwrap_or((step, ""));
        let (named, carried) = wanted.split_once('[').unwrap_or((wanted, ""));
        let (id, carried) = (id.trim_end_matches(']'), carried.trim_end_matches(']'));
        if attribute != named || !node_id_matches(id, carried) {
            return None;
        }
        rest = below;
    }
    Some(rest)
}

/// Returns `path` with each archetype in it named by its concept alone, without what a
/// specialisation adds behind a `-` (AM Release-2.x, Identification, §Archetype identifiers).
pub(super) fn general(path: &str) -> String {
    let steps = path.split('[').map(|step| {
        let (id, below) = step.split_once(']').unwrap_or((step, ""));
        let parts = id.strip_prefix("openEHR-").and_then(|_| {
            let (class, rest) = id.split_once('.')?;
            let (concept, version) = rest.split_once('.')?;
            let concept = concept.split('-').next().unwrap_or_default();
            Some(format!("{class}.{concept}.{version}]{below}"))
        });
        parts.unwrap_or_else(|| step.to_owned())
    });
    steps.collect::<Vec<_>>().join("[")
}

/// Returns `stood` under the name of `there`, whose place it takes: the name says whether the
/// value is the only one or one of several.
pub(super) fn under_name_of(there: &Json, stood: &Json) -> Json {
    let mut node = stood.clone();
    if let (Some(members), Some(name)) = (node.as_object_mut(), there.get("name")) {
        members.insert(String::from("name"), name.clone());
    }
    node
}

/// Whether `node` is an element that holds a value.
fn has_value(node: &Json) -> bool {
    class(node) == "ELEMENT" && node.get("value").is_some_and(|value| !value.is_null())
}

/// Whether `node` is an element without a value.
fn is_empty(node: &Json) -> bool {
    class(node) == "ELEMENT" && !has_value(node)
}

/// The nodes of one list, as they stand and as the update has them now.
#[derive(Debug, Clone, Copy)]
pub(super) struct Lists<'a> {
    /// Those that stand.
    pub(super) stands: &'a [Json],
    /// Those that were sent, with what stays put in their place.
    pub(super) sent: &'a [Json],
}

impl Lists<'_> {
    /// Returns the place in `sent` that is the own one of the value at `place` in `stands`, by the
    /// order of those `is_alike` holds of, when an element without a value was sent there now.
    pub(super) fn own_place(self, place: usize, is_alike: impl Fn(&Json) -> bool) -> Option<usize> {
        self.stands.get(place).filter(|stood| has_value(stood))?;
        let before = self.stands.iter().take(place).filter(|one| is_alike(one));
        let sent = self.sent.iter().enumerate();
        let mut alike = sent.filter(|(_, one)| is_alike(one));
        let (there, one) = alike.nth(before.count())?;
        (is_empty(one) && self.is_new(one)).then_some(there)
    }

    /// Returns the place in `sent` of the element that gives way to the value at `place` in
    /// `stands`: one that `is_alike` holds of and that has no value, its own one
    /// ([`Lists::own_place`]) before another.
    ///
    /// One that stood without a value already is the last to do so, since it is that one again.
    pub(super) fn gives_way(self, place: usize, is_alike: impl Fn(&Json) -> bool) -> Option<usize> {
        self.stands.get(place).filter(|stood| has_value(stood))?;
        let empty = || {
            let sent = self.sent.iter().enumerate();
            sent.filter(|(_, one)| is_empty(one) && is_alike(one))
        };
        self.own_place(place, &is_alike).or_else(|| {
            let first = empty().find(|(_, one)| self.is_new(one));
            first.or_else(|| empty().next()).map(|(place, _)| place)
        })
    }

    /// Whether as many of the elements `is_counted` holds of have a value in `sent` as in `stands`,
    /// so the update has filled every place there.
    pub(super) fn is_filled(self, is_counted: impl Fn(&Json) -> bool) -> bool {
        let valued = |list: &[Json]| {
            let counted = list.iter().filter(|one| is_counted(one));
            counted.filter(|one| has_value(one)).count()
        };
        valued(self.sent) >= valued(self.stands)
    }

    /// Whether `one` says something none of those that stand says.
    fn is_new(self, one: &Json) -> bool {
        !self.stands.iter().any(|held| same(held, one))
    }
}

#[cfg(test)]
mod tests {
    use super::general;

    #[test]
    fn a_specialised_archetype_is_named_by_its_concept() {
        let path = "/content[openEHR-EHR-INSTRUCTION.medication_order.v3]/activities[at0001]/description[at0002]/items";
        assert_eq!(
            format!("{path}[openEHR-EHR-CLUSTER.therapeutic_direction.v1]/items[at0067]"),
            general(&format!(
                "{path}[openEHR-EHR-CLUSTER.therapeutic_direction-one-two.v1]/items[at0067]"
            ))
        );
        assert_eq!("/protocol[at0005.1]", general("/protocol[at0005.1]"));
    }
}
