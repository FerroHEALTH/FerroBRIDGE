// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail's fixture, after the canvas: the newest page of the
//! operator action record. Every subject, id and digest is invented.

use ferrobridge_operator_api::audit::{Entry, Page};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// One action: when, who, what, on which object, why, and its status.
type Fixture = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    u16,
);

/// The newest actions of the record.
const ACTIONS: [Fixture; 8] = [
    (
        "2026-12-18T10:42:07.000000Z",
        "operator-1",
        "failures-retry",
        "ids=3108,3107",
        Some("Unit fix applied in the vital signs mapping"),
        200,
    ),
    (
        "2026-12-18T10:31:55.000000Z",
        "operator-1",
        "apply",
        "revision=r-27",
        Some("Roll the unit fix out"),
        200,
    ),
    (
        "2026-12-18T10:30:12.000000Z",
        "operator-2",
        "save",
        "path=fhirconnect/vital_signs.yml sha256=4be1c0d2",
        Some("Add the unit to body temperature"),
        200,
    ),
    (
        "2026-12-18T09:58:40.000000Z",
        "operator-2",
        "sign-in",
        "",
        None,
        204,
    ),
    (
        "2026-12-18T09:12:03.000000Z",
        "operator-1",
        "register",
        "register=general replaces=3",
        Some("Turn the change feed on"),
        200,
    ),
    (
        "2026-12-18T08:47:21.000000Z",
        "operator-1",
        "connection-check",
        "connection=cdr",
        None,
        200,
    ),
    (
        "2026-12-18T08:05:10.000000Z",
        "operator-1",
        "failures-dismiss",
        "ids=3091",
        Some("Test message from the lab, not a patient"),
        200,
    ),
    (
        "2026-12-18T08:00:00.000000Z",
        "operator-1",
        "sign-in",
        "",
        None,
        204,
    ),
];

/// The page the trail draws.
fn page() -> Page {
    let mut actions: Vec<String> = ACTIONS.iter().map(|action| action.2.to_owned()).collect();
    actions.sort();
    actions.dedup();
    Page {
        actions: ACTIONS
            .iter()
            .zip((4200..4208).rev())
            .map(|(&(at, actor, action, object, reason, status), id)| Entry {
                id,
                at: at.to_owned(),
                actor: actor.to_owned(),
                action: action.to_owned(),
                object: object.to_owned(),
                reason: reason.map(str::to_owned),
                status,
            })
            .collect(),
        total: 214,
        actors: vec![String::from("operator-1"), String::from("operator-2")],
        action_names: actions,
    }
}

/// Mounts the record's read and its CSV.
pub(super) async fn mount(bridge: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/operator/audit"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page()))
        .mount(bridge)
        .await;
    Mock::given(method("GET"))
        .and(path("/operator/audit.csv"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/csv; charset=utf-8")
                .set_body_string("at,actor,action,object,reason,status\r\n"),
        )
        .mount(bridge)
        .await;
}
