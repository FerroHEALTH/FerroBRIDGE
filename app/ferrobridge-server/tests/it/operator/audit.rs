// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator action record on the operator API: every change is kept
//! with its actor, the read and the CSV answer the filters and the paging,
//! and no row carries a request value or a token. The cases that need the
//! store run only when `FERROBRIDGE_E2E=1` admits the harness. No
//! specification governs the record: our own design.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferrobridge_server::check::Report;
use ferrobridge_server::operator::Operator;
use ferrobridge_server::operator::journal::MOST;
use ferrobridge_server::operator::snapshot::Snapshot;
use ferrobridge_server::settings::Register;
use ferrobridge_server::state::AppState;
use ferrohealth_health::registry::Registry;
use http::{Request, StatusCode, header};
use jsonwebtoken::Algorithm;
use tower::ServiceExt as _;

use super::{OPERATOR, bytes};
use crate::facade::auth::{Issuer, SigningKey, authority, bearing, ec_key, mint};

/// The operator API with its record and registers in `store`, when given.
struct Surface {
    /// The stub authorization server.
    issuer: Issuer,
    /// The signing key.
    key: SigningKey,
    /// The router under test.
    app: Router,
}

impl Surface {
    /// Builds the operator API, keeping its record in `store`.
    async fn new(store: Option<&ferrobridge_server::store::Store>) -> Result<Self, Box<dyn Error>> {
        let key = ec_key("k1", Algorithm::ES256);
        let issuer = Issuer::start(&[&key]).await;
        let operator = Operator::new(
            Vec::new(),
            Snapshot::new(Report::default(), BTreeMap::new()),
        );
        let state = AppState::with_health(Registry::default())
            .with_auth(authority(issuer.settings()).await)
            .with_operator(Arc::new(operator));
        let state = match store {
            Some(store) => state.with_registers(store).with_journal(store),
            None => state,
        };
        let app = ferrobridge_server::router(Arc::new(state), &crate::support::settings());
        Ok(Self { issuer, key, app })
    }

    /// Sends `request` under an operator token and returns the token too.
    async fn send(
        &self,
        request: Request<Body>,
    ) -> Result<(http::Response<Body>, String), Box<dyn Error>> {
        let token = mint(&self.key, &self.issuer.claims(OPERATOR));
        let response = self.app.clone().oneshot(bearing(request, &token)).await?;
        Ok((response, token))
    }

    /// Reads `uri` and returns its body as text, asserting a `200`.
    async fn read(&self, uri: &str) -> Result<String, Box<dyn Error>> {
        let (response, _token) = self.send(Request::get(uri).body(Body::empty())?).await?;
        assert_eq!(StatusCode::OK, response.status(), "{uri}");
        Ok(String::from_utf8(bytes(response).await?)?)
    }
}

#[tokio::test]
async fn without_a_state_store_the_record_answers_404() -> Result<(), Box<dyn Error>> {
    let surface = Surface::new(None).await?;
    for uri in [
        "/operator/audit",
        "/operator/audit.csv",
        "/operator/operators",
    ] {
        let (response, _token) = surface.send(Request::get(uri).body(Body::empty())?).await?;
        assert_eq!(StatusCode::NOT_FOUND, response.status(), "{uri}");
    }
    let (response, _token) = surface
        .send(Request::post("/operator/audit/sign-in").body(Body::empty())?)
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, response.status());
    Ok(())
}

/// Asserts that a page of one reads the newest action, the next one its
/// predecessor, and that every page counts the whole selection.
#[expect(
    clippy::disallowed_types,
    reason = "the test's wire assertions are JSON"
)]
async fn the_read_pages_by_offset(surface: &Surface) -> Result<(), Box<dyn Error>> {
    let first: serde_json::Value =
        serde_json::from_str(&surface.read("/operator/audit?limit=1").await?)?;
    assert_eq!(
        1,
        first["actions"].as_array().map_or(0, Vec::len),
        "{first}"
    );
    assert_eq!("register", first["actions"][0]["action"], "{first}");
    assert_eq!(2, first["total"], "the total counts every page: {first}");
    let second: serde_json::Value =
        serde_json::from_str(&surface.read("/operator/audit?limit=1&offset=1").await?)?;
    assert_eq!(
        1,
        second["actions"].as_array().map_or(0, Vec::len),
        "{second}"
    );
    assert_eq!("sign-in", second["actions"][0]["action"], "{second}");
    let past: serde_json::Value =
        serde_json::from_str(&surface.read("/operator/audit?limit=1&offset=2").await?)?;
    assert_eq!(0, past["actions"].as_array().map_or(1, Vec::len), "{past}");
    assert_eq!(2, past["total"], "{past}");
    Ok(())
}

