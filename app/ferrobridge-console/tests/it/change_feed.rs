// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The change feed over a `wiremock` bridge: the page draws the consumers
//! the bridge answers, a replay reaches the bridge with the operator's
//! reason and goes back with a notice, and a refusal answers its own page.

use ferrobridge_operator_api::events::{Consumer, Events, Source, State};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::connections::mount;
use crate::support::{ACCESS, Console, SESSION_COOKIE};

fn events() -> Events {
    Events {
        consumers: vec![Consumer {
            name: String::from("analytics"),
            source: Source::Ferroehr,
            reader: String::from("bridge-analytics"),
            positions: Vec::new(),
            state: State::Following,
            published: 3,
            last_published: None,
            last_error: None,
            parked: Vec::new(),
        }],
        topology: None,
    }
}

#[tokio::test]
async fn the_change_feed_draws_its_consumers() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/events",
        ResponseTemplate::new(200).set_body_json(events()),
    )
    .await;
    console
        .app
        .get("/connections/change-feed")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("ChangeFeed/Show")
        .equals("events.consumers.0.name", "analytics")
        .equals("events.consumers.0.state", "following")
        .equals("events.topology", serde_json::Value::Null);
}

#[tokio::test]
async fn a_refused_read_answers_its_page_never_an_empty_feed() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/events",
        refusal(403, "not-permitted"),
    )
    .await;
    console
        .app
        .get("/connections/change-feed")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

#[tokio::test]
async fn a_replay_names_its_reason_and_goes_back_with_a_notice() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/events/analytics/parked/7/retry"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(header("ferrobridge-reason", "the vocabulary is loaded"))
        .respond_with(ResponseTemplate::new(202))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let replayed = console
        .app
        .post("/connections/change-feed/analytics/parked/7/replay")
        .form([("reason", "the vocabulary is loaded")])
        .cookie(SESSION_COOKIE, &session)
        .await;
    replayed.assert_status(303);
    replayed.assert_session_has("notice", "event-replayed");
}

#[tokio::test]
async fn a_replay_of_an_event_no_longer_parked_is_a_notice() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/events/analytics/parked/7/retry",
        refusal(404, "not-found"),
    )
    .await;
    console
        .app
        .post("/connections/change-feed/analytics/parked/7/replay")
        .form([("reason", "why")])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "event-gone");
}

#[tokio::test]
async fn a_replay_without_a_reason_or_of_no_event_number_is_refused_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    console
        .app
        .post("/connections/change-feed/analytics/parked/7/replay")
        .json(std::collections::BTreeMap::from([("reason", "")]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(422);
    console
        .app
        .post("/connections/change-feed/analytics/parked/seven/replay")
        .form([("reason", "why")])
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
    let calls = console.bridge.received_requests().await.unwrap_or_default();
    assert!(
        calls
            .iter()
            .all(|call| !call.url.path().starts_with("/operator/events")),
        "no call reaches the bridge"
    );
}
