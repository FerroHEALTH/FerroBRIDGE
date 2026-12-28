// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The nodes of an entry as canonical JSON: what one says, what is left of it without
//! what no read shows, and the way to one below it.

use openehr_mapping_core::index::matching::archetype_release_version;
use openehr_mapping_core::index::matching::node_id_matches;
use serde_json::Value as Json;

use super::super::merge::node_id;
use super::Below;
use super::Unread;

/// The members of a node that say nothing a read shows of what the node is about.
const APART: [&str; 5] = ["uid", "links", "feeder_audit", "archetype_details", "name"];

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
pub(super) fn rest_of<'p>(path: &'p str, at: &str) -> Option<&'p str> {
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

/// Returns what `node` says at `path`: the code of each text there, or its words, and the
/// instant of a time.
pub(super) fn said_at(node: &Json, path: &str) -> Vec<String> {
    let mut found = vec![node];
    for step in path.split('/').skip(1) {
        let (attribute, id) = step.split_once('[').unwrap_or((step, ""));
        let id = id.trim_end_matches(']');
        found = found
            .into_iter()
            .filter_map(|node| node.get(attribute))
            .flat_map(|held| {
                held.as_array()
                    .map_or_else(|| vec![held], |all| all.iter().collect())
            })
            .filter(|node| id.is_empty() || node_id_matches(id, node_id(node)))
            .collect();
    }
    let text = |value: &Json, at: &str| value.pointer(at).and_then(Json::as_str).map(str::to_owned);
    found
        .into_iter()
        .filter_map(|node| {
            let value = node
                .get("value")
                .filter(|value| value.is_object())
                .unwrap_or(node);
            let code = text(value, "/defining_code/code_string");
            let system = text(value, "/defining_code/terminology_id/value");
            system.zip(code).map_or_else(
                || text(value, "/value").map(|words| words.trim().to_owned()),
                |(system, code)| Some(format!("{system}::{code}")),
            )
        })
        .collect()
}
