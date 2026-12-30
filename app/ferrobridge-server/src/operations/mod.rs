// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HTTP surface of the two FHIRconnect operations.
//!
//! The REST API chapter of the FHIRconnect specification
//! (`engine/rest-api.adoc`, vendored at the pinned specification commit) defines `POST [base]/$tofhir` and
//! `POST [base]/$toopenehr` against the service base, both following the FHIR
//! R4 operations framework, plus a direct form outside the FHIR
//! implementation guide where the payload is the body itself. All four are
//! served here.
//!
//! Every refusal answers an `OperationOutcome` in `application/fhir+json`, and
//! a body in any other media type answers `415`. The request log carries the
//! matched route and never a body.

use std::sync::Arc;

use axum::Router;
use axum::extract::Query;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::post;
use fhir_types::codec::Json;
use fhir_types::codec::Path;
use fhir_types::r4::operation_outcome::OperationOutcome;
use fhir_types::r4::parameters::Parameters;
use fhir_types::r4::parameters::ParametersParameter;
use fhir_types::r4::parameters::ParametersParameterValue;
use fhir_types::r4::primitives::Code;
use fhir_types::r4::resource::Resource;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::seam::NoReferences;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::terminology::Terminology;
use fhirconnect::operations::TO_FHIR;
use fhirconnect::operations::TO_OPENEHR;
use fhirconnect::operations::contract::CompositionPayload;
use fhirconnect::operations::contract::Format;
use fhirconnect::operations::contract::ToFhirRequest;
use fhirconnect::operations::contract::ToOpenehrRequest;
use fhirconnect::operations::contract::parameters;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::issues;
use fhirconnect::operations::run;
use fhirconnect::resolve::program::binding::TemplateId;
use http::StatusCode;
use http::header::CONTENT_TYPE;
use serde::Deserialize;

use crate::operations::lane::OperationsLane;
use crate::operations::lane::OperationsOff;
use crate::operations::left_out::Mapped;
use crate::terminology::Direction;
use ferrohealth_usage_report::window::Window;

pub mod lane;
mod left_out;

/// The FHIR JSON media type, the one both operations exchange.
pub const FHIR_JSON: &str = "application/fhir+json";

/// The media types a FHIR body may carry.
const FHIR_BODIES: &[&str] = &[FHIR_JSON, "application/json"];

/// The media type the chapter defines for an unwrapped openEHR payload.
pub const OPENEHR_JSON: &str = fhirconnect::operations::OPENEHR_JSON;

/// The route prefix the FHIR surface is served under.
pub const PREFIX: &str = "/fhir";

/// The query parameters both operations accept.
///
/// "In addition, context fields MAY be passed as query parameters instead of
/// as `Parameters` parts, provided their values are short enough to stay
/// within URL length limits" (`engine/rest-api.adoc` §Query parameters). A
/// structured value never travels here.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OperationQuery {
    /// Pins the mapping to a specific openEHR template.
    #[serde(rename = "templateId")]
    pub template_id: Option<String>,
    /// The serialization of the returned composition.
    pub format: Option<String>,
    /// The openEHR EHR identifier associated with the composition.
    pub ehr_id: Option<String>,
}

impl OperationQuery {
    /// Returns the template the query pins for a request whose body pins
    /// `carried`: the body takes precedence (`engine/rest-api.adoc` §Query
    /// parameters), so only a request that pins none takes the query's.
    fn template_for(&self, carried: Option<&TemplateId>) -> Option<TemplateId> {
        match (carried, self.template_id.as_deref()) {
            (None, Some(template)) => Some(TemplateId::new(template)),
            _ => None,
        }
    }
}

/// What the routes of the two operations read: the lane when it runs, why
/// it does not when it is off, and the window a refused run is counted in.
#[derive(Debug, Clone)]
pub struct Served {
    lane: Option<Arc<OperationsLane>>,
    off: OperationsOff,
    usage: Arc<Window>,
}

impl Served {
    /// Returns the routes' view of `lane`, which is `None` for the reason
    /// `off`, counting refused runs in `usage`.
    #[must_use]
    pub const fn new(
        lane: Option<Arc<OperationsLane>>,
        off: OperationsOff,
        usage: Arc<Window>,
    ) -> Self {
        Self { lane, off, usage }
    }
}

