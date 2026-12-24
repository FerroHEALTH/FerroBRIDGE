// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The test pages over a `wiremock` bridge: each tab offers the targets its
//! direction maps through and the saved cases of its direction, opens with
//! a template's example or a saved case, runs a sample through the bridge's
//! own operation and draws what it answered, and keeps a run as a test
//! case. A refusal the tab does not draw answers its own page.

use app::views::test_pages::{Answer, Ran};
use ferrobridge_operator_api::operator::{Counts, EngineState, Omocl, Program};
use ferrobridge_operator_api::samples::{DryRun, Issue, Outcome};
use ferrobridge_operator_api::templates::{OperationalTemplate, TemplateSource, TemplateState};
use ferrobridge_operator_api::test_cases::{Direction, Summary, TestCases};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_string, body_string_contains, header, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::mappings::{body, mount};
use crate::support::{Console, SESSION_COOKIE};

/// A synthetic canonical composition, as a sample's text.
const COMPOSITION: &str = r#"{"_type":"COMPOSITION","name":{"value":"Synthetic"}}"#;

fn template(
    id: &str,
    contexts: &[&str],
    mappings: &[&str],
    state: TemplateState,
) -> OperationalTemplate {
    OperationalTemplate {
        id: id.to_owned(),
        source: Some(TemplateSource::Cdr),
        file: None,
        archetypes: Vec::new(),
        contexts: contexts.iter().map(|&each| each.to_owned()).collect(),
        mappings: mappings.iter().map(|&each| each.to_owned()).collect(),
        state,
        held: None,
    }
}

fn case(id: &str, direction: Direction) -> Summary {
    Summary {
        id: id.to_owned(),
        name: format!("Synthetic case {id}"),
        direction,
        target: String::from("synthetic.vital_signs.v1"),
        author: String::from("synthetic-operator"),
        created: String::from("2026-12-19T10:00:00Z"),
    }
}

fn outcome(severity: &str) -> Outcome {
    Outcome {
        resource_type: String::from("OperationOutcome"),
        issue: vec![Issue {
            severity: severity.to_owned(),
            code: String::from("processing"),
            diagnostics: Some(String::from("The synthetic sample breaks its template.")),
            expression: Vec::new(),
        }],
    }
}

/// Mounts the templates and the saved cases every tab but Validate reads.
async fn mount_tab(console: &Console) {
    mount(
        &console.bridge,
        "GET",
        "/operator/templates",
        ResponseTemplate::new(200).set_body_json(vec![
            template(
                "synthetic.vital_signs.v1",
                &["vital_signs"],
                &["body_temperature"],
                TemplateState::Compiled,
            ),
            template(
                "synthetic.omop_only.v1",
                &[],
                &["person"],
                TemplateState::Compiled,
            ),
            template(
                "synthetic.missing.v1",
                &["missing"],
                &[],
                TemplateState::Unavailable,
            ),
        ]),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/test-cases",
        ResponseTemplate::new(200).set_body_json(TestCases {
            cases: vec![case("7", Direction::ToFhir), case("8", Direction::ToOmop)],
        }),
    )
    .await;
}

#[tokio::test]
async fn a_tab_offers_the_templates_its_direction_maps_and_its_own_cases() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_tab(&console).await;
    for (at, target, cases) in [
        ("/test", "synthetic.vital_signs.v1", "7"),
        ("/test/to-omop", "synthetic.omop_only.v1", "8"),
    ] {
        let shown = console.app.get(at).cookie(SESSION_COOKIE, &session).await;
        shown.assert_ok();
        let page = shown.assert_inertia();
        page.component("Test/Show")
            .has_count("test.targets", 1 + usize::from(at == "/test/to-omop"))
            .equals("test.cases.0.id", cases)
            .has_count("test.cases", 1)
            .equals("test.sample", serde_json::Value::Null);
        if at == "/test" {
            page.equals("test.tab", "to-fhir")
                .equals("test.targets.0", target);
        } else {
            page.equals("test.tab", "to-omop")
                .equals("test.targets.1", target);
        }
    }
}

#[tokio::test]
async fn the_validate_tab_offers_the_profiles_the_contexts_write() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_tab(&console).await;
    let program = |profile: &str| Program {
        context: String::from("vital_signs"),
        file: None,
        template: String::from("synthetic.vital_signs.v1"),
        profile: profile.to_owned(),
        profile_version: String::from("1.0.0"),
        resource_type: String::from("Observation"),
        models: Vec::new(),
        search: None,
    };
    mount(
        &console.bridge,
        "GET",
        "/operator/state",
        ResponseTemplate::new(200).set_body_json(EngineState {
            contexts: vec![
                program("https://example.org/fhir/StructureDefinition/b"),
                program("https://example.org/fhir/StructureDefinition/a"),
                program("https://example.org/fhir/StructureDefinition/b"),
            ],
            templates: Vec::new(),
            omocl: Omocl {
                files: Vec::new(),
                valid: true,
            },
            counts: Counts {
                fhirconnect_files: 1,
                contexts: 3,
                programs: 3,
                templates: 1,
                omocl_files: 0,
            },
            diagnostics: Vec::new(),
        }),
    )
    .await;
    console
        .app
        .get("/test/validate")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("test.tab", "validate")
        .equals(
            "test.targets",
            vec![
                "https://example.org/fhir/StructureDefinition/a",
                "https://example.org/fhir/StructureDefinition/b",
            ],
        )
        .has_count("test.cases", 0);
}

