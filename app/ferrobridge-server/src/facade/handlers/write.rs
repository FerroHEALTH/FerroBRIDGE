// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Create and update: the two inbound interactions.
//!
//! Create ignores the body's `id`, `meta.versionId` and `meta.lastUpdated`, as
//! R4 requires (<https://hl7.org/fhir/R4/http.html#create>): every create
//! commits a new composition, and a client that must not duplicate a record
//! sends `If-None-Exist` (<https://hl7.org/fhir/R4/http.html#ccreate>).
//! Update needs the map to know the id, because this milestone declares
//! `updateCreate: false`. It refuses a body whose `id` is missing or differs
//! from the URL id with a `400`, and checks the CDR's current `ETag` when the
//! client sends no `If-Match`. An update of one entry's resource commits the
//! composition version it follows with that entry replaced and every other
//! entry as it stood ([`Ingest::revise_resource`]).
//!
//! The handlers own the HTTP half: the media types, the `templateId` pin,
//! `If-None-Exist`, `If-Match` and `Prefer`. The map, the EHR resolution, the
//! commit and the identity record are [`crate::facade::ingest`]'s.

use crate::cdr::CdrClient;
use crate::cdr::ids::EhrId;
use crate::facade::context::Context;
use crate::facade::engine::Composer;
use crate::facade::engine::entry::entry_of;
use ferrohealth_smart::resource::Access;
use ferrohealth_smart::scope::Permission;
use fhir_types::r4::operation_outcome::OperationOutcome;
use fhirconnect::engine::library::request;
use fhirconnect::engine::library::request::Standing;
use fhirconnect::engine::outcome::Warning;
use fhirconnect::operations::issues;
use fhirconnect::resolve::program::binding::TemplateId;
use http::HeaderMap;
use http::StatusCode;
use http::header;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_rm::v1_2::composition::composition::Composition;
use url::Url;

use crate::facade::Facade;
use crate::facade::compartment;
use crate::facade::guard;
use crate::facade::handlers::Body;
use crate::facade::handlers::conditional;
use crate::facade::handlers::entry_plan;
use crate::facade::handlers::read;
use crate::facade::handlers::render;
use crate::facade::handlers::render::Rendered;
use crate::facade::handlers::updated;
use crate::facade::ingest;
use crate::facade::ingest::Ingest;
use crate::facade::ingest::Provenance;
use crate::facade::ingest::Refused;
use crate::facade::ingest::Revision;
use crate::facade::ingest::Written;
use crate::facade::media;
use crate::facade::orders;
use crate::facade::outcome;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::programs::Loaded;
use crate::facade::references;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::facade::request::Inbound;
use crate::facade::status;
use crate::identity::FhirResourceId;
use crate::identity::record::CompositionBinding;

/// Returns the ingest over `client` that writes for the caller `access`
/// names, naming `composer` ([`crate::facade::composer::of`]) and the
/// healthcare provider ([`crate::facade::composer::provider_of`]), and resolving
/// references through `references`.
pub(crate) fn ingest_for<'a>(
    facade: &'a Facade,
    access: &Access,
    client: CdrClient,
    composer: Option<Composer>,
    references: &'a dyn fhirconnect::engine::seam::ReferenceSource,
) -> Ingest<'a> {
    let ingest = facade
        .ingest(client)
        .with_traffic(facade.traffic())
        .with_references(references)
        .with_originating_system(crate::facade::commit::originating_system(access))
        .with_registrar(crate::facade::composer::provider_of(
            access,
            &facade.settings().custodian,
        ))
        .with_on_behalf(crate::facade::patients::on_behalf(access));
    let ingest = match facade.failures() {
        Some(queue) => ingest.with_failures(queue),
        None => ingest,
    };
    match composer {
        Some(composer) => ingest.with_composer(composer),
        None => ingest,
    }
}

/// `POST [base]/{type}`.
pub(crate) async fn create(
    cx: Context<'_>,
    resource_type: &str,
    body: &[u8],
) -> Result<axum::response::Response, Refusal> {
    crate::trace361::traced(Box::pin(create_traced(cx, resource_type, body))).await
}