/// Returns the routes of the two operations and their direct forms.
///
/// The enveloped operations are the interoperable contract; the two bare
/// routes are the direct form, which the chapter marks as "a deliberate
/// deviation from the FHIR Operations framework" and keeps out of the
/// FHIRconnect FHIR implementation guide.
pub fn router(served: Served) -> Router {
    Router::new()
        .route("/fhir/$tofhir", post(route(Target::Fhir)))
        .route("/fhir/$toopenehr", post(route(Target::Openehr)))
        .route("/fhir/tofhir", post(route(Target::FhirDirect)))
        .route("/fhir/toopenehr", post(route(Target::OpenehrDirect)))
        .with_state(served)
}

/// What one of the four routes produces.
#[derive(Debug, Clone, Copy)]
enum Target {
    /// `POST /fhir/$tofhir`: a `Parameters` in, a `Bundle` out.
    Fhir,
    /// `POST /fhir/$toopenehr`: a `Bundle` or a `Parameters` in, a
    /// `Parameters` out.
    Openehr,
    /// `POST /fhir/tofhir`: the composition as the body, a `Bundle` out, the
    /// direct form of the chapter's §Direct payload invocation.
    FhirDirect,
    /// `POST /fhir/toopenehr`: a FHIR body, the composition itself out, the
    /// direct form of the chapter's §Direct payload invocation.
    OpenehrDirect,
}

/// The future a route's handler answers with.
type Answering = core::pin::Pin<Box<dyn Future<Output = Response> + Send>>;

impl Target {
    /// Returns the media types the route's body may carry.
    const fn accepted(self) -> &'static [&'static str] {
        match self {
            Self::FhirDirect => &[OPENEHR_JSON],
            Self::Fhir | Self::Openehr | Self::OpenehrDirect => FHIR_BODIES,
        }
    }
}

/// Returns the handler of the route that produces `target`.
fn route(
    target: Target,
) -> impl Fn(State<Served>, Query<OperationQuery>, http::HeaderMap, String) -> Answering
+ Clone
+ Send
+ Sync
+ 'static {
    move |State(served), Query(query), headers, body| {
        Box::pin(async move { serve(&served, target, &query, &headers, &body).await })
    }
}

/// Serves one call of the route that produces `target`: the lane must be on and the body in a media
/// type the route reads, and every refusal answers an `OperationOutcome`.
async fn serve(
    served: &Served,
    target: Target,
    query: &OperationQuery,
    headers: &http::HeaderMap,
    body: &str,
) -> Response {
    let Some(lane) = served.lane.as_deref() else {
        return unavailable(served.off);
    };
    let settings = lane.settings();
    if let Some(refusal) = media_type(headers, target.accepted()) {
        return refusal;
    }
    let answer = match target {
        Target::Fhir => tofhir_answer(lane, &settings, query, body).await,
        Target::Openehr => toopenehr_answer(lane, &settings, query, body).await,
        Target::FhirDirect => tofhir_direct_answer(lane, &settings, query, body).await,
        Target::OpenehrDirect => toopenehr_direct_answer(lane, &settings, query, body).await,
    };
    answer.unwrap_or_else(|error| refused(&served.usage, &error))
}

/// Runs the direct `$tofhir` form over the composition `body`.
async fn tofhir_direct_answer(
    lane: &OperationsLane,
    settings: &run::Settings,
    query: &OperationQuery,
    body: &str,
) -> Result<Response, OperationError> {
    let request = with_query(ToFhirRequest::new(CompositionPayload::parse(body)?), query);
    let response = run_to_fhir(lane, settings, &request).await?;
    Ok(fhir_resource(
        StatusCode::OK,
        &Resource::Bundle(Box::new(response.into_bundle())),
    ))
}

/// Runs the direct `$toopenehr` form, answering the composition itself.
async fn toopenehr_direct_answer(
    lane: &OperationsLane,
    settings: &run::Settings,
    query: &OperationQuery,
    body: &str,
) -> Result<Response, OperationError> {
    let request = toopenehr_request(body, query)?;
    let mapped = run_to_openehr(lane, settings, &request).await?;
    Ok(match mapped.alone(&request, settings.device()) {
        Ok(composition) => {
            (StatusCode::OK, [(CONTENT_TYPE, OPENEHR_JSON)], composition).into_response()
        }
        Err(refusal) => *refusal,
    })
}

