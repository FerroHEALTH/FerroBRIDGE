// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The search interaction: `GET [base]/{type}?…` and
//! `POST [base]/{type}/_search` (<https://hl7.org/fhir/R4/http.html#search>).
//!
//! The request is read against the type's declared parameters, the subject
//! parameters and `_id` resolve through the identity map, and each
//! declaration runs one AQL query paged by the CDR's `offset` and `fetch`.
//! A page reads one row more than it answers, so a `next` link is written
//! only when a row is left. Every entry a row matched is mapped back through
//! the context's compiled program as a read maps it, as a resource of its
//! own, and every CDR refusal reaches the wire through the status table: a
//! search never answers an empty Bundle for a failed call
//! (no specification governs this: our own design).

#![expect(
    clippy::disallowed_types,
    reason = "the FHIR facade reads and writes FHIR resources as JSON at its wire"
)]

mod drafts;
mod entry;
pub(crate) mod form;
pub(crate) mod identifier;
mod include;
mod issues;
mod page;
pub(crate) mod party;
mod rows;
mod total;

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use axum::response::Response;
use ferrohealth_smart::resource::Access;
use ferrohealth_smart::resource::Compartment;
use ferrohealth_smart::scope::Permission;
use http::HeaderMap;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::query::ResultSetRow;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::composition::composition::Composition;

use crate::cdr::CdrClient;
use crate::cdr::ids::EhrId;
use crate::cdr::query::KeysetError;
use crate::cdr::query::QueryPageError;
use crate::facade::Facade;
use crate::facade::context::Context;
use crate::facade::handlers::Body;
use crate::facade::handlers::not_given::NotGiven;
use crate::facade::handlers::read;
use crate::facade::handlers::search::drafts::Met;
use crate::facade::handlers::search::page::Answered;
use crate::facade::handlers::search::page::Page;
use crate::facade::handlers::search::page::page_below_drafts;
use crate::facade::handlers::search::page::page_led;
use crate::facade::handlers::search::total::Accuracy;
use crate::facade::handlers::search::total::count_below_drafts;
use crate::facade::handlers::search::total::total_of;
use crate::facade::handlers::subset;
use crate::facade::handlers::write;
use crate::facade::media;
use crate::facade::orders::Orders;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::facade::search::Declared;
use crate::facade::search::aql;
use crate::facade::search::aql::Conditions;
use crate::facade::search::aql::OrderKey;
use crate::facade::search::bundle;
use crate::facade::search::bundle::Match;
use crate::facade::search::criteria;
use crate::facade::search::criteria::Criteria;
use crate::facade::search::criteria::Handling;
use crate::facade::search::criteria::Included;
use crate::facade::search::criteria::Subject;
use crate::facade::search::cursor;
use crate::facade::search::cursor::Position;
use crate::facade::search::names::Names;
use crate::facade::search::plan;
use crate::facade::search::plan::Resolved;
use crate::facade::status;
use crate::identity::FhirResourceId;
use crate::identity::PersonId;
use crate::identity::record::CompositionBinding;
use crate::terminology::Session;

/// `GET [base]/{type}?…`.
pub(crate) async fn search_get(cx: Context<'_>, resource_type: &str) -> Result<Response, Refusal> {
    crate::facade::handlers::guard(cx.headers, cx.uri, Body::Absent)?;
    let pairs = media::query_pairs(cx.uri.query().unwrap_or_default().as_bytes());
    search(
        cx.facade,
        cx.access,
        resource_type,
        cx.headers,
        &pairs,
        None,
    )
    .await
}

/// `POST [base]/{type}/_search`, the parameters in the URL and the form body.
pub(crate) async fn search_post(
    cx: Context<'_>,
    resource_type: &str,
    body: &[u8],
) -> Result<Response, Refusal> {
    crate::facade::handlers::guard(cx.headers, cx.uri, Body::Absent)?;
    form::check_form(cx.headers)?;
    let mut pairs = media::query_pairs(cx.uri.query().unwrap_or_default().as_bytes());
    pairs.extend(media::query_pairs(body));
    search(
        cx.facade,
        cx.access,
        resource_type,
        cx.headers,
        &pairs,
        None,
    )
    .await
}

