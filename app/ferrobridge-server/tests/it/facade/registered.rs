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

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use ferrobridge_operator_api::failures::{Lane, State};
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::search::identifier::IdentifierSearch;
use ferrobridge_server::facade::search::party::{PartyQueries, PartySearch};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_testkit::containers;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Respond, ResponseTemplate};

use super::demographic::patient;
use super::search::party::{UID, facade_beside, own_client, searching};
use super::{app_over, call, raw, settings};

/// Returns the search for a `Patient` by a number and its system too.
pub(in crate::facade) fn searching_by_system() -> PartySearch {
    let query = "SELECT p/uid/value FROM PERSON p WHERE \
                 p/details[at0001]/items[at0002]/value/id = $identifier";
    let system = "SELECT p/uid/value FROM PERSON p WHERE \
                  p/details[at0001]/items[at0002]/value/id = $identifier AND \
                  p/details[at0001]/items[at0002]/value/issuer = $system";
    let identifier = IdentifierSearch::new(query, Some(system))
        .expect("the queries bind the identifier and the system");
    PartySearch::new(BTreeMap::from([(
        String::from("Patient"),
        PartyQueries::new(Some(identifier), None),
    )]))
}

/// Longer than any call of a create can run.
const LATER: Duration = Duration::from_mins(6);

/// The person a CDR holds, when it does.
#[derive(Clone, Default)]
struct Holds(Arc<Mutex<Option<Value>>>);

impl Holds {
    /// Returns the person.
    fn get(&self) -> Option<Value> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Has the CDR hold `person`.
    fn set(&self, person: Option<Value>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = person;
    }
}

/// A CDR that stores the person [`UID`], finds them by any number once it did, and gives
/// them until they are deleted.
struct Cdr {
    /// The server.
    server: MockServer,
    /// The person it holds.
    holds: Holds,
}

/// Answers a create, after which the CDR holds the person when `stores` says so.
struct Creates {
    /// The person it holds.
    holds: Holds,
    /// Whether the create stores them.
    stores: bool,
    /// The answer.
    answer: ResponseTemplate,
}

impl Respond for Creates {
    fn respond(&self, request: &wiremock::Request) -> ResponseTemplate {
        if self.stores {
            let mut person: Value =
                serde_json::from_slice(&request.body).expect("the person is JSON");
            person["uid"] = json!({
                "_type": "OBJECT_VERSION_ID", "value": format!("{UID}::synthetic.example::1")
            });
            self.holds.set(Some(person));
        }
        self.answer.clone()
    }
}

