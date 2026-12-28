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
use crate::support::{PIX_PATH, PSEUDONYM, SOURCE_DOMAIN, merged_answer};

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
        .respond_with(merged_answer(domain, (CURRENT, PSEUDONYM)))
        .with_priority(1)
        .mount(server)
        .await;
}

/// Mounts the identity source's `answer` to a question about `pseudonym` in its
/// own domain.
async fn mount_asked(server: &MockServer, pseudonym: &str, answer: ResponseTemplate) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .and(matchers::body_string_contains(format!(
            "\"{NAMESPACE}|{pseudonym}\""
        )))
        .respond_with(answer)
        .with_priority(1)
        .mount(server)
        .await;
}

/// The identity source's answer that the person has the pseudonym `other` too,
/// an old one when `old`.
fn another(other: &str, old: bool) -> ResponseTemplate {
    let mut identifier = serde_json::json!({ "system": NAMESPACE, "value": other });
    if old {
        identifier["use"] = serde_json::json!("old");
    }
    ResponseTemplate::new(200).set_body_raw(
        serde_json::json!({
            "resourceType": "Parameters",
            "parameter": [{ "name": "targetIdentifier", "valueIdentifier": identifier }]
        })
        .to_string(),
        "application/fhir+json",
    )
}

/// The identity source's refusal of a question, `status` with an issue `code`.
fn refusal(status: u16, code: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(
        serde_json::json!({
            "resourceType": "OperationOutcome",
            "issue": [{ "severity": "error", "code": code }]
        })
        .to_string(),
        "application/fhir+json",
    )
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

/// Returns the EHRs a read of `Patient/<pseudonym>` covers and whether the
/// reader is told that another cannot be ruled out, or the status of the
/// refusal.
async fn read_by(harness: &Harness, pseudonym: &str) -> Result<(Vec<String>, bool), StatusCode> {
    let client = harness.facade.client().clone();
    let patients = harness.facade.patients(&client, &Access::Open);
    let person = patients
        .known_person(pseudonym)
        .await
        .map_err(|refused| refused.status())?
        .ok_or(StatusCode::NOT_FOUND)?;
    let ehrs = patients
        .ehrs(&person)
        .await
        .map_err(|refused| refused.status())?;
    Ok((
        ehrs.iter().map(|ehr| ehr.as_str().to_owned()).collect(),
        patients.caveat().is_some(),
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
    assert_eq!(CURRENT, person.current().id(), "the pseudonym of now");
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
async fn either_pseudonym_finds_both_records() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_asked(&harness.cdr, CURRENT, another(PSEUDONYM, true)).await;
    mount_asked(&harness.cdr, PSEUDONYM, another(CURRENT, false)).await;
    mount_ehr_of(&harness.cdr, CURRENT, held(CURRENT_EHR)).await;
    mount_ehr_of(&harness.cdr, PSEUDONYM, held(EHR_ID)).await;
    for asked in [CURRENT, PSEUDONYM] {
        let both = vec![CURRENT_EHR.to_owned(), EHR_ID.to_owned()];
        assert_eq!(Ok((both, false)), read_by(&harness, asked).await, "{asked}");
    }
    Ok(())
}

#[tokio::test]
async fn a_pseudonym_of_a_person_with_no_other_finds_their_own_record() -> Result<(), Box<dyn Error>>
{
    // What the identity source answers once the merge is undone, too.
    let harness = harness().await;
    mount_ehr_of(&harness.cdr, CURRENT, held(CURRENT_EHR)).await;
    mount_ehr_of(&harness.cdr, PSEUDONYM, held(EHR_ID)).await;
    for (asked, own) in [(CURRENT, CURRENT_EHR), (PSEUDONYM, EHR_ID)] {
        assert_eq!(
            Ok((vec![own.to_owned()], false)),
            read_by(&harness, asked).await,
            "{asked}"
        );
    }
    Ok(())
}

/// An answer of `$ihe-pix` with the output `parameters`.
fn parameters(parameters: &serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(
        serde_json::json!({ "resourceType": "Parameters", "parameter": parameters }).to_string(),
        "application/fhir+json",
    )
}

// NOTE: PIXm 3.1.0 §2:3.83.4.2.2.1: a Manager states each identifier and each Patient resource, and
// nothing in it says which identifier is current, so another index may mark none as old.
#[tokio::test]
async fn an_index_that_marks_no_pseudonym_as_old_is_read_in_full() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let identifier = |value: &str| {
        serde_json::json!({
            "name": "targetIdentifier",
            "valueIdentifier": { "system": NAMESPACE, "value": value }
        })
    };
    let answer = parameters(&serde_json::json!([
        { "name": "targetId", "valueReference": { "reference": "Patient/synthetic-registry-1" } },
        identifier(CURRENT),
        identifier("synthetic-pseudonym-third")
    ]));
    mount_asked(&harness.cdr, PSEUDONYM, answer).await;
    mount_ehr_of(&harness.cdr, CURRENT, held(CURRENT_EHR)).await;
    mount_ehr_of(&harness.cdr, PSEUDONYM, held(EHR_ID)).await;
    mount_ehr_of(
        &harness.cdr,
        "synthetic-pseudonym-third",
        ResponseTemplate::new(404),
    )
    .await;
    let (mut ehrs, warned) = read_by(&harness, PSEUDONYM)
        .await
        .map_err(|status| format!("the read was refused with {status}"))?;
    ehrs.sort_unstable();
    assert_eq!(vec![EHR_ID, CURRENT_EHR], ehrs);
    assert!(!warned);
    Ok(())
}

#[tokio::test]
async fn an_index_that_refuses_or_does_not_answer_fails_the_read() -> Result<(), Box<dyn Error>> {
    for (answer, status) in [
        // §2:3.83.4.2.2.3 and §2:3.83.4.2.2.4: the domain is not recognised.
        (refusal(400, "code-invalid"), StatusCode::BAD_GATEWAY),
        (refusal(403, "code-invalid"), StatusCode::BAD_GATEWAY),
        (refusal(403, "forbidden"), StatusCode::BAD_GATEWAY),
        (refusal(503, "transient"), StatusCode::SERVICE_UNAVAILABLE),
        (
            ResponseTemplate::new(200).set_body_raw("{}", "application/fhir+json"),
            StatusCode::BAD_GATEWAY,
        ),
    ] {
        let harness = harness().await;
        mount_asked(&harness.cdr, CURRENT, answer).await;
        mount_ehr_of(&harness.cdr, CURRENT, held(CURRENT_EHR)).await;
        assert_eq!(Err(status), read_by(&harness, CURRENT).await);
    }
    Ok(())
}

#[tokio::test]
async fn a_record_of_a_pseudonym_nobody_has_is_read_with_a_warning() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_asked(&harness.cdr, CURRENT, refusal(404, "not-found")).await;
    mount_ehr_of(&harness.cdr, CURRENT, held(CURRENT_EHR)).await;
    let own = vec![CURRENT_EHR.to_owned()];
    assert_eq!(Ok((own, true)), read_by(&harness, CURRENT).await);
    Ok(())
}

#[tokio::test]
async fn a_pseudonym_nobody_has_with_no_record_finds_nothing() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_asked(&harness.cdr, CURRENT, refusal(404, "not-found")).await;
    mount_ehr_of(&harness.cdr, CURRENT, ResponseTemplate::new(404)).await;
    assert_eq!(Ok((Vec::new(), false)), read_by(&harness, CURRENT).await);
    Ok(())
}

