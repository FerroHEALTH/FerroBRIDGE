// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The connections, the FHIR server and the OMOP database over a `wiremock`
//! bridge: each page draws what the bridge answered, a check goes back to
//! its page with a notice, a part the bridge does not run draws no data,
//! and a refusal answers its own page.

use ferrobridge_operator_api::configuration::{Configuration, Entry, SecretState, Source, Value};
use ferrobridge_operator_api::connections::{
    Check, Connection, ConnectionDetail, Connections, Direction, Kind, OperationCalls, State,
};
use ferrobridge_operator_api::facade::{Facade, Requests, ServedType};
use ferrobridge_operator_api::omop::{LoadedVocabulary, Vocabulary};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::{ACCESS, Console, SESSION_COOKIE};

/// Mounts `answer` for `verb` at `at`, expecting the operator's own token.
pub(crate) async fn mount(bridge: &MockServer, verb: &str, at: &str, answer: ResponseTemplate) {
    Mock::given(method(verb))
        .and(path(at))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(answer)
        .mount(bridge)
        .await;
}

fn connection(id: &str, kind: Kind, section: &str) -> Connection {
    Connection {
        id: id.to_owned(),
        kind,
        address: Some(String::from("https://cdr.example.test/openehr")),
        direction: Direction::ReadWrite,
        lanes: vec![String::from("facade")],
        section: section.to_owned(),
        checked: Some(check(State::Degraded)),
    }
}

fn check(state: State) -> Check {
    Check {
        at: String::from("2026-12-19T10:40:00Z"),
        state,
        latency_ms: 910,
        detail: Some(String::from("slow to answer")),
    }
}

pub(crate) fn detail(id: &str, kind: Kind, section: &str, calls: &[u64]) -> ConnectionDetail {
    ConnectionDetail {
        connection: connection(id, kind, section),
        checks: vec![check(State::Degraded), check(State::Up)],
        calls: calls
            .iter()
            .map(|calls| OperationCalls {
                operation: String::from("POST /query/aql"),
                calls: *calls,
                p95_ms: 182,
                refused: 0,
                lanes: vec![String::from("facade")],
            })
            .collect(),
    }
}

pub(crate) fn configuration() -> Configuration {
    let entry = |key: &str, value: Value| Entry {
        key: key.to_owned(),
        value,
        source: Source::File,
    };
    Configuration {
        file: Some(String::from("/etc/ferrobridge/ferrobridge.toml")),
        read_at: String::from("2026-12-19T06:00:00Z"),
        entries: vec![
            entry("cdm.schema", Value::String(String::from("cdm"))),
            entry(
                "cdr.endpoint.credentials.password",
                Value::Secret(SecretState::Set),
            ),
            entry(
                "cdr.endpoint.url",
                Value::String(String::from("https://cdr.example.test/openehr")),
            ),
            entry(
                "facade.base_url",
                Value::String(String::from("https://bridge.example.test/fhir")),
            ),
        ],
    }
}

#[tokio::test]
async fn the_list_counts_today_from_each_connection_and_shows_no_check_detail() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let listed = Connections {
        connections: vec![
            connection("cdr", Kind::Cdr, "cdr"),
            connection("state", Kind::StateStore, "state"),
        ],
    };
    mount(
        &console.bridge,
        "GET",
        "/operator/connections",
        ResponseTemplate::new(200).set_body_json(listed),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/connections/cdr",
        ResponseTemplate::new(200).set_body_json(detail("cdr", Kind::Cdr, "cdr", &[3, 4])),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/connections/state",
        ResponseTemplate::new(200).set_body_json(detail("state", Kind::StateStore, "state", &[])),
    )
    .await;
    let page = console
        .app
        .get("/connections")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Connections/Index")
        .equals("connections.0.id", "cdr")
        .equals("connections.0.today", 7)
        .equals("connections.0.checked.state", "degraded")
        .missing("connections.0.checked.detail")
        .equals("connections.1.today", serde_json::Value::Null);
    assert!(
        !page.text().contains("slow to answer"),
        "an indicator's reason never reaches a page"
    );
}

