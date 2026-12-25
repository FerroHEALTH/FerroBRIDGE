// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person into whom the identity source merged another: a read covers the
//! EHR of each pseudonym (`PIXm` 3.1.0 §2:3.83.4.2.2.1, FHIR R4 link type
//! `replaces`), and a write goes to the current one alone. Every pseudonym and
//! number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::ehr;
use ferrobridge_server::identity::ehr::{EhrError, Policy};
use ferrobridge_server::identity::person::Person;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::identity::subject::Subject;
use ferrohealth_smart::resource::Access;
use http::{Request, StatusCode};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use super::summary::{UID, composition, mount_record, mount_terminology, summary_app};
use super::{EHR_ID, Harness, call, client, ehr_body, harness};
use crate::support::{PIX_PATH, PSEUDONYM, SOURCE_DOMAIN};

/// The pseudonym domain of the facade's settings.
const NAMESPACE: &str = "http://example.org/fhir";

/// The pseudonym the person has now, [`PSEUDONYM`] being the merged one's.
const CURRENT: &str = "synthetic-pseudonym-now";

/// The EHR kept under [`CURRENT`]; [`EHR_ID`] is kept under [`PSEUDONYM`].
const CURRENT_EHR: &str = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f22";

/// Mounts the identity source's answer after the merge: [`CURRENT`] in
/// `domain`, and [`PSEUDONYM`] as an old one.
async fn mount_merged(server: &MockServer, domain: &str) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(
                serde_json::json!({
                    "resourceType": "Parameters",
                    "parameter": [
                        {"name": "targetIdentifier", "valueIdentifier": {
                            "system": domain, "value": PSEUDONYM, "use": "old"
                        }},
                        {"name": "targetIdentifier", "valueIdentifier": {
                            "system": domain, "value": CURRENT
                        }}
                    ]
                })
                .to_string(),
                "application/fhir+json",
            ),
        )
        .with_priority(1)
        .mount(server)
        .await;
}

/// Mounts the CDR's `answer` to the question for the EHR of `pseudonym`.
async fn mount_ehr_of(cdr: &MockServer, pseudonym: &str, answer: ResponseTemplate) {
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .and(matchers::query_param("subject_id", pseudonym))
        .respond_with(answer)
        .with_priority(1)
        .mount(cdr)
        .await;
}

/// The CDR's answer of the EHR `id`.
fn held(id: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(ehr_body().replace(EHR_ID, id))
}

/// The person of [`CURRENT`], into whom the one of [`PSEUDONYM`] was merged.
fn person() -> Result<Person, Box<dyn Error>> {
    Ok(Person::new(
        PersonId::new(NAMESPACE, CURRENT)?,
        [PersonId::new(NAMESPACE, PSEUDONYM)?],
    ))
}

/// Returns the EHRs a read of the merged patient's number covers.
async fn read(harness: &Harness) -> Result<Vec<String>, Box<dyn Error>> {
    let client = harness.facade.client().clone();
    let patients = harness.facade.patients(&client, &Access::Open);
    let number = harness
        .facade
        .settings()
        .subject
        .identity()
        .source_domains()
        .source(Some(SOURCE_DOMAIN), "synthetic-number")?;
    let person = patients
        .look_up(Subject::Identified(number))
        .await
        .map_err(|refused| format!("the lookup was refused: {refused:?}"))?
        .ok_or("the person")?;
    assert_eq!(CURRENT, person.current().id());
    Ok(patients
        .ehrs(&person)
        .await
        .map_err(|refused| format!("the EHRs were refused: {refused:?}"))?
        .iter()
        .map(|ehr| ehr.as_str().to_owned())
        .collect())
}

#[tokio::test]
async fn a_read_covers_the_record_of_the_merged_person_too() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_merged(&harness.cdr, NAMESPACE).await;
    mount_ehr_of(&harness.cdr, CURRENT, held(CURRENT_EHR)).await;
    mount_ehr_of(&harness.cdr, PSEUDONYM, held(EHR_ID)).await;
    assert_eq!(vec![CURRENT_EHR, EHR_ID], read(&harness).await?);
    Ok(())
}

