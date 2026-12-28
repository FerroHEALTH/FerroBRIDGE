// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `Bundle.total`: the number of matches a search counts.
//!
//! A count reads no composition wherever one AQL count agrees with the
//! entries the search answers, and reads the rows only where it cannot
//! (<https://hl7.org/fhir/R4/search.html>, §3.1.1.5.2). A count that reads
//! rows reads at most `[facade] search_total_rows_max` of them and records
//! no identity; past that budget it leaves the total out, since "the
//! `Bundle.total` element is still optional, and the servers can ignore the
//! `_total` parameter" (§3.1.1.5.2). No specification governs how the count
//! is made: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]

use std::collections::BTreeSet;

use crate::cdr::CdrClient;
use crate::facade::Facade;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::search::Plan;
use crate::facade::handlers::search::Row;
use crate::facade::handlers::search::drafts;
use crate::facade::handlers::search::drafts::Known;
use crate::facade::handlers::search::entry::Read;
use crate::facade::handlers::search::entry::asked_at;
use crate::facade::handlers::search::entry::entry_units;
use crate::facade::handlers::search::entry::is_asked;
use crate::facade::handlers::search::entry::site_of;
use crate::facade::handlers::search::malformed_answer;
use crate::facade::handlers::search::read_row;
use crate::facade::handlers::search::rows::matched;
use crate::facade::handlers::search::rows_of;
use crate::facade::ingest::Cause;
use crate::facade::reply::Refusal;
use crate::facade::search::aql;
use crate::facade::search::aql::Conditions;
use crate::facade::search::criteria::Criteria;
use crate::facade::search::criteria::Total;
use crate::facade::search::cursor::Position;
use crate::facade::search::declaration::Node;
use crate::facade::status;
use fhirconnect::resolve::program::hierarchy::Create;
use fhirconnect::resolve::program::hierarchy::Hierarchy;
use fhirconnect::resolve::program::hierarchy::Split;

/// Returns the `Bundle.total` of the page from the first to the second
/// position of `span`, when it is known or asked for, `lead_count` matches of
/// another lane counted beside the declarations'.
///
/// A first page that leaves no next page holds every match, so its size is
/// the exact total at no cost. Otherwise the matches are counted only when
/// the client asked for a total (<https://hl7.org/fhir/R4/search.html>,
/// §3.1.1.5.2), and `_total=none` never gets one, nor does a count past the
/// budget ([`count_all`]).
///
/// An entry the page names because it is not given is in `answered`: R4 search.html
/// §3.1.1.5.2 has the total count what matches and "not how many resources are
/// returned", and an AQL count holds it too, so each way to count gives one number.
pub(super) async fn total_of(
    facade: &Facade,
    client: &CdrClient,
    plans: &[Plan<'_>],
    criteria: &Criteria,
    span: (Position, Option<Position>),
    answered: usize,
    lead_count: u64,
) -> Result<Option<u64>, Refusal> {
    match criteria.total {
        Some(Total::None) => Ok(None),
        _ if span == (Position::START, None) => {
            Ok(Some(u64::try_from(answered).unwrap_or(u64::MAX)))
        }
        Some(Total::Accurate | Total::Estimate) => {
            let mut budget = u64::from(facade.search_limits().max_total_rows);
            Ok(
                count_all(facade, client, plans, Accuracy::of(criteria), &mut budget)
                    .await?
                    .map(|counted| counted.saturating_add(lead_count)),
            )
        }
        None => Ok(None),
    }
}

/// How exact a count must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Accuracy {
    /// `_total=accurate`, and the count `_count=0` and `_summary=count` ask
    /// for unless `_total=estimate` is also given.
    Accurate,
    /// `_total=estimate`: "a rough estimate of the number of matching
    /// resources is sufficient" (R4 search.html §3.1.1.5.2).
    Estimate,
}

impl Accuracy {
    /// Returns the accuracy `criteria` ask of a count.
    pub(super) fn of(criteria: &Criteria) -> Self {
        if criteria.total == Some(Total::Estimate) {
            Self::Estimate
        } else {
            Self::Accurate
        }
    }
}

