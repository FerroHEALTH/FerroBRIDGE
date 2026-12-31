// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A write that names a patient whose number the patient index gives to somebody else.
//!
//! No specification governs what a server does with it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::time::Duration;

use axum::body::Body;
use ferrobridge_server::identity::store::Asked;
use ferrobridge_server::identity_source::holder::WhoHas;
use http::{Request, StatusCode, header};
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use serde_json::{Value, json};
use wiremock::{Mock, ResponseTemplate, matchers};

use super::stub::{
    ECHOED, Echo, mount_create, mount_echo, mount_ehr, mount_read, mount_version_two,
};
use super::{
    EHR_ID, Harness, VERSION_ONE, call, condition, create_one, ehr_body, harness,
    harness_remembering, named, post_condition, revised_condition,
};
use crate::pseudonym_cache::confirmed;
use crate::support::{
    PATIENT_SYSTEM, PDQ_PATH, PIX_PATH, SOURCE_DOMAIN, is_of_the_index, mount_holder,
    mount_holders, mount_late_holder, mount_matches, pseudonym_answer,
};
use ferrobridge_testkit::containers;

/// The patient the write names.
const NAMED: (&str, &str) = ("Sam", "1980-01-01");

/// Somebody else.
const OTHER: (&str, &str) = ("Bo", "1951-07-23");

/// The pseudonym of the next one who has the number.
const NEXT: &str = "synthetic-pseudonym-2";

/// The EHR of the next one who has the number.
const NEXT_EHR: &str = "0c1d2e3f-0000-4000-8000-00000000000e";

/// Has the index of `harness` give every number to [`NAMED`], whose record is [`NEXT_EHR`], while
/// its announcement is lost. The index says so `late`.
async fn hand_on(harness: &Harness, late: Duration) {
    mount_late_holder(&harness.cdr, NAMED, late).await;
    let domain = harness.facade.settings().subject.namespace().to_owned();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(pseudonym_answer(&domain, NEXT))
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .and(matchers::query_param("subject_id", NEXT))
        .respond_with(
            ResponseTemplate::new(200).set_body_string(ehr_body().replace(EHR_ID, NEXT_EHR)),
        )
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
}

/// Returns the patient the write names.
fn patient() -> Value {
    json!({
        "resourceType": "Patient",
        "id": "p1",
        "identifier": [{"system": PATIENT_SYSTEM, "value": "synthetic-number"}],
        "name": [{"family": "Synthetic", "given": [NAMED.0]}],
        "birthDate": NAMED.1
    })
}

/// Posts `body` to `path` while the number is of `holder`, and returns the answer, how much was
/// committed and how often the patient index was asked who has the number.
async fn posted(
    (path, body): (&str, &Value),
    holder: (&str, &str),
) -> Result<(StatusCode, Value, usize, usize), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
    mount_holder(&harness.cdr, holder, 1).await;
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(body.to_string()))?;
    let (status, answer) = call(harness.app(), request).await?;
    let committed = harness
        .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let asked = harness.received("POST", PDQ_PATH).await;
    Ok((status, answer, committed, asked))
}

/// The writes that name their patient: as an entry of a transaction, contained in one, and
/// contained in a resource alone.
fn writes() -> Vec<(&'static str, &'static str, Value)> {
    let mut holding = condition();
    holding["contained"] = json!([patient()]);
    let transaction = |resources: &[Value]| {
        let entries: Vec<Value> = resources
            .iter()
            .map(|one| json!({"resource": one, "request": {"method": "POST", "url": one["resourceType"]}}))
            .collect();
        json!({"resourceType": "Bundle", "type": "transaction", "entry": entries})
    };
    vec![
        ("an entry", "/fhir", transaction(&[condition(), patient()])),
        (
            "contained in an entry",
            "/fhir",
            transaction(std::slice::from_ref(&holding)),
        ),
        ("contained", "/fhir/Condition", holding),
    ]
}

#[tokio::test]
async fn a_write_for_another_person_is_refused_and_nothing_is_stored() -> Result<(), Box<dyn Error>>
{
    for (named, path, body) in writes() {
        let (status, answer, committed, asked) = posted((path, &body), OTHER).await?;
        assert_eq!(StatusCode::CONFLICT, status, "{named}: {answer}");
        let text = answer.to_string();
        assert!(text.contains("another person"), "{named}: {answer}");
        for value in [OTHER.0, OTHER.1, NAMED.0, NAMED.1, "synthetic-number"] {
            assert!(!text.contains(&format!("{value}\"")), "{named}: {answer}");
        }
        assert_eq!((0, 1), (committed, asked), "{named}");
    }
    Ok(())
}