async fn create_traced(
    cx: Context<'_>,
    resource_type: &str,
    body: &[u8],
) -> Result<axum::response::Response, Refusal> {
    let inbound =
        crate::facade::handlers::inbound(cx.facade, resource_type, (cx.headers, cx.uri), body)?
            .created();
    crate::trace361::mark("parsed");
    let Prepared {
        program,
        client,
        composer,
        resolved,
    } = prepared(
        cx.facade,
        cx.access,
        Permission::Create,
        &inbound,
        cx.headers,
    )
    .await?;
    let program = &program;
    let ingest = ingest_for(cx.facade, cx.access, client, composer, &resolved);
    crate::trace361::mark("prepared");
    let claim = ingest.claim_resource(&inbound)?;
    if let Some(answer) =
        conditional::if_none_exist(cx.facade, ingest.client(), resource_type, cx.headers).await?
    {
        return Ok(answer);
    }
    crate::trace361::mark("claimed");
    let written = ingest
        .ingest_resource(
            &claim,
            &inbound,
            program,
            &Provenance::EachResource,
            ingest::single::Linking::Commit,
        )
        .await?;
    let status = match written.delivery {
        ingest::Delivery::Committed => StatusCode::CREATED,
        ingest::Delivery::Reconciled | ingest::Delivery::Replayed => StatusCode::OK,
    };
    crate::trace361::mark("written");
    answer(cx.facade, program, written, cx.headers, status).await
}

/// `PUT [base]/{type}/{id}`.
///
/// `updateCreate` is false in the `CapabilityStatement`, so a `PUT` to an id no
/// mapping knows is a `404` rather than a create
/// (<https://hl7.org/fhir/R4/http.html#update>), and a resource a mapping
/// creates is content of its parent's entry, so it is refused with `405`
/// ([`entry_plan::bound`], the rule a transaction's update follows).
pub(crate) async fn update(
    cx: Context<'_>,
    (resource_type, id): (&str, &str),
    body: &[u8],
) -> Result<axum::response::Response, Refusal> {
    writable(cx, resource_type)?;
    let internal = read::internal_id(id)?;
    let update = entry_plan::bound(cx.facade, resource_type, internal, None).await?;
    let inbound = read::parse(body, resource_type)?;
    same_id(&inbound, id)?;
    update_bound(cx, &inbound, (&update.id, &update.binding)).await
}

/// Checks a write's request and that some loaded program maps
/// `resource_type`.
fn writable(cx: Context<'_>, resource_type: &str) -> Result<(), Refusal> {
    crate::facade::handlers::guard(cx.headers, cx.uri, Body::Present)?;
    crate::facade::handlers::supported(cx.facade, resource_type)
}

/// `PUT [base]/{type}?[search parameters]`, the conditional update.
///
/// The search resolves the resource as R4 conditional update defines it
/// (<https://hl7.org/fhir/R4/http.html#cond-update>, §3.1.0.4.3), with the
/// rules a transaction's conditional update follows
/// ([`entry_plan::conditional_update`]): one match is updated, no match and no
/// `id` in the body is a create, and a create needs the create permission as
/// `POST [base]/{type}` does.
pub(crate) async fn conditional_update(
    cx: Context<'_>,
    resource_type: &str,
    body: &[u8],
) -> Result<axum::response::Response, Refusal> {
    writable(cx, resource_type)?;
    let Some(query) = cx.uri.query().filter(|query| !query.is_empty()) else {
        return Err(reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid).diagnosing(format!(
                "a PUT of [base]/{resource_type} is a conditional update and carries search parameters (R4 http.html §3.1.0.4.3); PUT [base]/{resource_type}/[id] updates by id"
            )),
        ));
    };
    let inbound = read::parse(body, resource_type)?;
    let sites = entry_plan::Sites {
        id: format!("{resource_type}.id"),
        search: String::from("url"),
    };
    let carried = inbound
        .id()
        .map(crate::identity::ExternalResourceId::as_str);
    match entry_plan::conditional_update(cx.facade, (resource_type, query), carried, &sites).await?
    {
        entry_plan::Resolved::Create => {
            guard::admit(cx.access, guard::Interaction::Create, resource_type)?;
            create(cx, resource_type, body).await
        }
        entry_plan::Resolved::Update(update) => {
            update_bound(cx, &inbound, (&update.id, &update.binding)).await
        }
    }
}

