// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `If-None-Exist` on the create of a party, the conditional create of FHIR R4.
//!
//! "If it finds one match, the server ignores the post and returns 200 OK" and "If it
//! finds more than one match, the server returns a 412 Precondition Failed error"
//! (<https://hl7.org/fhir/R4/http.html#ccreate>). The search is the one a `GET` of the type
//! runs on `_id` or `identifier`, for the same caller. A `name` is refused: the sender would
//! take a namesake, or whoever's name starts alike, for the new person. The CDR may refuse that caller a match, and a create would
//! then store a person a second time, so it is refused with the `403` the search answers.
//! No specification governs either case: our own design.

use axum::response::Response;
use ferrohealth_smart::scope::Permission;
use fhir_search::escape::escape;
use fhir_types::codec::Value;
use http::StatusCode;
use secrecy::ExposeSecret as _;

use super::Found;
use super::WITHHELD;
use super::bad_request;
use super::find;
use super::request;
use super::withheld;
use crate::cdr::CdrClient;
use crate::facade::media;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::party;
use crate::facade::party::Call;
use crate::facade::reply;
use crate::facade::reply::Header;
use crate::facade::reply::Refusal;
use crate::facade::search::bundle::Match;
use crate::facade::search::criteria::Handling;
use crate::facade::search::identifier::IdentifierSearch;
use crate::facade::search::party::IDENTIFIER;
use crate::facade::search::party::NAME;
use crate::identity::subject::Subject;

/// The header that makes a create conditional.
const IF_NONE_EXIST: &str = "If-None-Exist";

/// The most matches the search reads: two tell that there are several, and a party that
/// cannot be given stands among them.
const READ: u32 = 10;

/// Evaluates `If-None-Exist` on the create of a `resource_type`, searching through
/// `client`; `None` when the create proceeds.
///
/// # Errors
///
/// Returns a `400` when the header names no search this server runs on the type, a `403`
/// when the caller may not search it or the CDR withholds every match, a `412` when several
/// match or the one that does cannot be given, and the refusal of a search that failed.
pub(crate) async fn if_none_exist(
    call: Call<'_>,
    client: &CdrClient,
    resource_type: &str,
) -> Result<Option<Response>, Refusal> {
    let Some(value) = call.cx.headers.get(IF_NONE_EXIST) else {
        return Ok(None);
    };
    party::admit(call.cx.access, Permission::Search, resource_type, None)?;
    let query = value.to_str().map_err(|_unreadable| {
        reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid)
                .diagnosing(format!("the {IF_NONE_EXIST} header is not text")),
        )
    })?;
    let facade = call.cx.facade;
    let queries = facade
        .party_search()
        .and_then(|search| search.of_type(resource_type))
        .ok_or_else(|| {
            bad_request(&format!(
                "{IF_NONE_EXIST} is not supported on a {resource_type}, since this server is configured with no search for one: nothing is stored"
            ))
        })?;
    let pairs = media::query_pairs(query.trim_start_matches('?').as_bytes());
    let mut taken = queries.parameters();
    taken.retain(|parameter| *parameter != NAME);
    for (name, _) in &pairs {
        if name == NAME {
            return Err(bad_request(&format!(
                "{IF_NONE_EXIST} does not take {NAME}, since a name does not tell one person from another: send an identifier. Nothing is stored"
            )));
        }
        if !taken.contains(&name.as_str()) {
            return Err(bad_request(&format!(
                "{IF_NONE_EXIST} names {name}, and on a {resource_type} it takes one of {}",
                taken.join(", ")
            )));
        }
    }
    let mut request = request::read(facade, resource_type, queries, &pairs, Handling::Strict)?;
    request.count = READ;
    let every = |_uid: &str| true;
    let party = (call.loaded, resource_type);
    let found = find(facade, client, party, queries, &request, &every).await?;
    tracing::info!(
        resource_type,
        matches = found.matches.len(),
        left_out = found.left_out.len(),
        withheld = found.withheld,
        "a conditional create searched for the party"
    );
    judged(call, resource_type, found)
}

/// What the CDR says of a number.
#[derive(Debug)]
pub(crate) enum Known {
    /// It was not asked, since no query for a number and its system is configured.
    Unasked,
    /// Nobody it holds has the number.
    Nobody,
    /// The party of this id has it.
    One(String),
    /// The parties of these ids have it.
    Several(Vec<String>),
    /// One may have it that cannot be given; an issue for each that says why.
    Unclear(Vec<Issue>),
    /// The CDR refuses the query, and will again.
    Refused(Refusal),
}

