// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A program whose shipped template the CDR does not serve yet: a request
//! that needs it is answered `503` with `transient`, which says the same
//! request may be repeated (FHIR R4 `http.html` §3.1.0.4 and the `issue-type`
//! value set), and nothing reaches the record.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::facade::programs;
use ferrobridge_server::mappings::shipped::Library;
use ferrobridge_server::mappings::shipped::holds::Fault;
use ferrobridge_server::mappings::shipped::holds::Holds;
use http::Method;
use http::StatusCode;

use super::FIXTURES;
use super::app_over;
use super::call;
use super::client;
use super::condition;
use super::first_issue;
use super::harness;
use super::post_condition;

#[tokio::test]
async fn a_write_that_needs_a_held_template_may_be_repeated_and_stores_nothing()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let set = programs::read_set(std::path::Path::new(FIXTURES))?;
    let sets = std::slice::from_ref(&set);
    let templates =
        programs::fetch_templates(sets, &client(&harness.cdr), &Library::default()).await?;
    let holds = Arc::new(Holds::default());
    for template in templates.keys() {
        assert!(holds.hold(template, Fault::Missing, String::from("the CDR lacks it")));
        assert!(
            !holds.hold(template, Fault::Missing, String::from("the CDR lacks it")),
            "the same finding is no news"
        );
    }
    let held = programs::compile_sets(sets, &templates)?.with_holds(Arc::clone(&holds));
    harness
        .facade
        .replace(held, ferrobridge_server::facade::search::Catalog::default());

    let (status, body) = call(app_over(&harness.facade), post_condition(&condition())).await?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, status, "{body}");
    assert_eq!(Some("transient"), first_issue(&body)["code"].as_str());
    let written = harness.cdr.received_requests().await.unwrap_or_default();
    assert!(
        written
            .iter()
            .all(|request| request.method.as_str() == Method::GET.as_str()),
        "nothing is written"
    );
    Ok(())
}