/// Commits the update of the resource `bound` names with `inbound`.
async fn update_bound(
    cx: Context<'_>,
    inbound: &Inbound,
    bound: (&FhirResourceId, &CompositionBinding),
) -> Result<axum::response::Response, Refusal> {
    let Prepared {
        program,
        client,
        composer,
        resolved,
    } = prepared(
        cx.facade,
        cx.access,
        Permission::Update,
        inbound,
        cx.headers,
    )
    .await?;
    let program = &program;
    let ingest = ingest_for(cx.facade, cx.access, client, composer, &resolved);
    ingest.about_the_holder(&[inbound.document()]).await?;
    resend(cx.facade, &ingest, program, inbound, bound, cx.headers).await
}

/// Checks that the resource an update carries names the id its URL names.
///
/// R4 update: "If no id element is provided, or the id disagrees with the id
/// in the URL, the server SHALL respond with an HTTP 400 error code"
/// (<https://hl7.org/fhir/R4/http.html#update>).
///
/// # Errors
///
/// Returns a `400` [`Refusal`] with an `invalid` issue at `Resource.id` when
/// the body carries no `id` or another one.
pub(crate) fn same_id(inbound: &Inbound, id: &str) -> Result<(), Refusal> {
    let location = format!("{}.id", inbound.resource_type());
    let diagnostics = match inbound.id() {
        Some(carried) if carried.as_str() == id => return Ok(()),
        Some(carried) => format!(
            "the resource names the id {}, and the URL names {id}",
            carried.as_str()
        ),
        None => format!("the resource names no id, and the URL names {id}"),
    };
    Err(reply::refusal(
        StatusCode::BAD_REQUEST,
        Issue::error(IssueType::Invalid)
            .diagnosing(diagnostics)
            .at(location),
    ))
}

/// Runs the update path of the resource `bound` names and the identity map
/// already placed.
async fn resend(
    facade: &Facade,
    ingest: &Ingest<'_>,
    program: &Loaded,
    inbound: &Inbound,
    bound: (&FhirResourceId, &CompositionBinding),
    headers: &HeaderMap,
) -> Result<axum::response::Response, Refusal> {
    let (internal, binding) = bound;
    let ehr_id = binding
        .ehr(internal)
        .map_err(|error| store_identifier(&error))?;
    let container = binding
        .container(internal)
        .map_err(|error| store_identifier(&error))?;
    let (preceding, standing) = precondition(ingest.client(), headers, &ehr_id, &container).await?;
    let written = ingest
        .revise_resource(
            inbound,
            program,
            &Revision {
                ehr_id: &ehr_id,
                container: &container,
                preceding: &preceding,
                standing: &standing,
                entry_path: &binding.entry_path,
                withheld: false,
            },
            &Provenance::EachResource,
        )
        .await?;
    answer(facade, program, written, headers, StatusCode::OK).await
}

/// Returns the outcome that names the committed `version` and each of `losses`.
pub(crate) fn committed(version: &ObjectVersionId, losses: &[Warning]) -> OperationOutcome {
    let mut reported = outcome::outcome(&[Issue::information(IssueType::Informational)
        .diagnosing(format!(
            "the resource is committed as version {}",
            version.value()
        ))]);
    reported.issue.extend(losses.iter().map(issues::of_warning));
    reported
}

