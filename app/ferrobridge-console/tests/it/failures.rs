// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue over a `wiremock` bridge: each tab reads its page of
//! the queue with the operator's own token, one failure shows whole, every
//! action reaches the bridge with what the operator chose and goes back with
//! a notice, and each refusal answers its own page.

use std::collections::BTreeMap;

use ferrobridge_operator_api::etl::{Compositions, Course, Progress, RunKind, RunSummary, Runs};
use ferrobridge_operator_api::failures::{
    Answer, Answered, Asked, Assign, Counts, Entry, EntryKind, Failure, FailureSummary, Lane, Move,
    Moved, Note, Outcome, OutcomeKind, Page, Place, Says, Settle, Settled, State,
};
use ferrobridge_operator_api::inbound::{
    NoticeCount, NoticeKind, NoticedPatient, PatientsToLookAt,
};
use ferrobridge_operator_api::operator::{Language, Listed, MappingState, Owner};
use ferrobridge_operator_api::operators::{Operator, Operators};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::{ACCESS, Console, SESSION_COOKIE};

fn summary(id: u64, lane: Lane, state: State) -> FailureSummary {
    FailureSummary {
        id,
        lane,
        record: format!("composition {id}"),
        mapping: Some(String::from("body_temperature")),
        reason_code: String::from("mapping-refused"),
        reason: String::from("no concept for the unit"),
        first_seen: String::from("2026-12-18T11:20:00Z"),
        last_seen: String::from("2026-12-18T13:42:00Z"),
        tries: 2,
        state,
        assignee: Some(String::from("operator-1")),
        settled: None,
        not_seen: None,
    }
}

fn page(failures: Vec<FailureSummary>) -> Page {
    Page {
        total: 7,
        failures,
        counts: Counts {
            open: 7,
            resolved: 12,
            dismissed: 3,
        },
        mappings: vec![String::from("omocl/body-temperature.yml")],
    }
}

fn settle(ids: &[u64], reason: &str) -> Settle {
    Settle {
        ids: ids.to_vec(),
        reason: reason.to_owned(),
    }
}

fn assign(ids: &[u64], assignee: Option<&str>) -> Assign {
    Assign {
        ids: ids.to_vec(),
        assignee: assignee.map(str::to_owned),
    }
}

/// A selection the console refuses: no failure, or no reason where one is due.
#[derive(serde::Serialize)]
struct Selection {
    ids: Vec<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

fn operators() -> Operators {
    Operators {
        operators: vec![Operator {
            subject: String::from("operator-1"),
            name: Some(String::from("Sam Example")),
            roles: vec![String::from("bridge-operators")],
            last_sign_in: String::from("2026-12-19T10:00:00Z"),
        }],
    }
}

fn settled(outcomes: &[(u64, OutcomeKind)]) -> Settled {
    Settled {
        outcomes: outcomes
            .iter()
            .map(|&(id, outcome)| Outcome { id, outcome })
            .collect(),
        run: None,
    }
}

/// Mounts `answer` for `verb` at `at`, expecting the operator's own token.
async fn mount(bridge: &MockServer, verb: &str, at: &str, answer: ResponseTemplate) {
    Mock::given(method(verb))
        .and(path(at))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(answer)
        .mount(bridge)
        .await;
}

/// How many calls reached the bridge's failures queue, leaving out the
/// sidebar's count of open failures, which every page of the frame reads.
async fn queue_calls(bridge: &MockServer) -> usize {
    bridge
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|call| call.url.path().starts_with("/operator/failures"))
        .filter(|call| call.url.query() != Some("limit=1"))
        .count()
}

#[tokio::test]
async fn the_open_tab_reads_its_page_of_the_queue_with_the_operators() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("GET"))
        .and(path("/operator/failures"))
        .and(query_param("state", "open"))
        .and(query_param("offset", "0"))
        .and(query_param("limit", "25"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![summary(
            41,
            Lane::OmopEtl,
            State::NeedsMappingChange,
        )])))
        .mount(&console.bridge)
        .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    let shown = console
        .app
        .get("/failures")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Failures/Index")
        .equals("queue.tab", "open")
        .equals("queue.total", 7)
        .equals("queue.counts.resolved", 12)
        .equals("queue.rows.0.id", 41)
        .equals("queue.rows.0.state", "needs-mapping-change")
        .equals("queue.assignees.0.name", "Sam Example")
        .equals("queue.filters.size", 25)
        .equals("queue.last_run", serde_json::Value::Null);
}

