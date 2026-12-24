// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The interactions: metadata, create, search, read, vread, update,
//! transaction, batch, `$validate`.
//!
//! Each handler is the same shape. It checks the media types and the query
//! parameters, resolves the program the request runs, calls the engine and the
//! CDR, and answers either a FHIR resource or an `OperationOutcome`
//! (no specification governs this: our own design). Every CDR answer reaches the wire through
//! the one table of [`crate::facade::status`], so a status is never invented
//! at a call site. Create, update and transaction write through
//! [`crate::facade::ingest`], so the handlers keep only the HTTP half.
//!
//! Every handler but metadata reads the
//! [`Access`](ferrohealth_smart::resource::Access) the layer of
//! [`crate::facade::guard`] left on the request and holds a `patient/` token to
//! its patient's compartment ([`crate::facade::compartment`]). A request that
//! reaches a handler without one never passed the layer, and the extractor
//! refuses it with `500`.

mod batch;
pub(crate) mod complete;
mod conditional;
mod entry_plan;
pub(crate) mod read;
pub(crate) mod render;
pub(crate) mod search;
mod transaction;
mod validate;
pub(crate) mod write;

use axum::Extension;
use axum::body::Bytes;
use axum::extract::Path;
use axum::response::Response;
use ferrohealth_smart::resource::Compartment;
use ferrohealth_smart::scope::Permission;
use fhir_types::codec::Json;
use http::HeaderMap;
use http::StatusCode;
use http::Uri;

use crate::facade::Facade;
use crate::facade::app_state;
use crate::facade::capability;
use crate::facade::compartment;
use crate::facade::consent;
use crate::facade::context::Context;
use crate::facade::context::Entry;
use crate::facade::endpoint;
use crate::facade::guard::OperatorScope;
use crate::facade::launch_task;
use crate::facade::media;
use crate::facade::mhd;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::facade::request::Inbound;

/// `GET [base]/metadata`: the `CapabilityStatement` of the loaded programs.
///
/// `shape` says whether the router serves the FHIRconnect operations beside
/// the facade, whether the HL7 v2 face runs, and which authorization server
/// guards the facade, so the statement declares each only then.
#[must_use]
pub fn metadata_route(
    facade: &Facade,
    headers: &HeaderMap,
    uri: &Uri,
    shape: &capability::Shape,
) -> Response {
    metadata(facade, headers, uri, shape).unwrap_or_else(Refusal::into_response)
}

