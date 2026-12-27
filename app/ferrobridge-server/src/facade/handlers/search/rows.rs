// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entries of a composition one row of a search answers.

use openehr_its::rest::generated::query::ResultSetRow;

use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::search::Plan;
use crate::facade::handlers::search::Row;
use crate::facade::handlers::search::malformed_row;
use crate::facade::ingest::Refused;
use crate::facade::reply::Refusal;
use crate::facade::search::aql;
use crate::facade::search::aql::Conditions;
use crate::identity::record::CompositionBinding;

/// Returns the entries of the program's archetype one row answers.
///
/// Each bound node the row selects names the entry that holds it, and the
/// row answers the entries that hold every such node. The node is looked for in
/// the composition as the row writes it, since one CDR wrote both there and the
/// composition read into its model is written anew.
///
/// A node outside every entry constrains none when it is of another archetype.
/// One of the entries' own archetype is a match, so where the program has no
/// entry the row answers none, and where the composition does not hold it at
/// all the answer is a `502`: a resource that did not match is never answered.
/// A row that names no entry this way, which is every row of a search that
/// binds no node, answers every entry of the archetype (R4 search.html §3.1.1:
/// each matching resource is in the searchset). The `_id` criteria then keep
/// the entries they name. An entry about somebody else is among them, for the
/// caller to leave out and count. No specification governs how a row names its
/// entry: our own design.
pub(super) fn matched(
    plan: &Plan<'_>,
    read: &Row,
    row: &ResultSetRow,
    position: usize,
) -> Result<Vec<Entry>, Refusal> {
    let program = plan.program.program();
    let index = plan.program.index();
    let every = engine::entry::entries_of(program, index, &read.composition)
        .map_err(|error| Refusal::from(Refused::from(error)))?;
    let written = row
        .get(aql::column::COMPOSITION)
        .ok_or_else(|| malformed_row(position, "composition"))?;
    let nodes = plan.conditions.as_ref().map_or(0, Conditions::node_count);
    let mut chosen: Option<Vec<Entry>> = None;
    for node in 0..nodes {
        let value = row
            .get(aql::column::FIRST_NODE.saturating_add(node))
            .ok_or_else(|| malformed_row(position, &format!("n{node}")))?;
        let holding: Vec<Entry> = every
            .iter()
            .filter(|entry| entry.holds(written, value))
            .cloned()
            .collect();
        if holding.is_empty() {
            let own = engine::entry::archetype_of(program);
            let bound = plan.conditions.as_ref().and_then(|all| all.node(node));
            if bound.is_none_or(|bound| own.as_ref() != Some(&bound.archetype)) {
                continue;
            }
            if !engine::entry::contains(written, value) {
                return Err(malformed_row(position, &format!("n{node}")));
            }
        }
        chosen = Some(match chosen {
            None => holding,
            Some(earlier) => earlier
                .into_iter()
                .filter(|entry| holding.contains(entry))
                .collect(),
        });
    }
    let mut entries = chosen.unwrap_or(every);
    for bindings in &plan.ids {
        let mut named = Vec::new();
        for binding in bindings {
            named.extend(bound_at(plan, read, binding)?);
        }
        entries.retain(|entry| named.contains(&entry.ordinal()));
    }
    Ok(entries)
}

/// Returns the place among the entries of the composition `read` of the one
/// `binding` names, or `None` when it names one of another composition or one
/// this version does not hold.
pub(super) fn bound_at(
    plan: &Plan<'_>,
    read: &Row,
    binding: &CompositionBinding,
) -> Result<Option<usize>, Refusal> {
    if binding.versioned_object_uid != read.version.versioned_object_id().value() {
        return Ok(None);
    }
    let named = engine::entry::entry_named(
        plan.program.program(),
        plan.program.index(),
        &read.composition,
        &binding.entry_path,
    )
    .map_err(|error| Refusal::from(Refused::from(error)))?;
    Ok(named.map(|entry| entry.ordinal()))
}
