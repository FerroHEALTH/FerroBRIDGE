// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue: its three tabs, the oldest open failure whole, the
//! operators a failure may be assigned to, and the answer to an action.

use ferrobridge_operator_api::failures;
use ferrobridge_operator_api::failures::{
    Answer, Answered, Asked, Behind, Entry, EntryKind, Failure, FailureSummary, Merge, Outcome,
    OutcomeKind, Page, Place, Says, Settled,
};
use ferrobridge_operator_api::inbound::{
    NoticeCount, NoticeKind, NoticedPatient, PatientsToLookAt,
};
use ferrobridge_operator_api::operators::{Operator, Operators};
use wiremock::matchers::{method, path, path_regex, query_param};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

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

const OPEN: [Fixture; 7] = [
    (
        3108,
        failures::Lane::OmopEtl,
        "8c1f02aa-5d1e-4c7a-9f3b-1e2d3c4b5a69",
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
        "51f00e3a-7b2c-4d18-8a5e-0c9d1e2f3a4b",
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
        "0b7d22c4-3e6f-4a91-b2d7-5f8c6a7b9d01",
        Some("diagnosis"),
        "mapping-refused",
        "the vocabulary holds no concept for the code",
        "2026-12-18T06:01:00Z",
        "2026-12-18T06:01:00Z",
        1,
        failures::State::NeedsMappingChange,
        None,
    ),
    (
        3102,
        failures::Lane::FhirFacade,
        "Observation/lab-result-77",
        Some("ferrobridge_eu_laboratory_result.context"),
        "reference-unfetched",
        "a resource the mapping reads could not be fetched",
        "2026-12-18T03:10:00Z",
        "2026-12-18T05:40:00Z",
        3,
        failures::State::WaitingToRetry,
        None,
    ),
    (
        3099,
        failures::Lane::Hl7v2,
        "MSG-20261218-0042",
        Some("ORU^R01"),
        "message-refused",
        "the face answered the message with an application error (AE)",
        "2026-12-17T23:12:00Z",
        "2026-12-17T23:12:00Z",
        1,
        failures::State::NeedsMappingChange,
        None,
    ),
    (
        3095,
        failures::Lane::ChangeFeed,
        "c41d7e90-6a5b-4f2c-8e13-9b0a7d6c5e42",
        None,
        "parked",
        "the vocabulary holds no concept for the code",
        "2026-12-17T04:20:00Z",
        "2026-12-17T09:20:00Z",
        5,
        failures::State::Parked,
        Some("operator-2"),
    ),
    (
        3090,
        failures::Lane::FhirFacade,
        "MedicationRequest/order-19",
        Some("medication_order"),
        "terminology-failed",
        "the terminology server failed while the mapping ran",
        "2026-12-17T02:00:00Z",
        "2026-12-17T08:30:00Z",
        4,
        failures::State::WaitingToRetry,
        None,
    ),
];

const RESOLVED: [Fixture; 3] = [
    (
        3088,
        failures::Lane::FhirFacade,
        "Observation/lab-result-61",
        Some("lab_result"),
        "terminology-failed",
        "the terminology server failed while the mapping ran",
        "2026-12-18T07:00:00Z",
        "2026-12-18T09:12:00Z",
        2,
        failures::State::Resolved,
        None,
    ),
    (
        3081,
        failures::Lane::ChangeFeed,
        "5e80b1c7-2d94-4a6f-b3e5-1f7c8d9a0b26",
        None,
        "parked",
        "the CDR answered 503 Service Unavailable",
        "2026-12-18T07:30:00Z",
        "2026-12-18T07:40:00Z",
        1,
        failures::State::Resolved,
        None,
    ),
    (
        3079,
        failures::Lane::OmopEtl,
        "7a2c11d0-9f4e-4b63-a1c8-2d5e7f80b9c3",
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

const DISMISSED: [Fixture; 2] = [
    (
        3072,
        failures::Lane::Hl7v2,
        "MSG-20261217-0007",
        Some("ADT^A08"),
        "message-rejected",
        "the face rejected the message (AR)",
        "2026-12-17T10:00:00Z",
        "2026-12-17T10:00:00Z",
        1,
        failures::State::Dismissed,
        None,
    ),
    (
        3044,
        failures::Lane::ChangeFeed,
        "94a3f6d2-8c17-4e5b-9d20-6b1e3f7a8c55",
        None,
        "parked",
        "the composition was deleted",
        "2026-12-13T09:00:00Z",
        "2026-12-14T09:00:00Z",
        3,
        failures::State::Dismissed,
        None,
    ),
];

/// The open failure whose record the last run did not read.
const NOT_SEEN: u64 = 3108;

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
        not_seen: (id == NOT_SEEN).then(|| Entry {
            at: String::from("2026-12-18T02:14:06Z"),
            kind: EntryKind::NotSeen,
            by: None,
            detail: Some(String::from("not read by run 5b0c2e94")),
        }),
    }
}

