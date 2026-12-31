// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A `POST Patient` of a patient whom the CDR holds already and this server never stored
//! (#3899): `FerroEHR` stores a `PERSON` with the numbers of a patient when the patient index
//! announces them, before anybody registers them over FHIR. No specification governs this:
//! our own design. The set is the shipped `annex-x` and every person is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::search::identifier::IdentifierSearch;
use ferrobridge_server::facade::search::party::{PartyQueries, PartySearch};
use ferrohealth_telemetry::section::Rendering;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::facade_demographic_e2e::with_body;
use crate::facade_e2e::{app, call};
use crate::facade_party_meaning::{PARTY, facade_over, party};
use crate::facade_party_update::{STANDS, by_terms, coded, holding, node, standing, unversioned};
use crate::support::{self, PATIENT_SYSTEM, PSEUDONYM, PSEUDONYM_DOMAIN};

/// Another person of the CDR.
const OTHER: &str = "0d2f5c1e-7a55-4a0b-9a0e-3c1f6f2f9d11";

/// The number of the patient.
const NUMBER: &str = "SYN-0001";

/// A number of the patient that the sender of the create does not know.
const ELSEWHERE: (&str, &str) = ("urn:oid:2.999.40", "SYN-ELSEWHERE-7");

/// Returns the search for a `Patient` by a number and its system, as the book gives it.
fn searching() -> Result<PartySearch, Box<dyn Error>> {
    let query = "SELECT p/uid/value FROM PERSON p WHERE \
                 p/details[id2]/items[id3]/value/id = $identifier ORDER BY p/uid/value ASC";
    let system = "SELECT p/uid/value FROM PERSON p CONTAINS ELEMENT n[id3] WHERE \
                  n/value/id = $identifier AND n/value/issuer = $system \
                  ORDER BY p/uid/value ASC";
    let identifier = IdentifierSearch::new(query, Some(system))?;
    let queries = PartyQueries::new(Some(identifier), None);
    Ok(PartySearch::new(BTreeMap::from([(
        String::from("Patient"),
        queries,
    )])))
}

/// The person `FerroEHR` makes when the patient index announces a patient with `number` and
/// `pseudonym`: the reference to the health record, the numbers, and the one identity
/// `PARTY.identities` asks for (RM 1.1.0 Demographic IM), with no name in it.
fn fed(pseudonym: &str, number: &str) -> Value {
    let mut person = standing();
    let identifier = |(issuer, id): (&str, &str)| {
        let value = json!({"_type": "DV_IDENTIFIER", "issuer": issuer, "id": id});
        node("ELEMENT", "id3", json!({"value": value}))
    };
    let mut subject = person["details"]["items"][2].take();
    subject["value"]["issuer"] = json!(PSEUDONYM_DOMAIN);
    subject["value"]["id"] = json!(pseudonym);
    person["details"]["items"] = json!([
        subject,
        identifier((PATIENT_SYSTEM, number)),
        identifier(ELSEWHERE)
    ]);
    let unnamed = json!({
        "name": coded("at24", "Legal name"),
        "details": node("ITEM_TREE", "id7", json!({}))
    });
    person["identities"] = json!([node("PARTY_IDENTITY", "id6", unnamed)]);
    if let Some(members) = person.as_object_mut() {
        members.remove("contacts");
        members.remove("relationships");
    }
    person
}

/// The `Patient` a desk registers, with `number`.
fn patient(number: &str) -> Value {
    let kind = json!({"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/v2-0203",
        "code": "NI"
    }]});
    let identifier = json!([{"type": kind, "system": PATIENT_SYSTEM, "value": number}]);
    party(
        "Patient",
        &json!({"identifier": identifier, "birthDate": "1966-04-05"}),
    )
}

/// Returns `facade` with the search for a number.
fn asking(facade: Arc<Facade>) -> Result<Arc<Facade>, Box<dyn Error>> {
    let facade = Arc::into_inner(facade).ok_or("one handle")?;
    Ok(Arc::new(facade.with_party_search(Some(searching()?))))
}

