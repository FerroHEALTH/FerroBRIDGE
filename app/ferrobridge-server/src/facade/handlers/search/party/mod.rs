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

pub(crate) mod conditional;
mod request;

use axum::response::Response;
use ferrohealth_smart::resource::Access;
use ferrohealth_smart::resource::Compartment;
use ferrohealth_smart::scope::Permission;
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
use crate::facade::party::not_given;
use crate::facade::party::not_given::Given;
use crate::facade::party::not_given::NotGiven;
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
    /// Whether the CDR refuses the caller a party that matches ([`is_withheld`]).
    withheld: bool,
}

impl Found {
    /// Takes the party `uid` names in as it is `given`: among the matches, or among
    /// what is left out, so that one party that cannot be given hides no other.
    fn take(&mut self, (resource_type, uid): (&str, &str), given: Given) -> Result<(), Refusal> {
        let resource = match given {
            Given::Resource(resource) => resource,
            Given::Deleted => {
                let party = NotGiven::absent(&format!("{resource_type}/{uid}"));
                self.left_out.push(party.matched());
                return Ok(());
            }
            Given::Not(party) => {
                self.left_out.push(party.matched());
                return Ok(());
            }
        };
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
    let party = (loaded, resource_type);
    let found = find(facade, &client, party, queries, &request, &keep).await?;
    answer(facade, resource_type, &request, &found)
}

/// Finds the parties of the type `resource_type` that `request` asks for and `keep` admits.
async fn find(
    facade: &Facade,
    client: &CdrClient,
    (loaded, resource_type): (&Loaded, &str),
    queries: &PartyQueries,
    request: &Request,
    keep: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Found, Refusal> {
    match request.criterion {
        Criterion::Id(ref id) => {
            by_id(facade, client, loaded, (resource_type, id), request, keep).await
        }
        Criterion::Identifier(_) | Criterion::Name(_) => {
            let aql = query_of(queries, request)?;
            by_query(facade, client, loaded, resource_type, &aql, request, keep).await
        }
    }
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
            withheld: false,
        });
    }
    let fetch = i64::from(request.count).saturating_add(1);
    let paged = crate::facade::search::party::page(aql.clone(), request.offset, fetch);
    let rows = run(client, &paged).await?;
    let more = rows.len() > page;
    let mut found = uids(&rows)?;
    found.truncate(page);
    found.retain(|uid| keep(uid));
    let reached = party::reach(client, loaded)?;
    let mut answered = Found {
        matches: Vec::new(),
        more,
        total: None,
        left_out: Vec::new(),
        withheld: false,
    };
    for uid in &found {
        let address = format!("{resource_type}/{uid}");
        match not_given::given((facade, loaded), reached, uid, &address).await {
            Ok(given) => answered.take((resource_type, uid), given)?,
            Err(ref refused) if is_withheld(client, refused) => answered.withheld = true,
            Err(refused) => return Err(refused.into()),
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
    let address = format!("{resource_type}/{id}");
    let mut found = None;
    let mut withheld = false;
    if request.offset == 0 && keep(id) && HierObjectId::new(id).is_ok() {
        let (demographic, class) = party::reach(client, loaded)?;
        found = match party::find(demographic, class, id).await {
            Ok(held) => held
                .filter(|held| party::served(&facade.programs(), loaded, held))
                .map(Ok),
            Err(ref refused) if is_withheld(client, refused) => {
                withheld = true;
                None
            }
            Err(refused) => Some(Err(NotGiven::of(refused, &address)?)),
        };
    }
    if request.count == 0 {
        return Ok(Found {
            matches: Vec::new(),
            more: false,
            total: Some(u64::from(found.is_some())),
            left_out: Vec::new(),
            withheld,
        });
    }
    let mut answered = Found {
        matches: Vec::new(),
        more: false,
        total: None,
        left_out: Vec::new(),
        withheld,
    };
    if let Some(found) = found {
        let given = match found {
            Ok(held) => not_given::rendered((facade, loaded), &address, &held).await?,
            Err(party) => Given::Not(party),
        };
        answered.take((resource_type, id), given)?;
    }
    Ok(answered)
}

/// Whether `refused` is the `403` of the CDR on one party, to the caller `client` calls
/// it for. A `403` on the bridge's own credential says nothing of the party.
fn is_withheld(client: &CdrClient, refused: &Refused) -> bool {
    client.on_behalf().is_some() && refused.cause() == Some(Cause::PartyWithheld)
}

/// What a caller is told whom the CDR refuses a match of a search.
///
/// It gives no address and no number, since either would tell the caller of a person
/// who is shielded from them. R4 has `suppressed` for "Some information was not or
/// might not have been returned due to business rules, consent or privacy rules, or access
/// permission constraints"
/// (<https://hl7.org/fhir/R4/valueset-issue-type.html>).
const WITHHELD: &str = "the CDR refuses you one or more matches of this search, so this is not all there is. Do not register anybody again because they are not in this answer: ask a colleague who may see them";

/// Returns the `403` of a search that gives nobody, since the CDR refuses the caller each
/// match but those `left_out` names.
///
/// A program that counts the matches would take a `200` for "not known here" and offer to
/// register the person again. It answers a search of one page alone: on a later page the
/// caller has the matches before it, and an error could cost them those. No specification
/// governs this: our own design.
fn withheld(left_out: Vec<Issue>) -> Refusal {
    let mut issues = vec![Issue::error(IssueType::Suppressed).diagnosing(WITHHELD)];
    issues.extend(left_out);
    reply::refusals(StatusCode::FORBIDDEN, &issues, &[])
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
    let is_whole_answer = request.offset == 0 && !found.more;
    if found.withheld && found.matches.is_empty() && is_whole_answer {
        return Err(withheld(found.left_out.clone()));
    }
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
            .chain(
                found
                    .withheld
                    .then(|| Issue::warning(IssueType::Suppressed).diagnosing(WITHHELD)),
            )
            .collect(),
    };
    tracing::info!(
        resource_type,
        matches = found.matches.len(),
        paged = found.more,
        counted = found.total.is_some(),
        left_out = found.left_out.len(),
        withheld = found.withheld,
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
