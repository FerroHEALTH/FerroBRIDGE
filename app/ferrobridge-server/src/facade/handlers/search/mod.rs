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

pub(crate) mod form;
pub(crate) mod identifier;
mod include;
mod party;
mod total;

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
use crate::cdr::query::QueryPageError;
use crate::facade::Facade;
use crate::facade::context::Context;
use crate::facade::engine;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::Body;
use crate::facade::handlers::read;
use crate::facade::handlers::render;
use crate::facade::handlers::search::total::Accuracy;
use crate::facade::handlers::search::total::count_all;
use crate::facade::handlers::search::total::total_of;
use crate::facade::handlers::write;
use crate::facade::ingest::EntrySite;
use crate::facade::ingest::Refused;
use crate::facade::media;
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
        declarations
            .len()
            .saturating_add(usize::from(lead.is_some())),
    )?;
    let client = facade.client_for(headers, access).await?;
    let patients = facade.patients(&client, access);
    let mut resolved = resolve(facade, (&client, &patients), resource_type, &criteria).await?;
    if let Compartment::Patient(patient) = compartment {
        let ehrs = compartment_ehrs(facade, &patients, &patient).await?;
        resolved.ehrs.push(ehrs);
    }
    let session = facade.translator().session();
    let plans = plans_of(facade, declarations, &criteria, &resolved, &session)?;
    let limits = facade.search_limits();
    let page_size = criteria
        .count
        .unwrap_or(limits.default_count)
        .min(limits.max_count);
    let (matches, next, total) = answer(
        facade,
        &client,
        &plans,
        &criteria,
        lead.as_deref(),
        start,
        page_size,
    )
    .await?;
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
                Some(&cursor::encode(position, &fingerprint)),
            )
        }),
        outcome: ignored_issues(&criteria.ignored),
    };
    tracing::info!(
        resource_type,
        matches = matches.len(),
        declarations = declarations.len(),
        paged = next.is_some(),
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

/// Returns the matches of the page from `start` of at most `page_size`, the
/// position of the next page and the total, the matches of `lead` first.
async fn answer(
    facade: &Facade,
    client: &CdrClient,
    plans: &[Plan<'_>],
    criteria: &Criteria,
    lead: Option<&[Match]>,
    start: Position,
    page_size: u32,
) -> Result<(Vec<Match>, Option<Position>, Option<u64>), Refusal> {
    let lead_count = u64::try_from(lead.map_or(0, <[Match]>::len)).unwrap_or(u64::MAX);
    // NOTE: R4 search.html §3.1.1.5.3: "if _count has the value 0, this shall be
    // treated the same as _summary=count", a Bundle.total and no entries or links.
    if criteria.summary_count || page_size == 0 {
        let counted = count_all(facade, client, plans, Accuracy::of(criteria)).await?;
        return Ok((
            Vec::new(),
            None,
            counted.map(|counted| counted.saturating_add(lead_count)),
        ));
    }
    let (matches, next) = match lead {
        None => page(facade, client, plans, start, page_size).await?,
        Some(lead) => page_led(facade, client, plans, lead, start, page_size).await?,
    };
    let total = total_of(
        facade,
        client,
        plans,
        criteria,
        (start, next),
        matches.len(),
        lead_count,
    )
    .await?;
    Ok((matches, next, total))
}

/// One declaration with the query the request makes of it.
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
    /// The conditions, or `None` when it can match nothing.
    conditions: Option<Conditions>,
    /// The `ORDER BY`.
    order: Vec<OrderKey>,
    /// The `_include`s of the request.
    includes: &'a [Included],
    /// The terminology session of the request, which the page and the total
    /// share, so a code repeated across their entries is translated once (no
    /// specification governs this: our own design).
    session: &'a Session<'a>,
}

/// Returns the plan of each declaration of the searched type, under
/// `criteria`, translating through `session`.
fn plans_of<'a>(
    facade: &Facade,
    declarations: &'a [Declared],
    criteria: &'a Criteria,
    resolved: &Resolved,
    session: &'a Session<'a>,
) -> Result<Vec<Plan<'a>>, Refusal> {
    let mut plans = Vec::with_capacity(declarations.len());
    for declared in declarations {
        let conditions = plan::conditions(declared, criteria, resolved)
            .map_err(|error| reply::refusal(StatusCode::BAD_REQUEST, error.issue()))?;
        plans.push(Plan {
            declared,
            program: program_of(facade, declared)?,
            conditions,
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

/// Returns the EHRs of the patient a `patient/` token is launched for: the
/// EHR of the person `Patient/<patient>` is, or none.
///
/// "Patient-specific scopes allow access to specific data about a single
/// patient" (<https://hl7.org/fhir/smart-app-launch/scopes-and-launch-context.html>),
/// so the search is held to that patient's EHR as one more `AND`ed subject,
/// and a patient that names no person reaches no data (no specification
/// governs the mapping from a compartment to an EHR: our own design).
pub(crate) async fn compartment_ehrs(
    facade: &Facade,
    patients: &crate::facade::patients::Patients<'_>,
    patient: &str,
) -> Result<Vec<EhrId>, Refusal> {
    let Some(person) = patients.known_person(patient).await? else {
        return Ok(Vec::new());
    };
    let found = facade
        .store()
        .ehr_of(&person)
        .await
        .map_err(|error| write::store_refusal(&error))?;
    Ok(found.into_iter().collect())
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
                    facade
                        .store()
                        .ehr_of(&person)
                        .await
                        .map_err(|error| write::store_refusal(&error))?
                        .into_iter()
                        .collect()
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
                    facade
                        .store()
                        .ehr_of(&person)
                        .await
                        .map_err(|error| write::store_refusal(&error))?
                        .into_iter()
                        .collect()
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

/// Reads one page, starting at `start`, of at most `size` matches.
///
/// Each entry of the program's archetype is a resource of its own, and a row
/// answers the entries [`matched`] finds in it, each with the resources of
/// the searched type its mapping creates; `skip` and the room count every
/// resource answered. A query that binds a node
/// answers a row per matching node, so the rows of one composition sit
/// together under the composition-level order, and an entry a row of the
/// page already answered is passed over. Each query asks one row more than
/// the page still has room for. A page with no room left ends at the first
/// entry it cannot hold: the next page starts at the first row of that
/// entry's composition and skips the entries of it this page answered, and a
/// declaration that runs out hands over to the next one at its first row.
async fn page(
    facade: &Facade,
    client: &CdrClient,
    plans: &[Plan<'_>],
    start: Position,
    size: u32,
) -> Result<(Vec<Match>, Option<Position>), Refusal> {
    let mut tally = Tally {
        matches: Vec::new(),
        room: usize::try_from(size).unwrap_or(usize::MAX),
        skip: start.skip,
    };
    let mut offset = start.offset;
    for (index, plan) in plans.iter().enumerate().skip(start.declaration) {
        let Some(conditions) = plan.conditions.as_ref() else {
            offset = 0;
            tally.skip = 0;
            continue;
        };
        let mut held: BTreeSet<(String, usize)> = BTreeSet::new();
        let mut current = Reading::default();
        loop {
            let fetch = i64::try_from(tally.room.saturating_add(1)).unwrap_or(i64::MAX);
            let request = aql::rows_request(conditions, &plan.order, offset, fetch);
            let rows = rows_of(client, &request, status::of_query_refusal).await?;
            for (position, row) in rows.iter().enumerate() {
                let at = offset.saturating_add(i64::try_from(position).unwrap_or(i64::MAX));
                let read = read_row(facade, plan, row, position)?;
                current.follow(read.version.value(), at);
                for entry in matched(plan, &read, row, position)? {
                    if !held.insert((current.version.clone(), entry.ordinal())) {
                        continue;
                    }
                    for unit in render_entry(facade, client, plan, &read, &entry).await? {
                        if !tally.take(unit, &mut current) {
                            return Ok((
                                tally.matches,
                                Some(Position {
                                    declaration: index,
                                    offset: current.first_row,
                                    skip: current.answered,
                                }),
                            ));
                        }
                    }
                }
            }
            let fetched = i64::try_from(rows.len()).unwrap_or(i64::MAX);
            if fetched < fetch {
                break;
            }
            offset = offset.saturating_add(fetched);
        }
        offset = 0;
        tally.skip = 0;
    }
    Ok((tally.matches, None))
}

/// Reads one page of a search opened with `lead`, starting at `start`, of
/// at most `size` matches: the lead from the index a cursor's declaration
/// `0` names, then the declarations' matches.
async fn page_led(
    facade: &Facade,
    client: &CdrClient,
    plans: &[Plan<'_>],
    lead: &[Match],
    start: Position,
    size: u32,
) -> Result<(Vec<Match>, Option<Position>), Refusal> {
    let (mut matches, room, from) = if start.declaration == 0 {
        let first = usize::try_from(start.offset).unwrap_or(usize::MAX);
        let room = usize::try_from(size).unwrap_or(usize::MAX);
        let taken: Vec<Match> = lead.iter().skip(first).take(room).cloned().collect();
        let next = first.saturating_add(taken.len());
        if next < lead.len() {
            return Ok((
                taken,
                Some(Position {
                    declaration: 0,
                    offset: i64::try_from(next).unwrap_or(i64::MAX),
                    skip: 0,
                }),
            ));
        }
        let left = room.saturating_sub(taken.len());
        (
            taken,
            u32::try_from(left).unwrap_or(u32::MAX),
            Position::START,
        )
    } else {
        (
            Vec::new(),
            size,
            Position {
                declaration: start.declaration.saturating_sub(1),
                ..start
            },
        )
    };
    let (more, next) = page(facade, client, plans, from, room).await?;
    matches.extend(more);
    Ok((
        matches,
        next.map(|position| Position {
            declaration: position.declaration.saturating_add(1),
            ..position
        }),
    ))
}

/// What a page holds and has still to pass over.
#[derive(Debug)]
struct Tally {
    /// The resources the page answers.
    matches: Vec<Match>,
    /// How many more the page holds.
    room: usize,
    /// How many resources still to pass over, already answered by an
    /// earlier page.
    skip: usize,
}

impl Tally {
    /// Counts one resource of the composition `current` reads: passes over
    /// it, or answers it, or returns `false` when the page has no room left.
    fn take(&mut self, unit: Match, current: &mut Reading) -> bool {
        if self.skip > 0 {
            self.skip = self.skip.saturating_sub(1);
            current.answered = current.answered.saturating_add(1);
            return true;
        }
        if self.room == 0 {
            return false;
        }
        self.matches.push(unit);
        current.answered = current.answered.saturating_add(1);
        self.room = self.room.saturating_sub(1);
        true
    }
}

/// The composition a page is reading the rows of.
#[derive(Debug, Default)]
struct Reading {
    /// Its version uid.
    version: String,
    /// The offset of its first row.
    first_row: i64,
    /// How many of its entries this page answered or skipped.
    answered: usize,
}

impl Reading {
    /// Starts on the composition of `version` at the row `at`, unless it is
    /// the one being read.
    fn follow(&mut self, version: &str, at: i64) {
        if self.version != version {
            *self = Self {
                version: version.to_owned(),
                first_row: at,
                answered: 0,
            };
        }
    }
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

/// Reads one row, or answers the `502` of a row the bridge cannot read.
fn read_row(
    facade: &Facade,
    plan: &Plan<'_>,
    row: &ResultSetRow,
    position: usize,
) -> Result<Row, Refusal> {
    let text = |column: usize| row.get(column).and_then(serde_json::Value::as_str);
    let ehr_id = text(aql::column::EHR_ID)
        .and_then(|value| EhrId::new(value).ok())
        .ok_or_else(|| malformed_row(position, "ehr_id"))?;
    let version = text(aql::column::VERSION_UID)
        .and_then(|value| ObjectVersionId::new(value).ok())
        .ok_or_else(|| malformed_row(position, "version_uid"))?;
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

/// Returns the entries of the program's archetype one row answers.
///
/// Each bound node the row selects names the entry that holds it, and the
/// row answers the entries that hold every such node; a node outside every
/// entry constrains none. A row that names no entry this way, which is every
/// row of a search that binds no node, answers every entry of the archetype
/// (R4 search.html §3.1.1: each matching resource is in the searchset). The
/// `_id` criteria then keep the entries they name. No specification governs
/// how a row names its entry: our own design.
fn matched(
    plan: &Plan<'_>,
    read: &Row,
    row: &ResultSetRow,
    position: usize,
) -> Result<Vec<Entry>, Refusal> {
    let program = plan.program.program();
    let index = plan.program.index();
    let every = engine::entry::entries_of(program, index, &read.composition)
        .map_err(|error| Refusal::from(Refused::from(error)))?;
    let nodes = plan.conditions.as_ref().map_or(0, Conditions::node_count);
    let mut chosen: Option<Vec<Entry>> = None;
    for node in 0..nodes {
        let value = row
            .get(aql::column::FIRST_NODE.saturating_add(node))
            .ok_or_else(|| malformed_row(position, &format!("n{node}")))?;
        let holding: Vec<Entry> = every
            .iter()
            .filter(|entry| entry.holds(&read.composition, value))
            .cloned()
            .collect();
        if holding.is_empty() {
            continue;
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
    let container = read.version.versioned_object_id();
    for bindings in &plan.ids {
        let mut named = Vec::new();
        for binding in bindings {
            if binding.versioned_object_uid == container.value()
                && let Some(entry) = engine::entry::entry_named(
                    program,
                    index,
                    &read.composition,
                    &binding.entry_path,
                )
                .map_err(|error| Refusal::from(Refused::from(error)))?
            {
                named.push(entry.ordinal());
            }
        }
        entries.retain(|entry| named.contains(&entry.ordinal()));
    }
    Ok(entries)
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

/// Runs `request` and returns every row of every page of `page` rows, or
/// the refusal the status table gives its failure.
pub(crate) async fn every_row(
    client: &CdrClient,
    request: openehr_its::rest::generated::query::AdhocQueryExecute,
    page: crate::cdr::query::PageSize,
) -> Result<Vec<ResultSetRow>, Refusal> {
    futures_util::TryStreamExt::try_collect(client.query_aql_rows(request, page))
        .await
        .map_err(|error| match error {
            QueryPageError::Refused(upstream) => {
                write::refuse(&status::of_query_refusal(&upstream))
            }
            QueryPageError::Call(error) => write::refuse(&status::of_client_error(&error)),
        })
}

/// Maps one entry of a row back to the resources it answers, with the ids
/// the identity map holds: the entry's own resource and every resource of
/// the searched type its mapping creates ([`render::render_units`]), each
/// kept when it carries an id every `_id` occurrence names.
async fn render_entry(
    facade: &Facade,
    client: &CdrClient,
    plan: &Plan<'_>,
    read: &Row,
    entry: &Entry,
) -> Result<Vec<Match>, Refusal> {
    let (id, _binding) = facade
        .ingest(client.clone())
        .bind_entry(site_of(plan, read, entry))
        .await?;
    let units = entry_units(facade, client, plan, (read, entry), &id, None).await?;
    let mut matches = Vec::with_capacity(units.own.len());
    for (unit, rendered) in units.own {
        render::log_outcome(&rendered);
        if plan.named.iter().all(|named| named.contains(unit.as_str())) {
            let included = include::follow(plan.includes, &rendered.body, &units.others)?;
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
fn site_of<'a>(plan: &'a Plan<'_>, read: &'a Row, entry: &'a Entry) -> EntrySite<'a> {
    EntrySite {
        program: &plan.program,
        resource_type: plan.declared.resource_type(),
        ehr_id: &read.ehr_id,
        version: &read.version,
        composition: &read.composition,
        entry,
    }
}

/// Maps `entry` of the row `read` under the logical id `id`, recording every
/// resource the mapping creates, or nothing when the entry stands bound by
/// `standing` and the run only counts.
async fn entry_units(
    facade: &Facade,
    client: &CdrClient,
    plan: &Plan<'_>,
    (read, entry): (&Row, &Entry),
    id: &FhirResourceId,
    standing: Option<&CompositionBinding>,
) -> Result<render::Units, Refusal> {
    let Row {
        ehr_id,
        version,
        composition,
    } = read;
    let source = render::composition_url(client.base_url(), ehr_id, version)?;
    let subject = render::subject_of(facade, ehr_id).await?;
    let origin = render::Origin::new(facade, id, version, &source, subject.as_ref());
    let origin = match standing {
        Some(binding) => origin.counting(binding),
        None => origin,
    };
    Ok(render::render_units(
        plan.program.program(),
        plan.program.index(),
        &entry.isolate(composition),
        origin,
        plan.session,
    )
    .await?)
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

/// Returns the warning issues naming the parameters lenient handling ignored.
fn ignored_issues(ignored: &[String]) -> Vec<Issue> {
    ignored
        .iter()
        .map(|name| {
            Issue::warning(IssueType::NotSupported)
                .diagnosing(format!(
                    "{name} is not supported here and was ignored, as Prefer: handling=lenient asks"
                ))
                .at(name.clone())
        })
        .collect()
}
