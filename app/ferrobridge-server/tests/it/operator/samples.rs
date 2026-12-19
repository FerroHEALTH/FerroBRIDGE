// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A sample run on the operator API: the OMOP dry run and the validation
//! against a profile, each refusal a problem and never an empty answer, and
//! the test cases saved, listed, run and removed, each change in the
//! operator action record. The cases that need the state store run only
//! when `FERROBRIDGE_E2E=1` admits the harness. Every sample is invented for
//! the test. No specification governs the operator surface: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::body::Body;
use ferrobridge_server::check::Report;
use ferrobridge_server::operator::Operator;
use ferrobridge_server::operator::snapshot::Snapshot;
use ferrobridge_server::state::AppState;
use ferrobridge_validator::set::PackageSet;
use ferrohealth_health::registry::Registry;
use http::{Request, StatusCode, header};
use jsonwebtoken::Algorithm;
use serde_json::json;
use tower::ServiceExt as _;

use super::{Case, OPERATOR, bytes};
use crate::facade::auth::{Issuer, SigningKey, authority, bearing, ec_key, mint};

/// The core R4 `Patient` profile.
const PATIENT: &str = "http://hl7.org/fhir/StructureDefinition/Patient";

/// The vendored `hl7.fhir.r4.core` package, read once for every case.
fn core() -> Result<Arc<PackageSet>, Box<dyn Error>> {
    static CORE: OnceLock<Arc<PackageSet>> = OnceLock::new();
    if let Some(core) = CORE.get() {
        return Ok(Arc::clone(core));
    }
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/fhir-codegen/vendor/hl7.fhir.r4.core");
    let set = Arc::new(PackageSet::load([path])?);
    Ok(Arc::clone(CORE.get_or_init(|| set)))
}

/// The operator API over an empty running load, validating over `packages`
/// and keeping its test cases and its record in `store`, each when given.
struct Surface {
    /// The stub authorization server.
    issuer: Issuer,
    /// The signing key.
    key: SigningKey,
    /// The router under test.
    app: Router,
}

impl Surface {
    /// Builds the operator API.
    async fn new(
        packages: Option<Arc<PackageSet>>,
        store: Option<&ferrobridge_server::store::Store>,
    ) -> Result<Self, Box<dyn Error>> {
        let key = ec_key("k1", Algorithm::ES256);
        let issuer = Issuer::start(&[&key]).await;
        let operator = Operator::new(
            Vec::new(),
            Snapshot::new(Report::default(), BTreeMap::new()),
        );
        let mut state = AppState::with_health(Registry::default())
            .with_auth(authority(issuer.settings()).await)
            .with_operator(Arc::new(operator));
        if let Some(packages) = packages {
            state = state.with_packages(packages);
        }
        if let Some(store) = store {
            state = state.with_test_cases(store).with_journal(store);
        }
        let settings = ferrohealth_server::section::ServerSection {
            body_limit: ferrohealth_config::units::ByteSize::from_bytes(64 * 1024),
            ..crate::support::settings()
        };
        let app = ferrobridge_server::router(Arc::new(state), &settings);
        Ok(Self { issuer, key, app })
    }

    /// Sends `method` of `uri` with the JSON `body`, under an operator
    /// token.
    async fn send(
        &self,
        method: http::Method,
        uri: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
        let builder = Request::builder().method(method).uri(uri);
        let request = match body {
            Some(body) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(body)?))?,
            None => builder.body(Body::empty())?,
        };
        let token = mint(&self.key, &self.issuer.claims(OPERATOR));
        let response = self.app.clone().oneshot(bearing(request, &token)).await?;
        let status = response.status();
        let body = bytes(response).await?;
        let value = if body.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&body)?
        };
        Ok((status, value))
    }
}

/// The body that saves the case `name`, validating [`patient`] against the
/// core `Patient` profile and expecting `expected`.
fn written(name: &str, expected: &serde_json::Value) -> serde_json::Value {
    json!({
        "name": name,
        "direction": "validate",
        "target": PATIENT,
        "sample": patient(),
        "expected": expected,
    })
}

