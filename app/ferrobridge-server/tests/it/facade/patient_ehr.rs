// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `Patient` written in a party context is given the EHR its ITI-83
//! pseudonym keys (`PIXm` 3.1.0 §2:3.83.4.1.2.2), found with
//! `GET /ehr?subject_id=` or created with `POST /ehr` (ITS-REST 1.1.0 EHR,
//! `ehr_get_by_subject` and `ehr_create`), when the facade creates EHRs, and
//! the identity map records the party against that pseudonym. No
//! specification governs provisioning an EHR from a FHIR `Patient` create:
//! our own design.

use std::error::Error;

use axum::body::Body;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::Settings;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::ehr;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::person::Person;
use ferrobridge_server::identity::store::MemoryStore;
use http::Request;
use http::StatusCode;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::EHR_ID;
use super::app_over;
use super::call;
use super::demographic::UID;
use super::demographic::harness_with;
use super::demographic::patient;
use super::demographic::version;
use super::demographic::with_body;
use super::ehr_body;
use super::settings;
use super::stub::mount_no_ehr;
use crate::support::PSEUDONYM;

/// The pseudonym domain every EHR subject is keyed in.
const NAMESPACE: &str = "http://example.org/fhir";

/// Returns facade settings with `policy`.
fn linked(policy: Policy) -> Settings {
    Settings {
        ehr_policy: policy,
        ..settings()
    }
}

/// Mounts `POST /demographic/{class}` answering `204` with the first version
/// of the synthetic party.
async fn mount_party_create(cdr: &MockServer, class: &str) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/demographic/{class}")))
        .respond_with(
            ResponseTemplate::new(204).insert_header("ETag", format!("\"{}\"", version(1))),
        )
        .mount(cdr)
        .await;
}

/// Mounts `POST /ehr` answering `201` with [`EHR_ID`].
async fn mount_ehr_create(cdr: &MockServer) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(201).insert_header("ETag", format!("\"{EHR_ID}\"")))
        .mount(cdr)
        .await;
}

/// Returns the requests the CDR received on `/ehr` itself, as the method
/// and the query or body they carried.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn ehr_calls(cdr: &MockServer) -> Vec<(String, String, serde_json::Value)> {
    cdr.received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| request.url.path() == "/ehr")
        .map(|request| {
            (
                request.method.to_string(),
                request.url.query().unwrap_or_default().to_owned(),
                serde_json::from_slice(&request.body).unwrap_or(serde_json::Value::Null),
            )
        })
        .collect()
}

#[tokio::test]
async fn a_created_patient_gets_the_ehr_its_pseudonym_keys() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness_with(linked(Policy::CreateOnFirstWrite)).await?;
    mount_party_create(&cdr, "person").await;
    mount_no_ehr(&cdr).await;
    mount_ehr_create(&cdr).await;

    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Patient", &patient())?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(body["id"], UID);
    let calls = ehr_calls(&cdr).await;
    let lookup = calls
        .iter()
        .find(|(method, _, _)| method == "GET")
        .ok_or("the EHR was looked up")?;
    assert!(
        lookup.1.contains(&format!("subject_id={PSEUDONYM}")),
        "{lookup:?}"
    );
    assert!(
        lookup
            .1
            .contains("subject_namespace=http%3A%2F%2Fexample.org%2Ffhir"),
        "{lookup:?}"
    );
    let (_, _, status_sent) = calls
        .iter()
        .find(|(method, _, _)| method == "POST")
        .ok_or("the EHR was created")?;
    let reference = &status_sent["subject"]["external_ref"];
    assert_eq!(reference["namespace"], NAMESPACE, "{status_sent}");
    assert_eq!(reference["type"], "PERSON", "{status_sent}");
    assert_eq!(reference["id"]["value"], PSEUDONYM, "{status_sent}");
    assert_eq!(reference["id"]["scheme"], NAMESPACE, "{status_sent}");
    Ok(())
}

#[tokio::test]
async fn an_ehr_the_cdr_holds_for_the_party_is_found_not_created() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness_with(linked(Policy::CreateOnFirstWrite)).await?;
    mount_party_create(&cdr, "person").await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .and(matchers::query_param("subject_id", PSEUDONYM))
        .and(matchers::query_param("subject_namespace", NAMESPACE))
        .respond_with(ResponseTemplate::new(200).set_body_string(ehr_body()))
        .mount(&cdr)
        .await;

    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Patient", &patient())?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let calls = ehr_calls(&cdr).await;
    assert_eq!(1, calls.len(), "{calls:?}");
    assert!(
        calls.iter().all(|(method, _, _)| method == "GET"),
        "{calls:?}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn under_the_existing_policy_a_patient_create_sends_no_ehr_call() -> Result<(), Box<dyn Error>>
{
    let (cdr, facade) = harness_with(linked(Policy::Existing)).await?;
    mount_party_create(&cdr, "person").await;

    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Patient", &patient())?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(
        ehr_calls(&cdr).await,
        Vec::<(String, String, serde_json::Value)>::new()
    );
    Ok(())
}