/// Runs one search, its searchset opened with `lead` when another lane of
/// the type answers first.
///
/// The lead is paged before the declarations' matches, so a cursor's
/// declaration `0` is an index into it and declaration `n + 1` is the
/// declaration `n` (no specification governs the cursor: our own design).
pub(crate) async fn search(
    facade: &Facade,
    access: &Access,
    resource_type: &str,
    headers: &HeaderMap,
    pairs: &[(String, String)],
    lead: Option<Vec<Match>>,
) -> Result<Response, Refusal> {
    if let Some(loaded) = facade.programs().party(resource_type) {
        facade.programs().ready(loaded)?;
        return party::search(facade, access, loaded, resource_type, headers, pairs).await;
    }
    crate::facade::handlers::supported(facade, resource_type)?;
    let compartment = access
        .reach(Permission::Search, resource_type)
        .ok_or_else(crate::facade::guard::forbidden)?;
    let catalog = facade.search();
    let declarations = catalog.of_type(resource_type);
    let Some(first) = declarations.first() else {
        return Err(reply::refusal(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotSupported).diagnosing(format!(
                "no search is declared for {resource_type}; GET {}/metadata names the interactions each type supports",
                crate::mount::BASE_PATH
            )),
        ));
    };
    ready(facade, declarations)?;
    let base = facade.settings().base_url.as_str();
    let criteria = criteria::read(
        pairs,
        first,
        Handling::of(headers),
        base,
        facade.identifier_search(),
    )
    .map_err(|errors| {
        let issues: Vec<Issue> = errors.iter().map(criteria::CriteriaError::issue).collect();
        reply::refusals(StatusCode::BAD_REQUEST, &issues, &[])
    })?;
    let fingerprint = cursor::fingerprint(resource_type, &criteria.used);
    let start = start_of(
        &criteria,
        &fingerprint,
        // One plan for each declaration, and one for the versions it reads by name.
        declarations
            .len()
            .saturating_mul(2)
            .saturating_add(usize::from(lead.is_some())),
    )?;
    let client = facade.client_for(headers, access).await?;
    let patients = facade.patients(&client, access);
    let mut resolved = resolve(facade, (&client, &patients), resource_type, &criteria).await?;
    if let Compartment::Patient(patient) = compartment {
        let ehrs = compartment_ehrs(&patients, &patient).await?;
        resolved.ehrs.push(ehrs);
    }
    let session = facade.translator().session();
    let names = Names::ask(&session, declarations, &criteria)
        .await
        .map_err(|error| write::refuse(&status::of_unaddressed(&error.into())))?;
    let plans = plans_of(
        (facade, &client),
        declarations,
        &criteria,
        (&resolved, &names),
        &session,
    )
    .await?;
    let limits = facade.search_limits();
    let page_size = criteria
        .count
        .unwrap_or(limits.default_count)
        .min(limits.max_count);
    let (answered, total, met) = answer(
        facade,
        &client,
        plans,
        &criteria,
        lead.as_deref(),
        start,
        page_size,
    )
    .await?;
    page_reply(
        (base, resource_type),
        (&criteria, &names),
        (page_size, &fingerprint),
        (answered, total),
        (patients.caveat(), met.issues(resource_type)),
    )
}

