// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR facade's traffic on the operator API: its requests per hour,
//! its latency, its refusals and the resource types its mappings serve, and
//! the SMART scopes its requests came under.
//!
//! `GET /operator/facade` and `GET /operator/facade/security` read the
//! facade's request record ([`crate::facade::requests`]); both answer `404`
//! on a bridge that mounts no facade. No specification governs the operator
//! surface: our own design.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use ferrobridge_operator_api::facade::ServedType;

use super::refused::Refused;
use crate::facade::Facade;
use crate::facade::requests::Requests;
use crate::problem::Kind;

/// The refusal on a bridge that mounts no facade.
const NO_FACADE: Refused = Refused::Problem(Kind::NotFound, "this bridge mounts no FHIR facade");

/// The facade and its request record, when the bridge mounts one.
type Mounted = Option<(Arc<Facade>, Arc<Requests>)>;

/// Returns the facade routes over `mounted`, guarded by `smart`'s operator
/// scope.
pub fn routes(mounted: Mounted, smart: &crate::smart::Smart) -> Router {
    Router::new()
        .route("/operator/facade", get(traffic))
        .route("/operator/facade/security", get(security))
        .with_state(mounted)
        .route_layer(crate::operator::guard::layer(smart))
}

/// `GET /operator/facade`: today's requests, the last 24 hours, the latency,
/// the refusals and the types the mappings serve.
async fn traffic(State(mounted): State<Mounted>) -> Result<Response, Refused> {
    let (facade, requests) = mounted.ok_or(NO_FACADE)?;
    let mut served: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for loaded in facade.programs().loaded() {
        served
            .entry(String::from(loaded.program().resource().as_str()))
            .or_default()
            .push(String::from(loaded.program().context().as_str()));
    }
    let resources = served
        .into_iter()
        .map(|(r#type, mut mappings)| {
            mappings.sort();
            ServedType { r#type, mappings }
        })
        .collect();
    Ok(axum::Json(requests.facade(&jiff::Timestamp::now(), resources)).into_response())
}

/// `GET /operator/facade/security`: today's requests by SMART scope.
async fn security(State(mounted): State<Mounted>) -> Result<Response, Refused> {
    let (_, requests) = mounted.ok_or(NO_FACADE)?;
    Ok(axum::Json(requests.security(&jiff::Timestamp::now())).into_response())
}