#[tokio::test]
async fn a_queue_with_no_open_failure_names_the_last_run_when_the_history_answers() {
    let never_ended = RunSummary {
        id: String::from("run-1"),
        kind: RunKind::Compositions,
        started: String::from("2026-12-18T02:00:00Z"),
        course: Course {
            progress: Progress::NeverEnded,
            ..Course::default()
        },
        compositions: Compositions::default(),
        rows: 0,
        refusals: 0,
        removed: 0,
        retries: None,
    };
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let empty = Page {
        total: 0,
        failures: Vec::new(),
        counts: Counts {
            open: 0,
            resolved: 12,
            dismissed: 3,
        },
        mappings: Vec::new(),
    };
    Mock::given(method("GET"))
        .and(path("/operator/failures"))
        .respond_with(ResponseTemplate::new(200).set_body_json(empty))
        .mount(&console.bridge)
        .await;
    Mock::given(method("GET"))
        .and(path("/operator/etl/runs"))
        .respond_with(ResponseTemplate::new(200).set_body_json(Runs {
            total: 1,
            runs: vec![never_ended],
        }))
        .up_to_n_times(1)
        .mount(&console.bridge)
        .await;
    Mock::given(method("GET"))
        .and(path("/operator/etl/runs"))
        .respond_with(refusal(503, "run-history-unavailable"))
        .mount(&console.bridge)
        .await;
    let read = async || {
        console
            .app
            .get("/failures")
            .cookie(SESSION_COOKIE, &session)
            .await
    };
    let shown = read().await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .equals("queue.last_run.progress", "never_ended");
    let silent = read().await;
    silent.assert_ok();
    silent
        .assert_inertia()
        .equals("queue.last_run", serde_json::Value::Null);
}

#[tokio::test]
async fn a_closed_tab_reads_its_state_and_lane_from_the_address() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("GET"))
        .and(path("/operator/failures"))
        .and(query_param("state", "resolved"))
        .and(query_param("lane", "hl7v2"))
        .and(query_param("offset", "50"))
        .and(query_param("limit", "50"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![summary(
            9,
            Lane::Hl7v2,
            State::Resolved,
        )])))
        .mount(&console.bridge)
        .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        refusal(404, "not-found"),
    )
    .await;
    let shown = console
        .app
        .get("/failures?tab=resolved&lane=hl7v2&page=2&size=50")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Failures/Index")
        .equals("queue.tab", "resolved")
        .equals("queue.rows.0.state", "resolved")
        .equals("queue.filters.lane", "hl7v2")
        .equals("queue.assignees", Vec::<String>::new());
}

#[tokio::test]
async fn a_closed_failure_shows_how_it_was_settled_and_a_mapping_narrows_the_list() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let mut dismissed = summary(8, Lane::OmopEtl, State::Dismissed);
    dismissed.settled = Some(Entry {
        at: String::from("2026-12-18T14:00:00Z"),
        kind: EntryKind::Dismissed,
        by: Some(String::from("operator-1")),
        detail: Some(String::from("test data")),
    });
    Mock::given(method("GET"))
        .and(path("/operator/failures"))
        .and(query_param("state", "dismissed"))
        .and(query_param("mapping", "body_temperature"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page(vec![dismissed])))
        .expect(1)
        .mount(&console.bridge)
        .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    console
        .app
        .get("/failures?tab=dismissed&mapping=body_temperature")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("queue.filters.mapping", "body_temperature")
        .equals("queue.mappings.0", "omocl/body-temperature.yml")
        .equals("queue.rows.0.settled.kind", "dismissed")
        .equals("queue.rows.0.settled.by", "operator-1")
        .equals("queue.rows.0.settled.detail", "test data");
}

#[tokio::test]
async fn a_bridge_without_a_failures_queue_draws_the_page_without_a_list() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/failures",
        refusal(404, "not-found"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    let shown = console
        .app
        .get("/failures")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Failures/Index")
        .equals("queue", serde_json::Value::Null);
}

#[tokio::test]
async fn a_refused_listing_answers_its_page_never_an_empty_list() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/failures",
        refusal(403, "not-permitted"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    console
        .app
        .get("/failures")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

#[tokio::test]
async fn a_failing_queue_answers_unavailable() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/failures",
        refusal(503, "failures-unavailable"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    console
        .app
        .get("/failures")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(503);
}

#[tokio::test]
async fn an_unknown_tab_lane_state_or_size_is_refused_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    for address in [
        "/failures?tab=lost",
        "/failures?lane=fax",
        "/failures?state=resolved",
        "/failures?size=10",
    ] {
        console
            .app
            .get(address)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_status(422);
    }
    assert_eq!(
        0,
        queue_calls(&console.bridge).await,
        "no call reaches the bridge"
    );
}

