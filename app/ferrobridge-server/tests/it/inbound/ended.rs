// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A registration that states the last day of its number, when the patient index names nobody
//! under it (#3873).
//!
//! No specification governs this: our own design. Every person and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::inbound::apply::{Resolve, Resolved, Step};
use ferrobridge_server::inbound::event::Change;
use ferrobridge_server::inbound::worker::{Came, Failed, Handler as _};
use ferrobridge_server::retry::Failure;
use ferrobridge_server::sources::Source;
use ferrobridge_server::sources::document::Tenant;
use serde_json::{Value, json};
use wiremock::{Mock, ResponseTemplate, matchers};

use super::apply::{LOCAL, Upstreams, item, source};
use crate::support::PIX_PATH;

/// The number every registration comes under.
const NUMBER: &str = "local-0001";

/// Another number of the same patient.
const OTHER: &str = "SYN-OTHER-1";

/// A last day that is over whenever the case runs.
const OVER: &str = "2025-12-31";

/// A source holding the patient with these identifiers.
#[derive(Debug)]
struct Numbered(Value);

impl Resolve for Numbered {
    fn patient<'a>(&'a self, _: &'a Source, _: &'a Tenant, _: &'a str) -> Step<'a, Resolved> {
        let patient = json!({"resourceType": "Patient", "identifier": self.0,
            "name": [{"family": "Synthetic", "given": ["Sam"]}], "birthDate": "1980-01-01"});
        let patient = serde_json::from_value(patient).expect("a legal Patient");
        Box::pin(std::future::ready(Ok(Resolved::Patient(patient))))
    }
}

/// Returns [`NUMBER`] with `period`.
fn numbered(period: &Value) -> Value {
    json!({"system": LOCAL, "value": NUMBER, "period": period})
}

/// Returns the answer `status` with an issue of `code`.
fn refusal(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_json(json!({
        "resourceType": "OperationOutcome",
        "issue": [{"severity": "error", "code": code}]
    }))
}

/// Applies a registration with `identifiers` at an index that answers a question about [`NUMBER`]
/// with `answer`, and returns how it went and how many EHRs were made.
async fn applied(
    identifiers: Value,
    answer: ResponseTemplate,
) -> Result<(Result<Came, Failed>, usize), Box<dyn Error>> {
    let upstreams = Upstreams::start().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .and(matchers::body_string_contains(NUMBER))
        .respond_with(answer)
        .with_priority(1)
        .mount(&upstreams.cdr)
        .await;
    let handler = upstreams.handler(Arc::new(Numbered(identifiers)));
    let came = handler
        .apply(&source(), &item(NUMBER, Change::Upsert))
        .await;
    assert_eq!(1, upstreams.fed().await?.len(), "the index has it first");
    Ok((came, upstreams.count("POST", "/ehr").await))
}

#[tokio::test]
async fn a_number_that_is_over_and_names_nobody_is_applied_without_an_ehr()
-> Result<(), Box<dyn Error>> {
    let ended = json!([numbered(&json!({"start": "2010-01-01", "end": OVER}))]);
    let (came, ehrs) = applied(ended, refusal(404, "not-found")).await?;
    assert!(matches!(came, Ok(Came::Applied)), "{came:?}");
    assert_eq!(0, ehrs);
    Ok(())
}

#[tokio::test]
async fn a_number_that_is_not_over_and_names_nobody_parks() -> Result<(), Box<dyn Error>> {
    for (what, identifiers) in [
        ("no period", json!([{"system": LOCAL, "value": NUMBER}])),
        ("no number at all", json!([])),
        (
            "no last day",
            json!([numbered(&json!({"start": "2010-01-01"}))]),
        ),
        (
            "a last day to come",
            json!([numbered(&json!({"end": "2999-12-31"}))]),
        ),
        (
            "a period that is over and one that is open",
            json!([
                numbered(&json!({"end": OVER})),
                numbered(&json!({"start": "2026-01-01"}))
            ]),
        ),
        (
            "another number that is over",
            json!([{"system": LOCAL, "value": OTHER, "period": {"end": OVER}}]),
        ),
    ] {
        let (came, ehrs) = applied(identifiers, refusal(404, "not-found")).await?;
        let failed = came.expect_err(what);
        assert_eq!("pseudonym-refused", failed.reason, "{what}");
        assert_eq!(Failure::Poisoned, failed.failure, "{what}");
        assert_eq!(0, ehrs, "{what}");
    }
    Ok(())
}

#[tokio::test]
async fn another_refusal_of_a_number_that_is_over_still_fails() -> Result<(), Box<dyn Error>> {
    for (status, failure) in [(403, Failure::Poisoned), (503, Failure::Transient)] {
        let ended = json!([numbered(&json!({"end": OVER}))]);
        let (came, ehrs) = applied(ended, refusal(status, "processing")).await?;
        let failed = came.expect_err("the index did not say that nobody has it");
        assert_eq!("pseudonym-refused", failed.reason, "{status}");
        assert_eq!(failure, failed.failure, "{status}");
        assert_eq!(0, ehrs, "{status}");
    }
    Ok(())
}

#[tokio::test]
async fn a_patient_with_another_number_still_gets_their_ehr() -> Result<(), Box<dyn Error>> {
    let both = json!([
        numbered(&json!({"end": OVER})),
        {"system": LOCAL, "value": OTHER}
    ]);
    let (came, ehrs) = applied(both, refusal(404, "not-found")).await?;
    assert!(matches!(came, Ok(Came::Applied)), "{came:?}");
    assert_eq!(1, ehrs, "under the number the index names them by");
    Ok(())
}

#[tokio::test]
async fn an_index_that_names_the_patient_after_the_last_day_is_followed()
-> Result<(), Box<dyn Error>> {
    let upstreams = Upstreams::start().await;
    let ended = json!([numbered(&json!({"end": OVER}))]);
    let handler = upstreams.handler(Arc::new(Numbered(ended)));
    let came = handler
        .apply(&source(), &item(NUMBER, Change::Upsert))
        .await;
    assert!(matches!(came, Ok(Came::Applied)), "{came:?}");
    assert_eq!(1, upstreams.count("POST", "/ehr").await);
    Ok(())
}
