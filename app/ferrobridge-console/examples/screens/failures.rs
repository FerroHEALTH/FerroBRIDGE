// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue: its three tabs, the oldest open failure whole, the
//! operators a failure may be assigned to, and the answer to an action.

use ferrobridge_operator_api::failures;
use ferrobridge_operator_api::failures::{
    Entry, EntryKind, Failure, FailureSummary, Outcome, OutcomeKind, Page, Place, Settled,
};
use ferrobridge_operator_api::operators::{Operator, Operators};
use wiremock::{Request, Respond, ResponseTemplate};

use crate::runs::RUNS;

/// The open failures of the queue: id, lane, record, mapping, reason code, reason, first and last
/// seen, tries, state and assignee.
pub(super) type Fixture = (
    u64,
    failures::Lane,
    &'static str,
    Option<&'static str>,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    u32,
    failures::State,
    Option<&'static str>,
);

pub(super) const OPEN: [Fixture; 7] = [
    (
        3108,
        failures::Lane::OmopEtl,
        "composition 8c1f02aa::acme-cdr::3",
        Some("body_temperature"),
        "mapping-refused",
        "unit_concept_id is required and the record has no unit",
        "2026-12-17T02:06:00Z",
        "2026-12-18T08:15:00Z",
        3,
        failures::State::NeedsMappingChange,
        Some("operator-1"),
    ),
    (
        3107,
        failures::Lane::OmopEtl,
        "composition 51f00e3a::acme-cdr::1",
        Some("body_temperature"),
        "mapping-refused",
        "unit_concept_id is required and the record has no unit",
        "2026-12-18T06:02:00Z",
        "2026-12-18T07:58:00Z",
        2,
        failures::State::NeedsMappingChange,
        None,
    ),
    (
        3106,
        failures::Lane::OmopEtl,
        "composition 0b7d22c4::acme-cdr::2",
        Some("diagnosis"),
        "concept-not-found",
        "Concept not found in the vocabulary",
        "2026-12-18T06:01:00Z",
        "2026-12-18T06:01:00Z",
        1,
        failures::State::NeedsMappingChange,
        None,
    ),
    (
        3102,
        failures::Lane::FhirFacade,
        "Observation lab-result-77",
        Some("lab_result"),
        "cdr-refused",
        "The CDR refused the commit: 409 version conflict",
        "2026-12-18T03:10:00Z",
        "2026-12-18T05:40:00Z",
        3,
        failures::State::WaitingToRetry,
        None,
    ),
    (
        3099,
        failures::Lane::Hl7v2,
        "message MSG-20261218-0042",
        None,
        "no-program",
        "No program maps segment ZPV; message refused",
        "2026-12-17T23:12:00Z",
        "2026-12-17T23:12:00Z",
        1,
        failures::State::NeedsMappingChange,
        None,
    ),
    (
        3095,
        failures::Lane::ChangeFeed,
        "event 88412",
        Some("problem_list"),
        "parked",
        "Consumer omop-feed parked the event after 5 passes",
        "2026-12-17T04:20:00Z",
        "2026-12-17T09:20:00Z",
        5,
        failures::State::Parked,
        Some("operator-2"),
    ),
    (
        3090,
        failures::Lane::FhirFacade,
        "MedicationRequest order-19",
        Some("medication_order"),
        "terminology-timeout",
        "Terminology server did not answer within 10 s",
        "2026-12-17T02:00:00Z",
        "2026-12-17T08:30:00Z",
        4,
        failures::State::WaitingToRetry,
        None,
    ),
];

pub(super) const RESOLVED: [Fixture; 3] = [
    (
        3088,
        failures::Lane::FhirFacade,
        "Observation lab-result-61",
        Some("lab_result"),
        "terminology-timeout",
        "Terminology server did not answer within 10 s",
        "2026-12-18T07:00:00Z",
        "2026-12-18T09:12:00Z",
        2,
        failures::State::Resolved,
        None,
    ),
    (
        3081,
        failures::Lane::ChangeFeed,
        "event 88233",
        Some("problem_list"),
        "cdr-unavailable",
        "The CDR answered 503",
        "2026-12-18T07:30:00Z",
        "2026-12-18T07:40:00Z",
        1,
        failures::State::Resolved,
        None,
    ),
    (
        3079,
        failures::Lane::OmopEtl,
        "composition 7a2c11d0::acme-cdr::4",
        Some("blood_pressure"),
        "mapping-refused",
        "Unit mmHg not mapped",
        "2026-12-16T02:05:00Z",
        "2026-12-17T02:05:00Z",
        2,
        failures::State::Resolved,
        None,
    ),
];

pub(super) const DISMISSED: [Fixture; 2] = [
    (
        3072,
        failures::Lane::Hl7v2,
        "message MSG-20261217-0007",
        None,
        "duplicate",
        "Duplicate message id",
        "2026-12-17T10:00:00Z",
        "2026-12-17T10:00:00Z",
        1,
        failures::State::Dismissed,
        None,
    ),
    (
        3044,
        failures::Lane::ChangeFeed,
        "event 87011",
        Some("problem_list"),
        "composition-deleted",
        "Composition deleted later",
        "2026-12-13T09:00:00Z",
        "2026-12-14T09:00:00Z",
        3,
        failures::State::Dismissed,
        None,
    ),
];

