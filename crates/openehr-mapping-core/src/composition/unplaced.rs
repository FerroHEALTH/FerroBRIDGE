// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a composition holds that a template has no place for.
//!
//! A record stands under the version of the template it was stored with, and a
//! later minor version adds nodes (openEHR AM Identification §4.4.3). So a
//! record of one version, held against the template of an earlier one, can
//! have nodes that the walk over the template never meets.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is read as openEHR canonical JSON"
)]

use openehr_rm::v1_2::paths::PathSegment;
use openehr_rm::v1_2::paths::RmPath;
use openehr_sdt::rm_instance::validate_composition;
use serde_json::Map;
use serde_json::Value;

use crate::index::WebTemplateIndex;
use crate::index::matching::node_id_matches;
use crate::template::PathError;

use super::CanonicalComposition;

/// The attribute that identifies a node of an archetype (RM common, `LOCATABLE`).
const NODE_ID: &str = "archetype_node_id";

/// One node of a composition that a template has no place for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unplaced {
    /// Its JSON pointer in the composition.
    pointer: String,
    /// Its path, each node with its identifier.
    path: String,
    /// Its identifier.
    node_id: String,
}

impl Unplaced {
    /// Returns the JSON pointer (RFC 6901) of the node in the composition.
    #[must_use]
    pub fn pointer(&self) -> &str {
        &self.pointer
    }

    /// Returns the path of the node, each node on it with its identifier.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the node identifier, an at-code or an archetype identifier.
    #[must_use]
    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    /// Whether what `pointer` names is this node or stands below it.
    #[must_use]
    pub fn holds(&self, pointer: &str) -> bool {
        pointer
            .strip_prefix(self.pointer.as_str())
            .is_some_and(|below| below.is_empty() || below.starts_with('/'))
    }
}

impl WebTemplateIndex {
    /// Returns each node of `composition` that holds an element and that this
    /// template has no place for, outermost first and in document order.
    ///
    /// The composition may name another version of the template. A node with no
    /// element below it says nothing, and the tables of a Web Template leave
    /// it out, so it is not returned.
    #[must_use]
    pub fn unplaced(&self, composition: &CanonicalComposition) -> Vec<Unplaced> {
        let nodes: Vec<&[PathSegment]> = self
            .nodes()
            .map(|node| node.rm_path().segments.as_slice())
            .collect();
        let mut found = Vec::new();
        if let Some(root) = composition.value().as_object() {
            below(root, &nodes, &At::default(), &mut found);
        }
        found
    }

    /// Whether a slot that this template leaves open admits `one`, which it has no node for.
    ///
    /// A template names no node for what may stand in such a slot (AOM 1.4 `ARCHETYPE_SLOT`), so
    /// a CDR can take it all the same.
    #[must_use]
    pub fn leaves_open(&self, one: &Unplaced) -> bool {
        // NOTE: no specification governs this: our own design; the walk writes each path, so one
        // that does not parse names no slot.
        let Ok(path) = one.path.parse::<RmPath>() else {
            return false;
        };
        let is_there = |slot: &RmPath| {
            slot.segments.len() == path.segments.len()
                && (slot.segments.iter().zip(&path.segments)).all(|(open, held)| {
                    let ids = [open, held].map(|one| one.predicate.archetype_node_id.as_deref());
                    open.attribute == held.attribute
                        && match ids {
                            [Some(wanted), Some(held)] => node_id_matches(held, wanted),
                            _ => true,
                        }
                })
        };
        (self.open_slots().iter())
            .any(|slot| is_there(slot.attribute()) && slot.admits(&one.node_id))
    }

    /// Wraps canonical JSON a caller handed in under a later minor version of this template,
    /// validated against this one.
    ///
    /// A later minor version only adds nodes (openEHR AM Identification §4.4.3), so what this
    /// template has no place for is not held against the document, and [`Self::unplaced`] names
    /// it. The answer still holds it.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::InvalidComposition`] when the rest of the document does not validate
    /// against this template.
    pub fn accept_later(&self, value: Value) -> Result<CanonicalComposition, PathError> {
        let whole = CanonicalComposition::new(value, self.template_id(), self.generation());
        let mut rest = whole.value().clone();
        // The last one first, so that each pointer still names what it named.
        for one in self.unplaced(&whole).iter().rev() {
            take_out(&mut rest, one.pointer());
        }
        let findings = validate_composition(&rest, self.web_template());
        self.accepted(whole.into_value(), &findings)
    }
}

