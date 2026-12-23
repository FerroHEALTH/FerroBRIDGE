// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail: the bridge's record of every change an operator made
//! and every sign-in, newest first.
//!
//! `GET /audit` pages the record by a range of days, an actor and an
//! action, and `GET /audit/export` answers the same selection as the CSV
//! the bridge writes. A day is a day in the time zone the page shows times
//! in. No specification governs these pages: our own design.

use ferrobridge_operator_api::audit::Page;
use ferrobridge_operator_api::operators::Operators;
use jiff::ToSpan as _;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::http::handlers::refused;
use crate::views::audit::{AuditPage, Days, Filters, SIZES, actors};
use crate::views::failures::assignees;
use crate::views::operator::OperatorToken;
use crate::views::preferences::{Preferences, TimeZoneName};

/// The filters of the trail, from the address.
#[laravel::query]
#[derive(Debug)]
pub struct AuditQuery {
    /// The first day, an ISO day.
    pub from: Option<String>,
    /// The last day, an ISO day, included.
    pub to: Option<String>,
    /// The browser's time zone, which the page shows times in while the
    /// operator chose none.
    pub zone: Option<String>,
    /// The actor, by the subject of their token.
    pub actor: Option<String>,
    /// The action.
    pub action: Option<String>,
    /// The page, from 1.
    #[default = 1]
    pub page: u32,
    /// The actions one page holds.
    #[default = 25]
    pub size: u32,
}

impl AuditQuery {
    /// The time zone the days are read in: the operator's own choice, else the
    /// browser's as the page names it, else UTC.
    ///
    /// # Errors
    /// Fails with `422` for a zone the IANA database does not hold.
    fn zone(&self, chosen: Preferences) -> laravel::Result<TimeZone> {
        let named = self.zone.clone().filter(|zone| !zone.is_empty());
        let name = match (chosen.time_zone, named) {
            (Some(chosen), _) => chosen,
            (None, Some(named)) => {
                TimeZoneName::try_from(named).map_err(|_unknown| laravel::abort(422))?
            }
            (None, None) => return Ok(TimeZone::UTC),
        };
        TimeZone::get(&String::from(name)).map_err(|_unknown| laravel::abort(422))
    }

    /// The filters of the query.
    ///
    /// # Errors
    /// Fails with `422` for a page size the trail does not offer, a day
    /// that is no ISO day, one end of a range without the other, or a last
    /// day before the first.
    fn filters(self) -> laravel::Result<Filters> {
        if !SIZES.contains(&self.size) {
            return Err(laravel::abort(422));
        }
        let days = match (non_empty(self.from), non_empty(self.to)) {
            (None, None) => None,
            (Some(from), Some(to)) => {
                if day(&from)? > day(&to)? {
                    return Err(laravel::abort(422));
                }
                Some(Days { from, to })
            }
            (Some(_), None) | (None, Some(_)) => return Err(laravel::abort(422)),
        };
        Ok(Filters {
            days,
            actor: non_empty(self.actor),
            action: non_empty(self.action),
            page: self.page.max(1),
            size: self.size,
        })
    }
}

/// `value`, unless it is empty.
fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

/// The ISO day `text`.
///
/// # Errors
/// Fails with `422` for text that is no ISO day.
fn day(text: &str) -> laravel::Result<Date> {
    text.parse::<Date>()
        .map_err(|_unreadable| laravel::abort(422))
}

/// The instant `day` starts at in `zone`, RFC 3339.
///
/// # Errors
/// Fails with `422` for a day `zone` cannot place.
fn start(day: Date, zone: &TimeZone) -> laravel::Result<String> {
    day.to_zoned_datetime(zone.clone())
        .map(|start| start.timestamp().to_string())
        .map_err(|_out_of_range| laravel::abort(422))
}

/// The bridge's query for `filters`: the days as the instants that bound them
/// in `zone`, the last one exclusive, and the page as an offset when `paged`.
///
/// # Errors
/// Fails with `422` for a last day with no day after it, or a day `zone`
/// cannot place.
fn asked(
    filters: &Filters,
    zone: &TimeZone,
    paged: bool,
) -> laravel::Result<Vec<(&'static str, String)>> {
    let mut query = Vec::new();
    if let Some(days) = &filters.days {
        let after = day(&days.to)?
            .checked_add(1.day())
            .map_err(|_overflow| laravel::abort(422))?;
        query.push(("from", start(day(&days.from)?, zone)?));
        query.push(("to", start(after, zone)?));
    }
    if let Some(actor) = &filters.actor {
        query.push(("actor", actor.clone()));
    }
    if let Some(action) = &filters.action {
        query.push(("action", action.clone()));
    }
    if paged {
        query.push((
            "offset",
            filters
                .page
                .saturating_sub(1)
                .saturating_mul(filters.size)
                .to_string(),
        ));
        query.push(("limit", filters.size.to_string()));
    }
    Ok(query)
}

/// `GET /audit`: one page of the record, newest first. A bridge that keeps
/// no record draws the page with no list.
///
/// # Errors
/// Fails with `422` for filters the trail does not read, and with the
/// status of a refused read.
pub async fn index(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let query: AuditQuery = request.query().await?;
    let zone = query.zone(Preferences::of(&request))?;
    let filters = query.filters()?;
    let asked = asked(&filters, &zone, true)?;
    let (page, operators) = tokio::try_join!(
        bridge.read_kept::<Page>(&token, &["operator", "audit"], &asked),
        bridge.read_kept::<Operators>(&token, &["operator", "operators"], &[]),
    )
    .map_err(|error| refused(&error))?;
    let known = assignees(operators);
    let trail = page.map(|page| AuditPage {
        rows: page.actions,
        total: page.total,
        actors: actors(page.actors, &known),
        actions: page.action_names,
        filters,
    });
    Ok(inertia::render("Audit/Index", props! { trail => trail }).into_response())
}

/// `GET /audit/export`: the whole selection as the bridge's CSV, as a
/// download.
///
/// # Errors
/// Fails with `422` for filters the trail does not read, and with the
/// status of a refused read.
pub async fn export(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let query: AuditQuery = request.query().await?;
    let zone = query.zone(Preferences::of(&request))?;
    let asked = asked(&query.filters()?, &zone, false)?;
    let csv = bridge
        .read_bytes(&token, &["operator", "audit.csv"], &asked)
        .await
        .map_err(|error| refused(&error))?;
    Ok(csv
        .with_header("content-type", "text/csv; charset=utf-8")
        .with_header(
            "content-disposition",
            "attachment; filename=\"ferrobridge-audit-trail.csv\"",
        )
        .with_header("cache-control", "no-store")
        .into_response())
}
