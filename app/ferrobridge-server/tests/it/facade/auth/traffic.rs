// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facade's request record: each request under the FHIR base counts
//! once, a refusal under its status and issue code, and an admitted one
//! under each scope its token granted, while a refusal at the gate counts
//! with no caller.

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_operator_api::facade::{Refusal, Requests};
use ferrobridge_server::state::AppState;
use ferrohealth_health::registry::Registry;
use http::Request;
use http::StatusCode;
use jsonwebtoken::Algorithm;

use super::Issuer;
use super::authority;
use super::bearing;
use super::ec_key;
use super::get;
use super::mint;
use super::server_settings;
use crate::facade::VERSION_ONE;
use crate::facade::condition;
use crate::facade::harness;
use crate::facade::post_condition;
use crate::facade::raw;

use crate::facade::stub::mount_create;
use crate::facade::stub::mount_ehr;

/// Returns the state of a guarded facade after a create and a read it
/// admits (`201`, `404`), a create the gate refuses for its scope (`403`) and
/// a read with no token (`401`).
async fn four_requests() -> Result<Arc<AppState>, Box<dyn Error>> {
    let key = ec_key("k1", Algorithm::ES256);
    let issuer = Issuer::start(&[&key]).await;
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let state = Arc::new(
        AppState::with_health(Registry::default())
            .with_facade(Arc::clone(&harness.facade))
            .with_auth(authority(issuer.settings()).await),
    );
    let app = ferrobridge_server::router(Arc::clone(&state), &server_settings());
    // NOTE: a write names its composer, so the token names a practitioner
    // (Regulation (EU) 2025/327 Art 13(4)).
    let token = |scope: &str| {
        let mut claims = issuer.claims(scope);
        claims["fhirUser"] = serde_json::json!("Practitioner/pr-1");
        mint(&key, &claims)
    };
    let sent: [(Request<Body>, Option<String>, StatusCode); 4] = [
        (
            post_condition(&condition()),
            Some(token("system/Condition.c")),
            StatusCode::CREATED,
        ),
        (
            get("/fhir/Condition/never-written"),
            Some(token("system/Condition.r")),
            StatusCode::NOT_FOUND,
        ),
        (
            post_condition(&condition()),
            Some(token("system/Observation.c")),
            StatusCode::FORBIDDEN,
        ),
        (
            get("/fhir/Condition/never-written"),
            None,
            StatusCode::UNAUTHORIZED,
        ),
    ];
    for (request, token, status) in sent {
        let request = match token {
            Some(token) => bearing(request, &token),
            None => request,
        };
        assert_eq!(
            status,
            raw(app.clone(), request).await?.status(),
            "each request answers as its scope allows"
        );
    }
    Ok(state)
}

#[tokio::test]
async fn each_request_counts_under_its_status_and_code() -> Result<(), Box<dyn Error>> {
    let state = four_requests().await?;
    let now = jiff::Timestamp::now();
    let facade = state.facade_requests().facade(&now, Vec::new());
    assert_eq!(
        Requests {
            requests: 4,
            refused: 3
        },
        facade.today
    );
    let mut refusals = facade.refusals.clone();
    refusals.sort_by_key(|refusal| refusal.status);
    assert_eq!(
        vec![
            Refusal {
                status: 401,
                code: Some(String::from("login")),
                count: 1
            },
            Refusal {
                status: 403,
                code: Some(String::from("forbidden")),
                count: 1
            },
            Refusal {
                status: 404,
                code: Some(String::from("not-found")),
                count: 1
            },
        ],
        refusals
    );
    assert_eq!(
        (2, 2),
        facade.hours.iter().fold((0, 0), |(read, write), hour| (
            read + hour.read,
            write + hour.write
        )),
        "two reads and two creates"
    );
    Ok(())
}

#[tokio::test]
async fn an_admitted_request_counts_under_each_scope_and_a_refused_one_at_the_gate_under_none()
-> Result<(), Box<dyn Error>> {
    let state = four_requests().await?;
    let now = jiff::Timestamp::now();
    let security = state.facade_requests().security(&now);
    assert_eq!(
        vec![
            ("system/Condition.c", 1, 0, 1),
            ("system/Condition.r", 1, 1, 1)
        ],
        security
            .scopes
            .iter()
            .map(|scope| (
                scope.scope.as_str(),
                scope.requests,
                scope.refused,
                scope.clients
            ))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        Requests {
            requests: 2,
            refused: 2
        },
        security.uncredited,
        "the refusals at the gate name no caller"
    );
    Ok(())
}