/// Answers the searchset of one page and its total: the matches, the links and
/// what the search has to say about itself.
#[expect(
    clippy::disallowed_methods,
    reason = "an identifier minted here is random by design and keys no ordered index, a random version 4 UUID"
)]
fn page_reply(
    (base, resource_type): (&str, &str),
    (criteria, names): (&Criteria, &Names),
    (page_size, fingerprint): (u32, &str),
    (page, total): (Page, Option<u64>),
    (caveat, drafts): (Option<&'static str>, Vec<Issue>),
) -> Result<Response, Refusal> {
    let Page {
        matches,
        next,
        left_out,
        not_given,
        ..
    } = page;
    let mut outcome = issues::ignored_issues(&criteria.ignored);
    outcome.extend(issues::left_out_issue(
        resource_type,
        left_out.somebody_else,
    ));
    outcome.extend(caveat.map(|caveat| Issue::warning(IssueType::Incomplete).diagnosing(caveat)));
    outcome.extend(names.issues());
    outcome.extend(issues::another_step_issue(
        resource_type,
        left_out.another_step,
    ));
    outcome.extend(issues::of_a_group_issue(left_out.of_a_group));
    outcome.extend(issues::not_admitted_issue(
        resource_type,
        left_out.not_admitted,
    ));
    if left_out.another_step > 0 {
        tracing::warn!(
            resource_type,
            entries = left_out.another_step,
            "matching entries at another step of their activity were left out of a search"
        );
    }
    outcome.extend(not_given.iter().map(NotGiven::issue));
    let subsetted = matches
        .iter()
        .filter(|found| subset::is_marked(&found.resource))
        .count();
    outcome.extend(issues::subsetted_issue(subsetted));
    // NOTE: R4 search.html §3.1.1.5.3: a count alone answers a Bundle.total and no entries.
    if !criteria.summary_count && page_size > 0 {
        outcome.extend(drafts);
    }
    let self_cursor = criteria.cursor.as_deref();
    let envelope = bundle::Envelope {
        id: &uuid::Uuid::new_v4().to_string(),
        last_updated: &jiff::Timestamp::now().to_string(),
        base,
        resource_type,
        total,
        self_link: bundle::page_url(base, resource_type, &criteria.used, page_size, self_cursor),
        next_link: next.map(|position| {
            bundle::page_url(
                base,
                resource_type,
                &criteria.used,
                page_size,
                Some(&cursor::encode(position, fingerprint)),
            )
        }),
        outcome,
    };
    tracing::info!(
        resource_type,
        matches = matches.len(),
        paged = next.is_some(),
        left_out = left_out.somebody_else,
        not_given = not_given.len(),
        "the search answered"
    );
    searchset_reply(&envelope, &matches)
}

/// Answers the `searchset` Bundle of `matches` in `envelope`, or the `500`
/// of a rendered resource the R4 model refuses.
fn searchset_reply(
    envelope: &bundle::Envelope<'_>,
    matches: &[Match],
) -> Result<Response, Refusal> {
    let body = bundle::searchset(envelope, matches).map_err(|error| reply::exception(&error))?;
    Ok(reply::resource(StatusCode::OK, &body, &[]))
}

/// Returns the page from `start` of at most `page_size` matches, the matches
/// of `lead` first, the total, and the drafts the page met.
async fn answer(
    facade: &Facade,
    client: &CdrClient,
    plans: Vec<Plan<'_>>,
    criteria: &Criteria,
    lead: Option<&[Match]>,
    start: Position,
    page_size: u32,
) -> Result<(Page, Option<u64>, Met), Refusal> {
    let lead_count = u64::try_from(lead.map_or(0, <[Match]>::len)).unwrap_or(u64::MAX);
    // NOTE: R4 search.html §3.1.1.5.3: "if _count has the value 0, this shall be
    // treated the same as _summary=count", a Bundle.total and no entries or links.
    if criteria.summary_count || page_size == 0 {
        let counted = count_below_drafts(facade, client, &plans, Accuracy::of(criteria)).await?;
        return Ok((
            Page::default(),
            counted.map(|counted| counted.saturating_add(lead_count)),
            Met::default(),
        ));
    }
    let Answered { page, plans, met } = match lead {
        None => page_below_drafts(facade, client, plans, start, page_size).await?,
        Some(lead) => page_led(facade, client, plans, lead, start, page_size).await?,
    };
    let total = total_of(
        facade,
        client,
        &plans,
        criteria,
        (start, page.next),
        page.matches.len().saturating_add(page.not_given.len()),
        lead_count,
    )
    .await?;
    Ok((page, total, met))
}

/// One declaration with the query the request makes of it.
#[derive(Clone)]
struct Plan<'a> {
    /// The declaration.
    declared: &'a Declared,
    /// The program of the declaration's context.
    program: Loaded,
    /// Each `_id` occurrence, the entries of this context its ids name.
    ids: Vec<Vec<CompositionBinding>>,
    /// Each `_id` occurrence, the logical ids it names, which every resource
    /// answered carries one of.
    named: Vec<BTreeSet<String>>,
    /// The conditions, no draft among what they match, or `None` when it can
    /// match nothing.
    conditions: Option<Conditions>,
    /// What tells the drafts among the latest versions it reads, or `None`
    /// when it can match nothing or names its versions.
    latest: Option<Latest>,
    /// The versions among those it reads that are drafts, by uid.
    unfinished: BTreeSet<String>,
    /// The `ORDER BY`.
    order: Vec<OrderKey>,
    /// The `_include`s of the request.
    includes: &'a [Included],
    /// The terminology session of the request, which the page and the total
    /// share, so a code repeated across their entries is translated once (no
    /// specification governs this: our own design).
    session: &'a Session<'a>,
}