/// The facade over a CDR that holds `person` as [`PARTY`], answers a query with `answer` and
/// stores whom it is sent as [`OTHER`].
async fn over(
    person: &Value,
    answer: ResponseTemplate,
) -> Result<(Arc<Facade>, MockServer), Box<dyn Error>> {
    let (facade, cdr) = holding(person).await?;
    Mock::given(method("POST"))
        .and(path("/query/aql"))
        .respond_with(answer)
        .mount(&cdr)
        .await;
    let stored = format!("\"{OTHER}::ferrobridge.test::1\"");
    Mock::given(method("POST"))
        .and(path("/demographic/person"))
        .respond_with(ResponseTemplate::new(204).insert_header("ETag", stored))
        .mount(&cdr)
        .await;
    Ok((asking(facade)?, cdr))
}

/// The answer of a query that names `parties`.
fn rows(parties: &[&str]) -> ResponseTemplate {
    let rows: Vec<Value> = (parties.iter())
        .map(|party| json!([format!("{party}::ferrobridge.test::1")]))
        .collect();
    ResponseTemplate::new(200).set_body_json(json!({
        "q": "synthetic",
        "columns": [{"name": "uid", "path": "/uid/value"}],
        "rows": rows
    }))
}

/// Sends the create of the patient with `number`.
async fn create(facade: &Arc<Facade>, number: &str) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let mut request = with_body(Method::POST, "/fhir/Patient", &patient(number), None)?;
    let prefer = http::HeaderValue::from_static("return=representation");
    request.headers_mut().insert("prefer", prefer);
    call(app(facade), request).await
}

/// Returns each request the CDR got to write a person.
async fn written(cdr: &MockServer) -> Vec<wiremock::Request> {
    let asked = cdr.received_requests().await.unwrap_or_default();
    let is_write = |request: &wiremock::Request| {
        request.method != Method::GET && request.url.path().starts_with("/demographic/")
    };
    asked.into_iter().filter(is_write).collect()
}

/// Returns each number `person` holds in its details, with who gave it out.
fn numbers(person: &Value) -> Vec<(&str, &str)> {
    let items = person["details"]["items"].as_array();
    items
        .into_iter()
        .flatten()
        .filter_map(|item| {
            Some((
                item["value"]["issuer"].as_str()?,
                item["value"]["id"].as_str()?,
            ))
        })
        .collect()
}

/// The person of the feed gets the name and keeps the reference to the health record and each
/// number, and nobody is stored beside them. The same create again is the `409` of every
/// patient who is stored.
#[tokio::test]
async fn a_patient_the_index_announced_first_is_one_person() -> Result<(), Box<dyn Error>> {
    let (facade, cdr) = over(&fed(PSEUDONYM, NUMBER), rows(&[PARTY])).await?;
    let (status, answer) = create(&facade, NUMBER).await?;
    assert_eq!(StatusCode::CREATED, status, "{answer}");
    assert_eq!(PARTY, answer["id"], "{answer}");
    assert_eq!("Wolderink", answer["name"][0]["family"], "{answer}");
    let sent = written(&cdr).await;
    let [only] = sent.as_slice() else {
        return Err(format!("{} writes of a person", sent.len()).into());
    };
    assert_eq!(Method::PUT, only.method);
    let over = only.headers.get("if-match").ok_or("it names a version")?;
    assert!(over.to_str()?.contains(STANDS), "{over:?}");
    let person: Value = serde_json::from_slice(&only.body)?;
    let mut held = numbers(&person);
    held.sort_unstable();
    let mut expected = vec![
        (PATIENT_SYSTEM, NUMBER),
        ELSEWHERE,
        (PSEUDONYM_DOMAIN, PSEUDONYM),
    ];
    expected.sort_unstable();
    assert_eq!(expected, held, "{person}");
    let identities = person["identities"].as_array().ok_or("identities")?;
    assert_eq!(1, identities.len(), "the one without a name goes: {person}");

    let (status, answer) = create(&facade, NUMBER).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{answer}");
    assert_eq!(1, written(&cdr).await.len(), "nothing more is written");
    Ok(())
}

