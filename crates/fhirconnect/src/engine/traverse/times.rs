// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The time of a report that states none and takes the one of its results.
//!
//! The results of a `DiagnosticReport` stand in one event of an openEHR
//! `OBSERVATION`, and that event has one time. A report without `effective[x]`
//! takes it from its results, and each of them then reads back with it. R4
//! has `Observation.effective[x]` 0..1, so a result may state none; the event
//! would give it the time of the result beside it, so the run refuses. No
//! specification governs the refusal: our own design.

use fhir_types::codec::Value;

use crate::engine::arrival::Arrival;
use crate::engine::traverse::error::EngineError;

/// The resource whose results share one event.
const REPORT: &str = "DiagnosticReport";

/// The element of a result that states its time.
const TIME: &str = "Observation.effective";

/// Checks that no result of the report `document` is given the time of
/// another: `arrived` was stored, and so was `displaced` until another value
/// took its place.
///
/// # Errors
///
/// Returns [`EngineError::TimeOfAnother`] for the first result that states no
/// time the record can hold while another one gave the event its time.
pub(super) fn own(
    document: &Value,
    arrived: &[Arrival],
    displaced: &[Arrival],
) -> Result<(), EngineError> {
    let Value::Object(report) = document else {
        return Ok(());
    };
    if report.get("resourceType").and_then(Value::as_str) != Some(REPORT)
        || report.keys().any(|name| name.starts_with("effective"))
    {
        return Ok(());
    }
    let results: Vec<(usize, &str)> = report
        .get("result")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .filter_map(|(index, result)| Some((index, result.get("reference")?.as_str()?)))
        .collect();
    let stored = |literal: &str, timed: bool| {
        arrived.iter().chain(displaced).any(|arrival| {
            arrival.reference() == Some(literal)
                && (!timed
                    || arrival
                        .location()
                        .fhir()
                        .is_some_and(|path| path.starts_with(TIME)))
        })
    };
    if !results.iter().any(|(_, literal)| stored(literal, true)) {
        return Ok(());
    }
    // A result that left nothing in the record is given no time either.
    let untimed = results
        .iter()
        .find(|(_, literal)| stored(literal, false) && !stored(literal, true));
    match untimed {
        Some((index, _)) => Err(EngineError::TimeOfAnother {
            result: format!("{REPORT}.result[{index}]"),
        }),
        None => Ok(()),
    }
}
