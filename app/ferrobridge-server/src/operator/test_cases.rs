// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `/operator/test-cases`: the test cases of the console's Test page,
//! saved, listed, run against their expected output and removed.
//!
//! `GET` lists every case and one case whole, `POST` saves one, `DELETE`
//! removes one; a save and a removal are in the operator action record.
//! `POST /operator/test-cases/{id}/run` maps or validates the case's sample
//! again, through `$tofhir`, `$toopenehr`, the OMOP dry run or the
//! validation, and answers the output and whether it equals the expected
//! one; a mapping that refuses the sample answers its `OperationOutcome` as
//! the output, and a run is kept nowhere. Every route answers `409` without
//! `[state]`. No specification governs the operator surface: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "a test case's sample and output are the JSON the operator posted and the mapping gave"
)]

use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use axum::routing::{get, post};
use ferrobridge_operator_api::test_cases::{Direction, Run, TestCase, TestCases as Listing, Write};
use fhirconnect::operations::error::OperationError;
use uuid::Uuid;

use super::guard;
use super::refused::Refused;
use super::samples::Samples;
use super::save::subject_of;
use crate::mappings::test_cases::{TestCaseError, TestCases};
use crate::operations::lane::OperationsLane;
use crate::problem::Kind;

/// What the test-case routes read, run and write through.
#[derive(Debug, Clone)]
pub struct Cases {
    /// The store, `None` without `[state]`.
    pub store: Option<Arc<TestCases>>,
    /// The dry run and the validation.
    pub samples: Samples,
    /// The FHIRconnect operations lane, when it runs.
    pub operations: Option<Arc<OperationsLane>>,
}

/// The routes of `/operator/test-cases`, behind the operator guard of
/// `smart`.
pub fn routes(cases: Cases, smart: &crate::smart::Smart) -> Router {
    Router::new()
        .route("/operator/test-cases", get(list).post(create))
        .route("/operator/test-cases/{id}", get(one).delete(remove))
        .route("/operator/test-cases/{id}/run", post(run))
        .with_state(cases)
        .route_layer(guard::layer(smart))
}

/// The `404` of an id no test case has.
const NO_CASE: Refused = Refused::Problem(Kind::NotFound, "no test case has this id");

/// The longest name a case may carry, in characters.
const NAME_MAX: usize = 200;

/// Returns the store, or the `409` of a bridge that keeps no test cases.
fn store(cases: &Cases) -> Result<&TestCases, Refused> {
    cases.store.as_deref().ok_or(Refused::Problem(
        Kind::NotConfigured,
        "no [state] is configured, so no test case is kept",
    ))
}

/// Returns the `503` of a store that failed.
fn unavailable(error: &TestCaseError) -> Refused {
    tracing::error!(reason = %crate::indicators::reason(error), "the test-case store failed");
    Refused::Problem(
        Kind::TestCasesUnavailable,
        "the test cases could not be read or written",
    )
}

/// Returns the case `id` names, `None` for text that is no id.
fn id_of(id: &str) -> Option<Uuid> {
    Uuid::parse_str(id).ok()
}

/// Returns the case `id` names, or its `404`.
async fn read(cases: &Cases, id: &str) -> Result<TestCase, Refused> {
    let store = store(cases)?;
    let id = id_of(id).ok_or(NO_CASE)?;
    store
        .get(id)
        .await
        .map_err(|error| unavailable(&error))?
        .ok_or(NO_CASE)
}

/// `GET /operator/test-cases`: every case, newest first.
async fn list(State(cases): State<Cases>) -> Result<Response, Refused> {
    let listed = store(&cases)?
        .list()
        .await
        .map_err(|error| unavailable(&error))?;
    Ok(axum::Json(Listing { cases: listed }).into_response())
}

/// `GET /operator/test-cases/{id}`: one case whole.
async fn one(State(cases): State<Cases>, Path(id): Path<String>) -> Result<Response, Refused> {
    Ok(axum::Json(read(&cases, &id).await?).into_response())
}

