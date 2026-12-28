// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The search interaction over a `wiremock` CDR: the declared parameters,
//! the AQL they write, the searchset Bundle, and every refusal.

mod annex_x;
mod another;
mod chain;
mod correlation;
mod created;
mod drafts;
mod entries;
mod entry_update;
mod included;
mod laboratory_ids;
mod load;
mod no_form;
mod not_given;
mod paging;
mod parameters;
pub(super) mod party;
mod record;
mod reference_identifier;
mod sectioned;
mod shipped_laboratory;
mod two_roots;
mod unknown_pseudonym;
mod update_beside;
mod wire;

use axum::body::Body;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store;
use http::Request;
use http::StatusCode;
use std::error::Error;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::EHR_ID;
use super::Harness;
use super::call;

/// The path of the AQL endpoint (`query-codegen.openapi.yaml`,
/// `query_execute_adhoc_query_body`).
const AQL: &str = "/query/aql";

/// The subject every case binds to [`EHR_ID`], as a literal reference.
const SUBJECT: &str = "Patient/p-1";

/// The pseudonym [`SUBJECT`] names, the person the identity map keys.
const PSEUDONYM: &str = "p-1";

/// A second version container, for a second composition.
const OTHER_CONTAINER: &str = "a1d0c6e8-0000-4000-8000-0000000000b2";

/// Returns a harness that answers search with the default page sizes, its
/// subject bound to [`EHR_ID`].
async fn searching() -> Harness {
    searching_with(Limits::default()).await
}

/// Returns a harness that answers search with `limits`, its subject bound to
/// [`EHR_ID`].
async fn searching_with(limits: Limits) -> Harness {
    let harness = super::search_harness(limits).await;
    let person = PersonId::new("http://example.org/fhir", PSEUDONYM).expect("a legal person key");
    harness
        .store
        .record_ehr(&person, &EhrId::new(EHR_ID).expect("a legal ehr_id"))
        .await
        .expect("the subject records");
    harness
}

/// Returns one result row: the EHR, the version and the composition.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn row(version: &str, composition: &serde_json::Value) -> serde_json::Value {
    serde_json::json!([EHR_ID, version, composition])
}

/// Returns one result row of a query that takes the drafts in, the lifecycle
/// state of the version after the composition.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn stated_row(
    version: &str,
    composition: &serde_json::Value,
    state: &str,
) -> serde_json::Value {
    serde_json::json!([EHR_ID, version, composition, state])
}

/// Returns one result row of a query binding one node: the EHR, the
/// version, the composition and the node that matched.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn node_row(
    version: &str,
    composition: &serde_json::Value,
    node: &serde_json::Value,
) -> serde_json::Value {
    serde_json::json!([EHR_ID, version, composition, node])
}

/// The archetype of the diagnosis entry the fixture context maps.
const DIAGNOSIS: &str = "openEHR-EHR-EVALUATION.problem_diagnosis.v1";

/// Returns the first diagnosis entry of `composition`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn diagnosis(composition: &serde_json::Value) -> serde_json::Value {
    composition["content"]
        .as_array()
        .and_then(|content| {
            content
                .iter()
                .find(|item| item["archetype_node_id"].as_str() == Some(DIAGNOSIS))
        })
        .cloned()
        .expect("the composition holds a diagnosis")
}

/// Returns the ITS-REST result set carrying `rows`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn result_set(rows: &[serde_json::Value]) -> serde_json::Value {
    serde_json::json!({
        "q": "synthetic",
        "columns": [
            { "name": "ehr_id", "path": "/ehr_id/value" },
            { "name": "version_uid", "path": "/uid/value" },
            { "name": "composition", "path": "" }
        ],
        "rows": rows
    })
}

/// Whether a request body is a count query.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn is_count(request: &wiremock::Request) -> bool {
    serde_json::from_slice::<serde_json::Value>(&request.body)
        .ok()
        .and_then(|body| body["q"].as_str().map(|text| text.contains("COUNT(")))
        .unwrap_or(false)
}

