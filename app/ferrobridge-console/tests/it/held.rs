// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient event that waits for a person: what the console says once a merge stays behind, and
//! once two people were said to be one patient.

use ferrobridge_operator_api::failures::{
    Because, Failure, HasOnePatient, Merge, OutcomeKind, Retry,
};
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::failures::{failure, settle, settled};
use crate::support::{Console, SESSION_COOKIE};

#[tokio::test]
async fn a_dismissal_that_leaves_a_merge_says_so() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let outcomes = [(41, OutcomeKind::Done), (42, OutcomeKind::MergeStays)];
    Mock::given(method("POST"))
        .and(path("/operator/failures/dismiss"))
        .respond_with(ResponseTemplate::new(200).set_body_json(settled(&outcomes)))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let dismissed = console
        .app
        .post("/failures/dismiss")
        .json(settle(&[41, 42], "test data"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    dismissed.assert_session_has("notice", "failures-dismissed-merge");
    dismissed.assert_session_has("notice_count", 1);
}

#[tokio::test]
async fn one_patient_is_said_with_its_reason_and_a_message_is_asked_for_again() {
    for (outcome, notice) in [
        (OutcomeKind::Done, "failures-same-patient"),
        (OutcomeKind::SenderResends, "same-patient-resend"),
        (OutcomeKind::NeedsDecision, "failures-same-patient-some"),
        (OutcomeKind::AnsweredInTheIndex, "same-patient-index"),
    ] {
        let console = Console::start().await.expect("the console starts");
        let (session, _) = console.sign_in().await.expect("the operator signs in");
        Mock::given(method("POST"))
            .and(path("/operator/failures/same-patient"))
            .and(body_json(settle(&[41], "test data")))
            .respond_with(ResponseTemplate::new(200).set_body_json(settled(&[(41, outcome)])))
            .expect(1)
            .mount(&console.bridge)
            .await;
        let said = console
            .app
            .post("/failures/same-patient")
            .json(settle(&[41], "test data"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        said.assert_session_has("notice", notice);
    }
}

#[tokio::test]
async fn why_a_number_has_one_patient_goes_to_the_bridge() {
    for (because, outcome, notice) in [
        (
            Because::OtherHasOwnNumber,
            OutcomeKind::Done,
            "failures-one-patient-now",
        ),
        (
            Because::WasOnePatient,
            OutcomeKind::Closed,
            "failures-one-patient-now-some",
        ),
    ] {
        let console = Console::start().await.expect("the console starts");
        let (session, _) = console.sign_in().await.expect("the operator signs in");
        let said = HasOnePatient {
            ids: vec![41],
            because,
            reason: String::from("checked with the ward"),
        };
        Mock::given(method("POST"))
            .and(path("/operator/failures/one-patient-now"))
            .and(body_json(&said))
            .respond_with(ResponseTemplate::new(200).set_body_json(settled(&[(41, outcome)])))
            .expect(1)
            .mount(&console.bridge)
            .await;
        let answered = console
            .app
            .post("/failures/one-patient-now")
            .json(&said)
            .cookie(SESSION_COOKIE, &session)
            .await;
        answered.assert_session_has("notice", notice);
    }
}

/// The merge an entry shows, which the bridge compares with nobody.
fn merge() -> Merge {
    Merge {
        from: String::from("4711010"),
        into: String::from("4711009"),
        into_applied_since: false,
        needs_confirmation: true,
        changes: 3,
    }
}

#[tokio::test]
async fn a_confirmed_merge_goes_to_the_bridge_as_it_was_read() {
    for (to, done) in [
        ("retry", "failures-retried"),
        ("same-patient", "failures-same-patient"),
    ] {
        for (outcome, notice) in [
            (OutcomeKind::Done, done),
            (OutcomeKind::NotConfirmed, "merge-not-confirmed"),
        ] {
            let console = Console::start().await.expect("the console starts");
            let (session, _) = console.sign_in().await.expect("the operator signs in");
            let retry = Retry {
                ids: vec![41],
                reason: String::from("both numbers compared"),
                confirmed: Some(merge()),
            };
            Mock::given(method("POST"))
                .and(path(format!("/operator/failures/{to}")))
                .and(body_json(&retry))
                .respond_with(ResponseTemplate::new(200).set_body_json(settled(&[(41, outcome)])))
                .expect(1)
                .mount(&console.bridge)
                .await;
            let retried = console
                .app
                .post(format!("/failures/{to}"))
                .json(&retry)
                .cookie(SESSION_COOKIE, &session)
                .await;
            retried.assert_session_has("notice", notice);
        }
    }
}

#[tokio::test]
async fn a_retry_of_several_that_leaves_a_merge_says_so() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let outcomes = [(41, OutcomeKind::Done), (42, OutcomeKind::MergeStays)];
    Mock::given(method("POST"))
        .and(path("/operator/failures/retry"))
        .respond_with(ResponseTemplate::new(200).set_body_json(settled(&outcomes)))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let retried = console
        .app
        .post("/failures/retry")
        .json(settle(&[41, 42], "the outage is over"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    retried.assert_session_has("notice", "failures-retried-merge");
    retried.assert_session_has("notice_count", 1);
}

#[tokio::test]
async fn the_list_reads_the_merge_of_an_entry() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let held = Failure {
        merge: Some(merge()),
        ..failure()
    };
    for (id, failure, answer) in [
        (
            41,
            held,
            r#"{"from":"4711010","into":"4711009","into_applied_since":false,"needs_confirmation":true,"changes":3}"#,
        ),
        (40, failure(), "null"),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/operator/failures/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(failure))
            .mount(&console.bridge)
            .await;
        let read = console
            .app
            .get(format!("/failures/{id}/merge"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        read.assert_ok();
        read.assert_header("cache-control", "no-store");
        assert_eq!(answer, read.text(), "{id}");
    }
}
