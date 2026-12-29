// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each entry of a transaction Bundle asks for, read off its `request`
//! before anything is mapped or committed.
//!
//! "Each entry SHALL carry request details (Bundle.entry.request)", and the
//! entries "are each processed separately as if they were an individual
//! interaction" (<https://hl7.org/fhir/R4/http.html#transaction>, §3.1.0.11),
//! so a `POST` is a create (§3.1.0.8), a `PUT` an update of the id its
//! `request.url` names (§3.1.0.4) or, when that URL carries a query, a
//! conditional update (§3.1.0.4.3), and a `GET` a read or search answered
//! after the writes (§3.1.0.11.2). A transaction "SHALL either accept all
//! actions ... or reject all resources" (§3.1.0.11.2), so one entry this
//! server cannot carry out refuses the whole Bundle with the status its own
//! interaction would answer.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use fhir_types::codec::Value;
use fhir_types::r4::bundle::BundleEntry;
use fhir_types::r4::bundle::BundleEntryResponse;
use http::StatusCode;

use crate::cdr::CdrClient;
use crate::cdr::held::Stored;
use crate::facade::Facade;
use crate::facade::handlers::batch;
use crate::facade::handlers::conditional;
use crate::facade::handlers::read;
use crate::facade::handlers::write::store_identifier;
use crate::facade::ingest::Update;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::identity::FhirResourceId;

/// One transaction entry whose search found one resource, which it neither
/// creates nor updates.
#[derive(Debug)]
pub(super) struct Matched {
    /// The entry's position in the Bundle.
    pub(super) position: usize,
    /// The resource type the entry names.
    resource_type: String,
    /// The logical id of the resource the search found.
    id: FhirResourceId,
}

/// What a transaction Bundle's entries ask for.
#[derive(Debug, Default)]
pub(super) struct Plan {
    /// The entries that update a resource, by position.
    pub(super) updates: BTreeMap<usize, Update>,
    /// The `POST` entries whose `ifNoneExist` found one resource.
    pub(super) matched: Vec<Matched>,
    /// The positions of the `GET` entries, answered after the writes.
    pub(super) reads: Vec<usize>,
}

impl Plan {
    /// Returns the positions of the entries the ingest neither maps nor
    /// commits: the matched ones and the reads.
    pub(super) fn passed_over(&self) -> BTreeSet<usize> {
        self.matched
            .iter()
            .map(|found| found.position)
            .chain(self.reads.iter().copied())
            .collect()
    }
}

/// The parts of one entry's `request` this plan reads.
struct Request<'a> {
    /// The entry's position in the Bundle.
    position: usize,
    /// The HTTP verb.
    method: &'a str,
    /// The URL relative to the service base, without its query.
    path: &'a str,
    /// The query of the URL, when it carries one.
    query: Option<&'a str>,
    /// The resource the entry carries.
    resource: Option<&'a Value>,
    /// The entry's `request.ifNoneExist`.
    if_none_exist: Option<&'a str>,
    /// The entry's `request.ifMatch`.
    if_match: Option<&'a str>,
}

impl Request<'_> {
    /// Returns the element path of this entry's `member`.
    fn at(&self, member: &str) -> String {
        format!("Bundle.entry[{}].{member}", self.position)
    }

    /// Returns the `resourceType` of the resource the entry carries.
    fn resource_type(&self) -> &str {
        self.resource
            .and_then(|resource| resource.get("resourceType"))
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// Returns the `id` of the resource the entry carries.
    fn resource_id(&self) -> Option<&str> {
        self.resource
            .and_then(|resource| resource.get("id"))
            .and_then(Value::as_str)
    }
}

