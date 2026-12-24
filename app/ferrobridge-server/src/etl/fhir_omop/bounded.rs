// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result with a `Quantity.comparator`, such as "< 5 mg/L"
//! (`docs/architecture.md` §5.6).
//!
//! `MEASUREMENT` has a column for the operator, which every row of that table
//! takes, whichever map wrote the row. `OBSERVATION` has none, and the number
//! alone would read as an exact result, so the bounded value stands there as
//! text and the number stays empty. No specification governs that: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are read as the JSON the input holds"
)]

use std::collections::BTreeMap;

use omocl::engine::concept::{ConceptSource, LookupError, Operator};
use omocl::model::ast::ConceptId;
use serde_json::{Map, Value};

use super::tally::NOT_A_CODE;

/// The value set of `Quantity.comparator`, which the patched maps name in the
/// `translate` that writes `operator_concept_id`.
pub(super) const COMPARATOR: &str = "http://hl7.org/fhir/ValueSet/quantity-comparator";

/// The comparator of each row whose map read one, by the row's place in the
/// map's target.
pub(super) type Bounds = BTreeMap<String, String>;

/// Returns the comparator of the number of a row at `place` of `table`, as its
/// map wrote it.
///
/// A map that writes `MEASUREMENT` reads the comparator with the quantity, so
/// `bounds` has it for the one component the row is of. The map of
/// `OBSERVATION` reads the resource's own quantity alone and has no column for
/// a comparator, so `resource` gives it.
fn of<'a>(
    resource: &'a Value,
    bounds: &'a Bounds,
    (table, place): (&str, &str),
) -> Option<&'a str> {
    if table == "observation" {
        return resource.pointer("/valueQuantity/comparator")?.as_str();
    }
    bounds.get(place).map(String::as_str)
}

/// Writes the bound of the number in `columns`, a row of `table` the map wrote at
/// `from`, its own table and place, when the source states one. Returns the
/// operator the vocabulary holds no concept for, which wrote concept 0.
///
/// The CDM finds an operator by its name in the domain `Meas Value Operator`
/// (CDM v5.4 `measurement.operator_concept_id`).
///
/// # Errors
///
/// Returns [`LookupError`] when the vocabulary cannot be read.
pub(super) async fn keep<C: ConceptSource>(
    concepts: &C,
    (resource, bounds): (&Value, &Bounds),
    from: (&str, &str),
    (table, columns): (&str, &mut Map<String, Value>),
) -> Result<Option<&'static str>, LookupError> {
    let Some(comparator) = of(resource, bounds, from) else {
        return Ok(None);
    };
    let Some(number) = columns.get("value_as_number") else {
        columns.remove("operator_concept_id");
        return Ok(None);
    };
    let bounded = Value::String(format!("{comparator}{number}"));
    if table != "measurement" {
        columns.remove("value_as_number");
        columns.insert(String::from("value_as_string"), bounded);
        return Ok(None);
    }
    columns.insert(String::from("value_source_value"), bounded);
    let operator = Operator::from_status(comparator);
    let concept = match operator {
        Some(operator) => concepts.operator(operator).await?,
        None => None,
    };
    let written = concept.map_or(0, ConceptId::get);
    columns.insert(String::from("operator_concept_id"), Value::from(written));
    Ok(concept
        .is_none()
        .then(|| operator.map_or(NOT_A_CODE, Operator::symbol)))
}
