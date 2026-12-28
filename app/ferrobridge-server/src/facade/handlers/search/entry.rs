// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One entry of a result row mapped back to the resources it answers, the
//! way a page answers it and the way a count reads it.
//!
//! No specification governs the split between the two: our own design.

use std::collections::BTreeSet;

use fhirconnect::engine::library::request::Standing;

use crate::cdr::CdrClient;
use crate::facade::Facade;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::laboratory_group::Place;
use crate::facade::handlers::laboratory_group::read_in;
use crate::facade::handlers::not_given::NotGiven;
use crate::facade::handlers::read::binding;
use crate::facade::handlers::render;
use crate::facade::handlers::search::Plan;
use crate::facade::handlers::search::Row;
use crate::facade::handlers::search::include;
use crate::facade::handlers::search::rows::bound_at;
use crate::facade::handlers::subset;
use crate::facade::ingest::Refused;
use crate::facade::ingest::binding::EntrySite;
use crate::facade::orders::Orders;
use crate::facade::reply::Refusal;
use crate::facade::search::bundle::Match;
use crate::identity::FhirResourceId;
use crate::identity::record::CompositionBinding;

/// Maps one entry of a row back to the resources it answers, with the ids
/// the identity map holds: the entry's own resource and every resource of
/// the searched type its mapping creates ([`render::render_units`]), each
/// kept when it carries an id every `_id` occurrence names.
///
/// An entry that holds several values where its resource takes one is named in
/// place of its resources, whenever an `_id` leads to it ([`asked_at`]).
pub(super) async fn render_entry(
    facade: &Facade,
    client: &CdrClient,
    plan: &Plan<'_>,
    read: &Row,
    entry: &Entry,
    orders: &Orders<'_>,
) -> Result<Mapped, Refusal> {
    let (id, _binding) = facade
        .ingest(client.clone())
        .bind_entry(site_of(plan, read, entry))
        .await?;
    let order = orders.standing(&read.composition, &read.version, entry);
    let units = entry_units(
        facade,
        client,
        plan,
        (read, entry),
        &id,
        Read::Answered(&order),
    )
    .await;
    let units = match units {
        Ok(units) => units,
        Err(refused) => {
            let asked = asked_at(facade, plan, (read, entry), &id).await?;
            let named = (plan.declared.resource_type(), asked.as_slice());
            let of = (&read.version, &read.composition);
            let entry = NotGiven::of(refused, named, of, entry)?;
            return Ok(if asked.is_empty() {
                Mapped::Given(Vec::new())
            } else {
                Mapped::NotGiven(entry)
            });
        }
    };
    let mut matches = Vec::with_capacity(units.own.len());
    for (unit, rendered) in units.own {
        render::log_outcome(&rendered);
        if is_asked(plan, &unit) {
            let included = include::follow(
                plan.includes,
                &rendered.body,
                &units.others,
                facade.fhirpath(),
            )?;
            matches.push(Match {
                id: unit,
                resource: rendered.body,
                included,
            });
        }
    }
    Ok(Mapped::Given(matches))
}

/// What one entry of a row comes to.
#[derive(Debug)]
pub(super) enum Mapped {
    /// The resources it answers.
    Given(Vec<Match>),
    /// The entry, which matches and is not given.
    NotGiven(NotGiven),
}

impl Mapped {
    /// Whether the entry answers a resource.
    pub(super) const fn gives(&self) -> bool {
        matches!(self, Self::Given(matches) if !matches.is_empty())
    }

    /// Marks each resource it answers with the results it belongs with and does not
    /// carry, as `entry` stands to them, and with the `place` that gives them together.
    pub(super) fn mark(&mut self, entry: &Entry, place: Option<Place>) {
        let Self::Given(matches) = self else {
            return;
        };
        let Some(uncarried) = entry.uncarried() else {
            return;
        };
        let place = place.map(|place| read_in(&BTreeSet::from([place])));
        for found in matches {
            subset::mark_beside(&mut found.resource, uncarried, place.clone());
        }
    }
}

/// Whether every `_id` occurrence of `plan` names `id`.
pub(super) fn is_asked(plan: &Plan<'_>, id: &FhirResourceId) -> bool {
    plan.named.iter().all(|named| named.contains(id.as_str()))
}

/// Returns the ids to name `entry` of the row `read` by when it is not given:
/// each one every `_id` occurrence of `plan` names and the identity map binds
/// to the entry, or its own, `own`, for a search without `_id`.
///
/// The resources of an entry that holds several, as the medicines of one order,
/// have ids of their own, and which it holds is not known once its run is
/// refused, so the identity map says whether an id leads here. None is
/// returned when no `_id` does (no specification governs this: our own design).
pub(super) async fn asked_at(
    facade: &Facade,
    plan: &Plan<'_>,
    (read, entry): (&Row, &Entry),
    own: &FhirResourceId,
) -> Result<Vec<FhirResourceId>, Refusal> {
    let Some((first, others)) = plan.named.split_first() else {
        return Ok(vec![own.clone()]);
    };
    let mut asked = Vec::new();
    for id in first {
        if !others.iter().all(|named| named.contains(id)) {
            continue;
        }
        // NOTE: R4 resource.html: an id outside the `id` grammar names no resource of this server.
        let Ok(id) = FhirResourceId::new(id) else {
            continue;
        };
        let here = id == *own
            || match binding(facade, plan.declared.resource_type(), &id).await? {
                Some(bound) if bound.context == plan.declared.context() => {
                    bound_at(plan, read, &bound)? == Some(entry.ordinal())
                }
                _ => false,
            };
        if here {
            asked.push(id);
        }
    }
    Ok(asked)
}

/// Returns where `entry` of the row `read` stands, served as the searched
/// type of `plan`.
pub(super) fn site_of<'a>(plan: &'a Plan<'_>, read: &'a Row, entry: &'a Entry) -> EntrySite<'a> {
    EntrySite {
        program: &plan.program,
        resource_type: plan.declared.resource_type(),
        ehr_id: &read.ehr_id,
        version: &read.version,
        composition: &read.composition,
        entry,
    }
}

/// What an entry is mapped for.
#[derive(Debug, Clone, Copy)]
pub(super) enum Read<'a> {
    /// To answer its resources, with what became of the order it is.
    Answered(&'a Standing),
    /// To count them under the binding it stands bound by.
    Counted(&'a CompositionBinding),
}

/// Maps `entry` of the row `read` under the logical id `id`, recording every
/// resource the mapping creates, or nothing when the entry stands bound by
/// the binding of `why` and the run only counts.
pub(super) async fn entry_units(
    facade: &Facade,
    client: &CdrClient,
    plan: &Plan<'_>,
    (read, entry): (&Row, &Entry),
    id: &FhirResourceId,
    why: Read<'_>,
) -> Result<render::Units, Refused> {
    let Row {
        ehr_id,
        version,
        composition,
    } = read;
    let source = render::composition_url(client.base_url(), ehr_id, version)?;
    let subject = render::subject_of(facade, ehr_id).await?;
    let draft = plan.unfinished.contains(version.value());
    let origin =
        render::Origin::new(facade, id, version, &source, subject.as_ref()).of_draft(draft);
    let origin = match why {
        Read::Counted(binding) => origin.counting(binding),
        Read::Answered(order) => origin.ordered(order),
    };
    let mut units = render::render_units(
        plan.program.program(),
        plan.program.index(),
        &entry.view(composition),
        origin,
        plan.session,
    )
    .await?;
    if draft {
        units
            .others
            .retain(|(resource_type, _, _)| crate::facade::draft::has_code(resource_type));
    }
    Ok(units)
}
