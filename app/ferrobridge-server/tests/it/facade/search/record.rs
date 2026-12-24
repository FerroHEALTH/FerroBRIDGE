// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A search by patient over a record the bridge never met: the CDR is asked
//! for the EHR of the subject (ITS-REST 1.1.0, `ehr_get_by_subject`), and a
//! CDR that does not answer is never an empty searchset (no specification
//! governs the lookup: our own design).

use std::error::Error;

use ferrobridge_server::facade::search::Limits;
use http::StatusCode;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::super::EHR_ID;
use super::super::VERSION_ONE;
use super::super::ehr_body;
use super::super::search_harness;
use super::bound;
use super::get;
use super::matches;
use super::mount_rows;
use super::queries;
use super::row;

/// The subject no write of the bridge ever named.
const STRANGER: &str = "p-unmet";

/// Mounts `answer` as the CDR's answer to the lookup of [`STRANGER`]'s EHR.
async fn mount_lookup(cdr: &MockServer, answer: ResponseTemplate) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .and(matchers::query_param("subject_id", STRANGER))
        .and(matchers::query_param(
            "subject_namespace",
            "http://example.org/fhir",
        ))
        .respond_with(answer)
        .mount(cdr)
        .await;
}

#[tokio::test]
async fn a_search_finds_the_ehr_the_cdr_holds_and_the_bridge_never_met()
-> Result<(), Box<dyn Error>> {
    let harness = search_harness(Limits::default()).await;
    mount_lookup(
        &harness.cdr,
        ResponseTemplate::new(200).set_body_string(ehr_body()),
    )
    .await;
    let composition = harness.composition();
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    for query in [
        "Condition?patient=p-unmet",
        "Condition?subject=Patient/p-unmet",
    ] {
        let (status, body) = get(&harness, query).await?;
        assert_eq!(StatusCode::OK, status, "{query}: {body}");
        assert_eq!(1, matches(&body).len(), "{query}: {body}");
    }
    for query in queries(&harness).await {
        assert!(bound(&query).contains(&String::from(EHR_ID)), "{query}");
    }
    let written = harness
        .cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.url.path() == "/ehr" && request.method.as_str() != "GET")
        .count();
    assert_eq!(0, written, "a search creates no EHR");
    Ok(())
}

/// A CDR that answers no lookup, and one that refuses the bridge's own
/// credential, are failures of the deployment.
#[tokio::test]
async fn a_cdr_that_does_not_answer_is_never_an_empty_searchset() -> Result<(), Box<dyn Error>> {
    for answered in [503, 403] {
        let harness = search_harness(Limits::default()).await;
        mount_lookup(&harness.cdr, ResponseTemplate::new(answered)).await;
        let (status, body) = get(&harness, "Condition?patient=p-unmet").await?;
        assert!(status.is_server_error(), "{answered}: {status}: {body}");
        assert_eq!(body["resourceType"], "OperationOutcome", "{body}");
    }
    Ok(())
}