/// `POST /operator/test-cases`: saves a case; `201` with its `Location`.
async fn create(
    State(cases): State<Cases>,
    access: ferrohealth_smart::resource::Access,
    axum::Json(write): axum::Json<Write>,
) -> Result<Response, Refused> {
    let store = store(&cases)?;
    if write.name.trim().is_empty() || write.name.chars().count() > NAME_MAX {
        return Err(Refused::Problem(
            Kind::BadTestCase,
            "a test case carries a name of at most 200 characters",
        ));
    }
    if write.target.trim().is_empty() {
        return Err(Refused::Problem(
            Kind::BadTestCase,
            "a test case names its template or its profile as its target",
        ));
    }
    let subject = subject_of(&access);
    let created = store
        .create(&write, subject)
        .await
        .map_err(|error| unavailable(&error))?;
    guard::audited!(
        subject,
        "save-test-case",
        StatusCode::CREATED,
        test_case = created.id.as_str(),
        direction = write.direction.as_str(),
    )
    .await;
    let mut response = (StatusCode::CREATED, axum::Json(&created)).into_response();
    if let Ok(location) = HeaderValue::from_str(&format!("/operator/test-cases/{}", created.id)) {
        response.headers_mut().insert(header::LOCATION, location);
    }
    Ok(response)
}

/// `DELETE /operator/test-cases/{id}`: removes a case; `204`.
async fn remove(
    State(cases): State<Cases>,
    Path(id): Path<String>,
    access: ferrohealth_smart::resource::Access,
) -> Result<Response, Refused> {
    let store = store(&cases)?;
    let id = id_of(&id).ok_or(NO_CASE)?;
    if !store
        .remove(id)
        .await
        .map_err(|error| unavailable(&error))?
    {
        return Err(NO_CASE);
    }
    let subject = subject_of(&access);
    guard::audited!(
        subject,
        "remove-test-case",
        StatusCode::NO_CONTENT,
        test_case = id.to_string().as_str(),
    )
    .await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `POST /operator/test-cases/{id}/run`: the output the case's sample gives
/// now and whether it equals the expected one.
async fn run(State(cases): State<Cases>, Path(id): Path<String>) -> Result<Response, Refused> {
    let case = read(&cases, &id).await?;
    let target = case.summary.target.clone();
    let output = match case.summary.direction {
        Direction::ToFhir | Direction::ToOpenehr => {
            operation(&cases, case.summary.direction, &target, &case.sample).await?
        }
        Direction::ToOmop => {
            let document = super::samples::dry_run(&cases.samples, case.sample.clone())
                .await
                .map_err(failed_service)?;
            serde_json::to_value(document).map_err(|error| {
                tracing::error!(%error, "a dry run did not encode");
                UNENCODED
            })?
        }
        Direction::Validate => {
            super::samples::validation(&cases.samples, case.sample.clone(), target).await?
        }
    };
    let matches = output == case.expected;
    Ok(axum::Json(Run { output, matches }).into_response())
}

/// The `500` of an output that did not encode.
const UNENCODED: Refused = Refused::Problem(
    Kind::Unreadable,
    "the output of the test run could not be encoded",
);

/// Returns the `502` of a run whose vocabulary could not be reached, and
/// any other refusal as it is.
fn failed_service(refused: Refused) -> Refused {
    match refused {
        Refused::Problem(Kind::DryRunUnavailable, _) => Refused::Problem(
            Kind::TestRunFailed,
            "the OMOP vocabulary the dry run reads could not be reached",
        ),
        other => other,
    }
}

/// Runs `sample` through `$tofhir` or `$toopenehr`, pinned to `template`.
async fn operation(
    cases: &Cases,
    direction: Direction,
    template: &str,
    sample: &serde_json::Value,
) -> Result<serde_json::Value, Refused> {
    let Some(lane) = cases.operations.as_deref() else {
        return Err(Refused::Problem(
            Kind::NotFound,
            "the FHIRconnect operations are not served on this bridge",
        ));
    };
    let sample = sample.to_string();
    let ran = match direction {
        Direction::ToFhir => crate::operations::sample_to_fhir(lane, template, &sample)
            .await
            .map(|bundle| crate::operations::resource_json(&bundle)),
        _ => crate::operations::sample_to_openehr(lane, template, &sample)
            .await
            .map(|composition| serde_json::from_str(&composition).ok()),
    };
    match ran {
        Ok(Some(output)) => Ok(output),
        Ok(None) => Err(UNENCODED),
        Err(error) => refused_output(&error),
    }
}

/// Returns the `OperationOutcome` of a refused mapping as the output, or
/// the `502` of a run the terminology server failed.
fn refused_output(error: &OperationError) -> Result<serde_json::Value, Refused> {
    if crate::terminology::failed_upstream(error) {
        return Err(Refused::Problem(
            Kind::TestRunFailed,
            "the terminology server a conceptmap translates through did not answer",
        ));
    }
    let outcome = fhir_types::r4::resource::Resource::OperationOutcome(Box::new(error.outcome()));
    crate::operations::resource_json(&outcome).ok_or(UNENCODED)
}
