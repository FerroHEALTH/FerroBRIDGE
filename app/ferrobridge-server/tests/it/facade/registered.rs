// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One patient is stored as one person, whatever creates of them arrive: two at one
//! moment, over two replicas of one state store, and one that is sent again because its
//! answer was lost. No specification governs this: our own design, beside the conditional
//! create of R4 (<https://hl7.org/fhir/R4/http.html#ccreate>).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::body::Body;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::identity::store::MemoryStore;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

use super::demographic::{patient, person};
use super::search::party::{UID, facade_beside, own_client, searching};
use super::{app_over, call};

/// Longer than any call of a create can run.
const LATER: Duration = Duration::from_mins(6);

/// A CDR that stores the person [`UID`], finds them by any number once it did, and gives
/// them until they are deleted.
struct Cdr {
    /// The server.
    server: MockServer,
    /// Whether it holds the person.
    holds: Arc<AtomicBool>,
}

/// Answers a create, after which the CDR holds the person when `stores` says so.
struct Creates {
    /// Whether it holds the person.
    holds: Arc<AtomicBool>,
    /// Whether the create stores them.
    stores: bool,
    /// The answer.
    answer: ResponseTemplate,
}

impl Respond for Creates {
    fn respond(&self, _request: &wiremock::Request) -> ResponseTemplate {
        if self.stores {
            self.holds.store(true, Ordering::SeqCst);
        }
        self.answer.clone()
    }
}

impl Cdr {
    /// Returns a CDR that holds nobody and stores whom it is sent.
    async fn start() -> Self {
        let server = MockServer::start().await;
        let holds = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&holds);
        Mock::given(method("POST"))
            .and(path("/query/aql"))
            .respond_with(move |_: &wiremock::Request| {
                let rows = if seen.load(Ordering::SeqCst) {
                    json!([[format!("{UID}::synthetic.example::1")]])
                } else {
                    json!([])
                };
                ResponseTemplate::new(200).set_body_json(json!({
                    "q": "synthetic",
                    "columns": [{ "name": "uid", "path": "/uid/value" }],
                    "rows": rows
                }))
            })
            .mount(&server)
            .await;
        let seen = Arc::clone(&holds);
        Mock::given(method("GET"))
            .and(path(format!("/demographic/person/{UID}")))
            .respond_with(move |_: &wiremock::Request| {
                if seen.load(Ordering::SeqCst) {
                    ResponseTemplate::new(200)
                        .insert_header("Content-Type", "application/json")
                        .insert_header("ETag", format!("\"{UID}::synthetic.example::1\""))
                        .set_body_json(person(1))
                } else {
                    ResponseTemplate::new(204)
                }
            })
            .mount(&server)
            .await;
        let cdr = Self { server, holds };
        let stored = ResponseTemplate::new(204)
            .insert_header("ETag", format!("\"{UID}::synthetic.example::1\""));
        cdr.creating(true, stored, None).await;
        cdr
    }

    /// Answers a create with `answer`, and stores the person when `stores` says so, `times`
    /// times at most.
    async fn creating(&self, stores: bool, answer: ResponseTemplate, times: Option<u64>) {
        let creates = Creates {
            holds: Arc::clone(&self.holds),
            stores,
            answer,
        };
        let mock = Mock::given(method("POST"))
            .and(path("/demographic/person"))
            .respond_with(creates);
        match times {
            Some(times) => mock.up_to_n_times(times).with_priority(1),
            None => mock,
        }
        .mount(&self.server)
        .await;
    }

    /// Returns a replica over `store`, which searches for a `Patient` when `searches`.
    async fn replica(
        &self,
        store: &Arc<MemoryStore>,
        searches: bool,
    ) -> Result<Arc<Facade>, Box<dyn Error>> {
        let search = searches.then(|| searching(&["Patient"]));
        facade_beside(&self.server, own_client(&self.server)?, search, store).await
    }

    /// Returns how many persons the CDR was sent.
    async fn sent(&self) -> usize {
        let requests = self.server.received_requests().await.unwrap_or_default();
        (requests.iter())
            .filter(|request| request.method == http::Method::POST)
            .filter(|request| request.url.path() == "/demographic/person")
            .count()
    }
}

/// Sends the create of the one patient to `facade`, with `If-None-Exist` when `condition`.
async fn create(
    facade: &Arc<Facade>,
    condition: bool,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let mut request =
        Request::post("/fhir/Patient").header(header::CONTENT_TYPE, "application/fhir+json");
    if condition {
        request = request.header("If-None-Exist", "identifier=synthetic-1");
    }
    call(
        app_over(facade),
        request.body(Body::from(patient().to_string()))?,
    )
    .await
}

