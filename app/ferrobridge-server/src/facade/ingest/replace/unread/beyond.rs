// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an entry holds that its template has no node for.
//!
//! A template can keep a slot open, so that an application records there what the template does not
//! spell out (AM Release-2.x, ADL 2, §Slots), such as the structured directions of an order (CKM
//! `medication_order.v3` `at0177`). The run that reads an entry walks the nodes of its template, so
//! it never names such content as unread. No specification governs what an update does to it: our
//! own design, the same as for any other element that no read shows.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is read as the canonical JSON it is committed in"
)]

use openehr_mapping_core::index::WebTemplateIndex;
use serde_json::Value as Json;

use super::super::mapped::unnamed;
use super::super::merge::node_id;
use super::nodes::APART;
use super::nodes::class;
use super::nodes::rest_of;
use super::nodes::spelled;

/// The classes of what a slot of an entry holds, and of what stands beside it (openEHR RM Data
/// Structures IM, `ITEM`). A tree or an event around them is content by what it holds alone.
const ITEMS: [&str; 2] = ["CLUSTER", "ELEMENT"];

/// Returns the way to each item of `composition` that `index` has no node for, at it or below it,
/// with its name. What stands below such an item goes and stays with it.
pub(super) fn beyond(index: &WebTemplateIndex, composition: &Json) -> Vec<(Vec<String>, String)> {
    let nodes = index.nodes().map(|node| unnamed(node.aql_path().as_str()));
    let nodes: Vec<String> = nodes.collect();
    let mut found = Vec::new();
    take(
        (nodes.as_slice(), composition),
        composition,
        &mut Vec::new(),
        &mut found,
    );
    found
}

/// Adds to `found` each item at or below `node`, which stands at `way` in the composition.
fn take(
    (nodes, composition): (&[String], &Json),
    node: &Json,
    way: &mut Vec<String>,
    found: &mut Vec<(Vec<String>, String)>,
) {
    if ITEMS.contains(&class(node)) {
        let path = spelled(composition, way);
        if !nodes.iter().any(|known| rest_of(known, &path).is_some()) {
            found.push((way.clone(), name_of(node_id(node))));
            return;
        }
    }
    let mut below = |step: String, member: &Json| {
        way.push(step);
        take((nodes, composition), member, way, found);
        way.pop();
    };
    match node {
        Json::Object(members) => {
            // The audit of a node has elements of its own, which say how it came about.
            let content = members
                .iter()
                .filter(|(name, member)| !APART.contains(&name.as_str()) && !member.is_string());
            for (name, member) in content {
                below(name.clone(), member);
            }
        }
        Json::Array(items) => {
            for (place, item) in items.iter().enumerate() {
                below(place.to_string(), item);
            }
        }
        _ => {}
    }
}

/// Returns the concept of the archetype `id` in words, and any other node id as it is.
///
/// The name the record gives the node can hold what a person typed, so it is never told.
fn name_of(id: &str) -> String {
    let concept = id.strip_prefix("openEHR-EHR-");
    let concept = concept.and_then(|id| id.split('.').nth(1));
    concept.map_or_else(|| id.to_owned(), |concept| concept.replace('_', " "))
}

#[cfg(test)]
mod tests {
    use super::name_of;

    #[test]
    fn an_archetype_is_named_by_its_concept() {
        assert_eq!(
            "therapeutic direction",
            name_of("openEHR-EHR-CLUSTER.therapeutic_direction.v1.0.2")
        );
        assert_eq!("at0091", name_of("at0091"));
    }
}
