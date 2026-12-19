// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each mapping file compiled to: the listing's facts, a file's program
//! step by step and its graph. No specification governs the operator
//! surface: our own design; the steps are FHIRconnect v1.0.0's and OMOCL
//! v1.0.0's constructs.

use std::error::Error;

use http::StatusCode;

use super::{Case, OPERATOR, bytes};

/// Returns the JSON document `path` answers with `200`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's wire assertions are JSON"
)]
async fn document(case: &Case, path: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let response = case.get(path, Some(OPERATOR)).await?;
    assert_eq!(StatusCode::OK, response.status(), "{path}");
    Ok(serde_json::from_slice(&bytes(response).await?)?)
}

#[tokio::test]
async fn the_listing_names_each_file_s_state_targets_templates_and_users()
-> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let listing = document(&case, "/operator/mappings").await?;
    let entries = listing.as_array().ok_or("a listing array")?;
    let entry = |path: &str| {
        entries
            .iter()
            .find(|entry| entry["path"] == path)
            .cloned()
            .unwrap_or_default()
    };
    let context = entry("fhirconnect/ferrobridge_facade.context.yml");
    assert_eq!("running", context["state"]);
    assert_eq!("ferrobridge_facade.context", context["name"]);
    assert_eq!(
        serde_json::json!(["ferrobridge.diagnose.v1"]),
        context["templates"]
    );
    assert_eq!(serde_json::json!(["Condition"]), context["targets"]);
    assert_eq!(
        serde_json::json!(["ferrobridge_facade.context"]),
        context["used_by"]
    );
    assert_eq!(serde_json::json!(0), context["records_today"]);
    let model = entry("fhirconnect/ferrobridge_facade.yml");
    assert_eq!("running", model["state"]);
    assert_eq!("ferrobridge_facade", model["name"]);
    assert_eq!(
        serde_json::json!(["ferrobridge_facade.context"]),
        model["used_by"]
    );
    let search = entry("fhirconnect/ferrobridge_facade.search.yml");
    assert_eq!("unused", search["state"]);
    assert_eq!(serde_json::Value::Null, search["records_today"]);
    let omocl = entry("omocl/Specimen_v1.yml");
    assert_eq!("running", omocl["state"]);
    assert_eq!("Specimen_v1", omocl["name"]);
    assert_eq!(serde_json::json!(["specimen"]), omocl["targets"]);
    assert_eq!(
        serde_json::Value::Null,
        omocl["rows_last_run"],
        "a bridge without a run history counts no rows"
    );
    Ok(())
}

#[tokio::test]
async fn a_context_s_program_selects_its_template_reads_each_method_and_writes_its_resource()
-> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let program = document(
        &case,
        "/operator/programs/fhirconnect/ferrobridge_facade.context.yml",
    )
    .await?;
    assert_eq!("fhirconnect", program["language"]);
    assert_eq!("ferrobridge_facade.context", program["name"]);
    let steps = program["steps"].as_array().ok_or("the steps")?;
    let first = steps.first().ok_or("a first step")?;
    assert_eq!("select", first["operation"]);
    assert_eq!("ferrobridge.diagnose.v1", first["source"]);
    assert_eq!("Condition", first["target"]);
    let last = steps.last().ok_or("a last step")?;
    assert_eq!("write", last["operation"]);
    assert_eq!("Condition", last["target"]);
    let read = steps
        .iter()
        .find(|step| step["operation"] == "read" && step["target"] == "$resource.code")
        .ok_or("the read of problemDiagnose")?;
    assert_eq!("ferrobridge_facade", read["mapping"]);
    assert!(
        read["source"]
            .as_str()
            .is_some_and(|source| source.contains("items[at0002]")),
        "{read}"
    );
    assert!(
        program["facts"]["reads"]
            .as_u64()
            .is_some_and(|reads| reads >= 2)
    );
    assert!(
        program["compiled"]
            .as_str()
            .is_some_and(|at| at.ends_with('Z'))
    );
    let root = case.tree.path().to_string_lossy().into_owned();
    assert!(
        !program.to_string().contains(&root),
        "the document names no host directory"
    );
    Ok(())
}