impl Plan<'_> {
    /// Returns what the plan reads the drafts beside its matches with, or
    /// `None` when they take a query of their own.
    ///
    /// A bound node is part of the `FROM`, which a draft without the node does
    /// not answer. Over every record of the CDR, the drafts have an answer of
    /// their own that is bounded and one the criteria do not slow down.
    fn taking_drafts_in(&self) -> Option<&Latest> {
        self.latest
            .as_ref()
            .filter(|latest| latest.every.node_count() == 0 && latest.scope.is_narrowed())
    }
}

/// The latest versions one declaration reads, drafts among them.
#[derive(Clone)]
struct Latest {
    /// The conditions before any criterion on the content.
    scope: Conditions,
    /// The conditions of `scope`, then the criteria.
    every: Conditions,
}

/// Checks that no declaration waits for its template.
///
/// A page that leaves out what one declaration would find reads as complete, so
/// a held one refuses the search (no specification governs this: our own
/// design).
fn ready(facade: &Facade, declarations: &[Declared]) -> Result<(), Refusal> {
    let programs = facade.programs();
    for loaded in declarations
        .iter()
        .filter_map(|declared| programs.by_context(declared.context()))
    {
        programs.ready(loaded)?;
    }
    Ok(())
}

/// Returns the plan of each declaration of the searched type, under
/// `criteria`, translating through `session`.
async fn plans_of<'a>(
    (facade, client): (&Facade, &CdrClient),
    declarations: &'a [Declared],
    criteria: &'a Criteria,
    (resolved, names): (&Resolved, &Names),
    session: &'a Session<'a>,
) -> Result<Vec<Plan<'a>>, Refusal> {
    let mut plans = Vec::with_capacity(declarations.len());
    let mut held: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for declared in declarations {
        let mapped = declared.template_id();
        if !held.contains_key(mapped) {
            let versions = client
                .versions(mapped)
                .await
                .map_err(|error| write::refuse(&status::of_client_error(&error)))?;
            held.insert(mapped, versions);
        }
        let templates = held.get(mapped).map_or(&[][..], Vec::as_slice);
        let conditions = plan::conditions((declared, templates), criteria, resolved, names)
            .map_err(|error| reply::refusal(StatusCode::BAD_REQUEST, error.issue()))?;
        let latest = conditions
            .clone()
            .zip(plan::scope((declared, templates), resolved))
            .map(|(every, scope)| Latest { scope, every });
        plans.push(Plan {
            latest,
            unfinished: BTreeSet::new(),
            declared,
            program: program_of(facade, declared)?,
            conditions: conditions.map(Conditions::finished),
            order: plan::order(declared, criteria),
            ids: ids_of(resolved, declared),
            named: named_of(criteria),
            includes: &criteria.includes,
            session,
        });
    }
    Ok(plans)
}

/// Returns where the asked page starts.
fn start_of(
    criteria: &Criteria,
    fingerprint: &str,
    declarations: usize,
) -> Result<Position, Refusal> {
    let Some(text) = criteria.cursor.as_deref() else {
        return Ok(Position::START);
    };
    let invalid = |reason: String| {
        reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid)
                .diagnosing(reason)
                .at(criteria::CURSOR),
        )
    };
    let position = cursor::decode(text, fingerprint).map_err(|error| invalid(error.to_string()))?;
    if position.declaration >= declarations {
        return Err(invalid(format!(
            "`{text}` names a page past the end of this search"
        )));
    }
    Ok(position)
}

/// Returns the EHRs of the patient a `patient/` token is launched for: those
/// of the person `Patient/<patient>` is, or none.
///
/// "Patient-specific scopes allow access to specific data about a single
/// patient" (<https://hl7.org/fhir/smart-app-launch/scopes-and-launch-context.html>),
/// so the search is held to that patient's EHR as one more `AND`ed subject,
/// and a patient that names no person reaches no data (no specification
/// governs the mapping from a compartment to an EHR: our own design).
pub(crate) async fn compartment_ehrs(
    patients: &crate::facade::patients::Patients<'_>,
    patient: &str,
) -> Result<Vec<EhrId>, Refusal> {
    let Some(person) = patients.known_person(patient).await? else {
        return Ok(Vec::new());
    };
    Ok(patients.ehrs(&person).await?)
}

