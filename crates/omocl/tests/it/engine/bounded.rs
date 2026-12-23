// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A bounded number, such as "< 5 mg/L", is never written as an exact one
//! (openEHR RM 1.1.0 `DV_QUANTIFIED.magnitude_status`; OMOP CDM v5.4
//! `measurement.operator_concept_id`).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use omocl::engine::RecordRefusal;
use omocl::engine::RefusalKind;
use omocl::engine::concept::Operator;
use omop_cdm::graph::RecordGraph;
use serde_json::Value;
use serde_json::json;

use crate::lab::FIRST_ANALYTE_NODE;
use crate::lab::StubSource;
use crate::lab::composition;
use crate::lab::edited;
use crate::lab::first_quantity;
use crate::lab::flat;
use crate::lab::template;
use crate::resolve::ANALYTE;
use crate::resolve::mapping;

use crate::engine::float;
use crate::engine::int;
use crate::engine::outcome;
use crate::engine::refused;
use crate::engine::rows;
use crate::engine::text;

/// The operators of the CDM, each with an invented concept.
const OPERATORS: [(Operator, i32); 4] = [
    (Operator::Less, 5_001),
    (Operator::LessOrEqual, 5_002),
    (Operator::GreaterOrEqual, 5_004),
    (Operator::Greater, 5_005),
];

/// Runs a `target` mapping that writes the first analyte's value into `key`,
/// and names no operator, over a composition whose first value is `value`.
async fn run_value(
    (target, dates, key): (&str, &[&str], &str),
    value: Value,
) -> Result<(RecordGraph, Vec<RecordRefusal>), Box<dyn Error>> {
    let mut stub = StubSource::laboratory()?;
    stub.operators.extend(OPERATORS);
    let index = template()?;
    let built = composition(&index, &flat(&[], &[])?)?;
    let composition = edited(&built, |composition| {
        if let Some(first) = first_quantity(composition) {
            *first = value;
        }
    });
    let mut keys = vec![String::from(
        "    concept_id:\n      alternatives:\n        - code: 0\n",
    )];
    let first = dates.iter().map(|date| (*date, "../../"));
    for (name, path) in first.chain([(key, "/items[at0001]")]) {
        keys.push(format!(
            "    {name}:\n      alternatives:\n        - path: \"{path}\"\n"
        ));
    }
    let keys = keys.concat();
    let file = mapping(
        "Synthetic_bounded_v1",
        ANALYTE,
        &format!("  - type: \"{target}\"\n{keys}"),
    );
    outcome(
        &[("Synthetic_bounded_v1.yml", &file)],
        &index,
        &composition,
        &stub,
    )
    .await
}

/// A `DV_QUANTITY` of 5 mg/L with `status`.
fn quantity(status: &str) -> Value {
    json!({"_type": "DV_QUANTITY", "magnitude": 5.0, "units": "mg/L", "magnitude_status": status})
}

/// A `DV_COUNT` of 5 with `status`.
fn counted(status: &str) -> Value {
    json!({"_type": "DV_COUNT", "magnitude": 5, "magnitude_status": status})
}

#[tokio::test]
async fn a_measurement_has_its_operator_when_the_mapping_names_none() -> Result<(), Box<dyn Error>>
{
    let target = ("Measurement", &["measurement_date"][..], "value");
    for (operator, concept) in OPERATORS {
        for value in [quantity(operator.symbol()), counted(operator.symbol())] {
            let (graph, refusals) = run_value(target, value.clone()).await?;
            assert!(refusals.is_empty(), "{value}: {refusals:?}");
            let rows = rows(&graph, "measurement");
            let row = rows.first().ok_or("a row")?;
            assert_eq!(Some(5.0), float(row, "value_as_number"), "{value}");
            assert_eq!(Some(concept), int(row, "operator_concept_id"), "{value}");
            let written = format!("{operator}5");
            assert_eq!(
                Some(written.as_str()),
                text(row, "value_source_value"),
                "{value}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn an_exact_measurement_has_no_operator() -> Result<(), Box<dyn Error>> {
    let target = ("Measurement", &["measurement_date"][..], "value");
    for value in [quantity("="), counted("=")] {
        let (graph, _) = run_value(target, value.clone()).await?;
        let rows = rows(&graph, "measurement");
        let row = rows.first().ok_or("a row")?;
        assert_eq!(None, row.cell("operator_concept_id"), "{value}");
        assert_eq!(Some("5"), text(row, "value_source_value"), "{value}");
    }
    Ok(())
}

#[tokio::test]
async fn an_observation_holds_a_bounded_number_as_text() -> Result<(), Box<dyn Error>> {
    let target = ("Observation", &["observation_date"][..], "value");
    for status in ["<", "<=", ">=", ">", "~"] {
        for value in [quantity(status), counted(status)] {
            let (graph, refusals) = run_value(target, value.clone()).await?;
            assert!(refusals.is_empty(), "{value}: {refusals:?}");
            let rows = rows(&graph, "observation");
            let row = rows.first().ok_or("a row")?;
            assert_eq!(None, row.cell("value_as_number"), "{value}");
            let written = format!("{status}5");
            for column in ["value_as_string", "value_source_value"] {
                assert_eq!(Some(written.as_str()), text(row, column), "{value}");
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_column_that_cannot_say_a_number_is_bounded_refuses_it() -> Result<(), Box<dyn Error>> {
    let target = (
        "DrugExposure",
        &["drug_exposure_start_date", "drug_exposure_end_date"][..],
        "quantity",
    );
    let (graph, refusals) = run_value(target, quantity("<")).await?;
    assert_eq!(1, refused(&refusals, RefusalKind::UnsupportedValue));
    assert_eq!(
        1,
        rows(&graph, "drug_exposure").len(),
        "the exact quantity of the second analyte stands"
    );
    Ok(())
}

#[tokio::test]
async fn an_approximate_date_is_written_and_reported() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let built = composition(&index, &flat(&[], &[])?)?;
    let approximate = edited(&built, |value| {
        if let Some(time) = value.pointer_mut(&format!("{FIRST_ANALYTE_NODE}/items/2/value")) {
            time["magnitude_status"] = json!("~");
        }
    });
    let stub = StubSource::laboratory()?;
    let mut reported = Vec::new();
    for composition in [&built, &approximate] {
        let (graph, refusals) = outcome(&[], &index, composition, &stub).await?;
        assert!(refusals.is_empty(), "{refusals:?}");
        assert_eq!(2, rows(&graph, "measurement").len());
        reported.push(
            graph
                .report()
                .unmapped_fields()
                .iter()
                .filter(|field| field.element().ends_with("/magnitude_status"))
                .count(),
        );
    }
    assert_eq!(vec![0, 1], reported, "the approximation is counted once");
    Ok(())
}
