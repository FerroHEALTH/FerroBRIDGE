// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A sample run on the operator API: the OMOP dry run and the validation
//! against a profile, both writing nothing.
//!
//! `POST /operator/omop/transform` maps the canonical composition of its
//! body with the running OMOCL set and answers the rows it would write for
//! each CDM table, or the refusal with its diagnostic
//! ([`crate::etl::dry_run`]); it answers `404` on a bridge with no `[cdm]`
//! and `[etl]` or no OMOCL set, and `503` when the vocabulary cannot be
//! reached. `POST /operator/validate?profile={url}` validates the FHIR
//! resource of its body against the profile `url` names in the package set
//! of `[facade] packages` and answers the `OperationOutcome`; it answers
//! `404` on a bridge with no package set or a profile the set does not hold.
//! No specification governs the operator surface: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a sample is the JSON an operator posts, of any shape until it is read"
)]

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::response::{IntoResponse as _, Response};
use axum::routing::post;
use ferrobridge_validator::set::PackageSet;
use ferrobridge_validator::validate::{ValidateError, Validator};
use fhir_types::r4::operation_outcome::OperationOutcome;
use fhir_types::r4::resource::Resource;
use http::{StatusCode, header};
use serde::Deserialize;

use super::guard;
use super::refused::Refused;
use crate::etl::dry_run::DryRun;
use crate::operator::Operator;
use crate::problem::Kind;

/// What the sample routes run through, each when the bridge has it.
#[derive(Debug, Clone)]
pub struct Samples {
    /// The running load, whose OMOCL set and templates a dry run maps with.
    pub operator: Arc<Operator>,
    /// The dry run, when the bridge has `[cdm]` and `[etl]`.
    pub dry_run: Option<Arc<DryRun>>,
    /// The package set of `[facade] packages`, when configured.
    pub packages: Option<Arc<PackageSet>>,
}

/// The routes of the dry run and the validation, behind the operator guard
/// of `smart`.
pub fn routes(samples: Samples, smart: &crate::smart::Smart) -> Router {
    Router::new()
        .route("/operator/omop/transform", post(transform))
        .route("/operator/validate", post(validate))
        .with_state(samples)
        .route_layer(guard::layer(smart))
}

/// The `400` of a body that is no JSON object.
const NOT_AN_OBJECT: Refused = Refused::Problem(Kind::BadSample, "the sample is no JSON object");

/// Returns the JSON object `body` holds, or the `400` of one that is none.
pub(super) fn object(body: &[u8]) -> Result<serde_json::Value, Refused> {
    match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(value) if value.is_object() => Ok(value),
        _ => Err(NOT_AN_OBJECT),
    }
}

/// `POST /operator/omop/transform`: the dry run of the composition the body
/// holds.
async fn transform(State(samples): State<Samples>, body: Bytes) -> Result<Response, Refused> {
    let composition = object(&body)?;
    let document = dry_run(&samples, composition).await?;
    Ok(axum::Json(document).into_response())
}

/// Maps `composition` with the running OMOCL set as a dry run.
///
/// # Errors
///
/// The `404` of a bridge with no dry run or no OMOCL set, and the `503` of
/// a vocabulary that cannot be reached.
pub(super) async fn dry_run(
    samples: &Samples,
    composition: serde_json::Value,
) -> Result<ferrobridge_operator_api::samples::DryRun, Refused> {
    let Some(dry_run) = samples.dry_run.as_ref() else {
        return Err(Refused::Problem(
            Kind::NotFound,
            "this bridge writes no OMOP CDM: [cdm] and [etl] are not both configured",
        ));
    };
    let snapshot = samples.operator.snapshot();
    let report = snapshot.report();
    let Some(set) = report.omocl_set() else {
        return Err(Refused::Problem(
            Kind::NotFound,
            "the running set holds no OMOCL mapping",
        ));
    };
    dry_run
        .run(set, report.indexes(), composition)
        .await
        .map_err(|error| {
            tracing::warn!(reason = %crate::indicators::reason(&error), "the OMOP vocabulary of a dry run could not be reached");
            Refused::Problem(
                Kind::DryRunUnavailable,
                "the OMOP vocabulary could not be reached; the CDM connection check says why",
            )
        })
}

/// The query of a validation.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Profiled {
    /// The canonical URL of the profile, with an optional `|version`.
    profile: Option<String>,
}

/// `POST /operator/validate?profile={url}`: the `OperationOutcome` of the
/// resource the body holds against the profile.
async fn validate(
    State(samples): State<Samples>,
    Query(query): Query<Profiled>,
    body: Bytes,
) -> Result<Response, Refused> {
    let Some(profile) = query.profile.filter(|profile| !profile.is_empty()) else {
        return Err(Refused::Problem(
            Kind::BadSample,
            "a validation names its profile in the profile query parameter",
        ));
    };
    let resource = object(&body)?;
    let outcome = validation(&samples, resource, profile).await?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, crate::operations::FHIR_JSON)],
        outcome.to_string(),
    )
        .into_response())
}

/// Validates `resource` against `profile` and answers the
/// `OperationOutcome` as JSON.
///
/// # Errors
///
/// The `404` of a bridge with no package set or a profile it does not
/// hold, and the `500` of a profile that cannot be read.
pub(super) async fn validation(
    samples: &Samples,
    resource: serde_json::Value,
    profile: String,
) -> Result<serde_json::Value, Refused> {
    let Some(packages) = samples.packages.clone() else {
        return Err(Refused::Problem(
            Kind::NotFound,
            "this bridge validates against no profile: [facade] packages is empty",
        ));
    };
    let validated = tokio::task::spawn_blocking(move || {
        let resource = fhir_types::codec::Value::from_serde_json(resource);
        Validator::new(&packages).validate_against(&resource, &profile)
    })
    .await;
    let report = match validated {
        Ok(Ok(report)) => report,
        Ok(Err(ValidateError::Resolve(_))) => {
            return Err(Refused::Problem(
                Kind::NotFound,
                "the package set holds no profile of this URL",
            ));
        }
        Ok(Err(error)) => {
            tracing::error!(reason = %crate::indicators::reason(&error), "a profile could not be read");
            return Err(UNREADABLE);
        }
        Err(error) => {
            tracing::error!(%error, "a validation did not finish");
            return Err(UNREADABLE);
        }
    };
    let outcome = Resource::OperationOutcome(Box::new(OperationOutcome::from(&report)));
    crate::operations::resource_json(&outcome).ok_or(UNREADABLE)
}

/// The `500` of a profile that could not be read.
const UNREADABLE: Refused = Refused::Problem(
    Kind::ProfileUnreadable,
    "the profile, or a definition it reaches, could not be read",
);