#[tokio::test]
async fn a_model_s_program_holds_its_own_methods_and_names_the_contexts_that_run_it()
-> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let program = document(
        &case,
        "/operator/programs/fhirconnect/ferrobridge_facade.yml",
    )
    .await?;
    assert_eq!(
        serde_json::json!(["ferrobridge_facade.context"]),
        program["used_by"]
    );
    let steps = program["steps"].as_array().ok_or("the steps")?;
    assert_ne!(0, steps.len(), "the model's methods: {program}");
    assert!(
        steps
            .iter()
            .all(|step| step["mapping"] == "ferrobridge_facade"),
        "{program}"
    );
    Ok(())
}

#[tokio::test]
async fn an_omocl_program_selects_its_archetype_reads_each_column_and_writes_its_table()
-> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let program = document(&case, "/operator/programs/omocl/Specimen_v1.yml").await?;
    assert_eq!("omocl", program["language"]);
    assert_eq!(serde_json::json!(["specimen"]), program["targets"]);
    let steps = program["steps"].as_array().ok_or("the steps")?;
    let first = steps.first().ok_or("a first step")?;
    assert_eq!("select", first["operation"]);
    assert_eq!("openEHR-EHR-CLUSTER.specimen.v1", first["source"]);
    assert!(
        steps
            .iter()
            .any(|step| step["operation"] == "read" && step["source"] == "/items[at0034]"),
        "{program}"
    );
    let check = steps
        .iter()
        .find(|step| step["operation"] == "check")
        .ok_or("the record's required columns")?;
    assert!(
        check["target"].as_str().is_some_and(
            |columns| columns.contains("specimen_date") && !columns.contains("quantity")
        ),
        "{check}"
    );
    let write = steps.last().ok_or("a last step")?;
    assert_eq!("write", write["operation"]);
    assert_eq!("specimen", write["target"]);
    Ok(())
}

#[tokio::test]
async fn a_context_s_graph_runs_from_its_template_through_its_model_to_its_resource()
-> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let graph = document(
        &case,
        "/operator/programs/fhirconnect/ferrobridge_facade.context.yml/graph",
    )
    .await?;
    let nodes = graph["nodes"].as_array().ok_or("the nodes")?;
    let kinds: Vec<(&str, &str)> = nodes
        .iter()
        .map(|node| {
            (
                node["kind"].as_str().unwrap_or_default(),
                node["title"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        vec![
            ("source", "ferrobridge.diagnose.v1"),
            ("mapping", "ferrobridge_facade"),
            ("fhir-target", "Condition"),
        ],
        kinds
    );
    for node in nodes {
        assert_eq!("ok", node["health"], "{node}");
        assert_eq!(serde_json::json!(0), node["issues"], "{node}");
        assert_eq!(serde_json::json!(0), node["count"], "{node}");
    }
    let edges: Vec<(&str, &str)> = graph["edges"]
        .as_array()
        .ok_or("the edges")?
        .iter()
        .map(|edge| {
            (
                edge["from"].as_str().unwrap_or_default(),
                edge["to"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        vec![
            (
                "source:ferrobridge.diagnose.v1",
                "mapping:ferrobridge_facade"
            ),
            ("mapping:ferrobridge_facade", "target:Condition"),
        ],
        edges
    );
    Ok(())
}

#[tokio::test]
async fn an_omocl_graph_runs_to_its_cdm_table() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let graph = document(&case, "/operator/programs/omocl/Specimen_v1.yml/graph").await?;
    let nodes = graph["nodes"].as_array().ok_or("the nodes")?;
    assert!(
        nodes
            .iter()
            .any(|node| node["kind"] == "omop-target" && node["title"] == "specimen"),
        "{graph}"
    );
    assert!(
        nodes
            .iter()
            .all(|node| node["count"] == serde_json::Value::Null),
        "a bridge without a run history counts no rows: {graph}"
    );
    Ok(())
}

#[tokio::test]
async fn a_file_compiled_into_no_program_answers_404() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    for path in [
        "/operator/programs/fhirconnect/ferrobridge_facade.search.yml",
        "/operator/programs/fhirconnect/ferrobridge_facade.search.yml/graph",
        "/operator/programs/fhirconnect/absent.yml",
        "/operator/programs/elsewhere/file.yml",
    ] {
        let response = case.get(path, Some(OPERATOR)).await?;
        assert_eq!(StatusCode::NOT_FOUND, response.status(), "{path}");
        assert_eq!(
            Some("application/problem+json"),
            response
                .headers()
                .get(http::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            "{path}"
        );
    }
    Ok(())
}