#[tokio::test]
async fn a_read_finds_the_one_record_kept_under_the_merged_number() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_merged(&harness.cdr, NAMESPACE).await;
    mount_ehr_of(&harness.cdr, CURRENT, ResponseTemplate::new(404)).await;
    mount_ehr_of(&harness.cdr, PSEUDONYM, held(EHR_ID)).await;
    assert_eq!(vec![EHR_ID], read(&harness).await?);
    Ok(())
}

#[tokio::test]
async fn a_write_goes_to_the_record_of_the_current_pseudonym() -> Result<(), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    mount_ehr_of(&cdr, CURRENT, held(CURRENT_EHR)).await;
    mount_ehr_of(&cdr, PSEUDONYM, held(EHR_ID)).await;
    for policy in [Policy::Existing, Policy::CreateOnFirstWrite] {
        let store = MemoryStore::default();
        let into = ehr::resolve(&client(&cdr), &store, &person()?, policy).await?;
        assert_eq!(CURRENT_EHR, into.id.as_str());
        assert!(!into.created);
    }
    Ok(())
}

#[tokio::test]
async fn no_record_is_made_beside_the_one_of_the_merged_person() -> Result<(), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    mount_ehr_of(&cdr, CURRENT, ResponseTemplate::new(404)).await;
    mount_ehr_of(&cdr, PSEUDONYM, held(EHR_ID)).await;
    for policy in [Policy::Existing, Policy::CreateOnFirstWrite] {
        let store = MemoryStore::default();
        let refused = ehr::resolve(&client(&cdr), &store, &person()?, policy).await;
        assert!(
            matches!(refused, Err(EhrError::Merged { .. })),
            "{refused:?}"
        );
    }
    let created = cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .any(|request| request.method.as_str() == "POST");
    assert!(!created, "the CDR is asked to create no EHR");
    Ok(())
}

/// Asks for the summary of the survivor, whose own EHR holds nothing and whose
/// merged number's EHR the CDR answers with `merged`; `None` when the profile
/// packages are not fetched.
async fn summary(
    merged: Option<ResponseTemplate>,
) -> Result<Option<(StatusCode, serde_json::Value)>, Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = super::summary::harness(&term).await? else {
        return Ok(None);
    };
    mount_terminology(&term).await;
    mount_record(&harness.cdr, &[composition()?]).await;
    mount_merged(&harness.cdr, super::summary::NAMESPACE).await;
    mount_ehr_of(&harness.cdr, CURRENT, ResponseTemplate::new(404)).await;
    if let Some(answer) = merged {
        mount_ehr_of(&harness.cdr, PSEUDONYM, answer).await;
    }
    call(
        summary_app(&harness.facade),
        Request::get(format!("/fhir/Patient/{UID}/$summary")).body(axum::body::Body::empty())?,
    )
    .await
    .map(Some)
}

#[tokio::test]
async fn a_summary_holds_what_was_recorded_under_the_merged_number() -> Result<(), Box<dyn Error>> {
    let Some((status, body)) = summary(None).await? else {
        return Ok(());
    };
    assert_eq!(StatusCode::OK, status, "{body}");
    let recorded = body["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|entry| entry["resource"]["resourceType"] == "MedicationStatement");
    assert!(recorded, "{body}");
    Ok(())
}

#[tokio::test]
async fn a_summary_is_refused_when_one_of_the_records_is() -> Result<(), Box<dyn Error>> {
    let Some((status, body)) = summary(Some(ResponseTemplate::new(403))).await? else {
        return Ok(());
    };
    assert!(!status.is_success(), "{status}: {body}");
    assert_eq!("OperationOutcome", body["resourceType"], "{body}");
    Ok(())
}