/// Answers every row query with those of `rows` it can answer ([`rows_mock`]);
/// the query of the drafts has its own answer.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn mount_rows(cdr: &MockServer, rows: &[serde_json::Value]) {
    rows_mock(rows).mount(cdr).await;
}

/// Returns the answer of every row query with those of `rows` whose composition
/// holds each archetype the query's `FROM` names, unmounted: a CDR answers no
/// other (QUERY AQL 1.1.0 §3.13.2.2). A row that holds no composition stays, and
/// the stub evaluates no `WHERE`. A query that asks for the state of each version
/// gets that of a [`stated_row`], and `complete` for any other row.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn rows_mock(rows: &[serde_json::Value]) -> Mock {
    let rows = rows.to_vec();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(|request: &wiremock::Request| !is_count(request))
        .respond_with(move |request: &wiremock::Request| rows_answered(&rows, request))
}

/// Returns the answer a CDR that holds `rows` gives to the row query `request`, as
/// [`rows_mock`] says.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn rows_answered(rows: &[serde_json::Value], request: &wiremock::Request) -> ResponseTemplate {
    let asked = archetypes_asked(request);
    let stated = String::from_utf8_lossy(&request.body).contains(" AS version_state");
    let answered: Vec<serde_json::Value> = rows
        .iter()
        .filter(|row| {
            asked.iter().all(|archetype| {
                row[2]["_type"] != "COMPOSITION" || !contained(&row[2], archetype).is_empty()
            })
        })
        .map(|row| {
            if stated {
                let state = row[3].as_str().unwrap_or(super::stub::COMPLETE);
                serde_json::json!([row[0], row[1], row[2], state])
            } else {
                row.clone()
            }
        })
        .collect();
    ResponseTemplate::new(200).set_body_json(result_set(&answered))
}

/// Returns the archetypes the `FROM` of the query of `request` names.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn archetypes_asked(request: &wiremock::Request) -> Vec<String> {
    let text = serde_json::from_slice::<serde_json::Value>(&request.body)
        .ok()
        .and_then(|body| body["q"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let from = text.split_once(" FROM ").map_or("", |(_, rest)| rest);
    let from = from.split_once(" WHERE ").map_or(from, |(from, _)| from);
    from.split('[')
        .skip(1)
        .filter_map(|rest| rest.split_once(']'))
        .map(|(predicate, _)| predicate)
        .filter(|predicate| predicate.starts_with("openEHR-"))
        .map(str::to_owned)
        .collect()
}

/// Answers every count query over `compositions` as a CDR evaluates it.
///
/// A count that binds the entry as `x[<archetype>]` counts every node of that
/// archetype each composition contains, at any depth, as AQL `CONTAINS` finds
/// it (QUERY AQL §3.13.2.2), and of an entry those the condition on its
/// subject admits, with how many of them name an `external_ref`; any other
/// count counts the compositions. The stub evaluates no other `WHERE`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn mount_count(cdr: &MockServer, compositions: &[serde_json::Value]) {
    let compositions = compositions.to_vec();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(is_count)
        .respond_with(move |request: &wiremock::Request| {
            let text = serde_json::from_slice::<serde_json::Value>(&request.body)
                .ok()
                .and_then(|body| body["q"].as_str().map(str::to_owned))
                .unwrap_or_default();
            let entry = text
                .split_once(" x[")
                .and_then(|(_, rest)| rest.split_once(']'))
                .map(|(archetype, _)| archetype.to_owned());
            let (count, referenced) = match entry {
                Some(archetype) => {
                    let nodes: Vec<&serde_json::Value> = compositions
                        .iter()
                        .flat_map(|composition| contained(composition, &archetype))
                        .filter(|node| admitted(&node["subject"]))
                        .collect();
                    let referenced = nodes
                        .iter()
                        .filter(|node| node["subject"]["external_ref"].is_object());
                    (nodes.len(), referenced.count())
                }
                None => (compositions.len(), 0),
            };
            ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "q": "synthetic",
                "columns": [{ "name": "total" }, { "name": "referenced" }],
                "rows": [[count, referenced]]
            }))
        })
        .mount(cdr)
        .await;
}