/// Asks the CDR through `client` for the parties of the type `resource_type` that have the
/// number the identity source knows `document` by.
///
/// It asks with the system of the number, since the number alone is that of a stranger in
/// another hospital too, and takes nobody who is not given with both. Without a query for a
/// system the CDR cannot be asked. It answers a create and gives the caller no party, so it
/// asks for no scope to search.
///
/// # Errors
///
/// Returns the refusal of a search that a repeat may answer ([`is_passing`]).
pub(crate) async fn known_by_number(
    call: Call<'_>,
    client: &CdrClient,
    resource_type: &str,
    document: &Value,
) -> Result<Known, Refusal> {
    let facade = call.cx.facade;
    let Some(queries) = facade
        .party_search()
        .and_then(|search| search.of_type(resource_type))
        .filter(|queries| (queries.identifier()).is_some_and(IdentifierSearch::resolves_systems))
    else {
        return Ok(Known::Unasked);
    };
    let subject = facade
        .settings()
        .subject
        .patient(document)
        .map_err(|error| {
            reply::refusal(
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::error(IssueType::Required)
                    .diagnosing(ferrohealth_server::run::chain(&error)),
            )
        })?;
    let Subject::Identified(number) = subject else {
        return Ok(Known::Unasked);
    };
    let token = format!(
        "{}|{}",
        escape(number.system()),
        escape(number.value().expose_secret())
    );
    let pairs = [(String::from(IDENTIFIER), token)];
    let mut request = request::read(facade, resource_type, queries, &pairs, Handling::Strict)?;
    request.count = READ;
    let every = |_uid: &str| true;
    let party = (call.loaded, resource_type);
    let found = match find(facade, client, party, queries, &request, &every).await {
        Ok(found) => found,
        Err(refused) if is_passing(refused.status()) => return Err(refused),
        Err(refused) => {
            tracing::warn!(status = %refused.status(), "the CDR refuses the search for the number of a patient, so a person has to look");
            return Ok(Known::Refused(refused));
        }
    };
    let is_all = !found.more && !found.withheld && found.left_out.is_empty();
    let has_number = |one: &Match| {
        let identifiers = one.resource.get("identifier").and_then(Value::as_array);
        identifiers.into_iter().flatten().any(|held| {
            let text = |name: &str| held.get(name).and_then(Value::as_str);
            text("system") == Some(number.system())
                && text("value") == Some(number.value().expose_secret())
        })
    };
    Ok(match found.matches.as_slice() {
        [] if is_all => Known::Nobody,
        [only] if is_all && has_number(only) => Known::One(only.id.as_str().to_owned()),
        several if several.len() > 1 && several.iter().all(has_number) => Known::Several(
            several
                .iter()
                .map(|one| one.id.as_str().to_owned())
                .collect(),
        ),
        _ => {
            let shielded = Issue::error(IssueType::Suppressed).diagnosing(WITHHELD);
            let withheld = found.withheld.then_some(shielded);
            Known::Unclear(withheld.into_iter().chain(found.left_out).collect())
        }
    })
}

/// Whether a search refused with `status` may be answered when it is sent again: the CDR did
/// not answer or failed. A CDR that does not serve the query (`501`), or refuses it, will
/// refuse it again.
fn is_passing(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
    )
}

/// Returns what a create answers whose search `found` a party, `None` when it found none.
fn judged(call: Call<'_>, resource_type: &str, found: Found) -> Result<Option<Response>, Refusal> {
    let is_all = !found.more && !found.withheld && found.left_out.is_empty();
    match found.matches.as_slice() {
        [] if is_all => Ok(None),
        [] if found.withheld => Err(withheld(found.left_out)),
        [only] if is_all => Ok(Some(existing(call, resource_type, only))),
        [] => {
            let mut issues = vec![precondition(format!(
                "{IF_NONE_EXIST} matches a {resource_type} that this server cannot give, so nothing is stored"
            ))];
            issues.extend(found.left_out);
            Err(reply::refusals(
                StatusCode::PRECONDITION_FAILED,
                &issues,
                &[],
            ))
        }
        _ => Err(reply::refusal(
            StatusCode::PRECONDITION_FAILED,
            precondition(format!(
                "{IF_NONE_EXIST} matches more than one {resource_type}, so this server cannot decide which one the create would duplicate, and nothing is stored"
            )),
        )),
    }
}

/// Returns the issue of a create that is refused, saying `why`.
fn precondition(why: String) -> Issue {
    Issue::error(IssueType::Duplicate).diagnosing(why)
}

/// Returns the `200` of the party that exists, with where it stands, as `Prefer` asks.
fn existing(call: Call<'_>, resource_type: &str, only: &Match) -> Response {
    let base = call.cx.facade.settings().base_url.trim_end_matches('/');
    let address = format!("{base}/{resource_type}/{}", only.id.as_str());
    let version = only
        .resource
        .get("meta")
        .and_then(|meta| meta.get("versionId")?.as_str());
    let headers = version.map_or_else(
        || vec![Header::location(&address)],
        |version| {
            vec![
                Header::location(&format!("{address}/_history/{version}")),
                Header::entity_tag(version),
            ]
        },
    );
    match media::Prefer::of(call.cx.headers) {
        media::Prefer::Minimal => reply::minimal(StatusCode::OK, &headers),
        media::Prefer::Outcome => reply::issues(
            StatusCode::OK,
            &[
                Issue::information(IssueType::Informational).diagnosing(format!(
                    "{resource_type}/{} matches {IF_NONE_EXIST}, so nothing is stored",
                    only.id.as_str()
                )),
            ],
            &headers,
        ),
        media::Prefer::Representation => reply::resource(StatusCode::OK, &only.resource, &headers),
    }
}