/// Somebody who says who they are may be another person, whose number was typed wrongly.
#[tokio::test]
async fn a_person_who_says_who_they_are_is_left_to_the_desk() -> Result<(), Box<dyn Error>> {
    let mut named = fed(PSEUDONYM, NUMBER);
    named["identities"] = standing()["identities"].take();
    let mut born = fed(PSEUDONYM, NUMBER);
    let birth = standing()["details"]["items"][1].take();
    born["details"]["items"]
        .as_array_mut()
        .ok_or("items")?
        .push(birth);
    for person in [named, born, standing_with_pseudonym()] {
        let (facade, cdr) = over(&person, rows(&[PARTY])).await?;
        let (status, answer) = create(&facade, NUMBER).await?;
        assert_eq!(StatusCode::CONFLICT, status, "{answer}");
        let said = answer.to_string();
        assert!(said.contains(&format!("Patient/{PARTY}")), "{said}");
        assert!(said.contains("compare the name"), "{said}");
        assert!(written(&cdr).await.is_empty(), "nothing is written");
    }
    Ok(())
}

/// [`standing`] with the pseudonym of the patient.
fn standing_with_pseudonym() -> Value {
    let mut person = standing();
    person["details"]["items"][2]["value"]["issuer"] = json!(PSEUDONYM_DOMAIN);
    person["details"]["items"][2]["value"]["id"] = json!(PSEUDONYM);
    person
}

/// The operator is told both persons, in the answer and in the log, and no number.
#[test]
fn two_persons_with_the_number_are_refused_and_named() {
    let logs = support::Logs::default();
    let capture = support::subscriber(Rendering::Json, "info", false, logs.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let case = async {
        let (facade, cdr) = over(&fed(PSEUDONYM, NUMBER), rows(&[PARTY, OTHER])).await?;
        let mut other = standing();
        other["uid"]["value"] = json!(format!("{OTHER}::ferrobridge.test::1"));
        Mock::given(method("GET"))
            .and(path(format!("/demographic/person/{OTHER}")))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", format!("\"{OTHER}::ferrobridge.test::1\""))
                    .set_body_json(by_terms(other)),
            )
            .mount(&cdr)
            .await;
        let (status, answer) = create(&facade, NUMBER).await?;
        assert_eq!(StatusCode::CONFLICT, status, "{answer}");
        assert_eq!("multiple-matches", answer["issue"][0]["code"], "{answer}");
        assert!(written(&cdr).await.is_empty(), "nothing is written");
        Ok::<_, Box<dyn Error>>(answer.to_string())
    };
    let said = tracing::subscriber::with_default(capture, || runtime.block_on(case))
        .expect("the case runs");
    let logged = logs.text();
    for party in [PARTY, OTHER] {
        assert!(said.contains(party), "{said}");
        assert!(logged.contains(party), "{logged}");
    }
    for number in [NUMBER, ELSEWHERE.1, PSEUDONYM] {
        assert!(!said.contains(number), "{said}");
        assert!(!logged.contains(number), "{logged}");
    }
}

/// A question the CDR does not answer, and one it refuses, say nothing of the patient.
#[tokio::test]
async fn a_question_without_an_answer_stores_nobody() -> Result<(), Box<dyn Error>> {
    for (refused, expected) in [
        (503, StatusCode::BAD_GATEWAY),
        (400, StatusCode::NOT_IMPLEMENTED),
    ] {
        let answer = ResponseTemplate::new(refused).set_body_json(json!({"message": "synthetic"}));
        let (facade, cdr) = over(&fed(PSEUDONYM, NUMBER), answer).await?;
        let (status, answer) = create(&facade, NUMBER).await?;
        assert_eq!(expected, status, "{refused}: {answer}");
        assert!(!answer.to_string().contains(NUMBER), "{answer}");
        assert!(written(&cdr).await.is_empty(), "{refused}: nothing written");
    }
    Ok(())
}