/// Whether the count's condition on `ENTRY.subject` admits `subject`: the
/// relationship "self", or no relationship, name or identifier.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn admitted(subject: &serde_json::Value) -> bool {
    match &subject["relationship"] {
        serde_json::Value::Null => subject["name"].is_null() && subject["identifiers"].is_null(),
        relationship => relationship["defining_code"]["code_string"] == "0",
    }
}

/// Returns the nodes of `archetype` `value` is or holds, at any depth.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn contained<'v>(value: &'v serde_json::Value, archetype: &str) -> Vec<&'v serde_json::Value> {
    // NOTE: an ADL 2 template's data names the archetype with its full version,
    // `<id>.v2.0.0`, which the major version `<id>.v2` a query names identifies.
    let own = value["archetype_node_id"]
        .as_str()
        .and_then(|id| id.strip_prefix(archetype))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
    let mut found: Vec<&serde_json::Value> = own.then_some(value).into_iter().collect();
    match value {
        serde_json::Value::Object(members) => {
            found.extend(
                members
                    .values()
                    .flat_map(|child| contained(child, archetype)),
            );
        }
        serde_json::Value::Array(items) => {
            found.extend(items.iter().flat_map(|child| contained(child, archetype)));
        }
        _ => {}
    }
    found
}

/// Returns the AQL text of every count query among `sent`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn counts(sent: &[serde_json::Value]) -> Vec<&str> {
    sent.iter()
        .filter_map(|query| query["q"].as_str())
        .filter(|text| text.contains("COUNT("))
        .collect()
}

/// Returns how many AQL requests the CDR received, the queries of the drafts
/// among them.
async fn asked(harness: &Harness) -> usize {
    harness.received("POST", AQL).await
}

/// Returns the body of every AQL request the CDR received, in order, but the
/// queries of the drafts.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn queries(harness: &Harness) -> Vec<serde_json::Value> {
    harness
        .cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.url.path() == AQL)
        .filter(|request| !super::stub::asks_for_drafts(request))
        .filter_map(|request| serde_json::from_slice(&request.body).ok())
        .collect()
}

/// Sends `GET /fhir/{path_and_query}` and returns the status and the body.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn get(
    harness: &Harness,
    path_and_query: &str,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    call(
        harness.app(),
        Request::get(format!("/fhir/{path_and_query}")).body(Body::empty())?,
    )
    .await
}

/// Returns the values the query of `body` binds.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn bound(body: &serde_json::Value) -> Vec<String> {
    body["query_parameters"]
        .as_object()
        .map_or_default(|parameters| {
            parameters
                .values()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
}

/// Asserts that `text` parses as AQL and is the canonical print of what it
/// parses to, so the query the facade sent is one AST printed whole.
fn assert_canonical(text: &str) -> Result<(), Box<dyn Error>> {
    let parsed = openehr_query::parser::parse_str(text)?;
    let printed = openehr_query::printer::to_aql(&parsed, None);
    assert_eq!(text, printed, "the query is not its AST's canonical print");
    assert_eq!(
        parsed,
        openehr_query::parser::parse_str(&printed)?,
        "the printed query does not parse back to its AST"
    );
    Ok(())
}

/// Returns the `url` of the link of `body` whose relation is `relation`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn link<'a>(body: &'a serde_json::Value, relation: &str) -> Option<&'a str> {
    body["link"]
        .as_array()?
        .iter()
        .find(|entry| entry["relation"].as_str() == Some(relation))
        .and_then(|entry| entry["url"].as_str())
}

/// Returns the entries of `body` whose `search.mode` is `match`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn matches(body: &serde_json::Value) -> Vec<&serde_json::Value> {
    body["entry"].as_array().map_or_default(|entries| {
        entries
            .iter()
            .filter(|entry| entry["search"]["mode"].as_str() == Some("match"))
            .collect()
    })
}