/// A composition that stands in the record of another person since a merge was undone.
const MISFILED: Fixture = (
    3110,
    failures::Lane::PatientRecord,
    "composition 2f6b9d10-4c3a-4e87-b1d5-7a8c9e0f1b23 in EHR 7d44c2ae-91b0-4f6e-8a37-0c5d6e7f8a90",
    None,
    "another-persons-record",
    "this composition belongs to the other patient since a merge was undone",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:00:00Z",
    1,
    failures::State::NeedsDecision,
    None,
);

/// A composition whose patient number is of another patient now, whom no merge joined.
const PASSED_ON: Fixture = (
    3121,
    failures::Lane::PatientRecord,
    "composition 9a1c4e72-5b80-4d3f-a6e9-2c7d8f0b1e45 in EHR 7d44c2ae-91b0-4f6e-8a37-0c5d6e7f8a90",
    None,
    "number-of-another-patient-now",
    "the patient number this came in under is another patient's now, because the number was given to somebody else or because a merge was undone: look whose this is. The first patient's: leave it here. Somebody else's: correct both records by hand, then dismiss this entry",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:00:00Z",
    1,
    failures::State::NeedsDecision,
    None,
);

/// A message about a composition whose patient number is of another patient now.
const UNSTORED: Fixture = (
    3122,
    failures::Lane::Hl7v2,
    "ADT-20261218-0107",
    Some("ADT^A03"),
    "number-of-another-patient-now",
    "what this changes is in the record already, and the patient number it came in under is another patient's now. Nothing of this is stored, since the bridge cannot know for which of the two it is",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:00:00Z",
    1,
    failures::State::NeedsDecision,
    None,
);

/// A patient whom the source removed.
const REMOVED: Fixture = (
    3115,
    failures::Lane::Inbound,
    "4711004",
    None,
    "patient-removed-at-source",
    "the source removed this patient: the identity source was told nothing, and what was registered stays. Dismiss this when that is right, or retry it to read the source again",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:00:00Z",
    1,
    failures::State::NeedsDecision,
    None,
);

/// A message whose number is of another person in the patient index.
const ANOTHER: Fixture = (
    3116,
    failures::Lane::Hl7v2,
    "LAB-20261218-0042",
    Some("ORU^R01"),
    "number-of-another-person",
    "the patient index has another person under this patient number: the given name and the birth date are both different. Nothing is stored. Check whose number it is, and correct the number or the person in the patient index. When both are one patient, an operator says so in the failures queue first. Then send this message again",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:00:00Z",
    1,
    failures::State::NeedsDecision,
    None,
);

/// A merge of a source that says of each of two numbers that it goes into the other one.
const INTO_EACH_OTHER: Fixture = (
    3140,
    failures::Lane::Inbound,
    "4711014",
    None,
    "merges-into-each-other",
    "the source says of each of the two numbers that it goes into the other one",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:00:00Z",
    1,
    failures::State::Parked,
    None,
);

