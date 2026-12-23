// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The mappings over a `wiremock` bridge: each page reads what it draws
//! with the operator's own token, a check, a save and a reload reach the
//! bridge with what the operator gave and go back with a notice, a
//! provisioned file stays read-only, and each refusal answers its own page.

use ferrobridge_operator_api::operator::{
    Counts, EngineState, Language, Listed, LoadReport, MappingState, Omocl, Owner,
};
use ferrobridge_operator_api::programs::{Facts, Program};
use ferrobridge_operator_api::revisions::{Origin, Revision, Revisions};
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_string, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::{ACCESS, Console, SESSION_COOKIE};

pub(crate) const CONSOLE_FILE: &str = "omocl/body_temperature.yml";
const PROVISIONED_FILE: &str = "fhirconnect/vital_signs.context.yml";
pub(crate) const DIGEST: &str = "9f2c41a07e9f2c41a07e9f2c41a07e9f2c41a07e9f2c41a07e9f2c41a07e0000";

fn listed(path: &str, owner: Owner) -> Listed {
    Listed {
        path: path.to_owned(),
        language: Language::Omocl,
        kind: Some(String::from("mapping")),
        sha256: DIGEST.to_owned(),
        owner,
        read_only: owner == Owner::Provisioned,
        diagnostics: Vec::new(),
        name: Some(String::from("body_temperature")),
        state: MappingState::Running,
        templates: vec![String::from("synthetic.v1")],
        targets: vec![String::from("measurement")],
        used_by: vec![String::from("body_temperature")],
        records_today: None,
        rows_last_run: Some(12),
    }
}

fn listing() -> Vec<Listed> {
    vec![
        listed(CONSOLE_FILE, Owner::Console),
        listed(PROVISIONED_FILE, Owner::Provisioned),
    ]
}

const fn counts() -> Counts {
    Counts {
        fhirconnect_files: 1,
        contexts: 1,
        programs: 1,
        templates: 1,
        omocl_files: 1,
    }
}

pub(crate) fn report(clean: bool) -> LoadReport {
    LoadReport {
        clean,
        counts: counts(),
        diagnostics: Vec::new(),
    }
}

fn state() -> EngineState {
    EngineState {
        contexts: Vec::new(),
        templates: Vec::new(),
        omocl: Omocl {
            files: vec![CONSOLE_FILE.to_owned()],
            valid: true,
        },
        counts: counts(),
        diagnostics: Vec::new(),
    }
}

pub(crate) fn revision(id: &str, origin: Origin, applied: bool) -> Revision {
    Revision {
        id: id.to_owned(),
        parent: None,
        author: String::from("operator-1"),
        time: String::from("2026-12-18T09:14:00Z"),
        reason: String::from("synthetic reason"),
        origin,
        applied,
        source: None,
        files: [(CONSOLE_FILE.to_owned(), DIGEST.to_owned())].into(),
    }
}

fn revisions() -> Revisions {
    Revisions {
        running: Some(String::from("13")),
        revisions: vec![
            revision("14", Origin::Import, false).summary(),
            revision("13", Origin::Save, true).summary(),
        ],
    }
}

pub(crate) fn problem(status: u16, kind: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(
        format!(r#"{{"type":"https://ferrobridge.eu/problems/{kind}","title":"Refused","status":{status}}}"#),
        "application/problem+json",
    )
}

/// Mounts `answer` for `verb` at `at`, expecting the operator's own token.
pub(crate) async fn mount(bridge: &MockServer, verb: &str, at: &str, answer: ResponseTemplate) {
    Mock::given(method(verb))
        .and(path(at))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(answer)
        .mount(bridge)
        .await;
}

/// Mounts the listing, the running load and the revisions every mappings
/// page reads.
pub(crate) async fn mount_set(bridge: &MockServer) {
    mount(
        bridge,
        "GET",
        "/operator/mappings",
        ResponseTemplate::new(200).set_body_json(listing()),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/state",
        ResponseTemplate::new(200).set_body_json(state()),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/revisions",
        ResponseTemplate::new(200).set_body_json(revisions()),
    )
    .await;
}

/// How many calls reached the bridge's mapping and revision documents.
pub(crate) async fn set_calls(bridge: &MockServer) -> usize {
    bridge
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|call| {
            let at = call.url.path();
            at.starts_with("/operator/mappings")
                || at.starts_with("/operator/revisions")
                || at.starts_with("/operator/reload")
        })
        .count()
}