#[tokio::test]
async fn a_tab_opens_with_a_templates_example_or_says_it_has_none() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_tab(&console).await;
    mount(
        &console.bridge,
        "GET",
        "/operator/templates/synthetic.vital_signs.v1/example",
        ResponseTemplate::new(200).set_body_raw(COMPOSITION, "application/json"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/templates/synthetic.omop_only.v1/example",
        refusal(422, "no-example"),
    )
    .await;
    console
        .app
        .get("/test?template=synthetic.vital_signs.v1")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("test.sample.target", "synthetic.vital_signs.v1")
        .equals("test.sample.text", COMPOSITION)
        .equals("test.sample.expected", serde_json::Value::Null);
    console
        .app
        .get("/test/to-omop?template=synthetic.omop_only.v1")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("test.sample", serde_json::Value::Null)
        .equals("test.no_example", "synthetic.omop_only.v1");
}

#[tokio::test]
async fn a_tab_opens_with_a_saved_case_and_its_expected_output() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_tab(&console).await;
    mount(
        &console.bridge,
        "GET",
        "/operator/test-cases/7",
        ResponseTemplate::new(200).set_body_raw(
            r#"{"id":"7","name":"Synthetic case 7","direction":"to-fhir","target":"synthetic.vital_signs.v1","author":"synthetic-operator","created":"2026-12-19T10:00:00Z","sample":{"_type":"COMPOSITION"},"expected":{"resourceType":"Bundle","type":"collection"}}"#,
            "application/json",
        ),
    )
    .await;
    console
        .app
        .get("/test?case=7")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("test.sample.case", "7")
        .equals("test.sample.text", r#"{"_type":"COMPOSITION"}"#)
        .equals(
            "test.sample.expected",
            r#"{"resourceType":"Bundle","type":"collection"}"#,
        );
}

#[tokio::test]
async fn an_address_the_tab_does_not_offer_is_not_found_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_tab(&console).await;
    for at in [
        "/test/to-fhir",
        "/test/nonsense",
        "/test?template=synthetic.unknown.v1",
        "/test?template=synthetic.missing.v1",
        "/test/to-openehr?template=synthetic.vital_signs.v1",
        "/test?case=8",
        "/test?case=99",
    ] {
        console
            .app
            .get(at)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_not_found();
    }
    let reached = console.bridge.received_requests().await.unwrap_or_default();
    assert!(
        reached
            .iter()
            .all(|request| !request.url.path().ends_with("/example")
                && !request.url.path().starts_with("/operator/test-cases/")),
        "no example and no case was read"
    );
}

#[tokio::test]
async fn a_bridge_that_keeps_no_cases_offers_none() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/templates",
        ResponseTemplate::new(200).set_body_json(Vec::<OperationalTemplate>::new()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/test-cases",
        refusal(409, "not-configured"),
    )
    .await;
    console
        .app
        .get("/test")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .equals("test.cases", serde_json::Value::Null)
        .has_count("test.targets", 0);
}

#[tokio::test]
async fn a_refused_read_answers_its_page_never_an_empty_tab() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/templates",
        refusal(403, "not-permitted"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/test-cases",
        ResponseTemplate::new(200).set_body_json(TestCases::default()),
    )
    .await;
    console
        .app
        .get("/test")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