#[tokio::test]
async fn a_created_patient_party_is_recorded_against_its_pseudonym() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness_with(linked(Policy::Existing)).await?;
    mount_party_create(&cdr, "person").await;

    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Patient", &patient())?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let person = PersonId::new(NAMESPACE, PSEUDONYM)?;
    assert_eq!(
        Some(person.clone()),
        facade.store().person_of_party(UID).await?
    );
    assert_eq!(
        Some(String::from(UID)),
        facade.store().party_of(&person).await?
    );
    let asked = cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|request| request.url.path() == crate::support::PIX_PATH)
        .count();
    assert_eq!(1, asked, "the pseudonym is asked once, before the commit");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_patient_with_no_accepted_identifier_is_refused_before_the_party_commit()
-> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness_with(linked(Policy::CreateOnFirstWrite)).await?;
    mount_party_create(&cdr, "person").await;
    let unaccepted = serde_json::json!({
        "resourceType": "Patient",
        "identifier": [{"system": "http://example.org/other", "value": "synthetic-2"}],
        "name": [{"text": "Synthetic Person"}]
    });

    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Patient", &unaccepted)?,
    )
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let committed = cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|request| request.url.path().starts_with("/demographic/person"))
        .count();
    assert_eq!(0, committed, "nothing reaches the CDR");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_practitioner_create_sends_no_ehr_call() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness_with(linked(Policy::CreateOnFirstWrite)).await?;
    mount_party_create(&cdr, "person").await;
    let practitioner = serde_json::json!({
        "resourceType": "Practitioner",
        "name": [{"text": "Synthetic Person"}]
    });

    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Practitioner", &practitioner)?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(
        ehr_calls(&cdr).await,
        Vec::<(String, String, serde_json::Value)>::new()
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_refused_ehr_creation_is_a_refusal_that_names_the_stored_patient()
-> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness_with(linked(Policy::CreateOnFirstWrite)).await?;
    mount_party_create(&cdr, "person").await;
    mount_no_ehr(&cdr).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .respond_with(
            ResponseTemplate::new(409)
                .insert_header("Content-Type", "application/json")
                .set_body_json(serde_json::json!({"message": "synthetic conflict"})),
        )
        .mount(&cdr)
        .await;

    let (status, body) = call(
        app_over(&facade),
        with_body(http::Method::POST, "/fhir/Patient", &patient())?,
    )
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert_eq!(body["resourceType"], "OperationOutcome", "{body}");
    let issues = body["issue"].as_array().ok_or("an OperationOutcome")?;
    assert!(
        issues.iter().any(|issue| issue["diagnostics"]
            .as_str()
            .unwrap_or_default()
            .contains("409")),
        "{body}"
    );
    let stored = issues.last().ok_or("a warning")?;
    assert_eq!(stored["severity"], "warning", "{body}");
    assert!(
        stored["diagnostics"]
            .as_str()
            .unwrap_or_default()
            .contains(&format!("Patient/{UID}")),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn two_concurrent_creates_for_one_subject_converge_on_one_ehr() -> Result<(), Box<dyn Error>>
{
    let cdr = MockServer::start().await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(ferrobridge_testkit::stubs::its_rest::not_found(
            "no EHR for the subject",
        ))
        .up_to_n_times(2)
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .and(matchers::query_param("subject_id", PSEUDONYM))
        .and(matchers::query_param("subject_namespace", NAMESPACE))
        .respond_with(ResponseTemplate::new(200).set_body_string(ehr_body()))
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(201).insert_header("ETag", format!("\"{EHR_ID}\"")))
        .up_to_n_times(1)
        .mount(&cdr)
        .await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .respond_with(
            ResponseTemplate::new(409)
                .insert_header("Content-Type", "application/json")
                .set_body_json(serde_json::json!({"message": "an EHR with this subject exists"})),
        )
        .mount(&cdr)
        .await;
    let client = CdrClient::new(&CdrConfig::new(cdr.uri().parse()?))?;
    let person = Person::from(PersonId::new(NAMESPACE, PSEUDONYM)?);
    let (first_store, second_store) = (MemoryStore::default(), MemoryStore::default());

    let (first, second) = tokio::join!(
        ehr::resolve(&client, &first_store, &person, Policy::CreateOnFirstWrite),
        ehr::resolve(&client, &second_store, &person, Policy::CreateOnFirstWrite),
    );
    assert_eq!(EHR_ID, first?.id.as_str());
    assert_eq!(EHR_ID, second?.id.as_str());
    let creates = ehr_calls(&cdr)
        .await
        .into_iter()
        .filter(|(method, _, _)| method == "POST")
        .count();
    assert_eq!(2, creates, "both writers tried to create");
    Ok(())
}