/// The number went to somebody else at the patient index, and the CDR has not heard yet.
#[tokio::test]
async fn a_person_of_another_pseudonym_is_not_the_patient() -> Result<(), Box<dyn Error>> {
    let person = fed("synthetic-pseudonym-of-another", NUMBER);
    let (facade, cdr) = over(&person, rows(&[PARTY])).await?;
    let (status, answer) = create(&facade, NUMBER).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{answer}");
    assert!(answer.to_string().contains("somebody else"), "{answer}");
    assert!(written(&cdr).await.is_empty(), "nothing is written");
    Ok(())
}

/// Without a person there the create costs one question more than it did, and no other call.
#[tokio::test]
async fn a_patient_nobody_knows_costs_one_question() -> Result<(), Box<dyn Error>> {
    let (facade, cdr) = over(&fed(PSEUDONYM, NUMBER), rows(&[])).await?;
    let (status, answer) = create(&facade, NUMBER).await?;
    assert_eq!(StatusCode::CREATED, status, "{answer}");
    assert_eq!(OTHER, answer["id"], "{answer}");
    let asked = cdr.received_requests().await.unwrap_or_default();
    let of_the_cdr: Vec<(&str, &str)> = asked
        .iter()
        .map(|request| (request.method.as_str(), request.url.path()))
        .filter(|(_, path)| !path.starts_with("/pix"))
        .collect();
    assert_eq!(
        vec![("POST", "/query/aql"), ("POST", "/demographic/person")],
        of_the_cdr
    );
    Ok(())
}

/// Against the reference CDR, behind the `FERROBRIDGE_E2E` gate: the person of the feed is
/// there first, and after the create the CDR finds one person with the number.
#[tokio::test]
async fn the_reference_cdr_holds_one_person_after_the_create() -> Result<(), Box<dyn Error>> {
    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let number = "SYN-3899";
    let cdr = ferrobridge_testkit::containers::cdr().await?;
    let identity = MockServer::start().await;
    let facade = asking(facade_over(cdr.base_url(), &identity).await?)?;
    let client = reqwest::Client::new();
    let stored = client
        .post(format!("{}/demographic/person", cdr.base_url()))
        .header("Content-Type", "application/json")
        .header("Prefer", "return=representation")
        .body(unversioned(fed(PSEUDONYM, number)).to_string())
        .send()
        .await?;
    let status = stored.status();
    let stored: Value = stored.json().await?;
    assert_eq!(StatusCode::CREATED, status, "{stored}");
    let uid = stored["uid"]["value"].as_str().ok_or("a uid")?;
    let id = uid.split("::").next().ok_or("an id")?;

    let (status, answer) = create(&facade, number).await?;
    assert_eq!(StatusCode::CREATED, status, "{answer}");
    assert_eq!(id, answer["id"], "{answer}");

    let found = client
        .post(format!("{}/query/aql", cdr.base_url()))
        .json(&json!({
            "q": "SELECT p/uid/value FROM PERSON p CONTAINS ELEMENT n[id3] \
                  WHERE n/value/id = $id AND n/value/issuer = $issuer",
            "query_parameters": {"id": number, "issuer": PATIENT_SYSTEM}
        }))
        .send()
        .await?;
    let found: Value = found.json().await?;
    assert_eq!(Some(1), found["rows"].as_array().map(Vec::len), "{found}");
    let held = client
        .get(format!("{}/demographic/person/{id}", cdr.base_url()))
        .send()
        .await?;
    let held: Value = held.json().await?;
    assert!(
        numbers(&held).contains(&(PSEUDONYM_DOMAIN, PSEUDONYM)),
        "the record subject stands: {held}"
    );
    assert!(
        held["identities"].to_string().contains("Wolderink"),
        "{held}"
    );
    Ok(())
}