#[tokio::test]
async fn a_run_posts_the_sample_to_the_direct_form_and_goes_back_with_the_output() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let bundle = r#"{"resourceType":"Bundle","type":"collection","entry":[]}"#;
    Mock::given(method("POST"))
        .and(path("/fhir/tofhir"))
        .and(query_param("templateId", "synthetic.vital_signs.v1"))
        .and(header("content-type", "application/openehr+json"))
        .and(body_string(COMPOSITION))
        .respond_with(ResponseTemplate::new(200).set_body_raw(bundle, "application/fhir+json"))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let ran = console
        .app
        .post("/test/run")
        .json(body(&[
            ("direction", "to-fhir"),
            ("target", "synthetic.vital_signs.v1"),
            ("sample", COMPOSITION),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    ran.assert_status(303);
    ran.assert_session_has(
        "ran",
        Ran {
            direction: Direction::ToFhir,
            target: String::from("synthetic.vital_signs.v1"),
            case: None,
            answer: Answer::Mapped,
            output: Some(bundle.to_owned()),
            matches: None,
        },
    );
}

#[tokio::test]
async fn a_run_to_openehr_names_its_format_and_a_refusal_is_drawn() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let refusal = serde_json::to_string(&outcome("error")).expect("the outcome serializes");
    Mock::given(method("POST"))
        .and(path("/fhir/toopenehr"))
        .and(query_param("templateId", "synthetic.vital_signs.v1"))
        .and(query_param("format", "flat"))
        .and(header("content-type", "application/fhir+json"))
        .respond_with(
            ResponseTemplate::new(422).set_body_raw(refusal.clone(), "application/fhir+json"),
        )
        .expect(1)
        .mount(&console.bridge)
        .await;
    let ran = console
        .app
        .post("/test/run")
        .json(body(&[
            ("direction", "to-openehr"),
            ("target", "synthetic.vital_signs.v1"),
            ("sample", r#"{"resourceType":"Observation"}"#),
            ("format", "flat"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    ran.assert_session_has(
        "ran",
        Ran {
            direction: Direction::ToOpenehr,
            target: String::from("synthetic.vital_signs.v1"),
            case: None,
            answer: Answer::Refused(outcome("error")),
            output: Some(refusal),
            matches: None,
        },
    );
}

#[tokio::test]
async fn a_dry_run_and_a_validation_answer_their_documents() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let dry_run = DryRun {
        template: String::from("synthetic.vital_signs.v1"),
        tables: Vec::new(),
        refusals: Vec::new(),
    };
    Mock::given(method("POST"))
        .and(path("/operator/omop/transform"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&dry_run))
        .expect(1)
        .mount(&console.bridge)
        .await;
    Mock::given(method("POST"))
        .and(path("/operator/validate"))
        .and(query_param(
            "profile",
            "https://example.org/fhir/StructureDefinition/a",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(outcome("warning")))
        .expect(1)
        .mount(&console.bridge)
        .await;
    for (direction, target, answer) in [
        (
            "to-omop",
            "synthetic.vital_signs.v1",
            Answer::DryRun(dry_run.clone()),
        ),
        (
            "validate",
            "https://example.org/fhir/StructureDefinition/a",
            Answer::Validated(outcome("warning")),
        ),
    ] {
        let ran = console
            .app
            .post("/test/run")
            .json(body(&[
                ("direction", direction),
                ("target", target),
                ("sample", COMPOSITION),
            ]))
            .cookie(SESSION_COOKIE, &session)
            .await;
        ran.assert_status(303);
        let shown: Ran = serde_json::from_value(
            ran.session("ran")
                .cloned()
                .expect("the run is left for the tab"),
        )
        .expect("the run reads");
        assert_eq!(answer, shown.answer, "{direction}");
    }
}

#[tokio::test]
async fn a_sample_the_bridge_cannot_read_or_does_not_serve_is_drawn_without_output() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/omop/transform",
        refusal(400, "bad-sample"),
    )
    .await;
    mount(
        &console.bridge,
        "POST",
        "/operator/validate",
        refusal(404, "not-found"),
    )
    .await;
    for (direction, answer) in [
        ("to-omop", Answer::BadSample),
        ("validate", Answer::NotServed),
    ] {
        let ran = console
            .app
            .post("/test/run")
            .json(body(&[
                ("direction", direction),
                ("target", "synthetic"),
                ("sample", "[]"),
            ]))
            .cookie(SESSION_COOKIE, &session)
            .await;
        let shown: Ran = serde_json::from_value(
            ran.session("ran")
                .cloned()
                .expect("the run is left for the tab"),
        )
        .expect("the run reads");
        assert_eq!(answer, shown.answer, "{direction}");
        assert_eq!(None, shown.output, "{direction}");
    }
}

#[tokio::test]
async fn a_saved_case_runs_on_the_bridge_which_compares_it() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/test-cases/7/run"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            r#"{"output":{"resourceType":"Bundle","type":"collection"},"matches":false}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let ran = console
        .app
        .post("/test/run")
        .json(body(&[
            ("direction", "to-fhir"),
            ("target", "synthetic.vital_signs.v1"),
            ("sample", "{}"),
            ("case", "7"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    ran.assert_session_has(
        "ran",
        Ran {
            direction: Direction::ToFhir,
            target: String::from("synthetic.vital_signs.v1"),
            case: Some(String::from("7")),
            answer: Answer::Mapped,
            output: Some(String::from(
                r#"{"resourceType":"Bundle","type":"collection"}"#,
            )),
            matches: Some(false),
        },
    );
}

#[tokio::test]
async fn a_run_the_bridge_cannot_take_is_refused_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let signed_in = console
        .bridge
        .received_requests()
        .await
        .unwrap_or_default()
        .len();
    for body in [
        body(&[("direction", "sideways"), ("target", "t"), ("sample", "{}")]),
        body(&[
            ("direction", "to-openehr"),
            ("target", "t"),
            ("sample", "{}"),
            ("format", "structured"),
        ]),
        body(&[
            ("direction", "to-fhir"),
            ("target", "t"),
            ("sample", "{}"),
            ("case", "../7"),
        ]),
    ] {
        console
            .app
            .post("/test/run")
            .json(body)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_status(422);
    }
    assert_eq!(
        signed_in,
        console
            .bridge
            .received_requests()
            .await
            .unwrap_or_default()
            .len(),
        "nothing reached the bridge after the sign-in"
    );
}

#[tokio::test]
async fn a_failing_bridge_answers_the_unavailable_page() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/fhir/tofhir",
        ResponseTemplate::new(502),
    )
    .await;
    console
        .app
        .post("/test/run")
        .json(body(&[
            ("direction", "to-fhir"),
            ("target", "t"),
            ("sample", COMPOSITION),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(503);
}

#[tokio::test]
async fn a_kept_run_is_saved_as_a_test_case_and_opens_its_tab() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("POST"))
        .and(path("/operator/test-cases"))
        .and(body_string_contains(
            r#""name":"Fever without unit","direction":"to-omop""#,
        ))
        .and(body_string_contains(r#""sample":{"_type":"COMPOSITION"}"#))
        .and(body_string_contains(r#""tables":[]"#))
        .respond_with(ResponseTemplate::new(201).set_body_json(case("12", Direction::ToOmop)))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let kept = console
        .app
        .post("/test/cases")
        .json(body(&[
            ("name", "Fever without unit"),
            ("direction", "to-omop"),
            ("target", "synthetic.vital_signs.v1"),
            ("sample", r#"{"_type":"COMPOSITION"}"#),
            (
                "expected",
                r#"{"template":"synthetic.vital_signs.v1","tables":[],"refusals":[]}"#,
            ),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await;
    kept.assert_redirect_to("/test/to-omop?case=12");
    kept.assert_session_has("notice", "test-case-saved");
}

#[tokio::test]
async fn a_case_is_kept_only_as_json_and_only_where_the_bridge_keeps_cases() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    console
        .app
        .post("/test/cases")
        .json(body(&[
            ("name", "Broken"),
            ("direction", "to-fhir"),
            ("target", "t"),
            ("sample", "not json"),
            ("expected", "{}"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(422);
    mount(
        &console.bridge,
        "POST",
        "/operator/test-cases",
        refusal(409, "not-configured"),
    )
    .await;
    console
        .app
        .post("/test/cases")
        .json(body(&[
            ("name", "Kept nowhere"),
            ("direction", "to-fhir"),
            ("target", "t"),
            ("sample", "{}"),
            ("expected", "{}"),
        ]))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "test-cases-off");
}

#[tokio::test]
async fn a_deleted_case_is_removed_on_the_bridge_and_its_tab_opens_afresh() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("DELETE"))
        .and(path("/operator/test-cases/8"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&console.bridge)
        .await;
    let removed = console
        .app
        .delete("/test/to-omop/cases/8")
        .cookie(SESSION_COOKIE, &session)
        .await;
    removed.assert_redirect_to("/test/to-omop");
    removed.assert_session_has("notice", "test-case-removed");
}

#[tokio::test]
async fn a_case_already_gone_or_kept_nowhere_is_told_and_a_refusal_answers_its_page() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    for (id, answer, notice) in [
        ("1", refusal(404, "not-found"), "test-case-gone"),
        ("2", refusal(409, "not-configured"), "test-cases-off"),
    ] {
        mount(
            &console.bridge,
            "DELETE",
            &format!("/operator/test-cases/{id}"),
            answer,
        )
        .await;
        let removed = console
            .app
            .delete(format!("/test/to-fhir/cases/{id}"))
            .cookie(SESSION_COOKIE, &session)
            .await;
        removed.assert_redirect_to("/test");
        removed.assert_session_has("notice", notice);
    }
    mount(
        &console.bridge,
        "DELETE",
        "/operator/test-cases/3",
        refusal(403, "not-permitted"),
    )
    .await;
    console
        .app
        .delete("/test/validate/cases/3")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(403);
}

#[tokio::test]
async fn a_delete_of_an_address_the_console_does_not_offer_is_not_found_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    for at in [
        "/test/sideways/cases/7",
        "/test/to-fhir/cases/not%20an%20id",
    ] {
        console
            .app
            .delete(at)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_not_found();
    }
    let received = console.bridge.received_requests().await.unwrap_or_default();
    assert!(
        received
            .iter()
            .all(|request| request.method.as_str() != "DELETE"),
        "an address the console does not offer reaches no bridge call"
    );
}