/// A refused registration with a merge and a later update behind it.
const HOLDS_A_MERGE: Fixture = (
    3117,
    failures::Lane::Inbound,
    "4711009",
    None,
    "parked",
    "feed-refused",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:00:00Z",
    1,
    failures::State::Parked,
    None,
);

/// A registration that the patient index keeps for a data steward.
const IN_THE_INDEX: Fixture = (
    3119,
    failures::Lane::Inbound,
    "4711012",
    None,
    "waits-for-the-patient-index",
    "not yet in the patient index, kept there for a data steward: this patient number is of a patient who differs from this one. Answer it in the patient index, under Same patient?, and not here",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:15:00Z",
    2,
    failures::State::Parked,
    None,
);

/// A registration of another person under a number, which an operator dismissed.
const TOLD_APART: Fixture = (
    3123,
    failures::Lane::Inbound,
    "4711016",
    None,
    "needs-a-number-of-their-own",
    "a data steward said in the patient index that this is another patient than the one who has this patient number, so this person needs a number of their own",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:20:00Z",
    2,
    failures::State::Dismissed,
    None,
);

/// A merge that waits for an operator.
const HELD_MERGE: Fixture = (
    3118,
    failures::Lane::Inbound,
    "4711010",
    None,
    "merge-number-in-question",
    "one of the two numbers of this merge has an entry of its own in this queue, so it is not certain whose number it is. This merge goes on by itself once a message about that number is applied. When none comes, dismiss that entry first, then retry this to put the two patients together: before that a retry only has it wait again. Dismiss this to leave them apart",
    "2026-12-18T09:00:00Z",
    "2026-12-18T09:00:00Z",
    1,
    failures::State::Parked,
    None,
);

/// The failure `fixture` whole, about `composition` if it is about one.
fn asked(fixture: &Fixture, composition: Option<&str>) -> Failure {
    let summary = failure_summary(fixture);
    Failure {
        history: vec![Entry {
            at: summary.first_seen.clone(),
            kind: EntryKind::Refused,
            by: None,
            detail: Some(summary.reason.clone()),
        }],
        summary,
        place: Place::default(),
        composition: composition.map(String::from),
        run: None,
        similar: Vec::new(),
        asks: Vec::new(),
        waiting: 0,
        merge: None,
        behind: None,
        sent_again_at: None,
        holds_results: false,
    }
}

/// The words of one sender with three patients, an allergy in words beside another one, and words
/// nobody has any more, whose last message was blanked.
const IN_WORDS: [Fixture; 3] = [
    (
        3112,
        failures::Lane::Hl7v2,
        "MSG-20261218-0107",
        Some("ADT^A08"),
        "allergy-stored-in-words",
        "ADT^SYNTHETIC-GENERAL-HOSPITAL-NORTH: AL1-2, AL1-3, AL1-4, AL1-5: this is stored as an allergy for its severity or its reaction, and its allergen is in words, or in a code the terminology server of this receiver does not know: open the composition in the application that shows the record, look whether it names an allergen, and answer that in its entry of the failures queue",
        "2026-12-18T07:00:00Z",
        "2026-12-18T09:20:00Z",
        3,
        failures::State::NeedsDecision,
        None,
    ),
    (
        3113,
        failures::Lane::Hl7v2,
        "MSG-20261218-0111",
        Some("ADT^A08"),
        "allergy-in-words-beside-another",
        "the record of this patient holds this allergy beside another one, and its allergen is in words: open the composition in the application that shows the record, look whether it names an allergen, and answer that in the entry of the failures queue",
        "2026-12-18T09:30:00Z",
        "2026-12-18T09:30:00Z",
        1,
        failures::State::NeedsDecision,
        None,
    ),
    (
        3114,
        failures::Lane::Hl7v2,
        "erased",
        Some("ADT^A08"),
        "allergy-stored-in-words",
        "ADT^SYNTHETIC-GENERAL-HOSPITAL-NORTH: AL1-3: this is stored as an allergy, and its allergen is in words: read it in the application that shows the record, and answer in the console what it says",
        "2026-12-18T07:00:00Z",
        "2026-12-18T07:00:00Z",
        1,
        failures::State::NeedsDecision,
        None,
    ),
];