#[tokio::test]
async fn a_write_for_the_patient_who_has_the_number_is_not_refused_for_that()
-> Result<(), Box<dyn Error>> {
    for holder in [NAMED, (OTHER.0, NAMED.1), (NAMED.0, OTHER.1)] {
        for (named, path, body) in writes() {
            let (status, answer, _, asked) = posted((path, &body), holder).await?;
            assert_ne!(StatusCode::CONFLICT, status, "{named}: {answer}");
            // The Condition states a number of its own beside the patient: one question for each.
            assert_eq!(2, asked, "{named}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_write_that_can_be_of_either_of_two_active_patients_is_refused()
-> Result<(), Box<dyn Error>> {
    for second in [(OTHER.0, NAMED.1), (NAMED.0, OTHER.1)] {
        for (named, path, body) in writes() {
            let harness = harness().await;
            mount_ehr(&harness.cdr).await;
            mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
            mount_holders(&harness.cdr, &[(NAMED, true), (second, true)], 1).await;
            let request = Request::post(path)
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(body.to_string()))?;
            let (status, answer) = call(harness.app(), request).await?;
            assert_eq!(StatusCode::CONFLICT, status, "{named}: {answer}");
            assert!(answer.to_string().contains("two patients"), "{answer}");
            let stored = harness.received("POST", &format!("/ehr/{EHR_ID}/co")).await;
            assert_eq!(0, stored, "{named}: {answer}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn an_update_that_names_another_person_is_refused_and_changes_nothing()
-> Result<(), Box<dyn Error>> {
    for (holder, answered) in [(OTHER, StatusCode::CONFLICT), (NAMED, StatusCode::OK)] {
        let harness = harness().await;
        let id = create_one(&harness).await?;
        mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
        mount_version_two(&harness).await;
        mount_holder(&harness.cdr, holder, 1).await;
        let mut revised = named(revised_condition(), &id);
        revised["contained"] = json!([patient()]);
        let request = Request::put(format!("/fhir/Condition/{id}"))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(revised.to_string()))?;
        let (status, answer) = call(harness.app(), request).await?;
        assert_eq!(answered, status, "{answer}");
        let path = format!("/ehr/{EHR_ID}/composition");
        let changed = harness.received("PUT", &path).await;
        assert_eq!(usize::from(status == StatusCode::OK), changed, "{answer}");
    }
    Ok(())
}

#[tokio::test]
async fn the_index_says_at_the_start_whether_it_tells_who_has_a_number()
-> Result<(), Box<dyn Error>> {
    for (status, said) in [
        (200, Some("answered")),
        (404, Some("not offered")),
        (405, Some("not offered")),
        (501, Some("not offered")),
        (401, Some("refused")),
        (403, Some("refused")),
        (503, None),
    ] {
        let harness = harness().await;
        let nobody = r#"{"resourceType":"Bundle","type":"searchset","total":0,"link":[{"relation":"self","url":"https://pix.example.org/fhir/Patient/_search"}]}"#;
        Mock::given(matchers::method("POST"))
            .and(matchers::path(PDQ_PATH))
            .respond_with(
                ResponseTemplate::new(status).set_body_raw(nobody, "application/fhir+json"),
            )
            .with_priority(1)
            .mount(&harness.cdr)
            .await;
        let number = secrecy::SecretString::from("ferrobridge-check");
        let named = SourceIdentifier::new(PATIENT_SYSTEM, number)?;
        let identity = harness.facade.settings().subject.identity();
        let answered = identity.says_who_has(&named).await.ok();
        let answered = answered.map(|said| match said {
            WhoHas::Answered => "answered",
            WhoHas::NotOffered => "not offered",
            WhoHas::Refused(_) => "refused",
        });
        assert_eq!(said, answered, "{status}");
    }
    Ok(())
}

#[tokio::test]
async fn a_write_of_the_next_holder_does_not_go_to_the_record_of_the_one_before()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let bed = confirmed::started().await?;
    let harness = harness_remembering(bed.cache().ok_or("a cache")?).await;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
    mount_holder(&harness.cdr, OTHER, 2).await;
    let write = |(given, birth): (&str, &str)| -> Result<Request<Body>, Box<dyn Error>> {
        let mut patient = patient();
        patient["name"][0]["given"] = json!([given]);
        patient["birthDate"] = json!(birth);
        let mut holding = condition();
        patient["identifier"] = json!([holding["subject"]["identifier"]]);
        holding["contained"] = json!([patient]);
        let body = json!({"resourceType": "Bundle", "type": "transaction", "entry": [
            {"resource": holding, "request": {"method": "POST", "url": "Condition"}}
        ]});
        let to = Request::post("/fhir").header(header::CONTENT_TYPE, "application/fhir+json");
        Ok(to.body(Body::from(body.to_string()))?)
    };
    let first = format!("/ehr/{EHR_ID}/contribution");
    let (status, answer) = call(harness.app(), write(OTHER)?).await?;
    assert!(status.is_success(), "the one before: {status} {answer}");
    assert_eq!(1, harness.received("POST", &first).await);

    hand_on(&harness, Duration::ZERO).await;
    let (_, answer) = call(harness.app(), write(NAMED)?).await?;
    assert_eq!(1, harness.received("POST", &first).await, "{answer}");
    let next = format!("/ehr/{NEXT_EHR}/contribution");
    assert_eq!(1, harness.received("POST", &next).await, "{answer}");
    Ok(())
}

/// An index that states that it decides whose a number is has every write answered with the way
/// there, and nothing is stored.
#[tokio::test]
async fn a_write_of_another_person_names_the_index_that_decides() -> Result<(), Box<dyn Error>> {
    for (named, path, body) in writes() {
        let harness = harness().await;
        mount_ehr(&harness.cdr).await;
        mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
        mount_holder(&harness.cdr, OTHER, 1).await;
        crate::hl7v2::index_decides::mount_statement(&harness.cdr).await;
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(body.to_string()))?;
        let (status, answer) = call(harness.app(), request).await?;
        assert_eq!(StatusCode::CONFLICT, status, "{named}: {answer}");
        assert!(answer.to_string().contains("Same patient?"), "{answer}");
        let contributions = format!("/ehr/{EHR_ID}/contribution");
        assert_eq!(0, harness.received("POST", &contributions).await, "{named}");
    }
    Ok(())
}

/// Posts `body` to `path` while the number is of `holder` and `asked` is open about it, and returns
/// the answer and how much was committed.
async fn posted_while_open(
    asked: Asked,
    (path, body): (&str, &Value),
    holder: (&str, &str),
) -> Result<(StatusCode, Value, usize), Box<dyn Error>> {
    let harness = harness().await;
    let number = SourceIdentifier::new(PATIENT_SYSTEM, "synthetic-number".into())?;
    harness.store.ask_whose(&number, asked)?;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
    mount_holder(&harness.cdr, holder, 1).await;
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(body.to_string()))?;
    let (status, answer) = call(harness.app(), request).await?;
    let committed = harness
        .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    Ok((status, answer, committed))
}

#[tokio::test]
async fn one_difference_holds_a_write_while_a_registration_is_open() -> Result<(), Box<dyn Error>> {
    for (asked, expected) in [
        (Asked::Here, StatusCode::CONFLICT),
        (Asked::Nobody, StatusCode::CONFLICT),
        (Asked::InTheIndex, StatusCode::CONFLICT),
        (Asked::Coming, StatusCode::SERVICE_UNAVAILABLE),
    ] {
        for holder in [(OTHER.0, NAMED.1), (NAMED.0, OTHER.1), ("", "")] {
            for (named, path, body) in writes() {
                let (status, answer, committed) =
                    posted_while_open(asked, (path, &body), holder).await?;
                let told = format!("{named}, {asked:?}, {holder:?}: {answer}");
                assert_eq!(expected, status, "{told}");
                assert_eq!(0, committed, "{told}");
                for value in [OTHER.0, OTHER.1, NAMED.0, NAMED.1, "synthetic-number"] {
                    assert!(
                        !answer.to_string().contains(&format!("{value}\"")),
                        "{told}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_write_for_who_has_the_number_is_stored_while_a_registration_is_open()
-> Result<(), Box<dyn Error>> {
    for asked in [Asked::Here, Asked::Coming] {
        for (named, path, body) in writes() {
            let (status, answer, _) = posted_while_open(asked, (path, &body), NAMED).await?;
            assert_ne!(StatusCode::CONFLICT, status, "{named}: {answer}");
            assert_ne!(StatusCode::SERVICE_UNAVAILABLE, status, "{named}: {answer}");
        }
    }
    Ok(())
}

/// The writes that name their patient by the number alone: a resource, and an entry of a
/// transaction.
fn numbered() -> Vec<(&'static str, &'static str, Value)> {
    let mut condition = condition();
    condition["subject"] =
        json!({"identifier": {"system": PATIENT_SYSTEM, "value": "synthetic-number"}});
    let entry = json!({"resource": condition, "request": {"method": "POST", "url": "Condition"}});
    vec![
        (
            "an entry",
            "/fhir",
            json!({"resourceType": "Bundle", "type": "transaction", "entry": [entry]}),
        ),
        ("alone", "/fhir/Condition", condition),
    ]
}

/// Two patients whose number both of them have since after the write say no more of whose it is
/// than two who have it now, so the answer sends nobody to the first day of one of them.
#[tokio::test]
async fn a_write_by_the_number_alone_from_before_two_patients_names_the_two()
-> Result<(), Box<dyn Error>> {
    let two = [NAMED, OTHER].map(|(given, birth)| {
        json!({
            "resourceType": "Patient",
            "id": given,
            "active": true,
            "identifier": [{
                "system": SOURCE_DOMAIN,
                "value": "synthetic-number",
                "period": {"start": "2099-01-01"}
            }],
            "name": [{"family": "Synthetic", "given": [given]}],
            "birthDate": birth
        })
    });
    for (named, path, body) in numbered() {
        let harness = harness().await;
        mount_ehr(&harness.cdr).await;
        mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
        mount_matches(&harness.cdr, &two, (1, Duration::ZERO)).await;
        let (status, answer) = call(harness.app(), post(path, &body)?).await?;
        assert_eq!(StatusCode::CONFLICT, status, "{named}: {answer}");
        assert!(answer.to_string().contains("two patients"), "{answer}");
        let stored = harness.received("POST", &format!("/ehr/{EHR_ID}/co")).await;
        assert_eq!(0, stored, "{named}: {answer}");
    }
    Ok(())
}

#[tokio::test]
async fn a_write_by_the_number_alone_is_held_while_a_registration_is_open()
-> Result<(), Box<dyn Error>> {
    for (asked, expected) in [
        (Asked::Here, StatusCode::CONFLICT),
        (Asked::Nobody, StatusCode::CONFLICT),
        (Asked::InTheIndex, StatusCode::CONFLICT),
        (Asked::Coming, StatusCode::SERVICE_UNAVAILABLE),
    ] {
        for (named, path, body) in numbered() {
            let (status, answer, committed) =
                posted_while_open(asked, (path, &body), NAMED).await?;
            assert_eq!(expected, status, "{named}, {asked:?}: {answer}");
            assert_eq!(0, committed, "{named}, {asked:?}: {answer}");
            assert!(!answer.to_string().contains("synthetic-number"), "{answer}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_write_by_the_number_alone_is_stored_while_nothing_is_open() -> Result<(), Box<dyn Error>>
{
    let mut writes = numbered().into_iter();
    let (_, path, body) = writes.next().ok_or("the transaction")?;
    let (status, answer, committed, _) = posted((path, &body), NAMED).await?;
    assert!(status.is_success(), "an entry: {status} {answer}");
    assert_eq!(1, committed, "an entry: {answer}");

    let (_, _, alone) = writes.next().ok_or("the resource")?;
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let (status, answer) = call(harness.app(), post_condition(&alone)).await?;
    assert_eq!(StatusCode::CREATED, status, "alone: {answer}");
    Ok(())
}

/// Posts `body` to `path`.
fn post(path: &str, body: &Value) -> Result<Request<Body>, Box<dyn Error>> {
    let to = Request::post(path).header(header::CONTENT_TYPE, "application/fhir+json");
    Ok(to.body(Body::from(body.to_string()))?)
}

/// Returns `body` as another resource of the same patient.
fn another(body: &Value) -> Result<Value, Box<dyn Error>> {
    let (one, other) = ("synthetic-condition-1", "synthetic-condition-2");
    Ok(serde_json::from_str(&body.to_string().replace(one, other))?)
}

/// A write that says nothing of its patient but the number is about whoever has the number now,
/// also when the index handed it on and nobody told the bridge. A read is served what is kept.
#[tokio::test]
async fn a_write_by_the_number_alone_goes_to_the_record_of_who_has_the_number_now()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    for (named, path, body) in numbered() {
        let bed = confirmed::started().await?;
        let harness = harness_remembering(bed.cache().ok_or("a cache")?).await;
        mount_ehr(&harness.cdr).await;
        mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
        mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
        mount_holder(&harness.cdr, OTHER, 2).await;
        let (status, answer) = call(harness.app(), post(path, &body)?).await?;
        assert!(status.is_success(), "{named}: {status} {answer}");
        let before = format!("/ehr/{EHR_ID}/co");
        assert_eq!(1, harness.received("POST", &before).await, "{named}");

        let number = SourceIdentifier::new(PATIENT_SYSTEM, "synthetic-number".into())?;
        let identity = harness.facade.settings().subject.identity();
        let asked = harness.received("POST", PIX_PATH).await;
        identity.recorded(&number, &OnBehalfOf::System).await?;
        let by_a_read = harness.received("POST", PIX_PATH).await - asked;
        assert_eq!(0, by_a_read, "{named}: a read is served what is kept");

        hand_on(&harness, Duration::ZERO).await;
        let (_, answer) = call(harness.app(), post(path, &another(&body)?)?).await?;
        assert_eq!(
            1,
            harness.received("POST", &before).await,
            "{named}: in the record of the one before: {answer}"
        );
        let next = format!("/ehr/{NEXT_EHR}/co");
        assert_eq!(
            1,
            harness.received("POST", &next).await,
            "{named}: {answer}"
        );
    }
    Ok(())
}

/// While the index does not answer, what is kept of the number decides nothing: the write is
/// refused as it is when nothing is kept, and the sender sends it again.
#[tokio::test]
async fn a_write_by_the_number_alone_is_refused_while_the_index_does_not_answer()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    for (named, path, body) in numbered() {
        let bed = confirmed::started().await?;
        let harness = harness_remembering(bed.cache().ok_or("a cache")?).await;
        mount_ehr(&harness.cdr).await;
        mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
        mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
        mount_holder(&harness.cdr, OTHER, 2).await;
        let (status, answer) = call(harness.app(), post(path, &body)?).await?;
        assert!(status.is_success(), "{named}: {status} {answer}");
        for path in [PDQ_PATH, PIX_PATH] {
            Mock::given(matchers::method("POST"))
                .and(matchers::path(path))
                .respond_with(ResponseTemplate::new(503))
                .with_priority(1)
                .mount(&harness.cdr)
                .await;
        }
        let (status, answer) = call(harness.app(), post(path, &another(&body)?)?).await?;
        assert_eq!(StatusCode::SERVICE_UNAVAILABLE, status, "{named}: {answer}");
        let stored = harness.received("POST", &format!("/ehr/{EHR_ID}/co")).await;
        assert_eq!(1, stored, "{named}: {answer}");
        assert!(!answer.to_string().contains("synthetic-number"), "{answer}");
    }
    Ok(())
}

/// Returns what the CDR was asked, in order, without the questions to the patient index.
async fn asked_of_the_cdr(harness: &Harness) -> Vec<String> {
    let requests = harness.cdr.received_requests().await.unwrap_or_default();
    let of_the_cdr = requests.iter().filter(|request| !is_of_the_index(request));
    of_the_cdr
        .map(|request| format!("{} {}", request.method, request.url))
        .collect()
}

/// The CDR records each read under the patient it is of, so it is asked nothing about the one
/// whose number it was: neither before the index answered, also when it is only slow, nor when it
/// does not answer.
#[tokio::test]
async fn a_write_by_the_number_alone_asks_the_cdr_nothing_of_the_one_before()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    for (named, path, body) in numbered() {
        for answered in [Some(Duration::ZERO), Some(Duration::from_millis(500)), None] {
            let bed = confirmed::started().await?;
            let harness = harness_remembering(bed.cache().ok_or("a cache")?).await;
            mount_ehr(&harness.cdr).await;
            mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
            mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
            mount_holder(&harness.cdr, OTHER, 2).await;
            let (status, answer) = call(harness.app(), post(path, &body)?).await?;
            assert!(status.is_success(), "{named}: {status} {answer}");
            let before = asked_of_the_cdr(&harness).await.len();
            if let Some(late) = answered {
                hand_on(&harness, late).await;
            } else {
                Mock::given(matchers::method("POST"))
                    .and(matchers::path(PDQ_PATH))
                    .respond_with(ResponseTemplate::new(503))
                    .with_priority(1)
                    .mount(&harness.cdr)
                    .await;
            }
            let (_, answer) = call(harness.app(), post(path, &another(&body)?)?).await?;
            let asked = asked_of_the_cdr(&harness).await.split_off(before);
            if answered.is_some() {
                assert!(!asked.is_empty(), "{named}: {answer}");
                let of_the_one_before = asked.iter().find(|one| one.contains(EHR_ID));
                assert_eq!(None, of_the_one_before, "{named}: {answer}");
            } else {
                assert_eq!(Vec::<String>::new(), asked, "{named}: {answer}");
            }
        }
    }
    Ok(())
}
