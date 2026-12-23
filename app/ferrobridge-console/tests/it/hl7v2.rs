// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face over a `wiremock` bridge: the page draws today's
//! messages, the concept maps, the listener and its `[hl7v2]` keys, a
//! bridge that runs no face draws none, and a refusal answers its own page.

use ferrobridge_operator_api::connections::Kind;
use ferrobridge_operator_api::hl7v2::{ConceptMaps, MessageType, Today};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::ResponseTemplate;

use crate::connections::{configuration, detail, mount};
use crate::support::{Console, SESSION_COOKIE};

fn today() -> Today {
    Today {
        at: String::from("2026-12-19T10:45:00Z"),
        messages: 12,
        refused: 1,
        types: vec![MessageType {
            r#type: Some(String::from("ADT^A08")),
            accepted: 11,
            refused: 1,
            last: Some(String::from("2026-12-19T10:42:00Z")),
        }],
    }
}

#[tokio::test]
async fn the_face_draws_today_the_maps_and_the_listener_without_a_check_detail() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let bridge = &console.bridge;
    mount(
        bridge,
        "GET",
        "/operator/hl7v2",
        ResponseTemplate::new(200).set_body_json(today()),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/hl7v2/concept-maps",
        ResponseTemplate::new(200).set_body_json(ConceptMaps {
            counted_since: String::from("2026-12-19T00:00:00Z"),
            maps: Vec::new(),
        }),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/connections/hl7v2-listener",
        ResponseTemplate::new(200).set_body_json(detail(
            "hl7v2-listener",
            Kind::Hl7v2Listener,
            "hl7v2",
            &[],
        )),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/configuration",
        ResponseTemplate::new(200).set_body_json(configuration()),
    )
    .await;
    let shown = console
        .app
        .get("/connections/hl7v2")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown.assert_dont_see("slow to answer");
    shown
        .assert_inertia()
        .component("Hl7v2/Show")
        .equals("today.refused", 1)
        .equals("today.types.0.type", "ADT^A08")
        .equals("maps.counted_since", "2026-12-19T00:00:00Z")
        .equals("connection.connection.id", "hl7v2-listener")
        .equals("facts.entries", Vec::<String>::new());
}

#[tokio::test]
async fn a_bridge_that_runs_no_face_draws_none() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let bridge = &console.bridge;
    for at in [
        "/operator/hl7v2",
        "/operator/hl7v2/concept-maps",
        "/operator/connections/hl7v2-listener",
    ] {
        mount(bridge, "GET", at, refusal(404, "not-found")).await;
    }
    mount(
        bridge,
        "GET",
        "/operator/configuration",
        ResponseTemplate::new(200).set_body_json(configuration()),
    )
    .await;
    console
        .app
        .get("/connections/hl7v2")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("today", serde_json::Value::Null)
        .equals("maps", serde_json::Value::Null)
        .equals("connection", serde_json::Value::Null);
}

#[tokio::test]
async fn a_refused_read_answers_its_page_never_an_empty_face() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let bridge = &console.bridge;
    mount(
        bridge,
        "GET",
        "/operator/hl7v2",
        refusal(403, "not-permitted"),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/hl7v2/concept-maps",
        refusal(403, "not-permitted"),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/connections/hl7v2-listener",
        refusal(403, "not-permitted"),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/configuration",
        ResponseTemplate::new(200).set_body_json(configuration()),
    )
    .await;
    console
        .app
        .get("/connections/hl7v2")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}