/// The failure `fixture` whole, which asks about `asks`: a composition, its EHR and the answer
/// it has.
fn in_words(fixture: &Fixture, asks: &[(&str, &str, Option<Says>)]) -> Failure {
    let summary = failure_summary(fixture);
    let asks: Vec<Asked> = asks
        .iter()
        .map(|&(composition, ehr, says)| Asked {
            composition: composition.to_owned(),
            ehr: ehr.to_owned(),
            says,
        })
        .collect();
    let mut history = vec![Entry {
        at: summary.first_seen.clone(),
        kind: EntryKind::Refused,
        by: None,
        detail: Some(summary.reason.clone()),
    }];
    history.extend(
        asks.iter()
            .filter(|one| one.says.is_some())
            .map(|one| Entry {
                at: String::from("2026-12-18T09:40:00Z"),
                kind: EntryKind::SaysThereIsNone,
                by: Some(String::from("operator-1")),
                detail: Some(format!("read in the record ({})", one.composition)),
            }),
    );
    Failure {
        history,
        summary,
        place: Place::default(),
        composition: None,
        run: None,
        similar: Vec::new(),
        waiting: asks.iter().map(|one| u64::from(one.says.is_none())).sum(),
        merge: None,
        behind: None,
        sent_again_at: None,
        holds_results: false,
        asks,
    }
}

/// The answer to what a person says of an allergy: one that says that there is none still
/// stands in the record.
struct StillStands;

impl Respond for StillStands {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let answer = serde_json::from_slice::<Answer>(&request.body);
        if answer.is_ok_and(|answer| answer.says == Says::NamesAnAllergen) {
            return ResponseTemplate::new(200).set_body_json(Answered {
                is_closed: true,
                is_in_record: true,
            });
        }
        ResponseTemplate::new(409).set_body_raw(
            r#"{"type":"about:blank","title":"The allergy still stands in the record","status":409}"#,
            "application/problem+json",
        )
    }
}