#[tokio::test]
async fn a_refused_list_answers_its_page_and_never_an_empty_list() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/connections",
        refusal(403, "not-permitted"),
    )
    .await;
    console
        .app
        .get("/connections")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

#[tokio::test]
async fn a_connection_shows_its_section_of_the_configuration_and_its_checks() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/connections/cdr",
        ResponseTemplate::new(200).set_body_json(detail("cdr", Kind::Cdr, "cdr", &[3])),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/configuration",
        ResponseTemplate::new(200).set_body_json(configuration()),
    )
    .await;
    let page = console
        .app
        .get("/connections/cdr")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Connections/Show")
        .equals("connection.connection.id", "cdr")
        .has_count("connection.checks", 2)
        .missing("connection.checks.0.detail")
        .equals("connection.calls.0.calls", 3)
        .has_count("facts.entries", 2)
        .equals("facts.entries.0.key", "cdr.endpoint.credentials.password")
        .equals("facts.entries.0.value.value.state", "set")
        .equals("facts.file", "/etc/ferrobridge/ferrobridge.toml");
}

#[tokio::test]
async fn a_path_that_is_no_connection_id_answers_not_found_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    console
        .app
        .get("/connections/CDR")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
    let calls = console.bridge.received_requests().await.unwrap_or_default();
    assert_eq!(
        0,
        calls
            .iter()
            .filter(|call| call.url.path().starts_with("/operator/connections"))
            .count(),
        "no call reaches the bridge"
    );
}

#[tokio::test]
async fn check_now_goes_back_to_the_connection_and_the_omop_database_to_its_own_page() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/connections/terminology/check",
        ResponseTemplate::new(200).set_body_json(detail(
            "terminology",
            Kind::Terminology,
            "terminology",
            &[],
        )),
    )
    .await;
    mount(
        &console.bridge,
        "POST",
        "/operator/connections/cdm/check",
        ResponseTemplate::new(200).set_body_json(detail("cdm", Kind::OmopDatabase, "cdm", &[])),
    )
    .await;
    let checked = console
        .app
        .post("/connections/terminology/check")
        .cookie(SESSION_COOKIE, &session)
        .await;
    checked.assert_redirect_to("/connections/terminology");
    checked.assert_session_has("notice", "checked");
    console
        .app
        .post("/connections/cdm/check")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_redirect_to("/connections/omop");
}

#[tokio::test]
async fn check_all_goes_back_to_the_list_and_a_refused_check_answers_its_page() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/connections/check",
        ResponseTemplate::new(200).set_body_json(Connections::default()),
    )
    .await;
    mount(
        &console.bridge,
        "POST",
        "/operator/connections/cdr/check",
        refusal(404, "not-found"),
    )
    .await;
    let checked = console
        .app
        .post("/connections/check")
        .cookie(SESSION_COOKIE, &session)
        .await;
    checked.assert_redirect_to("/connections");
    checked.assert_session_has("notice", "checked-all");
    console
        .app
        .post("/connections/cdr/check")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
}

/// An R4 `CapabilityStatement` with one resource type.
const METADATA: &str = r#"{"resourceType":"CapabilityStatement","status":"active","date":"2026-12-19","kind":"instance","fhirVersion":"4.0.1","format":["json"],"rest":[{"mode":"server","resource":[{"type":"Observation","supportedProfile":["http://hl7.org/fhir/StructureDefinition/vitalsigns"],"interaction":[{"code":"read"},{"code":"search-type"}],"searchParam":[{"name":"patient","type":"reference"}],"operation":[{"name":"validate","definition":"http://hl7.org/fhir/OperationDefinition/Resource-validate"}]}]}]}"#;