/// Returns the number of matches of `plans`, one for each declaration, and of
/// what stands below the drafts among what they read ([`drafts::below`]), the
/// two under one budget; or `None` as [`count_all`] does.
pub(super) async fn count_below_drafts(
    facade: &Facade,
    client: &CdrClient,
    plans: &[Plan<'_>],
    accuracy: Accuracy,
) -> Result<Option<u64>, Refusal> {
    let mut budget = u64::from(facade.search_limits().max_total_rows);
    let (counted, (named, _met)) = tokio::try_join!(
        count_all(facade, client, plans, accuracy, &mut budget),
        drafts::below(client, plans, Known::new()),
    )?;
    let Some(counted) = counted else {
        return Ok(None);
    };
    Ok(count_all(facade, client, &named, accuracy, &mut budget)
        .await?
        .map(|below| below.saturating_add(counted)))
}

/// Returns the number of matches across every declaration, or `None` when
/// counting them would read more rows than the budget allows.
///
/// A declaration whose matches one AQL count gives exactly, and every
/// declaration under [`Accuracy::Estimate`], costs one count query that reads
/// no composition. Any other declaration reads its rows and counts the
/// resources each entry [`matched`] answers once, and every declaration of
/// the search shares one `budget` of rows, `max_total_rows` at first. An AQL count tells no
/// `PARTY_SELF` with an `external_ref` from a `PARTY_IDENTIFIED` that has
/// nothing else, so a declaration with such an entry is counted by its rows.
async fn count_all(
    facade: &Facade,
    client: &CdrClient,
    plans: &[Plan<'_>],
    accuracy: Accuracy,
    budget: &mut u64,
) -> Result<Option<u64>, Refusal> {
    let mut total: u64 = 0;
    for plan in plans {
        let Some(conditions) = plan.conditions.as_ref() else {
            continue;
        };
        let by_query = if accuracy == Accuracy::Estimate || counts_exactly(plan, conditions) {
            let entry = plan.declared.placement().map(|placement| &placement.entry);
            let counted = count_query(client, conditions, entry).await?;
            (accuracy == Accuracy::Estimate || counted.referenced == 0).then_some(counted.total)
        } else {
            None
        };
        let counted = if let Some(counted) = by_query {
            counted
        } else {
            let Some(entries) = count_entries(facade, client, plan, conditions, budget).await?
            else {
                tracing::info!(
                    budget = facade.search_limits().max_total_rows,
                    "the count would read more rows than facade.search_total_rows_max; the total is left out"
                );
                return Ok(None);
            };
            u64::try_from(entries).unwrap_or(u64::MAX)
        };
        total = total.saturating_add(counted);
    }
    Ok(Some(total))
}

/// Whether one AQL count gives the exact number of entries one declaration
/// matches.
///
/// It does when the query binds no node, no `_id` narrows the entries, no
/// condition of the context keeps an entry from being a resource, and
/// the template places the context's entry only among the composition's own
/// `content` items, so each entry `CONTAINS` finds is one [`matched`]
/// answers. A bound node can stand outside every entry and an `_id` names
/// entries by their place, so only the rows tell those apart.
fn counts_exactly(plan: &Plan<'_>, conditions: &Conditions) -> bool {
    conditions.node_count() == 0
        && plan.ids.is_empty()
        && !splits_into_resources(plan)
        && plan.program.program().openehr_condition().is_none()
        && plan
            .declared
            .placement()
            .is_some_and(|placement| placement.top_level)
}

/// What one count query answers.
struct Counted {
    /// The entries about the patient, each `referenced` one taken for theirs.
    total: u64,
    /// Those among them whose subject has an `external_ref`.
    referenced: u64,
}

/// Runs the count query of one declaration and returns its numbers.
async fn count_query(
    client: &CdrClient,
    conditions: &Conditions,
    entry: Option<&Node>,
) -> Result<Counted, Refusal> {
    let rows = rows_of(
        client,
        &aql::count_request(conditions, entry),
        status::of_query_refusal,
    )
    .await?;
    let number = |column: usize| {
        rows.first()
            .and_then(|row| row.get(column))
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| {
                malformed_answer("the CDR answered the count query with no readable count")
            })
    };
    let by_subject = conditions.node_count() == 0 && entry.is_some_and(aql::names_a_subject);
    Ok(Counted {
        total: number(0)?,
        referenced: if by_subject { number(1)? } else { 0 },
    })
}

/// Whether the context of `plan` splits an entry into more than one resource
/// of its own type going out of openEHR.
///
/// "Each occurrence of an event (if there is more than one) will create a new
/// `DiagnosticReport`" (`types-of-mappings/concept-type/HierarchyMappings.adoc`,
/// §split), so such an entry answers as many resources as the run creates.
fn splits_into_resources(plan: &Plan<'_>) -> bool {
    plan.program
        .program()
        .hierarchy()
        .and_then(Hierarchy::split_fhir)
        .and_then(Split::create)
        == Some(Create::Resource)
}

/// Returns the number of resources the rows of one declaration answer, or
/// `None` when they run past what is left of `budget`.
///
/// Each entry answers one resource, unless its context splits it into more
/// or an `_id` names the resources it keeps; then the entry is mapped and
/// the resources [`count_units`] keeps are counted. Each page asks for one
/// row past the budget, which tells a declaration that fits it from one that
/// does not, and a page past it is refused before any of its rows is mapped.
async fn count_entries(
    facade: &Facade,
    client: &CdrClient,
    plan: &Plan<'_>,
    conditions: &Conditions,
    budget: &mut u64,
) -> Result<Option<usize>, Refusal> {
    let page = i64::from(facade.search_limits().max_count.max(1));
    let mut counted: BTreeSet<(String, usize)> = BTreeSet::new();
    let by_resource = splits_into_resources(plan) || !plan.named.is_empty();
    let mut resources: usize = 0;
    let mut offset: i64 = 0;
    loop {
        let fetch = i64::try_from(budget.saturating_add(1))
            .unwrap_or(i64::MAX)
            .min(page);
        let request = aql::rows_request(conditions, &plan.order, offset, fetch);
        let rows = rows_of(client, &request, status::of_query_refusal).await?;
        let read_rows = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        let Some(left) = budget.checked_sub(read_rows) else {
            return Ok(None);
        };
        *budget = left;
        for (position, row) in rows.iter().enumerate() {
            let read = read_row(facade, plan, row, position)?;
            for entry in matched(plan, &read, row, position)? {
                if !entry.is_about_patient() || !entry.is_admitted() {
                    continue;
                }
                let fresh = counted.insert((read.version.value().to_owned(), entry.ordinal()));
                if fresh && by_resource {
                    resources = resources
                        .saturating_add(count_units(facade, client, plan, &read, &entry).await?);
                }
            }
        }
        let fetched = i64::try_from(rows.len()).unwrap_or(i64::MAX);
        if fetched < fetch {
            return Ok(Some(if by_resource {
                resources
            } else {
                counted.len()
            }));
        }
        offset = offset.saturating_add(fetched);
    }
}

/// Returns how many resources of the searched type one entry answers that
/// carry an id every `_id` occurrence names.
/// An entry that is not given counts as one where the search names it
/// ([`asked_at`]), since nothing says how many resources it holds.
///
/// The entry is mapped as a page maps it, under the id the identity map holds
/// for it or would record, and nothing is recorded: a count only reads
/// (<https://hl7.org/fhir/R4/search.html>, §3.1.1.5.8).
async fn count_units(
    facade: &Facade,
    client: &CdrClient,
    plan: &Plan<'_>,
    read: &Row,
    entry: &Entry,
) -> Result<usize, Refusal> {
    let (id, binding) = facade
        .ingest(client.clone())
        .entry_identity(site_of(plan, read, entry))
        .await?;
    let units = entry_units(
        facade,
        client,
        plan,
        (read, entry),
        &id,
        Read::Counted(&binding),
    )
    .await;
    match units {
        Ok(units) => Ok(units
            .own
            .iter()
            .filter(|(unit, _)| is_asked(plan, unit))
            .count()),
        Err(refused) if matches!(refused.cause(), Some(Cause::SeveralValues | Cause::NoForm)) => {
            let asked = asked_at(facade, plan, (read, entry), &id).await?;
            Ok(usize::from(!asked.is_empty()))
        }
        Err(refused) => Err(refused.into()),
    }
}