#[tokio::test]
async fn the_per_identifier_stub_answers_each_identifier_with_its_own_pseudonym()
-> Result<(), Box<dyn Error>> {
    // The e2e suites rest on this stub: two subjects never share an EHR.
    let (_pix, link) = crate::support::per_identifier(&[]).await;
    let mut seen = std::collections::BTreeSet::new();
    for (system, value) in [
        (crate::support::SOURCE_DOMAIN, "synthetic-a"),
        (crate::support::SOURCE_DOMAIN, "synthetic-b"),
        (crate::support::PATIENT_SYSTEM, "synthetic-a"),
    ] {
        let source = link
            .identity()
            .source_domains()
            .source(Some(system), value)?;
        let person = link
            .identity()
            .pseudonym(&source, &ihe_atna::user::OnBehalfOf::System)
            .await?
            .into_current();
        assert_eq!(crate::support::PSEUDONYM_DOMAIN, person.namespace());
        assert_eq!(crate::support::pseudonym_of(system, value), person.id());
        assert!(seen.insert(person.id().to_owned()), "{system}|{value}");
    }
    Ok(())
}

/// A recorder that keeps every exchange it is given.
#[derive(Default)]
struct Kept(std::sync::Mutex<Vec<ihe_atna::balp::Exchange>>);

#[async_trait::async_trait]
impl ihe_atna::balp::AuditRecorder for Kept {
    async fn record(
        &self,
        exchange: ihe_atna::balp::Exchange,
    ) -> Result<(), ihe_atna::balp::AuditError> {
        self.0.lock().unwrap().push(exchange);
        Ok(())
    }
}

#[tokio::test]
async fn an_audited_identity_source_records_each_iti_83_exchange_as_its_consumer()
-> Result<(), Box<dyn Error>> {
    // PIXm 3.1.0 §2:3.83.5.1.1: the Consumer records every ITI-83 query.
    let (_pix, link) = crate::support::per_identifier(&[]).await;
    let kept = std::sync::Arc::new(Kept::default());
    let identity = link
        .identity()
        .clone()
        .audited(std::sync::Arc::<Kept>::clone(&kept));
    let source = identity
        .source_domains()
        .source(Some(crate::support::SOURCE_DOMAIN), "synthetic-a")?;
    identity
        .pseudonym(&source, &ihe_atna::user::OnBehalfOf::System)
        .await?;
    let kept = kept.0.lock().unwrap();
    assert_eq!(1, kept.len());
    assert_eq!(
        ihe_iti::pixm::audit::query_consumer().profile,
        kept[0].kind.profile
    );
    assert_eq!(ihe_atna::balp::Outcome::Success, kept[0].outcome);
    Ok(())
}

/// After a merge in the patient index the address of the merged `Patient`
/// stands for the survivor, and after the merge is undone for its own person:
/// the identity source decides, never what the identity map recorded.
#[tokio::test]
async fn a_merge_and_its_undo_in_the_patient_index_reach_the_patients_address()
-> Result<(), Box<dyn Error>> {
    const SURVIVOR: &str = "synthetic-pseudonym-survivor";
    let term = MockServer::start().await;
    let Some(harness) = super::summary::harness(&term).await? else {
        return Ok(());
    };
    super::summary::mount_terminology(&term).await;
    super::summary::mount_record(&harness.cdr, &[]).await;
    let namespace = super::summary::NAMESPACE;
    let uid = super::summary::UID;
    let own = PersonId::new(namespace, PSEUDONYM)?;
    let store = harness.facade.store();
    store
        .record_party(
            "a1b2c3d4-0000-4000-8000-0000000020aa",
            &PersonId::new(namespace, SURVIVOR)?,
        )
        .await?;
    let summary = || Request::get(format!("/fhir/Patient/{uid}/$summary")).body(Body::empty());
    let lookups = async || -> Vec<String> {
        ehr_calls(&harness.cdr)
            .await
            .into_iter()
            .map(|(_, query, _)| query)
            .collect()
    };
    let (status, body) = call(app_over(&harness.facade), summary()?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some(own.clone()), store.person_of_party(uid).await?);
    assert_eq!(1, lookups().await.len());

    Mock::given(matchers::method("POST"))
        .and(matchers::path(crate::support::PIX_PATH))
        .respond_with(crate::support::pseudonym_answer(namespace, SURVIVOR))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    let (status, body) = call(app_over(&harness.facade), summary()?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let asked = lookups().await;
    assert!(
        asked.last().is_some_and(|query| query.contains(SURVIVOR)),
        "the survivor's record is read: {asked:?}"
    );

    let (status, body) = call(app_over(&harness.facade), summary()?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some(own), store.person_of_party(uid).await?);
    assert_eq!(
        asked.len(),
        lookups().await.len(),
        "its own record is in the identity map again"
    );
    Ok(())
}

/// An identity source that makes a pseudonym for whoever names its domain, as
/// `FerroPIX` does, and answers a question that names none with the
/// identifiers it holds: here one in another domain.
pub(super) struct MintsWhenNamed;

impl wiremock::Respond for MintsWhenNamed {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        if String::from_utf8_lossy(&request.body).contains("targetSystem") {
            crate::support::pseudonym_answer(super::summary::NAMESPACE, PSEUDONYM)
        } else {
            crate::support::pseudonym_answer("urn:oid:2.999.8", "synthetic-other-0001")
        }
    }
}