impl Cdr {
    /// Returns a CDR that holds nobody and stores whom it is sent.
    async fn start() -> Self {
        let server = MockServer::start().await;
        let holds = Holds::default();
        let seen = holds.clone();
        Mock::given(method("POST"))
            .and(path("/query/aql"))
            .respond_with(move |_: &wiremock::Request| {
                let rows = if seen.get().is_some() {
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
        let seen = holds.clone();
        Mock::given(method("GET"))
            .and(path(format!("/demographic/person/{UID}")))
            .respond_with(move |_: &wiremock::Request| {
                if let Some(person) = seen.get() {
                    ResponseTemplate::new(200)
                        .insert_header("Content-Type", "application/json")
                        .insert_header("ETag", format!("\"{UID}::synthetic.example::1\""))
                        .set_body_json(person)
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
            holds: self.holds.clone(),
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

    /// Refuses a query with `status`, `times` times.
    async fn refusing(&self, status: u16, times: u64) {
        Mock::given(method("POST"))
            .and(path("/query/aql"))
            .respond_with(
                ResponseTemplate::new(status).set_body_json(json!({ "message": "synthetic" })),
            )
            .up_to_n_times(times)
            .with_priority(1)
            .mount(&self.server)
            .await;
    }

    /// Returns a replica over `store`, which searches for a `Patient` as `search` says.
    async fn replica(
        &self,
        store: &Arc<MemoryStore>,
        search: Option<PartySearch>,
    ) -> Result<Arc<Facade>, Box<dyn Error>> {
        let settings = crate::support::served_identity(&self.server, settings()).await;
        let client = own_client(&self.server)?;
        facade_beside(&self.server, client, search, (store, settings)).await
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
        let one = cdr.replica(&store, Some(searching(&["Patient"]))).await?;
        let other = cdr.replica(&store, Some(searching(&["Patient"]))).await?;
        let (left, right) = tokio::join!(create(&one, condition), create(&other, condition));
        let mut answers = [left?, right?];
        answers.sort_by_key(|(status, _)| *status != StatusCode::CREATED);
        let [(first, stored), (then, answer)] = answers;
        assert_eq!(StatusCode::CREATED, first, "{condition}: {stored}");
        assert_eq!(second, then, "{condition}: {answer}");
        assert!(
            then == StatusCode::OK || answer.to_string().contains(UID),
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
    let facade = cdr.replica(&Arc::default(), None).await?;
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

/// Sends the first create to a replica over `store` that searches as `search` says. The CDR
/// gives no usable answer, and stores the person when `stores` says so.
async fn unanswered(
    cdr: &Cdr,
    (store, search): (&Arc<MemoryStore>, Option<PartySearch>),
    stores: bool,
) -> Result<Arc<Facade>, Box<dyn Error>> {
    cdr.creating(stores, ResponseTemplate::new(503), Some(1))
        .await;
    let facade = cdr.replica(store, search).await?;
    let (status, body) = create(&facade, false).await?;
    assert!(status.is_server_error(), "{status}: {body}");
    let said = body.to_string();
    assert!(said.contains("may have stored the patient"), "{said}");
    assert!(said.contains("subject.identifier"), "care goes on: {said}");
    Ok(facade)
}

/// Somebody the search finds is an answer at once. The desk compares before it uses them,
/// since a number can be typed wrongly, and is never told to change them.
#[tokio::test]
async fn a_patient_who_was_stored_without_an_answer_is_found_at_once() -> Result<(), Box<dyn Error>>
{
    let cdr = Cdr::start().await;
    let store = Arc::new(MemoryStore::default());
    unanswered(&cdr, (&store, Some(searching_by_system())), true).await?;
    let other = cdr.replica(&store, Some(searching_by_system())).await?;
    let (status, body) = create(&other, false).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    let said = body["issue"][0]["diagnostics"].as_str().unwrap_or_default();
    assert!(said.contains(&format!("Patient/{UID}")), "{said}");
    assert!(said.contains("compare the name"), "{said}");
    assert_eq!(1, cdr.sent().await);
    Ok(())
}

/// Nobody is an answer only once no call can still store them.
#[tokio::test]
async fn a_patient_nobody_finds_is_stored_once_no_call_can_still_run() -> Result<(), Box<dyn Error>>
{
    let cdr = Cdr::start().await;
    let store = Arc::new(MemoryStore::default());
    let facade = unanswered(&cdr, (&store, Some(searching_by_system())), false).await?;
    let request = Request::post("/fhir/Patient")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(patient().to_string()))?;
    let early = raw(app_over(&facade), request).await?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, early.status());
    let wait: u64 = early
        .headers()
        .get(header::RETRY_AFTER)
        .ok_or("it says when to send it again")?
        .to_str()?
        .parse()?;
    assert!((1..=300).contains(&wait), "{wait}");
    store.grow_older(LATER)?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(2, cdr.sent().await);
    Ok(())
}

/// Without a search, with one that takes no system, and with one the CDR does not serve, the
/// bridge cannot find out. It says so, points to no queue it does not have, and stores nobody.
/// A number without its system is never asked for: it is that of a stranger elsewhere too.
#[tokio::test]
async fn a_create_nobody_can_look_for_stores_nobody_again() -> Result<(), Box<dyn Error>> {
    for (search, refused) in [
        (None, false),
        (Some(searching(&["Patient"])), false),
        (Some(searching_by_system()), true),
    ] {
        let cdr = Cdr::start().await;
        if refused {
            cdr.refusing(400, 9).await;
        }
        let store = Arc::new(MemoryStore::default());
        let facade = unanswered(&cdr, (&store, search), true).await?;
        store.grow_older(LATER)?;
        let (status, body) = create(&facade, false).await?;
        assert_eq!(StatusCode::CONFLICT, status, "{refused}: {body}");
        let said = body.to_string();
        assert!(said.contains("got no answer"), "{said}");
        assert!(said.contains("`PUT`"), "the way out: {said}");
        assert!(said.contains("subject.identifier"), "care goes on: {said}");
        assert!(!said.contains("failures queue"), "there is none: {said}");
        assert_eq!(1, cdr.sent().await);
    }
    Ok(())
}

/// A CDR that is away for a moment is asked again by the next create.
#[tokio::test]
async fn a_search_that_fails_for_a_moment_is_asked_again() -> Result<(), Box<dyn Error>> {
    let cdr = Cdr::start().await;
    let store = Arc::new(MemoryStore::default());
    let facade = unanswered(&cdr, (&store, Some(searching_by_system())), true).await?;
    store.grow_older(LATER)?;
    // The client asks a query that failed again by itself.
    cdr.refusing(503, 1000).await;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::BAD_GATEWAY, status, "{body}");
    assert_eq!(1, cdr.sent().await, "nobody is stored twice");
    Ok(())
}

/// The entry stands in the queue when the answer fails to come, before anybody tries again.
/// Once a person closed it the next create runs.
#[tokio::test]
async fn a_create_without_an_answer_waits_for_a_person_in_the_queue() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let state = crate::store::open_sealed(postgres.url(), crate::store::KEY_B).await?;
    let queue = Arc::new(Queue::new(state.pool().clone()));
    let cdr = Cdr::start().await;
    cdr.creating(false, ResponseTemplate::new(503), Some(1))
        .await;
    let store = Arc::new(MemoryStore::default());
    let facade = cdr.replica(&store, None).await?;
    let facade = Arc::into_inner(facade).ok_or("one handle")?;
    let facade = Arc::new(facade.with_failures(Arc::clone(&queue)));
    let (status, body) = create(&facade, false).await?;
    assert!(status.is_server_error(), "{status}: {body}");
    let open = Filter {
        states: vec![State::NeedsDecision],
        lane: Some(Lane::FhirFacade),
        mapping: None,
        reason_code: Some(String::from("a-create-got-no-answer")),
        offset: 0,
        limit: 10,
    };
    assert_eq!(1, queue.page(&open).await?.total, "it is listed at once");

    store.grow_older(LATER)?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    assert!(body.to_string().contains("failures queue"), "{body}");
    let page = queue.page(&open).await?;
    assert_eq!(1, page.total, "and once");
    let entry = page.failures.first().ok_or("the entry")?;
    sqlx::query("UPDATE failure SET state = 'dismissed' WHERE id = $1")
        .bind(i64::try_from(entry.id)?)
        .execute(state.pool())
        .await?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    Ok(())
}

/// A create the CDR refused stored nobody, so the next one runs at once.
#[tokio::test]
async fn a_refused_create_does_not_hold_the_patient() -> Result<(), Box<dyn Error>> {
    let cdr = Cdr::start().await;
    let refused = ResponseTemplate::new(422).set_body_json(json!({ "message": "synthetic" }));
    cdr.creating(false, refused, Some(1)).await;
    let facade = cdr.replica(&Arc::default(), None).await?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    Ok(())
}

#[tokio::test]
async fn a_patient_who_was_deleted_can_be_stored_again() -> Result<(), Box<dyn Error>> {
    let cdr = Cdr::start().await;
    let facade = cdr.replica(&Arc::default(), None).await?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    cdr.holds.set(None);
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(2, cdr.sent().await);
    Ok(())
}

/// To the bridge itself a `404` says that the CDR lost them, as one that was restored does.
#[tokio::test]
async fn a_patient_the_cdr_lost_can_be_stored_again() -> Result<(), Box<dyn Error>> {
    let cdr = Cdr::start().await;
    let facade = cdr.replica(&Arc::default(), None).await?;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    Mock::given(method("GET"))
        .and(path(format!("/demographic/person/{UID}")))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
        .mount(&cdr.server)
        .await;
    let (status, body) = create(&facade, false).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!(2, cdr.sent().await);
    Ok(())
}