/// Returns the seams a run maps through: the mapping library, `terminology`
/// and the lane's demographics. The request carries every resource it has,
/// so a reference to one outside it is named and passed over.
fn seams<'run>(lane: &'run OperationsLane, terminology: &'run dyn Terminology) -> Seams<'run> {
    Seams::default()
        .with_functions(&Library)
        .with_references(&NoReferences)
        .with_terminology(terminology)
        .with_demographics(lane.demographics())
}

/// Records the read of `template` on the request's reach, when one is known.
fn reached(template: Option<TemplateId>) {
    if let Some(template) = template {
        crate::cdr::reach::touched(
            crate::cdr::reach::Touch::Read,
            None,
            crate::cdr::reach::template(template.as_str()),
        );
    }
}

/// Runs `$tofhir` over `request`, every `conceptmap` code translated
/// through the lane's terminology server.
async fn run_to_fhir(
    lane: &OperationsLane,
    settings: &run::Settings,
    request: &ToFhirRequest,
) -> Result<fhirconnect::operations::contract::ToFhirResponse, OperationError> {
    let template = request
        .template_id()
        .cloned()
        .or_else(|| request.composition().template_id());
    reached(template);
    // One snapshot for every attempt, so a reload mid-request cannot mix sets.
    let programs = lane.programs();
    lane.translator()
        .run(Direction::ToFhir, |terminology| {
            run::to_fhir(
                &programs,
                &SCHEMAS,
                &seams(lane, terminology),
                settings,
                request,
            )
        })
        .await
}

/// Runs `$toopenehr` over `request`, every `conceptmap` code translated
/// through the lane's terminology server with `reverse` set.
async fn run_to_openehr(
    lane: &OperationsLane,
    settings: &run::Settings,
    request: &ToOpenehrRequest,
) -> Result<Mapped, OperationError> {
    // One snapshot for every attempt, so a reload mid-request cannot mix sets.
    let programs = lane.programs();
    lane.translator()
        .run(Direction::ToOpenehr, |terminology| {
            run::to_openehr_with_warnings(
                &programs,
                &SCHEMAS,
                &seams(lane, terminology),
                settings,
                request,
            )
        })
        .await
        .map(|transformed| {
            // NOTE: no specification governs this: our own design; a flat composition names
            // no template inline, so the template the call pinned classifies it instead.
            reached(request.template_id().cloned().or_else(|| {
                CompositionPayload::parse(transformed.response().composition())
                    .ok()
                    .and_then(|payload| payload.template_id())
            }));
            Mapped {
                transformed,
                programs: Arc::clone(&programs),
            }
        })
}

/// Runs `$tofhir` over an enveloped request.
async fn tofhir_answer(
    lane: &OperationsLane,
    settings: &run::Settings,
    query: &OperationQuery,
    body: &str,
) -> Result<Response, OperationError> {
    let mut parameters = parameters::parameters_from_json(TO_FHIR, body)?;
    merge_query(&mut parameters, query);
    let request = ToFhirRequest::from_parameters(&parameters)?;
    let answer = run_to_fhir(lane, settings, &request).await?;
    Ok(fhir_resource(
        StatusCode::OK,
        &Resource::Bundle(Box::new(answer.into_bundle())),
    ))
}

/// Runs `$toopenehr` over an enveloped request.
async fn toopenehr_answer(
    lane: &OperationsLane,
    settings: &run::Settings,
    query: &OperationQuery,
    body: &str,
) -> Result<Response, OperationError> {
    let request = toopenehr_request(body, query)?;
    let mapped = run_to_openehr(lane, settings, &request).await?;
    Ok(match mapped.declared(&request, settings.device()) {
        Ok(answer) => fhir_resource(
            StatusCode::OK,
            &Resource::Parameters(Box::new(answer.to_parameters())),
        ),
        Err(refusal) => *refusal,
    })
}