/// How each closed failure was settled: its number, when, by whom and why.
const SETTLED: [(u64, &str, Option<&str>, &str); 5] = [
    (
        3088,
        "2026-12-18T09:12:00Z",
        None,
        "taken by the retry, second try",
    ),
    (
        3081,
        "2026-12-18T07:40:00Z",
        None,
        "taken by the automatic retry",
    ),
    (3079, "2026-12-17T02:05:00Z", None, "mapped by run 2f0c7d1e"),
    (
        3072,
        "2026-12-17T10:20:00Z",
        Some("operator-1"),
        "duplicate",
    ),
    (
        3044,
        "2026-12-14T09:30:00Z",
        Some("operator-2"),
        "deleted in the CDR",
    ),
];

fn failure_summary(fixture: &Fixture) -> FailureSummary {
    let &(id, lane, record, mapping, code, reason, first, last, tries, state, assignee) = fixture;
    FailureSummary {
        id,
        lane,
        record: record.to_owned(),
        mapping: mapping.map(str::to_owned),
        reason_code: code.to_owned(),
        reason: reason.to_owned(),
        first_seen: first.to_owned(),
        last_seen: last.to_owned(),
        tries,
        state,
        assignee: assignee.map(str::to_owned),
        settled: SETTLED
            .iter()
            .find(|settled| settled.0 == id)
            .map(|&(_, at, by, detail)| Entry {
                at: at.to_owned(),
                kind: if state == failures::State::Dismissed {
                    EntryKind::Dismissed
                } else {
                    EntryKind::Resolved
                },
                by: by.map(str::to_owned),
                detail: Some(detail.to_owned()),
            }),
    }
}

/// One tab of the queue.
pub(super) fn tab(fixtures: &[Fixture]) -> Page {
    Page {
        failures: fixtures.iter().map(failure_summary).collect(),
        total: u64::try_from(fixtures.len()).unwrap_or(u64::MAX),
        counts: failures::Counts {
            open: 7,
            resolved: 184,
            dismissed: 23,
        },
        mappings: fixtures
            .iter()
            .filter_map(|fixture| fixture.3.map(str::to_owned))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect(),
    }
}

/// The oldest open failure whole, with its history.
pub(super) fn failure() -> Failure {
    let entry = |at: &str, kind, by: Option<&str>, detail: Option<&str>| Entry {
        at: at.to_owned(),
        kind,
        by: by.map(str::to_owned),
        detail: detail.map(str::to_owned),
    };
    Failure {
        summary: failure_summary(&OPEN[0]),
        place: Place {
            table: Some(String::from("measurement")),
            column: Some(String::from("unit_concept_id")),
            element: Some(String::from(
                "/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/units",
            )),
        },
        composition: Some(String::from(
            "8c1f02aa-5d1e-4c7a-9f3b-1e2d3c4b5a69::acme-cdr::3",
        )),
        run: Some(String::from(RUNS[0].0)),
        history: vec![
            entry(
                "2026-12-17T02:06:00Z",
                EntryKind::Refused,
                None,
                Some("unit_concept_id is required and the record has no unit"),
            ),
            entry(
                "2026-12-18T02:06:00Z",
                EntryKind::Refused,
                None,
                Some("unit_concept_id is required and the record has no unit"),
            ),
            entry(
                "2026-12-18T08:12:00Z",
                EntryKind::Assigned,
                Some("operator-1"),
                Some("operator-1"),
            ),
            entry(
                "2026-12-18T08:13:00Z",
                EntryKind::RetryRequested,
                Some("operator-1"),
                Some("unit map updated"),
            ),
            entry(
                "2026-12-18T08:15:00Z",
                EntryKind::Refused,
                None,
                Some("unit_concept_id is required and the record has no unit"),
            ),
            entry(
                "2026-12-18T08:20:00Z",
                EntryKind::Noted,
                Some("operator-1"),
                Some("The vital signs template leaves the unit out; asked the CDR team."),
            ),
        ],
        similar: vec![3107],
    }
}

/// The operators who signed in to the console.
pub(super) fn operators() -> Operators {
    let operator = |subject: &str, name: &str| Operator {
        subject: subject.to_owned(),
        name: Some(name.to_owned()),
        roles: vec![String::from("bridge-operators")],
        last_sign_in: String::from("2026-12-18T08:00:00Z"),
    };
    Operators {
        operators: vec![
            operator("operator-1", "Sam Example"),
            operator("operator-2", "Alex Jansen"),
        ],
    }
}

/// The failures a retry, a dismissal or an assignment selects.
#[derive(serde::Deserialize)]
struct Selected {
    ids: Vec<u64>,
}

/// The bridge's answer to a retry, a dismissal or an assignment: done for every selected failure.
pub(super) struct EveryOneDone;

impl Respond for EveryOneDone {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let ids = serde_json::from_slice::<Selected>(&request.body)
            .map_or_else(|_unread| Vec::new(), |selected| selected.ids);
        ResponseTemplate::new(200).set_body_json(Settled {
            outcomes: ids
                .into_iter()
                .map(|id| Outcome {
                    id,
                    outcome: OutcomeKind::Done,
                })
                .collect(),
            run: None,
        })
    }
}
