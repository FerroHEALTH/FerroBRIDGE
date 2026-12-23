// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The versions over a `wiremock` bridge: the page reads every revision and
//! the one it shows with the operator's own token, and an apply and an
//! import reach the bridge with the reason and the precondition and go back
//! with a notice.

use ferrobridge_operator_api::revisions::{FileChange, FileDiff, Origin, RevisionDiff};
use ferrobridge_testkit::problems::refusal;
use laravel::http::client::Attachment;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_string, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::mappings::{CONSOLE_FILE, body, mount, mount_set, report, revision, set_calls};
use crate::support::{Console, SESSION_COOKIE};

#[tokio::test]
async fn the_versions_show_the_newest_revision_with_its_changes() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    mount(
        &console.bridge,
        "GET",
        "/operator/revisions/14",
        ResponseTemplate::new(200).set_body_json(revision("14", Origin::Import, false)),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/revisions/14/diff",
        ResponseTemplate::new(200).set_body_json(RevisionDiff {
            from: Some(String::from("13")),
            to: String::from("14"),
            files: vec![FileDiff {
                path: CONSOLE_FILE.to_owned(),
                change: FileChange::Changed,
                from_sha256: Some(String::from("00")),
                to_sha256: Some(String::from("11")),
                unified: String::from("@@ -1 +1 @@\n-a\n+b\n+c\n"),
            }],
        }),
    )
    .await;
    console
        .app
        .get("/versions")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Versions/Index")
        .equals("versions.running", "13")
        .equals("versions.revisions.0.id", "14")
        .equals("versions.selected.revision.origin", "import")
        .equals("versions.selected.changes.0.added", 2)
        .equals("versions.selected.changes.0.removed", 1);
}

#[tokio::test]
async fn a_revision_the_bridge_does_not_hold_or_that_is_no_number_is_not_found() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    mount(
        &console.bridge,
        "GET",
        "/operator/revisions/99",
        refusal(404, "not-found"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/revisions/99/diff",
        refusal(404, "not-found"),
    )
    .await;
    for at in ["/versions/99", "/versions/latest"] {
        console
            .app
            .get(at)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_not_found();
    }
}

#[tokio::test]
async fn a_revision_exports_as_the_zip_the_bridge_holds() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/revisions/14/export",
        ResponseTemplate::new(200).set_body_raw("PK synthetic", "application/zip"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/revisions/99/export",
        refusal(404, "not-found"),
    )
    .await;
    let exported = console
        .app
        .get("/versions/14/export")
        .cookie(SESSION_COOKIE, &session)
        .await;
    exported.assert_ok();
    exported.assert_header("content-type", "application/zip");
    exported.assert_header(
        "content-disposition",
        "attachment; filename=\"ferrobridge-mappings-14.zip\"",
    );
    exported.assert_header("cache-control", "no-store");
    assert_eq!("PK synthetic", exported.text());
    for at in ["/versions/99/export", "/versions/latest/export"] {
        console
            .app
            .get(at)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_not_found();
    }
}

#[tokio::test]
async fn an_apply_names_the_running_revision_and_its_reason() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/revisions/12/apply"))
        .and(header("if-match", "\"13\""))
        .and(header("ferrobridge-reason", "Default unit refused"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"15\"")
                .set_body_json(report(true)),
        )
        .expect(1)
        .mount(&console.bridge)
        .await;
    let applied = console
        .app
        .post("/versions/12/apply")
        .json(body(&[
            ("reason", "Default unit refused"),
            ("running", "13"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    applied.assert_redirect_to("/versions/15");
    applied.assert_session_has("notice", "revision-applied");
}

#[tokio::test]
async fn an_apply_over_a_revision_that_moved_on_is_a_notice() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/revisions/12/apply",
        refusal(412, "precondition-failed"),
    )
    .await;
    console
        .app
        .post("/versions/12/apply")
        .json(body(&[("reason", "why"), ("running", "13")]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "revision-moved");
}

#[tokio::test]
async fn an_apply_without_a_reason_is_refused_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    console
        .app
        .post("/versions/12/apply")
        .json(body(&[("reason", ""), ("running", "13")]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(422);
    assert_eq!(
        0,
        set_calls(&console.bridge).await,
        "no call reaches the bridge"
    );
}

#[tokio::test]
async fn an_import_sends_the_zip_and_applies_it_when_asked() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/revisions/import"))
        .and(header("content-type", "application/zip"))
        .and(header("ferrobridge-reason", "December set"))
        .and(body_string("PK synthetic"))
        .respond_with(
            ResponseTemplate::new(201)
                .insert_header("etag", "\"14\"")
                .set_body_json(report(true)),
        )
        .expect(2)
        .mount(&console.bridge)
        .await;
    Mock::given(method("POST"))
        .and(path("/operator/revisions/14/apply"))
        .and(header("if-match", "\"13\""))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"15\"")
                .set_body_json(report(true)),
        )
        .expect(1)
        .mount(&console.bridge)
        .await;
    let kept = console
        .app
        .post("/versions/import")
        .attach(
            "archive",
            Attachment::from_data(b"PK synthetic".to_vec(), "set.zip"),
        )
        .form([
            ("reason", "December set"),
            ("after", "record"),
            ("running", "13"),
        ])
        .cookie(SESSION_COOKIE, &session)
        .await;
    kept.assert_redirect_to("/versions/14");
    kept.assert_session_has("notice", "set-imported");
    let applied = console
        .app
        .post("/versions/import")
        .attach(
            "archive",
            Attachment::from_data(b"PK synthetic".to_vec(), "set.zip"),
        )
        .form([
            ("reason", "December set"),
            ("after", "apply"),
            ("running", "13"),
        ])
        .cookie(SESSION_COOKIE, &session)
        .await;
    applied.assert_redirect_to("/versions/15");
    applied.assert_session_has("notice", "set-imported-applied");
}

#[tokio::test]
async fn an_import_the_set_does_not_compile_with_goes_back_with_its_report() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/revisions/import",
        ResponseTemplate::new(422).set_body_json(report(false)),
    )
    .await;
    let refused = console
        .app
        .post("/versions/import")
        .attach(
            "archive",
            Attachment::from_data(b"PK synthetic".to_vec(), "set.zip"),
        )
        .form([("reason", "December set"), ("after", "apply")])
        .cookie(SESSION_COOKIE, &session)
        .await;
    refused.assert_session_has("notice", "import-refused");
    refused.assert_session_has("check", report(false));
}
