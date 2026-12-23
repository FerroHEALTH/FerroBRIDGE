// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The operator action record on the operator API.
//!
//! `GET /operator/audit` answers the record newest first, a page at a time
//! with the count of the selection and the actors and actions it holds,
//! filtered by a date range, an actor and an action; `GET
//! /operator/audit.csv` answers the same selection as CSV, every action of
//! it from the newest. `POST /operator/audit/sign-in` is how the
//! console reports an operator's sign-in, recorded under the subject of the
//! operator's own token, which also keeps the operator, with the roles of
//! that token, in the list `GET /operator/operators` answers. Every route
//! answers `404` on a bridge without a state store. No specification
//! governs the operator surface: our own design.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::Query;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use ferrobridge_operator_api::audit::Entry;
use ferrohealth_smart::resource::Access;
use futures_util::{StreamExt as _, stream};
use http::{StatusCode, header};
use serde::{Deserialize, Deserializer};

use super::guard::audited;
use super::journal::{CSV_HEADER, Filter, Journal, MOST, csv};
use super::lane::Lane;
use super::refused::Refused;
use super::save::subject_of;
use crate::problem::Kind;

/// The rows a page holds when the query names no `limit`.
const PAGE: u32 = 50;

/// Returns the record's routes over `journal`, when the bridge keeps one,
/// guarded by `smart`'s operator scope.
pub fn routes(journal: Option<Arc<Journal>>, smart: &crate::smart::Smart) -> Router {
    Router::new()
        .route("/operator/audit", get(page))
        .route("/operator/audit.csv", get(export))
        .route("/operator/audit/sign-in", post(sign_in))
        .route("/operator/operators", get(operators))
        .with_state(journal)
        .route_layer(crate::operator::guard::layer(smart))
}

/// The query of `GET /operator/audit` and `GET /operator/audit.csv`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Asked {
    /// The first instant, RFC 3339, inclusive.
    #[serde(deserialize_with = "instant")]
    from: Option<jiff::Timestamp>,
    /// The last instant, RFC 3339, exclusive.
    #[serde(deserialize_with = "instant")]
    to: Option<jiff::Timestamp>,
    /// The subject of the operator's token.
    actor: Option<String>,
    /// The action.
    action: Option<String>,
    /// How many actions the page skips.
    offset: u32,
    /// How many actions the page holds.
    limit: Option<u32>,
}

/// Reads an RFC 3339 instant.
fn instant<'de, D: Deserializer<'de>>(reader: D) -> Result<Option<jiff::Timestamp>, D::Error> {
    let text = String::deserialize(reader)?;
    text.parse().map(Some).map_err(serde::de::Error::custom)
}

impl Asked {
    /// Returns the filter of the query, `unnamed` rows when it names no
    /// `limit` and at most [`MOST`].
    fn filter(self, unnamed: u32) -> Filter {
        Filter {
            from: self.from,
            to: self.to,
            actor: self.actor,
            action: self.action,
            offset: self.offset,
            limit: self.limit.unwrap_or(unnamed).clamp(1, MOST),
        }
    }
}

/// `GET /operator/audit`: a page of the record, newest first.
async fn page(
    Lane(journal): Lane<Journal>,
    Query(asked): Query<Asked>,
) -> Result<Response, Refused> {
    let page = journal
        .read(&asked.filter(PAGE))
        .await
        .map_err(|error| unreadable(&error))?;
    Ok(axum::Json(page).into_response())
}

/// `GET /operator/audit.csv`: the whole selection as CSV, newest first, sent
/// a batch at a time. The first batch is read before the answer starts, so a
/// record that cannot be read is a problem; one that fails later breaks the
/// answer off, which the reader sees as a failed transfer and never as the end
/// of the file.
async fn export(
    Lane(journal): Lane<Journal>,
    Query(asked): Query<Asked>,
) -> Result<Response, Refused> {
    let filter = Filter {
        offset: 0,
        limit: MOST,
        ..asked.filter(MOST)
    };
    let first = journal
        .batch(&filter, None)
        .await
        .map_err(|error| unreadable(&error))?;
    let head = stream::once(std::future::ready(Ok(format!(
        "{CSV_HEADER}{}",
        csv(&first)
    ))));
    let rest = stream::try_unfold(last(&first), move |before| {
        let (journal, filter) = (Arc::clone(&journal), filter.clone());
        async move {
            let Some(before) = before else {
                return Ok(None);
            };
            let batch = journal
                .batch(&filter, Some(before))
                .await
                .inspect_err(|error| {
                    tracing::warn!(reason = %crate::indicators::reason(error), "an export of the operator action record broke off");
                })?;
            Ok::<_, sqlx::Error>(Some((csv(&batch), last(&batch))))
        }
    });
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"operator-actions.csv\"",
            ),
        ],
        Body::from_stream(head.chain(rest)),
    )
        .into_response())
}

/// Returns the id the batch after `batch` starts below, `None` after an empty
/// one, which ends the selection.
fn last(batch: &[Entry]) -> Option<u64> {
    batch.last().map(|action| action.id)
}

/// `POST /operator/audit/sign-in`: records the console's sign-in of the
/// operator whose token the request carries, and keeps the operator with
/// the token's roles.
async fn sign_in(Lane(journal): Lane<Journal>, access: Access) -> Response {
    if let Some(caller) = access.caller()
        && let Err(error) = journal.seen(caller).await
    {
        return unreadable(&error).into_response();
    }
    audited!(subject_of(&access), "sign-in", StatusCode::NO_CONTENT).await;
    StatusCode::NO_CONTENT.into_response()
}

/// `GET /operator/operators`: each operator who signed in, the most recent
/// first, with the roles of the token they signed in with.
async fn operators(Lane(journal): Lane<Journal>) -> Result<Response, Refused> {
    let operators = journal
        .operators()
        .await
        .map_err(|error| unreadable(&error))?;
    Ok(axum::Json(operators).into_response())
}

/// Returns the refusal of a record that could not be read, its cause logged.
fn unreadable(error: &sqlx::Error) -> Refused {
    tracing::warn!(reason = %crate::indicators::reason(error), "the operator action record could not be read");
    Refused::Problem(
        Kind::AuditUnavailable,
        "the operator action record could not be read",
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::extract::Query;
    use axum::response::IntoResponse as _;
    use http::StatusCode;

    use super::{Asked, Journal, Lane, Refused, export, page};
    use crate::problem::{BASE, Kind};

    /// Asserts that `refused` is the record's `audit-unavailable` problem.
    fn is_audit_unavailable(refused: Result<axum::response::Response, Refused>) {
        let Err(refused) = refused else {
            panic!("a record no store answers is refused");
        };
        assert!(
            matches!(refused, Refused::Problem(Kind::AuditUnavailable, _)),
            "{refused:?}"
        );
        assert_eq!(
            StatusCode::SERVICE_UNAVAILABLE,
            refused.into_response().status()
        );
    }

    #[tokio::test]
    async fn a_record_no_store_answers_is_audit_unavailable_on_the_page_and_the_csv() {
        let journal = Arc::new(Journal::unreachable());
        is_audit_unavailable(page(Lane(Arc::clone(&journal)), Query(Asked::default())).await);
        is_audit_unavailable(export(Lane(journal), Query(Asked::default())).await);
        assert_eq!(
            format!("{BASE}audit-unavailable"),
            Kind::AuditUnavailable.problem_type().uri()
        );
    }
}