#[tokio::test]
async fn a_failure_shows_whole_with_its_history() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let failure = Failure {
        summary: summary(41, Lane::OmopEtl, State::NeedsMappingChange),
        place: Place {
            table: Some(String::from("measurement")),
            column: Some(String::from("unit_concept_id")),
            element: Some(String::from("/data[at0002]/events[at0003]")),
        },
        composition: Some(String::from(
            "8c1f02aa-0000-4000-8000-000000000001::bridge::1",
        )),
        run: Some(String::from("5b0c2e94-6d5e-4f3a-9a51-2f0f7c1d8e11")),
        history: vec![Entry {
            at: String::from("2026-12-18T11:20:00Z"),
            kind: EntryKind::Refused,
            by: None,
            detail: Some(String::from("no concept for the unit")),
        }],
        similar: vec![40],
        asks: Vec::new(),
        waiting: 0,
    };
    mount(
        &console.bridge,
        "GET",
        "/operator/failures/41",
        ResponseTemplate::new(200).set_body_json(failure),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/mappings",
        ResponseTemplate::new(200).set_body_json(listing()),
    )
    .await;
    let shown = console
        .app
        .get("/failures/41")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Failures/Show")
        .equals("failure.id", 41)
        .equals("failure.place.column", "unit_concept_id")
        .equals("failure.history.0.kind", "refused")
        .equals("failure.similar.0", 40)
        .equals("assignees.0.subject", "operator-1")
        .equals("mappingFile", "omocl/body_temperature.yml");
}

#[tokio::test]
async fn a_failure_the_bridge_does_not_hold_is_not_found() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/failures/99",
        refusal(404, "not-found"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    console
        .app
        .get("/failures/99")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

#[tokio::test]
async fn a_path_that_is_no_failure_number_answers_not_found_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    console
        .app
        .get("/failures/not-a-number")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
    assert_eq!(
        0,
        queue_calls(&console.bridge).await,
        "no call reaches the bridge"
    );
}

#[tokio::test]
async fn a_retry_sends_the_selection_and_its_reason_and_tells_how_many_it_reached() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/failures/retry"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .and(body_json(settle(&[41, 40], "mapping fixed")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(settled(&[(41, OutcomeKind::Done), (40, OutcomeKind::Done)])),
        )
        .expect(1)
        .mount(&console.bridge)
        .await;
    let retried = console
        .app
        .post("/failures/retry")
        .json(settle(&[41, 40], "mapping fixed"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    retried.assert_status(303);
    retried.assert_session_has("notice", "failures-retried");
    retried.assert_session_has("notice_count", 2);
}

#[tokio::test]
async fn a_retry_that_leaves_some_alone_says_so() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/failures/retry",
        ResponseTemplate::new(200).set_body_json(settled(&[
            (41, OutcomeKind::Done),
            (38, OutcomeKind::SenderResends),
        ])),
    )
    .await;
    let retried = console
        .app
        .post("/failures/retry")
        .json(settle(&[41, 38], "mapping fixed"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    retried.assert_session_has("notice", "failures-retried-some");
    retried.assert_session_has("notice_count", 1);
}

#[tokio::test]
async fn a_retry_while_a_run_goes_on_is_a_notice() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/failures/retry",
        refusal(409, "run-in-progress"),
    )
    .await;
    console
        .app
        .post("/failures/retry")
        .json(settle(&[41], "mapping fixed"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "run-in-progress");
}

#[tokio::test]
async fn a_settlement_without_a_reason_or_a_selection_is_refused_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    for (to, ids, reason) in [
        ("/failures/retry", vec![41], Some("")),
        ("/failures/dismiss", vec![41], None),
        ("/failures/retry", vec![], Some("mapping fixed")),
        ("/failures/assign", vec![], None),
    ] {
        let body = Selection { ids, reason };
        console
            .app
            .post(to)
            .json(body)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_status(422);
    }
    assert_eq!(
        0,
        queue_calls(&console.bridge).await,
        "no call reaches the bridge"
    );
}