/// Reads a `$toopenehr` request from a `Bundle` or a `Parameters` body.
///
/// The chapter's prose puts the `Bundle` in the body directly while
/// `ToOpenEhr.fsh` declares it as an `in` parameter, so both forms are
/// accepted and the difference is recorded as an upstream report.
fn toopenehr_request(
    body: &str,
    query: &OperationQuery,
) -> Result<ToOpenehrRequest, OperationError> {
    // NOTE: `engine/rest-api.adoc` §$toopenehr Input and `ToOpenEhr.fsh`
    // describe two different bodies, so both are read (#192).
    let object = parameters::body_object(body)?;
    let is_parameters = matches!(
        object.get("resourceType"),
        Some(fhir_types::codec::Value::String(name)) if name == "Parameters"
    );
    let request = if is_parameters {
        ToOpenehrRequest::from_parameters(&parameters::parameters_from_object(
            TO_OPENEHR, &object,
        )?)?
    } else {
        let bundle = fhir_types::r4::bundle::Bundle::from_json(&object, &mut Path::root("Bundle"))
            .map_err(|source| OperationError::Body {
                operation: TO_OPENEHR,
                expected: "Bundle",
                source: Box::new(source),
            })?;
        ToOpenehrRequest::new(bundle)
    };
    let mut request = request;
    if let Some(template) = query.template_for(request.template_id()) {
        request = request.with_template_id(template);
    }
    if let Some(ref code) = query.format {
        let asked = Format::parse(code)?;
        if request.format() == Format::default() {
            request = request.with_format(asked);
        }
    }
    Ok(request)
}

/// Folds the query parameters into the `Parameters` the body carried.
///
/// "The two forms are equivalent ... Where the same field is supplied both in
/// the body and as a query parameter, the body takes precedence"
/// (`engine/rest-api.adoc` §Query parameters), so a query value is added only
/// where the body carries none and the contract then reads one parameter set.
fn merge_query(parameters: &mut Parameters, query: &OperationQuery) {
    let carries = |name: &str| {
        parameters
            .parameter
            .iter()
            .any(|parameter| parameter.name.value.as_deref() == Some(name))
    };
    if let Some(ref template) = query.template_id
        && !carries("templateId")
    {
        parameters.parameter.push(ParametersParameter {
            name: fhir_types::r4::primitives::String::from("templateId"),
            value: Some(ParametersParameterValue::String(
                fhir_types::r4::primitives::String::from(template.as_str()),
            )),
            ..ParametersParameter::default()
        });
    }
    let Some(ref id) = query.ehr_id else {
        return;
    };
    let context = parameters
        .parameter
        .iter_mut()
        .find(|parameter| parameter.name.value.as_deref() == Some("context"));
    let part = ParametersParameter {
        name: fhir_types::r4::primitives::String::from("ehr_id"),
        value: Some(ParametersParameterValue::String(
            fhir_types::r4::primitives::String::from(id.as_str()),
        )),
        ..ParametersParameter::default()
    };
    match context {
        Some(group) => {
            if !group
                .part
                .iter()
                .any(|carried| carried.name.value.as_deref() == Some("ehr_id"))
            {
                group.part.push(part);
            }
        }
        None => parameters.parameter.push(ParametersParameter {
            name: fhir_types::r4::primitives::String::from("context"),
            part: vec![part],
            ..ParametersParameter::default()
        }),
    }
}

/// Applies the query parameters the direct `$tofhir` form may carry.
///
/// The direct form carries the composition as the body, so the query is the
/// only place a template or an EHR identifier can travel.
fn with_query(request: ToFhirRequest, query: &OperationQuery) -> ToFhirRequest {
    let mut request = request;
    if let Some(template) = query.template_for(request.template_id()) {
        request = request.with_template_id(template);
    }
    if let Some(ref id) = query.ehr_id {
        let carried = request.context().cloned().unwrap_or_default();
        if carried.ehr_id().is_none() {
            request = request.with_context(carried.with_ehr_id(id.as_str()));
        }
    }
    request
}