/// `POST [base]/{type}`: create, conditional and idempotent by source
/// identity.
pub async fn create_route(
    entry: Entry,
    Path(resource_type): Path<String>,
    body: Bytes,
) -> Response {
    let cx = entry.context();
    if resource_type == consent::CONSENT && consent::directs_access(cx.facade, &body) {
        return consent::fhir::create(cx, &body)
            .await
            .unwrap_or_else(Refusal::into_response);
    }
    if let Some(loaded) = cx.facade.programs().party(&resource_type) {
        if let Err(refused) = cx.facade.programs().ready(loaded) {
            return Refusal::from(refused).into_response();
        }
        return crate::facade::party::write::create(
            crate::facade::party::Call::new(cx, loaded),
            &resource_type,
            &body,
        )
        .await
        .unwrap_or_else(Refusal::into_response);
    }
    write::create(cx, &resource_type, &body)
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// `GET [base]/{type}?…`: search the type over its declared AQL projections.
pub async fn search_route(entry: Entry, Path(resource_type): Path<String>) -> Response {
    let cx = entry.context();
    if resource_type == consent::CONSENT
        && let Some(answer) = consent_search(cx, None).await
    {
        return answer;
    }
    if resource_type == endpoint::ENDPOINT && cx.facade.endpoints().is_some() {
        return endpoint::search(cx, &[]).unwrap_or_else(Refusal::into_response);
    }
    if mhd::serves(cx.facade, &resource_type) {
        return mhd::search(cx, &resource_type, &[])
            .await
            .unwrap_or_else(Refusal::into_response);
    }
    search::search_get(cx, &resource_type)
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// `POST [base]/{type}/_search`: the same search, its parameters in a form
/// body.
pub async fn search_form_route(
    entry: Entry,
    Path(resource_type): Path<String>,
    body: Bytes,
) -> Response {
    let cx = entry.context();
    if resource_type == endpoint::ENDPOINT && cx.facade.endpoints().is_some() {
        return endpoint::search(cx, &body).unwrap_or_else(Refusal::into_response);
    }
    if mhd::serves(cx.facade, &resource_type) {
        return mhd::search(cx, &resource_type, &body)
            .await
            .unwrap_or_else(Refusal::into_response);
    }
    if resource_type == consent::CONSENT
        && let Some(answer) = consent_search(cx, Some(&body)).await
    {
        return answer;
    }
    search::search_post(cx, &resource_type, &body)
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// Answers a `Consent` search, its parameters in the query and in `form`, a
/// `POST _search` body, when it reaches the access directives
/// ([`consent::lanes`]); `None` for one the mapped search answers alone.
async fn consent_search(cx: Context<'_>, form: Option<&[u8]>) -> Option<Response> {
    let mut pairs = media::query_pairs(cx.uri.query().unwrap_or_default().as_bytes());
    if let Some(body) = form {
        if let Err(refusal) = search::form::check_form(cx.headers) {
            return Some(refusal.into_response());
        }
        pairs.extend(media::query_pairs(body));
    }
    let lanes = consent::lanes(cx.facade, &pairs);
    if lanes == consent::Lanes::Mapped {
        return None;
    }
    Some(
        consent::fhir::search(cx, &pairs, lanes)
            .await
            .unwrap_or_else(Refusal::into_response),
    )
}

/// `GET [base]/{type}/{id}`: read one mapped resource back out of the CDR.
pub async fn read_route(
    entry: Entry,
    Path((resource_type, id)): Path<(String, String)>,
) -> Response {
    let cx = entry.context();
    if resource_type == consent::CONSENT && consent::reads_access(cx.facade, &id) {
        return consent::fhir::read(cx, &id)
            .await
            .unwrap_or_else(Refusal::into_response);
    }
    if resource_type == endpoint::ENDPOINT && cx.facade.endpoints().is_some() {
        return endpoint::read(cx, &id).unwrap_or_else(Refusal::into_response);
    }
    if mhd::serves(cx.facade, &resource_type) {
        return mhd::read(cx, (&resource_type, &id))
            .await
            .unwrap_or_else(Refusal::into_response);
    }
    read(cx, (&resource_type, &id))
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// `GET [base]/{type}/{id}/$document`: the document Bundle of one mapped
/// Composition (<https://hl7.org/fhir/R4/composition-operation-document.html>).
pub async fn document_route(
    entry: Entry,
    Path((resource_type, id)): Path<(String, String)>,
) -> Response {
    let cx = entry.context();
    document(cx, &resource_type, Some(&id))
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// `GET [base]/{type}/$document?id=[id]`, identical in meaning to the
/// instance form (<https://hl7.org/fhir/R4/composition-operation-document.html>).
pub async fn document_type_route(entry: Entry, Path(resource_type): Path<String>) -> Response {
    let cx = entry.context();
    document(cx, &resource_type, None)
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// The `$document` operation behind its two routes.
///
/// The R4 `OperationDefinition` `Composition-document` takes `id`, `persist`
/// and `graph`. This server stores no document and reads no `GraphDefinition`,
/// so `persist=true` and any `graph` are refused rather than ignored, and a
/// Composition on another server is refused; `persist=false` is honoured
/// (no specification governs refusing them: our own design). The document
/// is the one MHD 4.2.3 Retrieve Document [ITI-68] retrieves, so it answers
/// in FHIR JSON or XML as the request asks, and `406` for any other media
/// type (ITI TF-2: 3.68.4.1.3).
async fn document(
    cx: Context<'_>,
    resource_type: &str,
    path_id: Option<&str>,
) -> Result<Response, Refusal> {
    if resource_type != read::COMPOSITION {
        return Err(reply::refusal(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotSupported).diagnosing(format!(
                "$document is an operation of Composition, not of {resource_type}"
            )),
        ));
    }
    let format = format_of(cx.headers, cx.uri)?;
    let invalid = |code: IssueType, text: String| {
        reply::refusal(StatusCode::BAD_REQUEST, Issue::error(code).diagnosing(text))
    };
    let mut named = None;
    for (name, value) in media::query_pairs(cx.uri.query().unwrap_or_default().as_bytes()) {
        match name.as_str() {
            "id" => named = Some(value),
            "persist" => match value.as_str() {
                "false" => {}
                "true" => {
                    return Err(invalid(
                        IssueType::NotSupported,
                        String::from(
                            "persist=true asks this server to store the document at /Bundle, which it does not do",
                        ),
                    ));
                }
                other => {
                    return Err(invalid(
                        IssueType::Invalid,
                        format!("persist is a boolean, not {other:?}"),
                    ));
                }
            },
            "graph" => {
                return Err(invalid(
                    IssueType::NotSupported,
                    String::from("this server reads no GraphDefinition, so graph is not supported"),
                ));
            }
            "_format" | "_pretty" => {}
            other => {
                return Err(invalid(
                    IssueType::NotSupported,
                    format!("$document takes no parameter {other:?}"),
                ));
            }
        }
    }
    let id = match (path_id, named) {
        (Some(_), Some(_)) => {
            return Err(invalid(
                IssueType::Invalid,
                String::from(
                    "the id parameter SHALL NOT be used when the operation names a Composition",
                ),
            ));
        }
        (Some(id), None) => id.to_owned(),
        (None, Some(id)) => local_id(cx.facade, &id).ok_or_else(|| {
            invalid(
                IssueType::NotSupported,
                format!("{id} names a Composition on another server"),
            )
        })?,
        (None, None) => {
            return Err(invalid(
                IssueType::Required,
                String::from("$document needs the Composition, in the path or as id"),
            ));
        }
    };
    admit_existing(cx, Permission::Read, read::COMPOSITION, &id).await?;
    let client = cx.facade.client_for(cx.headers, cx.access).await?;
    let assembled = read::assembled(cx.facade, cx.access, &client, &id).await?;
    Ok(reply::formatted(
        StatusCode::OK,
        &assembled.bundle,
        format,
        &[],
    ))
}

/// Returns the format a resource served in both FHIR formats answers in, or
/// the `406` of a request that asks for neither
/// (<https://hl7.org/fhir/R4/http.html#mime-type>).
pub(crate) fn format_of(headers: &HeaderMap, uri: &Uri) -> Result<media::Format, Refusal> {
    media::Format::negotiate(headers, uri.query()).map_err(|refusal| {
        reply::refusal(
            StatusCode::NOT_ACCEPTABLE,
            Issue::error(IssueType::NotSupported).diagnosing(refusal.to_string()),
        )
    })
}

/// Returns the logical id an `id` parameter names on this server: a bare id,
/// or the URL of a Composition under the facade's base.
fn local_id(facade: &Facade, id: &str) -> Option<String> {
    if !id.contains('/') {
        return Some(id.to_owned());
    }
    let prefix = format!(
        "{}/{}/",
        facade.settings().base_url.trim_end_matches('/'),
        read::COMPOSITION
    );
    id.strip_prefix(&prefix)
        .filter(|rest| !rest.is_empty() && !rest.contains('/'))
        .map(str::to_owned)
}

/// `GET [base]/{type}/{id}/_history/{vid}`: read one version of a mapped
/// resource back out of the CDR.
pub async fn vread_route(
    entry: Entry,
    Path((resource_type, id, vid)): Path<(String, String, String)>,
) -> Response {
    let cx = entry.context();
    vread(cx, (&resource_type, &id, &vid))
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// `PUT [base]/{type}/{id}`: update a resource the identity map knows.
pub async fn update_route(
    entry: Entry,
    Path((resource_type, id)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let cx = entry.context();
    update(cx, (&resource_type, &id), &body)
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// `PUT [base]/{type}?[search parameters]`, the conditional update
/// (<https://hl7.org/fhir/R4/http.html#cond-update>).
pub async fn conditional_update_route(
    entry: Entry,
    Path(resource_type): Path<String>,
    body: Bytes,
) -> Response {
    let cx = entry.context();
    write::conditional_update(cx, &resource_type, &body)
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// `DELETE [base]/{type}/{id}` and `GET [base]/{type}/{id}/_history`, the
/// two interactions only a party type serves, ITS-REST 1.1.0 Demographic API,
/// DEVELOPMENT; the method tells them apart.
///
/// A type no party program serves is `not-supported`, and a party program
/// loads only with `[cdr] demographic` on (no specification governs this: our
/// own design).
pub async fn party_only_route(
    entry: Entry,
    Path((resource_type, id)): Path<(String, String)>,
    method: http::Method,
) -> Response {
    let cx = entry.context();
    let programs = cx.facade.programs();
    let Some(loaded) = programs.party(&resource_type) else {
        return not_supported(&resource_type).into_response();
    };
    if let Err(refused) = programs.ready(loaded) {
        return Refusal::from(refused).into_response();
    }
    let call = crate::facade::party::Call::new(cx, loaded);
    let instance = (resource_type.as_str(), id.as_str());
    if method == http::Method::DELETE {
        crate::facade::party::write::delete(call, instance).await
    } else {
        crate::facade::party::read::get(call, instance, crate::facade::party::read::Get::History)
            .await
    }
    .unwrap_or_else(Refusal::into_response)
}

/// `POST [base]/{type}/$validate`: the dry run that commits nothing.
pub async fn validate_route(
    entry: Entry,
    Extension(operator): Extension<OperatorScope>,
    Path(resource_type): Path<String>,
    body: Bytes,
) -> Response {
    let cx = entry.context();
    validate::validate(cx, operator.0.as_deref(), &resource_type, &body)
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// `POST [base]`: a `transaction` Bundle, all or nothing, or a `batch`
/// Bundle, each entry on its own.
pub async fn transaction_route(entry: Entry, body: Bytes) -> Response {
    let cx = entry.context();
    Box::pin(transaction::transaction(cx, &body))
        .await
        .unwrap_or_else(Refusal::into_response)
}

/// The read interaction behind its route and a batch entry: the compartment
/// check, then the read.
pub(crate) async fn read(
    cx: Context<'_>,
    (resource_type, id): (&str, &str),
) -> Result<Response, Refusal> {
    if let Some(loaded) = cx.facade.programs().party(resource_type) {
        cx.facade.programs().ready(loaded)?;
        return crate::facade::party::read::get(
            crate::facade::party::Call::new(cx, loaded),
            (resource_type, id),
            crate::facade::party::read::Get::Latest,
        )
        .await;
    }
    admit_existing(cx, Permission::Read, resource_type, id).await?;
    read::read(
        cx.facade,
        &cx.facade.client_for(cx.headers, cx.access).await?,
        resource_type,
        id,
        cx.headers,
        cx.uri,
    )
    .await
}

/// The vread interaction behind its route and a batch entry.
pub(crate) async fn vread(
    cx: Context<'_>,
    (resource_type, id, vid): (&str, &str, &str),
) -> Result<Response, Refusal> {
    if let Some(loaded) = cx.facade.programs().party(resource_type) {
        cx.facade.programs().ready(loaded)?;
        return crate::facade::party::read::vread(
            crate::facade::party::Call::new(cx, loaded),
            (resource_type, id, vid),
        )
        .await;
    }
    admit_existing(cx, Permission::Read, resource_type, id).await?;
    read::vread(
        cx.facade,
        &cx.facade.client_for(cx.headers, cx.access).await?,
        (resource_type, id, vid),
        cx.headers,
        cx.uri,
    )
    .await
}

/// The update interaction behind its route and a batch entry.
pub(crate) async fn update(
    cx: Context<'_>,
    (resource_type, id): (&str, &str),
    body: &[u8],
) -> Result<Response, Refusal> {
    if let Some(loaded) = cx.facade.programs().party(resource_type) {
        cx.facade.programs().ready(loaded)?;
        return crate::facade::party::write::update(
            crate::facade::party::Call::new(cx, loaded),
            (resource_type, id),
            body,
        )
        .await;
    }
    admit_existing(cx, Permission::Update, resource_type, id).await?;
    write::update(cx, (resource_type, id), body).await
}

/// Checks that `access` reaches the composition the identity map binds to
/// `resource_type`/`id`.
///
/// An id the map does not know passes, so the handler answers its `404` as
/// it does for any caller.
async fn admit_existing(
    cx: Context<'_>,
    permission: Permission,
    resource_type: &str,
    id: &str,
) -> Result<(), Refusal> {
    let Ok(internal) = crate::identity::FhirResourceId::new(id) else {
        return Ok(());
    };
    let Some(binding) = read::binding(cx.facade, resource_type, &internal).await? else {
        return Ok(());
    };
    let ehr = binding
        .ehr(&internal)
        .map_err(|error| read::stored_identifier(&error))?;
    if matches!(
        cx.access.reach(permission, resource_type),
        Some(Compartment::Any)
    ) {
        return Ok(());
    }
    let client = cx.facade.client_for(cx.headers, cx.access).await?;
    compartment::admit_ehr(
        (cx.facade, cx.access),
        &cx.facade.patients(&client, cx.access),
        permission,
        resource_type,
        &ehr,
    )
    .await
}

/// Returns the IHE operation `uri` ends in on `resource_type`, or the
/// `404` of any other type.
fn exchange_profile(resource_type: &str, uri: &Uri) -> Result<consent::ihe::Profile, Refusal> {
    let operation = uri.path().rsplit('/').next().unwrap_or_default();
    match consent::ihe::Profile::of(operation) {
        Some(profile) if resource_type == consent::CONSENT => Ok(profile),
        _ => Err(reply::refusal(
            StatusCode::NOT_FOUND,
            Issue::error(IssueType::NotSupported)
                .diagnosing(format!("{resource_type} defines no operation {operation}")),
        )),
    }
}

/// `POST [base]/Consent/$bppc` and `POST [base]/Consent/$appc`: imports one
/// IHE document ([`consent::ihe`]).
pub async fn exchange_import_route(
    entry: Entry,
    Path(resource_type): Path<String>,
    body: Bytes,
) -> Response {
    let cx = entry.context();
    let imported = match exchange_profile(&resource_type, cx.uri) {
        Ok(profile) => consent::ihe::import(cx, profile, &body).await,
        Err(refusal) => Err(refusal),
    };
    imported.unwrap_or_else(Refusal::into_response)
}

/// `GET [base]/Consent/$bppc` and `GET [base]/Consent/$appc`: exports the
/// patient's directives as IHE documents ([`consent::ihe`]).
pub async fn exchange_export_route(entry: Entry, Path(resource_type): Path<String>) -> Response {
    let cx = entry.context();
    let exported = match exchange_profile(&resource_type, cx.uri) {
        Ok(profile) => consent::ihe::export(cx, profile).await,
        Err(refusal) => Err(refusal),
    };
    exported.unwrap_or_else(Refusal::into_response)
}

/// Answers the `CapabilityStatement`.
fn metadata(
    facade: &Facade,
    headers: &HeaderMap,
    uri: &Uri,
    shape: &capability::Shape,
) -> Result<Response, Refusal> {
    guard(headers, uri, Body::Absent)?;
    let mappings = facade.mappings();
    let statement = capability::statement_of(
        mappings.programs(),
        mappings.search(),
        &facade.settings().base_url,
        shape,
        if facade.identifier_search().is_some() {
            capability::Chains::Identifier
        } else {
            capability::Chains::None
        },
        facade.party_search(),
    );
    let mut statement = statement;
    if facade.consent().is_some()
        && let Some(rest) = statement.rest.first_mut()
    {
        consent::declare(&mut rest.resource);
    }
    if facade.app_state().is_some() {
        statement
            .instantiates
            .push(app_state::SERVER_CAPABILITY.into());
        if let Some(rest) = statement.rest.first_mut() {
            rest.resource
                .retain(|entry| entry.r#type.value.as_deref() != Some(app_state::BASIC));
            let at = rest
                .resource
                .partition_point(|entry| entry.r#type.value.as_deref() < Some(app_state::BASIC));
            rest.resource.insert(at, app_state::capability());
        }
    }
    if facade.summary().is_some()
        && let Some(rest) = statement.rest.first_mut()
        && let Some(patient) = rest
            .resource
            .iter_mut()
            .find(|entry| entry.r#type.value.as_deref() == Some(crate::facade::summary::PATIENT))
    {
        patient.operation.push(
            fhir_types::r4::capability_statement::CapabilityStatementRestResourceOperation {
                name: crate::facade::summary::OPERATION.into(),
                definition: crate::facade::summary::DEFINITION.into(),
                ..Default::default()
            },
        );
    }
    if facade.endpoints().is_some()
        && let Some(rest) = statement.rest.first_mut()
    {
        rest.resource
            .retain(|entry| entry.r#type.value.as_deref() != Some(endpoint::ENDPOINT));
        let at = rest
            .resource
            .partition_point(|entry| entry.r#type.value.as_deref() < Some(endpoint::ENDPOINT));
        rest.resource.insert(at, endpoint::capability());
    }
    if facade.mhd() {
        statement.instantiates.push(mhd::RESPONDER.into());
        if let Some(rest) = statement.rest.first_mut() {
            rest.resource.retain(|entry| {
                !matches!(
                    entry.r#type.value.as_deref(),
                    Some(mhd::DOCUMENT_REFERENCE | mhd::LIST)
                )
            });
            for resource in mhd::capability() {
                let at = rest.resource.partition_point(|entry| {
                    entry.r#type.value.as_deref() < resource.r#type.value.as_deref()
                });
                rest.resource.insert(at, resource);
            }
        }
    }
    if facade.launch_tasks().is_some()
        && let Some(rest) = statement.rest.first_mut()
    {
        rest.resource
            .retain(|entry| entry.r#type.value.as_deref() != Some(launch_task::TASK));
        let at = rest
            .resource
            .partition_point(|entry| entry.r#type.value.as_deref() < Some(launch_task::TASK));
        rest.resource.insert(at, launch_task::capability());
    }
    let encoded = statement.to_json().map_err(|error| {
        reply::refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the CapabilityStatement could not be encoded: {error}"
            )),
        )
    })?;
    Ok(reply::resource(StatusCode::OK, &encoded, &[]))
}

/// Whether the request carries a body whose media type is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Body {
    /// The interaction takes a body.
    Present,
    /// The interaction takes none.
    Absent,
}

/// Checks the media types and the query parameters of one request.
///
/// `Accept` that names nothing this server produces is `406`, a body media
/// type it does not read is `415`
/// (<https://hl7.org/fhir/R4/http.html#mime-type>), and a `_count` that is not
/// a page size is `400 invalid` rather than ignored
/// (<https://hl7.org/fhir/R4/search.html#count>).
pub(crate) fn guard(headers: &HeaderMap, uri: &Uri, body: Body) -> Result<(), Refusal> {
    if let Err(refusal) = media::check_accept(headers) {
        return Err(reply::refusal(
            StatusCode::NOT_ACCEPTABLE,
            Issue::error(IssueType::NotSupported).diagnosing(refusal.to_string()),
        ));
    }
    if body == Body::Present
        && let Err(refusal) = media::check_content_type(headers)
    {
        return Err(reply::refusal(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Issue::error(IssueType::NotSupported).diagnosing(refusal.to_string()),
        ));
    }
    if let Err(refusal) = media::count(uri.query()) {
        return Err(reply::refusal(
            StatusCode::BAD_REQUEST,
            Issue::error(IssueType::Invalid)
                .diagnosing(refusal.to_string())
                .at("_count"),
        ));
    }
    Ok(())
}

/// Checks that some loaded program maps `resource_type`.
///
/// A type with no loaded context is `not-supported`, and it is absent from
/// the `CapabilityStatement`, so the wire answer is a `404`, which R4 lists
/// for a "resource type not supported"
/// (<https://hl7.org/fhir/R4/http.html#create>, §3.1.0.8), whose issue code
/// says why.
pub(crate) fn supported(facade: &Facade, resource_type: &str) -> Result<(), Refusal> {
    if facade.programs().supports(resource_type) {
        return Ok(());
    }
    Err(not_supported(resource_type))
}

/// Admits a request whose body is a resource of `resource_type`: the
/// request's media types, a type some program maps, and the body read as
/// that type.
///
/// # Errors
///
/// Returns the [`Refusal`] of the first check that fails.
pub(crate) fn inbound(
    facade: &Facade,
    resource_type: &str,
    (headers, uri): (&HeaderMap, &Uri),
    body: &[u8],
) -> Result<Inbound, Refusal> {
    guard(headers, uri, Body::Present)?;
    supported(facade, resource_type)?;
    read::parse(body, resource_type)
}

/// Checks that some loaded program maps or creates `resource_type`, as read
/// and vread require.
///
/// A type only a `reference` mapping creates answers read and vread and no
/// other interaction, and the `CapabilityStatement` declares it with those
/// two (no specification governs this: our own design).
pub(crate) fn readable(facade: &Facade, resource_type: &str) -> Result<(), Refusal> {
    if facade.programs().readable(resource_type) {
        return Ok(());
    }
    Err(not_supported(resource_type))
}

/// Returns the `404` with `not-supported` a type no loaded program maps
/// answers.
fn not_supported(resource_type: &str) -> Refusal {
    reply::refusal(
        StatusCode::NOT_FOUND,
        Issue::error(IssueType::NotSupported).diagnosing(format!(
            "no loaded mapping answers for {resource_type}; GET {}/metadata names the types this server supports",
            crate::mount::BASE_PATH
        )),
    )
}