#[tokio::test]
async fn a_dismissal_sends_the_selection_and_its_reason() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/failures/dismiss"))
        .and(body_json(settle(&[41], "test data")))
        .respond_with(ResponseTemplate::new(200).set_body_json(settled(&[(41, OutcomeKind::Done)])))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let dismissed = console
        .app
        .post("/failures/dismiss")
        .json(settle(&[41], "test data"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    dismissed.assert_session_has("notice", "failures-dismissed");
    dismissed.assert_session_has("notice_count", 1);
}

#[tokio::test]
async fn one_patient_is_said_with_its_reason_and_a_message_is_asked_for_again() {
    for (outcome, notice) in [
        (OutcomeKind::Done, "failures-same-patient"),
        (OutcomeKind::SenderResends, "same-patient-resend"),
        (OutcomeKind::NeedsDecision, "failures-same-patient-some"),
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
async fn a_move_sends_its_reason_and_says_how_it_went() {
    for (answer, notice) in [
        (
            ResponseTemplate::new(200).set_body_json(Moved {
                from: String::from("uid-1::cdr.example.org::1"),
                to: String::from("uid-2::cdr.example.org::1"),
            }),
            "record-moved",
        ),
        (refusal(409, "not-movable"), "record-not-moved"),
        (refusal(502, "move-stopped"), "record-move-stopped"),
    ] {
        let console = Console::start().await.expect("the console starts");
        let (session, _) = console.sign_in().await.expect("the operator signs in");
        let body = Move {
            reason: String::from("two persons after all"),
        };
        Mock::given(method("POST"))
            .and(path("/operator/failures/41/move"))
            .and(body_json(&body))
            .respond_with(answer)
            .expect(1)
            .mount(&console.bridge)
            .await;
        let moved = console
            .app
            .post("/failures/41/move")
            .json(body)
            .cookie(SESSION_COOKIE, &session)
            .await;
        moved.assert_session_has("notice", notice);
    }
}

#[tokio::test]
async fn an_assignment_sends_the_assignee_and_nobody_takes_it_away() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/failures/assign"))
        .and(body_json(assign(&[41], Some("operator-1"))))
        .respond_with(ResponseTemplate::new(200).set_body_json(settled(&[(41, OutcomeKind::Done)])))
        .expect(1)
        .mount(&console.bridge)
        .await;
    Mock::given(method("POST"))
        .and(path("/operator/failures/assign"))
        .and(body_json(assign(&[41], None)))
        .respond_with(ResponseTemplate::new(200).set_body_json(settled(&[(41, OutcomeKind::Done)])))
        .expect(1)
        .mount(&console.bridge)
        .await;
    console
        .app
        .post("/failures/assign")
        .json(assign(&[41], Some("operator-1")))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "failures-assigned");
    console
        .app
        .post("/failures/assign")
        .json(assign(&[41], None))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "failures-assigned");
}

#[tokio::test]
async fn a_note_reaches_the_failure_and_an_empty_one_is_refused() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/failures/41/notes"))
        .and(body_json(Note {
            text: String::from("waiting on the new unit map"),
        }))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&console.bridge)
        .await;
    console
        .app
        .post("/failures/41/notes")
        .json(Note {
            text: String::from("waiting on the new unit map"),
        })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "note-added");
    console
        .app
        .post("/failures/41/notes")
        .json(Note {
            text: String::new(),
        })
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(422);
}