/// An invented patient whose birth date names a month 13.
fn patient() -> serde_json::Value {
    json!({ "resourceType": "Patient", "gender": "unknown", "birthDate": "1970-13-01" })
}

#[tokio::test]
async fn a_bridge_with_no_cdm_answers_the_dry_run_404() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let response = case
        .send(
            http::Method::POST,
            "/operator/omop/transform",
            OPERATOR,
            None,
            Some(&json!({ "_type": "COMPOSITION" })),
        )
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, response.status());
    let problem: serde_json::Value = serde_json::from_slice(&bytes(response).await?)?;
    assert_eq!(
        "this bridge writes no OMOP CDM: [cdm] and [etl] are not both configured",
        problem["detail"],
        "{problem}"
    );
    Ok(())
}

#[tokio::test]
async fn a_dry_run_of_no_json_object_is_a_bad_sample() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let response = case
        .send(
            http::Method::POST,
            "/operator/omop/transform",
            OPERATOR,
            None,
            Some(&json!(["not", "an", "object"])),
        )
        .await?;
    assert_eq!(StatusCode::BAD_REQUEST, response.status());
    let problem: serde_json::Value = serde_json::from_slice(&bytes(response).await?)?;
    assert!(
        problem["type"]
            .as_str()
            .is_some_and(|kind| kind.ends_with("#bad-sample")),
        "{problem}"
    );
    Ok(())
}

#[tokio::test]
async fn the_sample_routes_need_the_operator_scope() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    for (method, path) in [
        (http::Method::POST, "/operator/omop/transform"),
        (http::Method::POST, "/operator/validate?profile=x"),
        (http::Method::GET, "/operator/test-cases"),
        (http::Method::POST, "/operator/test-cases"),
        (http::Method::POST, "/operator/test-cases/x/run"),
        (http::Method::DELETE, "/operator/test-cases/x"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())?;
        let response = case.app.clone().oneshot(request).await?;
        assert_eq!(StatusCode::UNAUTHORIZED, response.status(), "{path}");
    }
    Ok(())
}

#[tokio::test]
async fn validation_answers_the_profile_s_issues() -> Result<(), Box<dyn Error>> {
    let surface = Surface::new(Some(core()?), None).await?;
    let (status, outcome) = surface
        .send(
            http::Method::POST,
            &format!("/operator/validate?profile={PATIENT}"),
            Some(&patient()),
        )
        .await?;
    assert_eq!(StatusCode::OK, status, "{outcome}");
    assert_eq!("OperationOutcome", outcome["resourceType"], "{outcome}");
    let issues = outcome["issue"].as_array().ok_or("an issue array")?;
    assert!(
        issues.iter().any(|issue| issue["severity"] == "error"
            && issue["expression"].as_array().is_some_and(|at| at
                .iter()
                .any(|path| path.as_str().is_some_and(|path| path.contains("birthDate"))))),
        "{outcome}"
    );
    Ok(())
}

#[tokio::test]
async fn validation_refuses_what_it_cannot_answer() -> Result<(), Box<dyn Error>> {
    let without = Surface::new(None, None).await?;
    let (status, problem) = without
        .send(
            http::Method::POST,
            &format!("/operator/validate?profile={PATIENT}"),
            Some(&patient()),
        )
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{problem}");

    let surface = Surface::new(Some(core()?), None).await?;
    let (status, problem) = surface
        .send(
            http::Method::POST,
            "/operator/validate?profile=http://example.org/StructureDefinition/none",
            Some(&patient()),
        )
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{problem}");
    assert_eq!(
        "the package set holds no profile of this URL", problem["detail"],
        "{problem}"
    );

    let (status, problem) = surface
        .send(http::Method::POST, "/operator/validate", Some(&patient()))
        .await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{problem}");
    Ok(())
}