/// Resolves the subject parameters and `_id` to their persons through
/// `patients`, and a chained identifier through the CDR as well.
///
/// A subject or an id that names no person resolves to nothing, which the
/// plan reads as a declaration that matches nothing.
async fn resolve(
    facade: &Facade,
    (client, patients): (&CdrClient, &crate::facade::patients::Patients<'_>),
    resource_type: &str,
    criteria: &Criteria,
) -> Result<Resolved, Refusal> {
    let mut resolved = Resolved::default();
    for subjects in &criteria.subjects {
        let mut ehrs: Vec<EhrId> = Vec::new();
        for subject in subjects {
            let found: Vec<EhrId> = match *subject {
                Subject::Literal(ref reference) => {
                    // NOTE: no specification governs this: our own design, a reference that
                    // names no person matches none.
                    let Ok(crate::identity::subject::Subject::Patient(id)) =
                        crate::identity::subject::patient_of_reference(reference)
                    else {
                        continue;
                    };
                    let Some(person) = patients.known_person(&id).await? else {
                        continue;
                    };
                    patients.ehrs(&person).await?
                }
                Subject::Identifier {
                    ref parameter,
                    ref token,
                } => identifier::ehrs_of(facade, (client, patients), parameter, token).await?,
                Subject::ReferenceIdentifier {
                    ref system,
                    ref value,
                } => {
                    // NOTE: no specification governs this: our own design, an identifier no
                    // person key holds, or one whose subject renders as a literal reference
                    // with no identifier (R4 search.html §3.1.1.4.12), matches nothing.
                    let Ok(person) = PersonId::new(system, value) else {
                        continue;
                    };
                    if crate::facade::patients::reference_of(
                        &facade.settings().subject,
                        facade.store(),
                        &facade.programs(),
                        &person,
                    )
                    .await?
                    .is_some()
                    {
                        continue;
                    }
                    // NOTE: no specification governs this: our own design, the CDR is asked for a
                    // pseudonym alone, so no other identifier reaches the address of a lookup.
                    if person.namespace() == facade.settings().subject.namespace() {
                        patients
                            .ehrs(&patients.of_pseudonym(&person).await?)
                            .await?
                    } else {
                        facade
                            .store()
                            .ehr_of(&person)
                            .await
                            .map_err(|error| write::store_refusal(&error))?
                            .into_iter()
                            .collect()
                    }
                }
                Subject::Never => Vec::new(),
            };
            for ehr in found {
                if !ehrs.contains(&ehr) {
                    ehrs.push(ehr);
                }
            }
        }
        resolved.ehrs.push(ehrs);
    }
    for ids in &criteria.ids {
        let mut bindings = Vec::new();
        for id in ids {
            // NOTE: R4 resource.html: an id outside the `id` grammar names no
            // resource of this server, so it matches nothing rather than failing.
            let Ok(internal) = FhirResourceId::new(id) else {
                continue;
            };
            if let Some(binding) = read::binding(facade, resource_type, &internal).await? {
                bindings.push(binding);
            }
        }
        resolved.ids.push(bindings);
    }
    Ok(resolved)
}

/// One row, read.
struct Row {
    /// The EHR the composition lives in.
    ehr_id: EhrId,
    /// The composition version.
    version: ObjectVersionId,
    /// The composition, canonical.
    composition: CanonicalComposition,
}

/// Returns the EHR and the composition version `row` names.
fn named_by(row: &ResultSetRow, position: usize) -> Result<(EhrId, ObjectVersionId), Refusal> {
    let text = |column: usize| row.get(column).and_then(serde_json::Value::as_str);
    let ehr_id = text(aql::column::EHR_ID)
        .and_then(|value| EhrId::new(value).ok())
        .ok_or_else(|| malformed_row(position, "ehr_id"))?;
    let version = text(aql::column::VERSION_UID)
        .and_then(|value| ObjectVersionId::new(value).ok())
        .ok_or_else(|| malformed_row(position, "version_uid"))?;
    Ok((ehr_id, version))
}

/// Asks the record, in one query, what became of the orders `rows` hold.
async fn orders_of<'a>(
    facade: &'a Facade,
    client: &CdrClient,
    plan: &Plan<'_>,
    rows: &[(usize, ResultSetRow)],
) -> Orders<'a> {
    // NOTE: a row that names no version is refused when it is read, so here it only asks nothing.
    let held: Vec<(EhrId, ObjectVersionId)> = rows
        .iter()
        .filter_map(|(_, row)| named_by(row, 0).ok())
        .collect();
    let held: Vec<(&EhrId, &ObjectVersionId)> =
        held.iter().map(|(ehr, version)| (ehr, version)).collect();
    let program = plan.program.program();
    Orders::of(&facade.settings().system_id, client, program, &held).await
}

