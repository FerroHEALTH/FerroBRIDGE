// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The templates over a `wiremock` bridge: each template with the mapping
//! files that name it resolved to their pages, a name the listing does not
//! hold kept without a page, and a refusal answers its own page.

use ferrobridge_operator_api::operator::{Language, Listed, MappingState, Owner};
use ferrobridge_operator_api::templates::{
    Held, HeldReason, OperationalTemplate, TemplateSource, TemplateState,
};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::ResponseTemplate;

use crate::mappings::{DIGEST, mount};
use crate::support::{Console, SESSION_COOKIE};

fn file(path: &str, language: Language, kind: &str, name: &str, target: &str) -> Listed {
    Listed {
        path: path.to_owned(),
        language,
        kind: Some(kind.to_owned()),
        sha256: DIGEST.to_owned(),
        owner: Owner::Provisioned,
        read_only: true,
        diagnostics: Vec::new(),
        name: Some(name.to_owned()),
        state: MappingState::Running,
        templates: vec![String::from("synthetic.vital_signs.v1")],
        targets: vec![target.to_owned()],
        used_by: vec![name.to_owned()],
        records_today: None,
        rows_last_run: None,
    }
}

fn templates() -> Vec<OperationalTemplate> {
    vec![
        OperationalTemplate {
            id: String::from("synthetic.vital_signs.v1"),
            source: Some(TemplateSource::Directory),
            file: Some(String::from("templates/vital_signs.opt")),
            archetypes: vec![String::from("openEHR-EHR-OBSERVATION.body_temperature.v2")],
            contexts: vec![String::from("vital_signs"), String::from("unlisted")],
            mappings: vec![String::from("body_temperature")],
            state: TemplateState::Warnings,
            held: None,
        },
        OperationalTemplate {
            id: String::from("synthetic.missing.v1"),
            source: None,
            file: None,
            archetypes: Vec::new(),
            contexts: Vec::new(),
            mappings: Vec::new(),
            state: TemplateState::Unavailable,
            held: None,
        },
        OperationalTemplate {
            id: String::from("synthetic.report.v1"),
            source: Some(TemplateSource::Shipped),
            file: None,
            archetypes: Vec::new(),
            contexts: Vec::new(),
            mappings: Vec::new(),
            state: TemplateState::Waiting,
            held: Some(Held {
                reason: HeldReason::Missing,
                detail: String::from("the CDR holds no template `synthetic.report.v1`"),
                since: String::from("2026-12-24T09:00:00Z"),
            }),
        },
    ]
}

#[tokio::test]
async fn each_template_names_the_files_that_map_it_with_their_pages() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let bridge = &console.bridge;
    mount(
        bridge,
        "GET",
        "/operator/templates",
        ResponseTemplate::new(200).set_body_json(templates()),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/mappings",
        ResponseTemplate::new(200).set_body_json(vec![
            file(
                "fhirconnect/vital_signs.context.yml",
                Language::Fhirconnect,
                "context",
                "vital_signs",
                "Observation",
            ),
            file(
                "fhirconnect/models/vital_signs.yml",
                Language::Fhirconnect,
                "model",
                "vital_signs",
                "Observation",
            ),
            file(
                "omocl/body_temperature.yml",
                Language::Omocl,
                "mapping",
                "body_temperature",
                "measurement",
            ),
        ]),
    )
    .await;
    let shown = console
        .app
        .get("/templates")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Templates/Index")
        .equals("templates.0.id", "synthetic.vital_signs.v1")
        .equals("templates.0.source", "directory")
        .equals("templates.2.state", "waiting")
        .equals("templates.2.held.reason", "missing")
        .equals("templates.2.held.since", "2026-12-24T09:00:00Z")
        .equals("templates.0.file", "templates/vital_signs.opt")
        .equals("templates.0.state", "warnings")
        .equals(
            "templates.0.contexts.0.path",
            "fhirconnect/vital_signs.context.yml",
        )
        .equals("templates.0.contexts.0.targets.0", "Observation")
        .equals("templates.0.contexts.1.name", "unlisted")
        .equals("templates.0.contexts.1.path", serde_json::Value::Null)
        .equals("templates.0.mappings.0.path", "omocl/body_temperature.yml")
        .equals("templates.0.mappings.0.targets.0", "measurement")
        .equals("templates.1.source", serde_json::Value::Null)
        .equals("templates.1.state", "unavailable");
}

#[tokio::test]
async fn a_refused_read_answers_its_page_never_an_empty_list() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let bridge = &console.bridge;
    mount(
        bridge,
        "GET",
        "/operator/templates",
        refusal(403, "not-permitted"),
    )
    .await;
    mount(
        bridge,
        "GET",
        "/operator/mappings",
        ResponseTemplate::new(200).set_body_json(Vec::<Listed>::new()),
    )
    .await;
    console
        .app
        .get("/templates")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}
