// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a resource says enough to be a record of its own.
//!
//! A context can start at a `CLUSTER`, which stands inside an entry: a body
//! site in a diagnosis, a specimen in a laboratory result. Its resource is read
//! and updated where it stands. When the template requires something beside it
//! that the resource does not state, such as the name of the diagnosis, a create
//! could only invent it, so none is offered and one that is sent is refused before
//! the CDR is asked. No specification governs this: our own design.

use std::collections::BTreeSet;

use fhirconnect::resolve::program::manual::Manual;
use fhirconnect::resolve::program::mapping::Mapping;
use fhirconnect::resolve::program::mapping::Method;
use fhirconnect::resolve::program::target::Target;
use openehr_mapping_core::index::ResolvedNode;
use openehr_mapping_core::index::paths::AqlPath;
use openehr_mapping_core::index::paths::FlatId;

use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;

/// The class of a node that stands only inside an entry (openEHR RM Release
/// 1.1.0, Data Structures IM, `CLUSTER`).
const PART: &str = "CLUSTER";

/// Returns the path of a value the template requires beside the part of an entry
/// `loaded` writes, or `None` when its resource can be a record of its own.
pub(crate) fn required_beside(loaded: &Loaded) -> Option<&AqlPath> {
    let root = loaded.program().inbound_root();
    let part = loaded.index().node_by_flat_id(root.node()?).ok()?;
    if part.rm_type() != PART {
        return None;
    }
    let mut written = BTreeSet::new();
    writes(root.mappings(), &mut written);
    loaded
        .index()
        .nodes()
        .find(|node| {
            node.min().is_some_and(|min| min >= 1)
                && stands_beside(node, part)
                && !written.iter().any(|held| held.lies_in(node.flat_id()))
        })
        .map(ResolvedNode::aql_path)
}

/// Returns the refusal of a create through `loaded`, whose resource is a part of an
/// entry that the template requires more of ([`required_beside`]).
pub(crate) fn refused(loaded: &Loaded) -> Option<Issue> {
    let missing = required_beside(loaded)?;
    let program = loaded.program();
    let resource = program.resource().as_str();
    Some(Issue::error(IssueType::NotSupported).diagnosing(format!(
        "a {resource} is a part of a larger entry of the record and is not created on its own: the \
         template {} requires {}, which a {resource} does not state (mandatory node is missing). \
         Send the resource that holds it, or update the one a read answers",
        program.template().id().as_str(),
        missing.as_str(),
    )))
}

/// Whether `node` is an archetype node in a structure that holds `part`, and
/// neither `part`, nor in it, nor around it.
fn stands_beside(node: &ResolvedNode, part: &ResolvedNode) -> bool {
    let (path, held) = (&node.rm_path().segments, &part.rm_path().segments);
    let Some(own) = path
        .iter()
        .rposition(|segment| segment.predicate.archetype_node_id.is_some())
    else {
        return false;
    };
    let around = path.iter().take(own);
    own < held.len()
        && around.eq(held.iter().take(own))
        && path.get(own) != held.get(own)
        && node.node_id().is_some()
}

/// Collects the nodes `mappings` and the ones below them write.
fn writes(mappings: &[Mapping], written: &mut BTreeSet<FlatId>) {
    for mapping in mappings {
        written.extend(
            mapping
                .openehr()
                .map(|target| target.node().flat_id().clone()),
        );
        for path in mapping.manual().iter().flat_map(Manual::openehr) {
            if let Target::Openehr(target) = path.target() {
                written.insert(target.node().flat_id().clone());
            }
        }
        match mapping.method() {
            Method::Slot { mappings, .. }
            | Method::SlotContext { mappings, .. }
            | Method::Reference { mappings, .. } => writes(mappings, written),
            Method::Programmed { ports, .. } => {
                written.extend(ports.iter().flat_map(|port| {
                    port.values()
                        .map(|(_, target)| target.node().flat_id().clone())
                }));
            }
            Method::Value | Method::Link { .. } | Method::Participation { .. } => {}
        }
        writes(mapping.followed_by(), written);
    }
}
