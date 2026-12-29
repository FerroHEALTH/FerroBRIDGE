// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The entries of a composition that no context of a `$tofhir` run maps.
//!
//! A template can hold entries that no context of a mapping set starts at, such as the
//! vaccinations of a patient summary beside a set that maps its orders and problems. The answer
//! carries nothing of them, so it says how many it left out. No specification governs the
//! declaration: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition of any template is read as canonical JSON, which no one model types"
)]

use std::collections::BTreeMap;

use openehr_mapping_core::index::matching::node_id_matches;
use openehr_mapping_core::subject;
use serde_json::Value;

use crate::engine::outcome::Location;
use crate::engine::outcome::Loss;
use crate::engine::outcome::Warning;
use crate::operations::occurrences::within;
use crate::resolve::program::Program;
use crate::resolve::program::root::Root;
use crate::resolve::program::walk_mappings;

/// Returns a loss for each archetype of the entries of `composition` that no context covers, with
/// their count.
///
/// `started` are the places at which a context starts, whether it maps them or says why not. An
/// entry is covered when one of them holds it or lies in it, and when a context that `ran` reads
/// an entry of its archetype from elsewhere in the composition, such as the class of a visit.
pub(super) fn uncovered(composition: &Value, started: &[&str], ran: &[&Program]) -> Vec<Warning> {
    let mut left: BTreeMap<&str, usize> = BTreeMap::new();
    for (place, entry) in subject::located_entries(composition) {
        let archetype = entry.get("archetype_node_id").and_then(Value::as_str);
        let archetype = archetype.unwrap_or("an unnamed archetype");
        let covered = (started.iter()).any(|start| within(&place, start) || within(start, &place))
            || ran.iter().any(|program| reads(program, archetype));
        if !covered {
            let count = left.entry(archetype).or_default();
            *count = count.saturating_add(1);
        }
    }
    (left.into_iter())
        .map(|(archetype, count)| {
            Warning::new(
                Loss::Uncovered {
                    archetype: archetype.to_owned(),
                    count,
                },
                Location::default(),
            )
        })
        .collect()
}

/// Whether a mapping of `program` takes a value from an entry of `archetype`.
fn reads(program: &Program, archetype: &str) -> bool {
    (program.roots().map(Root::mappings))
        .flat_map(walk_mappings)
        .filter_map(|mapping| mapping.openehr())
        .flat_map(|target| [target.path(), target.node().rm_path()])
        .flat_map(|path| &path.segments)
        .filter_map(|segment| segment.predicate.archetype_node_id.as_deref())
        .any(|named| node_id_matches(named, archetype))
}