/// Reads every entry of `bundle` into a [`Plan`].
///
/// # Errors
///
/// Returns the `400` naming every entry with no `request`, no `method` or
/// `url`, or no resource for a `POST` or `PUT`; the `405` of a `DELETE`,
/// `PATCH` or `HEAD`; the refusal a create, update or read of the entry
/// would answer on its own (a type mismatch or id mismatch is `400`, an
/// unknown id `404`, a resource a mapping creates `405`, several matches
/// `412`); and the `400` of two entries that update one resource.
pub(super) async fn plan(
    (facade, client): (&Facade, &CdrClient),
    bundle: &Value,
) -> Result<Plan, Refusal> {
    let base_url = &facade.settings().base_url;
    let listed = bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default();
    let requests = requests_of(listed, base_url)?;
    let mut plan = Plan::default();
    let mut updated: BTreeMap<String, usize> = BTreeMap::new();
    for request in &requests {
        match request.method {
            "POST" => {
                if let Some(found) = create(facade, request).await? {
                    plan.matched.push(found);
                }
            }
            "PUT" => {
                let Some(mut update) = update(facade, request).await? else {
                    continue;
                };
                if let Some(named) = request.if_match {
                    update.standing = Some(followed(client, &update, named).await?);
                }
                let key = format!("{}/{}", request.resource_type(), update.id.as_str());
                if let Some(first) = updated.insert(key.clone(), request.position) {
                    // NOTE: R4 http.html §3.1.0.11.2, "If any resource identities ... overlap in
                    // steps 1-3, then the transaction SHALL fail".
                    return Err(reply::refusal(
                        StatusCode::BAD_REQUEST,
                        Issue::error(IssueType::Invalid)
                            .diagnosing(format!(
                                "two entries of this transaction update {key}; a resource can appear in a transaction once"
                            ))
                            .at(format!("Bundle.entry[{first}]"))
                            .at(format!("Bundle.entry[{}]", request.position)),
                    ));
                }
                plan.updates.insert(request.position, update);
            }
            "GET" => {
                batch::readable(request.path, base_url)?;
                plan.reads.push(request.position);
            }
            method => return Err(unsupported(request, method)),
        }
    }
    Ok(plan)
}

/// Reads the `request` of every entry, or refuses the Bundle with `400`
/// naming each entry that breaks the transaction rules.
///
/// A missing `request` breaks the R4 `Bundle` invariant `bdl-3` ("entry.request
/// mandatory for batch/transaction/history"), `method` and `url` are
/// required members of `Bundle.entry.request`
/// (<https://hl7.org/fhir/R4/bundle-definitions.html#Bundle.entry.request>),
/// and "If the HTTP command is a PUT or POST, then the entry SHALL contain a
/// resource" (<https://hl7.org/fhir/R4/http.html#transaction>, §3.1.0.11);
/// each failed basic validation, which is a `400`
/// (<https://hl7.org/fhir/R4/http.html#create>, §3.1.0.8).
fn requests_of<'a>(listed: &'a [Value], base_url: &str) -> Result<Vec<Request<'a>>, Refusal> {
    let mut requests = Vec::with_capacity(listed.len());
    let mut issues = Vec::new();
    for (position, entry) in listed.iter().enumerate() {
        let request = entry.get("request");
        let member = |name: &str| {
            request
                .and_then(|request| request.get(name))
                .and_then(Value::as_str)
        };
        let (Some(method), Some(url)) = (member("method"), member("url")) else {
            issues.push(
                Issue::error(IssueType::Required)
                    .diagnosing(
                        "each entry of a transaction carries a request with its method and url (bdl-3)",
                    )
                    .at(format!("Bundle.entry[{position}].request")),
            );
            continue;
        };
        let resource = entry.get("resource");
        if resource.is_none() && matches!(method, "POST" | "PUT") {
            issues.push(
                Issue::error(IssueType::Required)
                    .diagnosing(format!(
                        "a {method} entry of a transaction carries the resource it sends"
                    ))
                    .at(format!("Bundle.entry[{position}].resource")),
            );
            continue;
        }
        let relative = batch::relative(url, base_url)?;
        let (path, query) = relative
            .split_once('?')
            .map_or((relative, None), |(path, query)| (path, Some(query)));
        requests.push(Request {
            position,
            method,
            path,
            query,
            resource,
            if_none_exist: member("ifNoneExist"),
            if_match: member("ifMatch"),
        });
    }
    if issues.is_empty() {
        Ok(requests)
    } else {
        Err(Refusal::new(reply::issues(
            StatusCode::BAD_REQUEST,
            &issues,
            &[],
        )))
    }
}

