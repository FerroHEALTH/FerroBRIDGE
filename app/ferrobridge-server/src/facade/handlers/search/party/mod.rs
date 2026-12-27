// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The search interaction on a party type, through Cadasto's experimental
//! AQL demographic extension (`crate::facade::search::party`).
//!
//! `identifier` and `name` run the type's configured query: one page with
//! `offset` and one row more than it answers in `fetch`, so a `next` link is
//! written only when a row is left. Each party uid a row names is read over
//! the ITS-REST 1.1.0 Demographic API, DEVELOPMENT, and mapped back as a read
//! maps it. `_id` reads the one party it names, compared case-sensitively as
//! R4 compares `_id` (<https://hl7.org/fhir/R4/search.html>, §3.1.1.4.1).
//! `_count` is capped at the configured largest page, since "Servers SHALL
//! NOT return more resources than requested", and `_count=0` "shall be
//! treated the same as `_summary=count`" (§3.1.1.5.3): the matches are
//! counted and the searchset carries `total` and no entry. A CDR `400` on a
//! query is the extension's refusal row, a `501`, never an empty searchset.
//! No specification governs a party search beyond those rules: our own
//! design.

mod request;

use axum::response::Response;
use ferrohealth_smart::resource::Access;
use ferrohealth_smart::resource::Compartment;
use ferrohealth_smart::scope::Permission;
use fhir_types::codec::Object;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_its::rest::generated::query::AdhocQueryExecute;
use openehr_its::rest::generated::query::ResultSetRow;

use crate::cdr::CdrClient;
use crate::facade::Facade;
use crate::facade::handlers::write;
use crate::facade::ingest::Cause;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::party;
use crate::facade::party::Held;
use crate::facade::programs::Loaded;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::facade::search::bundle;
use crate::facade::search::bundle::Match;
use crate::facade::search::criteria::Handling;
use crate::facade::search::cursor;
use crate::facade::search::cursor::Position;
use crate::facade::search::identifier;
use crate::facade::search::party::IDENTIFIER;
use crate::facade::search::party::NAME;
use crate::facade::search::party::PartyQueries;
use crate::facade::status;
use crate::identity::FhirResourceId;

use request::Criterion;
use request::Request;

/// What one search found: the matches of the page and, for `_count=0`, the
/// count.
struct Found {
    /// The matches of the page.
    matches: Vec<Match>,
    /// Whether a row is left after the page.
    more: bool,
    /// The number of matches, when the search asked for the count.
    total: Option<u64>,
    /// What the outcome says of each party the query named and the answer does
    /// not hold.
    left_out: Vec<Issue>,
}

impl Found {
    /// Takes the party `held` in: among the matches, or among what is left out
    /// when its record contradicts itself on the death, so that one such person
    /// hides no other.
    async fn take(
        &mut self,
        facade: &Facade,
        loaded: &Loaded,
        (resource_type, uid): (&str, &str),
        held: &Held,
    ) -> Result<(), Refusal> {
        match rendered(facade, loaded, (resource_type, uid), held).await {
            Ok(resource) => {
                let id = FhirResourceId::new(uid).map_err(|error| {
                    write::refuse(&status::Answer::new(
                        status::UPSTREAM,
                        format!("the party uid {uid} is no FHIR id: {error}"),
                    ))
                })?;
                self.matches.push(Match {
                    id,
                    resource,
                    included: Vec::new(),
                });
            }
            Err(refused) if refused.cause() == Some(Cause::DeathUnclear) => {
                let address = format!("{resource_type}/{uid}");
                self.left_out.push(party::unclear::left_out(&address));
            }
            Err(refused) => return Err(refused.into()),
        }
        Ok(())
    }
}

