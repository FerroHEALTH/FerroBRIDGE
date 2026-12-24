// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The website's fixtures (`tests/site`): a healthy bridge with no open
//! failure, and two mapping flows, one to FHIR and one to OMOP. A file's
//! language decides which of the two it writes, so no flow has both. Every
//! template and count is invented.

use ferrobridge_operator_api::failures::{Counts, Page};
use ferrobridge_operator_api::operator::{Language, Listed, MappingState, Owner};
use ferrobridge_operator_api::programs::{Edge, Graph, Health, Node, NodeKind};
use ferrohealth_health::document::{IndicatorState, Phase, Readiness, State};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The `FHIRconnect` file, whose context runs four mappings.
const FHIR: &str = "fhirconnect/vital_signs.context.yml";

/// The OMOCL file.
const OMOP: &str = "omocl/body_temperature.yml";

/// The template both files read.
const TEMPLATE: &str = "vital_signs.v1";

/// A bridge that is ready, with every check up.
fn readiness() -> Readiness {
    Readiness {
        state: State::Up,
        phase: Phase::Serving,
        indicators: ["cdm", "cdr", "identity-store", "state"]
            .into_iter()
            .map(|name| IndicatorState {
                name: name.to_owned(),
                state: State::Up,
                detail: None,
            })
            .collect(),
    }
}

/// A queue with no open failure.
fn no_failure() -> Page {
    Page {
        failures: Vec::new(),
        total: 0,
        counts: Counts {
            open: 0,
            resolved: 184,
            dismissed: 23,
        },
        mappings: Vec::new(),
    }
}

/// One file of the running set, as `GET /operator/mappings` lists it.
fn listed(file: &str, language: Language, name: &str, target: &str, count: u64) -> Listed {
    let fhir = language == Language::Fhirconnect;
    Listed {
        path: file.to_owned(),
        language,
        kind: Some(String::from(if fhir { "context" } else { "mapping" })),
        sha256: "9f2c41a0".repeat(8),
        owner: Owner::Provisioned,
        read_only: true,
        diagnostics: Vec::new(),
        name: Some(name.to_owned()),
        state: MappingState::Running,
        templates: vec![TEMPLATE.to_owned()],
        targets: vec![target.to_owned()],
        used_by: vec![name.to_owned()],
        records_today: fhir.then_some(count),
        rows_last_run: (!fhir).then_some(count),
    }
}

/// A node with nothing open against it.
fn node(id: String, kind: NodeKind, title: &str, count: Option<u64>) -> Node {
    Node {
        id,
        kind,
        title: title.to_owned(),
        fields: Vec::new(),
        count,
        issues: 0,
        health: Health::Ok,
    }
}

/// The flow of `file` as the bridge derives it: its template, its `mappings`,
/// the terminology they look up in and the target they write.
fn graph(
    file: &str,
    mappings: &[&str],
    terminology: Option<&str>,
    (kind, target): (NodeKind, &str),
    (read, written): (Option<u64>, u64),
) -> Graph {
    let source = format!("source:{TEMPLATE}");
    let written_to = format!("target:{target}");
    let edge = |from: &str, to: &str| Edge {
        from: from.to_owned(),
        to: to.to_owned(),
        issues: 0,
    };
    let mut nodes = vec![node(source.clone(), NodeKind::Source, TEMPLATE, read)];
    let mut edges = Vec::new();
    for mapping in mappings {
        let id = format!("mapping:{mapping}");
        edges.push(edge(&source, &id));
        if terminology.is_some() {
            edges.push(edge(&id, "terminology"));
        }
        edges.push(edge(&id, &written_to));
        nodes.push(node(id, NodeKind::Mapping, mapping, Some(written)));
    }
    if let Some(title) = terminology {
        nodes.push(node(
            String::from("terminology"),
            NodeKind::Terminology,
            title,
            None,
        ));
    }
    nodes.push(node(written_to, kind, target, Some(written)));
    Graph {
        path: file.to_owned(),
        nodes,
        edges,
    }
}

/// Mounts the healthy answers on `bridge`. The first mock that matches
/// answers, so they are mounted before those of the reviewer's screens.
pub(super) async fn mount(bridge: &MockServer) {
    let files = [
        listed(
            FHIR,
            Language::Fhirconnect,
            "vital_signs",
            "Observation",
            1_204,
        ),
        listed(
            OMOP,
            Language::Omocl,
            "body_temperature",
            "measurement",
            3_584,
        ),
    ];
    let fhir = graph(
        FHIR,
        &[
            "blood_pressure",
            "body_temperature",
            "heart_rate",
            "oxygen_saturation",
        ],
        None,
        (NodeKind::FhirTarget, "Observation"),
        (Some(1_204), 1_204),
    );
    let omop = graph(
        OMOP,
        &["body_temperature"],
        Some("OMOP vocabulary"),
        (NodeKind::OmopTarget, "measurement"),
        (None, 3_584),
    );
    for (at, answer) in [
        (
            String::from("/operator/readiness"),
            ResponseTemplate::new(200).set_body_json(readiness()),
        ),
        (
            String::from("/operator/failures"),
            ResponseTemplate::new(200).set_body_json(no_failure()),
        ),
        (
            String::from("/operator/mappings"),
            ResponseTemplate::new(200).set_body_json(files),
        ),
        (
            format!("/operator/programs/{FHIR}/graph"),
            ResponseTemplate::new(200).set_body_json(fhir),
        ),
        (
            format!("/operator/programs/{OMOP}/graph"),
            ResponseTemplate::new(200).set_body_json(omop),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(at.as_str()))
            .respond_with(answer)
            .mount(bridge)
            .await;
    }
}
