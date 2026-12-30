// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The elements of a composition that a run out to FHIR left unread.
//!
//! A context names the elements it maps, and a composition may hold more.
//! The run records each template node instance it read a value of, and once
//! it is done every archetype element the composition holds at the mapped
//! occurrence and the run did not read is declared as
//! [`Loss::Unread`], so the resource never drops content with no trace. No
//! specification governs the declaration: our own design.

use core::cell::LazyCell;
use openehr_rm::v1_2::typing::base_name;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::RmPosition;
use openehr_mapping_core::composition::unstated::SETTING;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::paths::FlatId;
use openehr_mapping_core::template::PathError;
use openehr_rm::v1_2::model;
use openehr_rm::v1_2::paths::RmPath;
use openehr_sdt::flat::path::FlatKey;
use openehr_sdt::flat::path::Segment;

use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;
use crate::resolve::derive;
use crate::resolve::program::Program;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::root::Root;
use crate::resolve::program::walk_mappings;
use crate::resolve::versions::is_later;

use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::others::Others;

/// The attributes of an entry that hold recorded content with no archetype
/// node identifier of their own: `ACTIVITY.timing`, "Timing of the activity
/// of the instruction", and `INSTRUCTION.expiry_time`
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html#_activity_class>).
const CONTENT_ATTRIBUTES: &[&str] = &["timing", "expiry_time"];

/// The FLAT attribute of an element that has no value and says why
/// (`ELEMENT.null_flavour`).
const NOT_KNOWN: &str = "_null_flavour";

/// One instance of a template node: its flat id and the 1-based position of
/// each repeating node down to it.
pub(super) type Instance = (FlatId, Vec<u32>);

/// What a run read going out of openEHR.
#[derive(Debug, Default)]
pub(super) struct Read {
    /// Each node instance whose value the run read.
    pub(super) nodes: BTreeSet<Instance>,
    /// Each node instance the run asked only that it holds none of some values.
    pub(super) ruled_out: BTreeSet<Instance>,
    /// Each cluster instance the run read with all it holds.
    pub(super) whole: Vec<Instance>,
    /// Each element instance whose value FHIR has no form for, with the element of the resource
    /// it belongs in.
    pub(super) left: BTreeMap<Instance, String>,
}

impl Read {
    /// Returns the element whose value goes alone and that `held` is a part of, such as a limit of
    /// its range, and `held` itself where there is none.
    fn whole_of(&self, held: Instance) -> Instance {
        let mut left = self.left.keys();
        let whole = left.find(|(element, at)| {
            let below = held.0.as_str().strip_prefix(element.as_str());
            held.1.starts_with(at)
                && below.is_some_and(|below| below.is_empty() || below.starts_with('/'))
        });
        whole.cloned().unwrap_or(held)
    }

    /// Returns whether the run read `held`, on its own or in a cluster. A value that goes alone
    /// was not, though a row of an attribute of its element, such as its range, looked there.
    fn contains(&self, held: &Instance) -> bool {
        if self.left.contains_key(held) {
            return false;
        }
        self.nodes.contains(held)
            || self.ruled_out.contains(held)
            || self.whole.iter().any(|(cluster, at)| {
                held.1.starts_with(at)
                    && held
                        .0
                        .as_str()
                        .strip_prefix(cluster.as_str())
                        .is_some_and(|below| below.starts_with('/'))
            })
    }
}

/// Returns the instance `positions` names of the node `flat_id`.
pub(super) fn instance_of(flat_id: &FlatId, positions: &[RmPosition]) -> Instance {
    (
        flat_id.clone(),
        positions.iter().map(|position| position.get()).collect(),
    )
}