/// Returns the response one refusal answers with.
///
/// The status is FerroBRIDGE's own: the chapter fixes none. A request the caller
/// can correct is `400`, a mapping that cannot be performed over a
/// well-formed request is `422`
/// (<https://hl7.org/fhir/R4/http.html#4.4.1.2>).
///
/// A run refused because the terminology server failed
/// ([`crate::terminology::failed_upstream`]) failed upstream, so it answers
/// `502` with the issue type `transient` and the diagnostics carry the upstream
/// status the failure names, as the facade's writes do; a translation answered
/// with no match stays a mapping the bridge cannot perform, `422`.
///
/// A run the engine refused is counted in `usage` as a mapping failure; a
/// request refused before a program ran is not.
fn refused(usage: &Window, error: &OperationError) -> Response {
    if matches!(error, OperationError::Mapping { .. }) {
        crate::usage_report::record_mapping_failure(usage);
    }
    if crate::terminology::failed_upstream(error) {
        return outcome(StatusCode::BAD_GATEWAY, &upstream_outcome(error));
    }
    outcome(status_of(error), &error.outcome())
}

/// Runs `$tofhir` over the composition `sample` pinned to `template`, as
/// the direct form runs it, for an operator's test case.
///
/// # Errors
///
/// Returns the [`OperationError`] of a refused run.
pub(crate) async fn sample_to_fhir(
    lane: &OperationsLane,
    template: &str,
    sample: &str,
) -> Result<Resource, OperationError> {
    let request = with_query(
        ToFhirRequest::new(CompositionPayload::parse(sample)?),
        &pinned(template),
    );
    let response = run_to_fhir(lane, &lane.settings(), &request).await?;
    Ok(Resource::Bundle(Box::new(response.into_bundle())))
}

/// Runs `$toopenehr` over the FHIR `sample` pinned to `template`, as the
/// direct form runs it, for an operator's test case, and answers the
/// composition's text.
///
/// # Errors
///
/// Returns the [`OperationError`] of a refused run.
pub(crate) async fn sample_to_openehr(
    lane: &OperationsLane,
    template: &str,
    sample: &str,
) -> Result<String, OperationError> {
    let request = toopenehr_request(sample, &pinned(template))?;
    let mapped = run_to_openehr(lane, &lane.settings(), &request).await?;
    Ok(String::from(mapped.transformed.response().composition()))
}

/// Returns the query that pins `template` and sets nothing else.
fn pinned(template: &str) -> OperationQuery {
    OperationQuery {
        template_id: Some(template.to_owned()),
        ..OperationQuery::default()
    }
}

/// Returns the outcome of a run the terminology server failed.
///
/// The issue of the refusal keeps its rendered cause chain and takes the type
/// `transient`, "a temporary failure" the caller may retry
/// (<https://hl7.org/fhir/R4/valueset-issue-type.html>). No specification
/// governs the status: our own design.
fn upstream_outcome(error: &OperationError) -> OperationOutcome {
    let mut reported = error.outcome();
    // The issues behind it are the losses the run noted before, which no second try changes.
    if let Some(refusal) = reported.issue.first_mut() {
        refusal.code = Code::from("transient");
    }
    reported
}

/// Returns the status one refusal answers with.
///
/// The identity seam is the server's own collaborator, so its refusal and an
/// id it answers outside the R4 `id` grammar are server failures the caller
/// cannot correct: `500` (<https://hl7.org/fhir/R4/http.html#4.4.1.2>).
/// No specification governs the statuses: our own design.
const fn status_of(error: &OperationError) -> StatusCode {
    match *error {
        OperationError::Mapping { .. }
        | OperationError::Language { .. }
        | OperationError::Serialization { .. }
        | OperationError::Mapped { .. }
        | OperationError::Encode { .. }
        | OperationError::Unidentified { .. }
        | OperationError::DuplicateId { .. }
        | OperationError::SeveralSubjects { .. }
        | OperationError::SeveralSubjectResources { .. }
        | OperationError::Prescription { .. }
        | OperationError::NoReport
        | OperationError::SeveralReports { .. }
        | OperationError::ReportNotHeld { .. }
        | OperationError::ReadOnly { .. }
        | OperationError::Turned { .. }
        | OperationError::NoSubjectResource { .. } => StatusCode::UNPROCESSABLE_ENTITY,
        OperationError::Identity { .. } | OperationError::InvalidId { .. } => {
            StatusCode::INTERNAL_SERVER_ERROR
        }
        OperationError::Parameters { .. }
        | OperationError::Body { .. }
        | OperationError::Payload { .. }
        | OperationError::NotAnObject { .. }
        | OperationError::FlatTemplate
        | OperationError::FlatSize { .. }
        | OperationError::CanonicalTemplate
        | OperationError::TemplateDisagreement { .. }
        | OperationError::Focus { .. }
        | OperationError::UnknownTemplate { .. }
        | OperationError::Select { .. } => StatusCode::BAD_REQUEST,
    }
}