#[tokio::test]
async fn the_mappings_read_the_listing_the_load_and_the_running_revision() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    let shown = console
        .app
        .get("/mappings")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Mappings/Index")
        .equals("mappings.tab", "mappings")
        .equals("mappings.files.0.path", CONSOLE_FILE)
        .equals("mappings.files.1.read_only", true)
        .equals("mappings.load.clean", true)
        .equals("mappings.load.counts.programs", 1)
        .equals("mappings.load.revision", "13");
}

#[tokio::test]
async fn each_tab_has_its_address_and_an_unknown_one_is_not_found_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    for (at, tab) in [
        ("/mappings/omocl", "omocl"),
        ("/mappings/files", "files"),
        ("/mappings/diagnostics", "diagnostics"),
    ] {
        console
            .app
            .get(at)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_inertia()
            .component("Mappings/Index")
            .equals("mappings.tab", tab);
    }
    let before = set_calls(&console.bridge).await;
    console
        .app
        .get("/mappings/templates-of-old")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
    assert_eq!(
        before,
        set_calls(&console.bridge).await,
        "no call reaches the bridge"
    );
}

#[tokio::test]
async fn a_bridge_without_revisions_draws_the_mappings_with_none() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/mappings",
        ResponseTemplate::new(200).set_body_json(listing()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/state",
        ResponseTemplate::new(200).set_body_json(state()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/revisions",
        problem(409, "not-configured"),
    )
    .await;
    console
        .app
        .get("/mappings")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("mappings.load.revision", serde_json::Value::Null);
    console
        .app
        .get("/versions")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Versions/Index")
        .equals("versions", serde_json::Value::Null);
}

