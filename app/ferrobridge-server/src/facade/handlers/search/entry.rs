// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One entry of a result row mapped back to the resources it answers, the
//! way a page answers it and the way a count reads it.
//!
//! No specification governs the split between the two: our own design.

use fhirconnect::engine::library::request::Standing;

use crate::cdr::CdrClient;
use crate::facade::Facade;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::render;
use crate::facade::handlers::search::Plan;
use crate::facade::handlers::search::Row;
use crate::facade::handlers::search::include;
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
pub(super) async fn render_entry(
    facade: &Facade,
    client: &CdrClient,
    plan: &Plan<'_>,
    read: &Row,
    entry: &Entry,
    orders: &Orders<'_>,
) -> Result<Vec<Match>, Refusal> {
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
    .await?;
    let mut matches = Vec::with_capacity(units.own.len());
    for (unit, rendered) in units.own {
        render::log_outcome(&rendered);
        if plan.named.iter().all(|named| named.contains(unit.as_str())) {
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
    Ok(matches)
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
) -> Result<render::Units, Refusal> {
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