/// Runs one search on the party type `loaded` serves.
pub(super) async fn search(
    facade: &Facade,
    access: &Access,
    loaded: &Loaded,
    resource_type: &str,
    headers: &http::HeaderMap,
    pairs: &[(String, String)],
) -> Result<Response, Refusal> {
    let compartment = access
        .reach(Permission::Search, resource_type)
        .ok_or_else(crate::facade::guard::forbidden)?;
    let queries = facade
        .party_search()
        .and_then(|search| search.of_type(resource_type))
        .ok_or_else(|| {
            reply::refusal(
                StatusCode::NOT_FOUND,
                Issue::error(IssueType::NotSupported).diagnosing(format!(
                    "no search is declared for {resource_type}; GET {}/metadata names the interactions each type supports",
                    crate::mount::BASE_PATH
                )),
            )
        })?;
    let request = request::read(facade, resource_type, queries, pairs, Handling::of(headers))?;
    let client = facade.client_for(headers, access).await?;
    let keep = |uid: &str| match compartment {
        Compartment::Any => true,
        // NOTE: SMART App Launch 2.x scopes-and-launch-context.html, a `patient/` token
        // reaches the one `Patient` its launch context names, so a search keeps only it.
        Compartment::Patient(ref patient) => resource_type == "Patient" && uid == patient.as_str(),
    };
    if matches!(compartment, Compartment::Patient(_)) && resource_type != "Patient" {
        return Err(crate::facade::guard::forbidden());
    }
    let found = match request.criterion {
        Criterion::Id(ref id) => {
            by_id(
                facade,
                &client,
                loaded,
                (resource_type, id),
                &request,
                &keep,
            )
            .await?
        }
        Criterion::Identifier(_) | Criterion::Name(_) => {
            let aql = query_of(queries, &request)?;
            by_query(
                facade,
                &client,
                loaded,
                resource_type,
                &aql,
                &request,
                &keep,
            )
            .await?
        }
    };
    answer(facade, resource_type, &request, &found)
}

/// Returns the configured query the criterion of `request` runs.
fn query_of(queries: &PartyQueries, request: &Request) -> Result<AdhocQueryExecute, Refusal> {
    match request.criterion {
        Criterion::Identifier(ref token) => queries
            .identifier()
            .ok_or_else(|| bad_request(&format!("{IDENTIFIER} is not configured")))?
            .request(token)
            .map_err(|error| bad_request(&format!("{IDENTIFIER}: {error}"))),
        Criterion::Name(ref value) => queries
            .name()
            .ok_or_else(|| bad_request(&format!("{NAME} is not configured")))?
            .request(value)
            .map_err(|error| bad_request(&format!("{NAME}: {error}"))),
        Criterion::Id(_) => Err(bad_request("_id runs no query")),
    }
}