/// One tab of the queue.
fn tab(fixtures: &[Fixture]) -> Page {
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
fn failure() -> Failure {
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
        asks: Vec::new(),
        waiting: 0,
        merge: None,
        behind: None,
        sent_again_at: None,
        holds_results: false,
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
struct EveryOneDone;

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

/// The patients to look at of `kinds`, over the counts of every kind.
fn to_look_at(patients: &[(&str, &str, &[NoticeKind], &str)]) -> PatientsToLookAt {
    let counts = [
        ("northhosp-adt", NoticeKind::GivenName, 7),
        ("northhosp-adt", NoticeKind::BirthDate, 3),
        ("northhosp-adt", NoticeKind::Patient, 6),
        ("northhosp-adt", NoticeKind::Number, 41_872),
        ("northhosp-adt", NoticeKind::LastDay, 1),
        ("ons-homecare", NoticeKind::GivenName, 1),
    ];
    PatientsToLookAt {
        counts: counts
            .map(|(source, kind, patients)| NoticeCount {
                source: source.to_owned(),
                kind,
                patients,
            })
            .to_vec(),
        patients: patients
            .iter()
            .map(|(source, entity, kinds, seen_at)| NoticedPatient {
                source: (*source).to_owned(),
                tenant: if source.starts_with("ons") {
                    String::from("homecare-north")
                } else {
                    String::from("urn:oid:2.999.1.4.1")
                },
                entity: (*entity).to_owned(),
                kinds: kinds.to_vec(),
                seen_at: (*seen_at).to_owned(),
            })
            .collect(),
    }
}

/// Mounts the patients to look at on `bridge`: those who can be another person, those the
/// index does not find by a number, and those whose number is over.
async fn mount_patients(bridge: &MockServer) {
    let another = to_look_at(&[
        (
            "northhosp-adt",
            "SYN-0048213",
            &[NoticeKind::GivenName, NoticeKind::Patient],
            "2026-12-08T08:41:12Z",
        ),
        (
            "northhosp-adt",
            "SYN-0047790",
            &[NoticeKind::BirthDate],
            "2026-12-08T07:15:40Z",
        ),
        (
            "ons-homecare",
            "310442",
            &[NoticeKind::GivenName],
            "2026-12-07T16:02:09Z",
        ),
    ]);
    let numbers = to_look_at(&[
        (
            "northhosp-adt",
            "SYN-0048213",
            &[NoticeKind::Number],
            "2026-12-08T08:41:12Z",
        ),
        (
            "northhosp-adt",
            "SYN-0048212",
            &[NoticeKind::Number],
            "2026-12-08T08:40:57Z",
        ),
    ]);
    let over = to_look_at(&[(
        "northhosp-adt",
        "SYN-0046127",
        &[NoticeKind::LastDay],
        "2026-12-08T06:52:31Z",
    )]);
    Mock::given(method("GET"))
        .and(path("/operator/patients-to-look-at"))
        .respond_with(ResponseTemplate::new(200).set_body_json(another))
        .mount(bridge)
        .await;
    Mock::given(method("GET"))
        .and(path("/operator/patients-to-look-at"))
        .and(query_param("kind", "number"))
        .respond_with(ResponseTemplate::new(200).set_body_json(numbers))
        .with_priority(1)
        .mount(bridge)
        .await;
    Mock::given(method("GET"))
        .and(path("/operator/patients-to-look-at"))
        .and(query_param("kind", "last-day"))
        .respond_with(ResponseTemplate::new(200).set_body_json(over))
        .with_priority(1)
        .mount(bridge)
        .await;
}

/// The entry of a merge that waits, into a number that was used since.
fn held_merge() -> Failure {
    let mut held = asked(&HELD_MERGE, None);
    held.merge = Some(Merge {
        from: String::from("4711010"),
        into: String::from("4711009"),
        into_applied_since: true,
        needs_confirmation: true,
        changes: 2,
    });
    held
}

/// Mounts the lists of two lanes: the inbound work holds the merge alone, and the messages one
/// that is not stored beside another.
async fn mount_lanes(bridge: &MockServer) {
    for (lane, fixtures) in [
        ("inbound", &[HELD_MERGE][..]),
        ("hl7v2", &[UNSTORED, OPEN[4]][..]),
    ] {
        Mock::given(method("GET"))
            .and(path("/operator/failures"))
            .and(query_param("lane", lane))
            .respond_with(ResponseTemplate::new(200).set_body_json(tab(fixtures)))
            .with_priority(1)
            .mount(bridge)
            .await;
    }
}

/// Mounts the entries of the intake: each with what waits behind it.
async fn mount_waiting(bridge: &MockServer) {
    let mut holds = asked(&HOLDS_A_MERGE, None);
    holds.behind = Some(Behind {
        messages: 2,
        deaths: 0,
        deaths_gone: 0,
        merges: 1,
    });
    let mut kept = asked(&IN_THE_INDEX, None);
    kept.sent_again_at = Some(String::from("2026-12-18T09:45:00Z"));
    kept.behind = Some(Behind {
        messages: 2,
        deaths: 1,
        deaths_gone: 1,
        merges: 0,
    });
    let mut each_other = asked(&INTO_EACH_OTHER, None);
    each_other.merge = Some(Merge {
        from: String::from("4711014"),
        into: String::from("4711015"),
        into_applied_since: false,
        needs_confirmation: false,
        changes: 0,
    });
    let mut told_apart = asked(&TOLD_APART, None);
    told_apart.holds_results = true;
    told_apart.history.push(Entry {
        at: String::from("2026-12-18T10:05:00Z"),
        kind: EntryKind::Dismissed,
        by: Some(String::from("operator")),
        detail: Some(String::from("two children born on one day")),
    });
    for (fixture, one) in [
        (TOLD_APART, told_apart),
        (HOLDS_A_MERGE, holds),
        (IN_THE_INDEX, kept),
        (HELD_MERGE, held_merge()),
        (INTO_EACH_OTHER, each_other),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/operator/failures/{}", fixture.0)))
            .respond_with(ResponseTemplate::new(200).set_body_json(one))
            .mount(bridge)
            .await;
    }
}

/// Mounts the failures queue on `bridge`: each tab, the newest failure and its writes.
pub(super) async fn mount(bridge: &MockServer) {
    mount_patients(bridge).await;
    Mock::given(method("GET"))
        .and(path("/operator/failures"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tab(&OPEN)))
        .mount(bridge)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/operator/failures/{}", OPEN[0].0)))
        .respond_with(ResponseTemplate::new(200).set_body_json(failure()))
        .mount(bridge)
        .await;
    for (fixture, composition) in [
        (MISFILED, Some("2f6b9d10-4c3a-4e87-b1d5-7a8c9e0f1b23")),
        (PASSED_ON, Some("9a1c4e72-5b80-4d3f-a6e9-2c7d8f0b1e45")),
        (UNSTORED, None),
        (REMOVED, None),
        (ANOTHER, None),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/operator/failures/{}", fixture.0)))
            .respond_with(ResponseTemplate::new(200).set_body_json(asked(&fixture, composition)))
            .mount(bridge)
            .await;
    }
    mount_waiting(bridge).await;
    let ehrs = [
        "7d44c2ae-91b0-4f6e-8a37-0c5d6e7f8a90",
        "15b8e0d3-62c4-4f7a-9e01-3a4b5c6d7e8f",
        "26c9f1e4-73d5-4a8b-8f12-4b5c6d7e8f90",
    ];
    let none = Some(Says::SaysThereIsNone);
    for failure in [
        in_words(
            &IN_WORDS[0],
            &[
                ("a4e7c1f0-2b3d-4c5e-8f60-718293a4b5c6", ehrs[0], None),
                ("b5f8d2a1-3c4e-4d6f-9071-8293a4b5c6d7", ehrs[1], None),
                ("c6a9e3b2-4d5f-4e70-8182-93a4b5c6d7e8", ehrs[2], none),
            ],
        ),
        in_words(
            &IN_WORDS[1],
            &[("e8cb05d4-6f71-4092-83a4-b5c6d7e8f90a", ehrs[0], None)],
        ),
        in_words(&IN_WORDS[2], &[]),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/operator/failures/{}", failure.summary.id)))
            .respond_with(ResponseTemplate::new(200).set_body_json(failure))
            .mount(bridge)
            .await;
    }
    Mock::given(method("POST"))
        .and(path_regex(r"^/operator/failures/[0-9]+/answer$"))
        .respond_with(StillStands)
        .mount(bridge)
        .await;
    mount_lanes(bridge).await;
    for (state, fixtures) in [("resolved", &RESOLVED[..]), ("dismissed", &DISMISSED[..])] {
        Mock::given(method("GET"))
            .and(path("/operator/failures"))
            .and(query_param("state", state))
            .respond_with(ResponseTemplate::new(200).set_body_json(tab(fixtures)))
            .with_priority(1)
            .mount(bridge)
            .await;
    }
    for action in ["retry", "dismiss", "assign"] {
        Mock::given(method("POST"))
            .and(path(format!("/operator/failures/{action}")))
            .respond_with(EveryOneDone)
            .mount(bridge)
            .await;
    }
    Mock::given(method("POST"))
        .and(path_regex(r"^/operator/failures/[0-9]+/notes$"))
        .respond_with(ResponseTemplate::new(204))
        .mount(bridge)
        .await;
}