/// Checks a `POST` entry and runs its `ifNoneExist`, returning the resource
/// it found when it found one.
///
/// The create names the type of the resource it carries (§3.1.0.8), and
/// "One Match: The server ignores the post and returns 200 OK. Multiple
/// matches: The server returns a 412 Precondition Failed error"
/// (<https://hl7.org/fhir/R4/http.html#ccreate>, §3.1.0.8.1).
async fn create(facade: &Facade, request: &Request<'_>) -> Result<Option<Matched>, Refusal> {
    let resource_type = request.resource_type();
    if request.path != resource_type || request.query.is_some() {
        return Err(reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid)
                .diagnosing(format!(
                    "a POST entry's request.url names the type of the resource it creates, `{resource_type}`, and it names `{}`",
                    request.path
                ))
                .at(request.at("request.url")),
        ));
    }
    let Some(query) = request.if_none_exist else {
        return Ok(None);
    };
    match one_of(
        facade,
        resource_type,
        query,
        &request.at("request.ifNoneExist"),
    )
    .await?
    {
        Some(id) => Ok(Some(Matched {
            position: request.position,
            resource_type: String::from(resource_type),
            id,
        })),
        None => Ok(None),
    }
}

/// Returns the update a `PUT` entry makes, or nothing for a conditional
/// update whose search found nothing and whose resource carries no id,
/// which creates.
///
/// `PUT [type]/[id]` updates the resource of that id, whose body "SHALL"
/// carry the same id (<https://hl7.org/fhir/R4/http.html#update>, §3.1.0.4);
/// `PUT [type]?[search parameters]` runs the search: "No matches, no id
/// provided: The server creates the resource. No matches, id provided: ...
/// rejects it, if it does not support Update as Create. One Match ... The
/// server performs the update against the matching resource. One Match,
/// resource id provided but does not match resource found: ... 400 Bad
/// Request. Multiple matches: ... 412 Precondition Failed" (§3.1.0.4.3).
/// This server declares `updateCreate` false.
async fn update(facade: &Facade, request: &Request<'_>) -> Result<Option<Update>, Refusal> {
    let resource_type = request.resource_type();
    let carried = request.resource_id();
    let segments: Vec<&str> = request.path.split('/').collect();
    match (segments.as_slice(), request.query) {
        ([named, id], None) if *named == resource_type => {
            if carried != Some(*id) {
                return Err(reply::refusal(
                    StatusCode::BAD_REQUEST,
                    Issue::error(IssueType::Invalid)
                        .diagnosing(format!(
                            "the resource names the id {}, and the entry's request.url names {id}",
                            carried.unwrap_or("none")
                        ))
                        .at(request.at("resource.id")),
                ));
            }
            let id = read::internal_id(id)?;
            bound(facade, resource_type, id, Some(&request.at("request")))
                .await
                .map(Some)
        }
        ([named], Some(query)) if *named == resource_type => {
            let sites = Sites {
                id: request.at("resource.id"),
                search: request.at("request.url"),
            };
            match conditional_update(facade, (resource_type, query), carried, &sites).await? {
                Resolved::Create => Ok(None),
                Resolved::Update(update) => Ok(Some(*update)),
            }
        }
        _ => Err(reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid)
                .diagnosing(format!(
                    "a PUT entry's request.url is `{resource_type}/[id]` or `{resource_type}?[search parameters]`, and it is `{}`",
                    request.path
                ))
                .at(request.at("request.url")),
        )),
    }
}