#[tokio::test]
async fn an_action_the_operator_may_not_take_answers_its_page() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/failures/dismiss",
        refusal(403, "not-permitted"),
    )
    .await;
    console
        .app
        .post("/failures/dismiss")
        .json(settle(&[41], "test data"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

/// The running set's files, one of them the OMOCL file whose
/// `metadata.name` the failures name.
fn listing() -> Vec<Listed> {
    vec![Listed {
        path: String::from("omocl/body_temperature.yml"),
        language: Language::Omocl,
        kind: Some(String::from("mapping")),
        sha256: String::from("00"),
        owner: Owner::Console,
        read_only: false,
        diagnostics: Vec::new(),
        name: Some(String::from("body_temperature")),
        state: MappingState::Running,
        templates: Vec::new(),
        targets: Vec::new(),
        used_by: Vec::new(),
        records_today: None,
        rows_last_run: None,
    }]
}

#[tokio::test]
async fn a_failure_whose_mapping_no_file_names_has_no_mapping_file() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let mut failure = Failure {
        summary: summary(42, Lane::OmopEtl, State::NeedsMappingChange),
        place: Place {
            table: None,
            column: None,
            element: None,
        },
        composition: None,
        run: None,
        history: Vec::new(),
        similar: Vec::new(),
        asks: Vec::new(),
        waiting: 0,
    };
    failure.summary.mapping = Some(String::from("no_such_mapping"));
    mount(
        &console.bridge,
        "GET",
        "/operator/failures/42",
        ResponseTemplate::new(200).set_body_json(failure),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/mappings",
        ResponseTemplate::new(200).set_body_json(listing()),
    )
    .await;
    console
        .app
        .get("/failures/42")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("mappingFile", serde_json::Value::Null);
}

#[tokio::test]
async fn an_answer_about_an_allergy_is_one_of_two_and_says_what_became_of_it() {
    let taken = |is_closed, is_in_record| {
        ResponseTemplate::new(200).set_body_json(Answered {
            is_closed,
            is_in_record,
        })
    };
    let (none, allergen) = (Says::SaysThereIsNone, Says::NamesAnAllergen);
    for (says, answer, notice) in [
        (none, taken(true, false), "allergy-answered"),
        (none, taken(false, false), "allergy-answered-one"),
        (allergen, taken(true, true), "allergy-answered"),
        (allergen, taken(true, false), "allergy-not-there"),
        (allergen, taken(false, false), "allergy-not-there"),
        (
            none,
            refusal(409, "still-in-record"),
            "allergy-still-stands",
        ),
        (
            none,
            refusal(400, "bad-failures-request"),
            "allergy-not-asked",
        ),
        (
            none,
            ResponseTemplate::new(502).set_body_string("{}"),
            "allergy-not-checked",
        ),
    ] {
        let console = Console::start().await.expect("the console starts");
        let (session, _) = console.sign_in().await.expect("the operator signs in");
        let body = Answer {
            composition: String::from("8c1f02aa-0000-4000-8000-000000000001"),
            says,
            reason: String::from("read in the record"),
        };
        Mock::given(method("POST"))
            .and(path("/operator/failures/41/answer"))
            .and(body_json(&body))
            .respond_with(answer)
            .expect(1)
            .mount(&console.bridge)
            .await;
        let answered = console
            .app
            .post("/failures/41/answer")
            .json(body)
            .cookie(SESSION_COOKIE, &session)
            .await;
        answered.assert_session_has("notice", notice);
    }
}

#[tokio::test]
async fn no_other_answer_about_an_allergy_reaches_the_bridge() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    for (says, reason) in [
        ("dismissed", "seen"),
        ("", "seen"),
        ("names-an-allergen", ""),
    ] {
        let body = BTreeMap::from([("composition", "c-1"), ("says", says), ("reason", reason)]);
        console
            .app
            .post("/failures/41/answer")
            .json(body)
            .cookie(SESSION_COOKIE, &session)
            .await;
    }
    assert_eq!(0, queue_calls(&console.bridge).await);
}

#[tokio::test]
async fn an_allergy_in_words_names_its_compositions_and_no_word() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let mut summary = summary(43, Lane::Hl7v2, State::NeedsDecision);
    summary.reason_code = String::from("allergy-stored-in-words");
    let failure = Failure {
        summary,
        place: Place::default(),
        composition: Some(String::from("8c1f02aa-0000-4000-8000-000000000001")),
        run: None,
        history: Vec::new(),
        similar: Vec::new(),
        asks: vec![Asked {
            composition: String::from("8c1f02aa-0000-4000-8000-000000000001"),
            ehr: String::from("7d44c2ae-0000-4000-8000-000000000001"),
            says: Some(Says::NamesAnAllergen),
        }],
        waiting: 0,
    };
    for (at, answer) in [
        (
            "/operator/failures/43",
            ResponseTemplate::new(200).set_body_json(failure),
        ),
        (
            "/operator/operators",
            ResponseTemplate::new(200).set_body_json(operators()),
        ),
        (
            "/operator/mappings",
            ResponseTemplate::new(200).set_body_json(listing()),
        ),
    ] {
        mount(&console.bridge, "GET", at, answer).await;
    }
    let shown = console
        .app
        .get("/failures/43")
        .cookie(SESSION_COOKIE, &session)
        .await;
    let ehr = "7d44c2ae-0000-4000-8000-000000000001";
    shown
        .assert_inertia()
        .equals("failure.asks.0.ehr", ehr)
        .equals("failure.asks.0.says", "names-an-allergen")
        .missing("failure.asks.0.words");
}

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
    let at = "/operator/patients-to-look-at";
    mount(&console.bridge, "GET", at, refusal(404, "not-found")).await;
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