/// Returns a warning for each archetype element `composition` holds below
/// the program's start archetype at `instance` that is not in `read`, in
/// template order, and the instances of one node in the order of their positions.
///
/// An element is a template node with an archetype node identifier
/// (openEHR AOM 1.4 §Node identifiers, an `at` code) or one of the
/// [`CONTENT_ATTRIBUTES`], whose class is a data value, so the attributes the
/// reference model gives every entry, its `language`, `encoding` and
/// `subject`, are never declared. Nothing of an entry in `others` is declared
/// either: the entry is named as a whole.
///
/// What only a later version of the template has a place for follows them ([`of_a_later_version`]),
/// and what an earlier one says in its context ([`of_an_earlier_version`]).
///
/// # Errors
///
/// [`EngineError::Template`] when the template cannot flatten the
/// composition or name a node it holds.
pub(super) fn unread(
    (program, root): (&Program, &Root),
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    instance: &[RmPosition],
    read: &Read,
    others: &Others,
) -> Result<Vec<Warning>, EngineError> {
    let refuse = |node: &str| {
        let node = String::from(node);
        move |source| EngineError::Template {
            mapping: String::from(program.context().as_str()),
            node,
            source: Box::new(source),
        }
    };
    let flat = index.flatten(composition).map_err(refuse(""))?;
    let (start, mappings) = (root.node(), root.mappings());
    let root = start.map(|root| format!("{}/", root.as_str()));
    let pinned: Vec<u32> = instance.iter().map(|position| position.get()).collect();
    let mut seen: BTreeSet<Instance> = BTreeSet::new();
    // NOTE: the FLAT map keeps its keys in the order `serde_json` gives it, so the order
    // is taken from the template, whose nodes the index holds in template order.
    // Most reads name nothing, so it is built for the first warning.
    let ordinals: LazyCell<BTreeMap<&FlatId, usize>> = LazyCell::new(|| {
        let nodes = index.nodes().enumerate();
        nodes
            .map(|(ordinal, node)| (node.flat_id(), ordinal))
            .collect()
    });
    let mut warnings = Vec::new();
    for key in flat.keys() {
        let Some(held) = held_instance(key, root.as_deref(), &pinned) else {
            continue;
        };
        let held = read.whole_of(held);
        if read.contains(&held) || !seen.insert(held.clone()) {
            continue;
        }
        let Some((node, node_id, attribute)) = element_of(index, &held, read) else {
            continue;
        };
        let mut at = Vec::with_capacity(held.1.len());
        for &position in &held.1 {
            at.push(
                RmPosition::new(position).map_err(|source| EngineError::Position {
                    mapping: String::from(program.context().as_str()),
                    source,
                })?,
            );
        }
        if others.holds(node.flat_id(), &at) {
            continue;
        }
        let mut path = index
            .entry_path(composition, node, &at)
            .map_err(refuse(node.flat_id().as_str()))?
            .map_or_else(
                || String::from(node.aql_path().as_str()),
                |path| path.to_string(),
            );
        if let Some(attribute) = attribute {
            path.push('/');
            path.push_str(attribute);
        }
        let mut location = Location::default().with_openehr(path);
        if let Some(element) = read.left.get(&(node.flat_id().clone(), held.1.clone())) {
            location = location.with_fhir(element.clone());
        }
        let ordinal = ordinals.get(node.flat_id()).copied().unwrap_or(usize::MAX);
        warnings.push((
            (ordinal, held.1.clone()),
            Warning::new(
                Loss::Unread {
                    node: String::from(node_id),
                },
                location,
            ),
        ));
    }
    warnings.sort_by(|(left, _), (right, _)| left.cmp(right));
    let mut warnings: Vec<Warning> = warnings.into_iter().map(|(_, warning)| warning).collect();
    let stated = template_of(composition).filter(|stated| *stated != index.template_id());
    if let Some(stated) = stated {
        let later = of_a_later_version((start, stated), index, composition, instance);
        warnings.extend(later.map_err(refuse(""))?);
        warnings.extend(of_an_earlier_version(
            (start, mappings, stated),
            index,
            composition,
            read,
        ));
    }
    Ok(warnings)
}

/// Returns the template that `composition` names, one member at a time, since every read asks it.
fn template_of(composition: &CanonicalComposition) -> Option<&str> {
    let details = composition.value().get("archetype_details")?;
    details.get("template_id")?.get("value")?.as_str()
}

/// Returns a warning for the setting of care that `composition` states, when it stands under an
/// earlier version of the template of `index`, one of `mappings` reads an entry beside `start` that
/// it does not hold, and the run gave no value for the setting.
///
/// A later version can have an entry of its own for what a record of an earlier one says in its
/// context alone, such as the class of a visit. The mapping does not read that there, so the reader
/// is told where it stands.
fn of_an_earlier_version(
    (start, mappings, stated): (Option<&FlatId>, &[Mapping], &str),
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    read: &Read,
) -> Option<Warning> {
    if !is_later(index.template_id(), stated) || !composition.states_a_setting() {
        return None;
    }
    let is_given = |(node, _): &Instance| {
        (index.node_by_flat_id(node)).is_ok_and(|node| node.aql_path().as_str() == SETTING)
    };
    if read.nodes.iter().any(is_given) {
        return None;
    }
    let own = start.and_then(|start| index.node_by_flat_id(start).ok());
    let own = own.map_or("", |node| node.aql_path().as_str());
    let is_missing = |mapping: &Mapping| {
        let path = mapping
            .openehr()
            .map(|target| target.node().aql_path().as_str());
        let path = path.filter(|path| {
            path.starts_with("/content[") && (own.is_empty() || !path.starts_with(own))
        });
        // NOTE: no specification governs this: our own design; the index writes each path from a
        // parsed template, so one that does not parse names no node.
        let path = path.and_then(|path| path.parse::<RmPath>().ok());
        path.is_some_and(|path| {
            let held = index.navigator().instances(composition.value(), &path);
            held.is_empty()
        })
    };
    walk_mappings(mappings).any(is_missing).then(|| {
        let node = String::from("setting");
        Warning::new(
            Loss::Unread { node },
            Location::default().with_openehr(SETTING),
        )
    })
}

