// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOP database: the CDM's counts, its tables and its vocabulary.
//!
//! `GET /connections/omop` reads the CDM's overview and tables
//! (`GET /operator/omop`, `GET /operator/omop/tables`), the database's
//! connection `cdm` with its last checks and the `[cdm]` keys of the
//! running configuration; `GET /connections/omop/tables` reads the tables
//! and `GET /connections/omop/vocabulary` the loaded vocabulary. A bridge
//! with no `[cdm]` draws each page with no CDM.

use ferrobridge_operator_api::configuration::{Configuration, Value};
use ferrobridge_operator_api::connections::ConnectionDetail;
use ferrobridge_operator_api::omop::{Omop, Tables, Vocabulary};
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::http::handlers::refused;
use crate::views::connections::{Facts, without_details};
use crate::views::operator::OperatorToken;

/// The section of the running configuration that describes the CDM, and
/// the readiness indicator that checks its database.
const CDM: &str = "cdm";

/// `GET /connections/omop`: whether the database answers, the CDM's rows,
/// persons and concept 0 share, its tables and its connection.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn overview(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let (omop, tables, connection, configuration) = tokio::try_join!(
        bridge.read_kept::<Omop>(&token, &["operator", "omop"], &[]),
        bridge.read_kept::<Tables>(&token, &["operator", "omop", "tables"], &[]),
        bridge.read_kept::<ConnectionDetail>(&token, &["operator", "connections", CDM], &[]),
        bridge.read::<Configuration>(&token, &["operator", "configuration"], &[]),
    )
    .map_err(|error| refused(&error))?;
    let facts = Facts::of(configuration, &[CDM]);
    let connection = connection.map(without_details);
    Ok(inertia::render(
        "Omop/Overview",
        props! { omop => omop, tables => tables, connection => connection, facts => facts },
    )
    .into_response())
}

/// `GET /connections/omop/tables`: every table of the CDM schema.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn tables(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let tables = bridge
        .read_kept::<Tables>(&token, &["operator", "omop", "tables"], &[])
        .await
        .map_err(|error| refused(&error))?;
    Ok(inertia::render("Omop/Tables", props! { tables => tables }).into_response())
}

/// `GET /connections/omop/vocabulary`: the loaded vocabulary and how to
/// load another, into the schema `[cdm] schema` names.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn vocabulary(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let (vocabulary, configuration) = tokio::try_join!(
        bridge.read_kept::<Vocabulary>(&token, &["operator", "omop", "vocabulary"], &[]),
        bridge.read::<Configuration>(&token, &["operator", "configuration"], &[]),
    )
    .map_err(|error| refused(&error))?;
    let schema = configuration
        .entry("cdm.schema")
        .and_then(|entry| match &entry.value {
            Value::String(schema) => Some(schema.clone()),
            _ => None,
        });
    Ok(inertia::render(
        "Omop/Vocabulary",
        props! { vocabulary => vocabulary, schema => schema },
    )
    .into_response())
}
