// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The change feed's fixtures, after the canvas: two consumers of the
//! reference CDR's outbox, one parked event and the bound queues. Every
//! identifier and count is invented.

use ferrobridge_operator_api::events::{
    Consumer, Events, Failure, Parked, ParkedVersion, Position, Queue, Source, State, Topology,
};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A position in the clinical outbox.
fn clinical(seq: u64) -> Position {
    Position {
        stream: String::from("clinical"),
        at: seq.to_string(),
        versions_at_instant: None,
    }
}

/// One consumer of the outbox.
fn consumer(name: &str, seq: u64, state: State, parked: Vec<Parked>) -> Consumer {
    Consumer {
        name: name.to_owned(),
        source: Source::Ferroehr,
        reader: format!("bridge-{name}"),
        positions: vec![clinical(seq)],
        state,
        published: 9_812,
        last_published: Some(String::from("2026-12-18T10:42:00Z")),
        last_error: (name == "analytics").then(|| Failure {
            at: String::from("2026-12-17T16:02:00Z"),
            cause: String::from("the vocabulary holds no concept for the code"),
        }),
        parked,
    }
}

/// The consumers, their parked event and the topology.
fn events() -> Events {
    let parked = Parked {
        id: 7,
        position: clinical(88_412),
        contribution_id: Some(String::from("5c3e9a10-0000-4000-8000-000000000007")),
        ehr_id: Some(String::from("2b7d4f60-0000-4000-8000-000000000003")),
        erasure: false,
        versions: vec![ParkedVersion {
            kind: String::from("COMPOSITION"),
            change_type: String::from("creation"),
            template_id: Some(String::from("acme.problem_list.v1")),
        }],
        cause: String::from("the vocabulary holds no concept for the code"),
        attempts: 5,
        at: String::from("2026-12-17T16:02:00Z"),
        replay_requested: false,
        decision: None,
    };
    Events {
        consumers: vec![
            consumer("analytics", 91_204, State::Following, vec![parked]),
            consumer("fhir-cache", 91_188, State::Stalled, Vec::new()),
        ],
        topology: Some(Topology {
            exchange: String::from("cdr.commits"),
            routing_key: String::from("<kind>.<change_type>.<template_id>"),
            queues: vec![
                Queue {
                    name: String::from("bridge.analytics"),
                    binding: String::from("composition.#"),
                },
                Queue {
                    name: String::from("bridge.fhir-cache"),
                    binding: String::from("composition.*.acme.vital_signs.v1"),
                },
            ],
        }),
    }
}

/// Mounts the change feed's answers on `bridge`.
pub(super) async fn mount(bridge: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/operator/events"))
        .respond_with(ResponseTemplate::new(200).set_body_json(events()))
        .mount(bridge)
        .await;
    Mock::given(method("POST"))
        .and(path_regex(r"^/operator/events/[^/]+/parked/[0-9]+/retry$"))
        .respond_with(ResponseTemplate::new(202))
        .mount(bridge)
        .await;
}