fn facade() -> Facade {
    Facade {
        at: String::from("2026-12-19T10:40:00Z"),
        today: Requests {
            requests: 12,
            refused: 2,
        },
        hours: Vec::new(),
        p95_ms: Some(182),
        refusals: Vec::new(),
        resources: vec![ServedType {
            r#type: String::from("Observation"),
            mappings: vec![String::from("vital-signs")],
        }],
    }
}

#[tokio::test]
async fn the_fhir_server_reduces_the_capability_statement_and_keeps_the_facade_keys() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/facade",
        ResponseTemplate::new(200).set_body_json(facade()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/fhir/metadata",
        ResponseTemplate::new(200).set_body_raw(METADATA, "application/fhir+json"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/configuration",
        ResponseTemplate::new(200).set_body_json(configuration()),
    )
    .await;
    let page = console
        .app
        .get("/connections/fhir/capability")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Fhir/Capability")
        .equals("capability.fhir_version", "4.0.1")
        .equals("capability.resources.0.type", "Observation")
        .equals("capability.resources.0.supported_profiles", 1)
        .equals("capability.resources.0.operations.0", "validate")
        .equals("served.0.mappings.0", "vital-signs")
        .has_count("facts.entries", 1)
        .equals("facts.entries.0.key", "facade.base_url");
}

#[tokio::test]
async fn a_bridge_without_a_facade_draws_the_fhir_server_with_no_facade() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/facade",
        refusal(404, "not-found"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/fhir/metadata",
        refusal(404, "not-found"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/configuration",
        ResponseTemplate::new(200).set_body_json(configuration()),
    )
    .await;
    let page = console
        .app
        .get("/connections/fhir")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Fhir/Overview")
        .equals("facade", serde_json::Value::Null)
        .equals("capability", serde_json::Value::Null);
}

#[tokio::test]
async fn metadata_that_is_no_capability_statement_answers_unavailable() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/facade",
        ResponseTemplate::new(200).set_body_json(facade()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/fhir/metadata",
        ResponseTemplate::new(200).set_body_raw(
            r#"{"resourceType":"CapabilityStatement","rest":"none"}"#,
            "application/fhir+json",
        ),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/configuration",
        ResponseTemplate::new(200).set_body_json(configuration()),
    )
    .await;
    console
        .app
        .get("/connections/fhir")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(503);
}

#[tokio::test]
async fn the_vocabulary_names_the_schema_to_load_into_and_a_bridge_without_a_cdm_draws_none() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let vocabulary = Vocabulary {
        at: String::from("2026-12-19T10:40:00Z"),
        release: Some(String::from("v5.0 30-AUG-26")),
        concepts: 900,
        vocabularies: vec![LoadedVocabulary {
            id: String::from("LOINC"),
            version: Some(String::from("2.78")),
            concepts: 900,
        }],
    };
    mount(
        &console.bridge,
        "GET",
        "/operator/omop/vocabulary",
        ResponseTemplate::new(200).set_body_json(vocabulary),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/configuration",
        ResponseTemplate::new(200).set_body_json(configuration()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/omop/tables",
        refusal(404, "not-found"),
    )
    .await;
    let page = console
        .app
        .get("/connections/omop/vocabulary")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Omop/Vocabulary")
        .equals("vocabulary.vocabularies.0.id", "LOINC")
        .equals("schema", "cdm");
    let tables = console
        .app
        .get("/connections/omop/tables")
        .cookie(SESSION_COOKIE, &session)
        .await;
    tables.assert_ok();
    tables
        .assert_inertia()
        .component("Omop/Tables")
        .equals("tables", serde_json::Value::Null);
}

#[tokio::test]
async fn an_unreachable_cdm_answers_unavailable() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/omop",
        refusal(503, "run-history-unavailable"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/omop/tables",
        refusal(503, "run-history-unavailable"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/connections/cdm",
        ResponseTemplate::new(200).set_body_json(detail("cdm", Kind::OmopDatabase, "cdm", &[])),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/configuration",
        ResponseTemplate::new(200).set_body_json(configuration()),
    )
    .await;
    console
        .app
        .get("/connections/omop")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(503);
}