#[tokio::test]
async fn the_start_question_tells_a_refusal_from_an_answer() -> Result<(), Box<dyn Error>> {
    for (answer, answers) in [
        (refusal(404, "not-found"), Some(true)),
        (refusal(400, "code-invalid"), Some(false)),
        (refusal(503, "transient"), None),
    ] {
        let harness = harness().await;
        Mock::given(matchers::method("POST"))
            .and(matchers::path(PIX_PATH))
            .respond_with(answer)
            .with_priority(1)
            .mount(&harness.cdr)
            .await;
        let identity = harness.facade.settings().subject.identity();
        assert_eq!(answers, identity.answers_about_pseudonyms().await.ok());
    }
    Ok(())
}

/// Returns the pseudonym a write to `Patient/<pseudonym>` goes under, or the status of
/// its refusal.
async fn written_by(harness: &Harness, pseudonym: &str) -> Result<String, StatusCode> {
    let client = harness.facade.client().clone();
    let patients = harness.facade.patients(&client, &Access::Open);
    let person = patients
        .person_of_patient(pseudonym)
        .await
        .map_err(|refused| refused.status())?;
    Ok(person.current().id().to_owned())
}

#[tokio::test]
async fn a_write_to_the_address_of_a_merged_patient_goes_to_the_survivor()
-> Result<(), Box<dyn Error>> {
    let merged = harness().await;
    mount_asked(&merged.cdr, CURRENT, another(PSEUDONYM, true)).await;
    mount_asked(&merged.cdr, PSEUDONYM, another(CURRENT, false)).await;
    for asked in [CURRENT, PSEUDONYM] {
        let under = written_by(&merged, asked).await;
        assert_eq!(Ok(CURRENT.to_owned()), under, "{asked}");
    }
    // The answers once the merge is undone.
    let undone = harness().await;
    for asked in [CURRENT, PSEUDONYM] {
        let under = written_by(&undone, asked).await;
        assert_eq!(Ok(asked.to_owned()), under, "{asked}");
    }
    Ok(())
}