#[tokio::test]
async fn a_refused_listing_answers_its_page_never_an_empty_list() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/mappings",
        problem(403, "forbidden"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/state",
        ResponseTemplate::new(200).set_body_json(state()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/revisions",
        ResponseTemplate::new(200).set_body_json(revisions()),
    )
    .await;
    console
        .app
        .get("/mappings")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

#[tokio::test]
async fn a_file_shows_its_text_and_its_program() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    mount(
        &console.bridge,
        "GET",
        &format!("/operator/mappings/{CONSOLE_FILE}"),
        ResponseTemplate::new(200).set_body_raw("grammar: OMOCL/v1.0.0\n", "application/yaml"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        &format!("/operator/programs/{CONSOLE_FILE}"),
        ResponseTemplate::new(200).set_body_json(Program {
            path: CONSOLE_FILE.to_owned(),
            language: Language::Omocl,
            name: String::from("body_temperature"),
            templates: Vec::new(),
            targets: vec![String::from("measurement")],
            used_by: Vec::new(),
            compiled: String::from("2026-12-18T08:02:00Z"),
            steps: Vec::new(),
            facts: Facts {
                reads: 3,
                writes: 5,
                lookups: 1,
            },
        }),
    )
    .await;
    console
        .app
        .get(format!("/mappings/source/{CONSOLE_FILE}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Mappings/Source")
        .equals("mapping.file.path", CONSOLE_FILE)
        .equals("mapping.source", "grammar: OMOCL/v1.0.0\n")
        .equals("mapping.revision", "13");
    console
        .app
        .get(format!("/mappings/program/{CONSOLE_FILE}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Mappings/Program")
        .equals("mapping.program.facts.writes", 5);
}

#[tokio::test]
async fn a_file_compiled_into_no_program_draws_none() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    mount(
        &console.bridge,
        "GET",
        &format!("/operator/programs/{CONSOLE_FILE}"),
        problem(404, "not-found"),
    )
    .await;
    console
        .app
        .get(format!("/mappings/program/{CONSOLE_FILE}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("mapping.program", serde_json::Value::Null);
}

#[tokio::test]
async fn a_path_outside_the_mapping_roots_is_not_found_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    for at in [
        "/mappings/source/omocl/../secret.yml",
        "/mappings/source/other/a.yml",
        "/mappings/edit/omocl/a.json",
        "/mappings/program/omocl//a.yml",
        "/mappings/flow/other/a.yml",
    ] {
        console
            .app
            .get(at)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_not_found();
    }
    assert_eq!(
        0,
        set_calls(&console.bridge).await,
        "no call reaches the bridge"
    );
}

#[tokio::test]
async fn the_editor_opens_a_console_file_and_refuses_a_provisioned_one() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    for file in [CONSOLE_FILE, PROVISIONED_FILE] {
        mount(
            &console.bridge,
            "GET",
            &format!("/operator/mappings/{file}"),
            ResponseTemplate::new(200)
                .insert_header("etag", format!("\"{SERVED}\""))
                .set_body_raw("grammar: x\n", "application/yaml"),
        )
        .await;
    }
    console
        .app
        .get(format!("/mappings/edit/{CONSOLE_FILE}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Mappings/Edit")
        .equals("draft.file.sha256", SERVED)
        .equals("draft.source", "grammar: x\n")
        .equals("draft.check", serde_json::Value::Null);
    console
        .app
        .get(format!("/mappings/edit/{PROVISIONED_FILE}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

#[tokio::test]
async fn a_check_posts_the_draft_at_its_path_and_goes_back_with_the_report() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/mappings/check"))
        .and(query_param("path", CONSOLE_FILE))
        .and(header("content-type", "application/yaml"))
        .and(body_string("grammar: draft\n"))
        .respond_with(ResponseTemplate::new(200).set_body_json(report(false)))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let checked = console
        .app
        .post("/mappings/check")
        .json(body(&[
            ("path", CONSOLE_FILE),
            ("draft", "grammar: draft\n"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    checked.assert_status(303);
    checked.assert_session_has("check", report(false));
}

#[tokio::test]
async fn a_save_names_its_reason_and_the_digest_it_replaces_and_shows_the_file() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("PUT"))
        .and(path(format!("/operator/mappings/{CONSOLE_FILE}")))
        .and(header("if-match", format!("\"{DIGEST}\"").as_str()))
        .and(header("ferrobridge-reason", "Default unit to Celsius"))
        .and(body_string("grammar: saved\n"))
        .respond_with(ResponseTemplate::new(200).set_body_json(report(true)))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let saved = console
        .app
        .post("/mappings/save")
        .json(body(&[
            ("path", CONSOLE_FILE),
            ("draft", "grammar: saved\n"),
            ("reason", " Default unit to Celsius "),
            ("sha256", DIGEST),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    saved.assert_redirect_to(format!("/mappings/source/{CONSOLE_FILE}"));
    saved.assert_session_has("notice", "mapping-saved");
}

/// The digest a mapping file is served with, another than the listing's, as
/// when the file changes between the two reads.
const SERVED: &str = "5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e5e";

#[tokio::test]
async fn a_text_served_with_no_digest_opens_no_editor() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    mount(
        &console.bridge,
        "GET",
        &format!("/operator/mappings/{CONSOLE_FILE}"),
        ResponseTemplate::new(200).set_body_raw("grammar: x\n", "application/yaml"),
    )
    .await;
    console
        .app
        .get(format!("/mappings/edit/{CONSOLE_FILE}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(503);
}

#[tokio::test]
async fn a_save_over_a_file_that_changed_is_refused_every_time_and_the_editor_gets_the_newest() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    let file = format!("/operator/mappings/{CONSOLE_FILE}");
    mount(
        &console.bridge,
        "GET",
        &file,
        ResponseTemplate::new(200)
            .insert_header("etag", format!("\"{SERVED}\""))
            .set_body_raw("grammar: theirs\n", "application/yaml"),
    )
    .await;
    Mock::given(method("PUT"))
        .and(path(file.as_str()))
        .and(header("if-match", format!("\"{DIGEST}\"").as_str()))
        .respond_with(problem(412, "precondition-failed"))
        .expect(2)
        .mount(&console.bridge)
        .await;
    for _ in 0..2 {
        let refused = console
            .app
            .post("/mappings/save")
            .json(body(&[
                ("path", CONSOLE_FILE),
                ("draft", "grammar: mine\n"),
                ("reason", "why"),
                ("sha256", DIGEST),
            ]))
            .cookie(SESSION_COOKIE, &session)
            .await;
        refused.assert_status(303);
        refused.assert_session_has("notice", "mapping-moved");
        console
            .app
            .get(format!("/mappings/edit/{CONSOLE_FILE}"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_inertia()
            .equals("draft.file.sha256", SERVED)
            .equals("draft.source", "grammar: theirs\n");
    }
}

#[tokio::test]
async fn a_new_file_is_saved_only_where_none_is() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("PUT"))
        .and(path("/operator/mappings/omocl/new.yml"))
        .and(header("if-none-match", "*"))
        .respond_with(problem(412, "precondition-failed"))
        .expect(1)
        .mount(&console.bridge)
        .await;
    console
        .app
        .post("/mappings/save")
        .json(body(&[
            ("path", "omocl/new.yml"),
            ("draft", "a: b\n"),
            ("reason", "new"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "mapping-exists");
}

#[tokio::test]
async fn a_draft_the_set_does_not_compile_with_goes_back_with_its_report() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "PUT",
        &format!("/operator/mappings/{CONSOLE_FILE}"),
        ResponseTemplate::new(422).set_body_json(report(false)),
    )
    .await;
    let refused = console
        .app
        .post("/mappings/save")
        .json(body(&[
            ("path", CONSOLE_FILE),
            ("draft", "a: b\n"),
            ("reason", "why"),
            ("sha256", DIGEST),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    refused.assert_status(303);
    refused.assert_session_has("notice", "mapping-refused");
    refused.assert_session_has("check", report(false));
}

#[tokio::test]
async fn a_save_of_a_provisioned_path_answers_its_refusal() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "PUT",
        &format!("/operator/mappings/{PROVISIONED_FILE}"),
        problem(409, "provisioned"),
    )
    .await;
    console
        .app
        .post("/mappings/save")
        .json(body(&[
            ("path", PROVISIONED_FILE),
            ("draft", "a: b\n"),
            ("reason", "why"),
            ("sha256", DIGEST),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(409);
}

#[tokio::test]
async fn a_save_without_a_reason_or_under_no_root_is_refused_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    for body in [
        body(&[("path", CONSOLE_FILE), ("draft", "a: b\n"), ("reason", "")]),
        body(&[("path", CONSOLE_FILE), ("draft", "a: b\n")]),
        body(&[
            ("path", "other/a.yml"),
            ("draft", "a: b\n"),
            ("reason", "why"),
        ]),
    ] {
        console
            .app
            .post("/mappings/save")
            .json(body)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_status(422);
    }
    assert_eq!(
        0,
        set_calls(&console.bridge).await,
        "no call reaches the bridge"
    );
}

#[tokio::test]
async fn a_reload_tells_whether_the_set_compiled() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/reload",
        ResponseTemplate::new(200).set_body_json(report(true)),
    )
    .await;
    console
        .app
        .post("/mappings/reload")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "set-reloaded");
}

#[tokio::test]
async fn a_reload_the_set_refuses_is_a_notice() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/reload",
        ResponseTemplate::new(422).set_body_json(report(false)),
    )
    .await;
    console
        .app
        .post("/mappings/reload")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "set-refused");
}

/// A form the console's routes read, as its fields and their values.
pub(crate) fn body(
    fields: &[(&'static str, &'static str)],
) -> std::collections::BTreeMap<&'static str, &'static str> {
    fields.iter().copied().collect()
}
