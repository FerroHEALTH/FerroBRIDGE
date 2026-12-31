// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient event that waits for a person: what the console says once a merge stays behind, and
//! once two people were said to be one patient.

use ferrobridge_operator_api::failures::OutcomeKind;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::failures::{settle, settled};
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