/// Asserts that each filter selects its actions and counts them, and that a
/// facet leaves its own filter out.
#[expect(
    clippy::disallowed_types,
    reason = "the test's wire assertions are JSON"
)]
async fn the_read_filters_and_names_its_facets(surface: &Surface) -> Result<(), Box<dyn Error>> {
    let signed: serde_json::Value =
        serde_json::from_str(&surface.read("/operator/audit?action=sign-in").await?)?;
    assert_eq!(
        1,
        signed["actions"].as_array().map_or(0, Vec::len),
        "{signed}"
    );
    assert_eq!(1, signed["total"], "{signed}");
    assert_eq!(
        serde_json::json!(["register", "sign-in"]),
        signed["action_names"],
        "the action facet leaves its own filter out: {signed}"
    );
    assert_eq!(
        serde_json::json!(["synthetic-client-sub"]),
        signed["actors"],
        "{signed}"
    );
    let nobody: serde_json::Value = serde_json::from_str(
        &surface
            .read("/operator/audit?actor=another-operator")
            .await?,
    )?;
    assert_eq!(
        0,
        nobody["actions"].as_array().map_or(1, Vec::len),
        "{nobody}"
    );
    assert_eq!(0, nobody["total"], "{nobody}");
    assert_eq!(
        serde_json::json!(["synthetic-client-sub"]),
        nobody["actors"],
        "the actor facet leaves its own filter out: {nobody}"
    );
    assert_eq!(serde_json::json!([]), nobody["action_names"], "{nobody}");
    let later: serde_json::Value = serde_json::from_str(
        &surface
            .read("/operator/audit?from=2999-01-01T00:00:00Z")
            .await?,
    )?;
    assert_eq!(
        0,
        later["actions"].as_array().map_or(1, Vec::len),
        "{later}"
    );
    assert_eq!(0, later["total"], "{later}");
    assert_eq!(serde_json::json!([]), later["actors"], "{later}");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn every_change_is_kept_with_its_actor_and_the_read_filters_and_pages()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::store().await? else {
        return Ok(());
    };
    let surface = Surface::new(Some(&store)).await?;
    let (signed_in, token) = surface
        .send(Request::post("/operator/audit/sign-in").body(Body::empty())?)
        .await?;
    assert_eq!(StatusCode::NO_CONTENT, signed_in.status());
    let (written, _token) = surface
        .send(
            Request::put("/operator/registers/audit-categories")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::IF_MATCH, "\"0\"")
                .body(Body::from(
                    Register::AuditCategories.default_document().to_string(),
                ))?,
        )
        .await?;
    assert_eq!(StatusCode::OK, written.status());
    let all: serde_json::Value = serde_json::from_str(&surface.read("/operator/audit").await?)?;
    let actions = all["actions"].as_array().expect("the page lists actions");
    assert_eq!(2, actions.len(), "{all}");
    assert_eq!("register", actions[0]["action"], "newest first: {all}");
    assert_eq!("sign-in", actions[1]["action"], "{all}");
    for action in actions {
        assert_eq!("synthetic-client-sub", action["actor"], "{all}");
    }
    assert_eq!(
        "register=audit-categories replaces=0", actions[0]["object"],
        "{all}"
    );
    assert_eq!(2, all["total"], "{all}");
    assert_eq!(
        serde_json::json!(["synthetic-client-sub"]),
        all["actors"],
        "{all}"
    );
    assert_eq!(
        serde_json::json!(["register", "sign-in"]),
        all["action_names"],
        "{all}"
    );
    the_read_pages_by_offset(&surface).await?;
    the_read_filters_and_names_its_facets(&surface).await?;

    let from_the_start = surface.read("/operator/audit.csv?offset=1").await?;
    assert_eq!(
        3,
        from_the_start.lines().count(),
        "the CSV answers the selection from its newest action: {from_the_start}"
    );

    let csv = surface.read("/operator/audit.csv?action=register").await?;
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(2, lines.len(), "{csv}");
    assert_eq!("at,actor,action,object,reason,status", lines[0]);
    assert!(
        lines[1].contains("\"synthetic-client-sub\",\"register\""),
        "{csv}"
    );
    let text = format!("{all}{csv}");
    assert!(!text.contains(&token), "the record carries the token");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_sign_in_keeps_the_operator_with_the_roles_of_the_token() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::store().await? else {
        return Ok(());
    };
    let surface = Surface::new(Some(&store)).await?;
    let empty: serde_json::Value =
        serde_json::from_str(&surface.read("/operator/operators").await?)?;
    assert_eq!(serde_json::json!({"operators": []}), empty);
    for _ in 0..2 {
        let (response, _token) = surface
            .send(Request::post("/operator/audit/sign-in").body(Body::empty())?)
            .await?;
        assert_eq!(StatusCode::NO_CONTENT, response.status());
    }
    let listed: serde_json::Value =
        serde_json::from_str(&surface.read("/operator/operators").await?)?;
    let operators = listed["operators"].as_array().ok_or("a list")?;
    assert_eq!(1, operators.len(), "one row per operator: {listed}");
    assert_eq!("synthetic-client-sub", operators[0]["subject"]);
    assert!(operators[0]["roles"].is_array(), "{listed}");
    assert!(operators[0]["last_sign_in"].is_string(), "{listed}");
    Ok(())
}

#[tokio::test]
async fn the_csv_holds_every_action_past_one_read() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::store().await? else {
        return Ok(());
    };
    let surface = Surface::new(Some(&store)).await?;
    sqlx::query(
        "INSERT INTO operator_action (actor, action, object, status) \
         SELECT 'synthetic-client-sub', 'reload', 'number=' || number, 200 \
         FROM generate_series(1, $1) AS number",
    )
    .bind(i64::from(MOST) + 1)
    .execute(store.pool())
    .await?;
    let csv = surface.read("/operator/audit.csv").await?;
    let objects: std::collections::BTreeSet<&str> = csv
        .lines()
        .skip(1)
        .filter_map(|line| line.split(',').nth(3))
        .collect();
    let every = usize::try_from(MOST)? + 1;
    assert_eq!(every + 1, csv.lines().count(), "a header and every action");
    assert_eq!(every, objects.len(), "each action once");
    Ok(())
}