#[tokio::test]
async fn without_a_state_store_test_cases_answer_409() -> Result<(), Box<dyn Error>> {
    let surface = Surface::new(None, None).await?;
    let (status, problem) = surface
        .send(http::Method::GET, "/operator/test-cases", None)
        .await?;
    assert_eq!(StatusCode::CONFLICT, status, "{problem}");
    let (status, problem) = surface
        .send(
            http::Method::POST,
            "/operator/test-cases",
            Some(&written("birth date in month 13", &json!({}))),
        )
        .await?;
    assert_eq!(StatusCode::CONFLICT, status, "{problem}");
    Ok(())
}

#[tokio::test]
async fn a_test_case_is_saved_listed_run_and_removed_in_the_record() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::store().await? else {
        return Ok(());
    };
    let surface = Surface::new(Some(core()?), Some(&store)).await?;
    let (status, outcome) = surface
        .send(
            http::Method::POST,
            &format!("/operator/validate?profile={PATIENT}"),
            Some(&patient()),
        )
        .await?;
    assert_eq!(StatusCode::OK, status);

    let (status, problem) = surface
        .send(
            http::Method::POST,
            "/operator/test-cases",
            Some(&written("", &outcome)),
        )
        .await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{problem}");

    let (status, saved) = surface
        .send(
            http::Method::POST,
            "/operator/test-cases",
            Some(&written("birth date in month 13", &outcome)),
        )
        .await?;
    assert_eq!(StatusCode::CREATED, status, "{saved}");
    let id = saved["id"].as_str().ok_or("an id")?.to_owned();

    let (status, listed) = surface
        .send(http::Method::GET, "/operator/test-cases", None)
        .await?;
    assert_eq!(StatusCode::OK, status);
    assert_eq!(id, listed["cases"][0]["id"], "{listed}");
    assert_eq!("validate", listed["cases"][0]["direction"], "{listed}");

    let (status, one) = surface
        .send(
            http::Method::GET,
            &format!("/operator/test-cases/{id}"),
            None,
        )
        .await?;
    assert_eq!(StatusCode::OK, status);
    assert_eq!(patient(), one["sample"], "{one}");

    let (status, run) = surface
        .send(
            http::Method::POST,
            &format!("/operator/test-cases/{id}/run"),
            None,
        )
        .await?;
    assert_eq!(StatusCode::OK, status, "{run}");
    assert_eq!(json!(true), run["matches"], "{run}");

    let (status, _gone) = surface
        .send(
            http::Method::DELETE,
            &format!("/operator/test-cases/{id}"),
            None,
        )
        .await?;
    assert_eq!(StatusCode::NO_CONTENT, status);
    let (status, _missing) = surface
        .send(
            http::Method::GET,
            &format!("/operator/test-cases/{id}"),
            None,
        )
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, status);
    let (status, _again) = surface
        .send(
            http::Method::DELETE,
            &format!("/operator/test-cases/{id}"),
            None,
        )
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, status);

    let (status, record) = surface
        .send(http::Method::GET, "/operator/audit", None)
        .await?;
    assert_eq!(StatusCode::OK, status);
    let actions: Vec<&str> = record["actions"]
        .as_array()
        .ok_or("an action array")?
        .iter()
        .filter_map(|action| action["action"].as_str())
        .collect();
    assert_eq!(
        vec!["remove-test-case", "save-test-case"],
        actions,
        "{record}"
    );
    Ok(())
}

#[tokio::test]
async fn a_case_whose_output_differs_does_not_match() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::store().await? else {
        return Ok(());
    };
    let surface = Surface::new(Some(core()?), Some(&store)).await?;
    let (status, saved) = surface
        .send(
            http::Method::POST,
            "/operator/test-cases",
            Some(&written(
                "a patient expected to pass",
                &json!({ "resourceType": "OperationOutcome", "issue": [] }),
            )),
        )
        .await?;
    assert_eq!(StatusCode::CREATED, status, "{saved}");
    let id = saved["id"].as_str().ok_or("an id")?;
    let (status, run) = surface
        .send(
            http::Method::POST,
            &format!("/operator/test-cases/{id}/run"),
            None,
        )
        .await?;
    assert_eq!(StatusCode::OK, status, "{run}");
    assert_eq!(json!(false), run["matches"], "{run}");
    assert_eq!("OperationOutcome", run["output"]["resourceType"], "{run}");
    Ok(())
}