/// Reads one row, or answers the `502` of a row the bridge cannot read.
fn read_row(
    facade: &Facade,
    plan: &Plan<'_>,
    row: &ResultSetRow,
    position: usize,
) -> Result<Row, Refusal> {
    let (ehr_id, version) = named_by(row, position)?;
    let composition = row
        .get(aql::column::COMPOSITION)
        .and_then(|value| serde_json::to_string(value).ok())
        .and_then(|value| openehr_its::json::from_canonical_json::<Composition>(&value).ok())
        .ok_or_else(|| malformed_row(position, "composition"))?;
    let canonical =
        read::version::canonical(facade, &ehr_id, &composition, plan.declared.template_id())?;
    Ok(Row {
        ehr_id,
        version,
        composition: canonical,
    })
}

/// Returns, for each `_id` occurrence, the entries of `declared`'s context
/// its ids name.
fn ids_of(resolved: &Resolved, declared: &Declared) -> Vec<Vec<CompositionBinding>> {
    resolved
        .ids
        .iter()
        .map(|bindings| {
            bindings
                .iter()
                .filter(|binding| binding.context == declared.context())
                .cloned()
                .collect()
        })
        .collect()
}

/// Returns the program of the context `declared` names.
fn program_of(facade: &Facade, declared: &Declared) -> Result<Loaded, Refusal> {
    facade
        .programs()
        .by_context(declared.context())
        .cloned()
        .ok_or_else(|| {
            reply::refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception).diagnosing(format!(
                    "the search declaration {} names the context {}, which this deployment did not load",
                    declared.file().display(),
                    declared.context()
                )),
            )
        })
}

/// Runs one query and returns its rows, or the refusal the status table
/// gives its failure: `refused` reads a `400` or `408` the service answered,
/// and every other failure is a client error.
async fn rows_of(
    client: &CdrClient,
    request: &openehr_its::rest::generated::query::AdhocQueryExecute,
    refused: impl FnOnce(&crate::cdr::error::Upstream) -> status::Answer,
) -> Result<Vec<ResultSetRow>, Refusal> {
    client
        .query_aql_result(request)
        .await
        .map_err(|error| match error {
            QueryPageError::Refused(upstream) => write::refuse(&refused(&upstream)),
            QueryPageError::Call(error) => write::refuse(&status::of_client_error(&error)),
        })
}

/// Runs `request` and returns every row of every page of `page` rows, each
/// page after the first read past the last row by `keyset`, or the refusal
/// the status table gives its failure.
///
/// A row with no value in an `ORDER BY` key is an answer the bridge cannot
/// page past, so it answers the `502` of a malformed answer.
pub(crate) async fn every_row(
    client: &CdrClient,
    request: openehr_its::rest::generated::query::AdhocQueryExecute,
    keyset: &crate::cdr::query::Keyset,
    page: crate::cdr::query::PageSize,
) -> Result<Vec<ResultSetRow>, Refusal> {
    futures_util::TryStreamExt::try_collect(client.query_aql_keyset_rows(request, keyset, page))
        .await
        .map_err(keyset_refusal)
}

/// Returns the refusal the status table gives a query read page by page.
pub(crate) fn keyset_refusal(error: KeysetError) -> Refusal {
    match error {
        KeysetError::Page(QueryPageError::Refused(upstream)) => {
            write::refuse(&status::of_query_refusal(&upstream))
        }
        KeysetError::Page(QueryPageError::Call(error)) => {
            write::refuse(&status::of_client_error(&error))
        }
        unpageable @ KeysetError::Unpageable { .. } => malformed_answer(&unpageable.to_string()),
    }
}

/// Returns, for each `_id` occurrence of `criteria`, the logical ids it
/// names.
fn named_of(criteria: &Criteria) -> Vec<BTreeSet<String>> {
    criteria
        .ids
        .iter()
        .map(|ids| ids.iter().cloned().collect())
        .collect()
}

/// Returns the `502` a row the bridge cannot read answers.
///
/// The row is clinical content, so the refusal names the column alone.
fn malformed_row(position: usize, column: &str) -> Refusal {
    malformed_answer(&format!(
        "the CDR answered row {position} of the search query with no readable {column}"
    ))
}

/// Returns the `502` an AQL answer the bridge cannot read answers.
fn malformed_answer(detail: &str) -> Refusal {
    write::refuse(&status::Answer::new(status::UPSTREAM, detail.to_owned()))
}
