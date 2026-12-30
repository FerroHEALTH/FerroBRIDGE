// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The registered patients an operator looks at, over a `wiremock` bridge.

use ferrobridge_operator_api::inbound::{
    NoticeCount, NoticeKind, NoticedPatient, PatientsToLookAt,
};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::support::{Console, SESSION_COOKIE};

#[tokio::test]
async fn the_patients_to_look_at_are_read_by_kind_and_an_unknown_kind_is_refused() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let listed = PatientsToLookAt {
        counts: vec![NoticeCount {
            source: String::from("ons"),
            kind: NoticeKind::Number,
            patients: 2,
        }],
        patients: vec![NoticedPatient {
            source: String::from("ons"),
            tenant: String::from("t1"),
            entity: String::from("7"),
            kinds: vec![NoticeKind::Number],
            seen_at: String::from("2026-12-08T08:41:12Z"),
        }],
    };
    Mock::given(method("GET"))
        .and(path("/operator/patients-to-look-at"))
        .and(query_param("kind", "number"))
        .respond_with(ResponseTemplate::new(200).set_body_json(listed))
        .mount(&console.bridge)
        .await;
    let shown = console
        .app
        .get("/failures/patients?kind=number")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Failures/Patients")
        .equals("kind", "number")
        .equals("patients.counts.0.patients", 2)
        .equals("patients.patients.0.entity", "7");
    console
        .app
        .get("/failures/patients?kind=everything")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(422);
}

#[tokio::test]
async fn a_bridge_without_an_inbound_intake_draws_the_patients_page_without_a_list() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("GET"))
        .and(path("/operator/patients-to-look-at"))
        .respond_with(refusal(404, "not-found"))
        .mount(&console.bridge)
        .await;
    let shown = console
        .app
        .get("/failures/patients")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Failures/Patients")
        .equals("patients", serde_json::Value::Null);
}