/// Finds the parties a configured query names.
async fn by_query(
    facade: &Facade,
    client: &CdrClient,
    loaded: &Loaded,
    resource_type: &str,
    aql: &AdhocQueryExecute,
    request: &Request,
    keep: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Found, Refusal> {
    let page = usize::try_from(request.count).unwrap_or(usize::MAX);
    if request.count == 0 {
        let rows = run(client, aql).await?;
        let total = uids(&rows)?.iter().filter(|uid| keep(uid)).count();
        return Ok(Found {
            matches: Vec::new(),
            more: false,
            total: Some(u64::try_from(total).unwrap_or(u64::MAX)),
            left_out: Vec::new(),
        });
    }
    let fetch = i64::from(request.count).saturating_add(1);
    let paged = crate::facade::search::party::page(aql.clone(), request.offset, fetch);
    let rows = run(client, &paged).await?;
    let more = rows.len() > page;
    let mut found = uids(&rows)?;
    found.truncate(page);
    found.retain(|uid| keep(uid));
    let (demographic, class) = party::reach(client, loaded)?;
    let mut answered = Found {
        matches: Vec::with_capacity(found.len()),
        more,
        total: None,
        left_out: Vec::new(),
    };
    for uid in &found {
        let held = party::get(demographic, class, resource_type, uid).await?;
        if served(facade, loaded, &held) {
            answered
                .take(facade, loaded, (resource_type, uid), &held)
                .await?;
        } else {
            answered
                .left_out
                .push(unmapped((resource_type, uid), &held));
        }
    }
    Ok(answered)
}

/// Finds the one party `_id` names, or none.
///
/// An id that is no `uid`, or a party of another template, names nothing
/// this type serves, so it matches nothing.
async fn by_id(
    facade: &Facade,
    client: &CdrClient,
    loaded: &Loaded,
    (resource_type, id): (&str, &str),
    request: &Request,
    keep: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Found, Refusal> {
    let mut held = None;
    if request.offset == 0 && keep(id) && HierObjectId::new(id).is_ok() {
        let (demographic, class) = party::reach(client, loaded)?;
        held = party::find(demographic, class, id)
            .await?
            .filter(|found| served(facade, loaded, found));
    }
    if request.count == 0 {
        return Ok(Found {
            matches: Vec::new(),
            more: false,
            total: Some(u64::from(held.is_some())),
            left_out: Vec::new(),
        });
    }
    let mut answered = Found {
        matches: Vec::new(),
        more: false,
        total: None,
        left_out: Vec::new(),
    };
    if let Some(ref found) = held {
        answered
            .take(facade, loaded, (resource_type, id), found)
            .await?;
    }
    Ok(answered)
}

/// Whether a program of this server reads the definition `held` stands under.
fn served(facade: &Facade, loaded: &Loaded, held: &Held) -> bool {
    let programs = facade.programs();
    party::template_of(held)
        .and_then(|stored| programs.reader(loaded, stored))
        .is_some()
}

/// Says that a party the query named is not in the answer, since it stands under
/// a definition this server does not map, such as one of a site's own.
///
/// One such party must not hide the others, and leaving it out in silence would
/// read as nobody found. No specification governs this: our own design.
fn unmapped((resource_type, uid): (&str, &str), held: &Held) -> Issue {
    Issue::warning(IssueType::NotSupported)
        .diagnosing(format!(
            "{resource_type}/{uid} matches and is not in this answer: it is a party of the \
             template {}, which this server does not map",
            party::template_of(held).unwrap_or("(none)")
        ))
        .at(format!("{resource_type}/{uid}"))
}

/// Maps one party back as a read maps it.
async fn rendered(
    facade: &Facade,
    loaded: &Loaded,
    (resource_type, uid): (&str, &str),
    held: &Held,
) -> Result<Object, Refused> {
    let programs = facade.programs();
    let accepted = party::accept(&programs, loaded, (resource_type, uid), held)?;
    party::render(facade.renders(), &accepted).await
}

/// Returns the searchset of what one search found.
#[expect(
    clippy::disallowed_methods,
    reason = "an identifier minted here is random by design and keys no ordered index, a random version 4 UUID"
)]
fn answer(
    facade: &Facade,
    resource_type: &str,
    request: &Request,
    found: &Found,
) -> Result<Response, Refusal> {
    let base = facade.settings().base_url.as_str();
    let fingerprint = cursor::fingerprint(resource_type, &request.used);
    let cursor_at = |offset: i64| {
        cursor::encode(
            Position {
                declaration: 0,
                offset,
                skip: 0,
            },
            &fingerprint,
        )
    };
    let page_url = |cursor: Option<&str>| {
        bundle::page_url(base, resource_type, &request.used, request.count, cursor)
    };
    let next = found
        .more
        .then(|| cursor_at(request.offset.saturating_add(i64::from(request.count))));
    let current = (request.offset > 0).then(|| cursor_at(request.offset));
    let envelope = bundle::Envelope {
        id: &uuid::Uuid::new_v4().to_string(),
        last_updated: &jiff::Timestamp::now().to_string(),
        base,
        resource_type,
        total: found.total,
        self_link: page_url(current.as_deref()),
        next_link: next.as_deref().map(|cursor| page_url(Some(cursor))),
        outcome: super::issues::ignored_issues(&request.ignored)
            .into_iter()
            .chain(found.left_out.iter().cloned())
            .collect(),
    };
    tracing::info!(
        resource_type,
        matches = found.matches.len(),
        paged = found.more,
        counted = found.total.is_some(),
        left_out = found.left_out.len(),
        "the party search answered"
    );
    super::searchset_reply(&envelope, &found.matches)
}

/// Returns the party uids `rows` name.
fn uids(rows: &[ResultSetRow]) -> Result<Vec<String>, Refusal> {
    identifier::uids(rows)
        .map_err(|error| write::refuse(&status::Answer::new(status::UPSTREAM, error.to_string())))
}

/// Runs one query and returns its rows.
async fn run(client: &CdrClient, aql: &AdhocQueryExecute) -> Result<Vec<ResultSetRow>, Refusal> {
    super::rows_of(client, aql, |upstream| {
        status::of_extension_refusal(upstream, "party")
    })
    .await
}

/// Returns a `400` with `not-supported` diagnosing `text`.
fn bad_request(text: &str) -> Refusal {
    reply::refusal(
        StatusCode::BAD_REQUEST,
        Issue::error(IssueType::NotSupported).diagnosing(text.to_owned()),
    )
}
