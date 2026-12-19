// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The example composition of a template the running set compiled against.
//! No specification governs the operator surface: our own design.

use std::error::Error;

use http::StatusCode;

use super::{Case, OPERATOR, bytes};

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_loaded_template_answers_its_example_composition() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let response = case
        .get(
            "/operator/templates/ferrobridge.diagnose.v1/example",
            Some(OPERATOR),
        )
        .await?;
    assert_eq!(StatusCode::OK, response.status());
    let composition: serde_json::Value = serde_json::from_slice(&bytes(response).await?)?;
    assert_eq!("COMPOSITION", composition["_type"], "{composition}");
    assert_eq!(
        "ferrobridge.diagnose.v1", composition["archetype_details"]["template_id"]["value"],
        "{composition}"
    );
    assert!(
        composition["content"]
            .as_array()
            .is_some_and(|content| !content.is_empty()),
        "{composition}"
    );
    Ok(())
}

#[tokio::test]
async fn a_template_the_set_does_not_hold_is_not_found() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let response = case
        .get(
            "/operator/templates/no.such.template/example",
            Some(OPERATOR),
        )
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, response.status());
    Ok(())
}

#[tokio::test]
async fn the_example_route_needs_the_operator_scope() -> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let response = case
        .get("/operator/templates/ferrobridge.diagnose.v1/example", None)
        .await?;
    assert_eq!(StatusCode::UNAUTHORIZED, response.status());
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_list_names_each_template_with_its_source_archetypes_contexts_and_state()
-> Result<(), Box<dyn Error>> {
    let case = Case::new().await?;
    let response = case.get("/operator/templates", Some(OPERATOR)).await?;
    assert_eq!(StatusCode::OK, response.status());
    let templates: serde_json::Value = serde_json::from_slice(&bytes(response).await?)?;
    let list = templates.as_array().ok_or("a template array")?;
    assert_eq!(1, list.len(), "{templates}");
    let template = list.first().ok_or("one template")?;
    assert_eq!("ferrobridge.diagnose.v1", template["id"]);
    assert_eq!("directory", template["source"]);
    assert_eq!("diagnose.opt", template["file"]);
    assert_eq!("compiled", template["state"]);
    assert_eq!(
        serde_json::json!(["ferrobridge_facade.context"]),
        template["contexts"]
    );
    let archetypes = template["archetypes"].as_array().ok_or("the archetypes")?;
    assert!(
        archetypes
            .iter()
            .filter_map(serde_json::Value::as_str)
            .any(|archetype| archetype.starts_with("openEHR-EHR-COMPOSITION.")),
        "{template}"
    );
    assert!(
        archetypes
            .iter()
            .filter_map(serde_json::Value::as_str)
            .all(|archetype| archetype.starts_with("openEHR-")),
        "an at-code is no archetype: {template}"
    );
    assert_eq!(serde_json::json!([]), template["mappings"]);
    Ok(())
}
