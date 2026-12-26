// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `Patient/[id]/$summary` over codes the record keeps under the name of a
//! code system: the address the terminology server registers for the name
//! (<https://hl7.org/fhir/R4/namingsystem.html#search>), and the name itself
//! where it registers none (no specification governs that case: our own
//! design).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::terminology::Operation;
use eehrxf::terminology::TerminologyError;
use eehrxf::terminology::TerminologyServer;
use ferrobridge_testkit::fixtures::PATIENT_SUMMARY_PRODUCTS;
use ferrobridge_testkit::stubs::terminology;
use http::StatusCode;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::UID;
use super::composition;
use super::get;
use super::harness;
use super::mount_record;
use super::mount_terminology;
use super::of_kind;
use super::section;
use super::summary_app;
use crate::facade::call;
use crate::facade::summary_designation::seam;

/// The name the record gives its product codes.
const NAME: &str = "SITE-PRODUCTS";

/// The synthetic patient summary, its product codes kept under [`NAME`].
fn named() -> Result<serde_json::Value, Box<dyn Error>> {
    let text = composition()?
        .to_string()
        .replace(PATIENT_SUMMARY_PRODUCTS, NAME);
    Ok(serde_json::from_str(&text)?)
}

/// Mounts the registry of code systems, answering `answer`.
async fn mount_registry(term: &MockServer, answer: ResponseTemplate) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/r4/NamingSystem"))
        .and(matchers::query_param("kind", "codesystem"))
        .respond_with(answer)
        .mount(term)
        .await;
}

/// The systems of the medicine's codings in the summary `body`.
fn medicine_systems(body: &serde_json::Value) -> Vec<String> {
    of_kind(body, "MedicationStatement")
        .into_iter()
        .flat_map(|statement| {
            statement["medicationCodeableConcept"]["coding"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter_map(|coding| coding["system"].as_str().map(str::to_owned))
        .collect()
}

/// The summary of [`named`] with the registry answering `answer`, or none
/// where the HL7 packages are not fetched.
async fn summary(answer: ResponseTemplate) -> Result<Option<serde_json::Value>, Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = harness(&term).await? else {
        return Ok(None);
    };
    mount_terminology(&term).await;
    mount_registry(&term, answer).await;
    mount_record(&harness.cdr, &[named()?]).await;
    let (status, body) = call(
        summary_app(&harness.facade),
        get(&format!("/fhir/Patient/{UID}/$summary"))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok(Some(body))
}

#[tokio::test]
async fn a_name_the_server_registers_goes_out_as_its_address() -> Result<(), Box<dyn Error>> {
    let registered = terminology::code_system_names(&[(NAME, PATIENT_SUMMARY_PRODUCTS)]);
    let Some(body) = summary(registered).await? else {
        return Ok(());
    };
    let systems = medicine_systems(&body);
    assert!(
        systems.iter().any(|held| held == PATIENT_SUMMARY_PRODUCTS),
        "{systems:?}"
    );
    assert!(!systems.iter().any(|held| held == NAME), "{systems:?}");
    Ok(())
}

#[tokio::test]
async fn a_name_nobody_registers_stays_and_is_named_in_the_narrative() -> Result<(), Box<dyn Error>>
{
    let Some(body) = summary(terminology::code_system_names(&[])).await? else {
        return Ok(());
    };
    let systems = medicine_systems(&body);
    assert!(systems.iter().any(|held| held == NAME), "{systems:?}");
    let medications = section(&body, "10160-0").ok_or("the medication summary")?;
    let narrative = medications["text"]["div"].as_str().ok_or("a narrative")?;
    assert!(
        narrative.contains(NAME) && narrative.contains("no known address"),
        "{narrative}"
    );
    Ok(())
}

#[tokio::test]
async fn a_server_that_keeps_no_registry_registers_no_name() -> Result<(), Box<dyn Error>> {
    // NOTE: FHIR R4 http.html, create: 404 says "resource type not supported".
    let server = MockServer::start().await;
    mount_registry(&server, ResponseTemplate::new(404)).await;
    let found = seam(&server)?.systems_named(NAME).await?;
    assert_eq!(Vec::<String>::new(), found);
    Ok(())
}

#[tokio::test]
async fn a_registry_that_fails_is_a_refusal_and_never_no_name() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_registry(&server, ResponseTemplate::new(503)).await;
    let refused = seam(&server)?.systems_named(NAME).await;
    assert!(
        matches!(
            refused,
            Err(TerminologyError::Status {
                operation: Operation::Registry,
                status: StatusCode::SERVICE_UNAVAILABLE,
            })
        ),
        "{refused:?}"
    );
    Ok(())
}