#[tokio::test]
async fn a_write_for_a_pseudonym_nobody_has_is_refused() -> Result<(), Box<dyn Error>> {
    // PIXm 3.1.0 §2:3.83.4.2.2.2 and §2:3.83.4.2.2.5: how an index answers for a patient it
    // does not know, and for one it merged or deleted.
    let nobody = r#"{"resourceType":"Bundle","type":"searchset","total":0}"#;
    for answer in [
        refusal(404, "not-found"),
        ResponseTemplate::new(200).set_body_raw(nobody, "application/fhir+json"),
    ] {
        let harness = harness().await;
        mount_asked(&harness.cdr, PSEUDONYM, answer).await;
        let client = harness.facade.client().clone();
        let patients = harness.facade.patients(&client, &Access::Open);
        let refused = patients.person_of_patient(PSEUDONYM).await;
        let refused = refused.err().ok_or("nobody has a record to write to")?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
        assert!(!format!("{refused:?}").contains(PSEUDONYM));
    }
    Ok(())
}

#[tokio::test]
async fn a_write_is_refused_where_the_index_does_not_say_who_survived() -> Result<(), Box<dyn Error>>
{
    let harness = harness().await;
    mount_asked(&harness.cdr, CURRENT, another(PSEUDONYM, false)).await;
    mount_asked(&harness.cdr, PSEUDONYM, another(CURRENT, false)).await;
    for asked in [CURRENT, PSEUDONYM] {
        let refused = Err(StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(refused, written_by(&harness, asked).await, "{asked}");
    }
    Ok(())
}

#[tokio::test]
async fn a_token_of_a_merged_patient_reaches_the_survivor_and_only_until_the_undo()
-> Result<(), Box<dyn Error>> {
    let merged = harness().await;
    mount_asked(&merged.cdr, CURRENT, another(PSEUDONYM, true)).await;
    mount_asked(&merged.cdr, PSEUDONYM, another(CURRENT, false)).await;
    let undone = harness().await;
    for (harness, admitted) in [(&merged, true), (&undone, false)] {
        let client = harness.facade.client().clone();
        let patients = harness.facade.patients(&client, &Access::Open);
        let survivor = PersonId::new(NAMESPACE, CURRENT)?;
        let launched = patients
            .known_person(PSEUDONYM)
            .await
            .map_err(|refused| format!("the lookup was refused: {refused:?}"))?
            .ok_or("the launch patient")?;
        assert_eq!(admitted, launched.holds(&survivor));
        assert!(!launched.holds(&PersonId::new(NAMESPACE, "synthetic-pseudonym-third")?));
    }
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
async fn a_survivor_without_a_record_gets_one_where_records_are_made() -> Result<(), Box<dyn Error>>
{
    let cdr = MockServer::start().await;
    mount_ehr_of(&cdr, CURRENT, ResponseTemplate::new(404)).await;
    mount_ehr_of(&cdr, PSEUDONYM, held(EHR_ID)).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .and(matchers::body_string_contains(CURRENT))
        .respond_with(
            ResponseTemplate::new(201).insert_header("ETag", format!("\"{CURRENT_EHR}\"")),
        )
        .expect(1)
        .mount(&cdr)
        .await;
    let store = MemoryStore::default();
    let policy = Policy::CreateOnFirstWrite;
    let into = ehr::resolve(&client(&cdr), &store, &person()?, policy).await?;
    assert_eq!(CURRENT_EHR, into.id.as_str());
    assert!(into.created);
    Ok(())
}

#[tokio::test]
async fn a_survivor_without_a_record_is_refused_by_name_where_none_is_made()
-> Result<(), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    mount_ehr_of(&cdr, CURRENT, ResponseTemplate::new(404)).await;
    mount_ehr_of(&cdr, PSEUDONYM, held(EHR_ID)).await;
    let store = MemoryStore::default();
    let refused = ehr::resolve(&client(&cdr), &store, &person()?, Policy::Existing).await;
    let Err(refused @ EhrError::Merged) = refused else {
        return Err(format!("{refused:?}").into());
    };
    let text = refused.to_string();
    assert!(
        text.contains("was merged") && text.contains("send this again"),
        "{text}"
    );
    let created = cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .any(|request| request.method.as_str() == "POST");
    assert!(!created, "the CDR is asked to create no EHR");
    Ok(())
}

#[tokio::test]
async fn no_refusal_names_a_pseudonym() -> Result<(), Box<dyn Error>> {
    let cdr = MockServer::start().await;
    mount_ehr_of(&cdr, CURRENT, ResponseTemplate::new(404)).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(400).set_body_raw(
            format!(r#"{{"message":"no EHR for the subject {CURRENT}"}}"#),
            "application/json",
        ))
        .mount(&cdr)
        .await;
    let alone = Person::from(PersonId::new(NAMESPACE, CURRENT)?);
    for policy in [Policy::Existing, Policy::CreateOnFirstWrite] {
        let store = MemoryStore::default();
        let refused = ehr::resolve(&client(&cdr), &store, &alone, policy)
            .await
            .err()
            .ok_or("nothing is resolved")?;
        let text = ferrohealth_server::run::chain(&refused);
        assert!(!text.contains(CURRENT), "{text}");
    }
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
