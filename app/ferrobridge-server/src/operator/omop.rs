// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOP CDM on the operator API: its tables, their rows and their rows
//! at concept 0, the newest ETL run's rows, and the vocabulary loaded.
//!
//! `GET /operator/omop`, `GET /operator/omop/tables` and
//! `GET /operator/omop/vocabulary` read the CDM's catalogue over the run
//! history's connection ([`crate::etl::history::Store`]) at each request.
//! Each answers `404` on a bridge with no `[cdm]` and `503` when the CDM or
//! its run history cannot be read. No specification governs the operator surface: our own
//! design.

use std::sync::Arc;

use axum::Router;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use ferrobridge_operator_api::etl::Run;
use ferrobridge_operator_api::omop::{LastRun, LoadedVocabulary, Omop, Table, Tables, Vocabulary};
use omop_cdm::catalogue::Catalogue;

use super::etl::history_unavailable;
use super::lane::Lane;
use super::refused::Refused;
use crate::etl::history::Store;
use crate::problem::Kind;

/// The refusal of a CDM that cannot be read.
const UNREADABLE: Refused = Refused::Problem(
    Kind::RunHistoryUnavailable,
    "the OMOP CDM could not be read; its connection check says why",
);

/// Returns the OMOP routes over the run history `cdm`, when the bridge
/// writes a CDM.
pub(super) fn routes(cdm: Option<Arc<Store>>) -> Router {
    Router::new()
        .route("/operator/omop", get(overview))
        .route("/operator/omop/tables", get(tables))
        .route("/operator/omop/vocabulary", get(vocabulary))
        .with_state(cdm)
}

/// Reads the catalogue of `cdm`, and the newest finished run when `with_run` asks.
async fn read(store: &Store, with_run: bool) -> Result<(Catalogue, Option<Run>), Refused> {
    let catalogue = store.catalogue().await.map_err(|error| {
        tracing::warn!(reason = %crate::indicators::reason(&error), "the OMOP CDM catalogue could not be read");
        UNREADABLE
    })?;
    let newest = if with_run {
        match store.newest_finished().await {
            Ok(newest) => newest,
            Err(error) => return Err(history_unavailable(&error)),
        }
    } else {
        None
    };
    Ok((catalogue, newest))
}

/// `GET /operator/omop`: the CDM's totals, the newest run and the release.
async fn overview(Lane(store): Lane<Store>) -> Result<Response, Refused> {
    let (catalogue, newest) = read(&store, true).await?;
    let rows = |pick: fn(&omop_cdm::catalogue::TableRows) -> u64| {
        catalogue
            .tables
            .values()
            .fold(0_u64, |sum, table| sum.saturating_add(pick(table)))
    };
    Ok(axum::Json(Omop {
        at: jiff::Timestamp::now().to_string(),
        schema: store.schema().to_string(),
        server_version: catalogue.server_version.clone(),
        rows: rows(|table| table.rows),
        persons: catalogue.tables.get("person").map_or(0, |table| table.rows),
        concept_zero: rows(|table| table.concept_zero.unwrap_or(0)),
        tables_with_rows: u64::try_from(
            catalogue
                .tables
                .values()
                .filter(|table| table.rows > 0)
                .count(),
        )
        .unwrap_or(u64::MAX),
        last_run: newest.and_then(|run| {
            Some(LastRun {
                rows: run
                    .rows
                    .values()
                    .fold(0_u64, |sum, rows| sum.saturating_add(*rows)),
                id: run.id,
                finished: run.course.finished?,
            })
        }),
        release: catalogue.release.clone(),
        concepts: concepts(&catalogue),
    })
    .into_response())
}

/// `GET /operator/omop/tables`: every table of the CDM schema.
async fn tables(Lane(store): Lane<Store>) -> Result<Response, Refused> {
    let (catalogue, newest) = read(&store, true).await?;
    let tables = catalogue
        .tables
        .iter()
        .map(|(name, rows)| Table {
            name: (*name).to_owned(),
            rows: rows.rows,
            last_run: newest
                .as_ref()
                .map(|run| run.rows.get(*name).copied().unwrap_or(0)),
            concept_column: omop_cdm::meta::table(name)
                .and_then(omop_cdm::catalogue::concept_column)
                .map(str::to_owned),
            concept_zero: rows.concept_zero,
        })
        .collect();
    Ok(axum::Json(Tables {
        at: jiff::Timestamp::now().to_string(),
        tables,
    })
    .into_response())
}

/// `GET /operator/omop/vocabulary`: the release and each vocabulary loaded.
async fn vocabulary(Lane(store): Lane<Store>) -> Result<Response, Refused> {
    let (catalogue, _) = read(&store, false).await?;
    Ok(axum::Json(Vocabulary {
        at: jiff::Timestamp::now().to_string(),
        release: catalogue.release.clone(),
        concepts: concepts(&catalogue),
        vocabularies: catalogue
            .vocabularies
            .into_iter()
            .map(|loaded| LoadedVocabulary {
                id: loaded.id,
                version: loaded.version,
                concepts: loaded.concepts,
            })
            .collect(),
    })
    .into_response())
}

/// Returns the concepts of every vocabulary of `catalogue` together.
fn concepts(catalogue: &Catalogue) -> u64 {
    catalogue
        .vocabularies
        .iter()
        .fold(0_u64, |sum, loaded| sum.saturating_add(loaded.concepts))
}
