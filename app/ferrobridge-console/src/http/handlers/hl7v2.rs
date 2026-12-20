// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face: today's messages by type, the listener and the concept
//! maps.
//!
//! `GET /connections/hl7v2` reads today's messages (`GET /operator/hl7v2`),
//! the concept maps (`GET /operator/hl7v2/concept-maps`), the listener's
//! connection with its last checks and the `[hl7v2]` keys of the running
//! configuration. A bridge that runs no face draws the page with none.

use ferrobridge_operator_api::configuration::Configuration;
use ferrobridge_operator_api::connections::ConnectionDetail;
use ferrobridge_operator_api::hl7v2::{ConceptMaps, Today};
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::http::handlers::refused;
use crate::views::connections::{Facts, without_details};
use crate::views::operator::OperatorToken;

/// The section of the running configuration that describes the face.
const HL7V2: &str = "hl7v2";

/// The readiness indicator that checks the listener.
const LISTENER: &str = "hl7v2-listener";

/// `GET /connections/hl7v2`: the listener's state, today's messages by
/// type, its settings and the concept maps the face runs.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let (today, maps, connection, configuration) = tokio::try_join!(
        bridge.read_kept::<Today>(&token, &["operator", "hl7v2"], &[]),
        bridge.read_kept::<ConceptMaps>(&token, &["operator", "hl7v2", "concept-maps"], &[]),
        bridge.read_kept::<ConnectionDetail>(&token, &["operator", "connections", LISTENER], &[]),
        bridge.read::<Configuration>(&token, &["operator", "configuration"], &[]),
    )
    .map_err(|error| refused(&error))?;
    let facts = Facts::of(configuration, &[HL7V2]);
    let connection = connection.map(without_details);
    Ok(inertia::render(
        "Hl7v2/Show",
        props! { today => today, maps => maps, connection => connection, facts => facts },
    )
    .into_response())
}
