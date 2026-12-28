// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A deletion the outbound lane's endpoint answers with a `5xx` (#3399).
//!
//! R4 names `405` and `409` for a refused deletion
//! (<https://hl7.org/fhir/R4/http.html#delete>); a server whose database
//! refuses it may answer a `500`. The rest of the event then arrives, and the
//! deletion is told, while an endpoint that is down leaves the whole event to
//! be read again. The delivery record lives in the state store, so the cases
//! run only when `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;

use ferrobridge_server::change_feed::follow::Consumer;
use ferrobridge_server::retry::Failure;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::CONTAINER;
use super::EHR_ID;
use super::VERSION_ONE;
use super::create_one;
use super::harness;
use super::outbound::{Lane, bundles, chain, event, lane, requests};
use super::stub::mount_read;

/// The resource the endpoint is asked to delete.
const COPY: &str = "Condition/second-copy";

/// Records that the composition was last delivered as `references`.
async fn delivered(lane: &Lane, references: &[&str]) -> Result<(), Box<dyn Error>> {
    sqlx::query(
        "INSERT INTO outbound_delivered (versioned_object_id, ehr_id, refs) VALUES ($1, $2, $3)",
    )
    .bind(CONTAINER)
    .bind(EHR_ID)
    .bind(
        references
            .iter()
            .map(|one| (*one).to_owned())
            .collect::<Vec<_>>(),
    )
    .execute(lane.term.pool())
    .await?;
    Ok(())
}

/// Answers every Bundle that names `reference` with `status`.
async fn refuse(lane: &Lane, reference: &str, status: u16) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/fhir"))
        .and(matchers::body_string_contains(reference))
        .respond_with(ResponseTemplate::new(status))
        .with_priority(1)
        .mount(&lane.endpoint)
        .await;
}

/// Answers a read of `reference` with `status`.
async fn reads(lane: &Lane, reference: &str, status: u16) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!("/fhir/{reference}")))
        .respond_with(ResponseTemplate::new(status))
        .mount(&lane.endpoint)
        .await;
}

/// Returns the entries of each Bundle the endpoint received, a call the client
/// tried again counted once.
async fn sent(lane: &Lane) -> Vec<Vec<(String, String)>> {
    let mut sent: Vec<_> = bundles(&lane.endpoint).await.iter().map(requests).collect();
    sent.dedup();
    sent
}

/// Returns a lane whose event deletes the composition, last delivered as
/// `references`, `None` unless `FERROBRIDGE_E2E=1` admits the harness.
async fn deleted(status: u16, references: &[&str]) -> Result<Option<Lane>, Box<dyn Error>> {
    let harness = harness().await;
    create_one(&harness).await?;
    let Some(lane) = lane(harness, status).await? else {
        return Ok(None);
    };
    delivered(&lane, references).await?;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(ResponseTemplate::new(204))
        .with_priority(1)
        .mount(&lane.harness.cdr)
        .await;
    super::stub::version_mock(
        "version",
        (VERSION_ONE, "523", super::stub::COMMITTED),
        None,
    )
    .with_priority(1)
    .mount(&lane.harness.cdr)
    .await;
    Ok(Some(lane))
}

#[tokio::test]
async fn a_corrected_value_arrives_when_the_deletion_beside_it_gets_a_500()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 200).await? else {
        return Ok(());
    };
    let stands = format!("Condition/{id}");
    delivered(&lane, &[&stands, COPY]).await?;
    refuse(&lane, COPY, 500).await;

    let error = lane
        .outbound
        .process(&event(1, "249", false)?)
        .await
        .expect_err("a copy that stays is told");
    assert_eq!(
        Failure::Poisoned,
        error.failure(),
        "it counts toward parking, so the lane goes on: {error}"
    );
    let told = chain(&error);
    assert!(told.contains(COPY), "it names the copy that stays: {told}");
    let put = (String::from("PUT"), stands.clone());
    let delete = (String::from("DELETE"), COPY.to_owned());
    assert_eq!(
        vec![vec![put.clone(), delete.clone()], vec![put], vec![delete]],
        sent(&lane).await
    );
    lane.commit().await?;
    assert_eq!(
        vec![stands, COPY.to_owned()],
        lane.recorded().await?,
        "the next version tries the deletion again"
    );
    Ok(())
}

#[tokio::test]
async fn a_deletion_alone_that_gets_a_500_is_told_when_the_endpoint_answers_a_read()
-> Result<(), Box<dyn Error>> {
    let Some(lane) = deleted(200, &[COPY]).await? else {
        return Ok(());
    };
    refuse(&lane, COPY, 500).await;
    reads(&lane, COPY, 200).await;
    let error = lane
        .outbound
        .process(&event(2, "523", false)?)
        .await
        .expect_err("a copy that stays is told");
    assert_eq!(Failure::Poisoned, error.failure(), "{error}");
    let told = chain(&error);
    assert!(told.contains(COPY), "it names the copy that stays: {told}");
    lane.commit().await?;
    assert_eq!(vec![COPY.to_owned()], lane.recorded().await?);
    Ok(())
}

#[tokio::test]
async fn a_deletion_alone_waits_for_an_endpoint_that_is_down() -> Result<(), Box<dyn Error>> {
    let Some(lane) = deleted(503, &[COPY]).await? else {
        return Ok(());
    };
    reads(&lane, COPY, 503).await;
    let error = lane
        .outbound
        .process(&event(2, "523", false)?)
        .await
        .expect_err("a 503 does not finish the event");
    assert_eq!(
        Failure::Transient,
        error.failure(),
        "it is read again and never counted: {error}"
    );
    Ok(())
}

#[tokio::test]
async fn a_deletion_alone_waits_for_an_endpoint_that_reads_and_cannot_write()
-> Result<(), Box<dyn Error>> {
    // RFC 9110 15.6.3 to 15.6.5: a gateway failure, or a server that is "currently unable".
    for status in [502, 503, 504] {
        let Some(lane) = deleted(status, &[COPY]).await? else {
            return Ok(());
        };
        reads(&lane, COPY, 200).await;
        let error = lane
            .outbound
            .process(&event(2, "523", false)?)
            .await
            .expect_err("the deletion is not done");
        assert_eq!(
            Failure::Transient,
            error.failure(),
            "a {status} is read again and never counted: {error}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_failed_deletion_of_a_resource_that_is_gone_is_done() -> Result<(), Box<dyn Error>> {
    let Some(lane) = deleted(200, &[COPY]).await? else {
        return Ok(());
    };
    refuse(&lane, COPY, 500).await;
    reads(&lane, COPY, 410).await;
    lane.outbound.process(&event(2, "523", false)?).await?;
    lane.commit().await?;
    assert!(lane.recorded().await?.is_empty(), "nothing stays there");
    Ok(())
}

#[tokio::test]
async fn a_correction_with_a_deletion_waits_for_an_endpoint_that_is_down()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let Some(lane) = lane(harness, 503).await? else {
        return Ok(());
    };
    let stands = format!("Condition/{id}");
    delivered(&lane, &[&stands, COPY]).await?;
    let error = lane
        .outbound
        .process(&event(1, "249", false)?)
        .await
        .expect_err("a 503 does not finish the event");
    assert_eq!(Failure::Transient, error.failure(), "{error}");
    let put = (String::from("PUT"), stands);
    let delete = (String::from("DELETE"), COPY.to_owned());
    assert_eq!(
        vec![vec![put.clone(), delete], vec![put]],
        sent(&lane).await,
        "no deletion is asked for on its own"
    );
    Ok(())
}