/// Returns a warning for each node of `composition` that only a later version of the template of
/// `index` has a place for, when it stands under one.
///
/// They are those below the entry `start` at `instance`, and each entry or section of the
/// composition, which no resource of this template gives.
fn of_a_later_version(
    (start, stated): (Option<&FlatId>, &str),
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
    instance: &[RmPosition],
) -> Result<Vec<Warning>, PathError> {
    if !is_later(stated, index.template_id()) {
        return Ok(Vec::new());
    }
    let entry = match start {
        Some(start) => index.entry_pointer(composition, index.node_by_flat_id(start)?, instance)?,
        None => Some(String::new()),
    };
    let is_here = |pointer: &str| {
        (entry.as_deref()).is_some_and(|entry| {
            (pointer.strip_prefix(entry)).is_some_and(|below| below.starts_with('/'))
        })
    };
    let is_whole = |id: &str| id.starts_with("openEHR-") && !id.contains("-CLUSTER.");
    let more = index.unplaced(composition).into_iter();
    let more = more.filter(|one| is_here(one.pointer()) || is_whole(one.node_id()));
    Ok(more
        .map(|one| {
            let node = one.node_id().to_owned();
            let at = Location::default().with_openehr(one.path());
            Warning::new(Loss::Unread { node }, at)
        })
        .collect())
}

/// Returns the node instance a FLAT key names, when it lies below `root` at
/// the `pinned` occurrence. The key of a null flavour names its element, since a
/// record that says a thing is not known says something.
fn held_instance(key: &str, root: Option<&str>, pinned: &[u32]) -> Option<Instance> {
    // An RM attribute is a segment that opens with `_`, and most keys of an audit hold one.
    // The null flavour of an element is the one that says something of the element itself.
    if let Some(at) = key.find("/_") {
        let attribute = key.get(at.saturating_add(1)..).unwrap_or_default();
        if attribute.split(['/', '|', ':']).next() != Some(NOT_KNOWN) {
            return None;
        }
    }
    // NOTE: a key that does not parse as a node path is a context or an RM attribute of
    // the FLAT vocabulary, which carries no archetype element, so it is legitimately skipped.
    let parsed = FlatKey::parse(key).ok()?;
    let segments = match parsed.segments.split_last() {
        Some((last, element)) if last.name == NOT_KNOWN => element,
        _ => parsed.segments.as_slice(),
    };
    if parsed.is_ctx() || segments.iter().any(Segment::is_rm_attribute) {
        return None;
    }
    let names: Vec<&str> = segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect();
    let flat_id = FlatId::new(names.join("/"));
    if root.is_some_and(|root| !format!("{}/", flat_id.as_str()).starts_with(root)) {
        return None;
    }
    let positions: Vec<u32> = segments
        .iter()
        .filter_map(|segment| segment.index)
        .map(|index| index.saturating_add(1))
        .collect();
    positions
        .starts_with(pinned)
        .then_some((flat_id, positions))
}

/// Returns the archetype node identifier of `node`, `None` for a node with
/// none.
fn archetyped(node: &ResolvedNode) -> Option<&str> {
    node.node_id()
        .filter(|id| id.starts_with("at") || id.starts_with("id"))
}

/// Returns the template node `held` names, its node identifier and, for one
/// of the [`CONTENT_ATTRIBUTES`], the attribute below the node, `None` for no
/// archetype element or one the run read.
fn element_of<'index>(
    index: &'index WebTemplateIndex,
    held: &Instance,
    read: &Read,
) -> Option<(&'index ResolvedNode, &'index str, Option<&'static str>)> {
    if let Ok(node) = index.node_by_flat_id(&held.0) {
        if let Some(node_id) = archetyped(node) {
            if !read.left.contains_key(held)
                && model::is_a(base_name(node.rm_type()), derive::STRUCTURAL)
            {
                return None;
            }
            return Some((node, node_id, None));
        }
        // NOTE: the openehr-sdt Web Template gives an ELEMENT of more than one data value type one
        // child per type (`text_value`) with no node id, so a value held there is the ELEMENT's.
        let (parent, _) = held.0.as_str().rsplit_once('/')?;
        let below = (FlatId::new(parent), held.1.clone());
        let element = index.node_by_flat_id(&below.0).ok()?;
        if read.contains(&below) || base_name(element.rm_type()) != "ELEMENT" {
            return None;
        }
        return Some((element, archetyped(element)?, None));
    }
    // NOTE: the Web Template carries no node for an entry attribute such as
    // `ACTIVITY.timing`; one of the content attributes is named below its parent node.
    let (parent, name) = held.0.as_str().rsplit_once('/')?;
    let &name = CONTENT_ATTRIBUTES.iter().find(|&&known| known == name)?;
    // NOTE: FLAT indexes only a repeating node (Simplified Formats §Instance
    // Indexing), so the attribute's positions are its parent's.
    let below = (FlatId::new(parent), held.1.clone());
    if read.contains(&below) {
        return None;
    }
    let node = index.node_by_flat_id(&below.0).ok()?;
    Some((node, name, Some(name)))
}