/// Answers one committed write, honouring `Prefer`.
///
/// `return=OperationOutcome` asks for "an `OperationOutcome` resource containing
/// hints and warnings" (<https://hl7.org/fhir/R4/http.html#return>), so its
/// outcome names the committed version and then each loss the mapping
/// declared, one issue per loss as the FHIRconnect operations render them. The
/// other preferences carry no outcome, which R4 returns only "if explicitly
/// requested".
async fn answer(
    facade: &Facade,
    program: &Loaded,
    written: Written,
    headers: &HeaderMap,
    status: StatusCode,
) -> Result<axum::response::Response, Refusal> {
    let prefer = media::Prefer::of(headers);
    let one = alone(&written);
    // The id of an entry that gives several resources names none of them, so the location is then
    // that of the resource the answer holds.
    let several = render::gives_several(program.program(), program.index(), &one)?;
    let shown = if several || prefer == media::Prefer::Representation {
        shown(facade, program, &written).await?
    } else {
        None
    };
    let id = match shown.as_ref() {
        Some((id, _)) => Some(id),
        None => (!several).then_some(&written.id),
    };
    let mut response_headers = vec![reply::Header::entity_tag(
        written.version.version_tree_id().value(),
    )];
    response_headers.extend(id.map(|id| {
        reply::Header::location(&format!(
            "{}/{}/{id}/_history/{}",
            facade.settings().base_url.trim_end_matches('/'),
            program.program().resource().as_str(),
            written.version.version_tree_id().value()
        ))
    }));
    match (prefer, shown) {
        (media::Prefer::Representation, Some((_, mut rendered))) => {
            render::log_outcome(&rendered);
            updated::tell(
                &mut rendered.body,
                program.program().resource().as_str(),
                &written.losses,
                &jiff::Timestamp::now()
                    .strftime("%Y-%m-%dT%H:%M:%SZ")
                    .to_string(),
            );
            Ok(reply::resource(status, &rendered.body, &response_headers))
        }
        (media::Prefer::Representation, None) => {
            let mut reported = committed(&written.version, &written.losses);
            let unshown = Issue::warning(IssueType::Incomplete).diagnosing(
                "the resource is stored, and it could not be shown in this answer: do not send it again, read it",
            );
            reported.issue.push(unshown.build());
            Ok(reply::built(status, &reported, &response_headers))
        }
        (media::Prefer::Outcome, _) => {
            let reported = committed(&written.version, &written.losses);
            Ok(reply::built(status, &reported, &response_headers))
        }
        _ => Ok(reply::minimal(status, &response_headers)),
    }
}

/// Returns the composition of `written` with the entry it names alone.
fn alone(written: &Written) -> std::borrow::Cow<'_, CanonicalComposition> {
    match written.entry.as_ref() {
        Some(entry) => entry.view(&written.composition),
        None => std::borrow::Cow::Borrowed(&written.composition),
    }
}

/// Returns the resource a committed write answers with and the id it is read
/// by, `None` when it cannot be rendered: the record holds it all the same, and
/// an error would have its sender store it again.
///
/// # Errors
///
/// The refusal of a CDR address no composition can be named under.
pub(super) async fn shown(
    facade: &Facade,
    program: &Loaded,
    written: &Written,
) -> Result<Option<(FhirResourceId, Rendered)>, Refusal> {
    let source = render::composition_url(
        facade.client().base_url(),
        &written.ehr_id,
        &written.version,
    )?;
    match represented(facade, program, written, &alone(written), &source).await {
        Ok(shown) => Ok(Some(shown)),
        Err(refusal) => {
            tracing::warn!(
                status = refusal.into_response().status().as_u16(),
                context = program.program().context().as_str(),
                "a stored resource could not be rendered for its answer"
            );
            Ok(None)
        }
    }
}

/// Returns the resource a committed write answers with, of the entry `one`
/// holds alone, and the id it is read by.
async fn represented(
    facade: &Facade,
    program: &Loaded,
    written: &Written,
    one: &CanonicalComposition,
    source: &Url,
) -> Result<(FhirResourceId, Rendered), Refusal> {
    let subject = render::subject_of(facade, &written.ehr_id).await?;
    let first = if written.entry.is_none() && request::reads_standing(program.program()) {
        entry_of(program.program(), program.index(), &written.composition)
            .map_err(|error| Refusal::from(Refused::from(error)))?
    } else {
        None
    };
    let order = match written.entry.as_ref().or(first.as_ref()) {
        Some(entry) => {
            orders::standing_of(
                facade,
                facade.client(),
                program.program(),
                (&written.ehr_id, &written.version),
                &written.composition,
                entry,
            )
            .await
        }
        None => Standing::default(),
    };
    let origin = render::Origin::new(
        facade,
        &written.id,
        &written.version,
        source,
        subject.as_ref(),
    )
    .ordered(&order)
    .answering_write();
    let (own, _created) = render::produce_own(
        program.program(),
        program.index(),
        one,
        &origin,
        &facade.translator().session(),
    )
    .await?;
    Ok(own)
}