/// Returns the version of its composition that `update` follows, which the `request.ifMatch` of
/// its entry `named`, as the `If-Match` of the update alone does
/// (<https://hl7.org/fhir/R4/http.html#concurrency>, §3.1.0.5).
///
/// # Errors
///
/// Returns what the update alone answers: a `400` for a value that names no version, a `412` for
/// one that is not the latest, and the refusal of the read.
async fn followed(
    client: &CdrClient,
    update: &Update,
    named: &str,
) -> Result<Arc<Stored>, Refusal> {
    let Update { id, binding, .. } = update;
    let ehr_id = binding.ehr(id).map_err(|error| store_identifier(&error))?;
    let container = binding.container(id);
    let container = container.map_err(|error| store_identifier(&error))?;
    let (version, _) = read::version::version_of_etag(client, &ehr_id, &container, named).await?;
    let stored = read::version::followed_version(client, &ehr_id, &version).await?;
    Ok(Arc::new(stored))
}

/// The element paths a refusal of a conditional update names: the resource's
/// `id` and the search.
#[derive(Debug)]
pub(super) struct Sites {
    /// Where the resource's `id` is.
    pub(super) id: String,
    /// Where the search parameters are.
    pub(super) search: String,
}

/// What a conditional update resolves to.
#[derive(Debug)]
pub(super) enum Resolved {
    /// No resource matched and the resource names no id: the server creates
    /// it.
    Create,
    /// One resource matched: the server updates it.
    Update(Box<Update>),
}

/// Resolves the conditional update `PUT [type]?[search parameters]` of a
/// resource carrying the id `carried`.
///
/// "No matches, no id provided: The server creates the resource. No matches,
/// id provided: The server treats the interaction as an Update as Create
/// interaction (or rejects it, if it does not support Update as Create). One
/// Match, no resource id provided OR (resource id provided and it matches the
/// found resource): The server performs the update against the matching
/// resource. One Match, resource id provided but does not match resource
/// found: The server returns a 400 Bad Request error ... Multiple matches:
/// The server returns a 412 Precondition Failed error"
/// (<https://hl7.org/fhir/R4/http.html#cond-update>, §3.1.0.4.3). This server
/// declares `updateCreate` false, so the second case is the `404` of an
/// update of an unknown id.
///
/// # Errors
///
/// Returns the `404`, `400` and `412` the rule names, the `405` of a matched
/// resource a mapping creates, and the `400` of a search this server cannot
/// answer.
pub(super) async fn conditional_update(
    facade: &Facade,
    (resource_type, query): (&str, &str),
    carried: Option<&str>,
    sites: &Sites,
) -> Result<Resolved, Refusal> {
    match (
        one_of(facade, resource_type, query, &sites.search).await?,
        carried,
    ) {
        (None, None) => Ok(Resolved::Create),
        (None, Some(id)) => Err(unknown(resource_type, id)),
        (Some(found), Some(id)) if found.as_str() != id => Err(reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid)
                .diagnosing(format!(
                    "the conditional update found {resource_type}/{}, and the resource names the id {id}",
                    found.as_str()
                ))
                .at(sites.id.clone()),
        )),
        (Some(found), _) => bound(facade, resource_type, found, Some(&sites.search))
            .await
            .map(|update| Resolved::Update(Box::new(update))),
    }
}

/// Returns the update of the resource `id` names, from where the identity
/// map binds it.
///
/// # Errors
///
/// Returns the `404` of an id no mapping knows, as the single update answers
/// it (`updateCreate` is false), and the `405` of a resource a mapping
/// creates, naming `at` when it is given.
pub(super) async fn bound(
    facade: &Facade,
    resource_type: &str,
    id: FhirResourceId,
    at: Option<&str>,
) -> Result<Update, Refusal> {
    let binding = read::binding(facade, resource_type, &id)
        .await?
        .ok_or_else(|| unknown(resource_type, id.as_str()))?;
    if let Some(ref created) = binding.created {
        // NOTE: a created resource is content of its parent's entry, as the single update of
        // it refuses (R4 http.html §3.1.0.4.2, "405 Method Not allowed").
        let issue = Issue::error(IssueType::NotSupported).diagnosing(
            if created.parent_type == resource_type {
                format!(
                    "{resource_type}/{} is one of several resources that one entry of the record holds, and one of them is not updated apart from the others, so nothing is changed",
                    id.as_str()
                )
            } else {
                format!(
                    "{resource_type}/{} is created by the mapping of {}/{}; update that resource instead",
                    id.as_str(),
                    created.parent_type,
                    created.parent_id
                )
            },
        );
        let issue = match at {
            Some(at) => issue.at(String::from(at)),
            None => issue,
        };
        return Err(reply::refusal(StatusCode::METHOD_NOT_ALLOWED, issue));
    }
    Ok(Update::new(id, binding, None))
}