/// `targetSystem` is optional (`PIXm` 3.1.0 §2:3.83.4.1.2.2): a lookup leaves
/// it out, so it gives nobody a pseudonym, and reads no record then.
#[tokio::test]
async fn a_summary_of_a_patient_without_a_pseudonym_is_empty_and_makes_none()
-> Result<(), Box<dyn Error>> {
    let term = MockServer::start().await;
    let Some(harness) = super::summary::harness(&term).await? else {
        return Ok(());
    };
    super::summary::mount_terminology(&term).await;
    super::summary::mount_record(&harness.cdr, &[]).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(crate::support::PIX_PATH))
        .respond_with(MintsWhenNamed)
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    let uid = super::summary::UID;
    let request = Request::get(format!("/fhir/Patient/{uid}/$summary")).body(Body::empty())?;
    let (status, body) = call(app_over(&harness.facade), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(
        ehr_calls(&harness.cdr).await.is_empty(),
        "no record is looked for"
    );
    assert_eq!(
        None,
        harness.facade.store().person_of_party(uid).await?,
        "nothing is recorded of the patient"
    );
    Ok(())
}

#[tokio::test]
async fn a_lookup_finds_the_pseudonym_that_exists_and_a_write_makes_one()
-> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(crate::support::PIX_PATH))
        .respond_with(MintsWhenNamed)
        .up_to_n_times(2)
        .with_priority(1)
        .mount(&server)
        .await;
    crate::support::mount_pseudonym(&server, super::summary::NAMESPACE).await;
    let identity = crate::support::identity_source_accepting(
        &format!("{}/pix", server.uri()),
        super::summary::NAMESPACE,
        &[crate::support::SOURCE_DOMAIN],
    );
    let source = identity
        .source_domains()
        .source(Some(crate::support::SOURCE_DOMAIN), "synthetic-0001")?;
    let system = ihe_atna::user::OnBehalfOf::System;
    let person = Person::from(PersonId::new(super::summary::NAMESPACE, PSEUDONYM)?);
    assert_eq!(None, identity.recorded(&source, &system).await?);
    assert_eq!(person, identity.pseudonym(&source, &system).await?);
    assert_eq!(Some(person), identity.recorded(&source, &system).await?);
    Ok(())
}

/// Under a `Patient` party context the identity source is asked with the
/// party's own identifier, which is the number a write by that address came
/// in under.
#[tokio::test]
async fn a_patients_address_names_the_number_its_party_was_asked_with() -> Result<(), Box<dyn Error>>
{
    use ferrobridge_server::identity::subject::Subject;

    let term = MockServer::start().await;
    let Some(harness) = super::summary::harness(&term).await? else {
        return Ok(());
    };
    super::summary::mount_terminology(&term).await;
    super::summary::mount_record(&harness.cdr, &[]).await;
    let client = harness.facade.client().clone();
    let patients = harness
        .facade
        .patients(&client, &ferrohealth_smart::resource::Access::Open);
    let named = patients
        .named(Subject::Patient(super::summary::UID.to_owned()))
        .await
        .map_err(|refused| format!("the patient was refused: {refused:?}"))?;
    assert_eq!(PSEUDONYM, named.person.current().id());
    assert!(
        named.number.is_some(),
        "the number the identity source was asked with"
    );
    Ok(())
}
