// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 to FHIR test tab over a `wiremock` bridge: the tab says
//! whether the bridge runs a face, posts a pasted message to the face's dry
//! run with each segment ended by a carriage return, and draws the Bundle,
//! the acknowledgment the listener would send, or a message the face cannot
//! read. A refusal the tab does not draw answers its own page.

use app::views::test_pages::{Hl7v2Ran, Hl7v2Transformed};
use ferrobridge_operator_api::hl7v2::{AckError, Acknowledgment, Refused, Today};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use std::collections::BTreeMap;
use wiremock::matchers::{body_string, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::mappings::{body, mount};
use crate::support::{Console, SESSION_COOKIE};

/// A synthetic message as an operator pastes it, one segment per line.
const PASTED: &str = "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20261219104500||ORU^R01^ORU_R01|SYN-1|P|2.5.1\nPID|1||synthetic-0001^^^&2.999.1&ISO^MR\n";

/// The same message as the face reads it.
const SEGMENTED: &str = "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20261219104500||ORU^R01^ORU_R01|SYN-1|P|2.5.1\rPID|1||synthetic-0001^^^&2.999.1&ISO^MR\r";

fn today() -> Today {
    Today {
        at: String::from("2026-12-19T10:45:00Z"),
        messages: 0,
        refused: 0,
        types: Vec::new(),
    }
}

#[tokio::test]
async fn the_tab_says_whether_the_bridge_runs_a_face() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/hl7v2",
        ResponseTemplate::new(200).set_body_json(today()),
    )
    .await;
    console
        .app
        .get("/test/hl7v2")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Test/Hl7v2")
        .equals("test.face", true)
        .equals("test.ran", serde_json::Value::Null);

    let without = Console::start().await.expect("the console starts");
    let (session, _) = without.sign_in().await.expect("the operator signs in");
    mount(
        &without.bridge,
        "GET",
        "/operator/hl7v2",
        refusal(404, "not-found"),
    )
    .await;
    without
        .app
        .get("/test/hl7v2")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("test.face", false);
}

#[tokio::test]
async fn a_mapped_message_goes_back_with_its_bundle_and_outcomes() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/hl7v2/transform"))
        .and(body_string(SEGMENTED))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"message_type":"ORU^R01","structure":"ORU_R01","version":"2.5.1","source":"synthetic-lab","outcomes":{"mapped":4},"bundle":{"resourceType":"Bundle","type":"message"}}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let ran = console
        .app
        .post("/test/hl7v2")
        .json(body(&[("message", PASTED)]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    ran.assert_status(303);
    ran.assert_redirect_to("/test/hl7v2");
    ran.assert_session_has(
        "hl7v2-ran",
        Hl7v2Ran::Transformed(Hl7v2Transformed {
            message_type: Some(String::from("ORU^R01")),
            structure: Some(String::from("ORU_R01")),
            version: Some(String::from("2.5.1")),
            source: Some(String::from("synthetic-lab")),
            refused: None,
            outcomes: BTreeMap::from([(String::from("mapped"), 4)]),
            bundle: Some(String::from(
                r#"{"resourceType":"Bundle","type":"message"}"#,
            )),
        }),
    );
}

#[tokio::test]
async fn a_refused_message_goes_back_with_the_acknowledgment_it_would_get() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/hl7v2/transform",
        ResponseTemplate::new(200).set_body_raw(
            r#"{"message_type":"ORU^R01","refused":{"code":"AR","errors":[{"location":"MSH[1]-4","code":"207","text":"No inbound source is configured for this sender."}]},"outcomes":{}}"#,
            "application/json",
        ),
    )
    .await;
    let ran = console
        .app
        .post("/test/hl7v2")
        .json(body(&[("message", PASTED)]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    ran.assert_session_has(
        "hl7v2-ran",
        Hl7v2Ran::Transformed(Hl7v2Transformed {
            message_type: Some(String::from("ORU^R01")),
            structure: None,
            version: None,
            source: None,
            refused: Some(Refused {
                code: Acknowledgment::Reject,
                errors: vec![AckError {
                    location: Some(String::from("MSH[1]-4")),
                    code: String::from("207"),
                    text: String::from("No inbound source is configured for this sender."),
                }],
            }),
            outcomes: BTreeMap::new(),
            bundle: None,
        }),
    );
}

#[tokio::test]
async fn a_message_with_no_readable_header_is_drawn_and_another_refusal_answers_its_page() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/hl7v2/transform",
        refusal(400, "bad-sample"),
    )
    .await;
    console
        .app
        .post("/test/hl7v2")
        .json(body(&[("message", "PID|1\n")]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("hl7v2-ran", Hl7v2Ran::BadSample);

    let without = Console::start().await.expect("the console starts");
    let (session, _) = without.sign_in().await.expect("the operator signs in");
    mount(
        &without.bridge,
        "POST",
        "/operator/hl7v2/transform",
        refusal(403, "not-permitted"),
    )
    .await;
    without
        .app
        .post("/test/hl7v2")
        .json(body(&[("message", PASTED)]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(403);
}

#[tokio::test]
async fn an_empty_message_is_refused_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/hl7v2/transform"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&console.bridge)
        .await;
    console
        .app
        .post("/test/hl7v2")
        .json(body(&[("message", "")]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(422);
}