/// Runs the search `query` of `resource_type`, returning the one resource
/// it found, or nothing.
///
/// # Errors
///
/// Returns the `412` of several matches, naming `at`, and the `400` of a
/// search this server cannot answer.
async fn one_of(
    facade: &Facade,
    resource_type: &str,
    query: &str,
    at: &str,
) -> Result<Option<FhirResourceId>, Refusal> {
    let found = conditional::search(facade, resource_type, query).await?;
    let mut found = found.into_iter();
    match (found.next(), found.next()) {
        (found, None) => Ok(found),
        (Some(_) | None, Some(_)) => Err(reply::refusal(
            StatusCode::PRECONDITION_FAILED,
            Issue::error(IssueType::Duplicate)
                .diagnosing(format!(
                    "the search matches more than one {resource_type}, so this server cannot decide which one is meant"
                ))
                .at(String::from(at)),
        )),
    }
}

/// Returns the `404` of an update of an id no mapping knows, as the single
/// update answers it (`updateCreate` is false).
fn unknown(resource_type: &str, id: &str) -> Refusal {
    reply::refusal(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::NotFound).diagnosing(format!(
            "no mapping knows {resource_type}/{id}; this server does not create a resource on update"
        )),
    )
}

/// Returns the refusal of an entry whose method this server does not carry
/// out in a transaction.
///
/// "If the server refuses to delete resources of that type as a blanket
/// policy, then it should return the 405 Method not allowed status code"
/// (<https://hl7.org/fhir/R4/http.html#delete>, §3.1.0.7), and a server that
/// does not support `HEAD` answers "405 ("method not allowed")" (§3.1.0.15);
/// this server implements no `PATCH`, which its `CapabilityStatement`
/// declares by naming none. A method outside the R4 `http-verb` value set is
/// no request this server can read, which is a `400`.
fn unsupported(request: &Request<'_>, method: &str) -> Refusal {
    let status = if matches!(method, "DELETE" | "PATCH" | "HEAD") {
        StatusCode::METHOD_NOT_ALLOWED
    } else {
        StatusCode::BAD_REQUEST
    };
    reply::refusal(
        status,
        Issue::error(IssueType::NotSupported)
            .diagnosing(format!(
                "a transaction entry's {method} is not an interaction this server carries out in a transaction; it carries out POST, PUT and GET"
            ))
            .at(request.at("request.method")),
    )
}

/// Returns the response entry of an entry whose search matched one resource.
///
/// The server "ignores the post and returns 200 OK"
/// (<https://hl7.org/fhir/R4/http.html#ccreate>), and the response names the
/// resource found as its `location`
/// (<https://hl7.org/fhir/R4/bundle-definitions.html#Bundle.entry.response.location>).
pub(super) fn matched_entry(base_url: &str, found: &Matched) -> BundleEntry {
    BundleEntry {
        response: Some(BundleEntryResponse {
            status: "200 OK".into(),
            location: Some(
                format!(
                    "{}/{}/{}",
                    base_url.trim_end_matches('/'),
                    found.resource_type,
                    found.id.as_str()
                )
                .into(),
            ),
            ..BundleEntryResponse::default()
        }),
        ..BundleEntry::default()
    }
}