#[tokio::test]
async fn of_two_creates_at_one_moment_one_person_is_stored() -> Result<(), Box<dyn Error>> {
    for (condition, second) in [(false, StatusCode::CONFLICT), (true, StatusCode::OK)] {
        let cdr = Cdr::start().await;
        let store = Arc::new(MemoryStore::default());
        let one = cdr.replica(&store, true).await?;
        let other = cdr.replica(&store, true).await?;
        let (left, right) = tokio::join!(create(&one, condition), create(&other, condition));
        let mut answers = [left?, right?];
        answers.sort_by_key(|(status, _)| *status != StatusCode::CREATED);
        let [(first, stored), (then, answer)] = answers;
        assert_eq!(StatusCode::CREATED, first, "{condition}: {stored}");
        assert_eq!(second, then, "{condition}: {answer}");
        assert!(
            answer.to_string().contains(UID),
            "it names who is stored: {answer}"
        );
        assert_eq!(1, cdr.sent().await, "{condition}: one person is sent");
    }
    Ok(())
}

/// The sender never saw the `201`, and sends the same again.
#[tokio::test]
async fn a_create_sent_again_after_its_answer_was_lost_stores_nobody() -> Result<(), Box<dyn Error>>
{
    let cdr = Cdr::start().await;
    let facade = cdr.replica(&Arc::default(), false).await?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    assert_eq!("duplicate", body["issue"][0]["code"], "{body}");
    let said = body["issue"][0]["diagnostics"].as_str().unwrap_or_default();
    assert!(said.contains(&format!("Patient/{UID}")), "{said}");
    assert_eq!(1, cdr.sent().await);
    Ok(())
}

/// The CDR gives no usable answer to the first create. Once no call can still run, the
/// next one looks for the number of the patient: it stores nobody twice, and stores them
/// when the first did not.
#[tokio::test]
async fn a_create_the_cdr_did_not_answer_is_looked_for_before_the_next()
-> Result<(), Box<dyn Error>> {
    for (stores, then, sent) in [
        (true, StatusCode::CONFLICT, 1),
        (false, StatusCode::CREATED, 2),
    ] {
        let cdr = Cdr::start().await;
        cdr.creating(stores, ResponseTemplate::new(503), Some(1))
            .await;
        let store = Arc::new(MemoryStore::default());
        let facade = cdr.replica(&store, true).await?;
        let (status, body) = create(&facade, false).await?;
        assert!(status.is_server_error(), "{status}: {body}");
        assert!(body.to_string().contains("after five minutes"), "{body}");
        store.grow_older(LATER)?;
        let other = cdr.replica(&store, true).await?;
        let (status, body) = create(&other, false).await?;
        assert_eq!(then, status, "{stores}: {body}");
        assert_eq!(sent, cdr.sent().await, "{stores}");
    }
    Ok(())
}

/// Without a search the bridge cannot find out, so it says so and stores nobody.
#[tokio::test]
async fn a_create_nobody_can_look_for_stores_nobody_again() -> Result<(), Box<dyn Error>> {
    let cdr = Cdr::start().await;
    cdr.creating(true, ResponseTemplate::new(503), Some(1))
        .await;
    let store = Arc::new(MemoryStore::default());
    let facade = cdr.replica(&store, false).await?;
    let (status, body) = create(&facade, false).await?;
    assert!(status.is_server_error(), "{status}: {body}");
    store.grow_older(LATER)?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    assert!(body.to_string().contains("got no answer"), "{body}");
    assert_eq!(1, cdr.sent().await);
    Ok(())
}

/// A create the CDR refused stored nobody, so the next one runs at once.
#[tokio::test]
async fn a_refused_create_does_not_hold_the_patient() -> Result<(), Box<dyn Error>> {
    let cdr = Cdr::start().await;
    let refused = ResponseTemplate::new(422).set_body_json(json!({ "message": "synthetic" }));
    cdr.creating(false, refused, Some(1)).await;
    let facade = cdr.replica(&Arc::default(), false).await?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    Ok(())
}

#[tokio::test]
async fn a_patient_who_was_deleted_can_be_stored_again() -> Result<(), Box<dyn Error>> {
    let cdr = Cdr::start().await;
    let facade = cdr.replica(&Arc::default(), false).await?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    cdr.holds.store(false, Ordering::SeqCst);
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(2, cdr.sent().await);
    Ok(())
}
