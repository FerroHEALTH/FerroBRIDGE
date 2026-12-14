// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The keyset paging of the ETL's queries over a stub that holds its rows
//! and deletes one during the read: each page after the first starts after
//! the last row read, so a deletion before that row moves no row out of the
//! read (ITS-REST 1.1.0 `query-codegen.openapi.yaml`, `fetch`; QUERY AQL
//! 1.1.0 §3.8.1). No specification governs the keyset: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use super::support;
use ferrobridge_server::aql::{CheckedQuery, Query};
use ferrobridge_server::cdr::query::{KeysetError, PageSize};
use futures_util::StreamExt;
use openehr_its::rest::generated::query::AdhocQueryExecute;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Mutex;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// A composition query ordered by the version uid alone.
const BY_UID: &str = "SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, \
    c AS composition FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
    ORDER BY v/uid/value";

/// A composition query ordered by the commit time, then the version uid.
const BY_COMMIT: &str = "SELECT e/ehr_id/value AS ehr_id, v/uid/value AS version_uid, \
    c AS composition, v/commit_audit/time_committed/value AS committed \
    FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
    ORDER BY v/commit_audit/time_committed/value, v/uid/value";

/// A CDR stub holding rows ordered by their version uid, which answers the
/// first page from the start, deletes the first row it answered, and answers
/// a later page either past its `keyset_0` boundary or from its `offset`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
struct Deleting {
    /// The version uids the stub holds, in order.
    held: Mutex<Vec<&'static str>>,
    /// The bodies of the requests it answered, in order.
    seen: Mutex<Vec<Value>>,
}

impl Respond for Deleting {
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let fetch = body
            .get("fetch")
            .and_then(Value::as_u64)
            .and_then(|fetch| usize::try_from(fetch).ok())
            .unwrap_or(usize::MAX);
        let mut held = self.held.lock().expect("the stub lock");
        let after = body
            .pointer("/query_parameters/keyset_0")
            .and_then(Value::as_str);
        let offset = body
            .get("offset")
            .and_then(Value::as_u64)
            .and_then(|offset| usize::try_from(offset).ok())
            .unwrap_or_default();
        let answered: Vec<&str> = held
            .iter()
            .filter(|uid| after.is_none_or(|after| **uid > after))
            .skip(offset)
            .take(fetch)
            .copied()
            .collect();
        let mut seen = self.seen.lock().expect("the stub lock");
        if seen.is_empty() && !held.is_empty() {
            held.remove(0);
        }
        seen.push(body);
        let rows: Vec<Value> = answered
            .iter()
            .map(|uid| json!(["ehr-1", uid, {"_type": "COMPOSITION"}]))
            .collect();
        ResponseTemplate::new(200).set_body_json(json!({ "rows": rows }))
    }
}

/// Returns the request the runner starts `query` with.
fn first(query: &CheckedQuery) -> AdhocQueryExecute {
    AdhocQueryExecute {
        q: query.text().to_owned(),
        offset: None,
        fetch: None,
        query_parameters: None,
        additional_properties: BTreeMap::new(),
    }
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_row_deleted_before_the_boundary_moves_no_row_out_of_the_read()
-> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    let stub = std::sync::Arc::new(Deleting {
        held: Mutex::new(vec!["uid-1", "uid-2", "uid-3", "uid-4", "uid-5"]),
        seen: Mutex::new(Vec::new()),
    });
    Mock::given(method("POST"))
        .and(path("/v1/query/aql"))
        .respond_with(SharedDeleting(std::sync::Arc::clone(&stub)))
        .mount(&server)
        .await;
    let client = support::client(&server)?;
    let query = CheckedQuery::new(Query::Compositions, BY_UID)?;

    let rows: Vec<Result<Vec<Value>, KeysetError>> = client
        .query_aql_keyset_rows(first(&query), query.keyset(), PageSize::new(2)?)
        .collect()
        .await;
    let uids = rows
        .into_iter()
        .map(|row| {
            Ok(row?
                .get(1)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned())
        })
        .collect::<Result<Vec<String>, KeysetError>>()?;
    assert_eq!(vec!["uid-1", "uid-2", "uid-3", "uid-4", "uid-5"], uids);

    let seen = stub.seen.lock().expect("the stub lock").clone();
    assert_eq!(3, seen.len(), "two full pages and a short one");
    let second = seen.get(1).ok_or("a second page")?;
    assert_eq!(
        Some(&json!("uid-2")),
        second.pointer("/query_parameters/keyset_0")
    );
    assert_eq!(
        Some(&query.keyset().text),
        second
            .get("q")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .as_ref()
    );
    assert_eq!(None, second.get("offset"), "a later page names no offset");
    Ok(())
}

/// The shared handle a mock answers through, so the case reads what the stub
/// saw.
struct SharedDeleting(std::sync::Arc<Deleting>);

impl Respond for SharedDeleting {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        self.0.respond(request)
    }
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_query_parameters_of_the_run_are_bound_on_every_page() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    let stub = std::sync::Arc::new(Deleting {
        held: Mutex::new(vec!["uid-1", "uid-2", "uid-3"]),
        seen: Mutex::new(Vec::new()),
    });
    Mock::given(method("POST"))
        .and(path("/v1/query/aql"))
        .respond_with(SharedDeleting(std::sync::Arc::clone(&stub)))
        .mount(&server)
        .await;
    let client = support::client(&server)?;
    let query = CheckedQuery::new(Query::Compositions, BY_UID)?;
    let mut request = first(&query);
    request.query_parameters = Some(BTreeMap::from([(
        String::from("since"),
        json!("2026-10-01T00:00:00Z"),
    )]));

    let rows: Vec<Result<Vec<Value>, KeysetError>> = client
        .query_aql_keyset_rows(request, query.keyset(), PageSize::new(1)?)
        .collect()
        .await;
    assert_eq!(3, rows.len());
    for body in stub.seen.lock().expect("the stub lock").iter() {
        assert_eq!(
            Some(&json!("2026-10-01T00:00:00Z")),
            body.pointer("/query_parameters/since"),
            "{body}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_row_with_no_value_in_an_order_key_ends_the_read_naming_the_key_and_the_version()
-> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/query/aql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "rows": [
                ["ehr-1", "uid-1", {}, "2026-10-01T08:00:00Z"],
                ["ehr-1", "uid-2", {}, null],
            ]
        })))
        .mount(&server)
        .await;
    let client = support::client(&server)?;
    let query = CheckedQuery::new(Query::Compositions, BY_COMMIT)?;

    let rows: Vec<Result<Vec<Value>, KeysetError>> = client
        .query_aql_keyset_rows(first(&query), query.keyset(), PageSize::new(5)?)
        .collect()
        .await;
    assert_eq!(1, rows.len(), "the page is refused whole");
    match rows.into_iter().next().ok_or("one item")? {
        Err(KeysetError::Unpageable { key, uid, found }) => {
            assert_eq!("committed", key);
            assert_eq!("uid-2", uid);
            assert_eq!("no value", found);
        }
        other => return Err(format!("expected an unpageable row, got {other:?}").into()),
    }
    Ok(())
}
