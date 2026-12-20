// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR server: the facade's traffic, its capability and its security.
//!
//! `GET /connections/fhir` reads the facade's traffic
//! (`GET /operator/facade`) and its capability (`GET /fhir/metadata`),
//! `GET /connections/fhir/capability` the capability with the mappings
//! that serve each type, and `GET /connections/fhir/security` the SMART
//! scopes of today's requests (`GET /operator/facade/security`). Each page
//! also shows the facade's keys of the running configuration. A bridge that
//! mounts no facade draws each page with no facade.

use ferrobridge_operator_api::capability::Capability;
use ferrobridge_operator_api::configuration::Configuration;
use ferrobridge_operator_api::facade::{Facade, Security};
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::{AccessToken, Bridge};
use crate::http::handlers::refused;
use crate::views::connections::Facts;
use crate::views::fhir::{SECTIONS, reduced};
use crate::views::operator::OperatorToken;

/// The facade's traffic, its capability and the facade's configuration
/// keys, which the overview and the capability tab both draw; `None` for
/// the facade and its capability on a bridge that mounts no facade.
///
/// # Errors
/// Fails with the status of a refused read.
async fn facade_read(
    bridge: &Bridge,
    token: &AccessToken,
) -> laravel::Result<(Option<Facade>, Option<Capability>, Facts)> {
    let (facade, statement, configuration) = tokio::try_join!(
        bridge.read_kept::<Facade>(token, &["operator", "facade"], &[]),
        bridge.capability_statement(token),
        bridge.read::<Configuration>(token, &["operator", "configuration"], &[]),
    )
    .map_err(|error| refused(&error))?;
    Ok((
        facade,
        statement.as_ref().map(reduced),
        Facts::of(configuration, &SECTIONS),
    ))
}

/// `GET /connections/fhir`: the facade's traffic today and its resource
/// types.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn overview(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let (facade, capability, facts) = facade_read(&bridge, &token).await?;
    Ok(inertia::render(
        "Fhir/Overview",
        props! { facade => facade, capability => capability, facts => facts },
    )
    .into_response())
}

/// `GET /connections/fhir/capability`: what the facade declares, with the
/// mappings that serve each resource type.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn capability(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let (facade, capability, facts) = facade_read(&bridge, &token).await?;
    let served = facade.map(|facade| facade.resources);
    Ok(inertia::render(
        "Fhir/Capability",
        props! { capability => capability, served => served, facts => facts },
    )
    .into_response())
}

/// `GET /connections/fhir/security`: the issuers, the transport and
/// today's requests by SMART scope.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn security(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let (security, configuration) = tokio::try_join!(
        bridge.read_kept::<Security>(&token, &["operator", "facade", "security"], &[]),
        bridge.read::<Configuration>(&token, &["operator", "configuration"], &[]),
    )
    .map_err(|error| refused(&error))?;
    let facts = Facts::of(configuration, &SECTIONS);
    Ok(inertia::render(
        "Fhir/Security",
        props! { security => security, facts => facts },
    )
    .into_response())
}