/// Returns the `503` a call takes when the lane is off, naming why.
fn unavailable(off: OperationsOff) -> Response {
    let why = match off {
        OperationsOff::Disabled => {
            "the FHIRconnect operations are not served: [operations] enabled is false"
        }
        OperationsOff::NoMappingSet => {
            "the FHIRconnect operations are not served: no mapping set is configured"
        }
    };
    let reported = OperationOutcome {
        issue: vec![issues::issue(issues::ERROR, "not-supported", why)],
        ..OperationOutcome::default()
    };
    outcome(StatusCode::SERVICE_UNAVAILABLE, &reported)
}

/// Refuses a body whose media type the route does not accept.
fn media_type(headers: &http::HeaderMap, accepted: &[&str]) -> Option<Response> {
    let carried = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or(value).trim().to_owned());
    match carried {
        Some(ref value) if accepted.contains(&value.as_str()) => None,
        _ => {
            let reported = OperationOutcome {
                issue: vec![issues::issue(
                    issues::ERROR,
                    "not-supported",
                    &format!("this route reads {}", accepted.join(" or ")),
                )],
                ..OperationOutcome::default()
            };
            Some(outcome(StatusCode::UNSUPPORTED_MEDIA_TYPE, &reported))
        }
    }
}

/// Renders an `OperationOutcome` as the body of `status`.
fn outcome(status: StatusCode, reported: &OperationOutcome) -> Response {
    fhir_resource(
        status,
        &Resource::OperationOutcome(Box::new(reported.clone())),
    )
}

/// Returns `resource` as JSON, `None` when the codec cannot render it.
#[expect(
    clippy::disallowed_types,
    reason = "the JSON form of a resource is the wire seam the routes write"
)]
pub(crate) fn resource_json(resource: &Resource) -> Option<serde_json::Value> {
    Json::to_json(resource)
        .ok()
        .map(fhir_types::codec::Value::Object)
        .and_then(|value| value.to_serde_json(&mut Path::root("Resource")).ok())
}

/// Renders a FHIR resource as `application/fhir+json`.
fn fhir_resource(status: StatusCode, resource: &Resource) -> Response {
    let rendered = resource_json(resource).map(|value| value.to_string());
    match rendered {
        Some(body) => (status, [(CONTENT_TYPE, FHIR_JSON)], body).into_response(),
        // NOTE: no specification governs this: our own design, a resource the
        // codec cannot render is an internal fault, reported as one rather
        // than as an empty body.
        None => (
            StatusCode::INTERNAL_SERVER_ERROR,
            [(CONTENT_TYPE, FHIR_JSON)],
            String::from(
                r#"{"resourceType":"OperationOutcome","issue":[{"severity":"error","code":"exception"}]}"#,
            ),
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use fhirconnect::engine::seam::ReferenceError;
    use fhirconnect::operations::error::OperationError;
    use http::StatusCode;

    use super::status_of;

    /// Returns the refusal of an identity seam that could not assign an id.
    fn identity() -> OperationError {
        OperationError::Identity {
            resource: String::from("Condition"),
            source: ReferenceError::Identity {
                resource_type: String::from("Condition"),
                source: Box::new(std::io::Error::other("the synthetic store is closed")),
            },
        }
    }

    /// Returns the refusal of an id outside the R4 `id` grammar.
    fn invalid_id() -> OperationError {
        OperationError::InvalidId {
            resource: String::from("Condition"),
            id: String::from("not an id"),
        }
    }

    #[test]
    fn a_refusing_identity_seam_is_a_server_failure() {
        assert_eq!(status_of(&identity()), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(identity().issue_type(), "exception");
    }

    #[test]
    fn an_invalid_id_from_the_identity_seam_is_a_server_failure() {
        assert_eq!(status_of(&invalid_id()), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(invalid_id().issue_type(), "value");
    }

    #[test]
    fn a_request_the_caller_can_correct_stays_a_bad_request() {
        assert_eq!(
            status_of(&OperationError::FlatTemplate),
            StatusCode::BAD_REQUEST
        );
    }
}
