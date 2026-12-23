// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A mapping file's flow over a `wiremock` bridge: the page draws the graph
//! the bridge derives from the file's program, none for a file the load
//! compiled no program from, and a refusal answers its own page.

use ferrobridge_operator_api::programs::{Edge, Field, Graph, Health, Node, NodeKind};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::ResponseTemplate;

use crate::mappings::{CONSOLE_FILE, mount, mount_set};
use crate::support::{Console, SESSION_COOKIE};

/// The graph of [`CONSOLE_FILE`]: its template, its mapping with one open
/// failure, its terminology and its table.
fn graph() -> Graph {
    let node = |id: &str, kind, title: &str, issues, health| Node {
        id: id.to_owned(),
        kind,
        title: title.to_owned(),
        fields: Vec::new(),
        count: Some(12),
        issues,
        health,
    };
    let edge = |from: &str, to: &str, issues| Edge {
        from: from.to_owned(),
        to: to.to_owned(),
        issues,
    };
    Graph {
        path: CONSOLE_FILE.to_owned(),
        nodes: vec![
            node(
                "source:synthetic.v1",
                NodeKind::Source,
                "synthetic.v1",
                0,
                Health::Ok,
            ),
            Node {
                fields: vec![Field {
                    source: String::from("/data/events/data/items[at0004]"),
                    target: String::from("value_as_number"),
                }],
                ..node(
                    "mapping:body_temperature",
                    NodeKind::Mapping,
                    "body_temperature",
                    1,
                    Health::Warning,
                )
            },
            node("terminology", NodeKind::Terminology, "ucum", 0, Health::Ok),
            node(
                "target:measurement",
                NodeKind::OmopTarget,
                "measurement",
                1,
                Health::Warning,
            ),
        ],
        edges: vec![
            edge("source:synthetic.v1", "mapping:body_temperature", 0),
            edge("mapping:body_temperature", "terminology", 0),
            edge("mapping:body_temperature", "target:measurement", 1),
        ],
    }
}

#[tokio::test]
async fn a_file_shows_its_flow_as_the_bridge_draws_it() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    mount(
        &console.bridge,
        "GET",
        &format!("/operator/programs/{CONSOLE_FILE}/graph"),
        ResponseTemplate::new(200).set_body_json(graph()),
    )
    .await;
    console
        .app
        .get(format!("/mappings/flow/{CONSOLE_FILE}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Mappings/Flow")
        .equals("mapping.file.path", CONSOLE_FILE)
        .equals("mapping.graph.nodes.1.kind", "mapping")
        .equals("mapping.graph.nodes.1.issues", 1)
        .equals("mapping.graph.nodes.1.health", "warning")
        .equals("mapping.graph.nodes.1.fields.0.target", "value_as_number")
        .equals("mapping.graph.edges.2.to", "target:measurement")
        .equals("mapping.graph.edges.2.issues", 1);
}

#[tokio::test]
async fn a_file_compiled_into_no_program_draws_no_flow() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    mount(
        &console.bridge,
        "GET",
        &format!("/operator/programs/{CONSOLE_FILE}/graph"),
        refusal(404, "not-found"),
    )
    .await;
    console
        .app
        .get(format!("/mappings/flow/{CONSOLE_FILE}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Mappings/Flow")
        .equals("mapping.graph", serde_json::Value::Null);
}

#[tokio::test]
async fn a_refused_graph_answers_its_page_never_an_empty_flow() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount_set(&console.bridge).await;
    mount(
        &console.bridge,
        "GET",
        &format!("/operator/programs/{CONSOLE_FILE}/graph"),
        refusal(403, "not-permitted"),
    )
    .await;
    console
        .app
        .get(format!("/mappings/flow/{CONSOLE_FILE}"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}