/// Returns the version a write must follow, from `If-Match` or from the CDR,
/// with the composition the CDR holds as that version.
///
/// R4 makes the version-aware update the client's choice through `If-Match`,
/// and a server "can require that clients provide an If-Match header by
/// returning 400" (<https://hl7.org/fhir/R4/http.html#concurrency>, §3.1.0.5).
/// This server does not require it: a missing `If-Match` reads the CDR's
/// latest version and follows it, so a concurrent writer still produces the
/// `412` the CDR answers. The composition is what the update replaces one
/// entry of.
async fn precondition(
    client: &CdrClient,
    headers: &HeaderMap,
    ehr_id: &EhrId,
    container: &HierObjectId,
) -> Result<(ObjectVersionId, Composition), Refusal> {
    let Some(value) = headers.get(header::IF_MATCH) else {
        return read::version::latest(client, ehr_id, container).await;
    };
    let text = value.to_str().map_err(|_unreadable| {
        reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid).diagnosing("the If-Match header is not text"),
        )
    })?;
    let (version, held) = read::version::version_of_etag(client, ehr_id, container, text).await?;
    let composition = match held {
        Some(composition) => composition,
        None => {
            read::version::followed_version(client, ehr_id, &version)
                .await?
                .composition
        }
    };
    Ok((version, composition))
}

/// What a write runs with once [`prepared`] admitted it.
struct Prepared {
    /// The program the resource runs.
    program: Loaded,
    /// The caller's client of the CDR.
    client: CdrClient,
    /// The composer the composition names, when the caller's token names one.
    composer: Option<Composer>,
    /// The references the resource makes, resolved.
    resolved: references::Resolved,
}

/// Admits `inbound` for `permission` in the caller's compartment, names the
/// composer the caller's token identifies before any CDR call, selects its
/// program and resolves its references through the caller's client.
async fn prepared(
    facade: &Facade,
    access: &Access,
    permission: Permission,
    inbound: &Inbound,
    headers: &HeaderMap,
) -> Result<Prepared, Refusal> {
    let client = facade.client_for(headers, access).await?;
    crate::trace361::mark("client");
    let composer = crate::facade::composer::of(access, &client)?;
    compartment::admit_inbound(
        (facade, access),
        &facade.patients(&client, access),
        permission,
        inbound,
    )
    .await?;
    crate::trace361::mark("admitted");
    let program = select_program(facade, inbound, headers)?;
    crate::trace361::mark("program");
    let resolved = references::resolve(facade, &client, inbound.document()).await;
    Ok(Prepared {
        program,
        client,
        composer,
        resolved,
    })
}

/// Selects the program one inbound resource runs.
pub(crate) fn select_program(
    facade: &Facade,
    inbound: &Inbound,
    headers: &HeaderMap,
) -> Result<Loaded, Refusal> {
    let pin = template_pin(headers);
    Ok(ingest::selection::select(&facade.programs(), inbound, pin.as_ref())?.clone())
}

/// Returns the `templateId` pin a request carries, when it carries one.
///
/// The pin is the `templateId` parameter of the FHIRconnect operations, sent
/// here as an `X-FerroBRIDGE-Template-Id` header so it does not collide with a
/// FHIR search parameter (no specification governs the spelling: our own
/// design).
fn template_pin(headers: &HeaderMap) -> Option<TemplateId> {
    headers
        .get("x-ferrobridge-template-id")
        .and_then(|value| value.to_str().ok())
        .filter(|text| !text.is_empty())
        .map(TemplateId::new)
}

/// Returns the refusal one status-table answer renders as.
pub(crate) fn refuse(answer: &status::Answer) -> Refusal {
    Refusal::from(Refused::of_answer(answer))
}

/// Returns the refusal an identity-store failure renders as.
pub(crate) fn store_refusal(error: &crate::identity::store::StoreError) -> Refusal {
    Refusal::from(ingest::refusal::store_refusal(error))
}

/// Returns the refusal a malformed stored identifier renders as.
pub(super) fn store_identifier(error: &impl std::fmt::Display) -> Refusal {
    reply::refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        Issue::error(IssueType::Exception).diagnosing(format!(
            "the identity map holds an openEHR identifier this version cannot read: {error}"
        )),
    )
}