/// Takes what `pointer` names out of `value`.
fn take_out(value: &mut Value, pointer: &str) {
    let Some((parent, name)) = pointer.rsplit_once('/') else {
        return;
    };
    match value.pointer_mut(parent) {
        Some(Value::Array(items)) => {
            // NOTE: a pointer the walk made names an item of the list by its number, so another
            // name legitimately names nothing here.
            if let Ok(place) = name.parse::<usize>()
                && place < items.len()
            {
                items.remove(place);
            }
        }
        Some(Value::Object(members)) => {
            members.remove(name);
        }
        _ => {}
    }
}

/// Where a walk stands in a composition.
#[derive(Debug, Default)]
struct At {
    /// The JSON pointer.
    pointer: String,
    /// The path.
    path: String,
    /// How many segments the path has.
    depth: usize,
}

/// Adds to `found` what stands below `object`, which is at `at` and which `nodes` pass.
fn below(
    object: &Map<String, Value>,
    nodes: &[&[PathSegment]],
    at: &At,
    found: &mut Vec<Unplaced>,
) {
    for (attribute, member) in object {
        let items: Vec<(String, &Value)> = match member {
            Value::Array(items) => (items.iter().enumerate())
                .map(|(place, item)| (format!("{}/{attribute}/{place}", at.pointer), item))
                .collect(),
            one => vec![(format!("{}/{attribute}", at.pointer), one)],
        };
        for (pointer, item) in items {
            let Some(item) = item.as_object() else {
                continue;
            };
            let node_id = item.get(NODE_ID).and_then(Value::as_str);
            let passing: Vec<&[PathSegment]> = (nodes.iter().copied())
                .filter(|segments| {
                    (segments.get(at.depth))
                        .is_some_and(|segment| names(segment, attribute, node_id, item))
                })
                .collect();
            let path = match node_id {
                Some(id) => format!("{}/{attribute}[{id}]", at.path),
                None => format!("{}/{attribute}", at.path),
            };
            if !passing.is_empty() {
                let at = At {
                    pointer,
                    path,
                    depth: at.depth.saturating_add(1),
                };
                below(item, &passing, &at, found);
            } else if let Some(id) = node_id.filter(|_| holds_an_element(item)) {
                found.push(Unplaced {
                    pointer,
                    path,
                    node_id: id.to_owned(),
                });
            }
        }
    }
}

/// Whether `segment` of a template names `item`, which has the identifier `node_id` and stands
/// in `attribute`.
///
/// A name counts where the template fixes one, since it alone tells two siblings of one
/// archetype apart (openEHR BASE Architecture Overview §"Using a Name-based Predicate").
fn names(
    segment: &PathSegment,
    attribute: &str,
    node_id: Option<&str>,
    item: &Map<String, Value>,
) -> bool {
    let predicate = &segment.predicate;
    let is_node = match (predicate.archetype_node_id.as_deref(), node_id) {
        (Some(wanted), Some(held)) => node_id_matches(held, wanted),
        _ => true,
    };
    let name = (item.get("name")).and_then(|name| name.get("value")?.as_str());
    let is_name = match (predicate.name_value.as_deref(), name) {
        (Some(wanted), Some(held)) => wanted == held,
        _ => true,
    };
    segment.attribute == attribute && is_node && is_name
}

/// Whether `node` is an element or has one below it.
fn holds_an_element(node: &Map<String, Value>) -> bool {
    node.get("_type").and_then(Value::as_str) == Some("ELEMENT")
        || node.values().any(|member| match member {
            Value::Object(one) => holds_an_element(one),
            Value::Array(items) => (items.iter())
                .filter_map(Value::as_object)
                .any(holds_an_element),
            _ => false,
        })
}
